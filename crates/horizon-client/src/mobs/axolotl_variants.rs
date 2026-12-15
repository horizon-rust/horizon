//! Axolotl variants a content mod adds (`data/<ns>/axolotl_variant/<name>.json`).
//!
//! Vanilla's five (lucy, wild, gold, cyan, blue) keep indexes 0 to 4. A mod's variants follow in
//! the order of their ids, as indexes 5 and up, and are saved the way vanilla's are: the `Variant`
//! int of the entity (`Axolotl.Variant.getId`). A save whose index no loaded variant has reads as
//! lucy (vanilla's own fallback for an unknown id).
//!
//! A variant file:
//! `{ "texture": "ns:entity/axolotl/x", "baby_texture": "ns:entity/axolotl/x_baby",
//!    "spawn_weight": 4, "breed_weight": 0 }`
//! - `texture` / `baby_texture`: the texture ids the atlas holds (see the mod's
//!   `assets/<ns>/atlases/axolotl_variants.json`); the baby one defaults to `texture`.
//! - `spawn_weight`: weight against the four common vanilla variants (1 each) of a natural or
//!   `/summon`ed axolotl's `finalizeSpawn`; 0 (default) never spawns on its own.
//! - `breed_weight`: the chance, in 1200, that a bred baby is this variant (vanilla's blue is 1
//!   in 1200 and is not changed); 0 (default) never.
use std::sync::RwLock;

pub const VANILLA: [&str; 5] = ["lucy", "wild", "gold", "cyan", "blue"];
/// The variants `finalizeSpawn` draws from without a mod: lucy, wild, gold, cyan.
pub const COMMON: i32 = 4;
/// The denominator of vanilla's rare blue and of `breed_weight`.
pub const BREED_DENOMINATOR: i32 = 1200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Variant {
    pub id: String,
    pub texture: String,
    pub baby_texture: String,
    /// An emissive (full bright) second layer drawn over the body, `glow_texture` of the file.
    pub glow_texture: Option<String>,
    /// The emissive layer of a baby (its own UV layout); defaults to `glow_texture`.
    pub glow_baby_texture: Option<String>,
    /// A custom name that makes the body tinted by the rainbow (a `jeb_` sheep's colours), `rainbow_name` of the file.
    pub rainbow_name: Option<String>,
    pub spawn_weight: u32,
    pub breed_weight: u32,
}

static EXTRA: RwLock<Vec<Variant>> = RwLock::new(Vec::new());

/// Replaces the mods' variants, sorted by id (the order fixes the saved indexes).
pub fn set(mut variants: Vec<Variant>) {
    variants.sort_by(|a, b| a.id.cmp(&b.id));
    variants.dedup_by(|a, b| a.id == b.id);
    // A u8 holds the index.
    variants.truncate(250);
    log::info!("Horizon: {} axolotl variant(s) from mods", variants.len());
    *EXTRA.write().unwrap_or_else(|e| e.into_inner()) = variants;
}

fn extra() -> std::sync::RwLockReadGuard<'static, Vec<Variant>> {
    EXTRA.read().unwrap_or_else(|e| e.into_inner())
}

/// Reads one variant file; `id` is its `<ns>:<name>`.
pub fn parse(id: &str, text: &str) -> Result<Variant, String> {
    let doc: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let texture = doc["texture"]
        .as_str()
        .ok_or("no texture")?
        .trim_start_matches("minecraft:")
        .to_owned();
    let baby_texture = doc["baby_texture"]
        .as_str()
        .map_or_else(|| texture.clone(), |t| t.trim_start_matches("minecraft:").to_owned());
    let weight = |key: &str| doc[key].as_u64().unwrap_or(0).min(100_000) as u32;
    Ok(Variant {
        id: id.to_owned(),
        texture,
        baby_texture,
        glow_baby_texture: doc["glow_baby_texture"].as_str().or(doc["glow_texture"].as_str()).map(|t| t.trim_start_matches("minecraft:").to_owned()),
        glow_texture: doc["glow_texture"].as_str().map(|t| t.trim_start_matches("minecraft:").to_owned()),
        rainbow_name: doc["rainbow_name"].as_str().map(str::to_owned),
        spawn_weight: weight("spawn_weight"),
        breed_weight: weight("breed_weight").min(BREED_DENOMINATOR as u32),
    })
}

/// How many variants there are.
pub fn count() -> usize {
    VANILLA.len() + extra().len()
}

/// The saved index a `Variant` int stands for (an unknown one is lucy).
pub fn from_nbt(v: i32) -> u8 {
    if v >= 0 && (v as usize) < count() { v as u8 } else { 0 }
}

/// The variant's name: vanilla's bare, a mod's `<ns>:<name>`.
pub fn name(index: u8) -> String {
    let index = usize::from(index);
    VANILLA.get(index).map_or_else(
        || {
            extra()
                .get(index - VANILLA.len())
                .map_or_else(|| VANILLA[0].to_owned(), |v| v.id.clone())
        },
        |n| (*n).to_owned(),
    )
}

/// The index of a variant named like [`name`] gives (vanilla's may carry `minecraft:`).
pub fn position(name: &str) -> Option<u8> {
    let name = name.trim_start_matches("minecraft:");
    VANILLA
        .iter()
        .position(|v| *v == name)
        .or_else(|| {
            extra()
                .iter()
                .position(|v| v.id == name)
                .map(|i| i + VANILLA.len())
        })
        .map(|i| i as u8)
}

