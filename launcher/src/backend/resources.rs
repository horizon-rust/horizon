//! Prepared resource inspection, caching, reuse, runtime report repair, and asset completion.
use super::*;

/// The Minecraft version a Horizon build targets, from its research-lock.json.
pub fn game_version(tag: &str) -> String {
    game_version_at(&version_dir(tag))
}

pub(super) fn read_json(path: &Path) -> Option<serde_json::Value> {
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

pub(super) fn game_version_at(dir: &Path) -> String {
    read_json(&dir.join("research-lock.json"))
        .and_then(|v| v["minecraft"]["version"].as_str().map(String::from))
        .unwrap_or_else(|| horizon_platform::version::VANILLA_VERSION.into())
}

pub fn resources(tag: &str) -> PathBuf {
    resources_at(&version_dir(&prepared_in(tag)))
}

/// The version whose folder holds `tag`'s prepared files: a native build's base, since the build
/// shares its base's resources (`native_mods::copy_base`); else `tag`. Preparing `tag` prepares
/// this one, or [`is_prepared`] would never see the files.
pub fn prepared_in(tag: &str) -> String {
    crate::native_mods::about(tag).map_or_else(|| tag.to_owned(), |about| about.base)
}

/// The version `prepare --version <tag>` prepares, and the native build it prepares it for when
/// they differ: a native build reads its base's prepared files ([prepared_in]), so preparing the
/// build prepares the base, and the command names both.
pub fn prepare_target(tag: &str) -> (String, Option<String>) {
    let prepared = prepared_in(tag);
    let native = (prepared != tag).then(|| tag.to_owned());
    (prepared, native)
}

pub(super) fn resources_at(dir: &Path) -> PathBuf {
    dir.join(".local/horizon-client").join(game_version_at(dir))
}

pub(super) const RESOURCES_MANIFEST: &str = "horizon-resources.json";

/// How long a drawn page believes an answer of [`is_prepared`] without looking at the disk again.
/// What the launcher itself changes (a preparation, an install, a removal) drops it at once
/// ([`forget_prepared`]); this only bounds how late a change made by another process shows.
pub(super) const PREPARED_TTL: std::time::Duration = std::time::Duration::from_secs(5);

/// The answers of [`is_prepared`]: version folder, whether it was prepared, when that was checked.
#[derive(Default)]
pub(super) struct PreparedCache(pub(super) Vec<(PathBuf, bool, std::time::Instant)>);

impl PreparedCache {
    pub(super) fn get(&self, dir: &Path, now: std::time::Instant) -> Option<bool> {
        let (_, prepared, at) = self.0.iter().find(|(d, ..)| d == dir)?;
        (now.saturating_duration_since(*at) < PREPARED_TTL).then_some(*prepared)
    }

    pub(super) fn put(&mut self, dir: &Path, prepared: bool, now: std::time::Instant) {
        self.0.retain(|(d, ..)| d != dir);
        self.0.push((dir.to_path_buf(), prepared, now));
    }
}

pub(super) static PREPARED: Mutex<PreparedCache> = Mutex::new(PreparedCache(Vec::new()));

pub(super) fn lock_prepared(
    cache: &Mutex<PreparedCache>,
) -> std::sync::MutexGuard<'_, PreparedCache> {
    cache.lock().unwrap_or_else(|e| e.into_inner())
}

/// The answer kept for `dir`, else `check()` (run without the lock held), kept.
pub(super) fn cached_prepared(
    cache: &Mutex<PreparedCache>,
    dir: &Path,
    now: std::time::Instant,
    check: impl FnOnce() -> bool,
) -> bool {
    if let Some(known) = lock_prepared(cache).get(dir, now) {
        return known;
    }
    let prepared = check();
    lock_prepared(cache).put(dir, prepared, now);
    prepared
}

/// Whether `tag` is prepared, as a page being drawn asks it (every frame, for each version it
/// shows): an answer stands for [`PREPARED_TTL`], so a frame does no file reads. Anything that
/// must not act on a stale answer (starting the game or a server) calls [`check_prepared`].
pub fn is_prepared(tag: &str) -> bool {
    cached_prepared(
        &PREPARED,
        &version_dir(tag),
        std::time::Instant::now(),
        || {
            complete_reports_for(tag);
            prepared_at(&resources(tag))
        },
    )
}

/// Whether `tag` is prepared, checked on the disk now: `research-lock.json`, the manifest and
/// every prepared table are read. The answer replaces the one [`is_prepared`] keeps.
pub fn check_prepared(tag: &str) -> bool {
    complete_reports_for(tag);
    checked_prepared(
        &PREPARED,
        &version_dir(tag),
        &resources(tag),
        std::time::Instant::now(),
    )
}

pub(super) fn checked_prepared(
    cache: &Mutex<PreparedCache>,
    dir: &Path,
    resources: &Path,
    now: std::time::Instant,
) -> bool {
    let prepared = prepared_at(resources);
    lock_prepared(cache).put(dir, prepared, now);
    prepared
}

