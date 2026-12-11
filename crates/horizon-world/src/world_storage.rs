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

pub fn require_anvil(world: &Path, operation: &str) -> io::Result<()> {
    if is_native(world) {
        return Err(io::Error::other(format!(
            "Cannot {operation}: {} uses native Horizon chunk storage",
            world.display()
        )));
    }
    Ok(())
}
