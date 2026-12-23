//! The chunks a Horizon server sent, kept on disk so that it need not send them again
//! (`horizon_protocol::chunk_ref`, arismoko/horizon#26733).
//!
//! `chunk-cache/<version>/<server>/<world>/<dimension>/<hash>` in the game folder, each file a
//! chunk packet's payload without its block entity list, deflated and checksummed. A file that
//! does not read is deleted and the chunk asked for again. Writes, and the eviction that keeps
//! the folder under [`CAP`], run on a thread of their own. Unrelated to `server-terrain/`, which
//! keeps a lossy copy for far terrain.

use std::{
    collections::HashMap,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::SystemTime,
};

use xxhash_rust::xxh3::{xxh3_64, xxh3_64_with_seed};

/// Bytes the folder may hold.
pub const CAP: u64 = 256 << 20;
/// Bytes written between two evictions.
const PRUNE_EVERY: u64 = 32 << 20;
const MAGIC: &[u8; 4] = b"HZC1";
/// The largest payload a file may give back.
const MAX_PAYLOAD: u64 = 8 << 20;

/// A chunk packet's payload without its block entity list, which goes at `tags_at`.
#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    pub tags_at: usize,
    pub stripped: Vec<u8>,
}

enum Job {
    Write(PathBuf, Arc<Entry>),
    Touch(PathBuf),
    /// Answer once the jobs before it are done.
    Flush(mpsc::Sender<()>),
}

/// The chunks of one server's world.
pub struct Store {
    world: PathBuf,
    /// Entries the writer has not written yet.
    pending: Arc<Mutex<HashMap<PathBuf, Arc<Entry>>>>,
    jobs: mpsc::Sender<Job>,
}

/// The game version's folder under `root`: a cache of another version is deleted.
fn version_dir(root: &Path) -> PathBuf {
    root.join(format!("v1-{}", horizon_protocol::PROTOCOL_VERSION))
}

impl Store {
    /// The store under `root` for the server at `address`, in the world it names `world`.
    pub fn open(root: &Path, address: &str, world: u64, cap: u64) -> Self {
        let version = version_dir(root);
        let server = format!("{:016x}", xxh3_64(address.as_bytes()));
        let pending: Arc<Mutex<HashMap<PathBuf, Arc<Entry>>>> = Arc::default();
        let (jobs, queue) = mpsc::channel();
        let writer = (version.clone(), pending.clone());
        let spawned = std::thread::Builder::new()
            .name("chunk-cache".into())
            .spawn(move || write_loop(&writer.0, &writer.1, &queue, cap));
        if let Err(e) = spawned {
            log::warn!("[chunk-cache] no writer thread: {e}");
        }
        Self {
            world: version.join(server).join(format!("{world:016x}")),
            pending,
            jobs,
        }
    }

    fn path(&self, dimension: &str, hash: u64) -> PathBuf {
        let dimension = format!("{:016x}", xxh3_64(dimension.as_bytes()));
        self.world.join(dimension).join(format!("{hash:016x}"))
    }

    /// The hashes held of this world, the most recently used first, at most `most`.
    pub fn held(&self, most: usize) -> Vec<u64> {
        let mut found: Vec<(SystemTime, u64)> = files(&self.world)
            .into_iter()
            .filter_map(|f| {
                let hash = u64::from_str_radix(f.path.file_name()?.to_str()?, 16).ok()?;
                Some((f.used, hash))
            })
            .collect();
        found.sort_unstable_by(|a, b| b.cmp(a));
        found.truncate(most);
        found.into_iter().map(|f| f.1).collect()
    }

    pub fn put(&self, dimension: &str, hash: u64, entry: Entry) {
        let path = self.path(dimension, hash);
        let entry = Arc::new(entry);
        self.pending
            .lock()
            .unwrap()
            .insert(path.clone(), entry.clone());
        if self.jobs.send(Job::Write(path.clone(), entry)).is_err() {
            // No writer thread: nothing would ever take the entry out again.
            self.pending.lock().unwrap().remove(&path);
        }
    }