/// Completes the runtime reports before a launch, page or hosted server judges the prepared
/// folder. Older preparations left them in `.local/datagen/out/reports`, and copies made by
/// `reuse_prepared` leave them out until a matching source is found.
pub(crate) fn complete_reports_for(tag: &str) -> bool {
    complete_reports(&versions_dir(), &prepared_in(tag))
}

/// The same report repair for callers that validate an explicit versions directory, such as the
/// managed-server setup tests.
pub(crate) fn complete_reports_in(versions: &Path, tag: &str) -> bool {
    complete_reports(versions, tag)
}

/// Marks `tag`'s prepared resources (its base's, for a native build) as needing a new
/// preparation: the game refused them, though they looked whole here. Without the manifest
/// [`is_prepared`] says no and the preparer redoes every step instead of keeping earlier output.
pub fn unprepare(tag: &str) -> Result<(), String> {
    let manifest = resources(tag).join(RESOURCES_MANIFEST);
    let removed = match fs::remove_file(&manifest) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("{}: {e}", manifest.display()))
        }
        _ => Ok(()),
    };
    forget_prepared();
    removed
}

/// Whether a game that ended with `summary` (its crash report's error) stopped because its
/// prepared resources are missing, damaged or from another version: the game names the preparer or
/// fails loading a required vanilla colormap from the prepared files.
pub fn crash_needs_prepare(summary: &str) -> bool {
    summary.contains("horizon-prepare")
        || (summary.contains("assets/minecraft/textures/colormap/")
            && summary.contains(".png: entity not found"))
}

/// Drops what [`is_prepared`] remembers: a preparation, install or removal changed the disk.
pub fn forget_prepared() {
    lock_prepared(&PREPARED).0.clear();
}

/// Whether the prepared folder `resources` is usable: its manifest is a JSON
/// document and no top-level table a killed preparation or an interrupted
/// copy left empty. Such a folder used to count as prepared, so Play started
/// the game on it and the loader crashed on the empty file.
pub(crate) fn prepared_at(resources: &Path) -> bool {
    let Some(manifest) = read_json(&resources.join(RESOURCES_MANIFEST)) else {
        return false;
    };
    // A required texture is a cheap check for incomplete client extraction.
    if manifest.get("resource_files").is_some()
        && !resources
            .join("assets/minecraft/textures/colormap/grass.png")
            .is_file()
    {
        return false;
    }
    if !REQUIRED_RUNTIME_REPORTS
        .iter()
        .all(|name| readable(&resources.join(name)))
    {
        return false;
    }
    // A missing command report is optional unless we removed a damaged report.
    if resources.join(REPORT_DAMAGED).exists() && !readable(&resources.join("commands.json")) {
        return false;
    }
    let Ok(entries) = fs::read_dir(resources) else {
        return false;
    };
    entries.flatten().all(|entry| {
        let path = entry.path();
        entry.file_name() != prepare::PREPARING
            && (path.extension() != Some(std::ffi::OsStr::new("json"))
                || fs::metadata(&path).is_ok_and(|meta| meta.len() > 0))
    })
}

/// Whether a version's resources hold Minecraft's sounds, which `sounds` copies from the player's own
/// install beside the preparation. A version prepared while that copy failed (Mojang's republished 26.3
/// asset index, #1076), or one that reused such a version's resources, plays no sound at all (#1035).
pub fn has_sounds(tag: &str) -> bool {
    sounds_in(&resources(tag))
}

pub(super) fn sounds_in(resources: &Path) -> bool {
    // What the game's sound registry reads (horizon-client sound_events.rs).
    resources.join("assets/minecraft/sounds.json").is_file()
}

/// What the Play page says of a version's resources.
pub fn resources_summary(prepared: bool, sounds: bool, version: &str) -> String {
    match (prepared, sounds) {
        (false, _) => trf(
            "Not prepared. Horizon needs the files of your own Minecraft {version}.",
            &[("version", version)],
        ),
        (true, true) => trf("Prepared for Minecraft {version}", &[("version", version)]),
        (true, false) => trf(
            "Prepared for Minecraft {version}, without its sounds: the game will be silent. \
             Prepare again to copy them from your Minecraft install.",
            &[("version", version)],
        ),
    }
}

/// Whether the resources `from` prepared are the ones preparing `to` would make: both pin the same
/// Minecraft jars (research-lock.json) and their preparers make the same output. A preparer
/// declares what it makes with `OUTPUT_VERSION` (crates/horizon-prepare/src/lib.rs, whose sources
/// ship in the release folder), bumped by hand when the output changes and checked by CI
/// (tools/prepare_output.py), so a release that changes the preparer's code but not its output
/// keeps the resources. Preparers from before the number are known by their sources
/// (`LEGACY_OUTPUT_VERSIONS`); older ones still are compared file by file (`same_preparer`).
pub(super) fn resources_compatible(from: &Path, to: &Path, manifest: &serde_json::Value) -> bool {
    let pins = |dir: &Path| {
        read_json(&dir.join("research-lock.json")).map(|lock| {
            ["version", "client_sha1", "server_sha1"].map(|k| lock["minecraft"][k].clone())
        })
    };
    let (Some(a), Some(b)) = (pins(from), pins(to)) else {
        return false;
    };
    if a != b || a.iter().any(|v| !v.is_string()) {
        return false;
    }
    match (output_version_at(from), output_version_at(to)) {
        (Some(a), Some(b)) => a == b,
        (None, None) => same_preparer(from, to, manifest),
        _ => false,
    }
}

