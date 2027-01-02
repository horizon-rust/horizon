//! Version ordering, storage directories, installed listing, removal, and pruning.
use super::*;

/// Where a tag or version stands among Horizon's releases (docs/versioning.md): the tags from
/// before 0.2 (`vYYYY.MM.DD[.N]`, `launcher-vX.Y.Z`) and bare versions first, compared number by
/// number with missing parts as zero and anything after a `-` ignored, as launchers always did;
/// then the 0.2 tags (`vX.Y.Z`, `launcher@X.Y.Z`) in semver's order, a pre-release
/// (`v0.3.0-rc.1`) before its release.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ReleaseOrder {
    /// Numbers without trailing zeros, so 1.2 and 1.2.0 are equal.
    Before02(Vec<u64>),
    Semver([u64; 3], Prerelease),
    /// A Nightly (`nightly-<date>-<commit>`), by its date: newer than every release, since the
    /// Nightly is the only build Horizon ships.
    Nightly(String),
}

/// (is a release, the pre-release's identifiers): a release follows every pre-release of its
/// version; identifiers compare one by one, numbers before words, a shorter list first.
pub type Prerelease = (bool, Vec<Identifier>);

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Identifier {
    Number(u64),
    Word(String),
}

/// Semver's majors stay below this; a date tag's first number is a year.
pub(super) const FIRST_YEAR: u64 = 1000;

pub fn release_order(tag: &str) -> ReleaseOrder {
    if let Some(date) = crate::nightly::date_of(tag) {
        return ReleaseOrder::Nightly(date.to_owned());
    }
    let semver = tag
        .strip_prefix(LAUNCHER_TAG_PREFIX)
        .or_else(|| tag.strip_prefix('v'))
        .and_then(semver_order);
    semver.unwrap_or_else(|| {
        let v = tag
            .strip_prefix(OLD_LAUNCHER_TAG_PREFIX)
            .or_else(|| tag.strip_prefix(LAUNCHER_TAG_PREFIX))
            .unwrap_or(tag);
        let v = v.strip_prefix('v').unwrap_or(v);
        let mut parts: Vec<u64> = v
            .split('-')
            .next()
            .unwrap_or("")
            .split('.')
            .map(|p| p.parse().unwrap_or(0))
            .collect();
        while parts.last() == Some(&0) {
            parts.pop();
        }
        ReleaseOrder::Before02(parts)
    })
}

/// `MAJOR.MINOR.PATCH[-PRE]` with a major below [`FIRST_YEAR`], or None.
pub(super) fn semver_order(version: &str) -> Option<ReleaseOrder> {
    let (core, pre) = match version.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (version, None),
    };
    let numbers: Vec<u64> = core
        .split('.')
        .map(|n| n.parse().ok())
        .collect::<Option<_>>()?;
    let &[major, minor, patch] = numbers.as_slice() else {
        return None;
    };
    if major >= FIRST_YEAR {
        return None;
    }
    let pre = match pre {
        None => (true, Vec::new()),
        Some(pre) => (
            false,
            pre.split('.')
                .map(|id| {
                    (!id.is_empty()).then(|| {
                        id.parse()
                            .map_or_else(|_| Identifier::Word(id.to_string()), Identifier::Number)
                    })
                })
                .collect::<Option<_>>()?,
        ),
    };
    Some(ReleaseOrder::Semver([major, minor, patch], pre))
}

/// Compares two tags or versions by [`release_order`].
pub fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    release_order(a).cmp(&release_order(b))
}

/// Orders two launcher versions or tags (`0.2.80`, `0.2.80-rc.1`, `launcher@0.2.80`) the one way
/// every launcher check uses: release selection, the minimum (`min_launcher`), the installer's
/// "already this version or newer" and failure reports. A prerelease comes before its release; a
/// bare version is read as the 0.2 line's tag.
pub fn compare_launcher_versions(a: &str, b: &str) -> std::cmp::Ordering {
    let tag = |v: &str| {
        if v.starts_with(|c: char| c.is_ascii_digit()) {
            format!("{LAUNCHER_TAG_PREFIX}{v}")
        } else {
            v.to_owned()
        }
    };
    compare_versions(&tag(a), &tag(b))
}

