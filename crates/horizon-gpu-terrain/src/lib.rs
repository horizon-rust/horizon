//! The Overworld's terrain on a GPU, a tile of chunks at a time: density, aquifers, ore veins, carvers,
//! biomes, surface rules, heightmaps and fluid updates, block for block what the CPU makes
//! (docs/gpu-chunk-loading.md). The CPU still finds the structures before and decorates after, and makes
//! every chunk the GPU can't: while the shaders are being compiled, where a tile left a chunk to it, after
//! an error, and in any level whose terrain has something the shaders don't know.
mod density;
mod program;
mod rules;
mod world;

use horizon_core::position::ChunkPos;
use horizon_gpu_compute::{Frame, Gpu, Kit};
use horizon_world::{
    registry::BlockStateId,
    worldgen::generator::{
        GeneratorWorker, OverworldGenerator, ProtoChunk,
        gpu::{Prepared, Tile},
    },
};
use program::{PIECES, SIZE, Terrain};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{
            AtomicBool, AtomicU64, AtomicUsize,
            Ordering::{AcqRel, Relaxed},
        },
        mpsc::{self, RecvTimeoutError},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};
use world::World;

pub type Error = Box<dyn std::error::Error + Send + Sync>;

const CHUNKS: usize = (SIZE[0] * SIZE[1]) as usize;
/// Chunks from the middle of the world to its edge, 30,000,000 blocks out.
const EDGE: i32 = 1_875_000;
/// Tiles kept until all of their chunks are taken; the oldest finished one goes first.
const KEPT_TILES: usize = 64;
/// Without work for this long, the GPU's memory is given back.
const IDLE: Duration = Duration::from_secs(10);
/// Chunks that have to be the CPU's before the GPU's are used without a look.
const PROOF: u64 = 2 * CHUNKS as u64;

