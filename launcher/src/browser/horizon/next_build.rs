//! What moving a game folder to another installed build does to the mods turned on in it, by the
//! checks an install and the game's loader go by. Nothing here changes the folder.
use super::{auto, installed, loaded, package_refusal, trf, wasm};
use super::{Downloads, InstallPlanner, Loaded};
use crate::browser::SourceId;
use crate::native_mods::{fit, needing};
use horizon_platform::mod_package::{dependencies, index, manifest::Side, Package};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// A mod the build doesn't load as it is installed, with a version it does load.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fitting {
    pub id: String,
    pub name: String,
    pub from: String,
    pub to: String,
    /// Its blocks, items and the like the other version no longer has.
    pub drops: bool,
}

/// A mod the build doesn't load and that has no version known to fit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unfit {
    pub id: String,
    pub name: String,
    pub version: String,
    pub why: String,
}

/// The mods turned on in a game folder, against a build.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    /// How many are turned on.
    pub total: usize,
    pub fitting: Vec<Fitting>,
    pub unfit: Vec<Unfit>,
}

/// The packages in `home`, on or off: content mods, then native ones.
pub(crate) fn files(home: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<_> = std::fs::read_dir(home.join(crate::browser::java::MODS_DIR))
        .map(|dir| dir.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    paths.retain(|p: &PathBuf| p.extension().is_some_and(|e| e == "hmod"));
    paths.sort();
    paths.extend(crate::native_status::hmods(home));
    paths
}

/// One mod turned on in the folder.
struct Found {
    id: String,
    name: String,
    version: String,
    needs: Vec<dependencies::Dependency>,
    /// Why the build doesn't load it, when it is known not to.
    why: Option<String>,
}

/// Checks the mods of `home` against installed build `tag`. Workers only: it reads the build's
/// SDK files and the registry. Err when they can't be compared now, or the registry doesn't answer
/// for one that doesn't load, which says nothing about the mods: a later check decides. One mod that can't be compared is left to the build and the game to try.
pub(crate) fn check(home: &Path, tag: &str) -> Result<Mods, String> {
    let _game = crate::game_shader_api::for_build(home, tag);
    // Only a mod that has to be replaced needs the registry.
    check_from(home, crate::nightly::date_of(tag).is_some(), loaded)
}

fn check_from(
    home: &Path,
    published: bool,
    registry: impl Fn() -> Result<Loaded, String>,
) -> Result<Mods, String> {
    let list = installed::Installed::load(home)?;
    let on = crate::browser::java::mods_list(home);
    let mut index = None;
    let mut found = Vec::new();
    for path in files(home) {
        let entry = list
            .entries
            .iter()
            .find(|e| e.source == SourceId::Horizon && home.join(&e.file) == path);
        let native = index::native::Bundle::read(&path).ok();
        // A file no build can read is the Mods page's to report.
        let manifest = match &native {
            Some(bundle) => bundle.manifest.clone(),
            None => match Package::read(&path) {
                Ok(package) => package.manifest,
                Err(_) => continue,
            },
        };
        if !crate::browser::java::is_enabled_in(&on, &manifest.id) {
            continue;
        }
        let why = match native {
            Some(bundle) => native_refusal(bundle)?,
            None => {
                let index = index.get_or_insert_with(&registry);
                // Only the registry knows which game such a mod was made for.
                if let (Some(_), false, Err(why)) = (entry, manifest.internals.is_empty(), &index) {
                    return Err(no_answer(why));
                }
                let listed = index.as_ref().ok().zip(entry).and_then(|(l, e)| {
                    let p = l.index.project(&e.project)?;
                    Some((p, p.versions.iter().find(|v| v.version == e.version)?))
                });
                wasm_refusal(&path, listed, published)?
            }
        };
        let name = match (entry, manifest.name.trim()) {
            (Some(entry), _) => entry.title.clone(),
            (None, "") => manifest.id.clone(),
            (None, name) => name.to_owned(),
        };
        found.push(Found {
            needs: dependencies::from_manifest(&manifest.dependencies, Side::Both),
            id: manifest.id,
            name,
            version: manifest.version,
            why,
        });
    }
    let mut mods = Mods {
        total: found.len(),
        ..Mods::default()
    };
    if found.iter().all(|m| m.why.is_none()) {
        return Ok(mods);
    }
    for m in &found {
        let Some(why) = &m.why else { continue };
        let entry = list.entries.iter().find(|e| {
            e.source == SourceId::Horizon && super::mod_id(e).unwrap_or(&e.project) == m.id
        });
        // A modpack's own mods move with it, and one from elsewhere has no other version here.
        let other = match entry.filter(|_| !auto::in_pack(home)) {
            Some(entry) => {
                let l = index.get_or_insert_with(&registry).as_ref();
                fitting(l.map_err(|why| no_answer(why))?, home, &list, entry)?
            }
            None => None,
        };
        match other {
            Some((to, drops)) => mods.fitting.push(Fitting {
                id: m.id.clone(),
                name: m.name.clone(),
                from: m.version.clone(),
                to,
                drops,
            }),
            None => mods.unfit.push(Unfit {
                id: m.id.clone(),
                name: m.name.clone(),
                version: m.version.clone(),
                why: why.clone(),
            }),
        }
    }
    let named = |id: &str| found.iter().find(|m| m.id == id);
    let gone: Vec<String> = mods.unfit.iter().map(|m| m.id.clone()).collect();
    let needs: Vec<_> = found
        .iter()
        .map(|m| (m.id.as_str(), m.needs.as_slice()))
        .collect();
    for (id, needed) in needing(&gone, &needs) {
        let Some(m) = named(&id) else { continue };
        let library = named(&needed).map_or(needed.as_str(), |m| m.name.as_str());
        mods.fitting.retain(|f| f.id != id);
        mods.unfit.push(Unfit {
            id,
            name: m.name.clone(),
            version: m.version.clone(),
            why: trf(
                "it needs {library}, which doesn't fit",
                &[("library", library)],
            ),
        });
    }
    Ok(mods)
}

fn no_answer(why: &str) -> String {
    trf(
        "Horizon's mod registry didn't answer: {error}",
        &[("error", why)],
    )
}

/// Why the build of this operation leaves native mod `bundle` out.
fn native_refusal(bundle: index::native::Bundle) -> Result<Option<String>, String> {
    let target = crate::game_shader_api::wasm_target();
    let build = target.as_ref().and_then(|target| target.native());
    let pin = bundle.manifest.native.as_ref().map(|n| n.horizon.as_str());
    if build.is_some_and(|build| pin == Some(build.commit.as_str())) {
        return Ok(None);
    }
    let build = build.filter(|build| build.prepare()).ok_or_else(|| {
        crate::i18n::tr("The build's mod tools couldn't be read. Check your internet connection.")
            .to_owned()
    })?;
    Ok(build
        .judge(bundle)
        .and_then(|verdict| fit::left_out_why(&verdict)))
}

/// Why the build of this operation refuses the Wasm or content mod at `path`; `listed` is what
/// the registry says of that file.
fn wasm_refusal(
    path: &Path,
    listed: Option<(&index::Project, &index::Version)>,
    published: bool,
) -> Result<Option<String>, String> {
    let package = Package::read(path)?;
    let sdk = index::Wasm::inspect(&package, path)?.and_then(|wasm| wasm.sdk);
    if published && sdk.is_some() && !wasm::comparable() {
        return Err(crate::i18n::tr(
            "The build's mod tools couldn't be read. Check your internet connection.",
        )
        .to_owned());
    }
    match listed {
        Some((p, v)) => Ok(package_refusal(p, v, &package, path)?.map(|why| {
            why.strip_prefix(&format!("{}: ", p.name))
                .map_or(why.clone(), str::to_owned)
        })),
        None => wasm::inspect(&package, path),
    }
}

/// The version of `entry` an install for this operation's build would pick, when it is a newer
/// one, and whether it drops content the installed one has. Err when nobody answered for a file.
fn fitting(
    l: &Loaded,
    home: &Path,
    list: &installed::Installed,
    entry: &installed::Entry,
) -> Result<Option<(String, bool)>, String> {
    let Some(p) = l.index.project(&entry.project) else {
        return Ok(None);
    };
    let staging = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut planner = InstallPlanner::new(&l.index, home, list);
    planner.downloads = Some(Downloads {
        files: &l.files,
        folder: staging.path(),
        progress: &|_, _| {},
        paths: HashMap::new(),
        unanswered: Default::default(),
    });
    // A file changed by hand is the player's: never replaced by another version.
    if planner.installed_satisfying(p, None).is_none() {
        return Ok(None);
    }
    let chosen = planner.choose(p, None, false);
    let downloads = planner.downloads.as_ref();
    let v = match chosen {
        Ok(Some(v)) => v,
        Ok(None) => return Ok(None),
        // No version fits, unless nobody answered.
        Err(_) => {
            let why = downloads.and_then(|d| d.unanswered.take());
            return why.map_or(Ok(None), |why| Err(no_answer(&why)));
        }
    };
    // Going back can lose what the newer version added to worlds: the Mods page asks about that.
    if v.version == entry.version || super::older(&v.version, &entry.version) {
        return Ok(None);
    }
    let drops = match p.kind {
        // Not comparable: said as if it dropped some, so its worlds are offered a backup.
        index::Kind::Mod => downloads
            .and_then(|d| d.paths.get(&v.file.sha256))
            .is_none_or(|new| {
                auto::dropped(&home.join(&entry.file), new).map_or(true, |d| !d.is_empty())
            }),
        _ => false,
    };
    Ok(Some((v.version.clone(), drops)))
}

/// Installs the version of mod `id` that build `tag` loads into `home`.
pub(crate) fn install_fitting(
    home: &Path,
    tag: &str,
    id: &str,
    progress: &dyn Fn(&str, f32),
) -> Result<(), String> {
    let _game = crate::game_shader_api::for_build(home, tag);
    let l = loaded()?;
    let list = installed::Installed::load(home)?;
    let p = list
        .entries
        .iter()
        .find(|e| e.source == SourceId::Horizon && super::mod_id(e).unwrap_or(&e.project) == id)
        .and_then(|e| l.index.project(&e.project))
        .ok_or_else(|| format!("{id} isn't in Horizon's registry."))?;
    super::install_planned(&l.index, &l.files, p, home, true, || Ok(()), progress).map(|_| ())
}

#[cfg(test)]
mod tests;
