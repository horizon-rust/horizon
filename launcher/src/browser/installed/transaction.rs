//! One project per commit, under the reentrant game-home lock. Prepare everything
//! outside the scanned folders. Renaming the prepared manifest is the commit point:
//! while it remains in pending/, undo the moves in reverse order. Each undo is
//! itself a rename, so a second interruption can resume it.
use super::{in_folders, Installed, MANIFEST};
use crate::i18n::trf;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

pub(super) const PENDING: &str = "mod-browser/pending";
const LIST: &str = "horizon-mods.txt";

#[derive(Serialize, Deserialize)]
struct Change {
    old: Option<String>,
    new: Option<String>,
    // Recovery must not take away a different file put there since the interruption.
    digest: Option<String>,
}

fn digest(path: &Path) -> io::Result<String> {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    let meta = path.symlink_metadata()?;
    if meta.is_file() {
        io::copy(&mut fs::File::open(path)?, &mut hash)?;
    } else if meta.is_dir() {
        let mut children = fs::read_dir(path)?.collect::<io::Result<Vec<_>>>()?;
        children.sort_by_key(|e| e.file_name());
        for item in children {
            hash.update(item.file_name().as_encoded_bytes());
            hash.update(digest(&item.path())?);
        }
    } else {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(format!("{:x}", hash.finalize()))
}

fn exists(path: &Path) -> io::Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn vacant(path: &Path) -> io::Result<()> {
    if exists(path)? {
        return Err(io::Error::new(
            ErrorKind::AlreadyExists,
            path.display().to_string(),
        ));
    }
    Ok(())
}

fn checked(home: &Path, file: &str) -> io::Result<PathBuf> {
    let path = home.join(file);
    if file != LIST {
        if !in_folders(file) || Path::new(file).components().count() != 2 {
            return Err(ErrorKind::InvalidData.into());
        }
        let parent = path.parent().unwrap();
        if exists(parent)?
            && parent.canonicalize()?.parent() != Some(home.canonicalize()?.as_path())
        {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                parent.display().to_string(),
            ));
        }
    }
    Ok(path)
}

fn error(home: &Path, e: io::Error) -> String {
    trf(
        "Could not update {path}: {error}",
        &[
            ("path", &home.join(MANIFEST).display().to_string()),
            ("error", &e.to_string()),
        ],
    )
}

fn recover(home: &Path) -> io::Result<()> {
    let dir = home.join(PENDING);
    if !exists(&dir)? {
        return Ok(());
    }
    if !dir.symlink_metadata()?.is_dir() || !home.join("mod-browser").symlink_metadata()?.is_dir() {
        return Err(ErrorKind::InvalidData.into());
    }
    let journal = dir.join("moves.json");
    if !journal.symlink_metadata()?.is_file() {
        return Err(ErrorKind::InvalidData.into());
    }
    let changes: Vec<Change> = serde_json::from_slice(&fs::read(journal)?)?;
    if !(1..=2).contains(&changes.len()) {
        return Err(ErrorKind::InvalidData.into());
    }
    if exists(&dir.join(MANIFEST))? {
        for (i, change) in changes.iter().enumerate().rev() {
            let staged = dir.join(format!("new-{i}"));
            let backup = dir.join(format!("old-{i}"));
            if let Some(file) = &change.new {
                let target = checked(home, file)?;
                if !exists(&staged)? && exists(&target)? {
                    if change.digest.as_ref() != Some(&digest(&target)?) {
                        return Err(io::Error::new(
                            ErrorKind::AlreadyExists,
                            target.display().to_string(),
                        ));
                    }
                    fs::rename(target, staged)?;
                }
            }
            if let Some(file) = &change.old {
                if exists(&backup)? {
                    let original = checked(home, file)?;
                    vacant(&original)?;
                    fs::rename(backup, original)?;
                }
            }
        }
    }
    // Detach atomically before recursive cleanup. Even a locked backup is inert.
    let trash = tempfile::tempdir_in(home.join("mod-browser"))?;
    fs::rename(dir, trash.path().join("done"))
}

pub(super) fn finish(home: &Path) -> Result<(), String> {
    recover(home).map_err(|e| error(home, e))
}

