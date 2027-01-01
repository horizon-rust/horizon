//! While `/pregen` runs, a world with GPU Chunk Loading deflates its chunk records in batches. An encoder thread in front
//! of the region writer makes their raw NBT on the save pool and hands it to a deflate thread. A check
//! thread behind that one inflates every stream again, on the save pool, while the next batch deflates.
//! The writer gets every submission in the order it was made and does the usual CPU work for whatever
//! has no result, so what it guarantees is the same.
use super::writes::Submission;
use super::*;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::time::{Duration, Instant};

/// Deflates many streams at once. Each result is a whole zlib stream, or `None` to leave that one to
/// the CPU. No stream is used before it has been inflated and compared.
pub trait BatchDeflater {
    fn deflate(&mut self, streams: &[&[u8]]) -> Vec<Option<Vec<u8>>>;
    /// How many streams so far inflated to their input, and whether one did not: then it must make no more.
    fn checked(&mut self, _right: u64, _wrong: bool) {}
    /// Whether it has given up, as after a GPU error: it will make no more streams.
    fn closed(&self) -> bool;
}

/// Makes the deflater, on the deflate thread, when a save first wants one.
type Open =
    Arc<dyn Fn() -> std::result::Result<Box<dyn BatchDeflater>, String> + Send + Sync + 'static>;

/// Fewer chunks than this cost the GPU more than they cost the CPU.
const FEWEST: usize = 8;
/// How long a batch waits to fill while no one waits for its writes.
const LINGER: Duration = Duration::from_millis(20);
/// The deflater and the buffers are given back after this long without a batch.
const IDLE: Duration = Duration::from_secs(10);

/// A batch's zlib streams by write sequence number; what is missing is the writer's to deflate.
pub(super) type Deflated = Arc<OnceLock<HashMap<u64, Vec<u8>>>>;

/// Raw NBT buffers, used again from one batch to the next.
type Spare = Arc<Mutex<Vec<Vec<u8>>>>;

/// The way to a world's deflate thread, which ends once nothing holds one.
struct Deflate {
    jobs: mpsc::SyncSender<Job>,
    ready: Arc<AtomicBool>,
    spare: Spare,
    /// Each batch on its way holds one more.
    batches: Arc<()>,
}

/// A batch on its way to the deflater. The writer waits for `out`, so dropping the job settles it.
struct Job {
    raws: Vec<(u64, Vec<u8>)>,
    out: Deflated,
    /// Of [`Deflate::batches`]; none for a job that only asks for the deflater.
    counted: Option<Arc<()>>,
}

impl Job {
    fn new() -> Self {
        Self {
            raws: Vec::new(),
            out: Default::default(),
            counted: None,
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        let _ = self.out.set(HashMap::new());
    }
}

/// A batch's streams on their way to the check.
struct Made {
    job: Job,
    streams: Vec<Option<Vec<u8>>>,
}

/// What the check thread found, for the deflater.
#[derive(Default)]
struct Verdict {
    right: AtomicU64,
    wrong: AtomicBool,
    /// Batches handed to the check that it has no verdict on yet.
    checking: AtomicUsize,
}

impl Verdict {
    fn tell(&self, deflater: &mut dyn BatchDeflater) {
        let wrong = self.wrong.load(Ordering::Acquire);
        deflater.checked(self.right.load(Ordering::Acquire), wrong);
    }
}

impl SaveDir {
    /// Deflate this folder's chunk records `batch` at a time with what `open` makes. Set before
    /// this folder saves.
    pub fn deflate_in_batches(
        &mut self,
        batch: usize,
        open: impl Fn() -> std::result::Result<Box<dyn BatchDeflater>, String> + Send + Sync + 'static,
    ) {
        self.batching = Some(Batching {
            batch,
            wanted: Default::default(),
            open: Arc::new(open),
            deflate: Default::default(),
        });
    }

    /// Deflate with `other`'s thread, so that the levels of one world share one deflater. Set before
    /// this folder saves.
    pub fn share_deflater(&mut self, other: &SaveDir) {
        self.batching.clone_from(&other.batching);
    }

