//! Persistent background worker pool for parallel chunk compression and NBT encoding.
use std::{
    collections::VecDeque,
    io,
    ops::Range,
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
};

use horizon_core::nbt::Limits;
use horizon_threads::jobs::{Class, Rank, Registration, Source};
use horizon_world::{compression::Compression, region::ChunkRecord};

use super::Record;

/// Minimum chunk count where multithreading amortizes synchronization overhead.
/// Matches the original `CHUNKS_PER_HELPER` threshold on main.
const MIN_PARALLEL_CHUNKS: usize = 4;

/// Blocks aimed for per participant (workers plus the caller, which also
/// helps drain the batch): enough blocks to balance unequal record costs
/// without stranding a long tail, while cutting atomic claims by up to 4x.
const CLAIMS_PER_PARTICIPANT: usize = 16;
/// The most records one claim takes, kept small so the last claim cannot
/// strand a long tail on one participant while the others idle.
const MAX_CLAIM_BLOCK: usize = 4;

fn claim_block(count: usize, workers: usize) -> usize {
    if count == 0 || workers == 0 {
        return 1;
    }
    let participants = workers
        .saturating_add(1)
        .saturating_mul(CLAIMS_PER_PARTICIPANT);
    count.div_ceil(participants).clamp(1, MAX_CLAIM_BLOCK)
}

type WorkFn = Arc<dyn Fn(usize) + Send + Sync>;

struct Batch {
    /// Cleared by the caller once `batch` is removed from `Jobs::queue`, so
    /// the closure (and any `Arc`s it holds, such as `OnceLock` result slots)
    /// is guaranteed dropped before `run()` returns.
    work: Mutex<Option<WorkFn>>,
    count: usize,
    claim: usize,
    next: AtomicUsize,
    participants: AtomicUsize,
    done_lock: Mutex<bool>,
    done: Condvar,
}

/// A source on the process-wide jobs pool. Every compression batch is urgent
/// because the caller is waiting for its result before the save can publish.
struct Jobs {
    queue: Mutex<VecDeque<Arc<Batch>>>,
    /// Background jobs this source may have in flight. The caller is an
    /// additional participant and is intentionally not counted here.
    workers: usize,
    running: AtomicUsize,
}

struct Running<'a>(&'a AtomicUsize);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

impl Jobs {
    fn reserve(&self) -> Option<Running<'_>> {
        let mut running = self.running.load(Ordering::Acquire);
        while running < self.workers {
            match self.running.compare_exchange_weak(
                running,
                running + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return Some(Running(&self.running)),
                Err(actual) => running = actual,
            }
        }
        None
    }
}

impl Source for Jobs {
    fn next(&self) -> Option<Rank> {
        if self.running.load(Ordering::Acquire) >= self.workers {
            return None;
        }
        let queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        queue.iter().find_map(|batch| {
            (batch.next.load(Ordering::Relaxed) < batch.count
                && batch
                    .work
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .is_some())
            .then_some(Rank::new(Class::Urgent, 0))
        })
    }

    fn queued(&self) -> usize {
        let queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        queue
            .iter()
            .map(|batch| {
                batch
                    .count
                    .saturating_sub(batch.next.load(Ordering::Relaxed))
            })
            .sum()
    }

    fn run(&self, _worker: usize) -> bool {
        let Some(_running) = self.reserve() else {
            return false;
        };
        let Some((batch, work, range)) = ({
            let queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
            let mut picked = None;
            for batch in queue.iter() {
                let Some(work) = batch
                    .work
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone()
                else {
                    continue;
                };
                let start = batch.next.fetch_add(batch.claim, Ordering::Relaxed);
                if start >= batch.count {
                    continue;
                }
                batch.participants.fetch_add(1, Ordering::AcqRel);
                picked = Some((
                    Arc::clone(batch),
                    work,
                    start..(start + batch.claim).min(batch.count),
                ));
                break;
            }
            picked
        }) else {
            return false;
        };

        let guard = ParticipantGuard {
            batch: &batch,
            work: Some(work),
        };
        let work_ref = guard.work.as_ref().unwrap();
        for i in range {
            work_ref(i);
        }
        drop(guard);
        true
    }

    fn label(&self) -> &'static str {
        "save.compression"
    }
}

pub struct CompressionPool {
    jobs: Arc<Jobs>,
    registration: Option<Registration>,
    workers: usize,
}

static POOL: OnceLock<CompressionPool> = OnceLock::new();

pub fn pool() -> &'static CompressionPool {
    POOL.get_or_init(|| CompressionPool::new(horizon_threads::jobs::pool().threads()))
}

impl CompressionPool {
    /// Creates a compression source on the process-wide jobs pool. `workers`
    /// remains an explicit zero-worker escape hatch for serial callers and the
    /// unit-sized test pools; production callers use the shared pool's size.
    pub fn new(workers: usize) -> Self {
        let jobs = Arc::new(Jobs {
            queue: Mutex::new(VecDeque::new()),
            workers,
            running: AtomicUsize::new(0),
        });
        let registration =
            (workers > 0).then(|| horizon_threads::jobs::pool().register(jobs.clone()));
        Self {
            jobs,
            registration,
            workers,
        }
    }

    pub fn workers(&self) -> usize {
        self.workers
    }

