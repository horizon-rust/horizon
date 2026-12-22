//! What moving a game folder to another installed build does to the mods turned on in it, by the
//! checks an install and the game's loader go by. Nothing here changes the folder.
use super::{auto, installed, loaded, package_refusal, trf, wasm};
use super::{Downloads, InstallPlanner, Loaded};
use crate::browser::SourceId;
use crate::native_mods::{fit, needing};
use horizon_platform::mod_package::{dependencies, index, manifest::Side, Manifest, Package};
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

/// The mod at `path`, when it is turned on and can be read: a file no build can read is the Mods
/// page's to report.
#[allow(clippy::type_complexity)]
fn read<'a>(
    home: &Path,
    list: &'a installed::Installed,
    on: &str,
    path: &Path,
) -> Option<(
    Option<&'a installed::Entry>,
    Option<index::native::Bundle>,
    Manifest,
    Found,
)> {
    let entry = list
        .entries
        .iter()
        .find(|e| e.source == SourceId::Horizon && home.join(&e.file) == path);
    let native = index::native::Bundle::read(path).ok();
    let manifest = match &native {
        Some(bundle) => bundle.manifest.clone(),
        None => Package::read(path).ok()?.manifest,
    };
    if !crate::browser::java::is_enabled_in(on, &manifest.id) {
        return None;
    }
    let name = match (entry, manifest.name.trim()) {
        (Some(entry), _) => entry.title.clone(),
        (None, "") => manifest.id.clone(),
        (None, name) => name.to_owned(),
    };
    let found = Found {
        needs: dependencies::from_manifest(&manifest.dependencies, Side::Both),
        id: manifest.id.clone(),
        name,
        version: manifest.version.clone(),
        why: None,
    };
    Some((entry, native, manifest, found))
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
        let Some((entry, native, manifest, mut m)) = read(home, &list, &on, &path) else {
            continue;
        };
        m.why = match native {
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
        found.push(m);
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
    leave_dependents(&mut mods, &found);
    Ok(mods)
}

/// A mod that needs one of `mods.unfit` is left out with it.
fn leave_dependents(mods: &mut Mods, found: &[Found]) {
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
}

/// `mods` when the promised versions of `failed` (ids, and why) can't be had: those are left out,
/// and with them the mods that need them. Nothing is asked or downloaded.
pub(crate) fn without(home: &Path, mods: &Mods, failed: &[(String, String)]) -> Mods {
    let mut mods = mods.clone();
    let (gone, stay) = mods
        .fitting
        .into_iter()
        .partition(|m| failed.iter().any(|(id, _)| *id == m.id));
    mods.fitting = stay;
    mods.unfit.extend(Vec::into_iter(gone).map(|m: Fitting| {
        Unfit {
            why: (failed.iter().find(|(id, _)| *id == m.id))
                .map(|(_, why)| why.clone())
                .unwrap_or_default(),
            id: m.id,
            name: m.name,
            version: m.from,
        }
    }));
    let on = crate::browser::java::mods_list(home);
    let list = installed::Installed::for_display(home);
    let found: Vec<Found> = files(home)
        .iter()
        .filter_map(|path| read(home, &list, &on, path))
        .map(|(_, _, _, found)| found)
        .collect();
    leave_dependents(&mut mods, &found);
    mods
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

/// Why [`install_fitting`] changed nothing.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum NotInstalled {
    /// A mod or what the registry has for it isn't what the check found.
    Changed,
    /// The mods that failed, and why; when the reason isn't one mod's, all of them.
    Failed(Vec<(String, String)>),
}

/// Installs the versions `mods` names, which build `tag` loads, into `home`, all of them or none.
/// `before` runs once everything is downloaded and checked, right before the first file changes.
pub(crate) fn install_fitting(
    home: &Path,
    tag: &str,
    mods: &[Fitting],
    before: &dyn Fn() -> Result<(), String>,
    progress: &dyn Fn(&str, f32),
) -> Result<(), NotInstalled> {
    let _game = crate::game_shader_api::for_build(home, tag);
    install_all(home, mods, loaded, before, progress)
}

fn install_all(
    home: &Path,
    mods: &[Fitting],
    registry: impl Fn() -> Result<Loaded, String>,
    before: &dyn Fn() -> Result<(), String>,
    progress: &dyn Fn(&str, f32),
) -> Result<(), NotInstalled> {
    let every = |why: String| {
        NotInstalled::Failed(mods.iter().map(|m| (m.id.clone(), why.clone())).collect())
    };
    let l = registry().map_err(|why| every(no_answer(&why)))?;
    let _lock = crate::browser::lock_home(home).map_err(|e| every(e.to_string()))?;
    let list = installed::Installed::load(home).map_err(every)?;
    let staging = installed::staging(home).map_err(every)?;
    let mut planner = InstallPlanner::new(&l.index, home, &list);
    planner.downloads = Some(Downloads {
        files: &l.files,
        folder: staging.path(),
        progress,
        paths: HashMap::new(),
        unanswered: Default::default(),
    });
    let mut failed = Vec::new();
    for m in mods {
        match add_fitting(&mut planner, &l.index, &list, home, m) {
            Ok(true) => {}
            Ok(false) => return Err(NotInstalled::Changed),
            Err(why) => failed.push((m.id.clone(), why)),
        }
    }
    if !failed.is_empty() {
        return Err(NotInstalled::Failed(failed));
    }
    let paths = &planner.downloads.as_ref().expect("set above").paths;
    let steps: Vec<_> = planner
        .steps
        .iter()
        .map(|step| super::StagedStep {
            project: step.project,
            version: step.version,
            as_dependency: Some(step.dependency),
            staged: paths.get(&step.version.file.sha256).map(PathBuf::as_path),
        })
        .collect();
    let on = |_: usize, _: &Path| Ok(Some(true));
    super::install_staged(&l.index, &l.files, &steps, home, on, before, progress)
        .map(|_| ())
        .map_err(every)
}

/// Plans the version `m` names and what it needs, with their files downloaded. False when the
/// installed version or the one an install picks now is another one than the player was shown.
fn add_fitting<'a>(
    planner: &mut InstallPlanner<'a>,
    index: &'a index::Index,
    list: &installed::Installed,
    home: &Path,
    m: &Fitting,
) -> Result<bool, String> {
    let entry = list
        .entries
        .iter()
        .find(|e| e.source == SourceId::Horizon && super::mod_id(e).unwrap_or(&e.project) == m.id)
        .filter(|e| version_at(&home.join(&e.file)).as_ref() == Some(&m.from));
    let Some(entry) = entry else {
        return Ok(false);
    };
    let p = index
        .project(&entry.project)
        .ok_or_else(|| trf("{mod} isn't in Horizon's registry.", &[("mod", &m.name)]))?;
    let v = match planner.choose(p, None, false)? {
        Some(v) => v,
        None => super::newest(index, p)?,
    };
    if v.version != m.to {
        // An older one is also what is left when nobody answered for the promised one's file.
        let downloads = planner.downloads.as_ref();
        let why = downloads.and_then(|d| d.unanswered.take());
        return why.map_or(Ok(false), |why| Err(no_answer(&why)));
    }
    let planned = planner.steps.len();
    planner.add(p, v, false, 0)?;
    for at in planned..planner.steps.len() {
        let (project, version) = (planner.steps[at].project, planner.steps[at].version);
        let old = list.find(SourceId::Horizon, &project.id);
        if let Some(old) = old.filter(|old| super::goes_back(old, &version.version)) {
            return Err(super::only_older(old, &version.version));
        }
        planner.checked_file(project, version)?;
    }
    Ok(true)
}

