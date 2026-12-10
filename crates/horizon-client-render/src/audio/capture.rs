//! Explicit capture of Horizon's own final output mix to a WAV file, for the
//! control socket's `audio record` commands: the callback hands finished f32
//! frames to a bounded ring (no file I/O, no allocation, no blocking), a
//! writer thread turns them into 32-bit float WAV, and a writer that falls
//! behind fails the capture instead of dropping or corrupting audio.
use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// The most audio data a 44-byte RIFF header can size: the RIFF chunk size
/// (`36 + data`) must fit a `u32`, which is the tighter of the two fields.
pub const MAX_DATA_BYTES: u64 = u32::MAX as u64 - 36;
/// The writer fell behind its ring (`Producer::push` overflow).
const ERR_OVERFLOW: u8 = 1;
/// A failure with a detailed reason kept in [`Producer::error`].
const ERR_OTHER: u8 = 2;
/// The overflow reason, reported from the lock-free kind when no detailed
/// string was kept.
const OVERFLOW_MESSAGE: &str = "audio capture overflowed: the WAV writer fell behind";

/// Seconds of finished mix the ring holds before the writer is behind.
const RING_SECONDS: u64 = 2;
/// The smallest ring, in frames, whatever the output rate.
const RING_MIN_FRAMES: u64 = 8192;

/// One capture's outcome, as its writer thread reports it.
#[derive(Clone, Debug, PartialEq)]
pub struct WriterOutcome {
    pub frames_written: u64,
    pub bytes_written: u64,
    pub error: Option<String>,
}

/// The bounded handoff between the output callback and the writer thread:
/// a preallocated sample ring with monotonic read/write counters. The
/// producer never waits: a full ring fails the capture (see
/// [`Producer::fail`]) and the callback stops feeding it, so the audio
/// plays on untouched while the writer drains what it has and finalizes.
pub struct Producer {
    // Sample slots hold f32 bits, so the callback writes through `&self`
    // with no lock and no unsafe code; relaxed is enough under the
    // head/tail counters' acquire/release pairing.
    buf: Vec<AtomicU32>,
    mask: usize,
    channels: u16,
    sample_rate: u32,
    head: AtomicU64,
    tail: AtomicU64,
    frames_pushed: AtomicU64,
    /// Frames the writer thread has actually written to the file.
    frames_written: AtomicU64,
    closed: AtomicBool,
    failed: AtomicBool,
    finished: AtomicBool,
    /// Which failure happened first, claimed lock-free so the output
    /// callback never blocks on `error`.
    error_kind: AtomicU8,
    error: Mutex<Option<String>>,
}

