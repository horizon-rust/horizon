//! Small file helpers for the launcher's backend: owner-only and unique temporary files.
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Writes `bytes` to `path`, replacing any file already there: the caller passes its own
/// temporary name (as `Settings::save` does, under its lock), never a shared path.
/// On Unix the file is owner-only (`0600`), set before the bytes are written and also
/// when it replaces an existing file. On Windows no ACL is set here: the file inherits
/// its folder's ACLs (only this account for the default per-user data folder, but
/// possibly more for a user-chosen one), so callers must not claim more than that there.
pub(crate) fn write_owner_only(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    io::Write::write_all(&mut file, bytes)
}

/// Where to copy `name` into `dir` before renaming it into place: its own name per copy, so two
/// threads completing the same file never write into the one the other just renamed.
pub(crate) fn unique_partial(dir: &Path, name: &str) -> PathBuf {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static COPIES: AtomicUsize = AtomicUsize::new(0);
    let n = COPIES.fetch_add(1, Ordering::Relaxed);
    dir.join(format!(".{name}.partial-{}-{n}", std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn owner_only_files_and_unique_partials() {
        use std::os::unix::fs::PermissionsExt;
        let dir =
            std::env::temp_dir().join(format!("horizon-file-safety-owner-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.tmp");
        fs::write(&path, b"old").unwrap();
        write_owner_only(&path, b"new").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o077, 0);
        assert_ne!(
            unique_partial(&dir, "a.json"),
            unique_partial(&dir, "a.json")
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