/// The `OUTPUT_VERSION` of a version folder's preparer: the constant in its sources, or for a
/// preparer from before it, the number `LEGACY_OUTPUT_VERSIONS` gives its fingerprint. None for
/// an unknown older preparer.
pub(super) fn output_version_at(dir: &Path) -> Option<u32> {
    output_version_in(dir, &LEGACY_OUTPUT_VERSIONS)
}

pub(super) fn output_version_in(dir: &Path, legacy: &[(&str, u32)]) -> Option<u32> {
    let crate_dir = dir.join(PREPARER_CRATE);
    let lib = fs::read_to_string(crate_dir.join("src/lib.rs")).ok()?;
    let declared = lib.lines().find_map(|line| {
        line.strip_prefix("pub const OUTPUT_VERSION: u32 = ")?
            .strip_suffix(';')?
            .parse()
            .ok()
    });
    if declared.is_some() {
        return declared;
    }
    let fingerprint = legacy_fingerprint(dir)?;
    legacy
        .iter()
        .find(|(known, _)| *known == fingerprint)
        .map(|&(_, version)| version)
}

/// Preparers from before `OUTPUT_VERSION`, by `legacy_fingerprint`, whose output
/// tools/prepare_output.py measured: what they prepare is version 1's.
pub(super) const LEGACY_OUTPUT_VERSIONS: [(&str, u32); 2] = [
    // v0.2.52 to v0.2.64
    (
        "54218ade1c058b1f15ea4094bf8c1a7893adb37b1ed5cc803ddae8e950c31704",
        1,
    ),
    // v0.2.49 to v0.2.51
    (
        "da9ffe7558129c38b44abf43289e81946fe9f2512e5e07272eeae0cf0b4f1254",
        1,
    ),
];

/// The vanilla exporters those preparers ran (the `*_exporters_sha256` of their manifests), in
/// mods/horizon/src/test/java/dev/horizonlab/parity.
pub(super) const LEGACY_EXPORTERS: [&str; 18] = [
    "ParityData.java",
    "VanillaBlockBehaviourExporter.java",
    "VanillaBlockLandingOracle.java",
    "VanillaBlockStateBindingOracle.java",
    "VanillaCollisionOracle.java",
    "VanillaCommandParseOracle.java",
    "VanillaCreativeTabsExporter.java",
    "VanillaCuboidModelOracle.java",
    "VanillaDamageSourceOracle.java",
    "VanillaEntityAttributeOracle.java",
    "VanillaEntityModelExporter.java",
    "VanillaEntityTypesExporter.java",
    "VanillaFaceVisibilityOracle.java",
    "VanillaGameplayFactsExporter.java",
    "VanillaHeightmapOracle.java",
    "VanillaMobDataExporter.java",
    "VanillaMovementRegistryOracle.java",
    "VanillaPlayerHealthOracle.java",
];

