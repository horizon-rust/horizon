//! Jobs of the workers that a GPU does many at a time (docs/gpu-chunk-loading.md): `gpu_light` lights
//! columns, `gpu_mesh` meshes sections. A worker whose turn it is to do such a job adds it to the batch
//! being filled instead; a thread of its own runs the batches, one after the other, and a worker then turns
//! what came back into the job's result. The CPU does whatever finds no batch with room, all of a batch
//! that failed, and everything while the shaders are being compiled or after an error.
use horizon_gpu_compute::{Error, Frame, Gpu, Kit, Program};
use std::{
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

/// One batch is filled and one read while the GPU works on the third.
pub(super) const FRAMES: usize = 3;
/// Without work for this long, the GPU's memory is given back.
const IDLE: Duration = Duration::from_secs(10);

/// Compiled shaders of a folder of this crate, by name.
macro_rules! shaders {
    ($folder:literal, $($name:literal),*) => {
        [$((
            $name,
            include_bytes!(concat!("../../shaders/", $folder, "/spv/", $name, ".spv")).as_slice(),
        )),*]
    };
}
pub(super) use shaders;

/// One kind of job.
pub(super) trait Work: Send + Sync + Sized + 'static {
    /// What is in a batch, besides what the workers wrote to its frame.
    type Filling: Default + Send;
    /// What is known of a finished batch, besides its frame.
    type Results: Send + Sync;
    /// For the log and the thread's name.
    const NAME: &'static str;
    /// Results that have to be the CPU's before the GPU's are used without a look.
    const PROOF: u64;
    /// Runs a batch. None if it needs more room than the shaders have.
    fn run(
        &self,
        kit: &mut Kit,
        batch: &Self::Filling,
        frame: &Frame,
    ) -> Result<Option<Self::Results>, Error>;
}
/// Called once with a job's result, or None for the CPU to do it.
pub(super) type Done<W> = Box<dyn FnOnce(Option<Made<W>>) + Send>;

