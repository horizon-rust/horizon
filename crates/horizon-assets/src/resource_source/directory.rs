//! Directory-backed resource discovery. Only the current chain of ancestors
//! counts for cycle detection, so aliases can expose the same files by other names.
use super::stays_inside;
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

fn walk(
    root: &Path,
    dir: &Path,
    active: &mut BTreeSet<PathBuf>,
    visit: &mut impl FnMut(String, &fs::DirEntry),
) {
    let Ok(canonical) = fs::canonicalize(dir) else {
        return;
    };
    if !active.insert(canonical.clone()) {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        active.remove(&canonical);
        return;
    };
    // Callers sort the complete relative names once, across directories.
    for entry in entries.flatten() {
        let path = entry.path();
        let directory = match entry.file_type() {
            Ok(kind) if !kind.is_symlink() => kind.is_dir(),
            _ => path.is_dir(),
        };
        if directory {
            walk(root, &path, active, visit);
        } else if let Ok(relative) = path.strip_prefix(root) {
            let name = relative.to_string_lossy().replace('\\', "/");
            if stays_inside(&name) {
                visit(name, &entry);
            }
        }
    }
    active.remove(&canonical);
}

fn walk_under(
    root: &Path,
    top: &str,
    kinds: &[&str],
    visit: &mut impl FnMut(String, &fs::DirEntry),
) {
    let Ok(entries) = fs::read_dir(root.join(top)) else {
        return;
    };
    let mut active = BTreeSet::new();
    for entry in entries.flatten() {
        let namespace = entry.path();
        for kind in kinds {
            walk(root, &namespace.join(kind), &mut active, visit);
        }
    }
}

pub(super) fn list(root: &Path, prefix: &str) -> Vec<String> {
    let mut out = Vec::new();
    let directory = if prefix.ends_with('/') || prefix.is_empty() {
        prefix
    } else {
        prefix.rsplit_once('/').map_or("", |(parent, _)| parent)
    };
    walk(
        root,
        &root.join(directory),
        &mut BTreeSet::new(),
        &mut |name, _| {
            if name.starts_with(prefix) {
                out.push(name);
            }
        },
    );
    out.sort_unstable();
    out
}

pub(super) fn list_under(root: &Path, top: &str, kinds: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    walk_under(root, top, kinds, &mut |name, _| out.push(name));
    out.sort_unstable();
    out
}

/// Windows supplies file stamps in the directory entry. Follow links and resolve
/// lossy names by path, preserving the cache's sorted (name, stamp) byte stream.
#[cfg(windows)]
pub(super) fn fingerprint(root: &Path, top: &str, kinds: &[&str]) -> Option<u64> {
    use super::metadata_fingerprint;
    use std::hash::{DefaultHasher, Hash, Hasher};

    let mut files = Vec::new();
    walk_under(root, top, kinds, &mut |name, entry| {
        let metadata = if entry.file_type().is_ok_and(|t| t.is_file())
            && !name.contains(char::REPLACEMENT_CHARACTER)
        {
            entry.metadata()
        } else {
            fs::metadata(root.join(&name))
        };
        files.push((name, metadata.and_then(|m| metadata_fingerprint(&m)).ok()));
    });
    files.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    let mut hash = DefaultHasher::new();
    for (name, stamp) in files {
        name.hash(&mut hash);
        stamp?.hash(&mut hash);
    }
    Some(hash.finish())
}