/// The version the mod file at `path` says it is.
fn version_at(path: &Path) -> Option<String> {
    let manifest = match index::native::Bundle::read(path) {
        Ok(bundle) => bundle.manifest,
        Err(_) => Package::read(path).ok()?.manifest,
    };
    Some(manifest.version)
}

/// An update whose mod files may be in place while its instance isn't on the new build yet. The
/// files change in one step and the instance in another: this is written before the first and
/// removed after the second, so a crash in between is finished at the next start.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Started {
    pub on: String,
    pub to: String,
    /// The mods the player goes on without, as `instances::Held` keeps them.
    pub without: Vec<String>,
    /// The mods that are replaced, and with which version.
    pub mods: Vec<(String, String)>,
}

/// In the game folder, under its lock, as the files it is about.
const STARTED: &str = "mod-browser/update.json";

impl Started {
    /// Called by [`install_fitting`]'s `before`, which holds the folder's lock.
    pub(crate) fn save(&self, home: &Path) -> Result<(), String> {
        let path = home.join(STARTED);
        let dir = home.join("mod-browser");
        std::fs::create_dir_all(&dir)
            .and_then(|()| {
                let bytes = serde_json::to_vec_pretty(self)?;
                installed::write_atomic(&dir, ".update.", ".part", &path, &bytes)
            })
            .map_err(|e| format!("{}: {e}", path.display()))
    }

    /// The one left in `home`, and whether its mod files are in place. None also while another
    /// operation changes the folder: an update under way ends itself.
    pub(crate) fn left_in(home: &Path) -> Result<Option<(Self, bool)>, String> {
        let path = home.join(STARTED);
        if !path.exists() {
            return Ok(None);
        }
        let Some(_lock) = crate::browser::try_lock_home(home) else {
            return Ok(None);
        };
        let bytes = match std::fs::read(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            read => read.map_err(|e| format!("{}: {e}", path.display()))?,
        };
        let started: Self =
            serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        // Puts back what an interrupted install moved, so the files are all old or all new.
        let list = installed::Installed::load(home)?;
        let in_place = started.mods.iter().all(|(id, to)| {
            list.entries.iter().any(|e| {
                e.source == SourceId::Horizon
                    && super::mod_id(e) == Some(id.as_str())
                    && e.version == *to
            })
        });
        Ok(Some((started, in_place)))
    }

    /// Removes it from `home`. When the folder is busy it stays, and the next start removes it.
    pub(crate) fn forget(&self, home: &Path) -> Result<(), String> {
        let path = home.join(STARTED);
        let Some(_lock) = crate::browser::try_lock_home(home) else {
            return Ok(());
        };
        let ours = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Self>(&bytes).ok())
            .is_some_and(|there| there == *self);
        match ours {
            true => std::fs::remove_file(&path).map_err(|e| format!("{}: {e}", path.display())),
            false => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests;
