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
//! - `breed_weight`: the weight of this variant in a bred baby's rare draw, 0 (default) never.
//!   Vanilla's `getBreedOffspring` makes one `nextInt(1200) == 0` draw; a hit picks evenly from the
//!   variants that are not natural (`getRareSpawnVariant`): blue (weight 1) and the mods' with
//!   their `breed_weight`. A variant with weight 1 is 1 in 1200 times (1 + all weights) overall.
//! - `ambient_sound` + `ambient_sound_chance`: one ambient call in N (default 0: never) plays this
//!   sound instead of the axolotl's own (a glow squid's, for More Axolotl Variants' glowxolotl).
//!   The draw comes first and also covers a playing-dead axolotl, as a mixin on
//!   `getAmbientSound` does.
//! - `particle` with `particle_hits` out of `particle_draws` (default 1 of 32): each client tick
//!   draws `0..particle_draws` and a hit adds one `particle` at a random spot of the body's width
//!   times `particle_spread` (default 0.6, an adult) or `particle_baby_spread` (default 0.3),
//!   at a random height of its body (`getRandomBodyY`), with no velocity.
use std::sync::RwLock;

pub const VANILLA: [&str; 5] = ["lucy", "wild", "gold", "cyan", "blue"];
/// The variants `finalizeSpawn` draws from without a mod: lucy, wild, gold, cyan.
pub const COMMON: i32 = 4;
/// The denominator of the rare draw of a bred baby (`useRareVariant`).
pub const BREED_DENOMINATOR: i32 = 1200;

#[derive(Clone, Debug, PartialEq)]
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
    /// `ambient_sound` of the file, trimmed of `minecraft:`.
    pub ambient_sound: Option<&'static str>,
    /// `ambient_sound_chance`: the sound is one ambient call in this many (0: never).
    pub ambient_sound_chance: u32,
    pub particle: Option<ParticleRule>,
}

