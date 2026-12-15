//! Villager types a content mod adds (`data/<ns>/villager_type/<name>.json`), such as Let's Do
//! Meadow's `meadow:meadow`.
//!
//! Vanilla's seven (plains, desert, jungle, savanna, snow, swamp, taiga) keep indexes 0 to 6 in a
//! villager's `variant`. A mod's types follow in the order of their ids, as indexes 7 and up. The
//! index is never saved: `VillagerData.type` holds the type's id (`minecraft:plains`,
//! `meadow:meadow`), so a save keeps its types whatever the order of the mods. A save whose type
//! no loaded mod provides reads as plains (the villager's default), as an id the game does not
//! know does in vanilla.
//!
//! A type file:
//! `{ "biomes": ["meadow:meadow", "#meadow:has_meadow_villagers"],
//!    "baby_texture": "...", "zombie_baby_texture": "..." }`
//! - `biomes`: what `VillagerType.BY_BIOME` maps to this type: biome ids, or `#tag`s of biomes.
//!   A mod's entry replaces vanilla's for the same biome (`BY_BIOME.put`); a later type in id
//!   order replaces an earlier one.
//! - The adult textures are the ones the type's id names, as vanilla's are:
//!   `<ns>:entity/villager/type/<name>` and `<ns>:entity/zombie_villager/type/<name>`
//!   (`assets/<ns>/textures/...png`, the `villager.hat` metadata is read from them as vanilla's).
//! - `baby_texture` / `zombie_baby_texture`: the baby's sheets, when the mod has them
//!   (`<ns>:entity/villager/baby/<name>`; the baby models have their own layout, which 1.20.1 mods
//!   do not know). Without one the plains baby sheet is drawn.
use std::sync::RwLock;

/// Vanilla's villager types, in `VillagerType`'s registration order.
pub const VANILLA: [&str; 7] = [
    "plains", "desert", "jungle", "savanna", "snow", "swamp", "taiga",
];

/// A type a mod declares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Type {
    /// `<ns>:<name>`.
    pub id: String,
    /// Biome ids, and `#tag`s, `VillagerType.BY_BIOME` maps to the type.
    pub biomes: Vec<String>,
    pub baby_texture: Option<String>,
    pub zombie_baby_texture: Option<String>,
}

/// The mods' types, sorted by id.
#[derive(Clone, Debug, Default)]
pub struct Types {
    extra: Vec<Type>,
}

static TYPES: RwLock<Types> = RwLock::new(Types { extra: Vec::new() });

/// Replaces the mods' types.
pub fn set(types: Vec<Type>) {
    let types = Types::new(types);
    log::info!("Horizon: {} villager type(s) from mods", types.extra.len());
    *TYPES.write().unwrap_or_else(|e| e.into_inner()) = types;
}

fn types() -> std::sync::RwLockReadGuard<'static, Types> {
    TYPES.read().unwrap_or_else(|e| e.into_inner())
}

/// Reads one type file; `id` is its `<ns>:<name>`.
pub fn parse(id: &str, text: &str) -> Result<Type, String> {
    let doc: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let biomes = match &doc["biomes"] {
        serde_json::Value::String(one) => vec![one.clone()],
        serde_json::Value::Array(list) => list
            .iter()
            .map(|b| {
                b.as_str()
                    .map(str::to_owned)
                    .ok_or("a biome is not a string")
            })
            .collect::<Result<_, _>>()?,
        serde_json::Value::Null => Vec::new(),
        _ => return Err("biomes is neither a biome, a #tag nor a list of them".into()),
    };
    let texture = |key: &str| {
        doc[key]
            .as_str()
            .map(|t| t.trim_start_matches("minecraft:").to_owned())
    };
    if id
        .split_once(':')
        .is_none_or(|(ns, name)| ns.is_empty() || name.is_empty())
    {
        return Err(format!("{id} is not a namespaced id"));
    }
    Ok(Type {
        id: id.to_owned(),
        biomes,
        baby_texture: texture("baby_texture"),
        zombie_baby_texture: texture("zombie_baby_texture"),
    })
}

impl Types {
    /// The registry with these mod types: sorted by id, a duplicate id dropped. A `u8` holds the
    /// index.
    pub fn new(mut extra: Vec<Type>) -> Self {
        extra.sort_by(|a, b| a.id.cmp(&b.id));
        extra.dedup_by(|a, b| a.id == b.id);
        extra.truncate(250 - VANILLA.len());
        Self { extra }
    }

    /// How many types there are.
    pub fn count(&self) -> usize {
        VANILLA.len() + self.extra.len()
    }