/// Counts for the log and the bench.
#[derive(Default)]
pub struct Counts {
    pub made: AtomicU64,
    pub batches: AtomicU64,
    /// Jobs the shaders know, but no batch had room or theirs failed.
    pub refused: AtomicU64,
    /// Results that were compared, and those that were not the CPU's.
    pub compared: AtomicU64,
    pub wrong: AtomicU64,
    /// Microseconds from submitting batches to having their results.
    pub micros: AtomicU64,
}
struct Batch<W: Work> {
    frame: Arc<Frame>,
    filling: W::Filling,
    done: Vec<Done<W>>,
    /// Workers that still write to the frame.
    writers: Arc<AtomicUsize>,
}
struct State<W: Work> {
    filling: Option<Batch<W>>,
    free: Vec<Arc<Frame>>,
    /// Whether the program has its memory, and whether a job wants it to.
    awake: bool,
    wanted: bool,
    /// No job is taken any more.
    closed: bool,
}
struct Shared<W: Work> {
    work: W,
    state: Mutex<State<W>>,
    changed: Condvar,
    open: AtomicBool,
    /// Whether every result is made on the CPU too, and compared.
    comparing: AtomicBool,
    counts: Arc<Counts>,
}
impl<W: Work> Shared<W> {
    fn new(work: W) -> Self {
        Self {
            work,
            state: Mutex::new(State {
                filling: None,
                free: Vec::new(),
                awake: false,
                wanted: false,
                closed: false,
            }),
            changed: Condvar::new(),
            open: AtomicBool::new(false),
            comparing: AtomicBool::new(true),
            counts: Arc::default(),
        }
    }
    /// Whether the CPU must do a job of column `x` `z` too, and its result be used. One column in 256 always
    /// is, as a data or resource pack can bring the proven shaders something new; and once a result was wrong,
    /// all that are still to be used.
    fn compares(&self, x: i32, z: i32) -> bool {
        (x | z) & 15 == 0 || self.comparing.load(Relaxed) || self.counts.wrong.load(Relaxed) > 0
    }
    fn compared(&self, wrong: Option<String>) {
        match wrong {
            None => self.counts.compared.fetch_add(1, Relaxed),
            Some(what) => {
                log::error!("Horizon: {} from the GPU: {what}", W::NAME);
                self.open.store(false, Relaxed);
                self.counts.wrong.fetch_add(1, Relaxed)
            }
        };
    }
    fn lock(&self) -> MutexGuard<'_, State<W>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The program for one kind of job, and its thread.
pub(super) struct Batches<W: Work> {
    shared: Arc<Shared<W>>,
    thread: Option<JoinHandle<()>>,
}
impl<W: Work> Batches<W> {
    /// Starts to compile `program`. `folder` is where the compiled shaders are kept. With `compare`, every
    /// job is done on the CPU too, even once the GPU has proven itself.
    pub fn open(work: W, program: Program, folder: PathBuf, compare: bool) -> Result<Self, Error> {
        let shared = Arc::new(Shared::new(work));
        let its = shared.clone();
        let thread = std::thread::Builder::new()
            .name(format!("gpu {}", W::NAME))
            .spawn(move || {
                if let Err(why) = its.clone().work(program, folder, compare) {
                    log::warn!("Horizon: no {} on the GPU: {why}", W::NAME);
                }
                its.open.store(false, Relaxed);
                let left = {
                    let mut state = its.lock();
                    state.closed = true;
                    state.filling.take()
                };
                its.changed.notify_all();
                for done in left.into_iter().flat_map(|batch| batch.done) {
                    done(None);
                }
            })?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }
    pub fn work(&self) -> &W {
        &self.shared.work
    }
    pub fn counts(&self) -> Arc<Counts> {
        self.shared.counts.clone()
    }
    pub fn is_open(&self) -> bool {
        self.shared.open.load(Relaxed)
    }
    /// Waits until the GPU is open; false if it can't be used.
    pub fn wait(&self) -> bool {
        let waiting = |state: &mut State<W>| !self.is_open() && !state.closed;
        let state = self.shared.changed.wait_while(self.shared.lock(), waiting);
        drop(state.unwrap_or_else(PoisonError::into_inner));
        self.is_open()
    }
    /// Adds a job to the batch being filled. `place` finds it a place there, or says None if there is no
    /// room; what it returns then writes the job to the frame, beside other workers. False if the CPU
    /// must do the job; otherwise `done`'s function is called once.
    pub fn add<F: FnOnce()>(
        &self,
        place: impl FnOnce(&mut W::Filling, &Arc<Frame>) -> Option<F>,
        done: impl FnOnce() -> Done<W>,
    ) -> bool {
        let added = self.try_add(place, done);
        if !added {
            self.shared.counts.refused.fetch_add(1, Relaxed);
        }
        added
    }
    fn try_add<F: FnOnce()>(
        &self,
        place: impl FnOnce(&mut W::Filling, &Arc<Frame>) -> Option<F>,
        done: impl FnOnce() -> Done<W>,
    ) -> bool {
        let shared = &*self.shared;
        let mut state = shared.lock();
        if state.closed {
            return false;
        }
        if state.filling.is_none() {
            let Some(frame) = state.free.pop() else {
                if !state.awake && !state.wanted {
                    state.wanted = true;
                    shared.changed.notify_all();
                }
                return false;
            };
            state.filling = Some(Batch {
                frame,
                filling: W::Filling::default(),
                done: Vec::new(),
                writers: Arc::default(),
            });
        }
        let batch = state.filling.as_mut().expect("just made");
        let Some(write) = place(&mut batch.filling, &batch.frame) else {
            return false;
        };
        batch.done.push(done());
        batch.writers.fetch_add(1, Relaxed);
        let first = batch.done.len() == 1;
        let writing = Writing {
            shared,
            writers: batch.writers.clone(),
        };
        drop(state);
        if first {
            shared.changed.notify_all();
        }
        write();
        drop(writing);
        true
    }
}
impl<W: Work> Drop for Batches<W> {
    /// Waits for the thread, as the driver crashes when the process ends while the GPU still works; but not
    /// for shaders that are being compiled, which can take seconds.
    fn drop(&mut self) {
        self.shared.lock().closed = true;
        self.shared.changed.notify_all();
        // The thread itself may have been the last to know this level.
        let itself = |t: &JoinHandle<()>| t.thread().id() == std::thread::current().id();
        if let Some(thread) = self.thread.take().filter(|t| self.is_open() && !itself(t)) {
            let _ = thread.join();
        }
    }
}
/// A worker that writes to a frame.
struct Writing<'a, W: Work> {
    shared: &'a Shared<W>,
    writers: Arc<AtomicUsize>,
}
impl<W: Work> Drop for Writing<'_, W> {
    fn drop(&mut self) {
        // The lock orders what was written before the thread's look at the count.
        let _state = self.shared.lock();
        if self.writers.fetch_sub(1, Relaxed) == 1 {
            self.shared.changed.notify_all();
        }
    }
}