/// The texture id of a mod's variant, if `index` is one.
pub fn texture(index: u8, baby: bool) -> Option<String> {
    let extra = extra();
    let v = extra.get(usize::from(index).checked_sub(VANILLA.len())?)?;
    Some(if baby { &v.baby_texture } else { &v.texture }.clone())
}

/// The emissive layer texture of a mod's variant, if it has one.
pub fn glow_texture(index: u8, baby: bool) -> Option<String> {
    let extra = extra();
    let v = extra.get(usize::from(index).checked_sub(VANILLA.len())?)?;
    if baby { &v.glow_baby_texture } else { &v.glow_texture }.clone()
}

/// Whether the variant's body is rainbow tinted for an axolotl with this custom name.
pub fn rainbow(index: u8, custom_name: Option<&str>) -> bool {
    let extra = extra();
    let Some(v) = usize::from(index).checked_sub(VANILLA.len()).and_then(|i| extra.get(i)) else { return false };
    v.rainbow_name.as_deref().is_some_and(|n| Some(n) == custom_name)
}

/// What `finalizeSpawn` draws from: vanilla's four, then the mods' `spawn_weight`s. Without a
/// mod's it is `bound` 4 and index = draw, as vanilla draws.
pub fn spawn_bound() -> i32 {
    COMMON + extra().iter().map(|v| v.spawn_weight as i32).sum::<i32>()
}

/// The variant a draw of `0..spawn_bound()` stands for.
pub fn spawn_pick(draw: i32) -> u8 {
    if draw < COMMON {
        return draw as u8;
    }
    let mut left = draw - COMMON;
    for (i, v) in extra().iter().enumerate() {
        if left < v.spawn_weight as i32 {
            return (i + VANILLA.len()) as u8;
        }
        left -= v.spawn_weight as i32;
    }
    0
}

/// The sum of the mods' `breed_weight`s (0: breeding draws nothing more than vanilla's).
pub fn breed_total() -> i32 {
    extra().iter().map(|v| v.breed_weight as i32).sum::<i32>().min(BREED_DENOMINATOR)
}

/// The variant a draw of `0..BREED_DENOMINATOR` makes the baby, if any.
pub fn breed_pick(draw: i32) -> Option<u8> {
    let mut left = draw;
    for (i, v) in extra().iter().enumerate() {
        if left < v.breed_weight as i32 {
            return Some((i + VANILLA.len()) as u8);
        }
        left -= v.breed_weight as i32;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn variant(id: &str, spawn: u32, breed: u32) -> Variant {
        Variant {
            id: id.into(),
            texture: format!("{id}_tex"),
            baby_texture: format!("{id}_baby"),
            glow_texture: None,
            glow_baby_texture: None,
            rainbow_name: None,
            spawn_weight: spawn,
            breed_weight: breed,
        }
    }

    /// One test: the registry is global.
    #[test]
    fn mod_variants_get_indexes_after_vanillas_and_weights() {
        set(vec![variant("zed:b", 0, 0), variant("zed:a", 3, 5), variant("zed:a", 9, 9)]);
        assert_eq!(count(), 7);
        // Sorted by id: a is 5, b is 6; a duplicate is dropped.
        assert_eq!((position("zed:a"), position("zed:b")), (Some(5), Some(6)));
        assert_eq!(position("minecraft:blue"), Some(4));
        assert_eq!(position("zed:none"), None);
        assert_eq!((name(0), name(5), name(6), name(7)), ("lucy".into(), "zed:a".into(), "zed:b".into(), "lucy".into()));
        assert_eq!((from_nbt(6), from_nbt(7), from_nbt(-1)), (6, 0, 0));
        assert_eq!(texture(5, false).as_deref(), Some("zed:a_tex"));
        assert_eq!(texture(5, true).as_deref(), Some("zed:a_baby"));
        assert_eq!(texture(3, false), None);
        // Spawn: 4 common draws, then a's 3.
        assert_eq!(spawn_bound(), 7);
        assert_eq!((0..7).map(spawn_pick).collect::<Vec<_>>(), [0, 1, 2, 3, 5, 5, 5]);
        // Breeding: a's 5 of 1200.
        assert_eq!(breed_total(), 5);
        assert_eq!((breed_pick(0), breed_pick(4), breed_pick(5)), (Some(5), Some(5), None));
        set(Vec::new());
        assert_eq!((count(), spawn_bound(), breed_total()), (5, 4, 0));
        assert_eq!(from_nbt(5), 0);
    }

    #[test]
    fn a_variant_file_reads_its_textures_and_weights() {
        let v = parse("zed:a", r#"{"texture":"zed:entity/a","spawn_weight":2}"#).unwrap();
        assert_eq!((v.baby_texture.as_str(), v.spawn_weight, v.breed_weight), ("zed:entity/a", 2, 0));
        assert!(parse("zed:a", r#"{"spawn_weight":2}"#).is_err());
        let g = parse("zed:g", r#"{"texture":"zed:entity/g","glow_texture":"zed:entity/g_gl","rainbow_name":"party"}"#).unwrap();
        assert_eq!((g.glow_texture.as_deref(), g.rainbow_name.as_deref()), (Some("zed:entity/g_gl"), Some("party")));
    }
}