    /// Turns the batches on and off for this folder and those that share its deflater; `None` if it has none.
    pub fn batch_switch(&self) -> Option<BatchSwitch> {
        (self.batching.as_ref()).map(|batching| BatchSwitch(batching.wanted.clone()))
    }
}

/// Whether saves are deflated in batches. Off at first: the saves of play are too few to be worth the
/// deflater's memory and the time it takes from the renderer.
pub struct BatchSwitch(Arc<AtomicBool>);

impl BatchSwitch {
    /// Turned off, what is already on its way still goes in batches.
    pub fn set(&self, on: bool) {
        self.0.store(on, Ordering::Release);
    }
}

#[derive(Clone)]
pub(super) struct Batching {
    batch: usize,
    wanted: Arc<AtomicBool>,
    open: Open,
    /// Started by the first folder that saves; None if it can't be.
    deflate: Arc<OnceLock<Option<Deflate>>>,
}

impl Batching {
    /// Whether saves go in batches, or some are still on their way in one. The switch alone is not
    /// enough: without a deflater, or with a codec it does not make, the CPU saves them.
    pub(super) fn is_on(&self) -> bool {
        let Some(deflate) = self.deflate.get().and_then(Option::as_ref) else {
            return false;
        };
        Arc::strong_count(&deflate.batches) > 1
            || self.wanted.load(Ordering::Acquire)
                && deflate.ready.load(Ordering::Acquire)
                && Compression::selected() == Compression::Zlib
    }

    fn thread(&self) -> Option<&Deflate> {
        self.deflate
            .get_or_init(|| {
                let spare = Spare::default();
                let ready = Arc::new(AtomicBool::new(false));
                // One batch waits while another deflates and the next is encoded.
                let (jobs, take) = mpsc::sync_channel(1);
                let (buffers, open, is_ready) = (spare.clone(), self.open.clone(), ready.clone());
                std::thread::Builder::new()
                    .name("horizon-save-deflate".into())
                    .spawn(move || deflate(&open, take, &is_ready, &buffers))
                    .ok()?;
                Some(Deflate {
                    jobs,
                    ready,
                    spare,
                    batches: Default::default(),
                })
            })
            .as_ref()
    }

    /// Where to send submissions so that they reach `writer` with their batches deflating; `writer`
    /// itself if the thread can't start.
    pub(super) fn start(self, writer: mpsc::Sender<Submission>) -> mpsc::Sender<Submission> {
        let (send, receive) = mpsc::channel();
        let to = writer.clone();
        // Encoding a record can enter a wasm mod, which needs the guest stack.
        match horizon_guest_stack::spawn("horizon-save-encoder".into(), move || {
            self.encode(receive, to);
        }) {
            Ok(_) => send,
            Err(_) => writer,
        }
    }

    fn encode(self, from: mpsc::Receiver<Submission>, writer: mpsc::Sender<Submission>) {
        let (mut next, mut on) = (None, false);
        loop {
            let waiting = next.take().or_else(|| from.try_recv().ok());
            // Turned off, the batches end once nothing waits.
            on &= waiting.is_some();
            let Some(first) = waiting.or_else(|| from.recv().ok()) else {
                break;
            };
            on |= self.wanted.load(Ordering::Acquire);
            let deflate = (on && batchable(&first)).then(|| self.thread()).flatten();
            let ready = deflate.is_some_and(|d| d.ready.load(Ordering::Acquire));
            let Some(Deflate {
                jobs,
                ready,
                spare,
                batches: counter,
            }) = deflate.filter(|_| ready)
            else {
                // Ask for the deflater; the CPU saves until it is there.
                if let Some(deflate) = deflate {
                    let _ = deflate.jobs.try_send(Job::new());
                }
                if writer.send(first).is_err() {
                    break;
                }
                continue;
            };
            let mut count = first.batch.1.len();
            let mut group = vec![first];
            let deadline = Instant::now() + LINGER;
            while count < self.batch && group.last().is_some_and(|s| s.reply.is_none()) {
                match from.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                    Ok(more) if batchable(&more) => {
                        count += more.batch.1.len();
                        group.push(more);
                    }
                    Ok(other) => {
                        next = Some(other);
                        break;
                    }
                    Err(_) => break,
                }
            }
            let records: Vec<(u64, Record)> = group
                .iter()
                .flat_map(|s| &s.batch.1)
                .filter(|(_, record, ..)| !record.deletes())
                .map(|(_, record, sequence, _)| (*sequence, record.clone()))
                .collect();
            let batches: Vec<_> = records
                .chunks(self.batch)
                .filter(|batch| batch.len() >= FEWEST)
                .map(|batch| {
                    let mut job = Job::new();
                    job.counted = Some(counter.clone());
                    (job, batch)
                })
                .collect();
            let slots: Vec<Deflated> = batches.iter().map(|(job, _)| job.out.clone()).collect();
            let mut gone = false;
            for mut submission in group {
                submission.deflated.clone_from(&slots);
                gone |= writer.send(submission).is_err();
            }
            if gone {
                break;
            }
            for (mut job, batch) in batches {
                job.raws = raw(batch, spare);
                if jobs.send(job).is_err() {
                    ready.store(false, Ordering::Release);
                }
            }
        }
    }
}

