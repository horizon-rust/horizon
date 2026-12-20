//! The graphics driver's pipeline cache, kept between starts.
//!
//! Every pipeline the renderer builds goes through one driver cache ([`shared`]). It is read from
//! `<game home>/cache/pipeline-<adapter>.bin` when the device opens and written back
//! ([`save`]) once the title and the first world frame have built the pipelines, so a later
//! start's pipelines are looked up instead of compiled. A driver with its own disk cache gains
//! little; one without (many mobile drivers) skips most of its pipeline compiles.
//!
//! The file is the driver's own blob behind a header with a checksum: a missing, short, edited
//! or other-adapter file is ignored and the cache starts empty (the driver rejects blobs of
//! another driver version itself). `HORIZON_PIPELINE_CACHE=0` turns the whole thing off.
use sha2::{Digest, Sha256};
use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Mutex, RwLock,
        atomic::{AtomicU64, Ordering},
    },
};

const MAGIC: &[u8; 8] = b"HZPIPEC\0";
const VERSION: u32 = 1;
const HEADER: usize = 8 + 4 + 32;
/// A blob past this is not one a driver wrote.
const MAX_BYTES: usize = 256 << 20;

struct Entry {
    cache: &'static wgpu::PipelineCache,
    path: PathBuf,
    /// The checksum of the payload on disk (or loaded), so an unchanged cache is not rewritten.
    stored: Mutex<Option<[u8; 32]>>,
}

static CURRENT: RwLock<Option<&'static Entry>> = RwLock::new(None);

fn disabled() -> bool {
    std::env::var_os("HORIZON_PIPELINE_CACHE").is_some_and(|v| v == "0")
}

/// The cache pipelines are created with, once a device has opened it ([`install`]).
pub fn shared() -> Option<&'static wgpu::PipelineCache> {
    CURRENT
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .map(|entry| entry.cache)
}

/// Opens the cache of `device`, seeded from the file its adapter's earlier starts left. A
/// device opened again (after a loss) replaces it.
pub fn install(device: &wgpu::Device, info: &wgpu::AdapterInfo) {
    if disabled() {
        return;
    }
    let Some(key) = wgpu::util::pipeline_cache_key(info) else {
        return;
    };
    let path = crate::logging::game_home()
        .join("cache")
        .join(format!("pipeline-{}.bin", file_part(&key)));
    let started = std::time::Instant::now();
    let loaded = read(&path);
    let Some(cache) = horizon_hdr::pipeline_cache_from(
        device,
        Some("Horizon pipeline cache"),
        loaded.as_ref().map(|(payload, _)| payload.as_slice()),
    ) else {
        return;
    };
    log::info!(
        "Horizon: pipeline cache {} ({} KiB, {:?})",
        if loaded.is_some() { "loaded" } else { "empty" },
        loaded.as_ref().map_or(0, |(payload, _)| payload.len() >> 10),
        started.elapsed()
    );
    let entry: &'static Entry = Box::leak(Box::new(Entry {
        cache: Box::leak(Box::new(cache)),
        path,
        stored: Mutex::new(loaded.map(|(_, sum)| sum)),
    }));
    *CURRENT.write().unwrap_or_else(|e| e.into_inner()) = Some(entry);
}

/// Writes the cache when the pipelines built since it was read changed it. On a thread of its
/// own: the pipelines are built by then, and a frame does not wait for the disk.
pub fn save() {
    let Some(entry) = *CURRENT.read().unwrap_or_else(|e| e.into_inner()) else {
        return;
    };
    let pending = horizon_core::background_writes::begin();
    let _ = std::thread::Builder::new()
        .name("Pipeline cache".into())
        .spawn(move || {
            let _pending = pending;
            let Some(payload) = entry.cache.get_data().filter(|d| !d.is_empty() && d.len() <= MAX_BYTES)
            else {
                return;
            };
            let sum: [u8; 32] = Sha256::digest(&payload).into();
            let mut stored = entry.stored.lock().unwrap_or_else(|e| e.into_inner());
            if *stored == Some(sum) {
                return;
            }
            match write(&entry.path, &payload, sum) {
                Ok(()) => {
                    *stored = Some(sum);
                    log::info!("Horizon: pipeline cache saved ({} KiB)", payload.len() >> 10);
                }
                Err(e) => log::debug!("Horizon: pipeline cache not saved: {e}"),
            }
        });
}

/// An adapter key as a file name part.
fn file_part(key: &str) -> String {
    key.chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '.' { c } else { '_' })
        .take(120)
        .collect()
}

/// `payload` and its checksum from the file at `path`, or `None` for anything that is not
/// exactly what [`write`] made.
fn read(path: &Path) -> Option<(Vec<u8>, [u8; 32])> {
    decode(&std::fs::read(path).ok()?)
}

fn decode(bytes: &[u8]) -> Option<(Vec<u8>, [u8; 32])> {
    if bytes.len() <= HEADER || bytes.len() > MAX_BYTES + HEADER || &bytes[..8] != MAGIC {
        return None;
    }
    if bytes[8..12] != VERSION.to_le_bytes() {
        return None;
    }
    let payload = &bytes[HEADER..];
    let sum: [u8; 32] = Sha256::digest(payload).into();
    (bytes[12..HEADER] == sum).then(|| (payload.to_vec(), sum))
}

fn encode(payload: &[u8], sum: [u8; 32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(HEADER + payload.len());
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(&VERSION.to_le_bytes());
    bytes.extend_from_slice(&sum);
    bytes.extend_from_slice(payload);
    bytes
}

/// Atomically: a staging file beside it, then a rename, so a reader never sees half a file.
fn write(path: &Path, payload: &[u8], sum: [u8; 32]) -> std::io::Result<()> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    let tmp = parent.join(format!(
        ".pipeline-{}.{}.tmp",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(&encode(payload, sum))?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_blob_reads_back_and_anything_else_does_not() {
        let dir = std::env::temp_dir().join(format!("horizon-pipeline-cache-{}", std::process::id()));
        let path = dir.join("cache").join("pipeline-x.bin");
        assert!(read(&path).is_none(), "no file");
        let payload: Vec<u8> = (0..5000u32).map(|i| (i * 7 % 251) as u8).collect();
        let sum: [u8; 32] = Sha256::digest(&payload).into();
        write(&path, &payload, sum).unwrap();
        assert_eq!(read(&path), Some((payload.clone(), sum)));
        // A flipped payload byte, a short file, another version and another magic are refused.
        let good = std::fs::read(&path).unwrap();
        let mut bad = good.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert!(decode(&bad).is_none());
        assert!(decode(&good[..HEADER]).is_none());
        assert!(decode(&good[..good.len() - 1]).is_none());
        let mut version = good.clone();
        version[8] ^= 1;
        assert!(decode(&version).is_none());
        let mut magic = good.clone();
        magic[0] ^= 1;
        assert!(decode(&magic).is_none());
        assert!(decode(&[]).is_none());
        // Writing again replaces it whole, and leaves no staging file behind.
        let other = vec![9u8; 100];
        write(&path, &other, Sha256::digest(&other).into()).unwrap();
        assert_eq!(read(&path).unwrap().0, other);
        let leftovers = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().ends_with(".tmp"))
            .count();
        assert_eq!(leftovers, 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_adapter_key_is_a_file_name_part() {
        assert_eq!(file_part("a/b c:d-1.2"), "a_b_c_d-1.2");
        assert!(file_part(&"x".repeat(500)).len() <= 120);
    }
}
