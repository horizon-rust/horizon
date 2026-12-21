//! Backups and restore (docs/server.md, section 7). A backup is one zip in `backups/`: the world folder and
//! the server's settings and lists. On a running server the game first saves everything and stops writing
//! (`save-off`, `save-all`), and writes again once the zip is done (`save-on`), so players stay online.
//! A restore puts the backup's world in place of the current one, which is moved aside, never deleted.

use horizon_platform::world::{session_lock::SessionLock, world_storage};
use horizon_server_launch::config::Config;
use std::{
    fs::File,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

pub const DIR: &str = "backups";
/// The settings and lists a backup holds beside the world.
const FILES: [&str; 6] = [
    "server.toml",
    "server.properties",
    "ops.json",
    "whitelist.json",
    "banned-players.json",
    "banned-ips.json",
];
/// Automatic backups are named `<time>-auto.zip`; only those are pruned.
const AUTO: &str = "auto";

/// `2026-10-16_18-30-05`, in UTC: sorts by time, and is valid in a file name everywhere.
fn stamp(time: SystemTime) -> String {
    let secs = time
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let (y, m, d) = horizon_platform::java_properties::civil_from_days(secs.div_euclid(86_400));
    let s = secs.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02}_{:02}-{:02}-{:02}",
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}

/// A backup's file name: the time, and a name the owner gave (letters, digits, `-` and `_` only). Not
/// `auto`: that is the automatic backups' name, and `prune` deletes the ones that carry it.
pub fn file_name(time: SystemTime, name: Option<&str>) -> Result<String, String> {
    let name = name.unwrap_or("manual");
    if name == AUTO {
        return Err(format!(
            "{AUTO:?} is the name of the automatic backups, which are deleted beyond `keep`: use another name"
        ));
    }
    stamped(time, name)
}

/// `<time>-<name>.zip` for a name made of letters, digits, `-` and `_`.
fn stamped(time: SystemTime, name: &str) -> Result<String, String> {
    if name.is_empty()
        || name.len() > 64
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(format!(
            "backup names use letters, digits, - and _ only (got {name:?})"
        ));
    }
    Ok(format!("{}-{name}.zip", stamp(time)))
}

/// Adds a folder to the zip, under `prefix`, skipping the game's session lock. Only regular files and
/// folders are taken, and links are not followed: vanilla worlds hold no symlinks (vanilla refuses a world
/// with one unless allow-listed), while a link in an extracted archive could pull a file from outside the
/// server folder into the zip, and a FIFO or device would make the copy never finish.
fn add_dir(zip: &mut ZipWriter<BufWriter<File>>, dir: &Path, prefix: &str) -> Result<(), String> {
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .large_file(true);
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .flatten()
        .collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        let inner = format!("{prefix}/{name}");
        let kind = entry
            .file_type()
            .map_err(|e| format!("{}: {e}", path.display()))?;
        if kind.is_dir() {
            add_dir(zip, &path, &inner)?;
        } else if !kind.is_file() {
            eprintln!(
                "horizon-server: backup skips {}: not a regular file or folder",
                path.display()
            );
        } else if name != "session.lock" {
            zip.start_file(inner.as_str(), options)
                .map_err(|e| e.to_string())?;
            let mut file = File::open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            std::io::copy(&mut file, zip).map_err(|e| format!("{}: {e}", path.display()))?;
        }
    }
    Ok(())
}

/// Zips the world and the settings into `backups/<file_name>`. The zip is written under a temporary name
/// and renamed when complete, so a backup that looks finished is one. Existing finished or partial
/// backups with this name are left intact. The output directory must resolve outside the world.
pub fn create(dir: &Path, config: &Config, file_name: &str) -> Result<PathBuf, String> {
    let world = dir.join(&config.world.name);
    // The standalone converter does not participate in the supervisor's backup gate.
    // A settings-only backup must not start copying a world that appears later.
    let session = if world.try_exists().map_err(|e| e.to_string())? {
        Some(
            match SessionLock::acquire_existing(&world).map_err(|e| e.to_string())? {
                Some(lock) => lock,
                None => SessionLock::acquire(&world).map_err(|e| e.to_string())?,
            },
        )
    } else {
        None
    };
    create_archive(dir, config, file_name, session.is_some())
}

/// Only after the running game, which owns session.lock, has paused and flushed Anvil.
pub(crate) fn create_live_anvil(
    dir: &Path,
    config: &Config,
    file_name: &str,
) -> Result<PathBuf, String> {
    let world = dir.join(&config.world.name);
    world_storage::require_anvil(&world, "back up a running world").map_err(|e| e.to_string())?;
    create_archive(dir, config, file_name, world.is_dir())
}

fn create_archive(
    dir: &Path,
    config: &Config,
    file_name: &str,
    include_world: bool,
) -> Result<PathBuf, String> {
    let backups = dir.join(DIR);
    std::fs::create_dir_all(&backups).map_err(|e| format!("{}: {e}", backups.display()))?;
    let world = dir.join(&config.world.name);
    world_storage::require_no_conversion_journal(&world).map_err(|e| e.to_string())?;
    if include_world {
        let source = world
            .canonicalize()
            .map_err(|e| format!("{}: {e}", world.display()))?;
        let destination = backups
            .canonicalize()
            .map_err(|e| format!("{}: {e}", backups.display()))?;
        if destination.starts_with(&source) {
            return Err(format!(
                "{} must be outside the world {}",
                backups.display(),
                world.display()
            ));
        }
    }
    let path = backups.join(file_name);
    let part = backups.join(format!("{file_name}.part"));
    // Owner only: a backup holds server.toml and server.properties, with the API token, the
    // RCON password and the management secret. Reserve a new partial before entering its cleanup path.
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options
        .open(&part)
        .map_err(|e| format!("{}: {e}", part.display()))?;
    let result = (|| {
        // Holding the partial's name also excludes another creator while checking the finished ZIP.
        if path
            .try_exists()
            .map_err(|e| format!("{}: {e}", path.display()))?
        {
            return Err(format!(
                "{} exists already; try another name or try again in a second",
                path.display()
            ));
        }
        let mut zip = ZipWriter::new(BufWriter::new(file));
        if include_world {
            add_dir(&mut zip, &world, &config.world.name)?;
        }
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for name in FILES {
            if let Ok(bytes) = std::fs::read(dir.join(name)) {
                zip.start_file(name, options).map_err(|e| e.to_string())?;
                zip.write_all(&bytes).map_err(|e| e.to_string())?;
            }
        }
        zip.finish()
            .map_err(|e| e.to_string())?
            .into_inner()
            .map_err(|e| e.to_string())?
            .sync_all()
            .map_err(|e| e.to_string())
    })();
    match result {
        Ok(()) => {
            std::fs::rename(&part, &path).map_err(|e| e.to_string())?;
            Ok(path)
        }
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            Err(e)
        }
    }
}