/// A version folder's preparer as the launchers before `OUTPUT_VERSION` compared it: the digest
/// of its sources (`prepare::sources_sha256`) and of the exporters it ran, line endings
/// as checked out ignored.
pub(super) fn legacy_fingerprint(dir: &Path) -> Option<String> {
    use sha2::Digest;
    let sources = prepare::sources_sha256(&dir.join(PREPARER_CRATE))?;
    let mut hash = sha2::Sha256::new();
    hash.update(sources.as_bytes());
    for name in LEGACY_EXPORTERS {
        let path = format!("mods/horizon/src/test/java/dev/horizonlab/parity/{name}");
        let data: Vec<u8> = fs::read(dir.join(&path))
            .ok()?
            .into_iter()
            .filter(|b| *b != b'\r')
            .collect();
        hash.update(format!("{path}\0{}\0", data.len()));
        hash.update(&data);
    }
    Some(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// How launchers before `OUTPUT_VERSION` compared two preparers, for versions older than the
/// ones `LEGACY_OUTPUT_VERSIONS` knows. The manifest records the hashes of the vanilla exporters
/// the resources were made with (mods/horizon/src/test/java/.../parity), and the preparer writes
/// every file and the manifest's `schema`, so both need the same preparer and the same exporter
/// sources. The preparer is crates/horizon-prepare and tools/prepare_native_client.py (the
/// Python preparer of older versions, a wrapper of the binary since); a file only one of the two
/// versions has is a different preparer. The helpers the Python preparer imported (lab.py and
/// the test_*_parity.py modules) change between releases in how they find and check the
/// player's files, which the output does not depend on; they are not compared.
pub(super) fn same_preparer(from: &Path, to: &Path, manifest: &serde_json::Value) -> bool {
    let Some(fields) = manifest.as_object() else {
        return false;
    };
    let mut preparer = vec![PathBuf::from("tools/prepare_native_client.py")];
    for dir in [from, to] {
        preparer.extend(files_under(dir, Path::new(PREPARER_CRATE)));
    }
    let same_or_absent = |path: &Path| match (fs::read(from.join(path)), fs::read(to.join(path))) {
        (Ok(a), Ok(b)) => a == b,
        (Err(a), Err(b)) => {
            a.kind() == std::io::ErrorKind::NotFound && b.kind() == std::io::ErrorKind::NotFound
        }
        _ => false,
    };
    if !preparer.iter().all(|p| same_or_absent(p)) {
        return false;
    }
    let mut sources = vec![
        "mods/horizon/src/test/java/dev/horizonlab/parity/VanillaHeightmapOracle.java".to_string(),
    ];
    for (_, value) in fields
        .iter()
        .filter(|(key, _)| key.ends_with("_exporters_sha256"))
    {
        let Some(files) = value.as_object() else {
            return false;
        };
        sources.extend(files.keys().cloned());
    }
    let same = |source: &str| {
        let path = Path::new(source);
        path.is_relative()
            && path
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
            && matches!((fs::read(from.join(path)), fs::read(to.join(path))), (Ok(a), Ok(b)) if a == b)
    };
    sources.iter().all(|s| same(s))
}

/// Where a version folder keeps the preparer's sources (the release package copies them).
pub(super) const PREPARER_CRATE: &str = "crates/horizon-prepare";

/// The files under `dir/relative`, as paths relative to `dir`.
pub(super) fn files_under(dir: &Path, relative: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir.join(relative)) else {
        return Vec::new();
    };
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let path = relative.join(entry.file_name());
        match entry.file_type() {
            Ok(t) if t.is_dir() => files.extend(files_under(dir, &path)),
            Ok(_) => files.push(path),
            Err(_) => {}
        }
    }
    files
}

pub(crate) fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    copy_dir_except(from, to, None)
}

/// Copy a tree, optionally leaving one preparation-only subtree in the installed version.
pub(crate) fn copy_dir_except(from: &Path, to: &Path, skip: Option<&Path>) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let path = entry.path();
        if Some(path.as_path()) == skip {
            continue;
        }
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_except(&path, &target, skip)?;
        } else {
            prepare::clone_or_copy(&path, &target)?;
        }
    }
    Ok(())
}

/// The folders of prepared resources that hold only members of the pinned client jar and
/// SHA-1-pinned asset objects. Preparers replace these files and never write anything else there,
/// so versions that pin the same jars can share them.
pub(super) const SHARED_RESOURCES: [&str; 2] = ["assets", "data"];

/// Whether the preparer in version folder `dir` replaces the files of `SHARED_RESOURCES`. One
/// from before `REPLACES_SHARED_FILES` writes into them, which would change every version that
/// has the file.
pub(super) fn replaces_shared_files(dir: &Path) -> bool {
    preparer_says(dir, "pub const REPLACES_SHARED_FILES: bool = true;")
}

/// Whether the game in version folder `dir` can use another version's data file
/// (`prepared_files::adopt`). One that can't would have to write its own at its first start.
pub(super) fn adopts_data_file(dir: &Path) -> bool {
    preparer_says(dir, "pub const ADOPTS_DATA_FILE: bool = true;")
}

pub(super) fn preparer_says(dir: &Path, declaration: &str) -> bool {
    fs::read_to_string(dir.join(PREPARER_CRATE).join("src/lib.rs"))
        .is_ok_and(|lib| lib.lines().any(|line| line == declaration))
}

/// Puts the prepared resources at `from` into the new folder `to`, leaving out `skip`. With
/// `link`, `SHARED_RESOURCES` are cloned or hard-linked where the filesystem can. The rest is
/// copied: preparing again rewrites those files in place, which would change both versions.
pub(super) fn copy_resources(
    from: &Path,
    to: &Path,
    skip: &Path,
    link: bool,
) -> std::io::Result<()> {
    pub(super) fn share(from: &Path, to: &Path) -> std::io::Result<()> {
        fs::create_dir_all(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            let (path, target) = (entry.path(), to.join(entry.file_name()));
            let kind = entry.file_type()?;
            if kind.is_dir() {
                share(&path, &target)?;
            } else if kind.is_file() {
                prepare::clone_link_or_copy(&path, &target)?;
            } else {
                prepare::clone_or_copy(&path, &target)?;
            }
        }
        Ok(())
    }
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let (path, target) = (entry.path(), to.join(entry.file_name()));
        if path == skip {
            continue;
        }
        if !entry.file_type()?.is_dir() {
            prepare::clone_or_copy(&path, &target)?;
        } else if link
            && SHARED_RESOURCES
                .iter()
                .any(|name| entry.file_name() == *name)
        {
            share(&path, &target)?;
        } else {
            copy_dir(&path, &target)?;
        }
    }
    Ok(())
}