impl<W: Work> Shared<W> {
    fn work(
        self: Arc<Self>,
        program: Program,
        folder: PathBuf,
        compare: bool,
    ) -> Result<(), Error> {
        let start = Instant::now();
        let gpu = Gpu::get(&folder)?;
        let mut kit = Kit::open(&gpu, program)?;
        self.comparing.store(compare || !kit.proven(), Relaxed);
        log::info!(
            "Horizon: {} on {}, ready after {:?}{}",
            W::NAME,
            gpu.name(),
            start.elapsed(),
            if kit.proven() {
                ""
            } else {
                ", to be compared with the CPU's first"
            }
        );
        self.open.store(true, Relaxed);
        // The lock, so that who waits doesn't miss it.
        drop(self.lock());
        self.changed.notify_all();
        while let Some(batch) = self.next(&mut kit)? {
            self.run(&mut kit, batch)?;
            self.settle(&mut kit, compare)?;
        }
        self.settle(&mut kit, compare)
    }
    /// Whether the results so far let the program go on.
    fn settle(&self, kit: &mut Kit, compare: bool) -> Result<(), Error> {
        if self.counts.wrong.load(Relaxed) > 0 {
            kit.refuse();
            return Err("it was not the CPU's".into());
        }
        if !kit.proven() && self.counts.compared.load(Relaxed) >= W::PROOF {
            kit.prove();
            self.comparing.store(compare, Relaxed);
        }
        Ok(())
    }
    /// The next batch, once no one writes to it any more; None when the level closes.
    fn next(&self, kit: &mut Kit) -> Result<Option<Batch<W>>, Error> {
        let mut state = self.lock();
        loop {
            if state.closed {
                return Ok(None);
            }
            if state.filling.as_ref().is_some_and(|b| !b.done.is_empty()) {
                break;
            }
            if state.wanted && !state.awake {
                drop(state);
                let frames = kit.wake()?;
                state = self.lock();
                state.free = frames;
                (state.awake, state.wanted) = (true, false);
                continue;
            }
            let waited = self.changed.wait_timeout(state, IDLE);
            let (now, time) = waited.unwrap_or_else(PoisonError::into_inner);
            state = now;
            let kept = usize::from(state.filling.as_ref().is_some_and(|b| b.done.is_empty()));
            if time.timed_out() && state.awake && state.free.len() + kept == FRAMES {
                state.filling = None;
                state.free.clear();
                state.awake = false;
                kit.sleep();
            }
        }
        let batch = state.filling.take().expect("a batch");
        let writing = |_: &mut State<W>| batch.writers.load(Relaxed) != 0;
        drop(self.changed.wait_while(state, writing));
        Ok(Some(batch))
    }
    fn run(self: &Arc<Self>, kit: &mut Kit, batch: Batch<W>) -> Result<(), Error> {
        let start = Instant::now();
        let made = self.work.run(kit, &batch.filling, &batch.frame);
        self.counts.batches.fetch_add(1, Relaxed);
        let micros = start.elapsed().as_micros() as u64;
        self.counts.micros.fetch_add(micros, Relaxed);
        let count = batch.done.len() as u64;
        // From here on the frame is free when the last job is done with it.
        let lent = Lent {
            shared: self.clone(),
            frame: batch.frame,
        };
        match made {
            Ok(Some(more)) => {
                self.counts.made.fetch_add(count, Relaxed);
                let results = Arc::new(Results { lent, more });
                for (index, done) in batch.done.into_iter().enumerate() {
                    done(Some(Made {
                        results: results.clone(),
                        index,
                    }));
                }
                Ok(())
            }
            other => {
                self.counts.refused.fetch_add(count, Relaxed);
                drop(lent);
                batch.done.into_iter().for_each(|done| done(None));
                other.map(|_| ())
            }
        }
    }
}

/// A frame whose results are being read.
struct Lent<W: Work> {
    shared: Arc<Shared<W>>,
    frame: Arc<Frame>,
}
impl<W: Work> Drop for Lent<W> {
    fn drop(&mut self) {
        self.shared.lock().free.push(self.frame.clone());
        self.shared.changed.notify_all();
    }
}
struct Results<W: Work> {
    lent: Lent<W>,
    more: W::Results,
}
/// The result of one job.
pub(super) struct Made<W: Work> {
    results: Arc<Results<W>>,
    /// Which job of its batch it was.
    pub index: usize,
}
impl<W: Work> Made<W> {
    pub fn frame(&self) -> &Frame {
        &self.results.lent.frame
    }
    pub fn more(&self) -> &W::Results {
        &self.results.more
    }
    pub fn work(&self) -> &W {
        &self.results.lent.shared.work
    }
    /// Whether the job, of column `x` `z`, must be done on the CPU too: its result is then the one to use,
    /// and [`Self::compared`] is told whether they are the same.
    pub fn comparing(&self, x: i32, z: i32) -> bool {
        self.results.lent.shared.compares(x, z)
    }
    pub fn compared(&self, wrong: Option<String>) {
        self.results.lent.shared.compared(wrong);
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    struct Nothing;
    impl Work for Nothing {
        type Filling = ();
        type Results = ();
        const NAME: &'static str = "nothing";
        const PROOF: u64 = 1;
        fn run(&self, _: &mut Kit, _: &(), _: &Frame) -> Result<Option<()>, Error> {
            Ok(Some(()))
        }
    }

    /// The results of a proven program that workers already have are not used either once one was wrong.
    #[test]
    fn a_wrong_result_makes_the_cpu_do_the_rest() {
        let shared = Shared::new(Nothing);
        shared.comparing.store(false, Relaxed);
        shared.compared(None);
        assert!(shared.compares(0, 0));
        assert!(!shared.compares(1, 0));
        shared.compared(Some("a test".into()));
        assert!(shared.compares(1, 0));
    }
}