impl Producer {
    /// A ring holding `capacity_frames` frames (rounded up to a power of two).
    pub fn new(sample_rate: u32, channels: u16, capacity_frames: u64) -> Self {
        let samples = (capacity_frames.max(1) * u64::from(channels.max(1)))
            .next_power_of_two()
            .max(2);
        Self {
            mask: (samples - 1) as usize,
            buf: (0..samples).map(|_| AtomicU32::new(0)).collect(),
            channels: channels.max(1),
            sample_rate,
            head: AtomicU64::new(0),
            tail: AtomicU64::new(0),
            frames_pushed: AtomicU64::new(0),
            frames_written: AtomicU64::new(0),
            closed: AtomicBool::new(false),
            failed: AtomicBool::new(false),
            finished: AtomicBool::new(false),
            error_kind: AtomicU8::new(0),
            error: Mutex::new(None),
        }
    }
    /// The ring for an output of `channels` at `sample_rate`: a few seconds.
    pub fn for_output(sample_rate: u32, channels: u16) -> Self {
        let frames = (u64::from(sample_rate) * RING_SECONDS).max(RING_MIN_FRAMES);
        Self::new(sample_rate, channels, frames)
    }
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
    pub fn channels(&self) -> u16 {
        self.channels
    }
    pub fn is_failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }
    /// Whether the writer thread has finalized the file and will write no more.
    pub fn is_finished(&self) -> bool {
        self.finished.load(Ordering::Acquire)
    }
    pub fn frames_pushed(&self) -> u64 {
        self.frames_pushed.load(Ordering::Relaxed)
    }
    /// Frames the writer thread has written to the file so far.
    pub fn frames_written(&self) -> u64 {
        self.frames_written.load(Ordering::Relaxed)
    }
    pub fn error(&self) -> Option<String> {
        let detailed = match self.error.lock() {
            Ok(error) => error.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        };
        detailed.or_else(|| match self.error_kind.load(Ordering::Acquire) {
            ERR_OVERFLOW => Some(OVERFLOW_MESSAGE.to_owned()),
            ERR_OTHER => Some("audio capture failed".to_owned()),
            _ => None,
        })
    }
    /// Claims the failure kind lock-free (the first failure wins), so
    /// reporting one never blocks the real-time output callback.
    fn fail_kind(&self, kind: u8, reason: Option<String>) {
        let won = self
            .error_kind
            .compare_exchange(0, kind, Ordering::AcqRel, Ordering::Acquire)
            .is_ok();
        self.failed.store(true, Ordering::Release);
        // Only the failure that claimed the kind keeps its detailed reason,
        // and only when the mutex is free, without waiting for it: the kind
        // above still reports a failure when it is not.
        if won
            && let Some(reason) = reason
            && let Ok(mut error) = self.error.try_lock()
            && error.is_none()
        {
            *error = Some(reason);
        }
    }
    /// Fails the capture with `reason` (the first reason wins): the callback
    /// stops feeding the ring and the writer finalizes what it already has.
    /// Never blocks: a contended error mutex keeps only the failure kind.
    pub fn fail(&self, reason: impl Into<String>) {
        self.fail_kind(ERR_OTHER, Some(reason.into()));
    }
    /// Fails the capture as overflowed, with no lock taken at all.
    #[cfg_attr(not(any(feature = "audio", test)), allow(dead_code))]
    fn fail_overflow(&self) {
        self.fail_kind(ERR_OVERFLOW, None);
    }
    /// No more frames are coming; the writer drains the ring and finalizes.
    pub fn close(&self) {
        self.closed.store(true, Ordering::Release);
    }
    /// Hands one finished output buffer (whole frames) to the writer.
    /// False when the capture has ended: closed, failed, or the ring cannot
    /// hold it (which fails the capture as overflowed, never drops silently).
    #[cfg_attr(not(any(feature = "audio", test)), allow(dead_code))]
    pub fn push(&self, samples: &[f32]) -> bool {
        if samples.is_empty() {
            return true;
        }
        if self.closed.load(Ordering::Acquire) || self.is_failed() || self.is_finished() {
            return false;
        }
        let tail = self.tail.load(Ordering::Relaxed);
        let head = self.head.load(Ordering::Acquire);
        let capacity = (self.mask + 1) as u64;
        if samples.len() as u64 > capacity - (tail - head) {
            self.fail_overflow();
            return false;
        }
        let mut at = tail as usize & self.mask;
        let mut rest = samples;
        while !rest.is_empty() {
            let n = rest.len().min(self.mask + 1 - at);
            for (slot, sample) in self.buf[at..at + n].iter().zip(&rest[..n]) {
                slot.store(sample.to_bits(), Ordering::Relaxed);
            }
            at = (at + n) & self.mask;
            rest = &rest[n..];
        }
        self.tail
            .store(tail + samples.len() as u64, Ordering::Release);
        self.frames_pushed.fetch_add(
            samples.len() as u64 / u64::from(self.channels),
            Ordering::Relaxed,
        );
        true
    }
    /// Copies up to `out.len()` queued samples (a whole number of frames)
    /// into `out`; how many it copied.
    fn drain(&self, out: &mut [f32]) -> usize {
        let head = self.head.load(Ordering::Relaxed);
        let tail = self.tail.load(Ordering::Acquire);
        let channels = u64::from(self.channels);
        let queued = ((tail - head) / channels * channels) as usize;
        let n = queued.min(out.len());
        if n == 0 {
            return 0;
        }
        let mut at = head as usize & self.mask;
        let mut done = 0;
        while done < n {
            let take = (n - done).min(self.mask + 1 - at);
            for (sample, slot) in out[done..done + take]
                .iter_mut()
                .zip(&self.buf[at..at + take])
            {
                *sample = f32::from_bits(slot.load(Ordering::Relaxed));
            }
            at = (at + take) & self.mask;
            done += take;
        }
        self.head.store(head + n as u64, Ordering::Release);
        n
    }
    fn queued(&self) -> bool {
        self.tail.load(Ordering::Acquire) != self.head.load(Ordering::Relaxed)
    }
    fn stopping(&self) -> bool {
        self.closed.load(Ordering::Acquire) || self.is_failed()
    }
}