    pub fn run(&self, count: usize, work: impl Fn(usize) + Send + Sync + 'static) {
        if count == 0 {
            return;
        }
        if count == 1 || self.workers == 0 {
            for i in 0..count {
                work(i);
            }
            return;
        }
        let work_arc: WorkFn = Arc::new(work);
        let batch = Arc::new(Batch {
            work: Mutex::new(Some(Arc::clone(&work_arc))),
            count,
            claim: claim_block(count, self.workers),
            next: AtomicUsize::new(0),
            participants: AtomicUsize::new(1),
            done_lock: Mutex::new(false),
            done: Condvar::new(),
        });
        {
            let mut queue = self.jobs.queue.lock().unwrap_or_else(|e| e.into_inner());
            queue.push_back(Arc::clone(&batch));
        }
        if let Some(registration) = &self.registration {
            registration.notify_all();
        }
        let cleanup = CallerCleanup {
            jobs: &self.jobs,
            batch: &batch,
            work: Some(work_arc),
        };
        let work_ref = cleanup.work.as_ref().unwrap();
        while let Some(range) = next_block(&batch) {
            for i in range {
                work_ref(i);
            }
        }
        drop(cleanup);
    }
}

struct CallerCleanup<'a> {
    jobs: &'a Jobs,
    batch: &'a Arc<Batch>,
    work: Option<WorkFn>,
}

impl Drop for CallerCleanup<'_> {
    fn drop(&mut self) {
        drop(self.work.take());
        {
            let mut queue = self.jobs.queue.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(pos) = queue.iter().position(|b| Arc::ptr_eq(b, self.batch)) {
                queue.remove(pos);
            }
            *self.batch.work.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
        if self.batch.participants.fetch_sub(1, Ordering::AcqRel) > 1 {
            let mut finished = self
                .batch
                .done_lock
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            while !*finished {
                finished = self
                    .batch
                    .done
                    .wait(finished)
                    .unwrap_or_else(|e| e.into_inner());
            }
        }
        drop(self.batch.work.lock().unwrap_or_else(|e| e.into_inner()));
    }
}

struct ParticipantGuard<'a> {
    batch: &'a Batch,
    work: Option<WorkFn>,
}

impl Drop for ParticipantGuard<'_> {
    fn drop(&mut self) {
        // Drop the closure before signalling completion so the caller's
        // `Arc::try_unwrap` on captured state sees strong count 1 on return.
        drop(self.work.take());
        if self.batch.participants.fetch_sub(1, Ordering::AcqRel) == 1 {
            let mut finished = self
                .batch
                .done_lock
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            *finished = true;
            self.batch.done.notify_all();
        }
    }
}

fn next_block(batch: &Batch) -> Option<Range<usize>> {
    let start = batch.next.fetch_add(batch.claim, Ordering::Relaxed);
    if start >= batch.count {
        return None;
    }
    Some(start..(start + batch.claim).min(batch.count))
}

pub fn compress_records_with_pool(
    records: &[((i32, i32), &Record)],
    timestamp: u32,
    pool: &CompressionPool,
) -> Vec<io::Result<Option<ChunkRecord>>> {
    let count = records.len();
    if count == 0 {
        return Vec::new();
    }
    let compression = Compression::selected();
    let compress = move |record: &Record| {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            record.ensure_saveable()?;
            record
                .tag()
                .map(|tag| ChunkRecord::from_nbt(&tag, compression, timestamp, Limits::saved()))
                .transpose()
        }))
        .unwrap_or_else(|_| Err(io::Error::other("chunk compression worker panicked")))
    };
    if count < MIN_PARALLEL_CHUNKS || pool.workers() == 0 {
        return records.iter().map(|(_, r)| compress(r)).collect();
    }
    let records_arc: Arc<[Record]> = records.iter().map(|(_, r)| (*r).clone()).collect();
    // One lock-free write-once slot per record. Claimed blocks write disjoint
    // slots, and `pool.run` drops the closure before returning so we can
    // unwrap the `Arc` and consume each slot in record order without locking.
    let slots: Arc<Vec<OnceLock<io::Result<Option<ChunkRecord>>>>> =
        Arc::new((0..count).map(|_| OnceLock::new()).collect());

    let recs = Arc::clone(&records_arc);
    let res_slots = Arc::clone(&slots);
    pool.run(count, move |i| {
        let _ = res_slots[i].set(compress(&recs[i]));
    });

    Arc::try_unwrap(slots)
        .expect("compression pool workers finished before run() returned")
        .into_iter()
        .map(|slot| {
            slot.into_inner()
                .unwrap_or_else(|| Err(io::Error::other("compression slot unpopulated")))
        })
        .collect()
}

pub fn compress_records(
    records: &[((i32, i32), &Record)],
    timestamp: u32,
) -> Vec<io::Result<Option<ChunkRecord>>> {
    compress_records_with_pool(records, timestamp, pool())
}

/// `Compression::selected()` is one setting for the whole test process. A
/// test that reads it more than once (two compressions compared, or one
/// compared with the codec it reports) holds this for reading; the test that
/// switches it holds it for writing, so the codec never changes between the
/// reads (#18772).
#[cfg(test)]
pub(super) static SELECTED_CODEC: std::sync::RwLock<()> = std::sync::RwLock::new(());

/// A read hold on [`SELECTED_CODEC`]: the selected codec stays as it is
/// until the guard drops.
#[cfg(test)]
pub(super) fn holding_selected_codec() -> std::sync::RwLockReadGuard<'static, ()> {
    SELECTED_CODEC
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