/// After an install: when `tag` is not prepared but another installed version made the same
/// resources, takes them over (`copy_resources`). The player then needs neither their Minecraft
/// folder nor a new preparation to play a release that only changed Horizon. Returns the version
/// they came from.
pub(super) fn reuse_prepared(versions: &Path, tag: &str) -> Option<String> {
    let target = versions.join(tag);
    let to = resources_at(&target);
    let version = game_version_at(&target);
    // The staging folders killed copies left beside it, from earlier starts: removed, so they
    // neither pile up nor make the next copy start beside one. A copy still running is left be.
    let copying = sweep_copy_partials(to.parent().unwrap_or(&to), &version, process_alive);
    // A native build reads its base's prepared files (`resources`): its own folder is never
    // opened, so copying into it would only repeat every start until one copy finishes.
    if crate::native_mods::is_native(tag) || copying {
        return None;
    }
    // A repair can leave a nonempty target without a manifest. We cannot
    // publish over it, so don't stage a full copy for each possible donor.
    match fs::read_dir(&to) {
        Ok(mut entries) => {
            entries.next().is_none().then_some(())?;
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return None,
    }
    for other in installed_in(versions).into_iter().filter(|t| t != tag) {
        let source = versions.join(&other);
        if game_version_at(&source) != version {
            continue;
        }
        let from = resources_at(&source);
        // Don't create lock files in an empty folder: it may be the next
        // target in this sweep. Read the actual manifest under lock below.
        if !from.join(RESOURCES_MANIFEST).is_file() {
            continue;
        }
        // Copied while no install swaps `other`'s folder (`version_lock`); skipped while one does.
        let Some(_copying) = installation::try_version_lock_in(versions, &other) else {
            continue;
        };
        // A donor must stay complete from validation through publication.
        let Some(_preparing) = try_preparation_locks(&source, &from) else {
            continue;
        };
        let Some(manifest) = read_json(&from.join(RESOURCES_MANIFEST)) else {
            continue;
        };
        if !resources_compatible(&source, &target, &manifest) {
            continue;
        }
        // Never spreads a damaged report.
        if !prepared_at(&from) || has_cut_off_report(&from) {
            continue;
        }
        // Copied beside it and renamed when complete: an interrupted copy is never "prepared".
        // The name is this call's own, as the window's start and an install can both copy.
        static COPIES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = COPIES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let partial = to.with_file_name(format!(".{version}.partial-{}-{n}", std::process::id()));
        let lock = partial.with_file_name(format!(
            "{}.lock",
            partial.file_name().unwrap_or_default().to_string_lossy()
        ));
        if let Some(parent) = to.parent() {
            if fs::create_dir_all(parent).is_err() {
                return None;
            }
        }
        // Held for the copy's lifetime, so a sweep tells this copy from a killed one by its
        // lock, not by its pid (which another process may reuse). Skip the copy if the lock
        // cannot be taken rather than proceeding unlocked.
        let Ok(held) = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(&lock)
        else {
            return None;
        };
        if held.try_lock().is_err() {
            return None;
        }
        // Removed however this copy ends, a panic included: a failed copy never stays behind.
        struct RemoveOnDrop {
            partial: PathBuf,
            lock: PathBuf,
            held: Option<fs::File>,
        }
        impl Drop for RemoveOnDrop {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.partial);
                #[cfg(unix)]
                {
                    let _ = fs::remove_file(&self.lock);
                    self.held.take();
                }
                #[cfg(not(unix))]
                {
                    // Closed first: Windows refuses to remove a file still open.
                    self.held.take();
                    let _ = fs::remove_file(&self.lock);
                }
            }
        }
        let _staged = RemoveOnDrop {
            partial: partial.clone(),
            lock,
            held: Some(held),
        };
        let _ = fs::remove_dir_all(&partial);
        // Without the data file: it names its own root, so the copy has to adopt it (below).
        let data_file = from.join(prepared_files::FILE_NAME);
        // Either version may prepare again later, with its own preparer.
        let link = replaces_shared_files(&source) && replaces_shared_files(&target);
        let copied = copy_resources(&from, &partial, &data_file, link).and_then(|_| {
            if to.join(RESOURCES_MANIFEST).exists() {
                return Ok(false); // Prepared meanwhile, by another copy or the player.
            }
            // Check the staged reports before publishing them too.
            if has_cut_off_report(&partial) {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
            // Before the rename: Play may add to the new version's files as soon as they are
            // there (`complete_assets_in`). Without one, `write_data_file` writes it.
            if link && adopts_data_file(&target) {
                let place = prepare::clone_link_or_copy;
                if let Err(e) = prepared_files::adopt(&partial, &to, &from, readers(), place) {
                    eprintln!("{tag}: the data file of {other} was not shared: {e}");
                }
            }
            // A repair may have removed its manifest. Never delete its lock,
            // marker or output. A nonempty directory also blocks the rename.
            let _ = fs::remove_dir(&to);
            fs::rename(&partial, &to).map(|_| true)
        });
        match copied {
            Ok(true) => return Some(other),
            Ok(false) => return None,
            Err(_) => {}
        }
    }
    None
}