/// The 44-byte RIFF header of a 32-bit float WAV holding `data_bytes` of audio
/// (clamped to [`MAX_DATA_BYTES`], the most the two `u32` sizes can hold).
pub fn wav_header(sample_rate: u32, channels: u16, data_bytes: u64) -> [u8; 44] {
    let channels = u32::from(channels.max(1));
    let block_align = channels * 4;
    let data_bytes = data_bytes.min(MAX_DATA_BYTES);
    let mut h = [0u8; 44];
    h[0..4].copy_from_slice(b"RIFF");
    h[4..8].copy_from_slice(&((36 + data_bytes) as u32).to_le_bytes());
    h[8..12].copy_from_slice(b"WAVE");
    h[12..16].copy_from_slice(b"fmt ");
    h[16..20].copy_from_slice(&16u32.to_le_bytes());
    h[20..22].copy_from_slice(&3u16.to_le_bytes()); // IEEE float
    h[22..24].copy_from_slice(&(channels as u16).to_le_bytes());
    h[24..28].copy_from_slice(&sample_rate.to_le_bytes());
    h[28..32].copy_from_slice(&(sample_rate * block_align).to_le_bytes());
    h[32..34].copy_from_slice(&(block_align as u16).to_le_bytes());
    h[34..36].copy_from_slice(&32u16.to_le_bytes());
    h[36..40].copy_from_slice(b"data");
    h[40..44].copy_from_slice(&(data_bytes as u32).to_le_bytes());
    h
}

/// Encodes `samples` as little-endian float bytes into `out` (cleared first).
pub fn encode_le(samples: &[f32], out: &mut Vec<u8>) {
    out.clear();
    out.reserve_exact(samples.len() * 4);
    for s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
}

/// Starts the writer thread draining `producer` into `file` (whose WAV header
/// the caller has already written as a placeholder). It finalizes the RIFF
/// and data sizes with what it wrote, on close, failure, or its own error.
pub fn spawn_writer(
    file: File,
    producer: Arc<Producer>,
) -> std::io::Result<std::thread::JoinHandle<WriterOutcome>> {
    std::thread::Builder::new()
        .name("audio-capture".into())
        .spawn(move || write_capture(file, &producer, MAX_DATA_BYTES))
}

/// How writing one drained chunk can fail.
enum ChunkFail {
    /// The chunk would pass the RIFF size limit.
    Limit,
    Io(String),
}

/// Writes one drained chunk up to `max_data_bytes`: when the chunk would
/// pass the limit, only the whole frames that fit are written and the
/// capture fails there, instead of writing a header whose `u32` sizes
/// cannot hold what followed them. On a write the producer's written
/// counter (what a running snapshot reports) advances.
fn write_chunk(
    file: &mut File,
    producer: &Producer,
    samples: &[f32],
    bytes: &mut Vec<u8>,
    data_bytes: &mut u64,
    max_data_bytes: u64,
) -> Result<(), ChunkFail> {
    let channels = usize::from(producer.channels());
    let frame_bytes = channels as u64 * 4;
    let fits = ((max_data_bytes - *data_bytes) / frame_bytes) as usize * channels;
    let kept = fits.min(samples.len());
    let truncated = kept < samples.len();
    let samples = &samples[..kept];
    encode_le(samples, bytes);
    if !samples.is_empty() {
        file.write_all(bytes)
            .map_err(|e| ChunkFail::Io(format!("audio capture writer failed: {e}")))?;
        *data_bytes += bytes.len() as u64;
        producer
            .frames_written
            .fetch_add(samples.len() as u64 / channels as u64, Ordering::Relaxed);
    }
    if truncated {
        producer.fail(format!(
            "audio capture reached the RIFF size limit ({max_data_bytes} data bytes); \
             stopping before the WAV header would overflow"
        ));
        return Err(ChunkFail::Limit);
    }
    Ok(())
}

