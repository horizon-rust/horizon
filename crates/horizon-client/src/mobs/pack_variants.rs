//! The mob variant registries a world loads from its packs
//! (`RegistryDataLoader.WORLDGEN_REGISTRIES`: `wolf_variant`, `pig_variant`, ...
//! and the `*_sound_variant` registries), and the index a mob keeps for an entry.
//!
//! A mob keeps its variant as a byte (`Extra.variant`, `Extra.sound_variant`). The
//! game's own entries keep the fixed indices the renderers and tables use. An entry
//! a data pack or a content mod adds takes the next free index of its registry, for
//! the rest of the process, so a name maps to the same index whichever world added
//! it. Saves, commands and the network carry the entry's name, never the index.
use horizon_world::loot::PackOverlay;
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    sync::{PoisonError, RwLock},
};

/// The variant registries `finalizeSpawn` picks from, by folder.
pub use crate::datapack::MOB_VARIANT_KINDS as REGISTRIES;

/// An entry's name as the game keeps it: the path alone in `minecraft`, else
/// `namespace:path`.
pub fn short(id: &str) -> &str {
    id.strip_prefix("minecraft:").unwrap_or(id)
}

/// An entry's full id: `minecraft:` before a name that has no namespace.
pub fn qualified(name: &str) -> String {
    if name.contains(':') {
        name.to_owned()
    } else {
        format!("minecraft:{name}")
    }
}

/// The files of one variant registry, as `RegistryDataLoader` loads them: the
/// resource root's entries in every namespace (the game's and the content mods'),
/// then the world's packs, the top pack's file for each id. A file whose load
/// conditions fail is left out. In registration order: by the file's
/// `Identifier` (`<path>.json`, then namespace; `FileToIdConverter.listMatchingResources`).
pub fn entries(root: &Path, dir: &str, overlay: &PackOverlay) -> Vec<(String, Value)> {
    let mut found: BTreeMap<String, Value> = BTreeMap::new();
    let data = root.join("data");
    for ns in horizon_world::json_folder::namespaces(&data) {
        let Ok(folder) = horizon_world::json_folder::read(&data.join(&ns).join(dir)) else {
            continue;
        };
        for file in &folder.files {
            let Some(value) = file
                .bytes()
                .ok()
                .and_then(|b| serde_json::from_slice::<Value>(b).ok())
            else {
                continue;
            };
            found.insert(format!("{ns}:{}", file.name), value);
        }
    }
    for (id, files) in overlay.kind(dir) {
        match serde_json::from_slice::<Value>(PackOverlay::top(files)) {
            Ok(value) => {
                found.insert(id.to_owned(), value);
            }
            Err(e) => log::warn!("Horizon: data pack {dir} {id} is not read: {e}"),
        }
    }
    let mut entries: Vec<(String, Value)> = found
        .into_iter()
        .filter(|(id, value)| overlay.conditions.allows_id(value, dir, id))
        .collect();
    entries.sort_by_cached_key(|(id, _)| {
        let (ns, path) = id.split_once(':').unwrap_or(("minecraft", id));
        (format!("{path}.json"), ns.to_owned())
    });
    entries
}

/// The names each registry has beyond the game's own, in the order they were
/// first seen: an added entry's index is the game's count plus its place here.
static ADDED: RwLock<BTreeMap<&'static str, Vec<&'static str>>> = RwLock::new(BTreeMap::new());

/// The place of `name` among the entries `registry` gained after the game's own.
pub fn added_index(registry: &str, name: &str) -> Option<usize> {
    let name = short(name);
    let added = ADDED.read().unwrap_or_else(PoisonError::into_inner);
    added.get(registry)?.iter().position(|n| *n == name)
}

/// The added entry of `registry` at `index` (its place after the game's own).
pub fn added_name(registry: &str, index: usize) -> Option<&'static str> {
    let added = ADDED.read().unwrap_or_else(PoisonError::into_inner);
    added.get(registry)?.get(index).copied()
}

/// Gives `name` an index in `registry` when it is none of the game's own
/// (`builtin`) and has none yet; `room` is how many indices the registry has
/// left past the game's. The place among the added entries, or None when
/// it is the game's own or the registry is full.
pub fn add(
    registry: &'static str,
    name: &str,
    builtin: impl Fn(&str) -> bool,
    room: usize,
) -> Option<usize> {
    let name = short(name);
    if builtin(name) {
        return None;
    }
    if let Some(i) = added_index(registry, name) {
        return Some(i);
    }
    let mut added = ADDED.write().unwrap_or_else(PoisonError::into_inner);
    let names = added.entry(registry).or_default();
    if let Some(i) = names.iter().position(|n| *n == name) {
        return Some(i);
    }
    if names.len() >= room {
        log::warn!("Horizon: {registry} has too many entries; {name} is drawn as the default");
        return None;
    }
    names.push(Box::leak(name.to_owned().into_boxed_str()));
    Some(names.len() - 1)
}