/// Removes the staging folders a killed copy of `version`'s resources left beside it
/// (`.<version>.partial-<pid>-<n>` and any orphaned `.lock` files), whose copy is gone. Returns
/// whether a copy of a running process is there, which this start leaves alone.
pub(super) fn sweep_copy_partials(
    parent: &Path,
    version: &str,
    alive: impl Fn(u32) -> bool,
) -> bool {
    let prefix = format!(".{version}.partial-");
    let mut partials = std::collections::BTreeSet::new();
    for entry in fs::read_dir(parent).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with(&prefix) {
            continue;
        }
        let stem = name.strip_suffix(".lock").unwrap_or(&name);
        partials.insert(stem.to_owned());
    }
    let mut running = false;
    for name in partials {
        let rest = &name[prefix.len()..];
        let partial = parent.join(&name);
        let lock = parent.join(format!("{name}.lock"));
        // A copy holds its lock file while it runs; a killed copy's is free. One from an older
        // launcher has none, and its pid is all there is to go on.
        match fs::File::open(&lock) {
            Ok(file) => {
                if file.try_lock().is_err() {
                    running = true;
                    continue;
                }
                // Keep the lock held while removing the staging folder so a new copy with a
                // recycled pid and counter cannot recreate it in the gap.
                let _ = fs::remove_dir_all(&partial);
                #[cfg(unix)]
                {
                    let _ = fs::remove_file(&lock);
                    drop(file);
                }
                #[cfg(not(unix))]
                {
                    // Closed first: Windows refuses to remove a file still open.
                    drop(file);
                    let _ = fs::remove_file(&lock);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let copying = rest
                    .split('-')
                    .next()
                    .and_then(|pid| pid.parse::<u32>().ok())
                    .is_some_and(&alive);
                if copying {
                    running = true;
                } else {
                    let _ = fs::remove_dir_all(&partial);
                }
            }
            Err(_) => {
                running = true;
            }
        }
    }
    running
}

/// What an install does once its folder is in place (an imported build's too, `build_import`):
/// another installed version's resources if it has none, whatever its resources lack, then its
/// data file and the game's startup caches.
pub(crate) fn reuse_prepared_for(tag: &str) {
    let about = crate::native_mods::about(tag);
    let tag = about.as_ref().map_or(tag, |about| about.base.as_str());
    reuse_files(tag);
    spawn_cache_preparation(tag);
}

// No background reader until the picker has decided to keep the folder.
pub(super) fn reuse_files(tag: &str) {
    if reuse_prepared(&versions_dir(), tag).is_some() {
        version_files_changed();
    }
    complete_reports_for(tag);
    complete_assets(tag);
    forget_prepared();
}

/// On a thread of its own: the version's data file, then the game's startup caches, so a
/// version supplied with resources pays neither on its first start.
pub(super) fn spawn_cache_preparation(tag: &str) {
    let resources = resources(tag);
    let version = tag.to_owned();
    let spawned = std::thread::Builder::new()
        .name("Prepared data file".into())
        .spawn(move || {
            if let Err(e) = write_data_file(&resources) {
                eprintln!("{}: not written: {e}", resources.display());
            }
            if let Err(e) = prepare_game_caches(&version) {
                eprintln!("{version}: the startup caches were not written: {e}");
            }
        });
    if let Err(e) = spawned {
        eprintln!("{tag}: the data file was not written: {e}");
    }
}

/// Writes a prepared version's `horizon-data.bin` so its first start already reads one file, not
/// thousands: over a minute under Windows Defender (#1961), and a player who updates would pay it
/// after every update. After `complete_assets`, as the file answers "missing" for what it lacks.
/// The game still writes it when this didn't finish. Only looks for the file, as
/// `prepared_files::open` keeps it open for the whole run, which would stop a removal on Windows.
pub(super) fn write_data_file(resources: &Path) -> std::io::Result<()> {
    if !prepared_at(resources) || resources.join(prepared_files::FILE_NAME).exists() {
        return Ok(());
    }
    let written = prepared_files::write_with_readers(resources, readers());
    // Even on failure a scan could have counted the now-removed temporary file.
    version_files_changed();
    written
}

/// How many threads read a version's prepared files, for its data file.
pub(super) fn readers() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get().min(8))
}

/// Runs the game once without a window (`--warm-cache`) so the snapshots it keeps in the game
/// folder's `.horizon-cache` exist before the first start, as they do before every later one. The
/// game reads a snapshot that is still valid for its build and sources and writes only the others,
/// so an install that changed nothing they depend on costs a load and no more.
pub(super) fn prepare_game_caches(tag: &str) -> std::io::Result<()> {
    if !prepared_at(&resources(tag)) {
        return Ok(());
    }
    let status = client_command(tag)
        .arg("--warm-cache")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()?;
    status
        .success()
        .then_some(())
        .ok_or_else(|| std::io::Error::other(format!("the game ended with {status}")))
}