pub(in crate::browser) fn staging(home: &Path) -> Result<tempfile::TempDir, String> {
    let root = home.join("mod-browser");
    fs::create_dir_all(&root)
        .and_then(|()| {
            if !root.symlink_metadata()?.is_dir() {
                return Err(ErrorKind::InvalidData.into());
            }
            let downloads = root.join("downloads");
            fs::create_dir_all(&downloads)?;
            if !downloads.symlink_metadata()?.is_dir() {
                return Err(ErrorKind::InvalidData.into());
            }
            tempfile::tempdir_in(downloads)
        })
        .map_err(|e| error(home, e))
}

impl Installed {
    /// Caller holds lock_home from the checked load through this commit.
    pub(in crate::browser) fn publish(
        &self,
        home: &Path,
        old: Option<&str>,
        new: Option<(&str, &Path)>,
        settings: Option<String>,
        directory: bool,
    ) -> Result<(), String> {
        let temp = staging(home)?;
        let dir = temp.path().join("prepared");
        let pending = home.join(PENDING);
        let apply = || -> io::Result<()> {
            fs::create_dir(&dir)?;
            let mut changes = Vec::new();
            let mut prepare =
                |old: Option<&str>, new: Option<(&str, &Path)>, folder: bool| -> io::Result<()> {
                    if let Some(file) = old {
                        let path = checked(home, file)?;
                        if exists(&path)? {
                            let meta = path.symlink_metadata()?;
                            if (folder && !meta.is_dir()) || (!folder && !meta.is_file()) {
                                return Err(io::Error::new(
                                    ErrorKind::InvalidData,
                                    path.display().to_string(),
                                ));
                            }
                        }
                    }
                    let mut change = Change {
                        old: old.map(str::to_owned),
                        new: None,
                        digest: None,
                    };
                    if let Some((file, source)) = new {
                        let path = checked(home, file)?;
                        fs::create_dir_all(path.parent().unwrap())?;
                        if old != Some(file) {
                            vacant(&path)?;
                        }
                        change.digest = Some(digest(source)?);
                        change.new = Some(file.to_owned());
                        fs::rename(source, dir.join(format!("new-{}", changes.len())))?;
                    }
                    changes.push(change);
                    Ok(())
                };
            prepare(old, new, directory)?;
            if let Some(text) = settings {
                let path = temp.path().join("settings");
                fs::write(&path, text)?;
                prepare(Some(LIST), Some((LIST, &path)), false)?;
            }
            fs::write(dir.join("moves.json"), serde_json::to_vec(&changes)?)?;
            fs::write(dir.join(MANIFEST), serde_json::to_vec_pretty(self)?)?;
            vacant(&pending)?;
            fs::rename(&dir, &pending)?;
            for (i, change) in changes.iter().enumerate() {
                if let Some(file) = &change.old {
                    let path = home.join(file);
                    if exists(&path)? {
                        fs::rename(path, pending.join(format!("old-{i}")))?;
                    }
                }
                if let Some(file) = &change.new {
                    let path = home.join(file);
                    vacant(&path)?;
                    #[cfg(test)]
                    if FAULT.get() == Some("replace") {
                        FAULT.take();
                        return Err(ErrorKind::PermissionDenied.into());
                    }
                    fs::rename(pending.join(format!("new-{i}")), path)?;
                }
            }
            #[cfg(test)]
            match FAULT.take() {
                Some("save") => return Err(ErrorKind::PermissionDenied.into()),
                Some("crash") => panic!("interrupted before manifest publication"),
                Some("cleanup") => {
                    fs::rename(pending.join(MANIFEST), home.join(MANIFEST))?;
                    panic!("interrupted after manifest publication");
                }
                _ => {}
            }
            fs::rename(pending.join(MANIFEST), home.join(MANIFEST))
        };
        let result = apply().map_err(|e| error(home, e));
        if let Err(e) = finish(home) {
            if let Err(original) = result {
                return Err(format!("{original}\n{e}"));
            }
            eprintln!("{e}");
        }
        result
    }
}

#[cfg(test)]
thread_local! { pub(super) static FAULT: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) }; }