/// A sound variant's sound events (`*SoundVariant.adult_sounds` and
/// `baby_sounds`; a cow's file holds one set), by field (`ambient_sound`...).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SoundSet {
    adult: HashMap<String, String>,
    baby: Option<HashMap<String, String>>,
}
impl SoundSet {
    pub fn from_json(value: &Value) -> Self {
        let set = |v: &Value| -> HashMap<String, String> {
            v.as_object()
                .into_iter()
                .flatten()
                .filter_map(|(field, sound)| {
                    // A `SoundEvent` holder: its id, or the inline event's `sound_id`.
                    let id = sound.as_str().or_else(|| sound["sound_id"].as_str())?;
                    Some((field.clone(), short(id).to_owned()))
                })
                .collect()
        };
        match value.get("adult_sounds") {
            Some(adult) => Self {
                adult: set(adult),
                baby: value.get("baby_sounds").map(set),
            },
            None => Self {
                adult: set(value),
                baby: None,
            },
        }
    }
    /// The event for `kind` (`ambient`, `growl`...): the baby's set for a baby
    /// when the variant has one.
    pub fn sound(&self, kind: &str, baby: bool) -> Option<&str> {
        let set = self.baby.as_ref().filter(|_| baby).unwrap_or(&self.adult);
        set.get(&format!("{kind}_sound")).map(String::as_str)
    }
}

/// The open world's sound variant registries: the entry names in registration
/// order, and the sound sets the winning entry files give, by entry name. The
/// game's own files name the sounds the game derives from the name, so a mod
/// that replaces one of them in the root is heard the same way.
#[derive(Clone, Debug, Default)]
pub struct SoundRegistry {
    pub names: Vec<String>,
    pub sets: HashMap<String, SoundSet>,
}
static SOUND_REGISTRIES: RwLock<BTreeMap<&'static str, SoundRegistry>> =
    RwLock::new(BTreeMap::new());

/// Puts the open world's sound variant registry `registry` in place of the last world's.
pub fn install_sound_registry(registry: &'static str, sounds: SoundRegistry) {
    let mut all = SOUND_REGISTRIES
        .write()
        .unwrap_or_else(PoisonError::into_inner);
    all.insert(registry, sounds);
}

/// The sound event `kind` of the entry `name` of `registry`, when the open world
/// defines that entry's sounds.
pub fn sound(registry: &str, name: &str, kind: &str, baby: bool) -> Option<String> {
    let all = SOUND_REGISTRIES
        .read()
        .unwrap_or_else(PoisonError::into_inner);
    all.get(registry)?
        .sets
        .get(short(name))?
        .sound(kind, baby)
        .map(str::to_owned)
}

/// The open world's entries of the sound variant registry `registry`, in
/// registration order; None before a world installs it.
pub fn sound_names(registry: &str) -> Option<Vec<String>> {
    let all = SOUND_REGISTRIES
        .read()
        .unwrap_or_else(PoisonError::into_inner);
    all.get(registry).map(|r| r.names.clone())
}

/// The variant registries whose entries name the textures and model a mob is
/// drawn with (`*Variant.NETWORK_CODEC`).
pub const LOOK_REGISTRIES: [&str; 7] = [
    "pig_variant",
    "cow_variant",
    "chicken_variant",
    "cat_variant",
    "wolf_variant",
    "frog_variant",
    "zombie_nautilus_variant",
];