fn write_capture(mut file: File, producer: &Producer, max_data_bytes: u64) -> WriterOutcome {
    let channels = usize::from(producer.channels());
    let mut samples = vec![0.0f32; 4096 * channels];
    let mut bytes: Vec<u8> = Vec::with_capacity(samples.len() * 4);
    let mut data_bytes = 0u64;
    let mut error: Option<String> = None;
    let mut at_limit = false;
    loop {
        let n = producer.drain(&mut samples);
        if n == 0 {
            if producer.stopping() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
            continue;
        }
        match write_chunk(
            &mut file,
            producer,
            &samples[..n],
            &mut bytes,
            &mut data_bytes,
            max_data_bytes,
        ) {
            Ok(()) => {}
            Err(ChunkFail::Limit) => {
                error = producer.error();
                at_limit = true;
                break;
            }
            Err(ChunkFail::Io(reason)) => {
                producer.fail(reason.clone());
                error = Some(reason);
                break;
            }
        }
        if producer.is_failed() && !producer.queued() {
            break;
        }
    }
    // One last drain on failure so the file holds every queued frame.
    if error.is_none() {
        loop {
            let n = producer.drain(&mut samples);
            if n == 0 {
                break;
            }
            match write_chunk(
                &mut file,
                producer,
                &samples[..n],
                &mut bytes,
                &mut data_bytes,
                max_data_bytes,
            ) {
                Ok(()) => {}
                Err(ChunkFail::Limit) => {
                    error = producer.error();
                    at_limit = true;
                    break;
                }
                Err(ChunkFail::Io(reason)) => {
                    error = Some(reason);
                    break;
                }
            }
        }
    }
    let frames_written = producer.frames_written();
    // The header is rewritten whenever the file holds whole chunks up to
    // `data_bytes` (also at the RIFF limit, which wrote only whole frames
    // that fit), so a failed capture still finalizes a valid WAV.
    if (error.is_none() || at_limit)
        && let Err(e) = file.seek(SeekFrom::Start(0)).and_then(|_| {
            file.write_all(&wav_header(
                producer.sample_rate(),
                producer.channels(),
                data_bytes,
            ))
        })
        && error.is_none()
    {
        error = Some(format!(
            "audio capture could not finalize the WAV header: {e}"
        ));
    }
    let _ = file.flush();
    producer.finished.store(true, Ordering::Release);
    WriterOutcome {
        frames_written,
        bytes_written: data_bytes,
        error: error.or_else(|| producer.error()),
    }
}

