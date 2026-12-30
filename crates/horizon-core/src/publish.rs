//! Giving a finished file its name without ever replacing another file.
use std::{
    io,
    path::Path,
    sync::{Mutex, PoisonError},
};

/// Gives the file `from` the name `to`, or fails with `AlreadyExists` when something has it.
/// `from` may still be there afterwards: whoever made it removes it, if it is ([`remove`]).
///
/// A hard link is the one portable way to take a name only if it is free. Android refuses links
/// to every app, and there the folders are the app's own: the name is looked at, then taken, by one
/// thread of the game at a time.
pub fn publish_new(from: &Path, to: &Path) -> io::Result<()> {
    if cfg!(target_os = "android") {
        rename_new(from, to)
    } else {
        std::fs::hard_link(from, to)
    }
}

/// Held from the look at a name until it is taken.
static TAKING: Mutex<()> = Mutex::new(());

fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    let _taking = TAKING.lock().unwrap_or_else(PoisonError::into_inner);
    match to.symlink_metadata() {
        Ok(_) => Err(io::ErrorKind::AlreadyExists.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => std::fs::rename(from, to),
        Err(e) => Err(e),
    }
}

/// Removes what [`publish_new`] may have left at `from`.
pub fn remove(from: &Path) -> io::Result<()> {
    match std::fs::remove_file(from) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_taken_name_keeps_its_file_either_way() {
        let dir = std::env::temp_dir().join(format!("horizon-publish-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (new, name) = (dir.join("new"), dir.join("name"));
        for publish in [publish_new, rename_new] {
            std::fs::write(&new, "first").unwrap();
            publish(&new, &name).unwrap();
            remove(&new).unwrap();
            std::fs::write(&new, "second").unwrap();
            let why = publish(&new, &name).unwrap_err();
            assert_eq!(why.kind(), io::ErrorKind::AlreadyExists);
            assert_eq!(std::fs::read(&name).unwrap(), b"first");
            assert_eq!(std::fs::read(&new).unwrap(), b"second");
            std::fs::remove_file(&name).unwrap();
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