/// What a variant entry tells its renderer (`PigRenderer`, `WolfRenderer`...): its
/// textures (`ClientAsset.ResourceTexture`, as atlas names: the path alone in
/// `minecraft`, else `namespace:path`) and its model type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VariantLook {
    /// `asset_id`, or a wolf's `assets`: wild, tame, angry.
    pub adult: [&'static str; 3],
    /// `baby_asset_id`, or a wolf's `baby_assets`; None for a variant that has
    /// none (the frog's, the zombie nautilus's).
    pub baby: Option<[&'static str; 3]>,
    /// `ModelAndTexture.model`: `normal` when the entry names none.
    pub model: &'static str,
}
impl VariantLook {
    /// Wild, in [`Self::texture`].
    pub const WILD: usize = 0;
    /// Tame, in [`Self::texture`].
    pub const TAME: usize = 1;
    /// Angry, in [`Self::texture`].
    pub const ANGRY: usize = 2;
    /// An entry's data as its codec reads it; None when it names no texture.
    pub fn from_json(value: &Value) -> Option<Self> {
        let id = |v: &Value| v.as_str().and_then(|s| intern(short(s)));
        let wolf = |v: &Value| Some([id(&v["wild"])?, id(&v["tame"])?, id(&v["angry"])?]);
        if let Some(assets) = value.get("assets") {
            return Some(Self {
                adult: wolf(assets)?,
                baby: value.get("baby_assets").and_then(wolf),
                model: "normal",
            });
        }
        let adult = id(value.get("asset_id")?)?;
        Some(Self {
            adult: [adult; 3],
            baby: value.get("baby_asset_id").and_then(id).map(|b| [b; 3]),
            model: match value.get("model").and_then(Value::as_str) {
                Some(model) => intern(model)?,
                None => "normal",
            },
        })
    }
    /// The texture of an adult or a baby: `kind` is [`Self::WILD`], [`Self::TAME`]
    /// or [`Self::ANGRY`] (`Wolf.getTexture`); the others have one. An entry
    /// without baby textures draws its babies with the adult's.
    pub fn texture(&self, baby: bool, kind: usize) -> &'static str {
        let set = self.baby.filter(|_| baby).unwrap_or(self.adult);
        set[kind.min(2)]
    }
}

/// How many texture and model names the looks may intern between them. A
/// server names them, and an interned copy is kept for the rest of the
/// process, so the pool is bounded: past it an entry has no look.
const MAX_INTERNED: usize = 8192;

/// One copy of each texture and model name the looks name, for the rest of the
/// process; None when the pool is full.
fn intern(name: &str) -> Option<&'static str> {
    static NAMES: RwLock<std::collections::BTreeSet<&'static str>> =
        RwLock::new(std::collections::BTreeSet::new());
    if let Some(n) = NAMES
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(name)
    {
        return Some(n);
    }
    let mut names = NAMES.write().unwrap_or_else(PoisonError::into_inner);
    if let Some(n) = names.get(name) {
        return Some(n);
    }
    if names.len() >= MAX_INTERNED {
        return None;
    }
    let n: &'static str = Box::leak(name.to_owned().into_boxed_str());
    names.insert(n);
    Some(n)
}

/// Whether `value` is an entry of `registry` as its `NETWORK_CODEC` (and
/// `DIRECT_CODEC`) reads it: the baby textures a record requires are there,
/// and a `model` is one of the registry's `ModelType` names. An entry a
/// vanilla server could not sync has no look, rather than the adult's
/// textures standing in for a baby's. The frog and the zombie nautilus have
/// no baby field.
fn codec_valid(registry: &str, value: &Value) -> bool {
    let text = |k: &str| value.get(k).and_then(Value::as_str);
    let model = |allowed: &[&str]| text("model").is_none_or(|m| allowed.contains(&m));
    let wolf_set = |k: &str| {
        value.get(k).is_some_and(|v| {
            ["wild", "tame", "angry"]
                .iter()
                .all(|f| v.get(f).and_then(Value::as_str).is_some())
        })
    };
    match registry {
        "wolf_variant" => wolf_set("assets") && wolf_set("baby_assets"),
        "pig_variant" | "chicken_variant" => {
            text("asset_id").is_some()
                && text("baby_asset_id").is_some()
                && model(&["normal", "cold"])
        }
        "cow_variant" => {
            text("asset_id").is_some()
                && text("baby_asset_id").is_some()
                && model(&["normal", "cold", "warm"])
        }
        "cat_variant" => text("asset_id").is_some() && text("baby_asset_id").is_some(),
        "zombie_nautilus_variant" => text("asset_id").is_some() && model(&["normal", "warm"]),
        "frog_variant" => text("asset_id").is_some(),
        _ => false,
    }
}

/// The looks of the registries the client last received, by registry, then entry name.
static LOOKS: RwLock<BTreeMap<&'static str, HashMap<String, VariantLook>>> =
    RwLock::new(BTreeMap::new());

/// Puts the looks of `registry`'s entries in place of the last server's.
pub fn install_looks(registry: &'static str, looks: HashMap<String, VariantLook>) {
    let mut all = LOOKS.write().unwrap_or_else(PoisonError::into_inner);
    all.insert(registry, looks);
}