/// Whether a submission's records may be deflated ahead of the writer.
fn batchable(submission: &Submission) -> bool {
    submission.batch.0 == Folder::Region
        && submission.together.is_none()
        && Compression::selected() == Compression::Zlib
}

/// Each record's NBT, made on the save pool. One that fails is left out, for the writer to report.
fn raw(records: &[(u64, Record)], spare: &Spare) -> Vec<(u64, Vec<u8>)> {
    let records: Arc<[(u64, Record)]> = records.into();
    let slots: Arc<Vec<OnceLock<(u64, Vec<u8>)>>> =
        Arc::new(records.iter().map(|_| OnceLock::new()).collect());
    let (from, to, spare) = (records.clone(), slots.clone(), spare.clone());
    super::compression_pool::pool().run(records.len(), move |i| {
        let (sequence, record) = &from[i];
        let mut bytes = spare
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pop()
            .unwrap_or_default();
        bytes.clear();
        let written = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            record.ensure_saveable().is_ok()
                && matches!(
                    record.bytes_into(Limits::chunks(), Folder::Region, &mut bytes),
                    Ok(true)
                )
        }));
        if written.unwrap_or(false) {
            let _ = to[i].set((*sequence, bytes));
        }
    });
    // `run` has dropped the closure, so the slots are ours again.
    let slots = Arc::try_unwrap(slots).unwrap_or_default();
    slots.into_iter().filter_map(OnceLock::into_inner).collect()
}

fn deflate(open: &Open, jobs: mpsc::Receiver<Job>, ready: &AtomicBool, spare: &Spare) {
    let verdict = Verdict::default();
    let mut deflater = None;
    std::thread::scope(|scope| {
        // One batch waits while another is checked and the next deflates.
        let (made, take) = mpsc::sync_channel(1);
        match std::thread::Builder::new()
            .name("horizon-save-check".into())
            .spawn_scoped(scope, || check(take, &verdict, spare))
        {
            Ok(_) => make(
                open,
                &jobs,
                ready,
                spare,
                &mut deflater,
                &verdict,
                made,
                IDLE,
            ),
            Err(why) => log::warn!("Horizon: chunks are compressed on the CPU: {why}"),
        }
        ready.store(false, Ordering::Release);
    });
    // The last batches' checks have ended too.
    if let Some(deflater) = &mut deflater {
        verdict.tell(&mut **deflater);
    }
}

fn make(
    open: &Open,
    jobs: &mpsc::Receiver<Job>,
    ready: &AtomicBool,
    spare: &Spare,
    deflater: &mut Option<Box<dyn BatchDeflater>>,
    verdict: &Verdict,
    to: mpsc::SyncSender<Made>,
    idle: Duration,
) {
    loop {
        let job = match jobs.recv_timeout(idle) {
            Ok(job) => job,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                // Kept while a batch is checked: dropped, it would never hear of a wrong stream.
                if verdict.checking.load(Ordering::Acquire) > 0 {
                    continue;
                }
                ready.store(false, Ordering::Release);
                if let Some(mut idle) = deflater.take() {
                    verdict.tell(&mut *idle);
                }
                *spare
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Vec::new();
                continue;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        };
        let deflater = match deflater {
            Some(deflater) => deflater,
            None => match open() {
                Ok(made) => deflater.insert(made),
                Err(why) => {
                    log::warn!("Horizon: chunks are compressed on the CPU: {why}");
                    return;
                }
            },
        };
        ready.store(true, Ordering::Release);
        if job.raws.is_empty() {
            continue;
        }
        verdict.tell(&mut **deflater);
        let inputs: Vec<&[u8]> = job.raws.iter().map(|(_, raw)| &raw[..]).collect();
        let streams = deflater.deflate(&inputs);
        verdict.checking.fetch_add(1, Ordering::Relaxed);
        if to.send(Made { job, streams }).is_err() {
            return;
        }
        // What it made is still checked. Making nothing does not stop it: the records may all be too long.
        if deflater.closed() {
            log::warn!("Horizon: chunks are compressed on the CPU: the deflater stopped");
            return;
        }
    }
}