/// The launcher's data folder; `HORIZON_LAUNCHER_HOME` overrides it (for tests and scripts).
pub fn data_dir() -> PathBuf {
    if let Some(home) = std::env::var_os("HORIZON_LAUNCHER_HOME").filter(|h| !h.is_empty()) {
        return PathBuf::from(home);
    }
    if cfg!(test) {
        return crate::data_location::test_home().join("launcher");
    }
    // A location that does not open stands in as the default folders, as
    // `data_location::startup` makes it for the window: never a panic here.
    if let Ok(Some(roots)) = crate::data_location::configured_roots() {
        return roots.launcher;
    }
    dirs::data_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("horizon-launcher")
}

/// A canonical path without Windows' verbatim prefix: `canonicalize` gives `\\?\C:\...` there,
/// and some tools stat `\\?\C:` — the volume itself — and fail. A drive path loses its `\\?\`;
/// any other path is left as it is.
pub(crate) fn plain(path: PathBuf) -> PathBuf {
    match path.to_str().and_then(|p| p.strip_prefix(r"\\?\")) {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => path,
    }
}

/// `path` spelled only in ASCII: what Windows' MinGW-w64 tools can open (they read paths
/// through ANSI APIs, so a Cyrillic user name in %APPDATA% breaks them, #5189).
pub(crate) fn ascii(path: &Path) -> bool {
    path.as_os_str().to_str().is_some_and(str::is_ascii)
}

/// `path` as Windows' MinGW-w64 tools can take it: [`ascii`], and on Windows without a space.
/// `windres` hands its include folders to the preprocessor unquoted, so a user name with a space
/// in %APPDATA% splits there ("cc1.exe: fatal error: v\: No such file or directory").
pub(crate) fn tool_safe(path: &Path) -> bool {
    ascii(path) && !(cfg!(windows) && path.as_os_str().to_str().is_some_and(|p| p.contains(' ')))
}

/// Where builds happen — the Rust toolchain, its Cargo home and `native_mods::root` — as a
/// path every build tool can read: `data_dir()` resolved, so the tools are never handed a
/// link (horizon-mixins refuses one, and macOS's /tmp is one). On Windows, when the resolved
/// path isn't [`tool_safe`], [`windows_build_dir`] names the same folder a way MinGW-w64 can open.
pub fn build_dir() -> PathBuf {
    // Tests keep it inside their scratch launcher folder (`data_dir`).
    if !cfg!(test) && std::env::var_os("HORIZON_LAUNCHER_HOME").is_none_or(|p| p.is_empty()) {
        // A location that does not open stands in as the default folders, as
        // `data_location::startup` makes it for the window: never a panic here.
        if let Ok(Some(roots)) = crate::data_location::configured_roots() {
            return roots.build;
        }
    }
    let data = data_dir();
    let _ = fs::create_dir_all(&data);
    let real = data.canonicalize().map(plain).unwrap_or(data);
    if tool_safe(&real) {
        return real;
    }
    #[cfg(windows)]
    return windows_build_dir(&real);
    #[cfg(not(windows))]
    real
}

/// [`build_dir`] when `real` isn't [`tool_safe`]: [`crate::private_build_dir`], a real folder of
/// ProgramData's made for this account alone. Only when it can't be made, the data folder's short
/// (8.3) name, or the data folder itself.
///
/// The short name came first until #6009, and wasn't enough: it is only another spelling of the
/// same folder, and rustc canonicalizes its own path to find its sysroot, which spells the long,
/// Cyrillic name again and hands it to the linker (`x86_64-w64-mingw32-gcc`: "No such file or
/// directory" on `C:/Users/\xca\xe8…`). A folder whose real name is ASCII stays ASCII however a
/// tool resolves it.
#[cfg(windows)]
pub(super) fn windows_build_dir(real: &Path) -> PathBuf {
    use crate::private_build_dir::{lock_to_this_account, private_build_dir, program_data};
    let public = program_data(std::env::var_os("ProgramData").map(PathBuf::from));
    if let Some(dir) = private_build_dir(real, &public, lock_to_this_account) {
        return dir;
    }
    short_path(real)
        .filter(|p| tool_safe(p))
        .unwrap_or_else(|| real.to_path_buf())
}

/// `GetShortPathNameW`: `path`'s short (8.3) name, or None on error. A folder with no short
/// name (the volume may keep none) answers with its long name again, which [`ascii`] refuses.
#[cfg(windows)]
pub(super) fn short_path(path: &Path) -> Option<PathBuf> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    #[link(name = "kernel32")]
    extern "system" {
        fn GetShortPathNameW(long: *const u16, short: *mut u16, len: u32) -> u32;
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let need = unsafe { GetShortPathNameW(wide.as_ptr(), std::ptr::null_mut(), 0) } as usize;
    if need == 0 {
        return None;
    }
    let mut buf = vec![0u16; need];
    let got = unsafe { GetShortPathNameW(wide.as_ptr(), buf.as_mut_ptr(), need as u32) } as usize;
    (got != 0 && got < need).then(|| PathBuf::from(std::ffi::OsString::from_wide(&buf[..got])))
}

pub(crate) fn versions_dir() -> PathBuf {
    data_dir().join("versions")
}

pub fn version_dir(tag: &str) -> PathBuf {
    versions_dir().join(tag)
}

pub(crate) const COMPLETE: &str = ".installed";

/// Whether version `tag` is still installed: its folder holds the mark an install ends with. A
/// player may delete `versions` (or one version's folder) while the window keeps the list it read.
pub fn is_installed(tag: &str) -> bool {
    version_dir(tag).join(COMPLETE).exists()
}

/// The first of `tags` no longer installed, with the installed versions read again, for a window
/// whose list is older than the disk ([`is_installed`]).
pub fn gone(tags: &[&str]) -> Option<(String, Vec<String>)> {
    gone_from(&versions_dir(), tags)
}

/// The installed versions read again when `tag` is installed after all: another launcher or the
/// command line may take a version's mark away for a moment while it replaces it, so Reinstall
/// looks once more before downloading it.
pub fn installed_again(tag: &str) -> Option<Vec<String>> {
    installed_again_in(&versions_dir(), tag)
}

pub(super) fn installed_again_in(versions: &Path, tag: &str) -> Option<Vec<String>> {
    gone_from(versions, &[tag])
        .is_none()
        .then(|| installed_in(versions))
}

pub(super) fn gone_from(versions: &Path, tags: &[&str]) -> Option<(String, Vec<String>)> {
    let gone = tags
        .iter()
        .find(|tag| !versions.join(tag).join(COMPLETE).exists())?;
    Some((gone.to_string(), installed_in(versions)))
}

/// What Prepare and Play say when the version they were asked for is no longer installed: `name`
/// is the version as the window names it.
pub fn version_gone(name: &str) -> String {
    crate::i18n::trf(
        "{version} is no longer on this computer.",
        &[("version", name)],
    )
}

/// Installed versions, newest tag first.
pub fn installed() -> Vec<String> {
    installed_in(&versions_dir())
}

pub(super) fn installed_in(versions: &Path) -> Vec<String> {
    installed_checked_in(versions).unwrap_or_default()
}

pub(crate) fn installed_checked() -> Result<Vec<String>, String> {
    installed_checked_in(&versions_dir())
}

pub(super) fn installed_checked_in(versions: &Path) -> Result<Vec<String>, String> {
    let read = || -> std::io::Result<Vec<String>> {
        let entries = match fs::read_dir(versions) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !versions.is_symlink() => {
                return Ok(Vec::new());
            }
            Err(e) => return Err(e),
        };
        let mut tags = Vec::new();
        for entry in entries {
            let entry = entry?;
            let Ok(tag) = entry.file_name().into_string() else {
                continue;
            };
            if entry.path().join(COMPLETE).try_exists().or_else(|e| {
                // The versions folder can also hold temporary files from installation.
                if e.kind() == std::io::ErrorKind::NotADirectory {
                    Ok(false)
                } else {
                    Err(e)
                }
            })? {
                tags.push(tag);
            }
        }
        Ok(tags)
    };
    let mut tags = read().map_err(|e| format!("{}: {e}", versions.display()))?;
    newest_first(&mut tags, crate::nightly::published_at);
    Ok(tags)
}