    /// The entry under `hash`, none when there is none or its file is damaged.
    pub fn get(&self, dimension: &str, hash: u64) -> Option<Arc<Entry>> {
        let path = self.path(dimension, hash);
        if let Some(entry) = self.pending.lock().unwrap().get(&path) {
            return Some(entry.clone());
        }
        let bytes = fs::read(&path).ok()?;
        let Some(entry) = parse(&bytes, hash) else {
            let _ = fs::remove_file(&path);
            return None;
        };
        let _ = self.jobs.send(Job::Touch(path));
        Some(Arc::new(entry))
    }

    /// Wait for what was put to be on disk.
    pub fn flush(&self) {
        let (done, wait) = mpsc::channel();
        if self.jobs.send(Job::Flush(done)).is_ok() {
            let _ = wait.recv();
        }
    }
}

/// Magic, `tags_at`, the payload's length, a checksum seeded with the hash over both and the
/// deflated payload, then the deflated payload.
fn file_bytes(hash: u64, entry: &Entry) -> std::io::Result<Vec<u8>> {
    let mut deflate = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    deflate.write_all(&entry.stripped)?;
    let packed = deflate.finish()?;
    let mut checked = Vec::with_capacity(8 + packed.len());
    checked.extend_from_slice(&(entry.tags_at as u32).to_le_bytes());
    checked.extend_from_slice(&(entry.stripped.len() as u32).to_le_bytes());
    checked.extend_from_slice(&packed);
    let mut out = MAGIC.to_vec();
    out.extend_from_slice(&xxh3_64_with_seed(&checked, hash).to_le_bytes());
    out.append(&mut checked);
    Ok(out)
}

fn parse(bytes: &[u8], hash: u64) -> Option<Entry> {
    let rest = bytes.strip_prefix(MAGIC)?;
    let (sum, checked) = rest.split_first_chunk::<8>()?;
    if u64::from_le_bytes(*sum) != xxh3_64_with_seed(checked, hash) {
        return None;
    }
    let (tags_at, checked) = checked.split_first_chunk::<4>()?;
    let (len, packed) = checked.split_first_chunk::<4>()?;
    let (tags_at, len) = (
        u32::from_le_bytes(*tags_at) as usize,
        u64::from(u32::from_le_bytes(*len)),
    );
    if len > MAX_PAYLOAD || tags_at as u64 > len {
        return None;
    }
    let mut stripped = Vec::with_capacity(len as usize);
    flate2::read::ZlibDecoder::new(packed)
        .take(len + 1)
        .read_to_end(&mut stripped)
        .ok()?;
    (stripped.len() as u64 == len).then_some(Entry { tags_at, stripped })
}

fn write_loop(
    version: &Path,
    pending: &Mutex<HashMap<PathBuf, Arc<Entry>>>,
    queue: &mpsc::Receiver<Job>,
    cap: u64,
) {
    if let Some(root) = version.parent() {
        drop_other_versions(root, version);
    }
    prune(version, cap);
    let mut written = 0;
    for job in queue {
        match job {
            Job::Write(path, entry) => {
                match write(&path, &entry) {
                    Ok(bytes) => written += bytes,
                    Err(e) => log::warn!("[chunk-cache] {}: {e}", path.display()),
                }
                pending.lock().unwrap().remove(&path);
                if written >= PRUNE_EVERY.min(cap / 4).max(1) {
                    written = 0;
                    prune(version, cap);
                }
            }
            Job::Touch(path) => {
                if let Ok(file) = fs::File::options().write(true).open(path) {
                    let _ = file.set_modified(SystemTime::now());
                }
            }
            Job::Flush(done) => {
                let _ = done.send(());
            }
        }
    }
}

/// Write an entry whole: a reader never sees half a file.
fn write(path: &Path, entry: &Entry) -> std::io::Result<u64> {
    let hash = path
        .file_name()
        .and_then(|n| u64::from_str_radix(n.to_str()?, 16).ok())
        .ok_or(std::io::ErrorKind::InvalidInput)?;
    let dir = path.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    let bytes = file_bytes(hash, entry)?;
    fs::create_dir_all(dir)?;
    // Unique per write: a reconnect's writer may still be draining beside the new one.
    static WRITES: AtomicU64 = AtomicU64::new(0);
    let write = WRITES.fetch_add(1, Ordering::Relaxed);
    let partial = path.with_extension(format!("{}-{write}.part", std::process::id()));
    fs::write(&partial, &bytes)?;
    fs::rename(&partial, path)?;
    Ok(bytes.len() as u64)
}