/// The looks of the variant registries a server synchronized
/// (`ClientboundRegistryDataPacket`): every codec-valid entry with data (the
/// client fills a known pack's from its own resources), by name. One server's
/// looks replace the last one's outright: a registry it didn't send has none,
/// so no look outlives the session that named it.
pub fn install_synced_looks(registries: &horizon_protocol::registry::Dynamic) {
    LOOKS
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    for dir in LOOK_REGISTRIES {
        let registry = format!("minecraft:{dir}");
        if !registries.registries.contains_key(&registry) {
            continue;
        }
        let looks = (0..registries.len(&registry))
            .filter_map(|i| {
                let id = i32::try_from(i).ok()?;
                let name = registries.name(&registry, id)?;
                let value = registries.entry_json(&registry, id)?;
                if !codec_valid(dir, &value) {
                    return None;
                }
                let look = VariantLook::from_json(&value)?;
                Some((short(name).to_owned(), look))
            })
            .collect();
        install_looks(dir, looks);
    }
}

/// The look of the entry `name` of `registry`, when the server's registry has its data.
pub fn look(registry: &str, name: &str) -> Option<VariantLook> {
    let all = LOOKS.read().unwrap_or_else(PoisonError::into_inner);
    all.get(registry)?.get(short(name)).copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pack_entries_join_and_replace_the_root_in_registration_order() {
        let root = std::env::temp_dir().join(format!(
            "horizon-pack-variants-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let dir = root.join("data/minecraft/wolf_variant");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("pale.json"),
            r#"{"spawn_conditions":[{"priority":0}]}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("woods.json"),
            r#"{"spawn_conditions":[{"priority":1}]}"#,
        )
        .unwrap();
        let file = |v: Value| vec![serde_json::to_vec(&v).unwrap()];
        let files = vec![
            (
                "wolf_variant/mypack:ghost".to_owned(),
                file(json!({"spawn_conditions":[{"priority":100}]})),
            ),
            (
                "wolf_variant/minecraft:woods".to_owned(),
                file(json!({"spawn_conditions":[{"priority":7}]})),
            ),
        ];
        let overlay = PackOverlay {
            files: &files,
            ..PackOverlay::NONE
        };
        let entries = entries(&root, "wolf_variant", &overlay);
        std::fs::remove_dir_all(&root).ok();
        let ids: Vec<&str> = entries.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, ["mypack:ghost", "minecraft:pale", "minecraft:woods"]);
        assert_eq!(entries[2].1["spawn_conditions"][0]["priority"], 7);
    }

    #[test]
    fn only_codec_valid_entries_have_looks() {
        // `PigVariant.NETWORK_CODEC` requires `baby_asset_id` and a known model.
        assert!(!codec_valid(
            "pig_variant",
            &json!({"asset_id": "minecraft:entity/pig/pig_cold", "model": "cold"})
        ));
        assert!(!codec_valid(
            "pig_variant",
            &json!({"asset_id": "minecraft:entity/pig/pig_cold",
                "baby_asset_id": "minecraft:entity/pig/pig_cold_baby", "model": "warm"})
        ));
        assert!(codec_valid(
            "pig_variant",
            &json!({"asset_id": "minecraft:entity/pig/pig_cold",
                "baby_asset_id": "minecraft:entity/pig/pig_cold_baby", "model": "cold"})
        ));
        // The cow's model type also knows `warm`.
        assert!(codec_valid(
            "cow_variant",
            &json!({"asset_id": "minecraft:entity/cow/cow_warm",
                "baby_asset_id": "minecraft:entity/cow/cow_warm_baby", "model": "warm"})
        ));
        // A wolf needs both texture sets complete.
        let wolf = json!({"wild": "minecraft:entity/wolf/a", "tame": "minecraft:entity/wolf/b",
            "angry": "minecraft:entity/wolf/c"});
        assert!(!codec_valid("wolf_variant", &json!({"assets": wolf})));
        assert!(codec_valid(
            "wolf_variant",
            &json!({"assets": wolf, "baby_assets": wolf})
        ));
        // The frog has no baby field to require.
        assert!(codec_valid(
            "frog_variant",
            &json!({"asset_id": "minecraft:entity/frog/frog_temperate"})
        ));
        assert!(!codec_valid("frog_variant", &json!({})));
    }

    #[test]
    fn an_added_name_keeps_its_index_and_a_full_registry_takes_no_more() {
        let builtin = |n: &str| n == "pale";
        assert_eq!(add("test_variant", "minecraft:pale", builtin, 2), None);
        assert_eq!(add("test_variant", "mypack:ghost", builtin, 2), Some(0));
        assert_eq!(add("test_variant", "minecraft:fog", builtin, 2), Some(1));
        assert_eq!(add("test_variant", "mypack:ghost", builtin, 2), Some(0));
        assert_eq!(add("test_variant", "mypack:third", builtin, 2), None);
        assert_eq!(added_name("test_variant", 1), Some("fog"));
        assert_eq!(added_index("test_variant", "minecraft:fog"), Some(1));
    }
}