pub struct Backup {
    pub name: String,
    pub bytes: u64,
}

/// The finished backups, newest first.
pub fn list(dir: &Path) -> Vec<Backup> {
    let mut out: Vec<Backup> = std::fs::read_dir(dir.join(DIR))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.ends_with(".zip").then(|| Backup {
                bytes: e.metadata().map_or(0, |m| m.len()),
                name,
            })
        })
        .collect();
    out.sort_by(|a, b| b.name.cmp(&a.name));
    out
}

/// Deletes the oldest automatic backups beyond `keep`. Backups made by hand are never deleted.
/// The length of a backup name's time stamp, `2026-11-11_13-15-00`.
const STAMP_LEN: usize = "0000-00-00_00-00-00".len();

pub fn prune(dir: &Path, keep: usize) -> Vec<String> {
    let auto_suffix = format!("-{AUTO}.zip");
    list(dir)
        .into_iter()
        // Only `<stamp>-auto.zip`: a backup labelled by hand `nightly-auto` is not automatic.
        .filter(|b| b.name.len() == STAMP_LEN + auto_suffix.len() && b.name.ends_with(&auto_suffix))
        .skip(keep)
        .filter(|b| std::fs::remove_file(dir.join(DIR).join(&b.name)).is_ok())
        .map(|b| b.name)
        .collect()
}

pub fn auto_name(time: SystemTime) -> String {
    stamped(time, AUTO).expect("the automatic name is valid")
}

/// The backup a name points at: a file in `backups/`, by its full name or the start of it.
pub fn find(dir: &Path, name: &str) -> Result<String, String> {
    if name.trim().is_empty() {
        return Err("a backup name is required".into());
    }
    let all = list(dir);
    if let Some(b) = all
        .iter()
        .find(|b| b.name == name || b.name == format!("{name}.zip"))
    {
        return Ok(b.name.clone());
    }
    let matches: Vec<&Backup> = all.iter().filter(|b| b.name.starts_with(name)).collect();
    match matches.as_slice() {
        [one] => return Ok(one.name.clone()),
        [] => {}
        _ => {
            return Err(format!(
                "{name:?} matches {} backups: be more precise",
                matches.len()
            ));
        }
    }
    // The name given to `backup NAME` (or `auto`, `manual`): the newest backup with it.
    let label = format!("-{name}.zip");
    // The whole label after the time stamp: `test` is not the end of `<stamp>-my-test.zip`.
    all.iter()
        .find(|b| b.name.len() == STAMP_LEN + label.len() && b.name.ends_with(&label))
        .map(|b| b.name.clone())
        .ok_or_else(|| {
            format!("no backup {name:?} in {DIR}/ (`horizon-server backups` lists them)")
        })
}

/// Puts the backup's world in place of the current one, which goes to `backups/replaced-<time>/`. The
/// server must be stopped. Returns where the old world went.
pub fn restore(dir: &Path, config: &Config, name: &str) -> Result<Option<PathBuf>, String> {
    restore_at(dir, config, name, SystemTime::now())
}

const NATIVE_GUARD_SERIES: &str = "horizon:native";
const NATIVE_GUARD_VERSION: i32 = 0;
const MAX_LEVEL_DAT_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LevelDatKind {
    /// Gzipped NBT matching `save::is_native_guard` (`Data.version == 0`,
    /// `Data.Version.Series == "horizon:native"`).
    NativeGuard,
    /// Gzipped NBT that is not a native guard (real Anvil `level.dat` metadata).
    Anvil,
    /// Non-NBT or oversized bytes (keeps synthetic test fixtures working).
    Opaque,
}

fn classify_level_dat(bytes: &[u8]) -> LevelDatKind {
    use horizon_platform::world::{compression::Compression, nbt};
    if bytes.len() > MAX_LEVEL_DAT_BYTES {
        return LevelDatKind::Opaque;
    }
    let Ok(decoded) = Compression::Gzip.decode(bytes, MAX_LEVEL_DAT_BYTES) else {
        return LevelDatKind::Opaque;
    };
    let Ok((named, _)) = nbt::read_named(&decoded, nbt::Limits::saved()) else {
        return LevelDatKind::Opaque;
    };
    let is_guard = named.tag.get("Data").is_some_and(|data| {
        data.get("version") == Some(&nbt::Tag::Int(NATIVE_GUARD_VERSION))
            && matches!(
                data.get("Version").and_then(|v| v.get("Series")),
                Some(nbt::Tag::String(series)) if series.to_string_lossy() == NATIVE_GUARD_SERIES
            )
    });
    if is_guard {
        LevelDatKind::NativeGuard
    } else {
        LevelDatKind::Anvil
    }
}

fn zip_entry_is_regular_file(entry: &zip::read::ZipFile<'_, File>) -> bool {
    if !entry.is_file() {
        return false;
    }
    match entry.unix_mode() {
        Some(mode) if (mode & 0o170000) != 0 => (mode & 0o170000) == 0o100000,
        _ => true,
    }
}

fn lock_existing_world(world: &Path) -> Result<SessionLock, String> {
    match SessionLock::acquire_existing(world).map_err(|e| e.to_string())? {
        Some(lock) => Ok(lock),
        None => SessionLock::acquire(world).map_err(|e| e.to_string()),
    }
}