/// Creates `path` (truncating it) and writes the placeholder WAV header a
/// capture of this format starts with; the writer rewrites its sizes at the end.
/// When writing that header fails, the file this call just created is removed
/// again; when creating it fails, `path` is left alone (it may be a
/// pre-existing file this capture never touched), so callers must not remove
/// it on error either.
pub fn create_wav(path: &Path, sample_rate: u32, channels: u16) -> std::io::Result<File> {
    let mut file = File::create(path)?;
    if let Err(e) = file.write_all(&wav_header(sample_rate, channels, 0)) {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(e);
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_header_and_encoding_are_float_le_with_patched_sizes() {
        // 3 stereo frames: -1, 0, 0.5, 1, -0.25, 2 (independent expectations).
        let samples = [-1.0f32, 0.0, 0.5, 1.0, -0.25, 2.0];
        let mut bytes = Vec::new();
        encode_le(&samples, &mut bytes);
        let expected: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        assert_eq!(bytes, expected);
        let h = wav_header(48_000, 2, bytes.len() as u64);
        assert_eq!(&h[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(h[4..8].try_into().unwrap()), 36 + 24);
        assert_eq!(&h[8..12], b"WAVE");
        assert_eq!(&h[12..16], b"fmt ");
        assert_eq!(u32::from_le_bytes(h[16..20].try_into().unwrap()), 16);
        assert_eq!(
            u16::from_le_bytes(h[20..22].try_into().unwrap()),
            3,
            "IEEE float"
        );
        assert_eq!(u16::from_le_bytes(h[22..24].try_into().unwrap()), 2);
        assert_eq!(u32::from_le_bytes(h[24..28].try_into().unwrap()), 48_000);
        assert_eq!(
            u32::from_le_bytes(h[28..32].try_into().unwrap()),
            48_000 * 8
        );
        assert_eq!(u16::from_le_bytes(h[32..34].try_into().unwrap()), 8);
        assert_eq!(u16::from_le_bytes(h[34..36].try_into().unwrap()), 32);
        assert_eq!(&h[36..40], b"data");
        assert_eq!(u32::from_le_bytes(h[40..44].try_into().unwrap()), 24);
    }

    #[test]
    fn a_full_ring_fails_the_capture_instead_of_dropping() {
        // 4 frames of stereo; no writer drains it.
        let p = Producer::new(48_000, 2, 4);
        assert!(p.push(&[1.0, 2.0, 3.0, 4.0]));
        assert!(
            p.push(&[5.0, 6.0, 7.0, 8.0]),
            "the ring holds 4 frames exactly"
        );
        assert!(!p.push(&[9.0, 10.0]), "a 5th frame overflows");
        assert!(p.is_failed());
        assert!(p.error().unwrap().contains("overflowed"), "{:?}", p.error());
        assert!(!p.push(&[9.0, 10.0]), "a failed capture takes no more");
        assert_eq!(p.frames_pushed(), 4);
    }

    #[test]
    fn the_writer_finalizes_what_was_pushed_then_reports_done() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("take.wav");
        let producer = Arc::new(Producer::for_output(48_000, 2));
        let file = create_wav(&path, 48_000, 2).unwrap();
        let writer = spawn_writer(file, producer.clone()).unwrap();
        let frames = [0.25f32, -0.5, 0.75, -1.0, 0.0, 0.125];
        assert!(producer.push(&frames[..4]));
        assert!(producer.push(&frames[4..]));
        producer.close();
        let outcome = writer.join().unwrap();
        assert_eq!(outcome.error, None);
        assert_eq!(outcome.frames_written, 3);
        assert_eq!(outcome.bytes_written, 24);
        let on_disk = std::fs::read(&path).unwrap();
        assert_eq!(on_disk.len(), 44 + 24);
        assert_eq!(&on_disk[0..4], b"RIFF");
        assert_eq!(
            u32::from_le_bytes(on_disk[4..8].try_into().unwrap()),
            36 + 24
        );
        assert_eq!(u32::from_le_bytes(on_disk[40..44].try_into().unwrap()), 24);
        let expected: Vec<u8> = frames.iter().flat_map(|s| s.to_le_bytes()).collect();
        assert_eq!(&on_disk[44..], expected.as_slice());
        assert!(producer.is_finished());
    }

    #[test]
    fn a_failed_capture_still_finalizes_the_frames_it_wrote() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("overflow.wav");
        let producer = Arc::new(Producer::new(44_100, 1, 4));
        let file = create_wav(&path, 44_100, 1).unwrap();
        let writer = spawn_writer(file, producer.clone()).unwrap();
        assert!(producer.push(&[1.0, 2.0, 3.0, 4.0]));
        // Overflow without waiting for the writer: it may have drained some,
        // so only the failure and a valid, sized header are pinned.
        producer.fail("audio capture overflowed: the WAV writer fell behind");
        let outcome = writer.join().unwrap();
        assert!(outcome.error.unwrap().contains("overflowed"));
        let on_disk = std::fs::read(&path).unwrap();
        assert_eq!(on_disk.len() as u64, 44 + outcome.bytes_written);
        assert_eq!(
            u32::from_le_bytes(on_disk[40..44].try_into().unwrap()) as u64,
            outcome.bytes_written
        );
        assert_eq!(outcome.frames_written * 4, outcome.bytes_written);
    }

    #[test]
    fn an_overflow_is_reported_without_blocking_on_the_error_mutex() {
        // 4 frames of stereo; no writer drains it.
        let p = Producer::new(48_000, 2, 4);
        assert!(p.push(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0]));
        // Hold the detailed-error mutex: the overflowing push (the output
        // callback's path) must fail the capture, not wait for it.
        let held = p.error.lock().unwrap();
        assert!(!p.push(&[9.0, 10.0]));
        assert!(p.is_failed());
        drop(held);
        assert!(p.error().unwrap().contains("overflowed"), "{:?}", p.error());
    }

    #[test]
    fn only_the_first_failure_stores_its_reason() {
        let p = Producer::new(48_000, 2, 4);
        p.fail("first detailed");
        p.fail("second detailed");
        assert_eq!(p.error().as_deref(), Some("first detailed"));
        // An overflow that wins the kind keeps its own report: a later
        // detailed failure must not take its place.
        let p = Producer::new(48_000, 2, 4);
        assert!(p.push(&[1.0; 8]));
        assert!(!p.push(&[9.0, 10.0]), "a 5th frame overflows");
        p.fail("later detailed");
        let error = p.error().unwrap();
        assert!(error.contains("overflowed"), "{error}");
        assert!(!error.contains("later detailed"), "{error}");
    }

    #[test]
    fn a_failed_create_leaves_the_pre_existing_path_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("take.wav");
        // A directory where the file should go: creating it fails without
        // any permission games (which root would not notice).
        std::fs::create_dir(&path).unwrap();
        assert!(create_wav(&path, 48_000, 2).is_err());
        assert!(path.is_dir(), "the pre-existing path must survive");
    }

    #[test]
    fn frames_written_counts_what_the_writer_wrote_not_what_was_pushed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("progress.wav");
        let producer = Arc::new(Producer::new(48_000, 2, 16));
        assert!(producer.push(&[0.5, -0.5, 0.25, -0.25, 1.0, -1.0]));
        assert_eq!(producer.frames_pushed(), 3);
        assert_eq!(producer.frames_written(), 0, "no writer has run");
        let file = create_wav(&path, 48_000, 2).unwrap();
        let writer = spawn_writer(file, producer.clone()).unwrap();
        producer.close();
        let outcome = writer.join().unwrap();
        assert_eq!(outcome.frames_written, 3);
        assert_eq!(producer.frames_written(), 3);
    }

    #[test]
    fn wav_header_at_the_riff_limit_sizes_both_fields_exactly() {
        let h = wav_header(48_000, 2, MAX_DATA_BYTES);
        assert_eq!(u32::from_le_bytes(h[4..8].try_into().unwrap()), u32::MAX);
        assert_eq!(
            u32::from_le_bytes(h[40..44].try_into().unwrap()) as u64,
            MAX_DATA_BYTES
        );
        // Past the limit the header stays consistent rather than wrapping.
        let h = wav_header(48_000, 2, MAX_DATA_BYTES + 8);
        assert_eq!(u32::from_le_bytes(h[4..8].try_into().unwrap()), u32::MAX);
        assert_eq!(
            u32::from_le_bytes(h[40..44].try_into().unwrap()) as u64,
            MAX_DATA_BYTES
        );
    }

    #[test]
    fn the_writer_fails_at_the_riff_limit_instead_of_exceeding_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("limit.wav");
        let producer = Producer::new(48_000, 1, 16);
        let file = create_wav(&path, 48_000, 1).unwrap();
        // 8 mono frames (32 bytes) queued; the limit holds only 4 frames.
        assert!(producer.push(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0]));
        producer.close();
        let outcome = write_capture(file, &producer, 16);
        assert_eq!(outcome.frames_written, 4);
        assert_eq!(outcome.bytes_written, 16);
        assert!(
            outcome
                .error
                .as_deref()
                .unwrap()
                .contains("RIFF size limit"),
            "{outcome:?}"
        );
        let on_disk = std::fs::read(&path).unwrap();
        assert_eq!(on_disk.len(), 44 + 16);
        assert_eq!(
            u32::from_le_bytes(on_disk[4..8].try_into().unwrap()),
            36 + 16
        );
        assert_eq!(u32::from_le_bytes(on_disk[40..44].try_into().unwrap()), 16);
    }
}