    /// The type's id, `minecraft:plains` or `<ns>:<name>`; an index nobody has is plains.
    pub fn id(&self, index: u8) -> String {
        let index = usize::from(index);
        match index.checked_sub(VANILLA.len()) {
            None => format!("minecraft:{}", VANILLA[index]),
            Some(i) => self
                .extra
                .get(i)
                .map_or_else(|| format!("minecraft:{}", VANILLA[0]), |t| t.id.clone()),
        }
    }

    /// The index of a type by its id; vanilla's may be bare (`plains`) or carry `minecraft:`.
    pub fn position(&self, id: &str) -> Option<u8> {
        let bare = id.strip_prefix("minecraft:").unwrap_or(id);
        VANILLA
            .iter()
            .position(|v| *v == bare)
            .or_else(|| {
                self.extra
                    .iter()
                    .position(|t| t.id == id)
                    .map(|i| i + VANILLA.len())
            })
            .map(|i| i as u8)
    }

    /// The type of a mod, if `index` is one.
    fn extra(&self, index: u8) -> Option<&Type> {
        self.extra
            .get(usize::from(index).checked_sub(VANILLA.len())?)
    }

    /// The texture a mod's type draws on `villager` or `zombie_villager` (`baby`: a baby's), if
    /// `index` is a mod's. `entity/<villager|zombie_villager>/type/<name>` of the type's own
    /// namespace; a baby without a sheet of its own wears vanilla's plains one.
    pub fn texture(&self, index: u8, baby: bool, zombie: bool) -> Option<String> {
        let t = self.extra(index)?;
        let (ns, name) = t.id.split_once(':')?;
        let folder = if zombie {
            "zombie_villager"
        } else {
            "villager"
        };
        let own = if baby {
            if zombie {
                &t.zombie_baby_texture
            } else {
                &t.baby_texture
            }
            .clone()
        } else {
            Some(format!("{ns}:entity/{folder}/type/{name}"))
        };
        Some(own.unwrap_or_else(|| format!("entity/{folder}/baby/plains")))
    }

    /// The type `VillagerType.byBiome` gives a biome among the mods' (`tag` answers whether the
    /// biome is in a `#tag`), if one maps it; the last in id order wins a biome two list.
    pub fn by_biome(&self, biome: &str, tag: impl Fn(&str) -> bool) -> Option<u8> {
        let biome = biome.strip_prefix("minecraft:").unwrap_or(biome);
        self.extra
            .iter()
            .enumerate()
            .rev()
            .find(|(_, t)| {
                t.biomes.iter().any(|b| match b.strip_prefix('#') {
                    Some(name) => tag(name),
                    None => b.strip_prefix("minecraft:").unwrap_or(b) == biome,
                })
            })
            .map(|(i, _)| (i + VANILLA.len()) as u8)
    }

    /// Every type's id in index order.
    pub fn ids(&self) -> Vec<String> {
        (0..self.count()).map(|i| self.id(i as u8)).collect()
    }
}

/// How many types there are.
pub fn count() -> usize {
    types().count()
}

/// The type's id, `minecraft:plains` or `<ns>:<name>`; an index nobody has is plains.
pub fn id(index: u8) -> String {
    types().id(index)
}

/// The index of a type by its id (vanilla's bare or with `minecraft:`).
pub fn position(id: &str) -> Option<u8> {
    types().position(id)
}

/// The index `VillagerData.type` of a save names; an id no loaded type has leaves `None`.

/// The texture of a mod's type, if `index` is one (see [`Types::texture`]).
pub fn texture(index: u8, baby: bool, zombie: bool) -> Option<String> {
    types().texture(index, baby, zombie)
}

/// The mods' type `VillagerType.byBiome` gives the biome (see [`Types::by_biome`]).
pub fn by_biome(biome: &str, tag: impl Fn(&str) -> bool) -> Option<u8> {
    types().by_biome(biome, tag)
}