pub(super) fn reuse_prepared_in(versions: &Path) -> Vec<(String, String)> {
    let mut tags = installed_in(versions);
    tags.reverse();
    let complete = || {
        for tag in &tags {
            complete_reports(versions, tag);
        }
    };
    // First, so a version repaired here can serve one without resources; then the new copies.
    complete();
    let reused = tags
        .iter()
        .filter_map(|tag| reuse_prepared(versions, tag).map(|from| (tag.clone(), from)))
        .collect();
    complete();
    reused
}

/// The data generator reports the game reads at run time: the built-in registries' network ids
/// (without them no server can be joined or hosted) and the command tree.
pub(super) const RUNTIME_REPORTS: [&str; 2] = ["registries.json", "commands.json"];
/// Only the registry report is required for game startup. The command report is optional and is
/// repaired when a matching source is available.
pub(super) const REQUIRED_RUNTIME_REPORTS: [&str; 1] = ["registries.json"];

/// Left in resources a damaged report was removed from (`prepared_at`).
pub(super) const REPORT_DAMAGED: &str = "horizon-report-damaged";

/// Whether the report at `path` is whole by its ends: it starts with `{` and ends with `}`. Reads
/// only those, as every start asks this of every version. A power cut leaves a file of zero bytes
/// or a cut-off one. Err when it could not be read, which says nothing about the file.
pub(super) fn look(path: &Path) -> std::io::Result<bool> {
    use std::io::{Seek, SeekFrom};
    let mut file = fs::File::open(path)?;
    let length = file.metadata()?.len();
    let mut end = Vec::new();
    (&file).take(64).read_to_end(&mut end)?;
    let starts = end.trim_ascii_start().starts_with(b"{");
    file.seek(SeekFrom::Start(length.saturating_sub(64)))?;
    end.clear();
    file.read_to_end(&mut end)?;
    Ok(starts && end.trim_ascii_end().ends_with(b"}"))
}

pub(super) fn readable(path: &Path) -> bool {
    matches!(look(path), Ok(true))
}

/// Whether the report at `path` was read and is wrong.
pub(super) fn damaged(path: &Path) -> bool {
    matches!(look(path), Ok(false))
}

/// Whether the report at `path` is whole JSON: asked before it is copied, as a cut-off file can
/// still end in `}`.
pub(super) fn parses(path: &Path) -> bool {
    read_json(path).is_some()
}

/// Whether a report in `resources` is there but not whole JSON. A missing one is
/// `complete_reports`' to add.
pub(super) fn has_cut_off_report(resources: &Path) -> bool {
    RUNTIME_REPORTS
        .iter()
        .map(|name| resources.join(name))
        .any(|report| report.exists() && !parses(&report))
}

/// The preparer's own locks on the version at `target` and its resources, without waiting. None
/// while a preparation, which writes the reports in place, holds one.
pub(super) fn try_preparation_locks(target: &Path, resources: &Path) -> Option<Vec<fs::File>> {
    [target.join(".local"), resources.to_owned()]
        .iter()
        .map(|dir| {
            let file = fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(dir.join(prepare::LOCK))
                .ok()?;
            file.try_lock().ok()?;
            Some(file)
        })
        .collect()
}