/// `installed` with `tag` too, in the order [`installed`] will list them, and whether that order is
/// certain ([`newest_first`]).
pub(crate) fn installed_with(mut installed: Vec<String>, tag: &str) -> (Vec<String>, bool) {
    if !installed.iter().any(|t| t == tag) {
        installed.push(tag.to_owned());
    }
    let certain = newest_first(&mut installed, crate::nightly::published_at);
    (installed, certain)
}

/// Sorts `tags` newest first: by [`release_order`], then Nightlies of one day by when they came
/// out (`published`, `YYYY-MM-DD HH:MM` UTC), then by the tag, so the order never depends on the
/// folder listing. False when two Nightlies of one day had no time to tell them apart.
pub(super) fn newest_first(
    tags: &mut [String],
    published: impl Fn(&str) -> Option<String>,
) -> bool {
    let mut keyed: Vec<_> = tags
        .iter()
        .map(|t| {
            let when = crate::nightly::date_of(t).and_then(|_| published(t));
            (release_order(t), when, t.clone())
        })
        .collect();
    keyed.sort_by(|a, b| b.cmp(a));
    let told_apart = keyed.windows(2).all(|w| {
        !(matches!(w[0].0, ReleaseOrder::Nightly(_))
            && w[0].0 == w[1].0
            && (w[0].1.is_none() || w[1].1.is_none()))
    });
    for (slot, (_, _, tag)) in tags.iter_mut().zip(keyed) {
        *slot = tag;
    }
    told_apart
}