pub type Ready = Box<dyn FnOnce() + Send>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One tile: its chunks' structures first, found by the workers that want chunks of it, then what
/// the GPU made.
struct Job {
    corner: ChunkPos,
    /// The next row of chunks to prepare, and how many are not done.
    next_row: AtomicUsize,
    rows_left: AtomicUsize,
    prepared: Vec<Mutex<Option<Prepared>>>,
    untaken: AtomicUsize,
    /// Who waits for the tile; None once it is there.
    waiting: Mutex<Option<Vec<Ready>>>,
    tile: OnceLock<Option<Tile>>,
    order: u64,
}
impl Job {
    fn finish(&self, tile: Option<Tile>) {
        let _ = self.tile.set(tile);
        let waiting = lock(&self.waiting).take();
        for ready in waiting.into_iter().flatten() {
            ready();
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Opening,
    Open,
    Broken,
}
/// Counts for the log and the bench.
#[derive(Default)]
pub struct Counts {
    pub gpu_chunks: AtomicU64,
    pub cpu_chunks: AtomicU64,
    /// Chunks that were compared, and those that were not the CPU's.
    pub compared_chunks: AtomicU64,
    pub wrong_chunks: AtomicU64,
    pub tiles: AtomicU64,
    /// Microseconds from submitting tiles to having their bytes.
    pub gpu_micros: AtomicU64,
}
/// What the thread that owns the GPU's program shares.
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
    counts: Counts,
    /// Whether every chunk is made on the CPU too, and compared.
    comparing: AtomicBool,
}
impl Shared {
    fn set(&self, state: State) {
        *lock(&self.state) = state;
        self.changed.notify_all();
    }
    fn state(&self) -> State {
        *lock(&self.state)
    }
}

/// The shaders that make the terrain of `generator`'s level, by name, to look at them.
pub fn shaders(generator: &OverworldGenerator) -> Result<Vec<(&'static str, Vec<u32>)>, Error> {
    Ok(program::terrain(&generator.gpu_parts()?)?.program.shaders)
}

/// The terrain of one level.
pub struct GpuTerrain {
    shared: Arc<Shared>,
    jobs: Mutex<HashMap<(i32, i32), Arc<Job>>>,
    /// None once the level closes, which ends the thread.
    send: Mutex<Option<mpsc::Sender<Arc<Job>>>>,
    thread: Option<JoinHandle<()>>,
    order: AtomicU64,
}
impl GpuTerrain {
    /// Starts to compile the shaders for `generator`'s level on a thread of its own, or says why only the
    /// CPU can make its terrain. `folder` is where the compiled shaders are kept. With `compare`, every
    /// chunk is made on the CPU too, even once the GPU has proven itself.
    pub fn open(
        generator: &OverworldGenerator,
        folder: PathBuf,
        compare: bool,
    ) -> Result<Self, Error> {
        let terrain = program::terrain(&generator.gpu_parts()?)?;
        let (send, receive) = mpsc::channel::<Arc<Job>>();
        let shared = Arc::new(Shared {
            state: Mutex::new(State::Opening),
            changed: Condvar::new(),
            counts: Counts::default(),
            comparing: AtomicBool::new(true),
        });
        let its = shared.clone();
        let thread = std::thread::Builder::new()
            .name("gpu terrain".into())
            .spawn(move || {
                if let Err(why) = work(terrain, &folder, compare, &its, &receive) {
                    log::warn!("Horizon: no terrain on the GPU: {why}");
                }
                its.set(State::Broken);
                for job in receive {
                    job.finish(None);
                }
            })?;
        Ok(Self {
            shared,
            jobs: Mutex::default(),
            send: Mutex::new(Some(send)),
            thread: Some(thread),
            order: AtomicU64::new(0),
        })
    }
    pub fn counts(&self) -> &Counts {
        &self.shared.counts
    }
    fn send(&self, job: Arc<Job>) -> bool {
        let send = lock(&self.send);
        send.as_ref().is_some_and(|send| send.send(job).is_ok())
    }
    /// Waits until the GPU is open; false if it can't be used.
    pub fn wait(&self) -> bool {
        let mut state = lock(&self.shared.state);
        while *state == State::Opening {
            let changed = self.shared.changed.wait(state);
            state = changed.unwrap_or_else(PoisonError::into_inner);
        }
        *state == State::Open
    }
    /// Chunks worth asking for at once, so the next tiles are on their way while one is unpacked.
    pub fn deferred_jobs(&self) -> usize {
        if self.shared.state() == State::Open {
            4 * CHUNKS
        } else {
            0
        }
    }
    fn job(&self, key: (i32, i32)) -> Arc<Job> {
        let mut jobs = lock(&self.jobs);
        if let Some(job) = jobs.get(&key) {
            return job.clone();
        }
        if jobs.len() >= KEPT_TILES {
            let oldest = (jobs.iter())
                .filter(|(_, job)| job.tile.get().is_some())
                .min_by_key(|(_, job)| job.order)
                .map(|(key, _)| *key);
            if let Some(oldest) = oldest {
                jobs.remove(&oldest);
            }
        }
        let job = Arc::new(Job {
            corner: ChunkPos::new(key.0 * SIZE[0], key.1 * SIZE[1]),
            next_row: AtomicUsize::new(0),
            rows_left: AtomicUsize::new(SIZE[0] as usize),
            prepared: (0..CHUNKS).map(|_| Mutex::default()).collect(),
            untaken: AtomicUsize::new(CHUNKS),
            waiting: Mutex::new(Some(Vec::new())),
            tile: OnceLock::new(),
            order: self.order.fetch_add(1, Relaxed),
        });
        jobs.insert(key, job.clone());
        job
    }
    /// Forgets the finished tiles: chunks no one has asked for yet, past the edge of the view.
    pub fn forget(&self) {
        lock(&self.jobs).retain(|_, job| job.tile.get().is_none());
    }
    /// Whether the chunk's tile is on its way: then `ready` is called when it is there, and
    /// [`Self::proto`] has the chunk. Helps to find the tile's structures first.
    pub fn defer(
        &self,
        worker: &mut GeneratorWorker,
        pos: ChunkPos,
        ready: impl FnOnce() -> Ready,
    ) -> bool {
        // Past the world's edge blocks' places don't fit the shaders' numbers.
        let inside = pos.x.abs().max(pos.z.abs()) <= EDGE;
        if !inside || self.shared.state() != State::Open {
            return false;
        }
        let job = self.job(place(pos).0);
        let wide = SIZE[1] as usize;
        loop {
            let x = job.next_row.fetch_add(1, Relaxed);
            if x >= SIZE[0] as usize {
                break;
            }
            for z in 0..wide {
                let at = ChunkPos::new(job.corner.x + x as i32, job.corner.z + z as i32);
                *lock(&job.prepared[x * wide + z]) = worker.gpu_prepare(at);
            }
            if job.rows_left.fetch_sub(1, AcqRel) == 1 && !self.send(job.clone()) {
                job.finish(None);
            }
        }
        match &mut *lock(&job.waiting) {
            Some(waiting) => {
                waiting.push(ready());
                true
            }
            None => false,
        }
    }
    /// The chunk from its tile, or None for the CPU to make it.
    pub fn proto(&self, worker: &mut GeneratorWorker, pos: ChunkPos) -> Option<ProtoChunk> {
        let counts = self.counts();
        let made = self.take(worker, pos);
        let count = if made.is_some() {
            &counts.gpu_chunks
        } else {
            &counts.cpu_chunks
        };
        count.fetch_add(1, Relaxed);
        made
    }
    fn take(&self, worker: &mut GeneratorWorker, pos: ChunkPos) -> Option<ProtoChunk> {
        let (key, index) = place(pos);
        let job = lock(&self.jobs).get(&key).cloned()?;
        let tile = job.tile.get()?;
        let prepared = lock(&job.prepared[index]).take()?;
        if job.untaken.fetch_sub(1, Relaxed) == 1 {
            lock(&self.jobs).remove(&key);
        }
        let tile = tile.as_ref()?;
        tile.index(pos)?;
        let broken = |why: &dyn std::fmt::Display| {
            log::error!("Horizon: chunk {} {} from the GPU: {why}", pos.x, pos.z);
            self.counts().wrong_chunks.fetch_add(1, Relaxed);
            self.shared.set(State::Broken);
        };
        if self.shared.state() == State::Broken {
            return None;
        }
        // One chunk in 256 always is, as a data pack can bring the proven shaders something new.
        let compared = (pos.x | pos.z) & 15 == 0 || self.shared.comparing.load(Relaxed);
        // First, for the GPU's chunk leaves its biomes in the generator's cache.
        let cpu = compared.then(|| worker.generate_proto(pos));
        let made = match worker.gpu_proto(tile, pos, prepared) {
            Ok(made) => made,
            Err(why) => {
                broken(&why);
                return None;
            }
        };
        match cpu {
            None => Some(made),
            Some(Err(_)) => None,
            Some(Ok(cpu)) => {
                if let Some(what) = cpu.first_difference(&made) {
                    broken(&format!("a wrong {what}"));
                } else {
                    self.counts().compared_chunks.fetch_add(1, Relaxed);
                }
                Some(cpu)
            }
        }
    }
}
impl Drop for GpuTerrain {
    /// Waits for the thread, as the driver crashes when the process ends while the GPU still works; but not
    /// for shaders that are being compiled, which can take seconds.
    fn drop(&mut self) {
        *lock(&self.send) = None;
        let compiling = self.shared.state() == State::Opening;
        if let Some(thread) = self.thread.take().filter(|_| !compiling) {
            let _ = thread.join();
        }
    }
}
/// The tile of a chunk, and the chunk's place in it.
fn place(pos: ChunkPos) -> ((i32, i32), usize) {
    let [nx, nz] = SIZE;
    let index = pos.x.rem_euclid(nx) * nz + pos.z.rem_euclid(nz);
    let key = (pos.x.div_euclid(nx), pos.z.div_euclid(nz));
    (key, index as usize)
}

/// Compiles the program and makes tiles until the level closes or something is wrong.
fn work(
    terrain: Terrain,
    folder: &std::path::Path,
    compare: bool,
    shared: &Shared,
    jobs: &mpsc::Receiver<Arc<Job>>,
) -> Result<(), Error> {
    let start = Instant::now();
    let Terrain {
        program,
        world,
        palette,
    } = terrain;
    let gpu = Gpu::get(folder)?;
    let mut kit = Kit::open(&gpu, program)?;
    shared.comparing.store(compare || !kit.proven(), Relaxed);
    log::info!(
        "Horizon: terrain on {}, ready after {:?}{}",
        gpu.name(),
        start.elapsed(),
        if kit.proven() {
            ""
        } else {
            ", to be compared with the CPU's first"
        }
    );
    shared.set(State::Open);
    let counts = &shared.counts;
    let settle = |kit: &mut Kit| {
        if counts.wrong_chunks.load(Relaxed) > 0 {
            kit.refuse();
            return false;
        }
        if !kit.proven() && counts.compared_chunks.load(Relaxed) >= PROOF {
            kit.prove();
            shared.comparing.store(compare, Relaxed);
        }
        true
    };
    loop {
        let job = match jobs.recv_timeout(IDLE) {
            Ok(job) => job,
            Err(RecvTimeoutError::Timeout) => {
                kit.sleep();
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => {
                settle(&mut kit);
                return Ok(());
            }
        };
        if !settle(&mut kit) {
            job.finish(None);
            return Err("it was not the CPU's".into());
        }
        let start = Instant::now();
        let made = kit
            .wake()
            .and_then(|frames| tile(&world, &palette, &mut kit, &frames[0], &job));
        counts.tiles.fetch_add(1, Relaxed);
        (counts.gpu_micros).fetch_add(start.elapsed().as_micros() as u64, Relaxed);
        match made {
            Ok(tile) => job.finish(tile),
            Err(why) => {
                shared.set(State::Broken);
                job.finish(None);
                return Err(why);
            }
        }
    }
}
/// One tile on the GPU. None when it has more structures or caves than the shaders have room for.
fn tile(
    world: &World,
    palette: &Arc<[BlockStateId]>,
    kit: &mut Kit,
    frame: &Frame,
    job: &Job,
) -> Result<Option<Tile>, Error> {
    let (mut heads, mut pieces) = (Vec::new(), Vec::new());
    let mut skipped = Vec::new();
    for (i, prepared) in job.prepared.iter().enumerate() {
        match &*lock(prepared) {
            Some(prepared) => {
                let (head, records) = &prepared.beard;
                heads.push((pieces.len() / 8) as u32);
                heads.extend(&head[1..]);
                pieces.extend(records);
            }
            None => {
                heads.extend([0; 12]);
                skipped.push(i);
            }
        }
    }
    if pieces.len() as u64 * 4 > PIECES {
        return Ok(None);
    }
    let [world, origins] = world.place(job.corner);
    let mut used = Vec::new();
    for (name, words) in [
        ("world", world),
        ("origins", origins),
        ("beards", heads),
        ("pieces", pieces),
    ] {
        for (to, word) in frame.words(name).iter().zip(&words) {
            to.store(*word, Relaxed);
        }
        used.push((name, words.len() as u64 * 4));
    }
    let packed = kit.run(frame, &used)?[0] as usize / 4;
    let read = |name: &str| -> Vec<u32> {
        frame
            .words(name)
            .iter()
            .map(|word| word.load(Relaxed))
            .collect()
    };
    let overflow = read("host_counts")[10];
    if overflow != 0 {
        log::debug!("Horizon: a tile overflowed the GPU's lists ({overflow})");
        return Ok(None);
    }
    let mut info = read("host_info");
    for i in skipped {
        info[i * 2 + 1] = 1;
    }
    let words = &frame.words("host_packed")[..packed];
    Ok(Some(Tile {
        corner: job.corner,
        size: SIZE,
        palette: palette.clone(),
        info,
        sections: read("host_sections"),
        heights: read("host_flat_heights"),
        biomes: read("host_biomes"),
        packed: words.iter().map(|word| word.load(Relaxed)).collect(),
    }))
}
