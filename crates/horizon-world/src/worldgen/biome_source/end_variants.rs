//! End biome variants: biomes a content mod lists (`data/<ns>/end_biome/<name>.json`,
//! `{"biome": "ns:id", "zone": "highlands", "weight": 4.0}`) that stand in for one of the End's
//! four outer zones in some places, as Fabric's `TheEndBiomes.addHighlandsBiome(biome, weight)`
//! does. The zone itself (erosion at the chunk centre) is unchanged; inside a zone the world is
//! cut into jittered cells (about 8 chunks), and each cell takes the zone's own biome (weight 1)
//! or one of the variants, drawn from the world seed and the cell, so a cell is one biome.
use std::sync::RwLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndZone {
    Highlands,
    Midlands,
    Islands,
    Barrens,
}
impl EndZone {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "highlands" => Self::Highlands,
            "midlands" => Self::Midlands,
            "small_islands" | "islands" => Self::Islands,
            "barrens" => Self::Barrens,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug)]
pub struct EndVariantOf<T> {
    pub zone: EndZone,
    pub biome: T,
    pub weight: f64,
}
pub type EndVariant = EndVariantOf<String>;

/// Parse one `end_biome` file: `biome` (an id), `zone` and `weight` (> 0, default 1).
pub fn parse(text: &str) -> Result<EndVariant, String> {
    let v: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let biome = v["biome"].as_str().ok_or("no biome")?.to_owned();
    if !biome.contains(':') || biome.starts_with("minecraft:") {
        return Err(format!("biome {biome:?} must be a mod's namespaced id"));
    }
    let zone = v["zone"]
        .as_str()
        .and_then(EndZone::parse)
        .ok_or("zone must be highlands, midlands, small_islands or barrens")?;
    let weight = v.get("weight").map_or(Some(1.0), serde_json::Value::as_f64).ok_or("weight is not a number")?;
    if !(weight.is_finite() && weight > 0.0) {
        return Err("weight must be above 0".into());
    }
    Ok(EndVariantOf { zone, biome, weight })
}

static INSTALLED: RwLock<Vec<EndVariant>> = RwLock::new(Vec::new());

/// Replace the installed variants (the mods' files, in a fixed order).
pub fn install(mut variants: Vec<EndVariant>) {
    variants.sort_by(|a, b| a.biome.cmp(&b.biome));
    *INSTALLED.write().unwrap_or_else(|e| e.into_inner()) = variants;
}

pub fn installed() -> Vec<EndVariant> {
    INSTALLED.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Cell edge in chunks.
const CELL: i32 = 8;

fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}
fn hash(seed: i64, x: i32, z: i32, salt: u64) -> u64 {
    mix((seed as u64) ^ mix((x as u32 as u64) << 32 | z as u32 as u64) ^ salt.wrapping_mul(0x9e37_79b9_7f4a_7c15))
}

/// The biome of chunk (`chunk_x`, `chunk_z`) of `zone`: `base` or one of the zone's variants.
pub fn pick<'a, T>(
    variants: &'a [EndVariantOf<T>],
    seed: i64,
    zone: EndZone,
    base: &'a T,
    chunk_x: i32,
    chunk_z: i32,
) -> &'a T {
    let total: f64 = variants.iter().filter(|v| v.zone == zone).map(|v| v.weight).sum();
    if total <= 0.0 {
        return base;
    }
    // The nearest of the jittered cell points around the chunk's centre.
    let (cx, cz) = (chunk_x.div_euclid(CELL), chunk_z.div_euclid(CELL));
    let size = i64::from(CELL) * 16;
    let (px, pz) = (i64::from(chunk_x) * 16 + 8, i64::from(chunk_z) * 16 + 8);
    let mut best: Option<(i64, i32, i32)> = None;
    for dx in -1..=1 {
        for dz in -1..=1 {
            let (gx, gz) = (cx + dx, cz + dz);
            let h = hash(seed, gx, gz, 1);
            let jx = i64::from(gx) * size + (h & 0xffff) as i64 * size / 0x1_0000;
            let jz = i64::from(gz) * size + ((h >> 16) & 0xffff) as i64 * size / 0x1_0000;
            let d = (jx - px) * (jx - px) + (jz - pz) * (jz - pz);
            if best.is_none_or(|(b, _, _)| d < b) {
                best = Some((d, gx, gz));
            }
        }
    }
    let (_, gx, gz) = best.unwrap_or((0, cx, cz));
    // The zone's own biome weighs 1, as vanilla's highlands do in Fabric's picker.
    let r = (hash(seed, gx, gz, 2) >> 11) as f64 / (1u64 << 53) as f64 * (total + 1.0);
    if r < 1.0 {
        return base;
    }
    let mut acc = 1.0;
    for v in variants.iter().filter(|v| v.zone == zone) {
        acc += v.weight;
        if r < acc {
            return &v.biome;
        }
    }
    base
}

#[cfg(test)]
mod tests {
    use super::*;

    fn variants() -> Vec<EndVariantOf<&'static str>> {
        vec![
            EndVariantOf { zone: EndZone::Highlands, biome: "m:abyss", weight: 4.0 },
            EndVariantOf { zone: EndZone::Highlands, biome: "m:wastes", weight: 3.0 },
        ]
    }

    #[test]
    fn the_variants_split_a_zone_by_weight_and_leave_other_zones_alone() {
        let v = variants();
        let base = "minecraft:end_highlands";
        let mut n = std::collections::BTreeMap::new();
        for x in -100..100 {
            for z in -100..100 {
                *n.entry(*pick(&v, 7, EndZone::Highlands, &base, x, z)).or_insert(0) += 1;
            }
        }
        let t = 40000.0;
        let share = |k: &str| f64::from(*n.get(k).unwrap_or(&0)) / t;
        assert!((share("m:abyss") - 0.5).abs() < 0.12, "{n:?}");
        assert!((share("m:wastes") - 0.375).abs() < 0.12, "{n:?}");
        assert!(share("minecraft:end_highlands") > 0.02, "{n:?}");
        assert_eq!(pick(&v, 7, EndZone::Midlands, &"minecraft:end_midlands", 5, 9), &"minecraft:end_midlands");
    }

    #[test]
    fn a_cell_is_one_biome_and_the_seed_moves_it() {
        let v = variants();
        let base = "b";
        // Within one chunk row, a run of equal biomes is much longer than one chunk.
        let row: Vec<_> = (0..64).map(|x| *pick(&v, 11, EndZone::Highlands, &base, x, 0)).collect();
        let changes = row.windows(2).filter(|w| w[0] != w[1]).count();
        assert!(changes < 20, "{row:?}");
        let other: Vec<_> = (0..64).map(|x| *pick(&v, 12, EndZone::Highlands, &base, x, 0)).collect();
        assert_ne!(row, other);
        assert_eq!(row, (0..64).map(|x| *pick(&v, 11, EndZone::Highlands, &base, x, 0)).collect::<Vec<_>>());
    }

    #[test]
    fn files_parse_and_a_vanilla_biome_is_refused() {
        let e = parse(r#"{"biome":"m:abyss","zone":"highlands","weight":4}"#).unwrap();
        assert_eq!((e.zone, e.weight), (EndZone::Highlands, 4.0));
        assert!(parse(r#"{"biome":"minecraft:plains","zone":"highlands"}"#).is_err());
        assert!(parse(r#"{"biome":"m:x","zone":"sky"}"#).is_err());
        assert!(parse(r#"{"biome":"m:x","zone":"barrens","weight":0}"#).is_err());
    }
}