/// Keep the approved executable, controller and staged dependencies on one
/// install through the launch handshake, even for a same-tag reinstall.
pub struct AgentBuildGuard {
    _version: installation::VersionLock,
    _publication: horizon_platform::mod_package::runtime_leases::Publication,
}

pub fn hold_agent_build(tag: &str) -> Result<AgentBuildGuard, String> {
    let publication = crate::run_leases::installation().map_err(crate::native_mods::cache_error)?;
    let installed = resolve_version(Some(tag))?;
    let version = installation::try_version_lock_in(&versions_dir(), &installed)
        .ok_or_else(|| crate::native_mods::cache_error(crate::native_cache::Error::Busy))?;
    Ok(AgentBuildGuard {
        _version: version,
        _publication: publication,
    })
}

/// Removes `tag` unless an instance or program uses it, or a native build takes its resources.
/// A build that predates runtime leases takes none, so no lease can ever prove its
/// folder unused: the check [`in_use`] makes here is that proof, and it stands beside the removal
/// it justifies. Both vetoes belong to this path, so every caller inherits them; the dependency
/// one runs inside the removal's exclusive publication lock, so an install that finishes in
/// between cannot lose the base it started from.
pub(crate) fn remove(tag: &str) -> Result<(), String> {
    // Hold the instance store lock through the deletion so a pin cannot land after the check.
    let _store_lock = crate::instances::lock_store(&data_dir())?;
    let installed = installed_checked()?;
    if !installed.iter().any(|t| t == tag) {
        return Err(format!("{tag} is not installed."));
    }
    if let Some(instance) = crate::instances::version_user(&installed, tag)? {
        return Err(crate::i18n::trf(
            "In use by {names}. Pick another version for it first.",
            &[("names", &instance)],
        ));
    }
    if in_use(tag) {
        return Err(format!("{tag} is running. Quit it first."));
    }
    let dir = version_dir(tag);
    let veto = || match crate::native_mods::resource_dependent(tag) {
        Some(build) => Err(crate::native_cache::Error::Dependent(build)),
        None => Ok(()),
    };
    crate::cache_cleanup::delete_unleased_game_unit(&dir, veto)
        .map_err(crate::native_mods::cache_error)?;
    forget_prepared();
    Ok(())
}