/// Puts the data generator reports the game reads at run time (`RUNTIME_REPORTS`) into a prepared version's
/// resources when they are missing or damaged. Preparers before they shipped there left them only in the
/// scratch output of the version that ran the data generator (`.local/datagen/out/reports`),
/// and resources copied from another version (`reuse_prepared`) came without them. They depend
/// only on the server jar, so the version's own scratch output or any installed version pinning
/// the same jar serves, and no new preparation is needed. A damaged report none of them can
/// replace is removed (`remove_damaged_report`). Nothing is changed while a preparation runs, or
/// for a report that cannot be read. Returns whether none is left to repair.
pub(super) fn complete_reports(versions: &Path, tag: &str) -> bool {
    let target = versions.join(tag);
    let to = resources_at(&target);
    if !to.join(RESOURCES_MANIFEST).exists() {
        return false;
    }
    let wanting = || -> Vec<&str> {
        let wants = |name: &&str| match look(&to.join(name)) {
            Ok(whole) => !whole,
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        };
        RUNTIME_REPORTS.into_iter().filter(wants).collect()
    };
    if wanting().is_empty() {
        return true;
    }
    let Some(_locks) = try_preparation_locks(&target, &to) else {
        return false;
    };
    let server = |dir: &Path| {
        read_json(&dir.join("research-lock.json")).and_then(|lock| {
            let pins = ["version", "server_sha1"].map(|k| lock["minecraft"][k].clone());
            pins.iter().all(|v| v.is_string()).then_some(pins)
        })
    };
    let Some(pins) = server(&target) else {
        return false;
    };
    let reports = |dir: &Path| dir.join(".local/datagen/out/reports");
    let mut sources = vec![reports(&target)];
    for other in installed_in(versions).into_iter().filter(|t| t != tag) {
        let dir = versions.join(&other);
        if server(&dir).as_ref() == Some(&pins) {
            sources.push(resources_at(&dir));
            sources.push(reports(&dir));
        }
    }
    let mut complete = true;
    let mut changed = false;
    // Looked at again, now that no preparation can be writing them.
    for name in wanting() {
        let Some(from) = sources.iter().map(|s| s.join(name)).find(|p| parses(p)) else {
            complete = false;
            if damaged(&to.join(name)) {
                changed |= remove_damaged_report(&to, &reports(&target), name);
            }
            continue;
        };
        // Copied beside it and renamed: an interrupted copy never looks complete.
        let partial = to.join(format!(".{name}.partial-{}", std::process::id()));
        let copied = fs::copy(&from, &partial).and_then(|_| {
            // The copy too: a preparation may have been writing the source meanwhile.
            if !parses(&partial) {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
            fs::rename(&partial, to.join(name))
        });
        if copied.is_ok() {
            changed = true;
        } else {
            let _ = fs::remove_file(&partial);
            if damaged(&to.join(name)) {
                let _ = fs::write(to.join(REPORT_DAMAGED), "");
            }
            complete = false;
        }
    }
    if changed {
        version_files_changed();
    }
    complete
}

/// Removes the damaged report `name`, so the preparer writes it again: preparers before #26499
/// keep any file that is there.
pub(super) fn remove_damaged_report(resources: &Path, scratch: &Path, name: &str) -> bool {
    // The marker first: without it the version would still count as prepared.
    if fs::write(resources.join(REPORT_DAMAGED), "").is_err() {
        return false;
    }
    let mut changed = fs::remove_file(resources.join(name)).is_ok();
    if damaged(&scratch.join(name)) {
        changed |= fs::remove_file(scratch.join(name)).is_ok();
    }
    // Vanilla's generator skips what its cache says this Minecraft version already wrote.
    if let Some(out) = scratch.parent() {
        changed |= fs::remove_dir_all(out.join(".cache")).is_ok();
    }
    changed
}

/// What a prepared version may lack that the launcher adds without preparing again, each copied
/// from the player's own Minecraft asset store as `horizon-prepare <kind>` does: what the
/// player misses without it, its kind (`prepare::missing_extras`, the same check as
/// `horizon-prepare --check`), and the copy.
pub(super) type Completion = (
    &'static str,
    &'static str,
    fn(&Path, Option<&Path>, prepare::Log) -> Result<PathBuf, String>,
);

pub(super) const COMPLETIONS: [Completion; 5] = [
    // Preparers before #1538 left the built-in packs out.
    ("Programmer Art and High Contrast", "packs", prepare::packs),
    // A preparation that could not read the asset store keeps the client jar's 1x1 grey
    // placeholders, its English alone, and no sounds (#1867: Prism Launcher installs prepared
    // since 0.2.48).
    ("The title panorama", "panorama", prepare::panorama),
    ("The Unifont glyphs", "fonts", prepare::fonts),
    ("The languages", "languages", prepare::languages),
    ("The sounds", "sounds", prepare::sounds),
];

/// `folders`: where to look, asked only when the version lacks something.
pub(super) fn complete_assets_in(
    versions: &Path,
    tag: &str,
    folders: impl Fn() -> Vec<PathBuf>,
    log: &dyn Fn(String),
) {
    // The versions tried this run. Held while copying: the start, an install and Play can
    // complete the same version at once, and the copies' temporary names are per process.
    static TRIED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
    let root = versions.join(tag);
    let resources = resources_at(&root);
    let lacking = || -> Vec<&Completion> {
        if !resources.join(RESOURCES_MANIFEST).exists() {
            return Vec::new();
        }
        let missing = prepare::missing_extras(&resources);
        COMPLETIONS
            .iter()
            .filter(|(_, kind, _)| missing.iter().any(|(m, _)| m == kind))
            .collect()
    };
    if lacking().is_empty() {
        return;
    }
    let mut tried = TRIED.lock().unwrap_or_else(|e| e.into_inner());
    let to_add = lacking();
    if tried.contains(&root) || to_add.is_empty() {
        return;
    }
    tried.push(root.clone());
    let folders = folders();
    let lacked = to_add.len();
    for (what, _, copy) in to_add {
        let mut first_error = None;
        let added = folders.iter().any(|folder| {
            let copied = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                copy(&root, Some(folder), &|line| log(line.to_string()))
            }))
            .unwrap_or_else(|_| Err("the copy stopped unexpectedly".into()));
            copied.map_err(|e| first_error.get_or_insert(e)).is_ok()
        });
        if !added {
            log(format!(
                "{tag}: {what} not added: {}",
                first_error.unwrap_or_else(|| "no Minecraft folder found".into())
            ));
        }
    }
    // The data file answers "missing" for what it lacks, so one from before these copies would
    // hide them. Only when something was added: a version that stays lacking keeps its file.
    if lacking().len() < lacked {
        let data_file = resources.join(prepared_files::FILE_NAME);
        if let Err(e) = fs::remove_file(&data_file) {
            if e.kind() != std::io::ErrorKind::NotFound {
                log(format!("{}: not removed: {e}", data_file.display()));
            }
        }
        version_files_changed();
    }
}