/// Every type's id in index order.
pub fn ids() -> Vec<String> {
    types().ids()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ty(id: &str, biomes: &[&str]) -> Type {
        Type {
            id: id.into(),
            biomes: biomes.iter().map(|b| (*b).to_owned()).collect(),
            baby_texture: None,
            zombie_baby_texture: None,
        }
    }

    #[test]
    fn mod_types_follow_vanillas_in_id_order_and_keep_their_ids() {
        let t = Types::new(vec![
            ty("zed:b", &[]),
            ty("meadow:meadow", &[]),
            ty("zed:b", &[]),
        ]);
        assert_eq!(t.count(), 9, "the duplicate is dropped");
        assert_eq!(t.position("meadow:meadow"), Some(7));
        assert_eq!(t.position("zed:b"), Some(8));
        assert_eq!(t.position("zed:none"), None);
        // Vanilla's, bare or prefixed.
        assert_eq!(
            (t.position("plains"), t.position("minecraft:taiga")),
            (Some(0), Some(6))
        );
        // Ids come back with their namespace, so a save is the same whatever the mod order.
        assert_eq!(t.id(0), "minecraft:plains");
        assert_eq!(t.id(6), "minecraft:taiga");
        assert_eq!(t.id(7), "meadow:meadow");
        assert_eq!(t.id(8), "zed:b");
        assert_eq!(t.id(9), "minecraft:plains", "an index nobody has is plains");
        assert_eq!(t.id(255), "minecraft:plains");
        assert_eq!(t.ids().len(), 9);
        // Without a mod there are vanilla's seven only.
        let none = Types::default();
        assert_eq!(
            (none.count(), none.position("meadow:meadow"), none.id(7)),
            (7, None, "minecraft:plains".into())
        );
    }

    #[test]
    fn mod_types_draw_their_own_textures_and_babies_the_plains_sheet() {
        let mut meadow = ty("meadow:meadow", &[]);
        let t = Types::new(vec![meadow.clone()]);
        assert_eq!(
            t.texture(7, false, false).as_deref(),
            Some("meadow:entity/villager/type/meadow")
        );
        assert_eq!(
            t.texture(7, false, true).as_deref(),
            Some("meadow:entity/zombie_villager/type/meadow")
        );
        // The baby models have their own layout: vanilla's plains sheet until the mod gives one.
        assert_eq!(
            t.texture(7, true, false).as_deref(),
            Some("entity/villager/baby/plains")
        );
        assert_eq!(
            t.texture(7, true, true).as_deref(),
            Some("entity/zombie_villager/baby/plains")
        );
        meadow.baby_texture = Some("meadow:entity/villager/baby/meadow".into());
        let t = Types::new(vec![meadow]);
        assert_eq!(
            t.texture(7, true, false).as_deref(),
            Some("meadow:entity/villager/baby/meadow")
        );
        // Vanilla's types are drawn by the renderer's own tables.
        assert_eq!(t.texture(0, false, false), None);
        assert_eq!(t.texture(8, false, false), None);
    }

    #[test]
    fn biomes_map_by_id_and_by_tag_and_the_last_type_wins() {
        let t = Types::new(vec![
            ty("a:one", &["meadow:meadow", "minecraft:plains"]),
            ty("b:two", &["#b:cold"]),
        ]);
        let in_tag = |tag: &str| tag == "b:cold";
        assert_eq!(t.by_biome("meadow:meadow", |_| false), Some(7));
        // `minecraft:` may be left out, either side.
        assert_eq!(t.by_biome("plains", |_| false), Some(7));
        assert_eq!(t.by_biome("minecraft:plains", |_| false), Some(7));
        assert_eq!(t.by_biome("minecraft:desert", |_| false), None);
        // A tag the biome is in; the later type (b:two) wins a biome two list.
        assert_eq!(t.by_biome("minecraft:desert", in_tag), Some(8));
        assert_eq!(t.by_biome("minecraft:plains", in_tag), Some(8));
    }

    #[test]
    fn a_type_file_lists_biomes_and_baby_sheets() {
        let t = parse(
            "meadow:meadow",
            r##"{"biomes":["meadow:meadow","#meadow:villagers"],"baby_texture":"meadow:entity/villager/baby/meadow"}"##,
        )
        .unwrap();
        assert_eq!(t.biomes, ["meadow:meadow", "#meadow:villagers"]);
        assert_eq!(
            t.baby_texture.as_deref(),
            Some("meadow:entity/villager/baby/meadow")
        );
        assert_eq!(t.zombie_baby_texture, None);
        // A single biome, or none at all (a type only an egg or a command gives).
        assert_eq!(
            parse("a:b", r#"{"biomes":"a:biome"}"#).unwrap().biomes,
            ["a:biome"]
        );
        assert!(parse("a:b", "{}").unwrap().biomes.is_empty());
        assert!(parse("a:b", r#"{"biomes":3}"#).is_err());
        assert!(parse("a:b", r#"{"biomes":[3]}"#).is_err());
        assert!(parse("nonamespace", "{}").is_err());
        assert!(parse("a:b", "not json").is_err());
    }
}