// A worker can finish changing files under an installed tag after the window gets
// the install or reuse result. Each window observes these completions on its next drain.
pub(super) static VERSION_WRITES: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// Latest completion of a background write to an installed version in this launcher.
pub fn version_writes() -> u64 {
    VERSION_WRITES.load(std::sync::atomic::Ordering::Acquire)
}

pub(crate) fn version_files_changed() {
    VERSION_WRITES.fetch_add(1, std::sync::atomic::Ordering::Release);
}

/// The bytes each installed version takes on disk, and what they take together: a file several
/// versions share by hard link (`copy_resources`) counts in each of them and once in the total.
/// A clone counts in both: filesystems do not say what clones share, so there the total is more
/// than the disk space used.
pub fn disk_use(tags: &[String]) -> (Vec<(String, u64)>, u64) {
    disk_use_of(&versions_dir(), tags)
}

pub(super) fn disk_use_of(versions: &Path, tags: &[String]) -> (Vec<(String, u64)>, u64) {
    use crate::storage::{sum_new, survey_readable};
    use std::collections::HashSet;
    let mut seen = HashSet::new();
    let mut total = 0u64;
    let each = tags.iter().map(|tag| {
        let files = survey_readable(&versions.join(tag));
        total = total.saturating_add(sum_new(&files, &mut seen));
        (tag.clone(), sum_new(&files, &mut HashSet::new()))
    });
    let each = each.collect();
    (each, total)
}

// ----- Shared steps for the front ends -----------------------------------------------------------

/// A requested installed version, or the launcher's default Nightly resolution.
pub fn resolve_version(requested: Option<&str>) -> Result<String, String> {
    let installed = installed();
    if let Some(tag) = requested {
        return installed
            .iter()
            .find(|t| *t == tag)
            .cloned()
            .ok_or_else(|| format!("{tag} is not installed."));
    }
    let settings = Settings::load();
    crate::nightly::latest_for(&installed, settings.selected.as_deref())
        .ok_or_else(no_version_installed)
}

/// What a command that needs an installed version says when there is none: the way to get one.
pub fn no_version_installed() -> String {
    use crate::i18n::tr;
    format!(
        "{} {}",
        tr("No version is installed yet."),
        tr("Run `horizon-launcher install latest` to get one.")
    )
}

/// Removes an installed version unless an instance or program uses it. Refreshes the compatibility
/// selection if it pointed at the removed build.
pub fn remove_version(tag: &str) -> Result<(), String> {
    remove(tag)?;
    crate::storage::eviction::request_cleanup();
    // The version is gone either way: a failed selection refresh must not
    // report the completed removal as a failure (a stale pick naming the tag
    // resolves through the installed fallbacks).
    if let Err(e) = refresh_selection_after_removal(tag) {
        eprintln!("Removed {tag}, but the selection could not be refreshed: {e}");
    }
    Ok(())
}

pub(super) fn refresh_selection_after_removal(tag: &str) -> Result<(), String> {
    Settings::edit_selection(None, |settings| {
        if ![settings.selected.as_deref(), settings.following.as_deref()].contains(&Some(tag)) {
            return false;
        }
        let newest = crate::nightly::latest_for(&installed(), None);
        settings.selected = newest.clone();
        settings.following = newest;
        true
    })
}

/// How many of the newest managed versions of each kind stay installed by default.
pub(super) const KEEP_NEWEST: usize = 2;