fn inspect_zip_world_markers(
    zip: &mut ZipArchive<File>,
    world: &str,
    archive_name: &str,
) -> Result<bool, String> {
    use std::io::Read;
    let world_root = Path::new(world);
    let journal_path = world_root.join(world_storage::CONVERT_JOURNAL);
    let level_path = world_root.join("level.dat");
    let level_old_path = world_root.join("level.dat_old");
    let native_path = world_root.join(world_storage::NATIVE_LEVEL);

    let mut level_dat: Option<LevelDatKind> = None;
    let mut has_native = false;
    let mut has_level_dat_old = false;

    for i in 0..zip.len() {
        let entry = zip
            .by_index(i)
            .map_err(|e| format!("{archive_name}: {e}"))?;
        let Some(inner) = entry.enclosed_name() else {
            continue;
        };
        if inner == journal_path {
            return Err(format!(
                "{archive_name} holds an unfinished chunk storage conversion journal ({world}/{})",
                world_storage::CONVERT_JOURNAL
            ));
        }
        if inner == level_old_path {
            has_level_dat_old = true;
            continue;
        }
        if inner == native_path {
            if !zip_entry_is_regular_file(&entry) {
                return Err(format!(
                    "{archive_name}: {world}/{} is not a regular file",
                    world_storage::NATIVE_LEVEL
                ));
            }
            has_native = true;
            continue;
        }
        if inner == level_path {
            if !zip_entry_is_regular_file(&entry) {
                return Err(format!(
                    "{archive_name}: {world}/level.dat is not a regular file"
                ));
            }
            let mut bytes = Vec::new();
            entry
                .take((MAX_LEVEL_DAT_BYTES + 1) as u64)
                .read_to_end(&mut bytes)
                .map_err(|e| format!("{archive_name}: {e}"))?;
            let kind = classify_level_dat(&bytes);
            if level_dat.is_some_and(|prev| prev != kind) {
                return Err(format!(
                    "{archive_name}: conflicting duplicate {world}/level.dat entries"
                ));
            }
            level_dat = Some(kind);
        }
    }

    validate_world_markers(
        archive_name,
        world,
        level_dat,
        has_native,
        has_level_dat_old,
    )
}

fn validate_world_markers(
    name: &str,
    world: &str,
    level_dat: Option<LevelDatKind>,
    has_native: bool,
    has_level_dat_old: bool,
) -> Result<bool, String> {
    if has_native && has_level_dat_old {
        return Err(format!(
            "{name} holds unsafe {world}/level.dat_old alongside {world}/{}",
            world_storage::NATIVE_LEVEL
        ));
    }
    match (level_dat, has_native) {
        (None, false) => Err(format!(
            "{name} holds no world named {world:?} (no {world}/level.dat or {world}/{})",
            world_storage::NATIVE_LEVEL
        )),
        (Some(LevelDatKind::NativeGuard), false) => Err(format!(
            "{name} holds a native {world}/level.dat guard without {world}/{}",
            world_storage::NATIVE_LEVEL
        )),
        (Some(LevelDatKind::Anvil | LevelDatKind::Opaque), false) => Ok(false),
        (Some(LevelDatKind::NativeGuard), true) => Ok(true),
        (None, true) => Err(format!(
            "{name} holds {world}/{} without its required native {world}/level.dat guard",
            world_storage::NATIVE_LEVEL
        )),
        (Some(LevelDatKind::Anvil | LevelDatKind::Opaque), true) => Err(format!(
            "{name} holds non-guard {world}/level.dat alongside {world}/{} (ambiguous chunk format)",
            world_storage::NATIVE_LEVEL
        )),
    }
}

/// [`restore`] with the move-aside's stamp from `now` (the tests pin it).
fn restore_at(
    dir: &Path,
    config: &Config,
    name: &str,
    now: SystemTime,
) -> Result<Option<PathBuf>, String> {
    let world = &config.world.name;
    let current = dir.join(world);
    // Lock an existing world before unpacking (creating session.lock if absent, matching `create`)
    // so a game or standalone converter cannot open it while restore runs. On Unix the lock stays
    // held across both renames; Windows forbids renaming a directory with an open handle inside it.
    #[cfg(not(windows))]
    let _session = if current.is_dir() {
        Some(lock_existing_world(&current)?)
    } else {
        None
    };
    #[cfg(windows)]
    let session = if current.is_dir() {
        Some(lock_existing_world(&current)?)
    } else {
        None
    };
    let zip_path = dir.join(DIR).join(name);
    let scratch = dir.join(".horizon/restore");
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).map_err(|e| e.to_string())?;
    let restored = scratch.join(world);
    let unpacked = (|| {
        let file = File::open(&zip_path).map_err(|e| format!("{}: {e}", zip_path.display()))?;
        let mut zip = ZipArchive::new(file).map_err(|e| format!("{name}: {e}"))?;
        inspect_zip_world_markers(&mut zip, world, name)?;
        zip.extract(&scratch).map_err(|e| format!("{name}: {e}"))?;
        world_storage::require_no_conversion_journal(&restored).map_err(|e| e.to_string())?;
        Ok(())
    })();
    if let Err(e) = unpacked {
        let _ = std::fs::remove_dir_all(&scratch);
        return Err(e);
    }
    let moved = if current.exists() {
        let aside = dir.join(DIR).join(format!("replaced-{}", stamp(now)));
        let target = aside.join(world);
        // A second restore in the same second would rename onto the folder
        // the first one moved aside; the dimension path refuses the same way.
        if target.exists() {
            let _ = std::fs::remove_dir_all(&scratch);
            return Err(format!(
                "{} exists already; try again in a second",
                target.display()
            ));
        }
        std::fs::create_dir_all(&aside).map_err(|e| {
            let _ = std::fs::remove_dir_all(&scratch);
            e.to_string()
        })?;
        #[cfg(windows)]
        drop(session);
        std::fs::rename(&current, &target).map_err(|e| {
            let _ = std::fs::remove_dir_all(&scratch);
            format!("moving the current world aside: {e}")
        })?;
        Some(target)
    } else {
        None
    };
    if let Err(e) = std::fs::rename(&restored, &current) {
        // Put the displaced world back unless another process already recreated `current`.
        let extra = match &moved {
            Some(old) if !current.exists() => {
                let _ = std::fs::rename(old, &current);
                String::new()
            }
            Some(old) => format!("; displaced world kept in {}", old.display()),
            None => String::new(),
        };
        let _ = std::fs::remove_dir_all(&scratch);
        return Err(format!("putting the backup in place: {e}{extra}"));
    }
    let _ = std::fs::remove_dir_all(&scratch);
    Ok(moved)
}

/// A dimension id (`minecraft:the_nether`, or `the_nether` for `minecraft:`) as the id and its folder in the
/// world (`dimensions/<namespace>/<path>`, as the game saves it). Only the characters of a resource id.
pub fn dimension_folder(dimension: &str) -> Result<(String, String), String> {
    let (namespace, path) = dimension
        .split_once(':')
        .unwrap_or(("minecraft", dimension));
    let namespace_ok = !namespace.is_empty()
        && namespace
            .chars()
            .all(|c| matches!(c, 'a'..='z' | '0'..='9' | '_' | '-' | '.'));
    let path_ok = !path.is_empty()
        && path
            .split('/')
            .all(|s| !s.is_empty() && s != "." && s != "..")
        && path
            .chars()
            .all(|c| matches!(c, 'a'..='z' | '0'..='9' | '_' | '-' | '.' | '/'));
    if !namespace_ok || !path_ok {
        return Err(format!(
            "{dimension:?} is not a dimension id (like minecraft:the_nether)"
        ));
    }
    Ok((
        format!("{namespace}:{path}"),
        format!("dimensions/{namespace}/{path}"),
    ))
}

