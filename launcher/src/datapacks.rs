//! A world's data packs: `<world>/datapacks/`, each a `.zip` or a folder with a `pack.mcmeta`, as
//! the game discovers them (`datapack::discover`). The game turns on every pack it finds there
//! that the world's saved selection doesn't list as disabled (level.dat's `DataPacks`, with an
//! older world's `datapacks.json` standing for it while that file is there), when the world
//! opens or on `/reload`, so adding one is copying it in.
use crate::packs::{entry, plain};
use crate::worlds::{self, WorldLock};
use horizon_platform::version::DATA_PACK_FORMAT;
use horizon_platform::world::nbt::{self, Limits, Tag};
use horizon_platform::world::{datapack_files, pack_format};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

const SETTINGS: &str = "datapacks.json";
/// A `pack.mcmeta` is a few lines; some carry long notes.
const MAX_META: u64 = 1 << 20;

#[derive(Clone, Debug, PartialEq)]
pub struct DataPack {
    /// Its file or folder name in `datapacks/`; the game's id is `file/<name>`.
    pub file: String,
    pub path: PathBuf,
    /// `pack.mcmeta`'s description as plain text.
    pub description: String,
    /// Off when the world's saved selection lists it as disabled (the game's `/datapack disable`).
    pub enabled: bool,
}

fn settings(world: &Path) -> serde_json::Value {
    fs::read(world.join(SETTINGS))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_else(|| serde_json::json!({}))
}

