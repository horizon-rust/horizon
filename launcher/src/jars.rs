//! Resolve a mod set's passive Java jars before a launcher-managed launch.
mod launch;
use crate::i18n::{tr, trf};
use horizon_platform::mod_package::{
    find,
    manifest::{JarRef, JarRequirement, MissingJar, Rules},
    mod_list, Package,
};
use horizon_port_pack::{fetch, modrinth};
pub use launch::{prepare_launch, LaunchError};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt, fs, io,
    path::{Path, PathBuf},
};

/// Download consent for this mod set, never a permission to execute Java code.
#[non_exhaustive]
pub enum Permission<'a> {
    Refuse,
    Allow,
    Ask(&'a dyn Fn(&[&JarRef]) -> bool),
}

impl Permission<'static> {
    /// Headless managed launches never ask: downloading needs an explicit per-call opt-in.
    pub fn headless(allow_downloads: bool) -> Self {
        if allow_downloads {
            Self::Allow
        } else {
            Self::Refuse
        }
    }
}

/// Preparation failures retain their kind; callers never inspect error text.
#[derive(Debug)]
#[non_exhaustive]
pub enum PrepareError {
    Refused {
        missing: Vec<MissingJar>,
    },
    /// One metadata request failed for this complete missing set.
    Lookup {
        missing: Vec<MissingJar>,
        reason: String,
    },
    Download {
        jar: Box<JarRef>,
        path: PathBuf,
        reason: String,
    },
    HashMismatch {
        path: PathBuf,
        expected: String,
        actual: String,
    },
    Io {
        path: PathBuf,
        source: io::Error,
    },
}

impl fmt::Display for PrepareError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused { missing } => {
                f.write_str(tr("Jar downloads were not allowed. Supply the original files at these exact cache paths, or pass --allow-jar-downloads:\n"))?;
                write_missing_jars(f, missing)
            }
            Self::Lookup { missing, reason } => {
                f.write_str(&trf(
                    "Jar metadata lookup failed: {reason}. Put the original files at these exact cache paths, then retry:\n",
                    &[("reason", reason)],
                ))?;
                write_missing_jars(f, missing)
            }
            Self::Download { jar, path, reason } => f.write_str(&trf(
                "Jar {id} {version}: {reason}. Put the original file with this exact SHA-512 at {path}, then retry.",
                &[("id", jar.id()), ("version", jar.version()), ("reason", reason), ("path", &path.display().to_string())],
            )),
            Self::HashMismatch { path, expected, actual } => f.write_str(&trf(
                "SHA-512 mismatch at {path}: expected {expected}, got {actual}. Replace this cache entry with the exact original file, or remove it and retry with --allow-jar-downloads.",
                &[("path", &path.display().to_string()), ("expected", expected), ("actual", actual)],
            )),
            Self::Io { path, source } => f.write_str(&trf(
                "Cannot read or write jar cache {path}: {error}. Check the file and its permissions before retrying.",
                &[("path", &path.display().to_string()), ("error", &source.to_string())],
            )),
        }
    }
}
fn write_missing_jars(f: &mut fmt::Formatter<'_>, missing: &[MissingJar]) -> fmt::Result {
    for entry in missing {
        writeln!(f, "{entry}")?;
    }
    Ok(())
}

impl std::error::Error for PrepareError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// Cache hits work offline. Missing jars are resolved by exact SHA-512 and
/// downloaded only after one consent decision for the complete mod set.
pub fn prepare(
    home: &Path,
    jars: &[JarRequirement],
    permission: Permission<'_>,
) -> Result<(), PrepareError> {
    prepare_for_registry(home, jars, &BTreeSet::new(), permission)
}

/// Like [`prepare`], except jars owned by an installed Horizon registry mod in
/// `registry_owners` download without prompting when `permission` is [`Permission::Ask`].
/// Jars listed only by other mods still prompt and are named alone.
pub fn prepare_for_registry(
    home: &Path,
    jars: &[JarRequirement],
    registry_owners: &BTreeSet<String>,
    permission: Permission<'_>,
) -> Result<(), PrepareError> {
    prepare_with(
        home,
        jars,
        registry_owners,
        permission,
        modrinth::jar_urls,
        fetch::download_jar,
    )
}