/// Puts one dimension of the backup in place of the current one, leaving the rest of the world (the other
/// dimensions, `level.dat`, the players) as it is. The current dimension goes to
/// `backups/replaced-<time>/<world>/dimensions/...`. The server must be stopped. Returns where the old
/// folder went (None when the world had none).
pub fn restore_dimension(
    dir: &Path,
    config: &Config,
    name: &str,
    dimension: &str,
) -> Result<Option<PathBuf>, String> {
    let (id, folder) = dimension_folder(dimension)?;
    let world = &config.world.name;
    let current_world = dir.join(world);
    let _session = if current_world.is_dir() {
        Some(lock_existing_world(&current_world)?)
    } else {
        None
    };
    let prefix = Path::new(world).join(&folder);
    let zip_path = dir.join(DIR).join(name);
    let scratch = dir.join(".horizon/restore");
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).map_err(|e| e.to_string())?;
    let result = (|| {
        let file = File::open(&zip_path).map_err(|e| format!("{}: {e}", zip_path.display()))?;
        let mut zip = ZipArchive::new(file).map_err(|e| format!("{name}: {e}"))?;
        use horizon_platform::world::world_storage::{is_native, require_no_conversion_journal};
        require_no_conversion_journal(&current_world).map_err(|e| e.to_string())?;
        let native_backup = inspect_zip_world_markers(&mut zip, world, name)?;
        if native_backup != is_native(&current_world) {
            return Err("Cannot restore one dimension across chunk formats; restore the whole world instead".into());
        }
        let mut files = 0;
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).map_err(|e| format!("{name}: {e}"))?;
            let Some(inner) = entry.enclosed_name() else {
                continue;
            };
            if !inner.starts_with(&prefix) {
                continue;
            }
            let out = scratch.join(&inner);
            if entry.is_dir() {
                std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
                continue;
            }
            if !zip_entry_is_regular_file(&entry) {
                continue;
            }
            if let Some(parent) = out.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let mut dest = File::create(&out).map_err(|e| format!("{}: {e}", out.display()))?;
            std::io::copy(&mut entry, &mut dest).map_err(|e| format!("{name}: {e}"))?;
            files += 1;
        }
        if files == 0 {
            return Err(format!(
                "{name} holds nothing of the dimension {id} (no {world}/{folder}/)"
            ));
        }
        Ok(())
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_dir_all(&scratch);
        return Err(e);
    }
    let restored = scratch.join(world).join(&folder);
    let current = dir.join(world).join(&folder);
    let moved = if current.exists() {
        let target = dir
            .join(DIR)
            .join(format!("replaced-{}", stamp(SystemTime::now())))
            .join(world)
            .join(&folder);
        if target.exists() {
            let _ = std::fs::remove_dir_all(&scratch);
            return Err(format!(
                "{} exists already; try again in a second",
                target.display()
            ));
        }
        std::fs::create_dir_all(target.parent().expect("the folder has a parent"))
            .map_err(|e| e.to_string())?;
        std::fs::rename(&current, &target)
            .map_err(|e| format!("moving the current {id} aside: {e}"))?;
        Some(target)
    } else {
        None
    };
    let put = (|| {
        std::fs::create_dir_all(current.parent().expect("the folder has a parent"))?;
        std::fs::rename(&restored, &current)
    })();
    if let Err(e) = put {
        // Put the old folder back: the world must not be left without the dimension.
        if let Some(old) = &moved {
            let _ = std::fs::rename(old, &current);
        }
        let _ = std::fs::remove_dir_all(&scratch);
        return Err(format!("putting the backup's {id} in place: {e}"));
    }
    let _ = std::fs::remove_dir_all(&scratch);
    Ok(moved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_server_launch::config;

    #[test]
    fn names_sort_by_time() {
        let t = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_792_000_000);
        assert_eq!(
            file_name(t, Some("before-update")).unwrap(),
            "2026-10-14_17-46-40-before-update.zip"
        );
        assert!(file_name(t, Some("../x")).is_err());
        assert_eq!(auto_name(t), "2026-10-14_17-46-40-auto.zip");
    }

    #[cfg(unix)]
    #[test]
    fn a_backup_skips_links_and_special_files() {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let dir = std::env::temp_dir().join(format!(
            "horizon-server-backup-links-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        let outside = dir.join("outside.txt");
        std::fs::write(&outside, b"secret").unwrap();
        let world = dir.join("world");
        std::fs::create_dir(&world).unwrap();
        std::fs::write(world.join("level.dat"), b"level").unwrap();
        std::os::unix::fs::symlink(&outside, world.join("link.txt")).unwrap();
        std::os::unix::fs::symlink(&dir, world.join("link-dir")).unwrap();
        let fifo = CString::new(world.join("pipe").as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        let path = create(&dir, &Config::default(), "x.zip").unwrap();
        let zip = ZipArchive::new(File::open(&path).unwrap()).unwrap();
        let mut names: Vec<_> = zip.file_names().map(|n| n.unwrap().into_owned()).collect();
        names.sort();
        assert_eq!(names, ["world/level.dat"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_backup_collision_preserves_finished_and_partial_files() {
        let dir = std::env::temp_dir().join(format!(
            "horizon-server-backup-collision-{}",
            std::process::id()
        ));
        std::fs::create_dir(&dir).unwrap();
        let config = Config::default();
        let world = dir.join("world");
        std::fs::create_dir(&world).unwrap();
        std::fs::write(world.join("level.dat"), b"before").unwrap();
        let t = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        let name = file_name(t, Some("collision")).unwrap();
        let path = create(&dir, &config, &name).unwrap();
        let original = std::fs::read(&path).unwrap();

        std::fs::write(world.join("level.dat"), b"after").unwrap();
        assert!(create(&dir, &config, &name).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert!(!dir.join(DIR).join(format!("{name}.part")).exists());
        let mut zip = ZipArchive::new(File::open(&path).unwrap()).unwrap();
        let mut restored = Vec::new();
        std::io::Read::read_to_end(&mut zip.by_name("world/level.dat").unwrap(), &mut restored)
            .unwrap();
        assert_eq!(restored, b"before");
        drop(zip);

        let pending = file_name(t, Some("pending")).unwrap();
        let part = dir.join(DIR).join(format!("{pending}.part"));
        std::fs::write(&part, b"another backup in progress").unwrap();
        assert!(create(&dir, &config, &pending).is_err());
        assert_eq!(std::fs::read(&part).unwrap(), b"another backup in progress");
        assert!(!dir.join(DIR).join(&pending).exists());
        assert_eq!(std::fs::read(world.join("level.dat")).unwrap(), b"after");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn backup_output_cannot_alias_the_world() {
        let root = std::env::temp_dir().join(format!(
            "horizon-server-backup-alias-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let config = Config::default();
        let name = "2026-11-13_00-00-00-layout.zip";
        let mut accepted_overlaps = Vec::new();
        for (label, world_target, backup_target, succeeds) in [
            ("world-is-backups", Some("backups"), None, false),
            ("backups-in-world", None, Some("world/archives"), false),
            ("same-target", Some("store"), Some("store"), false),
            ("world-disjoint", Some("world-data"), None, true),
            ("backups-disjoint", None, Some("archive-data"), true),
            (
                "both-disjoint",
                Some("store/world"),
                Some("store/world-archives"),
                true,
            ),
        ] {
            let dir = root.join(label);
            std::fs::create_dir(&dir).unwrap();
            let world = dir.join("world");
            if let Some(target) = world_target {
                std::fs::create_dir_all(dir.join(target)).unwrap();
                std::os::unix::fs::symlink(target, &world).unwrap();
            } else {
                std::fs::create_dir(&world).unwrap();
            }
            let backups = dir.join(DIR);
            if let Some(target) = backup_target {
                std::fs::create_dir_all(dir.join(target)).unwrap();
                std::os::unix::fs::symlink(target, &backups).unwrap();
            }
            std::fs::create_dir(world.join("region")).unwrap();
            std::fs::write(world.join("level.dat"), b"synthetic world").unwrap();
            std::fs::write(world.join("region/r.0.0.mca"), b"synthetic region").unwrap();
            std::fs::write(dir.join("server.toml"), b"synthetic settings").unwrap();

            match create(&dir, &config, name) {
                Ok(path) if succeeds => {
                    let mut zip = ZipArchive::new(File::open(path).unwrap()).unwrap();
                    let mut entries: Vec<_> = zip
                        .file_names()
                        .map(|name| name.unwrap().into_owned())
                        .collect();
                    entries.sort();
                    assert_eq!(
                        entries,
                        ["server.toml", "world/level.dat", "world/region/r.0.0.mca"],
                        "{label}"
                    );
                    let mut bytes = Vec::new();
                    std::io::Read::read_to_end(
                        &mut zip.by_name("world/level.dat").unwrap(),
                        &mut bytes,
                    )
                    .unwrap();
                    assert_eq!(bytes, b"synthetic world", "{label}");
                }
                Ok(_) => accepted_overlaps.push(label),
                Err(error) => {
                    assert!(!succeeds, "{label}: {error}");
                    assert!(!backups.join(name).exists(), "{label}");
                }
            }
            assert!(!backups.join(format!("{name}.part")).exists(), "{label}");
            assert_eq!(
                std::fs::read(world.join("level.dat")).unwrap(),
                b"synthetic world",
                "{label}"
            );
            std::fs::remove_dir_all(&dir).unwrap();
        }
        std::fs::remove_dir_all(&root).unwrap();
        assert!(
            accepted_overlaps.is_empty(),
            "backup accepted overlapping paths: {accepted_overlaps:?}"
        );
    }

    #[test]
    fn only_a_flushed_live_anvil_backup_can_run_under_the_game_lock() {
        let dir = std::env::temp_dir().join(format!("horizon-backup-lock-{}", std::process::id()));
        let world = dir.join("world");
        let config = Config::default();
        let session = SessionLock::acquire(&world).unwrap();
        std::fs::write(world.join("level.dat"), b"anvil").unwrap();
        let error = create(&dir, &config, "offline.zip").unwrap_err();
        assert!(error.contains("already open"), "{error}");
        create_live_anvil(&dir, &config, "live.zip").unwrap();
        assert!(SessionLock::is_locked(&world));
        std::fs::write(world.join(world_storage::NATIVE_LEVEL), b"native").unwrap();
        assert!(create_live_anvil(&dir, &config, "live-native.zip").is_err());
        drop(session);
        create(&dir, &config, "offline.zip").unwrap();
        assert!(!SessionLock::is_locked(&world));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn back_up_and_restore() {
        let dir =
            std::env::temp_dir().join(format!("horizon-server-backup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let config = Config::default();
        let world = dir.join("world");
        std::fs::create_dir_all(world.join("region")).unwrap();
        std::fs::write(world.join("level.dat"), b"before").unwrap();
        std::fs::write(world.join("region/r.0.0.mca"), vec![7u8; 10_000]).unwrap();
        std::fs::write(world.join("session.lock"), b"x").unwrap();
        std::fs::write(dir.join("server.toml"), config::TEMPLATE).unwrap();
        let t = SystemTime::now();
        let name = file_name(t, None).unwrap();
        create(&dir, &config, &name).unwrap();
        assert_eq!(list(&dir).len(), 1);
        // The world changes, then the backup comes back.
        std::fs::write(world.join("level.dat"), b"after").unwrap();
        let moved = restore(&dir, &config, &find(&dir, &name[..10]).unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(std::fs::read(world.join("level.dat")).unwrap(), b"before");
        assert_eq!(
            std::fs::read(world.join("region/r.0.0.mca")).unwrap().len(),
            10_000
        );
        assert!(!world.join("session.lock").exists());
        assert_eq!(std::fs::read(moved.join("level.dat")).unwrap(), b"after");
        // Only automatic backups are pruned.
        for i in 0..3 {
            let later = t + std::time::Duration::from_secs(10 + i);
            create(&dir, &config, &auto_name(later)).unwrap();
        }
        assert_eq!(prune(&dir, 1).len(), 2);
        let left: Vec<String> = list(&dir).into_iter().map(|b| b.name).collect();
        assert_eq!(left.len(), 2);
        assert!(left.iter().any(|n| n.ends_with("-manual.zip")));
        // A backup is found by its name, or the newest with a label.
        assert_eq!(find(&dir, "manual").unwrap(), name);
        assert_eq!(find(&dir, &left[0]).unwrap(), left[0]);
        assert_eq!(
            find(&dir, left[0].trim_end_matches(".zip")).unwrap(),
            left[0]
        );
        assert_eq!(find(&dir, "auto").unwrap(), left[0]);
        assert!(find(&dir, "nothing").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_same_second_restore_is_refused_and_leaves_the_world_and_scratch_alone() {
        let dir = std::env::temp_dir().join(format!("horizon-server-clash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let config = Config::default();
        let world = dir.join("world");
        std::fs::create_dir_all(world.join("region")).unwrap();
        std::fs::write(world.join("level.dat"), b"kept").unwrap();
        let name = file_name(SystemTime::now(), None).unwrap();
        create(&dir, &config, &name).unwrap();
        let backup = find(&dir, &name[..10]).unwrap();
        // A restore in the same second already moved a world aside.
        let now = SystemTime::now();
        let taken = dir
            .join(DIR)
            .join(format!("replaced-{}", stamp(now)))
            .join("world");
        std::fs::create_dir_all(&taken).unwrap();
        let error = restore_at(&dir, &config, &backup, now).unwrap_err();
        assert!(error.contains("exists already"), "{error}");
        assert_eq!(std::fs::read(world.join("level.dat")).unwrap(), b"kept");
        assert!(
            !dir.join(".horizon/restore").exists(),
            "the scratch is cleaned"
        );
        // Another second later it goes through.
        let moved = restore_at(
            &dir,
            &config,
            &backup,
            now + std::time::Duration::from_secs(1),
        )
        .unwrap()
        .unwrap();
        assert_eq!(std::fs::read(world.join("level.dat")).unwrap(), b"kept");
        assert_eq!(std::fs::read(moved.join("level.dat")).unwrap(), b"kept");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn restore_one_dimension_only() {
        let dir = std::env::temp_dir().join(format!("horizon-server-dim-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let config = Config::default();
        let world = dir.join("world");
        let overworld = world.join("dimensions/minecraft/overworld/region/r.0.0.mca");
        let nether = world.join("dimensions/minecraft/the_nether/region/r.0.0.mca");
        for (file, bytes) in [(&overworld, "ow-before"), (&nether, "nether-before")] {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, bytes).unwrap();
        }
        std::fs::write(world.join("level.dat"), b"level-before").unwrap();
        let name = file_name(SystemTime::now(), None).unwrap();
        create(&dir, &config, &name).unwrap();
        std::fs::write(&overworld, "ow-after").unwrap();
        std::fs::write(&nether, "nether-after").unwrap();
        std::fs::write(world.join("level.dat"), b"level-after").unwrap();

        // Unknown or malformed dimensions change nothing.
        assert!(restore_dimension(&dir, &config, &name, "minecraft:the_end").is_err());
        assert!(restore_dimension(&dir, &config, &name, "../world").is_err());
        assert!(restore_dimension(&dir, &config, &name, "minecraft:../x").is_err());
        assert_eq!(std::fs::read(&nether).unwrap(), b"nether-after");

        // `the_nether` means `minecraft:the_nether`.
        let moved = restore_dimension(&dir, &config, &name, "the_nether")
            .unwrap()
            .unwrap();
        assert_eq!(std::fs::read(&nether).unwrap(), b"nether-before");
        assert_eq!(std::fs::read(&overworld).unwrap(), b"ow-after");
        assert_eq!(
            std::fs::read(world.join("level.dat")).unwrap(),
            b"level-after"
        );
        assert_eq!(
            std::fs::read(moved.join("region/r.0.0.mca")).unwrap(),
            b"nether-after"
        );
        assert!(!dir.join(".horizon/restore").exists());

        // A dimension the world lost comes back too, with nothing to put aside.
        std::fs::remove_dir_all(world.join("dimensions/minecraft/the_nether")).unwrap();
        assert!(
            restore_dimension(&dir, &config, &name, "minecraft:the_nether")
                .unwrap()
                .is_none()
        );
        assert_eq!(std::fs::read(&nether).unwrap(), b"nether-before");
        std::fs::remove_dir_all(&dir).unwrap();
    }
    #[test]
    fn prune_keeps_backups_labelled_by_hand_whatever_their_label() {
        let dir = std::env::temp_dir().join(format!("horizon-server-prune-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(DIR)).unwrap();
        let t = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        let names = [
            auto_name(t),
            auto_name(t + std::time::Duration::from_secs(60)),
            file_name(t, Some("nightly-auto")).unwrap(),
        ];
        for name in &names {
            std::fs::write(dir.join(DIR).join(name), b"zip").unwrap();
        }
        assert_eq!(prune(&dir, 0).len(), 2);
        assert!(dir.join(DIR).join(&names[2]).exists(), "kept: made by hand");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_backup_is_readable_by_its_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("horizon-server-mode-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("world")).unwrap();
        std::fs::write(dir.join("world/level.dat"), b"x").unwrap();
        std::fs::write(dir.join("server.toml"), crate::config::TEMPLATE).unwrap();
        let path = create(&dir, &Config::default(), "b.zip").unwrap();
        let mode = std::fs::metadata(path).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "{mode:o}");
    }

    /// `restore NAME` takes "the name given to `backup` (the newest with it)": the whole label after the
    /// time stamp, not any name that happens to end the same way.
    #[test]
    fn a_label_matches_only_the_whole_label() {
        let dir = std::env::temp_dir().join(format!(
            "horizon-server-backup-label-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(DIR)).unwrap();
        let test = "2026-11-01_00-00-00-test.zip";
        let my_test = "2026-11-02_00-00-00-my-test.zip";
        let update = "2026-11-03_00-00-00-before-update.zip";
        let nightly = "2026-11-04_00-00-00-nightly-auto.zip";
        for name in [test, my_test, update, nightly] {
            std::fs::write(dir.join(DIR).join(name), b"x").unwrap();
        }
        // The label `test` is the older file, not the newer one whose label ends with it.
        assert_eq!(find(&dir, "test").unwrap(), test);
        assert_eq!(find(&dir, "my-test").unwrap(), my_test);
        assert_eq!(find(&dir, "before-update").unwrap(), update);
        assert_eq!(find(&dir, "nightly-auto").unwrap(), nightly);
        // A label that only ends another one names no backup.
        assert!(find(&dir, "update").is_err());
        assert!(find(&dir, "auto").is_err());
        // The other ways in are as before: the file name, and a unique start of it.
        assert_eq!(find(&dir, my_test).unwrap(), my_test);
        assert_eq!(find(&dir, "2026-11-03").unwrap(), update);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `auto` is the automatic backups' name: a backup made by hand under it would have exactly an
    /// automatic one's file name, and `prune` would delete it with them.
    #[test]
    fn a_hand_backup_cannot_take_the_automatic_name() {
        let t = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        assert!(file_name(t, Some("auto")).is_err());
        // The automatic name is still made, and a label that only contains `auto` is still a hand one.
        assert_eq!(auto_name(t), "2023-11-14_22-13-20-auto.zip");
        assert_eq!(
            file_name(t, Some("nightly-auto")).unwrap(),
            "2023-11-14_22-13-20-nightly-auto.zip"
        );
        // So `prune` can only meet automatic backups under that name.
        let dir =
            std::env::temp_dir().join(format!("horizon-server-hand-auto-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(DIR)).unwrap();
        let later = t + std::time::Duration::from_secs(60);
        let mut names = vec![auto_name(later)];
        names.extend(file_name(t, Some("auto")));
        for name in &names {
            std::fs::write(dir.join(DIR).join(name), b"zip").unwrap();
        }
        assert_eq!(prune(&dir, 0), vec![auto_name(later)]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let file = File::create(path).unwrap();
        let mut zip = ZipWriter::new(BufWriter::new(file));
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, bytes) in entries {
            zip.start_file(*name, opts).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
    }

    fn level_dat_nbt(version: i32, series: &str) -> Vec<u8> {
        use horizon_platform::world::{compression::Compression, nbt};
        let root = nbt::NamedTag {
            name: Default::default(),
            tag: nbt::Tag::compound([(
                "Data",
                nbt::Tag::compound([
                    ("version", nbt::Tag::Int(version)),
                    (
                        "Version",
                        nbt::Tag::compound([("Series", nbt::Tag::String(series.into()))]),
                    ),
                ]),
            )]),
        };
        let raw = nbt::write_named(&root, nbt::Limits::saved()).unwrap();
        Compression::Gzip.encode(&raw).unwrap()
    }

    fn native_guard_bytes() -> Vec<u8> {
        level_dat_nbt(NATIVE_GUARD_VERSION, NATIVE_GUARD_SERIES)
    }

    fn anvil_level_bytes() -> Vec<u8> {
        level_dat_nbt(19133, "main")
    }

    #[test]
    fn back_up_and_restore_native_world_and_switch_formats() {
        let dir = std::env::temp_dir().join(format!(
            "horizon-server-backup-native-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let config = Config::default();
        let world = dir.join("world");
        let native_store = world.join("dimensions/minecraft/overworld/chunks.horizon");
        std::fs::create_dir_all(&native_store).unwrap();
        let guard = native_guard_bytes();
        // A valid native world carries both level.horizon.dat and the level.dat guard.
        std::fs::write(world.join("level.dat"), &guard).unwrap();
        std::fs::write(world.join(world_storage::NATIVE_LEVEL), b"native-before").unwrap();
        std::fs::write(native_store.join("commit.sec"), b"commit-v1").unwrap();
        std::fs::write(native_store.join("r.0.0.sr"), b"region-v1").unwrap();

        let t = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_792_000_000);
        let native_zip = file_name(t, Some("native")).unwrap();
        create(&dir, &config, &native_zip).unwrap();

        // Modify the native world, then restore it cleanly (preserving both files).
        std::fs::write(world.join(world_storage::NATIVE_LEVEL), b"native-after").unwrap();
        std::fs::write(native_store.join("r.0.0.sr"), b"region-v2").unwrap();
        let moved = restore_at(&dir, &config, &native_zip, t).unwrap().unwrap();
        assert_eq!(std::fs::read(world.join("level.dat")).unwrap(), guard);
        assert_eq!(
            std::fs::read(world.join(world_storage::NATIVE_LEVEL)).unwrap(),
            b"native-before"
        );
        assert_eq!(
            std::fs::read(native_store.join("r.0.0.sr")).unwrap(),
            b"region-v1"
        );
        assert_eq!(
            std::fs::read(moved.join(world_storage::NATIVE_LEVEL)).unwrap(),
            b"native-after"
        );

        // Full-world restore can also replace an Anvil world with a native backup.
        std::fs::remove_dir_all(&world).unwrap();
        std::fs::create_dir_all(world.join("region")).unwrap();
        let anvil_dat = anvil_level_bytes();
        std::fs::write(world.join("level.dat"), &anvil_dat).unwrap();
        let moved2 = restore_at(
            &dir,
            &config,
            &native_zip,
            t + std::time::Duration::from_secs(1),
        )
        .unwrap()
        .unwrap();
        assert!(world_storage::is_native(&world));
        assert_eq!(std::fs::read(world.join("level.dat")).unwrap(), guard);
        assert_eq!(std::fs::read(moved2.join("level.dat")).unwrap(), anvil_dat);

        // A native backup missing its required level.dat guard is refused (the game cannot open it).
        let native_only_zip = file_name(t, Some("native-only")).unwrap();
        write_zip(
            &dir.join(DIR).join(&native_only_zip),
            &[(
                &format!("world/{}", world_storage::NATIVE_LEVEL),
                b"native-minimal",
            )],
        );
        let err = restore_at(
            &dir,
            &config,
            &native_only_zip,
            t + std::time::Duration::from_secs(2),
        )
        .unwrap_err();
        assert!(err.contains("guard"), "{err}");

        // A native backup with an unclassified (non-guard) level.dat or level.dat_old is refused.
        let opaque_zip = file_name(t, Some("native-opaque")).unwrap();
        write_zip(
            &dir.join(DIR).join(&opaque_zip),
            &[
                ("world/level.dat", b"not-gzip-nbt"),
                (&format!("world/{}", world_storage::NATIVE_LEVEL), b"native"),
            ],
        );
        assert!(
            restore_at(
                &dir,
                &config,
                &opaque_zip,
                t + std::time::Duration::from_secs(3)
            )
            .is_err()
        );
        let old_dat_zip = file_name(t, Some("native-old-dat")).unwrap();
        write_zip(
            &dir.join(DIR).join(&old_dat_zip),
            &[
                ("world/level.dat", &guard),
                ("world/level.dat_old", &guard),
                (&format!("world/{}", world_storage::NATIVE_LEVEL), b"native"),
            ],
        );
        assert!(
            restore_at(
                &dir,
                &config,
                &old_dat_zip,
                t + std::time::Duration::from_secs(4)
            )
            .is_err()
        );
        assert!(!dir.join(".horizon/restore").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn restore_dimension_supports_native_and_rejects_mismatched_or_corrupt_backups() {
        let dir =
            std::env::temp_dir().join(format!("horizon-server-dim-native-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let config = Config::default();
        let world = dir.join("world");
        let ow = world.join("dimensions/minecraft/overworld/chunks.horizon/r.0.0.sr");
        let nether = world.join("dimensions/minecraft/the_nether/chunks.horizon/r.0.0.sr");
        for (file, bytes) in [(&ow, "ow-before"), (&nether, "nether-before")] {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, bytes).unwrap();
        }
        let guard = native_guard_bytes();
        std::fs::write(world.join("level.dat"), &guard).unwrap();
        std::fs::write(world.join(world_storage::NATIVE_LEVEL), b"native-level").unwrap();

        let t = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_792_000_100);
        let native_zip = file_name(t, Some("native-dim")).unwrap();
        create(&dir, &config, &native_zip).unwrap();

        std::fs::write(&ow, "ow-after").unwrap();
        std::fs::write(&nether, "nether-after").unwrap();
        let moved = restore_dimension(&dir, &config, &native_zip, "the_nether")
            .unwrap()
            .unwrap();
        assert_eq!(std::fs::read(&nether).unwrap(), b"nether-before");
        assert_eq!(std::fs::read(&ow).unwrap(), b"ow-after");
        assert_eq!(
            std::fs::read(moved.join("chunks.horizon/r.0.0.sr")).unwrap(),
            b"nether-after"
        );

        // Anvil backup cannot restore one dimension into a native world.
        let anvil_dat = anvil_level_bytes();
        let anvil_zip = file_name(t, Some("anvil-only")).unwrap();
        write_zip(
            &dir.join(DIR).join(&anvil_zip),
            &[
                ("world/level.dat", &anvil_dat),
                (
                    "world/dimensions/minecraft/the_nether/region/r.0.0.mca",
                    b"mca",
                ),
            ],
        );
        let err = restore_dimension(&dir, &config, &anvil_zip, "the_nether").unwrap_err();
        assert!(err.contains("across chunk formats"), "{err}");

        // Ambiguous backup (real Anvil level.dat + level.horizon.dat) is refused for both restores.
        let mixed_zip = file_name(t, Some("mixed")).unwrap();
        write_zip(
            &dir.join(DIR).join(&mixed_zip),
            &[
                ("world/level.dat", &anvil_dat),
                (&format!("world/{}", world_storage::NATIVE_LEVEL), b"native"),
                (
                    "world/dimensions/minecraft/the_nether/chunks.horizon/r.0.0.sr",
                    b"sr",
                ),
            ],
        );
        assert!(restore_at(&dir, &config, &mixed_zip, t).is_err());
        assert!(restore_dimension(&dir, &config, &mixed_zip, "the_nether").is_err());

        // Orphan native level.dat guard without level.horizon.dat is refused for both restores.
        let orphan_guard_zip = file_name(t, Some("orphan-guard")).unwrap();
        write_zip(
            &dir.join(DIR).join(&orphan_guard_zip),
            &[
                ("world/level.dat", &guard),
                (
                    "world/dimensions/minecraft/the_nether/chunks.horizon/r.0.0.sr",
                    b"sr",
                ),
            ],
        );
        assert!(restore_at(&dir, &config, &orphan_guard_zip, t).is_err());
        assert!(restore_dimension(&dir, &config, &orphan_guard_zip, "the_nether").is_err());

        // Backup holding a conversion journal is refused for both restores (including noncanonical paths).
        let journal_zip = file_name(t, Some("journal")).unwrap();
        write_zip(
            &dir.join(DIR).join(&journal_zip),
            &[
                ("./world/level.dat", &guard),
                (
                    &format!("./world/{}", world_storage::NATIVE_LEVEL),
                    b"native",
                ),
                (
                    &format!("world/./{}", world_storage::CONVERT_JOURNAL),
                    b"native\n",
                ),
                (
                    "world/dimensions/minecraft/the_nether/chunks.horizon/r.0.0.sr",
                    b"sr",
                ),
            ],
        );
        assert!(restore_at(&dir, &config, &journal_zip, t).is_err());
        assert!(restore_dimension(&dir, &config, &journal_zip, "the_nether").is_err());

        // Noncanonical native marker (`./world/level.horizon.dat`) alongside Anvil level.dat is caught.
        let noncanon_zip = file_name(t, Some("noncanon")).unwrap();
        write_zip(
            &dir.join(DIR).join(&noncanon_zip),
            &[
                ("world/level.dat", &anvil_dat),
                (
                    &format!("./world/{}", world_storage::NATIVE_LEVEL),
                    b"native",
                ),
                (
                    "world/dimensions/minecraft/the_nether/chunks.horizon/r.0.0.sr",
                    b"sr",
                ),
            ],
        );
        assert!(restore_dimension(&dir, &config, &noncanon_zip, "the_nether").is_err());

        // Non-regular ZIP Unix file type (FIFO) on a marker entry is rejected.
        let fifo_zip = file_name(t, Some("fifo-marker")).unwrap();
        {
            let file = File::create(dir.join(DIR).join(&fifo_zip)).unwrap();
            let mut zip = ZipWriter::new(BufWriter::new(file));
            let reg = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            let fifo = SimpleFileOptions::default()
                .compression_method(CompressionMethod::Deflated)
                .unix_permissions(0o010644);
            zip.start_file("world/level.dat", reg).unwrap();
            zip.write_all(&guard).unwrap();
            zip.start_file(format!("world/{}", world_storage::NATIVE_LEVEL), fifo)
                .unwrap();
            zip.write_all(b"native").unwrap();
            zip.start_file(
                "world/dimensions/minecraft/the_nether/chunks.horizon/r.0.0.sr",
                reg,
            )
            .unwrap();
            zip.write_all(b"sr").unwrap();
            zip.finish().unwrap();
        }
        assert!(restore_dimension(&dir, &config, &fifo_zip, "the_nether").is_err());

        assert!(!dir.join(".horizon/restore").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn restore_refuses_an_open_world_under_session_lock() {
        let dir = std::env::temp_dir().join(format!(
            "horizon-server-restore-lock-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let config = Config::default();
        let world = dir.join("world");
        let nether = world.join("dimensions/minecraft/the_nether/chunks.horizon/r.0.0.sr");
        std::fs::create_dir_all(nether.parent().unwrap()).unwrap();
        std::fs::write(world.join("level.dat"), native_guard_bytes()).unwrap();
        std::fs::write(world.join(world_storage::NATIVE_LEVEL), b"before").unwrap();
        std::fs::write(&nether, b"nether-before").unwrap();

        let t = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_792_000_200);
        let name = file_name(t, Some("locked")).unwrap();
        create(&dir, &config, &name).unwrap();

        let session = SessionLock::acquire(&world).unwrap();
        let err_full = restore_at(&dir, &config, &name, t).unwrap_err();
        assert!(err_full.contains("already open"), "{err_full}");
        let err_dim = restore_dimension(&dir, &config, &name, "the_nether").unwrap_err();
        assert!(err_dim.contains("already open"), "{err_dim}");
        assert!(!dir.join(".horizon/restore").exists());
        drop(session);

        // Once the lock is released, restore succeeds.
        assert!(restore_at(&dir, &config, &name, t).unwrap().is_some());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