fn json_disabled(world: &Path) -> Option<Vec<String>> {
    let saved: serde_json::Value =
        serde_json::from_slice(&fs::read(world.join(SETTINGS)).ok()?).ok()?;
    Some(
        saved["disabled"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
    )
}

/// The root tag of the level file the world list reads (`worlds::level_file`), and that file.
fn level_dat(world: &Path) -> Option<(PathBuf, Tag)> {
    let (file, _) = worlds::level_file(world)?;
    let bytes = crate::instances::read_capped(&file, crate::instances::MAX_LEVEL_DAT).ok()?;
    let mut raw = Vec::new();
    let raw = match flate2::read::GzDecoder::new(&bytes[..])
        .take(64 << 20)
        .read_to_end(&mut raw)
    {
        Ok(_) => raw,
        Err(_) => bytes,
    };
    Some((file, nbt::read_named(&raw, Limits::default()).ok()?.0.tag))
}

fn pack_ids(tag: Option<&Tag>) -> Vec<String> {
    match tag {
        Some(Tag::List(ids)) => ids
            .iter()
            .filter_map(|id| match id {
                Tag::String(id) => Some(id.to_string_lossy()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The packs the world's saved selection lists as disabled: the legacy
/// `datapacks.json` while the game hasn't migrated the world past it (the
/// game's own precedence), else level.dat's `DataPacks.Disabled`.
fn off_list(world: &Path) -> Vec<String> {
    json_disabled(world).unwrap_or_else(|| {
        let root = level_dat(world);
        pack_ids(
            root.as_ref()
                .and_then(|(_, r)| r.get("Data"))
                .and_then(|d| d.get("DataPacks"))
                .and_then(|p| p.get("Disabled")),
        )
    })
}

/// The data packs of the world folder `world`, by name.
pub fn list(world: &Path) -> Vec<DataPack> {
    let off = off_list(world);
    let mut packs: Vec<DataPack> = fs::read_dir(world.join("datapacks"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let file = e.file_name().to_str()?.to_string();
            let zip = path.is_file() && file.to_ascii_lowercase().ends_with(".zip");
            if !(zip || path.is_dir()) {
                return None;
            }
            let meta: serde_json::Value =
                pack_format::first_json(&entry(&path, "pack.mcmeta")?).ok()?;
            Some(DataPack {
                enabled: !off.contains(&format!("file/{file}")),
                description: plain(&meta["pack"]["description"]),
                file,
                path,
            })
        })
        .collect();
    packs.sort_by_key(|p| p.file.to_lowercase());
    packs
}

/// Whether a zip is a data pack: a `pack.mcmeta` and a `data/` folder, its own or in an overlay
/// this game lays over it.
fn check(file: &Path) -> Result<(), String> {
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let archive = fs::File::open(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let zip = horizon_port_pack::zip_intake::open(archive)
        .map_err(|e| format!("{}: {e}", file.display()))?;
    if zip.index_for_name("pack.mcmeta").is_none() {
        return Err(format!("{name} is not a pack: it has no pack.mcmeta."));
    }
    let names: Vec<_> = zip
        .file_names()
        .collect::<Result<_, _>>()
        .map_err(|e| format!("{name} has an entry whose name can't be read: {e}"))?;
    if !names.iter().any(|n| n.starts_with("data/")) && Listing::read(file)?.data().is_empty() {
        return Err(format!(
            "{name} has no data folder: it is a resource pack, not a data pack."
        ));
    }
    Ok(())
}

/// Copies a data pack zip into the world's `datapacks/` under a free name. The game turns it on
/// the next time the world opens (or on `/reload`).
pub fn add(world: &Path, file: &Path) -> Result<DataPack, String> {
    check(file)?;
    let dir = world.join("datapacks");
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let name = file.file_name().ok_or("A pack file has a name")?;
    let stem = Path::new(name)
        .file_stem()
        .unwrap_or(name)
        .to_string_lossy();
    // The game only discovers archives ending in lowercase .zip. Normalize
    // just the new copy's suffix, keeping the source and its stem unchanged.
    let first = match name.to_str() {
        Some(name) if name.to_ascii_lowercase().ends_with(".zip") => {
            dir.join(format!("{}.zip", &name[..name.len() - 4]))
        }
        _ => dir.join(name),
    };
    let lock = worlds::try_lock_world(world)?;
    // A pack of the same name removed while it was disabled would stay off. `forget` can't change
    // that while the game has the world open, so such a name isn't free then.
    let off = match lock {
        Some(_) => Vec::new(),
        None => off_list(world),
    };
    let id = |pack: &Path| format!("file/{}", pack.file_name().unwrap().to_string_lossy());
    let copy_error = |e| format!("Could not copy {}: {e}", file.display());
    let mut source = fs::File::open(file).map_err(copy_error)?;
    let permissions = source.metadata().map_err(copy_error)?.permissions();
    let (target, mut copy) = (1..)
        .map(|n| match n {
            1 => first.clone(),
            n => dir.join(format!("{stem} ({n}).zip")),
        })
        .find_map(|p| {
            // Reserve a free name exclusively. While a world is open, two
            // imports can reach the same normalized name at the same time.
            // Directories, dangling links and disabled IDs still occupy names.
            if p.exists() || p.is_symlink() || off.contains(&id(&p)) {
                return None;
            }
            match fs::OpenOptions::new().write(true).create_new(true).open(&p) {
                Ok(copy) => Some(Ok((p, copy))),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => None,
                Err(e) => Some(Err(e)),
            }
        })
        .unwrap()
        .map_err(copy_error)?;
    let file_name = target.file_name().unwrap().to_string_lossy().into_owned();
    // Once reserved, a failure must take our copy back out: left in
    // `datapacks/`, the game would turn it on at the next open even though
    // the add reported failure (and the two selection lists may diverge).
    let added = (|| {
        std::io::copy(&mut source, &mut copy).map_err(copy_error)?;
        // As with fs::copy, validation can reopen the copied file even
        // under a restrictive Unix umask. Unix can unlink a read-only file.
        #[cfg(unix)]
        copy.set_permissions(permissions).map_err(copy_error)?;
        drop(copy);
        forget(world, &file_name, lock)?;
        let pack = list(world)
            .into_iter()
            .find(|p| p.file == file_name)
            .ok_or_else(|| format!("{} is not a data pack the game reads", target.display()))?;
        // Keep the new file writable until validation succeeds on Windows,
        // so a failed copy of a read-only source can still be removed.
        #[cfg(not(unix))]
        fs::set_permissions(&target, permissions).map_err(copy_error)?;
        Ok(pack)
    })();
    if let Err(e) = added {
        let _ = fs::remove_file(&target);
        return Err(e);
    }
    added
}

/// Drops `file/<name>` from the saved selection — both lists of the legacy
/// `datapacks.json` and of level.dat's `DataPacks` — when it is there, so a
/// pack taken out (or put back under the same name) does not stay listed.
/// Without a `lock` the game has the world open and the lists are its own: it
/// writes them, and everything else in level.dat, each time it saves.
fn forget(world: &Path, file: &str, lock: Option<WorldLock>) -> Result<(), String> {
    let Some(_lock) = lock else {
        return Ok(());
    };
    let id = format!("file/{file}");
    let mut s = settings(world);
    let mut changed = false;
    for key in ["enabled", "disabled"] {
        if let Some(list) = s[key].as_array_mut() {
            let before = list.len();
            list.retain(|v| v.as_str() != Some(id.as_str()));
            changed |= list.len() != before;
        }
    }
    if changed {
        let text = serde_json::to_string_pretty(&s).unwrap();
        worlds::replace_file(&world.join(SETTINGS), text.as_bytes())
            .map_err(|e| format!("{SETTINGS}: {e}"))?;
    }
    forget_in_level_dat(world, &id)
}

/// Drops `id` from level.dat's `DataPacks` lists; a level.dat that can't be
/// read (or has no such lists) is left as it is, as `worlds::rename_level` does.
fn forget_in_level_dat(world: &Path, id: &str) -> Result<(), String> {
    let Some((file, mut root)) = level_dat(world) else {
        return Ok(());
    };
    let Some(packs) = root.get_mut("Data").and_then(|d| d.get_mut("DataPacks")) else {
        return Ok(());
    };
    let mut changed = false;
    for key in ["Enabled", "Disabled"] {
        if let Some(Tag::List(list)) = packs.get_mut(key) {
            let before = list.len();
            list.retain(|v| !matches!(v, Tag::String(s) if s.to_string_lossy() == id));
            changed |= list.len() != before;
        }
    }
    if !changed {
        return Ok(());
    }
    worlds::write_level_dat(&file, root).map_err(|e| format!("{}: {e}", file.display()))
}

/// The data pack a command names: its file name, with or without `.zip`.
pub fn find(world: &Path, query: &str) -> Result<DataPack, String> {
    list(world)
        .into_iter()
        .find(|p| p.file == query || p.file.strip_suffix(".zip") == Some(query))
        .ok_or_else(|| {
            format!(
                "No data pack {query} in {}",
                world.join("datapacks").display()
            )
        })
}

/// Moves the data pack to the system's trash and forgets it in the saved selection.
pub fn remove(world: &Path, pack: &DataPack) -> Result<(), String> {
    // First, so that a world that can't be locked keeps its pack.
    let lock = worlds::try_lock_world(world)?;
    crate::desktop_seams::to_trash(&pack.path)
        .map_err(|e| format!("Could not move {} to the trash: {e}", pack.file))?;
    forget(world, &pack.file, lock)
}

/// A data pack's files by kind (`function`, `worldgen`, `item tag`...), with how many each.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Coverage {
    /// What Horizon runs.
    pub read: Vec<(String, usize)>,
    /// What it doesn't read yet.
    pub unread: Vec<(String, usize)>,
}

impl Coverage {
    /// "Runs its 12 functions, 1 predicate. Not read yet: 40 worldgen, 3 recipes."
    pub fn summary(&self) -> String {
        let runs = match self.read.is_empty() {
            true => "Nothing in it runs in Horizon yet.".to_string(),
            false => format!("Runs its {}.", counts(&self.read)),
        };
        match self.unread.is_empty() {
            true => runs,
            false => format!("{runs} Not read yet: {}.", self.not_read()),
        }
    }

    /// "1077 worldgen, 653 loot tables, 16 recipes": what Horizon doesn't read yet, the six
    /// biggest kinds and how many other kinds.
    pub fn not_read(&self) -> String {
        let mut biggest = self.unread.clone();
        biggest.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        let others = biggest.len().saturating_sub(6);
        biggest.truncate(6);
        match others {
            0 => counts(&biggest),
            1 => format!("{} and 1 other kind", counts(&biggest)),
            n => format!("{} and {n} other kinds", counts(&biggest)),
        }
    }
}

/// The folders of a data pack, `tags/` included, that had a plural name before 1.21.
const PLURAL: [&str; 12] = [
    "advancements",
    "blocks",
    "entity_types",
    "fluids",
    "functions",
    "game_events",
    "item_modifiers",
    "items",
    "loot_tables",
    "predicates",
    "recipes",
    "structures",
];

fn counts(list: &[(String, usize)]) -> String {
    list.iter()
        .map(|(k, n)| {
            // Packs for 1.20 and older name these folders in the plural.
            let (folder, tag) = match k.strip_suffix(" tag") {
                Some(folder) => (folder, " tag"),
                None => (k.as_str(), ""),
            };
            let folder = match PLURAL.contains(&folder) {
                true => &folder[..folder.len() - 1],
                false => folder,
            };
            let one = format!("{folder}{tag}").replace('_', " ");
            match *n == 1 || one == "worldgen" {
                true => format!("{n} {one}"),
                false => format!("{n} {one}s"),
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The folder's name since 1.21 (and 26.3, for `worldgen`), when `folder` is an older one:
/// neither vanilla nor Horizon reads it.
fn renamed(folder: &str) -> Option<String> {
    match folder {
        "worldgen/configured_carver" => return Some("worldgen/carver".into()),
        "worldgen/configured_feature" => return Some("worldgen/feature".into()),
        _ => {}
    }
    let name = folder.strip_prefix("tags/").unwrap_or(folder);
    PLURAL
        .contains(&name)
        .then(|| folder[..folder.len() - 1].to_owned())
}

/// What a data pack zip says of itself: its `pack.mcmeta` and the names of its files. Kept by the
/// mod browser, so what Horizon reads of a pack is judged again without its zip.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Listing {
    meta: Option<serde_json::Value>,
    files: Vec<String>,
}

impl Listing {
    pub fn read(file: &Path) -> Result<Listing, String> {
        let at = |e: &dyn std::fmt::Display| format!("{}: {e}", file.display());
        let archive = fs::File::open(file).map_err(|e| at(&e))?;
        let mut zip = horizon_port_pack::zip_intake::open(archive).map_err(|e| at(&e))?;
        let files = zip
            .file_names()
            .map(|name| name.map(|name| name.to_string()))
            .collect::<Result<Vec<String>, _>>()
            .map_err(|e| at(&e))?;
        let mut meta = Vec::new();
        if let Ok(entry) = zip.by_name("pack.mcmeta") {
            entry
                .take(MAX_META)
                .read_to_end(&mut meta)
                .map_err(|e| at(&e))?;
        }
        Ok(Listing {
            meta: pack_format::first_json(&meta).ok(),
            files: files.into_iter().filter(|n| !n.ends_with('/')).collect(),
        })
    }

    /// The overlay folders this game lays over the pack. An error is a `pack.mcmeta` that makes
    /// the game drop the pack.
    fn overlays(&self) -> Result<Vec<String>, String> {
        let meta = self.meta.as_ref().ok_or("pack.mcmeta does not parse")?;
        // The outer shapes the game's text component codec takes. What an object holds isn't checked.
        match &meta["pack"]["description"] {
            serde_json::Value::String(_) | serde_json::Value::Object(_) => {}
            serde_json::Value::Array(parts) if !parts.is_empty() => {}
            _ => return Err("pack.mcmeta has no valid pack description".into()),
        }
        pack_format::overlays_for(meta, DATA_PACK_FORMAT)
    }

    /// Whether the game takes the pack, and if so how the formats it declares compare with this
    /// game's: `Less` is older, None is none that's valid.
    pub fn compatibility(&self) -> Result<Option<Ordering>, String> {
        self.overlays()?;
        let meta = self.meta.as_ref().unwrap_or(&serde_json::Value::Null);
        Ok(pack_format::declared_range_from(meta, DATA_PACK_FORMAT))
    }

    /// The files under `data/`, the pack's own and those of the overlays that apply. An overlay's
    /// file replaces the pack's own of the same name: one file.
    fn data(&self) -> BTreeSet<&str> {
        let overlays = self.overlays().unwrap_or_default();
        self.files
            .iter()
            .flat_map(|name| {
                // An overlay may itself be called `data`, so a name can be read both ways.
                let laid = overlays
                    .iter()
                    .filter_map(|o| name.strip_prefix(o.as_str())?.strip_prefix('/'));
                std::iter::once(name.as_str()).chain(laid)
            })
            .filter(|name| name.starts_with("data/"))
            .collect()
    }

    /// The pack's files by kind, its overlays' included, split into what the game reads and what
    /// it doesn't yet. Files that vanilla passes over too don't count: those in no registry
    /// folder, and an older game's folder beside the one this game reads.
    pub fn coverage(&self) -> Coverage {
        let mut folders = BTreeMap::<&str, usize>::new();
        for folder in self.data().into_iter().filter_map(datapack_files::folder) {
            *folders.entry(folder).or_default() += 1;
        }
        let (mut read, mut unread) = (BTreeMap::new(), BTreeMap::new());
        for (folder, n) in &folders {
            let reads = datapack_files::reads(folder);
            if !reads && renamed(folder).is_some_and(|now| folders.contains_key(now.as_str())) {
                continue;
            }
            let kinds = if reads { &mut read } else { &mut unread };
            *kinds.entry(kind(folder, reads)).or_default() += n;
        }
        Coverage {
            read: read.into_iter().collect(),
            unread: unread.into_iter().collect(),
        }
    }
}

/// How the lists name a registry folder: `function`, `biome tag`, `worldgen` for all the chunk
/// generator reads and `worldgen <folder>` for what it doesn't.
fn kind(folder: &str, reads: bool) -> String {
    if let Some(registry) = folder.strip_prefix("tags/") {
        let name = registry.strip_prefix("worldgen/").unwrap_or(registry);
        return format!("{name} tag");
    }
    match folder.strip_prefix("worldgen/") {
        Some(_) if reads => "worldgen".into(),
        Some(name) => format!("worldgen {name}"),
        None => folder.into(),
    }
}

#[cfg(test)]
#[path = "datapacks/tests.rs"]
mod tests;