/// Inflates every stream and compares it with its NBT before the writer gets it: a save can replace the
/// only copy of a chunk. After one mismatch no batch passes, and the writer deflates them itself.
fn check(made: mpsc::Receiver<Made>, verdict: &Verdict, spare: &Spare) {
    for Made { mut job, streams } in made {
        let expected = streams.iter().flatten().count();
        let raws = std::mem::take(&mut job.raws);
        let work = Arc::new((raws, streams, AtomicUsize::new(0)));
        let from = work.clone();
        super::compression_pool::pool().run(work.0.len(), move |i| {
            let (raws, streams, right) = &*from;
            // Only a stream seen to be right counts.
            if let Some(stream) = &streams[i]
                && horizon_gpu_deflate::inflates_to(&raws[i].1, stream)
            {
                right.fetch_add(1, Ordering::Relaxed);
            }
        });
        // `run` has dropped the closure, so the batch is ours again.
        let Some((raws, streams, right)) = Arc::into_inner(work) else {
            continue;
        };
        if right.into_inner() != expected {
            log::error!("Horizon: a chunk compressed on the GPU does not inflate to itself");
            verdict.wrong.store(true, Ordering::Release);
        }
        let wrong = verdict.wrong.load(Ordering::Acquire);
        if !wrong {
            (verdict.right).fetch_add(expected as u64, Ordering::Release);
        }
        verdict.checking.fetch_sub(1, Ordering::Release);
        if wrong {
            continue;
        }
        let results = raws.iter().zip(streams);
        let results = results.filter_map(|((sequence, _), z)| Some((*sequence, z?)));
        let _ = job.out.set(results.collect());
        let mut spare = spare
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        spare.extend(
            (raws.into_iter().map(|(_, raw)| raw))
                .filter(|raw| raw.capacity() <= horizon_world::region::RETAINED_DECODE_BYTES),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deflates every other stream and leaves the rest to the writer.
    struct Half(Arc<AtomicUsize>);

    impl BatchDeflater for Half {
        fn deflate(&mut self, streams: &[&[u8]]) -> Vec<Option<Vec<u8>>> {
            self.0.fetch_add(1, Ordering::Relaxed);
            (streams.iter().enumerate())
                .map(|(i, raw)| (i % 2 == 0).then(|| Compression::Zlib.encode(raw).unwrap()))
                .collect()
        }
        fn closed(&self) -> bool {
            false
        }
    }

    #[test]
    fn batched_saves_keep_the_latest_record_of_every_chunk() {
        let _codec = super::super::compression_pool::holding_selected_codec();
        let dir = tempfile::tempdir().unwrap();
        let mut save = SaveDir::new(dir.path().to_path_buf(), LevelShape::OVERWORLD);
        let batches = Arc::new(AtomicUsize::new(0));
        let counted = batches.clone();
        save.deflate_in_batches(16, move || Ok(Box::new(Half(counted.clone()))));
        let switch = save.batch_switch().unwrap();
        let records = |version: i32| {
            (0..40)
                .map(|x| {
                    let root = NamedTag {
                        name: Default::default(),
                        tag: Tag::compound([("version", Tag::Int(version + x))]),
                    };
                    ((x, 0), Some(root))
                })
                .collect::<Vec<_>>()
        };
        // Nothing goes to the deflater while it is off.
        let mut version = 0;
        save.write_records("region", records(version), false)
            .unwrap();
        save.flush().unwrap();
        assert!(save.batching.as_ref().unwrap().deflate.get().is_none());
        // The first saves are the CPU's, while the deflater opens.
        switch.set(true);
        while batches.load(Ordering::Relaxed) == 0 {
            version += 100;
            save.write_records("region", records(version), false)
                .unwrap();
            version += 100;
            save.write_records("region", records(version), false)
                .unwrap();
            save.flush().unwrap();
            assert!(version < 100_000, "no batch reached the deflater");
        }
        drop(save);
        for x in 0..40 {
            let path = dir.path().join(format!("region/r.{}.0.mca", x >> 5));
            let record = RegionFile::open(&path)
                .unwrap()
                .read(ChunkPos::new(x, 0))
                .unwrap()
                .unwrap();
            let root = record.nbt(Limits::saved()).unwrap();
            assert_eq!(root.tag.get("version"), Some(&Tag::Int(version + x)));
        }
    }

    /// Right streams for a while, then one with a flipped bit in every batch.
    struct Bad(Arc<AtomicUsize>, Arc<AtomicBool>);

    impl BatchDeflater for Bad {
        fn deflate(&mut self, streams: &[&[u8]]) -> Vec<Option<Vec<u8>>> {
            if self.1.load(Ordering::Relaxed) {
                return vec![None; streams.len()];
            }
            let bad = self.0.fetch_add(1, Ordering::Relaxed) >= 2;
            let encode = |raw: &&[u8]| Compression::Zlib.encode(raw).unwrap();
            let mut made: Vec<_> = streams.iter().map(encode).map(Some).collect();
            if let Some(last) = made.last_mut().and_then(Option::as_mut).filter(|_| bad) {
                let middle = last.len() / 2;
                last[middle] ^= 4;
            }
            made
        }
        fn checked(&mut self, _: u64, wrong: bool) {
            self.1.fetch_or(wrong, Ordering::Relaxed);
        }
        fn closed(&self) -> bool {
            self.1.load(Ordering::Relaxed)
        }
    }

    #[test]
    fn a_wrong_stream_never_reaches_a_region_file_and_stops_the_deflater() {
        let _codec = super::super::compression_pool::holding_selected_codec();
        let dir = tempfile::tempdir().unwrap();
        let mut save = SaveDir::new(dir.path().to_path_buf(), LevelShape::OVERWORLD);
        let (batches, stopped) = (
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicBool::new(false)),
        );
        let (counted, told) = (batches.clone(), stopped.clone());
        save.deflate_in_batches(16, move || Ok(Box::new(Bad(counted.clone(), told.clone()))));
        save.batch_switch().unwrap().set(true);
        let mut version = 0;
        while !stopped.load(Ordering::Relaxed) {
            version += 100;
            let records = (0..40).map(|x| {
                let root = NamedTag {
                    name: Default::default(),
                    tag: Tag::compound([("version", Tag::Int(version + x))]),
                };
                ((x, 0), Some(root))
            });
            save.write_records("region", records.collect(), false)
                .unwrap();
            save.flush().unwrap();
            assert!(version < 1_000_000, "the wrong stream was not reported");
            for x in 0..40 {
                let path = dir.path().join(format!("region/r.{}.0.mca", x >> 5));
                let mut region = RegionFile::open(&path).unwrap();
                let record = region.read(ChunkPos::new(x, 0)).unwrap().unwrap();
                let root = record.nbt(Limits::saved()).unwrap();
                assert_eq!(root.tag.get("version"), Some(&Tag::Int(version + x)));
            }
        }
        assert!(batches.load(Ordering::Relaxed) >= 3);
    }

    /// Leaves inputs over the GPU deflater's limit to the writer, as it does, and counts what it makes.
    struct Limited(Arc<AtomicUsize>, Arc<AtomicUsize>);

    impl BatchDeflater for Limited {
        fn deflate(&mut self, streams: &[&[u8]]) -> Vec<Option<Vec<u8>>> {
            let fits = |raw: &&[u8]| raw.len() <= horizon_gpu_deflate::Deflater::LARGEST;
            let made: Vec<_> = (streams.iter())
                .map(|raw| fits(raw).then(|| Compression::Zlib.encode(raw).unwrap()))
                .collect();
            let count = made.iter().flatten().count();
            self.1.fetch_add(count, Ordering::Release);
            self.0.fetch_add(1, Ordering::Release);
            made
        }
        fn closed(&self) -> bool {
            false
        }
    }

    #[test]
    fn a_batch_of_oversized_records_leaves_the_deflater_running() {
        let _codec = super::super::compression_pool::holding_selected_codec();
        let dir = tempfile::tempdir().unwrap();
        let mut save = SaveDir::new(dir.path().to_path_buf(), LevelShape::OVERWORLD);
        let (batches, made) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (counted, streams) = (batches.clone(), made.clone());
        save.deflate_in_batches(16, move || {
            Ok(Box::new(Limited(counted.clone(), streams.clone())))
        });
        save.batch_switch().unwrap().set(true);
        let write = |save: &mut SaveDir, bytes: usize| {
            let records = (0..16).map(|x| {
                let root = NamedTag {
                    name: Default::default(),
                    tag: Tag::compound([("data", Tag::ByteArray(vec![0; bytes]))]),
                };
                ((x, 0), Some(root))
            });
            save.write_records("region", records.collect(), false)
                .unwrap();
            save.flush().unwrap();
        };
        // Until the deflater is open.
        for _ in 0..10_000 {
            if batches.load(Ordering::Acquire) > 0 {
                break;
            }
            write(&mut save, 16);
        }
        let opened = batches.load(Ordering::Acquire);
        assert!(opened > 0, "no batch reached the deflater");
        write(&mut save, horizon_gpu_deflate::Deflater::LARGEST);
        assert!(batches.load(Ordering::Acquire) > opened);
        let before = made.load(Ordering::Acquire);
        write(&mut save, 16);
        assert_eq!(made.load(Ordering::Acquire), before + 16);
    }

    /// Forty small chunks, waited for unless `wait` is false.
    fn save_forty(save: &mut SaveDir, wait: bool) {
        let records = (0..40).map(|x| {
            let root = NamedTag {
                name: Default::default(),
                tag: Tag::compound([("x", Tag::Int(x))]),
            };
            ((x, 0), Some(root))
        });
        save.write_records("region", records.collect(), false)
            .unwrap();
        if wait {
            save.flush().unwrap();
        }
    }

    /// Saves until `done`, for what the deflate and check threads do in their own time.
    fn save_until(save: &mut SaveDir, done: impl Fn(&SaveDir) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !done(save) {
            assert!(Instant::now() < deadline);
            save_forty(save, true);
        }
    }

    #[test]
    fn a_deflater_that_cannot_open_leaves_the_usual_write_limit() {
        let _codec = super::super::compression_pool::holding_selected_codec();
        let dir = tempfile::tempdir().unwrap();
        let mut save = SaveDir::new(dir.path().to_path_buf(), LevelShape::OVERWORLD);
        let opens = Arc::new(AtomicUsize::new(0));
        let counted = opens.clone();
        save.deflate_in_batches(16, move || {
            counted.fetch_add(1, Ordering::Release);
            Err("no GPU".into())
        });
        save.batch_switch().unwrap().set(true);
        assert_eq!(save.most_chunk_writes(), 512);
        save_until(&mut save, |_| opens.load(Ordering::Acquire) > 0);
        assert_eq!(save.most_chunk_writes(), 512);
    }

    #[test]
    fn only_a_zlib_save_raises_the_write_limit() {
        let _codec = super::super::compression_pool::SELECTED_CODEC
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let dir = tempfile::tempdir().unwrap();
        let mut save = SaveDir::new(dir.path().to_path_buf(), LevelShape::OVERWORLD);
        let batches = Arc::new(AtomicUsize::new(0));
        let counted = batches.clone();
        save.deflate_in_batches(16, move || Ok(Box::new(Half(counted.clone()))));
        save.batch_switch().unwrap().set(true);
        assert!(Compression::configure("lz4"));
        save_forty(&mut save, true);
        let other = save.most_chunk_writes();
        assert!(Compression::configure("deflate"));
        save_until(&mut save, |_| batches.load(Ordering::Acquire) > 0);
        let zlib = save.most_chunk_writes();
        // Changed while the deflater is open.
        assert!(Compression::configure("lz4"));
        save_until(&mut save, |save| save.most_chunk_writes() == 512);
        assert!(Compression::configure("deflate"));
        assert_eq!((other, zlib), (512, 4096));
    }

    /// Held up by the test in the middle of a batch, and closed if it says so.
    struct Held {
        gate: Arc<Mutex<bool>>,
        entered: Arc<AtomicUsize>,
        closed: bool,
    }

    impl BatchDeflater for Held {
        fn deflate(&mut self, streams: &[&[u8]]) -> Vec<Option<Vec<u8>>> {
            self.entered.fetch_add(1, Ordering::Release);
            self.closed = *self.gate.lock().unwrap();
            (streams.iter())
                .map(|raw| Some(Compression::Zlib.encode(raw).unwrap()))
                .collect()
        }
        fn closed(&self) -> bool {
            self.closed
        }
    }

    #[test]
    fn a_batch_on_its_way_keeps_the_write_limit_until_it_is_done() {
        let _codec = super::super::compression_pool::holding_selected_codec();
        for close in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let mut save = SaveDir::new(dir.path().to_path_buf(), LevelShape::OVERWORLD);
            let (gate, entered) = (Arc::new(Mutex::new(false)), Arc::new(AtomicUsize::new(0)));
            let (held, count) = (gate.clone(), entered.clone());
            save.deflate_in_batches(64, move || {
                Ok(Box::new(Held {
                    gate: held.clone(),
                    entered: count.clone(),
                    closed: false,
                }))
            });
            let switch = save.batch_switch().unwrap();
            switch.set(true);
            save_until(&mut save, |_| entered.load(Ordering::Acquire) > 0);
            let mut closes = gate.lock().unwrap();
            *closes = close;
            let before = entered.load(Ordering::Acquire);
            save_forty(&mut save, false);
            let deadline = Instant::now() + Duration::from_secs(30);
            while entered.load(Ordering::Acquire) == before {
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
            if !close {
                switch.set(false);
            }
            assert_eq!(save.most_chunk_writes(), 4096, "{close}");
            drop(closes);
            save.flush().unwrap();
            // Closed midway, it stays off with the switch still on.
            save_until(&mut save, |save| save.most_chunk_writes() == 512);
        }
    }

    /// Records whether it was told of a wrong stream, and makes nothing else.
    struct Garbage(Arc<AtomicBool>);

    impl BatchDeflater for Garbage {
        fn deflate(&mut self, streams: &[&[u8]]) -> Vec<Option<Vec<u8>>> {
            streams.iter().map(|_| Some(vec![0; 8])).collect()
        }
        fn checked(&mut self, _: u64, wrong: bool) {
            self.0.fetch_or(wrong, Ordering::Release);
        }
        fn closed(&self) -> bool {
            false
        }
    }

    #[test]
    fn a_check_that_outlasts_the_idle_time_still_reaches_the_deflater() {
        let told = Arc::new(AtomicBool::new(false));
        let heard = told.clone();
        let open: Open = Arc::new(move || Ok(Box::new(Garbage(heard.clone()))));
        let (jobs, take) = mpsc::sync_channel(1);
        let (made, checks) = mpsc::sync_channel(1);
        let (verdict, spare) = (Verdict::default(), Spare::default());
        let ready = AtomicBool::new(false);
        let idle = Duration::from_millis(20);
        std::thread::scope(|scope| {
            let (verdict, spare) = (&verdict, &spare);
            let (open, ready) = (&open, &ready);
            scope.spawn(move || {
                let mut deflater = None;
                make(
                    open,
                    &take,
                    ready,
                    spare,
                    &mut deflater,
                    verdict,
                    made,
                    idle,
                );
            });
            let mut job = Job::new();
            job.raws = vec![(0, vec![1; 100])];
            jobs.send(job).unwrap();
            // Many idle times go by before the check gets to the batch.
            std::thread::sleep(idle * 20);
            scope.spawn(move || check(checks, verdict, spare));
            let deadline = Instant::now() + Duration::from_secs(10);
            while !told.load(Ordering::Acquire) && Instant::now() < deadline {
                std::thread::sleep(idle);
            }
            drop(jobs);
        });
        assert!(told.load(Ordering::Acquire));
    }
}