/// A variant's own particle, drawn on a client every tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParticleRule {
    pub kind: &'static str,
    /// A tick draws `0..draws`; a draw below `hits` adds one particle.
    pub hits: u32,
    pub draws: u32,
    pub spread: f64,
    pub baby_spread: f64,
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
    let bare = |key: &str| {
        doc[key]
            .as_str()
            .map(|s| super::entity_sounds::intern_full_id(s.trim_start_matches("minecraft:")))
    };
    let ambient_sound = bare("ambient_sound");
    let ambient_sound_chance = if ambient_sound.is_some() { weight("ambient_sound_chance") } else { 0 };
    let draws = doc["particle_draws"].as_u64().unwrap_or(32).clamp(1, 100_000) as u32;
    let spread = |key: &str, default: f64| doc[key].as_f64().filter(|s| s.is_finite()).unwrap_or(default).clamp(0.0, 16.0);
    let particle = bare("particle").map(|kind| ParticleRule {
        kind,
        hits: (doc["particle_hits"].as_u64().unwrap_or(1).min(100_000) as u32).min(draws),
        draws,
        spread: spread("particle_spread", 0.6),
        baby_spread: spread("particle_baby_spread", 0.3),
    });
    Ok(Variant {
        id: id.to_owned(),
        texture,
        baby_texture,
        glow_baby_texture: doc["glow_baby_texture"].as_str().or(doc["glow_texture"].as_str()).map(|t| t.trim_start_matches("minecraft:").to_owned()),
        glow_texture: doc["glow_texture"].as_str().map(|t| t.trim_start_matches("minecraft:").to_owned()),
        rainbow_name: doc["rainbow_name"].as_str().map(str::to_owned),
        spawn_weight: weight("spawn_weight"),
        breed_weight: weight("breed_weight"),
        ambient_sound,
        ambient_sound_chance,
        particle,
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

/// The sound a mod's variant plays on one ambient call in `chance` (see `ambient_sound`).
pub fn ambient_sound(index: u8) -> Option<(&'static str, u32)> {
    let extra = extra();
    let v = extra.get(usize::from(index).checked_sub(VANILLA.len())?)?;
    Some((v.ambient_sound?, v.ambient_sound_chance)).filter(|(_, chance)| *chance > 0)
}

/// The client particle a mod's variant draws every tick, if it has one.
pub fn particle(index: u8) -> Option<ParticleRule> {
    let extra = extra();
    extra.get(usize::from(index).checked_sub(VANILLA.len())?)?.particle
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

/// The bound of the draw that follows a bred baby's rare hit: blue (weight 1) plus the mods'
/// `breed_weight`s. Without a mod's variant it is 1, the draw vanilla makes among its one blue.
pub fn rare_bound() -> i32 {
    1 + extra().iter().map(|v| v.breed_weight as i32).sum::<i32>()
}

/// The variant a draw of `0..rare_bound()` stands for: blue first, then the mods' by weight.
pub fn rare_pick(draw: i32) -> u8 {
    let mut left = draw - 1;
    if left < 0 {
        return 4;
    }
    for (i, v) in extra().iter().enumerate() {
        if left < v.breed_weight as i32 {
            return (i + VANILLA.len()) as u8;
        }
        left -= v.breed_weight as i32;
    }
    4
}

/// The index a saved `Variant` string stands for (`mavm:green`, `minecraft:gold`): a mod's
/// 1.20.1 world stores the id, not the int. An unknown name is lucy, as an unknown int is.
pub fn from_name(name: &str) -> u8 {
    position(name.trim()).unwrap_or(0)
}

/// Tests that replace the global registry take this one at a time.
#[cfg(test)]
pub(crate) static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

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
            ambient_sound: None,
            ambient_sound_chance: 0,
            particle: None,
        }
    }

    /// One test: the registry is global.
    #[test]
    fn mod_variants_get_indexes_after_vanillas_and_weights() {
        let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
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
        // Neither of these has a sound or a particle.
        assert_eq!((ambient_sound(5), particle(5), ambient_sound(2), particle(2)), (None, None, None, None));
        // Spawn: 4 common draws, then a's 3.
        assert_eq!(spawn_bound(), 7);
        assert_eq!((0..7).map(spawn_pick).collect::<Vec<_>>(), [0, 1, 2, 3, 5, 5, 5]);
        // Breeding: the rare draw is blue (1) then a's 5: 1 + 5 = 6 outcomes, each of weight 1 for blue.
        assert_eq!(rare_bound(), 6);
        assert_eq!((0..6).map(rare_pick).collect::<Vec<_>>(), [4, 5, 5, 5, 5, 5]);
        // A saved Variant string (the original mod's world): by name, vanilla's with or without a namespace.
        assert_eq!((from_name("zed:a"), from_name("minecraft:gold"), from_name("zed:b"), from_name("zed:none"), from_name("blue")), (5, 2, 6, 0, 4));
        // A glowing one: the sound one call in 4, the particle 2 draws of 32.
        let glow = parse(
            "zed:g",
            r#"{"texture":"zed:t","ambient_sound":"minecraft:entity.glow_squid.ambient","ambient_sound_chance":4,"particle":"minecraft:glow","particle_hits":2}"#,
        )
        .unwrap();
        set(vec![glow]);
        assert_eq!(ambient_sound(5), Some(("entity.glow_squid.ambient", 4)));
        let rule = particle(5).unwrap();
        assert_eq!((rule.kind, rule.hits, rule.draws, rule.spread, rule.baby_spread), ("glow", 2, 32, 0.6, 0.3));
        set(Vec::new());
        assert_eq!((count(), spawn_bound(), rare_bound(), rare_pick(0)), (5, 4, 1, 4));
        assert_eq!((ambient_sound(5), particle(5)), (None, None));
        assert_eq!(from_nbt(5), 0);
    }

    /// More Axolotl Variants' glowxolotl: `getAmbientSound` gives the glow squid's sound one call in
    /// four (`floor(random * 4) == 2`), and `baseTick` adds a `glow` particle when `floor(random * 32)`
    /// is 2 or 4, at `getRandomX/Z(0.6)` of an adult and `0.3` of a baby, at a random height of the body.
    #[test]
    fn a_glow_variant_makes_its_sound_and_particle_as_the_original() {
        use crate::mobs::{Mob, MobEvent, Species, ambient, entity_sounds};
        use horizon_core::{geometry::Vec3, random::LegacyRandom};
        let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let glow = parse(
            "zed:g",
            r#"{"texture":"t","ambient_sound":"minecraft:entity.glow_squid.ambient","ambient_sound_chance":4,"particle":"glow","particle_hits":2}"#,
        )
        .unwrap();
        set(vec![glow]);
        let mut kind = crate::mobs::sensor_scan_tests::kind();
        let k = std::sync::Arc::make_mut(&mut kind);
        k.id = "minecraft:axolotl".into();
        k.species = Species::Axolotl;
        let mut m = Mob::new(1, kind, Vec3::new(10.0, 60.0, 20.0), 0.0);
        let at_index = |m: &mut Mob, v: u8| m.extra.variant = v;
        // Sound: 4000 calls, about a quarter of them the glow squid's; lucy never.
        let mut rolls = |m: &mut Mob| {
            (0..4000)
                .filter(|_| {
                    let mut events = Vec::new();
                    m.silent = false;
                    let before = events.len();
                    entity_sounds::ambient_variant_for_test(m, &mut events);
                    events.len() > before
                })
                .count()
        };
        at_index(&mut m, 0);
        assert_eq!(rolls(&mut m), 0);
        at_index(&mut m, 5);
        let played = rolls(&mut m);
        assert!((850..1150).contains(&played), "{played}");
        // Particles: 2 draws of 32, over a tick count, only for the variant that has them.
        let mut random = LegacyRandom::new(7);
        let mut count = |m: &Mob| {
            let mut out = Vec::new();
            for _ in 0..32_000 {
                ambient::client_particles(m, &mut random, &mut out);
            }
            out
        };
        at_index(&mut m, 0);
        assert!(count(&m).is_empty());
        at_index(&mut m, 5);
        let adult = count(&m);
        assert!((1800..2200).contains(&adult.len()), "{}", adult.len());
        let reach = |events: &[MobEvent], half: f64, high: f64| {
            events.iter().all(|e| match e {
                MobEvent::ParticleAt { kind, at, velocity } => {
                    *kind == "glow"
                        && *velocity == [0.0; 3]
                        && (60.0..=60.0 + high).contains(&at[1])
                        && (at[0] - 10.0).abs() <= half
                        && (at[2] - 20.0).abs() <= half
                }
                _ => false,
            })
        };
        let width = f64::from(m.width());
        let height = f64::from(m.height());
        assert!(reach(&adult, width * 0.6, height));
        // The spread is used: some land beyond the baby's.
        assert!(!reach(&adult, width * 0.3, height));
        // getRandomBodyY: along the whole body, not at the feet (original: y + height * random).
        let ys: Vec<f64> = adult.iter().map(|e| match e { MobEvent::ParticleAt { at, .. } => at[1] - 60.0, _ => unreachable!() }).collect();
        assert!(ys.iter().any(|y| *y < height * 0.1) && ys.iter().any(|y| *y > height * 0.9), "{ys:?}");
        assert!(ys.iter().filter(|y| **y > height * 0.5).count() > ys.len() / 3);
        m.extra.age = -24000;
        assert!(m.is_baby());
        let baby = count(&m);
        let (width, height) = (f64::from(m.width()), f64::from(m.height()));
        assert!(reach(&baby, width * 0.3, height));
        set(Vec::new());
    }

    #[test]
    fn a_variant_file_reads_its_textures_and_weights() {
        let v = parse("zed:a", r#"{"texture":"zed:entity/a","spawn_weight":2}"#).unwrap();
        assert_eq!((v.baby_texture.as_str(), v.spawn_weight, v.breed_weight), ("zed:entity/a", 2, 0));
        assert!(parse("zed:a", r#"{"spawn_weight":2}"#).is_err());
        let g = parse("zed:g", r#"{"texture":"zed:entity/g","glow_texture":"zed:entity/g_gl","rainbow_name":"party"}"#).unwrap();
        assert_eq!((g.glow_texture.as_deref(), g.rainbow_name.as_deref()), (Some("zed:entity/g_gl"), Some("party")));
        // A sound with no chance never plays; a particle's draws and hits are bounded.
        let s = parse("zed:s", r#"{"texture":"t","ambient_sound":"zed:boop"}"#).unwrap();
        assert_eq!((s.ambient_sound, s.ambient_sound_chance, s.particle), (Some("zed:boop"), 0, None));
        let p = parse("zed:p", r#"{"texture":"t","particle":"glow","particle_hits":99,"particle_draws":8,"particle_spread":0.2,"particle_baby_spread":-1}"#)
            .unwrap()
            .particle
            .unwrap();
        assert_eq!((p.hits, p.draws, p.spread, p.baby_spread), (8, 8, 0.2, 0.0));
    }
}
