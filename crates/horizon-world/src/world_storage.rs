//! On-disk names shared by the game and offline world tools.
use std::{
    fs,
    io::{self, Read},
    path::Path,
};

pub const NATIVE_LEVEL: &str = "level.horizon.dat";
pub const NATIVE_STORE: &str = "chunks.horizon";
pub const CONVERT_JOURNAL: &str = ".chunk-convert-world";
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

pub fn has_conversion_journal(world: &Path) -> bool {
    !matches!(fs::symlink_metadata(world.join(CONVERT_JOURNAL)), Err(error) if error.kind() == io::ErrorKind::NotFound)
}

/// Read the target format recorded in a world-level conversion journal, if present.
pub fn conversion_journal_target(world: &Path) -> io::Result<Option<String>> {
    let path = world.join(CONVERT_JOURNAL);
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
        Ok(metadata) if !metadata.is_file() => {
            return Err(io::Error::other(format!(
                "{}: invalid chunk storage conversion journal",
                path.display()
            )));
        }
        Ok(_) => {}
    }
    const MAX_JOURNAL_BYTES: u64 = 64;
    let mut contents = String::new();
    fs::File::open(&path)?
        .take(MAX_JOURNAL_BYTES + 1)
        .read_to_string(&mut contents)?;
    let target = contents.trim();
    match target {
        "native" | "anvil" if contents.len() as u64 <= MAX_JOURNAL_BYTES => {
            Ok(Some(target.to_owned()))
        }
        _ => Err(io::Error::other(format!(
            "{}: unreadable chunk storage conversion journal",
            path.display()
        ))),
    }
}

pub fn require_no_conversion_journal(world: &Path) -> io::Result<()> {
    if let Some(target) = conversion_journal_target(world)? {
        return Err(io::Error::other(format!(
            "{}: world has an unfinished chunk storage conversion to {target}; re-run the conversion to finish it",
            world.display()
        )));
    }
    Ok(())
}

pub fn require_anvil(world: &Path, operation: &str) -> io::Result<()> {
    require_no_conversion_journal(world)?;
    if is_native(world) {
        return Err(io::Error::other(format!(
            "Cannot {operation}: {} uses native Horizon chunk storage",
            world.display()
        )));
    }
    Ok(())
}