struct Found {
    path: PathBuf,
    used: SystemTime,
    len: u64,
}

fn files(dir: &Path) -> Vec<Found> {
    let mut found = Vec::new();
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                dirs.push(entry.path());
            } else {
                found.push(Found {
                    path: entry.path(),
                    used: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                    len: meta.len(),
                });
            }
        }
    }
    found
}

/// Delete the least recently used files until the folder is under `cap`.
fn prune(dir: &Path, cap: u64) {
    let mut found = files(dir);
    let mut total: u64 = found.iter().map(|f| f.len).sum();
    if total <= cap {
        return;
    }
    found.sort_unstable_by_key(|f| f.used);
    for file in found {
        // A little under, so that the next writes do not prune at once.
        if total <= cap / 10 * 9 {
            break;
        }
        if fs::remove_file(&file.path).is_ok() {
            total -= file.len;
        }
    }
}

fn drop_other_versions(root: &Path, keep: &Path) {
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        let path = entry.path();
        let ours = entry
            .file_name()
            .to_str()
            .is_some_and(|n| n.starts_with('v'));
        if ours && path != keep && path.is_dir() {
            let _ = fs::remove_dir_all(path);
        }
    }
}

/// The folder in the game folder.
pub fn root() -> Option<&'static Path> {
    static ROOT: OnceLock<Option<PathBuf>> = OnceLock::new();
    ROOT.get_or_init(|| std::env::current_dir().ok().map(|d| d.join("chunk-cache")))
        .as_deref()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let dir = std::env::current_dir()
            .unwrap()
            .join(format!("chunk-store-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn entry(byte: u8) -> Entry {
        Entry {
            tags_at: 3,
            stripped: (0..5000u32)
                .map(|i| byte.wrapping_add((i % 251) as u8))
                .collect(),
        }
    }

    #[test]
    fn entries_outlast_the_store_and_damage_is_a_miss() {
        let root = dir("damage");
        let store = Store::open(&root, "a:25565", 7, CAP);
        store.put("minecraft:overworld", 11, entry(1));
        store.put("minecraft:overworld", 12, entry(2));
        store.flush();
        let store = Store::open(&root, "a:25565", 7, CAP);
        let mut held = store.held(10);
        held.sort_unstable();
        assert_eq!(held, [11, 12]);
        assert_eq!(*store.get("minecraft:overworld", 11).unwrap(), entry(1));
        // Another dimension, world or server holds nothing of it.
        assert!(store.get("minecraft:the_nether", 11).is_none());
        assert!(Store::open(&root, "a:25565", 8, CAP).held(10).is_empty());
        assert!(Store::open(&root, "b:25565", 7, CAP).held(10).is_empty());
        let path = store.path("minecraft:overworld", 12);
        let mut bytes = fs::read(&path).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(&path, bytes).unwrap();
        assert!(store.get("minecraft:overworld", 12).is_none());
        assert!(!path.exists());
        // One chunk's file under another's name is not that chunk.
        fs::copy(store.path("minecraft:overworld", 11), &path).unwrap();
        assert!(store.get("minecraft:overworld", 12).is_none());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn eviction_keeps_the_most_recently_used() {
        let root = dir("evict");
        let store = Store::open(&root, "a", 1, CAP);
        for hash in 0..4 {
            store.put("d", hash, entry(hash as u8));
        }
        store.flush();
        let size = fs::metadata(store.path("d", 0)).unwrap().len();
        for hash in 0..4 {
            let file = fs::File::options()
                .write(true)
                .open(store.path("d", hash))
                .unwrap();
            let used = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1000 + hash);
            file.set_modified(used).unwrap();
        }
        prune(&version_dir(&root), size * 3);
        assert_eq!(store.held(10), [3, 2]);
        let _ = fs::remove_dir_all(root);
    }
}
