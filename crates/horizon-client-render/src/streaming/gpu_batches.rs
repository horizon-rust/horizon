//! Jobs of the workers that a GPU does many at a time (docs/gpu-chunk-loading.md): `gpu_light` lights
//! columns. A worker whose turn it is to do such a job adds it to the batch
//! being filled instead; a thread of its own runs the batches, one after the other, and a worker then turns
//! what came back into the job's result. The CPU does whatever finds no batch with room, all of a batch
//! that failed, and everything while the shaders are being compiled or after an error.
use horizon_gpu_compute::{Error, Frame, Gpu, Kit, Program, is_sampled};
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError,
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
    /// Jobs the shaders don't know, left to the CPU ([`Batches::turned_away`]).
    pub unknown: AtomicU64,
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
pub(super) type Retry = Box<dyn FnOnce() + Send>;
struct State<W: Work> {
    filling: Option<Batch<W>>,
    /// Full batches that wait for the thread.
    ready: VecDeque<Batch<W>>,
    /// Jobs that found every frame in use: each is called when one is free again.
    parked: Vec<Retry>,
    free: Vec<Arc<Frame>>,
    /// Whether the program has its memory, and whether a job wants it to.
    awake: bool,
    wanted: bool,
    /// No job is taken any more.
    closed: bool,
}
struct Shared<W: Work> {
    work: W,
    proof: OnceLock<horizon_gpu_compute::ProgramProof>,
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
            proof: OnceLock::new(),
            state: Mutex::new(State {
                filling: None,
                ready: VecDeque::new(),
                parked: Vec::new(),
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
    /// Whether the CPU must do a job of column `x` `z` too, and its result be used. A few always are, as
    /// proven shaders can still meet something new; and once a result was wrong, all that are still to be used.
    fn compares(&self, x: i32, z: i32) -> bool {
        let sampled = match self.proof.get() {
            Some(proof) => proof.samples(x, z),
            None => is_sampled(x, z),
        };
        sampled || self.comparing.load(Relaxed) || self.counts.wrong.load(Relaxed) > 0
    }
    fn compared(&self, wrong: Option<String>) {
        match wrong {
            None => _ = self.counts.compared.fetch_add(1, Relaxed),
            Some(what) => {
                log::error!("Horizon: {} from the GPU: {what}", W::NAME);
                // Results can outlive the batch thread and its Kit.
                if self.counts.wrong.fetch_add(1, Relaxed) == 0
                    && let Some(proof) = self.proof.get()
                {
                    proof.refuse();
                }
                self.open.store(false, Relaxed);
                // The lock, so that the thread doesn't miss it.
                drop(self.lock());
                self.changed.notify_all();
            }
        }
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
                let (mut left, parked) = {
                    let mut state = its.lock();
                    state.closed = true;
                    let mut left = std::mem::take(&mut state.ready);
                    left.extend(state.filling.take());
                    (left, std::mem::take(&mut state.parked))
                };
                its.changed.notify_all();
                for done in left.drain(..).flat_map(|batch| batch.done) {
                    done(None);
                }
                horizon_threads::jobs::pool().notify();
                parked.into_iter().for_each(|retry| retry());
            })?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }
    pub fn work(&self) -> &W {
        &self.shared.work
    }
    pub fn is_open(&self) -> bool {
        self.shared.open.load(Relaxed)
    }
    /// Counts a job the shaders don't know, and logs the count each time it has doubled.
    pub fn turned_away(&self) {
        let count = self.shared.counts.unknown.fetch_add(1, Relaxed) + 1;
        if count.is_power_of_two() {
            log::info!("Horizon: {count} {} jobs left to the CPU", W::NAME);
        }
    }
    /// Adds a job to the batch being filled. `place` finds it a place there, or says None if there is no
    /// room; what it returns then writes the job to the frame, beside other workers. False if the CPU
    /// must do the job; otherwise `done`'s function is called once, or, when every frame is in use,
    /// `retry` is once one is free, to add it again.
    pub fn add<F: FnOnce()>(
        &self,
        mut place: impl FnMut(&mut W::Filling, &Arc<Frame>) -> Option<F>,
        done: impl FnOnce() -> Done<W>,
        retry: impl FnOnce() -> Retry,
    ) -> bool {
        let shared = &*self.shared;
        let mut state = shared.lock();
        if state.closed {
            return false;
        }
        let batch = state.filling.as_mut();
        let mut write = batch.and_then(|b| place(&mut b.filling, &b.frame));
        if write.is_none() {
            // A new batch; the full one waits for the thread.
            if let Some(frame) = state.free.pop() {
                let full = state.filling.replace(Batch {
                    frame,
                    filling: W::Filling::default(),
                    done: Vec::new(),
                    writers: Arc::default(),
                });
                match full {
                    Some(full) if !full.done.is_empty() => state.ready.push_back(full),
                    Some(empty) => state.free.push(empty.frame),
                    None => {}
                }
                let batch = state.filling.as_mut().expect("just made");
                write = place(&mut batch.filling, &batch.frame);
            } else {
                if !state.awake && !state.wanted {
                    state.wanted = true;
                    shared.changed.notify_all();
                }
                state.parked.push(retry());
                return true;
            }
        }
        let Some(write) = write else {
            shared.counts.refused.fetch_add(1, Relaxed);
            return false;
        };
        let batch = state.filling.as_mut().expect("placed in it");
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
        let opened = self.is_open() || self.shared.counts.wrong.load(Relaxed) > 0;
        if let Some(proof) = self.shared.proof.get().filter(|_| !opened) {
            proof.leave();
        }
        if let Some(thread) = self.thread.take().filter(|t| opened && !itself(t)) {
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
        let proof = gpu.proof(&program);
        let _ = self.proof.set(proof.clone());
        if self.lock().closed {
            return Ok(());
        }
        let mut kit = Kit::open(&gpu, program, proof)?;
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
            return Err("it was not the CPU's".into());
        }
        if !kit.proven() && self.counts.compared.load(Relaxed) >= W::PROOF {
            kit.prove();
            self.comparing.store(compare, Relaxed);
        }
        if kit.proven() {
            kit.proof().made(self.counts.made.load(Relaxed));
        }
        Ok(())
    }
    /// The next batch, once no one writes to it any more; None when the level closes or a result was wrong.
    fn next(&self, kit: &mut Kit) -> Result<Option<Batch<W>>, Error> {
        let mut state = self.lock();
        loop {
            if state.closed || self.counts.wrong.load(Relaxed) > 0 {
                return Ok(None);
            }
            if !state.ready.is_empty() || state.filling.as_ref().is_some_and(|b| !b.done.is_empty())
            {
                break;
            }
            if state.wanted && !state.awake {
                drop(state);
                let frames = kit.wake()?;
                state = self.lock();
                state.free = frames;
                (state.awake, state.wanted) = (true, false);
                let parked = std::mem::take(&mut state.parked);
                drop(state);
                parked.into_iter().for_each(|retry| retry());
                state = self.lock();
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
        let batch = state.ready.pop_front().or_else(|| state.filling.take());
        let batch = batch.expect("a batch");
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
                // One wake-up for the batch: the worker that takes a job wakes the next while more wait.
                horizon_threads::jobs::pool().notify();
                Ok(())
            }
            other => {
                self.counts.refused.fetch_add(count, Relaxed);
                // A failed fence can leave this frame in use on the device.
                // Stop new writers before returning it and waking parked jobs.
                if other.is_err() {
                    self.lock().closed = true;
                }
                drop(lent);
                batch.done.into_iter().for_each(|done| done(None));
                horizon_threads::jobs::pool().notify();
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
        let parked = {
            let mut state = self.shared.lock();
            state.free.push(self.frame.clone());
            std::mem::take(&mut state.parked)
        };
        self.shared.changed.notify_all();
        parked.into_iter().for_each(|retry| retry());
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

    #[test]
    fn a_mismatch_survives_shutdown_and_late_proofs() {
        for after_shutdown in [false, true] {
            let folder = tempfile::tempdir().unwrap();
            let reopen = || horizon_gpu_compute::ProgramProof::new(folder.path(), 1, 2);
            let proof = reopen();
            proof.prove();
            assert!(reopen().start().unwrap());
            let shared = Arc::new(Shared::new(Nothing));
            shared.proof.set(proof.clone()).unwrap();
            let batches = Batches {
                shared: shared.clone(),
                thread: None,
            };
            if after_shutdown {
                drop(batches);
                shared.compared(Some("wrong after shutdown".into()));
            } else {
                shared.compared(Some("wrong before shutdown".into()));
                drop(batches);
            }
            // Another kit can still finish its work, or its own proof.
            proof.begin().unwrap();
            proof.end(true);
            assert!(reopen().start().is_err());
            proof.prove();
            assert!(reopen().start().is_err());
        }
    }

    #[test]
    fn a_trusted_program_is_checked_less_often_and_stays_so() {
        let folder = tempfile::tempdir().unwrap();
        let open = || horizon_gpu_compute::ProgramProof::new(folder.path(), 1, 2);
        let checked = |proof: &horizon_gpu_compute::ProgramProof| {
            let chunks = (-64..64).flat_map(|x| (-64..64).map(move |z| (x, z)));
            chunks.filter(|&(x, z)| proof.samples(x, z)).count()
        };
        let proof = open();
        assert!(!proof.start().unwrap());
        proof.prove();
        proof.made(9_999);
        assert_eq!(checked(&proof), 64, "one of every 16x16 chunks");
        let other_kit = proof.clone();
        proof.made(10_000);
        assert_eq!(checked(&other_kit), 4, "one of every 64x64 chunks");
        other_kit.prove();
        let later = open();
        assert!(later.start().unwrap());
        assert_eq!(checked(&later), 4);
        later.refuse();
        assert!(open().start().is_err());
    }

    /// The results of a proven program that workers already have are not used either once one was wrong.
    #[test]
    fn a_wrong_result_makes_the_cpu_do_the_rest() {
        let shared = Shared::new(Nothing);
        shared.comparing.store(false, Relaxed);
        shared.compared(None);
        let checked = |shared: &Shared<Nothing>| {
            let columns = (-16..16).flat_map(|x| (-16..16).map(move |z| (x, z)));
            columns.filter(|&(x, z)| shared.compares(x, z)).count()
        };
        assert_eq!(checked(&shared), 4, "one of each square");
        shared.compared(Some("a test".into()));
        assert_eq!(checked(&shared), 32 * 32);
    }
}
