//! On-disk names shared by the game and offline world tools.
use std::{fs, io, path::Path};

pub const NATIVE_LEVEL: &str = "level.horizon.dat";
pub const NATIVE_STORE: &str = "chunks.horizon";
pub const DIMENSION_CONVERT_JOURNALS: [&str; 2] =
    [".chunk-convert-to-native", ".chunk-convert-to-anvil"];
pub const PRUNE_STAGING: &str = ".horizon-prune";
pub const PRUNE_COMPLETE: &str = ".horizon-prune-complete";

pub fn require_no_dimension_conversion(dimension: &Path) -> io::Result<()> {
    for journal in DIMENSION_CONVERT_JOURNALS {
        let path = dimension.join(journal);
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => return Err(error),
            Ok(_) => {
                return Err(io::Error::other(format!(
                    "{} has an unfinished chunk storage conversion",
                    path.display()
                )));
            }
        }
    }
    Ok(())
}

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

/// Whether `path` (an existing directory named `chunks.horizon`) looks like a native
/// chunk store rather than an Anvil dimension folder or intermediate dimension path.
pub fn is_native_store_dir(path: &Path) -> io::Result<bool> {
    let mut has_subdir = false;
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let name = entry.file_name();
        if name == "commit.sec"
            || Path::new(&name)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("sr"))
        {
            return Ok(true);
        }
        if entry.file_type()?.is_dir() {
            has_subdir = true;
        }
    }
    Ok(!has_subdir)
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