pub(crate) fn prepare_with(
    home: &Path,
    jars: &[JarRequirement],
    registry_owners: &BTreeSet<String>,
    permission: Permission<'_>,
    mut lookup: impl FnMut(&[&JarRef]) -> Result<BTreeMap<String, String>, String>,
    mut download: impl FnMut(&str, &JarRef, &Path) -> Result<(), String>,
) -> Result<(), PrepareError> {
    let cache = home.join("jars");
    let mut missing = Vec::new();
    for requirement in jars {
        let jar = &requirement.jar;
        let path = jar.cache_path(&cache);
        match fs::File::open(&path) {
            Ok(file) => {
                let hash =
                    fetch::hash_reader::<sha2::Sha512>(file, io::sink()).map_err(|source| {
                        PrepareError::Io {
                            path: path.clone(),
                            source,
                        }
                    })?;
                let actual = format!("{hash:x}");
                if actual != jar.sha512() {
                    return Err(PrepareError::HashMismatch {
                        path,
                        expected: jar.sha512().into(),
                        actual,
                    });
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => missing.push(requirement),
            Err(source) => return Err(PrepareError::Io { path, source }),
        }
    }
    if missing.is_empty() {
        return Ok(());
    }
    let missing_entries = |items: &[&JarRequirement]| -> Vec<MissingJar> {
        items
            .iter()
            .map(|requirement| MissingJar {
                owners: requirement.owners.clone(),
                jar: requirement.jar.clone(),
                path: requirement.jar.cache_path(&cache),
            })
            .collect()
    };
    if matches!(permission, Permission::Refuse) {
        return Err(PrepareError::Refused {
            missing: missing_entries(&missing),
        });
    }
    if let Permission::Ask(ask) = permission {
        let prompt_items: Vec<_> = missing
            .iter()
            .copied()
            .filter(|requirement| {
                !requirement
                    .owners
                    .iter()
                    .any(|owner| registry_owners.contains(owner))
            })
            .collect();
        if !prompt_items.is_empty() {
            let prompt_refs: Vec<_> = prompt_items.iter().map(|r| &r.jar).collect();
            if !ask(&prompt_refs) {
                return Err(PrepareError::Refused {
                    missing: missing_entries(&prompt_items),
                });
            }
        }
    }
    let missing_refs: Vec<_> = missing.iter().map(|requirement| &requirement.jar).collect();
    let urls = lookup(&missing_refs).map_err(|reason| PrepareError::Lookup {
        missing: missing_entries(&missing),
        reason,
    })?;
    let urls: Vec<_> = missing_refs
        .iter()
        .map(|jar| {
            urls.get(jar.sha512())
                .ok_or_else(|| PrepareError::Download {
                    jar: Box::new((*jar).clone()),
                    path: jar.cache_path(&cache),
                    reason: tr("no exact file on Modrinth").into(),
                })
        })
        .collect::<Result<_, _>>()?;
    fs::create_dir_all(&cache).map_err(|source| PrepareError::Io {
        path: cache.clone(),
        source,
    })?;
    for (jar, url) in missing_refs.into_iter().zip(urls) {
        let path = jar.cache_path(&cache);
        download(url, jar, &path).map_err(|reason| PrepareError::Download {
            jar: Box::new(jar.clone()),
            path,
            reason,
        })?;
    }
    Ok(())
}

/// The original jars listed by a mod package at `path`, or empty if it cannot be read as one.
pub(crate) fn listed_in_package(path: &Path) -> Vec<JarRef> {
    Package::read_with(path, Rules::Built)
        .map(|package| package.manifest.jar)
        .unwrap_or_default()
}

/// Delete cached jars from `candidates` that no remaining mod package in `home` still lists.
pub(crate) fn prune_unused(home: &Path, candidates: &[JarRef]) {
    if candidates.is_empty() {
        return;
    }
    let cache = home.join("jars");
    if !cache.is_dir() {
        return;
    }
    let mut paths = find(&home.join(mod_list::DIR));
    paths.extend(find(&home.join(mod_list::NATIVE_DIR)));
    let mut kept_hashes = BTreeSet::new();
    for path in paths {
        if let Ok(package) = Package::read_with(&path, Rules::Built) {
            for jar in &package.manifest.jar {
                kept_hashes.insert(jar.sha512().to_owned());
            }
        }
    }
    let mut seen = BTreeSet::new();
    for jar in candidates {
        if !seen.insert(jar.sha512()) || kept_hashes.contains(jar.sha512()) {
            continue;
        }
        let path = jar.cache_path(&cache);
        if let Err(error) = fs::remove_file(&path) {
            if error.kind() != io::ErrorKind::NotFound {
                eprintln!(
                    "Could not remove unused cached jar {}: {error}",
                    path.display()
                );
            }
        }
    }
}

#[cfg(test)]
#[path = "jars_tests.rs"]
mod tests;
