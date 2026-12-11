//! On-disk names shared by the game and offline world tools.
use std::{fs, io, path::Path};

pub const NATIVE_LEVEL: &str = "level.horizon.dat";
pub const NATIVE_STORE: &str = "chunks.horizon";
pub const PRUNE_STAGING: &str = ".horizon-prune";
pub const PRUNE_COMPLETE: &str = ".horizon-prune-complete";

pub fn require_no_prune_transaction(dimension: &Path) -> io::Result<()> {
    for marker in [PRUNE_STAGING, PRUNE_COMPLETE] {
        let path = dimension.join(marker);
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => return Err(error),
            Ok(_) => {
                return Err(io::Error::other(format!(
                    "{}: finish pending chunk-prune recovery before using native storage",
                    path.display()
                )));
            }
        }
    }
    Ok(())
}

pub fn is_native(world: &Path) -> bool {
    !matches!(fs::symlink_metadata(world.join(NATIVE_LEVEL)), Err(error) if error.kind() == io::ErrorKind::NotFound)
}

/// What an existing directory named `chunks.horizon` holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreDir {
    /// `commit.sec`, region files, or files and no subdirectories: native chunk records.
    Native,
    /// No entries. A native store is empty until its first flush (`SectorStore::open` creates
    /// the folder; `commit.sec` and region files come with the first write), and an Anvil
    /// dimension named `…/chunks.horizon` is empty until it saves. Either way it holds no records.
    Empty,
    /// Subdirectories and no store files: an Anvil dimension folder or an intermediate path.
    Dimension,
}

pub fn store_dir_kind(path: &Path) -> io::Result<StoreDir> {
    let mut empty = true;
    let mut has_subdir = false;
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        empty = false;
        let name = entry.file_name();
        if name == "commit.sec"
            || Path::new(&name)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("sr"))
        {
            return Ok(StoreDir::Native);
        }
        if entry.file_type()?.is_dir() {
            has_subdir = true;
        }
    }
    Ok(match (empty, has_subdir) {
        (true, _) => StoreDir::Empty,
        (false, true) => StoreDir::Dimension,
        (false, false) => StoreDir::Native,
    })
}

/// Whether `path` (an existing directory named `chunks.horizon`) holds native chunk records.
/// Outside a native world, an empty folder is not a store: refusing it protects no data, and
/// it may be an Anvil dimension with no saved chunks yet.
pub fn is_native_store_dir(path: &Path) -> io::Result<bool> {
    Ok(store_dir_kind(path)? == StoreDir::Native)
}

pub fn require_anvil(world: &Path, operation: &str) -> io::Result<()> {
    if is_native(world) {
        return Err(io::Error::other(format!(
            "Cannot {operation}: {} uses native Horizon chunk storage",
            world.display()
        )));
    }
    Ok(())
}
