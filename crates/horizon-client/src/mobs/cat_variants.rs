//! Cat variants a content mod adds (`data/<ns>/cat_variant/<name>.json`, vanilla's format).
//!
//! Vanilla's eleven (tabby to all_black, `tame::CAT_VARIANTS`) keep indexes 0 to 10. A mod's
//! variants follow in the order of their ids, as indexes 11 and up. The save and the item
//! component name a mod's variant by its id (`copycats:copy_cat`), as vanilla's registry does.
//!
//! A variant file:
//! `{ "asset_id": "ns:entity/cat/x", "baby_asset_id": "ns:entity/cat/x_baby",
//!    "spawn_conditions": [{ "priority": 0, "condition": { "type": "minecraft:moon_brightness",
//!                                                           "range": { "min": 0.9 } } }] }`
//! - `asset_id` / `baby_asset_id`: the texture ids the atlas holds (the mod lists them in
//!   `assets/<ns>/atlases/cat_variants.json`); a `textures/` prefix and `.png` suffix are
//!   accepted and dropped; the baby one defaults to `asset_id`.
//! - `spawn_conditions`: vanilla's `SpawnPrioritySelectors`, read by the same code as the
//!   vanilla variants' (`finalize::VariantRegistry`): biome, structure and moon brightness.
use std::sync::RwLock;

/// How many variants vanilla has.
pub const VANILLA: usize = 11;

#[derive(Clone, Debug, PartialEq)]
pub struct Variant {
    /// `<ns>:<name>`, kept for the life of the process (it is a `&'static str` in the saves).
    pub id: &'static str,
    pub texture: String,
    pub baby_texture: String,
    pub spawn_conditions: serde_json::Value,
}

static EXTRA: RwLock<Vec<Variant>> = RwLock::new(Vec::new());

/// Replaces the mods' variants, sorted by id (the order fixes the indexes).
pub fn set(mut variants: Vec<Variant>) {
    variants.sort_by(|a, b| a.id.cmp(b.id));
    variants.dedup_by(|a, b| a.id == b.id);
    // A u8 holds the index.
    variants.truncate(240);
    log::info!("Horizon: {} cat variant(s) from mods", variants.len());
    *EXTRA.write().unwrap_or_else(|e| e.into_inner()) = variants;
}

fn extra() -> std::sync::RwLockReadGuard<'static, Vec<Variant>> {
    EXTRA.read().unwrap_or_else(|e| e.into_inner())
}

fn texture_id(raw: &str) -> String {
    let id = raw.trim_start_matches("minecraft:");
    let (ns, path) = id.split_once(':').map_or((None, id), |(n, p)| (Some(n), p));
    let path = path.trim_start_matches("textures/");
    let path = path.strip_suffix(".png").unwrap_or(path);
    match ns {
        Some(ns) => format!("{ns}:{path}"),
        None => path.to_owned(),
    }
}

/// Reads one variant file; `id` is its `<ns>:<name>`.
pub fn parse(id: &str, text: &str) -> Result<Variant, String> {
    let doc: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let texture = texture_id(doc["asset_id"].as_str().ok_or("no asset_id")?);
    let baby_texture = doc["baby_asset_id"]
        .as_str()
        .map_or_else(|| texture.clone(), texture_id);
    Ok(Variant {
        id: Box::leak(id.to_owned().into_boxed_str()),
        texture,
        baby_texture,
        spawn_conditions: doc["spawn_conditions"].clone(),
    })
}

/// A copy of the mods' variants, in index order.
pub fn all() -> Vec<Variant> {
    extra().clone()
}

/// The index of the mod's variant called `name` (11 and up).
pub fn position(name: &str) -> Option<u8> {
    extra()
        .iter()
        .position(|v| v.id == name)
        .map(|i| (i + VANILLA) as u8)
}

/// The id of the mod's variant at `index`, if it is one.
pub fn name(index: u8) -> Option<&'static str> {
    extra()
        .get(usize::from(index).checked_sub(VANILLA)?)
        .map(|v| v.id)
}

/// The texture id of a mod's variant, if `index` is one.
pub fn texture(index: u8, baby: bool) -> Option<String> {
    let extra = extra();
    let v = extra.get(usize::from(index).checked_sub(VANILLA)?)?;
    Some(if baby { &v.baby_texture } else { &v.texture }.clone())
}

/// The registry id of the cat variant at `index` (`minecraft:black`, `copycats:copy_cat`):
/// None when no variant has it.
pub fn id_of(index: u8) -> Option<String> {
    match super::tame::CAT_VARIANTS.get(usize::from(index)) {
        Some(v) => Some(format!("minecraft:{v}")),
        None => name(index).map(str::to_owned),
    }
}

/// The index of the cat variant with registry id `id` (`black` is read as `minecraft:black`):
/// None for an id nobody provides.
pub fn index_of(id: &str) -> Option<u8> {
    let id = id.strip_prefix("minecraft:").unwrap_or(id);
    super::tame::CAT_VARIANTS
        .iter()
        .position(|v| *v == id)
        .map(|i| i as u8)
        .or_else(|| position(id))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One test: the registry is global.
    #[test]
    fn mod_cat_variants_follow_vanillas_and_read_vanilla_files() {
        let a = parse(
            "zed:a",
            r#"{"asset_id":"zed:textures/entity/cat/a.png","spawn_conditions":[{"priority":0,"condition":{"type":"minecraft:moon_brightness","range":{"min":0.9}}}]}"#,
        )
        .unwrap();
        assert_eq!(
            (a.texture.as_str(), a.baby_texture.as_str()),
            ("zed:entity/cat/a", "zed:entity/cat/a")
        );
        assert!(a.spawn_conditions.is_array());
        let b = parse(
            "zed:b",
            r#"{"asset_id":"minecraft:entity/cat/b","baby_asset_id":"zed:entity/cat/b_baby"}"#,
        )
        .unwrap();
        assert_eq!(
            (b.texture.as_str(), b.baby_texture.as_str()),
            ("entity/cat/b", "zed:entity/cat/b_baby")
        );
        assert!(parse("zed:c", r#"{}"#).is_err());
        set(vec![b, a.clone(), a]);
        assert_eq!(
            (position("zed:a"), position("zed:b"), position("zed:c")),
            (Some(11), Some(12), None)
        );
        assert_eq!(
            (name(11), name(12), name(13), name(3)),
            (Some("zed:a"), Some("zed:b"), None, None)
        );
        assert_eq!(texture(12, true).as_deref(), Some("zed:entity/cat/b_baby"));
        assert_eq!(texture(5, false), None);
        assert_eq!(
            (id_of(1).as_deref(), id_of(11).as_deref(), id_of(13)),
            (Some("minecraft:black"), Some("zed:a"), None)
        );
        assert_eq!(
            (index_of("black"), index_of("minecraft:black"), index_of("zed:b")),
            (Some(1), Some(1), Some(12))
        );
        assert_eq!((index_of("zed:c"), index_of("minecraft:zed")), (None, None));
        set(Vec::new());
        assert_eq!(position("zed:a"), None);
        assert_eq!(index_of("zed:a"), None);
    }
}