/// Only Nightlies installed by an update may be removed automatically. Absence of this marker
/// means a manual install or a version from an older launcher whose origin is unknown.
pub(super) const AUTO_INSTALLED: &str = ".auto-installed";

pub(crate) fn auto_installed(tag: &str) -> bool {
    version_dir(tag).join(AUTO_INSTALLED).is_file()
}

pub fn mark_auto_installed(tag: &str) -> Result<(), String> {
    let dir = version_dir(tag);
    if !dir.join(COMPLETE).is_file() {
        return Err(format!("{tag} is not installed."));
    }
    fs::write(dir.join(AUTO_INSTALLED), "").map_err(|e| e.to_string())
}

/// Keep the newest releases and automatically installed Nightlies separately. Manual and legacy
/// Nightlies are outside the quota. Instance versions stay protected.
pub(super) fn stale_versions(
    installed: &[String],
    keep: usize,
    protected: &[String],
    auto: impl Fn(&str) -> bool,
) -> Vec<String> {
    let (mut releases, mut nightlies) = (0, 0);
    installed
        .iter()
        .filter(|t| {
            if is_game_tag(t) {
                releases += 1;
                releases > keep
            } else if crate::nightly::date_of(t).is_some() && auto(t) {
                nightlies += 1;
                nightlies > keep
            } else {
                false
            }
        })
        .filter(|t| !protected.contains(t))
        .cloned()
        .collect()
}

/// Whether a running program was started from the version's folder: the game and a server take
/// their program and `--resources` from it. Windows refuses to delete a running program's files,
/// so there the delete itself fails. A listing we cannot read — `ps` missing, failing, or
/// answering something else — counts as running: a removal is the wrong place to guess.
#[cfg(unix)]
pub(crate) fn in_use(tag: &str) -> bool {
    let folder = format!("{}/", version_dir(tag).display());
    // A client started as `./horizon-client` from its own folder names no absolute path, and its
    // relative `--resources` names the folder by its last component only (#18393 review).
    let named = format!("{tag}/");
    Command::new("ps")
        .args(["-A", "-ww", "-o", "args="])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .is_none_or(|out| {
            let listing = String::from_utf8_lossy(&out.stdout);
            listing.contains(&folder) || listing.contains(&named)
        })
}

#[cfg(windows)]
pub(crate) fn in_use(tag: &str) -> bool {
    crate::windows_runtime::in_use(&version_dir(tag))
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn in_use(_tag: &str) -> bool {
    false
}

/// Deletes the release versions nothing needs after an install or update, unless the player
/// turned that off, keeping the just-installed version, the newest few, and the builds in use.
/// Failed removals are logged. Returns the versions deleted.
pub fn prune_old_versions(just_installed: &str) -> Vec<String> {
    let Ok(settings) = Settings::load_checked() else {
        return Vec::new();
    };
    if !settings.auto_prune() {
        return Vec::new();
    }
    let installed = installed();
    let mut protected = match crate::instances::protected_versions(&installed, &settings) {
        Ok(protected) => protected,
        Err(e) => {
            eprintln!("Could not check instance versions before pruning: {e}");
            return Vec::new();
        }
    };
    protected.push(just_installed.to_owned());
    prune_versions(stale_versions(
        &installed,
        settings.keep_newest(),
        &protected,
        auto_installed,
    ))
}

pub(super) fn prune_versions(candidates: Vec<String>) -> Vec<String> {
    let mut gone = Vec::new();
    for tag in candidates {
        if crate::native_mods::resource_dependents(&tag) {
            eprintln!("Keeping old version {tag}: a native build uses its resources.");
            continue;
        }
        if in_use(&tag) {
            eprintln!("Keeping old version {tag}: the game is running from it.");
            continue;
        }
        match remove(&tag) {
            Ok(()) => {
                eprintln!("Removed old version {tag}.");
                gone.push(tag);
            }
            Err(e) => eprintln!("Could not remove old version {tag}: {e}"),
        }
    }
    gone
}
