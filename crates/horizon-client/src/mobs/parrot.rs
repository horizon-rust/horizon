//! Parrots: flying (`FlyingMoveControl`, `FlyingPathNavigation`, the wander
//! that heads for trees), flapping and gliding down (`calculateFlapping`),
//! and what `Parrot.aiStep` adds: imitating the mobs around it
//! (`imitateNearbyMobs`, the ambient sound of `getAmbient`) and dancing near
//! a playing jukebox.
use super::{Mob, MobEvent, MobWorld, Species, control::MoveKind, nav::NavKind, path::PathType};
use horizon_core::{
    geometry::Vec3,
    random::{LevelRandom, RandomSource},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Imitated {
    Species(Species),
    EnderDragon,
}
impl Imitated {
    fn entity_id(self) -> &'static str {
        match self {
            Self::Species(species) => super::species::vanilla_id(species),
            Self::EnderDragon => "minecraft:ender_dragon",
        }
    }
}

/// `Parrot.MOB_SOUND_MAP`, in vanilla's insertion order: the ender dragon is
/// in it and the happy ghast is not.
const IMITATIONS: [(Imitated, &str); 42] = [
    (
        Imitated::Species(Species::Blaze),
        "entity.parrot.imitate.blaze",
    ),
    (
        Imitated::Species(Species::Bogged),
        "entity.parrot.imitate.bogged",
    ),
    (
        Imitated::Species(Species::Breeze),
        "entity.parrot.imitate.breeze",
    ),
    (
        Imitated::Species(Species::CamelHusk),
        "entity.parrot.imitate.camel_husk",
    ),
    (
        Imitated::Species(Species::CaveSpider),
        "entity.parrot.imitate.spider",
    ),
    (
        Imitated::Species(Species::Creaking),
        "entity.parrot.imitate.creaking",
    ),
    (
        Imitated::Species(Species::Creeper),
        "entity.parrot.imitate.creeper",
    ),
    (
        Imitated::Species(Species::Drowned),
        "entity.parrot.imitate.drowned",
    ),
    (
        Imitated::Species(Species::ElderGuardian),
        "entity.parrot.imitate.elder_guardian",
    ),
    (Imitated::EnderDragon, "entity.parrot.imitate.ender_dragon"),
    (
        Imitated::Species(Species::Endermite),
        "entity.parrot.imitate.endermite",
    ),
    (
        Imitated::Species(Species::Evoker),
        "entity.parrot.imitate.evoker",
    ),
    (
        Imitated::Species(Species::Frostbite),
        "entity.parrot.imitate.frostbite",
    ),
    (
        Imitated::Species(Species::Ghast),
        "entity.parrot.imitate.ghast",
    ),
    (
        Imitated::Species(Species::Guardian),
        "entity.parrot.imitate.guardian",
    ),
    (
        Imitated::Species(Species::Hoglin),
        "entity.parrot.imitate.hoglin",
    ),
    (
        Imitated::Species(Species::Husk),
        "entity.parrot.imitate.husk",
    ),
    (
        Imitated::Species(Species::Illusioner),
        "entity.parrot.imitate.illusioner",
    ),
    (
        Imitated::Species(Species::MagmaCube),
        "entity.parrot.imitate.magma_cube",
    ),
    (
        Imitated::Species(Species::Parched),
        "entity.parrot.imitate.parched",
    ),
    (
        Imitated::Species(Species::Phantom),
        "entity.parrot.imitate.phantom",
    ),
    (
        Imitated::Species(Species::Piglin),
        "entity.parrot.imitate.piglin",
    ),
    (
        Imitated::Species(Species::PiglinBrute),
        "entity.parrot.imitate.piglin_brute",
    ),
    (
        Imitated::Species(Species::Pillager),
        "entity.parrot.imitate.pillager",
    ),
    (
        Imitated::Species(Species::Ravager),
        "entity.parrot.imitate.ravager",
    ),
    (
        Imitated::Species(Species::Shulker),
        "entity.parrot.imitate.shulker",
    ),
    (
        Imitated::Species(Species::Silverfish),
        "entity.parrot.imitate.silverfish",
    ),
    (
        Imitated::Species(Species::Skeleton),
        "entity.parrot.imitate.skeleton",
    ),
    (
        Imitated::Species(Species::Slime),
        "entity.parrot.imitate.slime",
    ),
    (
        Imitated::Species(Species::Spider),
        "entity.parrot.imitate.spider",
    ),
    (
        Imitated::Species(Species::Stray),
        "entity.parrot.imitate.stray",
    ),
    (Imitated::Species(Species::Vex), "entity.parrot.imitate.vex"),
    (
        Imitated::Species(Species::Vindicator),
        "entity.parrot.imitate.vindicator",
    ),
    (
        Imitated::Species(Species::Warden),
        "entity.parrot.imitate.warden",
    ),
    (
        Imitated::Species(Species::Witch),
        "entity.parrot.imitate.witch",
    ),
    (
        Imitated::Species(Species::Wither),
        "entity.parrot.imitate.wither",
    ),
    (
        Imitated::Species(Species::WitherSkeleton),
        "entity.parrot.imitate.wither_skeleton",
    ),
    (
        Imitated::Species(Species::Zoglin),
        "entity.parrot.imitate.zoglin",
    ),
    (
        Imitated::Species(Species::Zombie),
        "entity.parrot.imitate.zombie",
    ),
    (
        Imitated::Species(Species::ZombieHorse),
        "entity.parrot.imitate.zombie_horse",
    ),
    (
        Imitated::Species(Species::ZombieNautilus),
        "entity.parrot.imitate.zombie_nautilus",
    ),
    (
        Imitated::Species(Species::ZombieVillager),
        "entity.parrot.imitate.zombie_villager",
    ),
];

/// `Parrot.MOB_SOUND_MAP`'s `(entity type id, sound)` entries in vanilla's
/// insertion order, including the separately simulated ender dragon; packs
/// replace or extend it through `neoforge:parrot_imitations`.
pub(crate) fn vanilla_imitations() -> impl Iterator<Item = (&'static str, &'static str)> {
    IMITATIONS
        .iter()
        .map(|(key, sound)| (key.entity_id(), *sound))
}

/// `Parrot.getPitch`.
fn pitch(random: &mut impl RandomSource) -> f32 {
    (random.next_float() - random.next_float()) * 0.2 + 1.0
}

/// The start of `Parrot.aiStep`: a jukebox that is gone or farther than
/// 3.46 blocks stops the dance, and one tick in 400 the parrot imitates a
/// mob nearby.
pub fn ai_step(
    m: &mut Mob,
    w: &MobWorld,
    level_random: &mut LevelRandom,
    events: &mut Vec<MobEvent>,
) {
    if let Some(at) = m.extra.party_jukebox {
        let d = |i: usize, v: f64| f64::from(at[i]) + 0.5 - v;
        let (x, y, z) = (d(0, m.position.x), d(1, m.position.y), d(2, m.position.z));
        let jukebox = &*w.facts.get(w.world.block(at[0], at[1], at[2])).name == "minecraft:jukebox";
        if x * x + y * y + z * z >= 3.46 * 3.46 || !jukebox {
            m.extra.party_jukebox = None;
        }
    }
    if level_random.next_int_bound(400).unwrap_or(1) == 0 {
        imitate_nearby_mobs(m, w, level_random, events);
    }
}

/// `Parrot.imitateNearbyMobs`: half the time, a random imitable non-silent
/// mob within 20 blocks is heard through the parrot's own mouth.
fn imitate_nearby_mobs(
    m: &Mob,
    w: &MobWorld,
    random: &mut LevelRandom,
    events: &mut Vec<MobEvent>,
) {
    if !m.alive() || m.silent || random.next_int_bound(2).unwrap_or(1) != 0 {
        return;
    }
    let area = m.bounds().inflate(Vec3::new(20.0, 20.0, 20.0));
    let maps = w.mob_maps;
    let imitable = |id: &str| maps.parrot_imitation(id).is_some();
    let mut mobs: Vec<_> = w
        .others
        .iter()
        .filter(|s| s.alive && !s.silent && imitable(&s.kind.id) && s.bounds.intersects(area))
        .map(|s| s.kind.id.as_str())
        .collect();
    const DRAGON: &str = "minecraft:ender_dragon";
    if imitable(DRAGON) {
        mobs.extend(
            w.dragons
                .iter()
                .filter(|(_, d)| d.alive && !d.silent && d.bounds.intersects(area))
                .map(|_| DRAGON),
        );
    }
    if mobs.is_empty() {
        return;
    }
    let id = mobs[random.next_int_bound(mobs.len() as i32).unwrap_or(0) as usize];
    if let Some(sound) = maps.parrot_imitation(id).filter(|s| !s.is_empty()) {
        let at = [m.position.x, m.position.y, m.position.z];
        events.push(MobEvent::Sound(sound, at, 0.7, pitch(random)));
    }
}

/// The sound a parrot on a player's shoulder makes (`ServerPlayer.
/// playShoulderEntityAmbientSound` after its one-in-200 draw): the voice of a
/// random imitable non-silent mob in `nearby` (`Parrot.imitateNearbyMobs`,
/// half the time, drawing from `level_random`), else its own ambient sound or
/// a rare imitation (`Parrot.getAmbient`, drawing from `player_random`).
/// Returns the sound, its volume and its pitch; a data map's silent imitation
/// (`""`) returns `None`.
pub fn shoulder_sound(
    maps: &crate::neoforge_mob_maps::NeoForgeMobMaps,
    level_random: &mut impl RandomSource,
    player_random: &mut impl RandomSource,
    player_alive: bool,
    player_silent: bool,
    peaceful: bool,
    nearby: &[(&str, bool)],
) -> Option<(&'static str, f32, f32)> {
    if player_alive && !player_silent && level_random.next_int_bound(2).unwrap_or(1) == 0 {
        let candidates: Vec<_> = nearby
            .iter()
            .filter(|(s, silent)| !*silent && maps.parrot_imitation(s).is_some())
            .collect();
        if !candidates.is_empty() {
            let (species, _) = *candidates[level_random
                .next_int_bound(candidates.len() as i32)
                .unwrap_or(0) as usize];
            let sound = maps.parrot_imitation(species).filter(|s| !s.is_empty())?;
            return Some((sound, 0.7, pitch(level_random)));
        }
    }
    let sound = if !peaceful && player_random.next_int_bound(1000).unwrap_or(1) == 0 {
        random_imitation(maps, player_random)
    } else {
        "entity.parrot.ambient"
    };
    Some((sound, 1.0, pitch(player_random))).filter(|s| !s.0.is_empty())
}

/// `Parrot.getAmbient`: now and then (outside peaceful) the voice of a random
/// imitable mob instead of the parrot's own.
pub fn ambient(m: &mut Mob, w: &MobWorld) -> &'static str {
    if w.difficulty.effective > 0.0 && m.random.next_int_bound(1000).unwrap_or(1) == 0 {
        return random_imitation(w.mob_maps, &mut m.random);
    }
    "entity.parrot.ambient"
}

/// `getAmbient`'s rare draw: a random imitable mob's sound, from vanilla's
/// table or the pack's map (the parrot's own sound when the map is empty).
fn random_imitation(
    maps: &crate::neoforge_mob_maps::NeoForgeMobMaps,
    random: &mut impl RandomSource,
) -> &'static str {
    let sounds = maps.parrot_sounds();
    let len = sounds.map_or(IMITATIONS.len(), <[_]>::len);
    if len == 0 {
        return "entity.parrot.ambient";
    }
    let i = random.next_int_bound(len as i32).unwrap_or(0) as usize;
    match sounds {
        Some(sounds) => sounds[i],
        None => IMITATIONS[i].1,
    }
}

/// `Parrot(EntityType, Level)` with `createNavigation` and `registerGoals`:
/// a `FlyingMoveControl(10, false)` that lets gravity back on when it has
/// nowhere to go, and a `FlyingPathNavigation` that floats and opens no doors.
pub fn register(m: &mut Mob) {
    m.ai.mov.kind = MoveKind::Flying {
        max_turn: 10.0,
        hovers: false,
    };
    m.ai.nav.kind = NavKind::Flying;
    m.ai.nav.can_open_doors = false;
    m.ai.nav.can_float = true;
    m.set_malus(PathType::FireInNeighbor, -1.0);
    m.set_malus(PathType::Fire, -1.0);
    m.set_malus(PathType::Cocoa, -1.0);
    super::tame::register_parrot(m);
}

/// The wings of `Parrot.calculateFlapping`: `flapSpeed` rises in the air and
/// falls on the ground or a shoulder, `flapping` restarts at 1 in the air and
/// decays, and `flap` turns by it. A client runs it for the parrots it only
/// displays.
pub fn flap(m: &mut Mob) {
    let grounded = m.on_ground || m.extra.mount.is_some();
    let a = &mut m.anim;
    a.flap_o = a.flap;
    a.flap_speed_o = a.flap_speed;
    a.flap_speed = (a.flap_speed + if grounded { -1.0 } else { 4.0 } * 0.3).clamp(0.0, 1.0);
    if !m.on_ground && a.flapping < 1.0 {
        a.flapping = 1.0;
    }
    a.flapping *= 0.9;
    a.flap += a.flapping * 2.0;
}

/// `Parrot.calculateFlapping`, after the rest of `aiStep`: the wings, and a
/// parrot falling through the air glides down at 0.6 of the speed.
pub fn calculate_flapping(m: &mut Mob) {
    flap(m);
    if !m.on_ground && m.velocity.y < 0.0 {
        m.velocity.y *= 0.6;
    }
}

/// `Parrot.isFlapping` and `Parrot.onFlap`: a wing beat each half
/// `flapSpeed` flown. The caller emits the movement game event on a flap.
pub fn process_flapping(m: &mut Mob, events: &mut Vec<MobEvent>) -> bool {
    if m.ai.steps.fly_dist > m.ai.steps.next_flap {
        if !m.silent {
            let at = [m.position.x, m.position.y, m.position.z];
            events.push(MobEvent::Sound("entity.parrot.fly", at, 0.15, 1.0));
        }
        m.ai.steps.next_flap = m.ai.steps.fly_dist + m.anim.flap_speed / 2.0;
        true
    } else {
        false
    }
}

/// `Parrot.ParrotWanderGoal.getPosition`: out of water onto land; otherwise
/// (all but one time in a thousand) the top of a tree nearby; failing both,
/// `WaterAvoidingRandomFlyingGoal.getPosition`.
pub fn wander_pos(m: &mut Mob, w: &MobWorld) -> Option<[f64; 3]> {
    let mut pos = None;
    if m.fluids.in_water {
        pos = m.land_random_pos(w, 15, 15);
    }
    // WaterAvoidingRandomStrollGoal.probability.
    if m.random.next_float() >= 0.001 {
        pos = tree_pos(m, w);
    }
    pos.or_else(|| m.flying_stroll_pos(w))
}

/// `Parrot.ParrotWanderGoal.getTreePos`: within 3 blocks across and 6 up or
/// down (x fastest, then y, then z, as `BlockPos.betweenClosed` walks), the
/// first empty block with an empty one above over leaves or a log.
fn tree_pos(m: &Mob, w: &MobWorld) -> Option<[f64; 3]> {
    let (x, y, z) = (m.position.x, m.position.y, m.position.z);
    let at = [x.floor() as i32, y.floor() as i32, z.floor() as i32];
    let air = |p: [i32; 3]| {
        matches!(
            w.block_name(p[0], p[1], p[2]),
            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
        )
    };
    for bz in (z - 3.0).floor() as i32..=(z + 3.0).floor() as i32 {
        for by in (y - 6.0).floor() as i32..=(y + 6.0).floor() as i32 {
            for bx in (x - 3.0).floor() as i32..=(x + 3.0).floor() as i32 {
                let p = [bx, by, bz];
                if p == at {
                    continue;
                }
                let below = w.block_name(bx, by - 1, bz);
                let tree = below.ends_with("_leaves") || w.has_tag("minecraft:logs", below);
                if tree && air(p) && air([bx, by + 1, bz]) {
                    return Some([f64::from(bx) + 0.5, f64::from(by), f64::from(bz) + 0.5]);
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mobs::sensor_scan_tests::kind;
    use horizon_core::random::LegacyRandom;
    use std::sync::Arc;

    fn parrot() -> Mob {
        let mut k = (*kind()).clone();
        k.id = "minecraft:parrot".into();
        k.species = Species::Parrot;
        k.flags.omnidirectional = true;
        Mob::new(1, Arc::new(k), Vec3::ZERO, 0.0)
    }

    /// `Parrot()`: `FlyingMoveControl(this, 10, false)`, the path maluses,
    /// and `createNavigation`'s `FlyingPathNavigation` (no doors, floats).
    #[test]
    fn a_parrot_flies_by_its_navigation_and_move_control() {
        let m = parrot();
        assert_eq!(
            m.ai.mov.kind,
            MoveKind::Flying {
                max_turn: 10.0,
                hovers: false
            }
        );
        assert_eq!(m.ai.nav.kind, NavKind::Flying);
        assert!(!m.ai.nav.can_open_doors);
        assert!(m.ai.nav.can_float);
        for t in [PathType::FireInNeighbor, PathType::Fire, PathType::Cocoa] {
            assert_eq!(m.malus(t), -1.0);
        }
        assert!(m.ai.goals.has("ParrotWander"));
    }

    /// `Parrot.canBeABaby` is `false`, so a negative `Age` — a `/summon` with
    /// `Age:-24000`, a save that carried one — leaves a parrot an adult:
    /// `isBaby()` is `canBeABaby() && getAge() < 0`, and `getVoicePitch` is
    /// `getPitch(random)`, the plain 1.0 ± 0.2 that an adult gets anyway. A
    /// chicken with the same age is the control.
    #[test]
    fn a_parrot_with_a_negative_age_keeps_the_plain_voice_pitch() {
        let mut parrot = parrot();
        parrot.extra.age = -24_000;
        assert!(!parrot.is_baby());
        let mut voice = parrot.clone();
        let pitches: Vec<f32> = (0..64).map(|_| voice.voice_pitch()).collect();
        assert!(
            pitches.iter().all(|p| (0.8..=1.2).contains(p)),
            "{pitches:?}"
        );
        // It is not a constant: the two draws move it around 1.0.
        assert!(pitches.iter().any(|&p| p != pitches[0]));
        assert!((pitches.iter().sum::<f32>() / pitches.len() as f32 - 1.0).abs() < 0.1);

        let mut k = (*kind()).clone();
        k.id = "minecraft:chicken".into();
        k.species = Species::Chicken;
        let mut chicken = Mob::new(1, Arc::new(k), Vec3::ZERO, 0.0);
        chicken.extra.age = -24_000;
        let raised: Vec<f32> = (0..64).map(|_| chicken.voice_pitch()).collect();
        assert!(raised.iter().all(|p| (1.3..=1.7).contains(p)), "{raised:?}");
    }

    /// `Parrot.calculateFlapping`: in the air the wings beat and a fall is
    /// slowed to 0.6; on the ground or a shoulder they fold.
    #[test]
    fn a_falling_parrot_flaps_and_glides() {
        let mut m = parrot();
        m.on_ground = false;
        m.velocity = Vec3::new(0.1, -0.5, 0.0);
        calculate_flapping(&mut m);
        assert!((m.velocity.y + 0.3).abs() < 1.0e-12);
        assert_eq!(m.velocity.x, 0.1);
        assert_eq!(m.anim.flap_speed, 1.0);
        assert_eq!(m.anim.flapping, 0.9);
        assert_eq!(m.anim.flap, 1.8);
        // Rising is not slowed.
        m.velocity = Vec3::new(0.0, 0.2, 0.0);
        calculate_flapping(&mut m);
        assert_eq!(m.velocity.y, 0.2);
        assert_eq!(m.anim.flap_o, 1.8);
        // On a shoulder (a passenger), flapSpeed falls by 0.3 a tick.
        m.extra.mount = Some(7);
        calculate_flapping(&mut m);
        assert!((m.anim.flap_speed - 0.7).abs() < 1.0e-6);
        m.extra.mount = None;
        m.on_ground = true;
        m.velocity = Vec3::new(0.0, -0.0784, 0.0);
        calculate_flapping(&mut m);
        assert!((m.anim.flap_speed - 0.4).abs() < 1.0e-6);
        assert_eq!(m.velocity.y, -0.0784, "no glide on the ground");
    }

    /// `Parrot.onFlap`: a wing beat (`entity.parrot.fly`, 0.15) each half
    /// `flapSpeed` flown.
    #[test]
    fn it_beats_its_wings_as_it_flies() {
        let mut m = parrot();
        m.anim.flap_speed = 1.0;
        let mut events = Vec::new();
        m.ai.steps.fly_dist = 0.5;
        assert!(!process_flapping(&mut m, &mut events));
        assert!(events.is_empty(), "nextFlap starts at 1");
        m.ai.steps.fly_dist = 1.0;
        assert!(!process_flapping(&mut m, &mut events), "strict threshold");
        m.ai.steps.fly_dist = 1.2;
        assert!(process_flapping(&mut m, &mut events));
        assert!(matches!(
            events.as_slice(),
            [MobEvent::Sound("entity.parrot.fly", _, v, _)] if *v == 0.15
        ));
        assert!((m.ai.steps.next_flap - 1.7).abs() < 1.0e-6);
        events.clear();
        assert!(
            !process_flapping(&mut m, &mut events),
            "no second flap without moving"
        );
        m.silent = true;
        m.ai.steps.fly_dist = 1.8;
        assert!(process_flapping(&mut m, &mut events), "silent still flaps");
        assert!(events.is_empty());
        assert!((m.ai.steps.next_flap - 2.3).abs() < 1.0e-6);
    }

    #[test]
    fn vanilla_shoulder_rng_checkpoint_without_data_files() {
        // Java Random's specified 48-bit LCG, seed 4096: coin, candidate,
        // two nextFloat calls for Parrot.getPitch, then nextInt(1_000_000).
        // Literal checkpoint, independent of this helper's implementation.
        let mut level_random = LegacyRandom::new(4096);
        let mut player_random = LegacyRandom::new(4096);
        let (sound, volume, pitch) = shoulder_sound(
            crate::neoforge_mob_maps::NeoForgeMobMaps::vanilla(),
            &mut level_random,
            &mut player_random,
            true,
            false,
            true,
            &[("minecraft:zombie", false)],
        )
        .unwrap();
        assert_eq!((sound, volume), ("entity.parrot.imitate.zombie", 0.7));
        assert_eq!(pitch.to_bits(), 0x3f8b_df3a);
        assert_eq!(level_random.next_int_bound(1_000_000), Ok(475_581));
        // A silent owner: `imitateNearbyMobs` returns before its coin, so
        // neither the coin nor the candidate pick is drawn — the pitch
        // comes from the first two floats and the tail follows directly
        // (the same Java Random checkpoint arithmetic as above).
        let mut level_random = LegacyRandom::new(4096);
        let mut player_random = LegacyRandom::new(4096);
        let (sound, volume, pitch) = shoulder_sound(
            crate::neoforge_mob_maps::NeoForgeMobMaps::vanilla(),
            &mut level_random,
            &mut player_random,
            true,
            true,
            true,
            &[("minecraft:zombie", false)],
        )
        .unwrap();
        assert_eq!((sound, volume), ("entity.parrot.ambient", 1.0));
        assert_eq!(pitch.to_bits(), 0x3f58_300a);
        assert_eq!(player_random.next_int_bound(1_000_000), Ok(402_339));
    }

    /// `ServerPlayer.playShoulderEntityAmbientSound`: with a mob to imitate
    /// and a coin flip won, the mob's voice at 0.7; otherwise the parrot's own.
    #[test]
    fn a_shoulder_parrot_imitates_or_chirps() {
        let maps = crate::neoforge_mob_maps::NeoForgeMobMaps::vanilla();
        let nearby = [("minecraft:zombie", false)];
        let mut imitated = 0;
        let mut chirped = 0;
        for n in 0..64_i64 {
            let seed = n.wrapping_mul(0x9E37_79B9_7F4A_7C15_u64 as i64);
            let mut probe = LegacyRandom::new(seed);
            let flip = probe.next_int_bound(2).unwrap();
            let mut level_random = LegacyRandom::new(seed);
            let mut player_random = LegacyRandom::new(seed);
            let (sound, volume, _) = shoulder_sound(
                maps,
                &mut level_random,
                &mut player_random,
                true,
                false,
                true,
                &nearby,
            )
            .unwrap();
            if flip == 0 {
                assert_eq!((sound, volume), ("entity.parrot.imitate.zombie", 0.7));
                imitated += 1;
            } else {
                assert_eq!((sound, volume), ("entity.parrot.ambient", 1.0));
                chirped += 1;
            }
        }
        assert!(imitated > 0 && chirped > 0);
        // A silent player (or a dead one) imitates nothing and only chirps.
        let mut level_random = LegacyRandom::new(1);
        let mut player_random = LegacyRandom::new(1);
        let (sound, volume, _) = shoulder_sound(
            maps,
            &mut level_random,
            &mut player_random,
            true,
            true,
            true,
            &nearby,
        )
        .unwrap();
        assert_eq!((sound, volume), ("entity.parrot.ambient", 1.0));
        // The happy ghast is not an imitation candidate: it only chirps.
        let ghast = [("minecraft:happy_ghast", false)];
        for n in 0..64_i64 {
            let seed = n.wrapping_mul(0x9E37_79B9_7F4A_7C15_u64 as i64);
            let mut level_random = LegacyRandom::new(seed);
            let mut player_random = LegacyRandom::new(seed);
            let (sound, volume, _) = shoulder_sound(
                maps,
                &mut level_random,
                &mut player_random,
                true,
                false,
                true,
                &ghast,
            )
            .unwrap();
            assert_eq!((sound, volume), ("entity.parrot.ambient", 1.0));
        }
        // A silent mob is excluded before the pick, so the dragon beside it
        // is the candidate the parrot imitates.
        let mixed = [
            ("minecraft:zombie", true),
            ("minecraft:ender_dragon", false),
        ];
        let mut dragons = 0;
        for n in 0..64_i64 {
            let seed = n.wrapping_mul(0x9E37_79B9_7F4A_7C15_u64 as i64);
            let mut probe = LegacyRandom::new(seed);
            let flip = probe.next_int_bound(2).unwrap();
            let mut level_random = LegacyRandom::new(seed);
            let mut player_random = LegacyRandom::new(seed);
            let (sound, volume, _) = shoulder_sound(
                maps,
                &mut level_random,
                &mut player_random,
                true,
                false,
                true,
                &mixed,
            )
            .unwrap();
            if flip == 0 {
                assert_eq!((sound, volume), ("entity.parrot.imitate.ender_dragon", 0.7));
                dragons += 1;
            } else {
                assert_eq!((sound, volume), ("entity.parrot.ambient", 1.0));
            }
        }
        assert!(dragons > 0);
    }

    #[test]
    fn the_imitation_table_has_the_ender_dragon_and_not_the_happy_ghast() {
        let maps = crate::neoforge_mob_maps::NeoForgeMobMaps::vanilla();
        assert_eq!(
            maps.parrot_imitation("minecraft:ender_dragon"),
            Some("entity.parrot.imitate.ender_dragon")
        );
        assert_eq!(maps.parrot_imitation("minecraft:happy_ghast"), None);
        assert_eq!(
            maps.parrot_imitation("minecraft:zombie"),
            Some("entity.parrot.imitate.zombie")
        );
        assert_eq!(vanilla_imitations().count(), 42);
        let layer = crate::neoforge_mob_maps::vanilla_layer(
            crate::neoforge_mob_maps::Kind::ParrotImitations,
        );
        assert_eq!(layer.len(), 42);
        assert!(layer.contains_key("minecraft:ender_dragon"));
        assert!(!layer.contains_key("minecraft:happy_ghast"));
    }

    /// `Parrot.imitateNearbyMobs` imitates the separately simulated ender
    /// dragon, ignores a silent one, and never chooses a happy ghast.
    #[test]
    #[ignore = "daily"]
    fn a_parrot_near_a_dragon_roars_like_it() {
        use crate::mobs::TargetInfo;
        use crate::mobs::world::with_test_world;
        use horizon_core::geometry::Aabb;

        let ran = with_test_world(&[], |w, types| {
            let kind_of = |id: &str| Arc::new(types.types[id].clone());
            let parrot = Mob::new(
                1,
                kind_of("minecraft:parrot"),
                Vec3::new(0.5, 64.0, 0.5),
                0.0,
            );
            let dragon = |silent| {
                let bounds = Aabb::new(Vec3::new(-7.5, 64.0, -7.5), Vec3::new(8.5, 72.0, 8.5));
                (
                    7,
                    TargetInfo {
                        position: Vec3::new(0.5, 64.0, 0.5),
                        eye_y: 70.8,
                        bounds,
                        hitbox: bounds,
                        alive: true,
                        can_be_seen_as_enemy: true,
                        is_player: false,
                        creative: false,
                        passenger: false,
                        silent,
                    },
                )
            };
            let seed = (0..100_000_i64)
                .find(|&seed| crate::mobs::world::level_random(seed).next_int_bound(2) == Ok(0))
                .expect("a seed whose imitation coin wins");
            let mut events = Vec::new();
            let world = MobWorld {
                dragons: vec![dragon(false)],
                ..w.clone()
            };
            imitate_nearby_mobs(
                &parrot,
                &world,
                &mut crate::mobs::world::level_random(seed),
                &mut events,
            );
            assert!(
                matches!(
                    events.as_slice(),
                    [MobEvent::Sound(
                        "entity.parrot.imitate.ender_dragon",
                        _,
                        0.7,
                        _
                    )]
                ),
                "{events:?}"
            );
            let world = MobWorld {
                dragons: vec![dragon(true)],
                ..w.clone()
            };
            events.clear();
            imitate_nearby_mobs(
                &parrot,
                &world,
                &mut crate::mobs::world::level_random(seed),
                &mut events,
            );
            assert!(
                events.is_empty(),
                "the silent dragon is no candidate: {events:?}"
            );
            let mut ghast_kind = (*kind()).clone();
            ghast_kind.id = "minecraft:happy_ghast".into();
            ghast_kind.species = Species::HappyGhast;
            let ghast = Mob::new(2, Arc::new(ghast_kind), Vec3::new(0.5, 64.0, 0.5), 0.0)
                .seen(None, &crate::items::Items::empty());
            let others = [ghast];
            let world = MobWorld {
                others: &others,
                dragons: Vec::new(),
                ..w.clone()
            };
            events.clear();
            imitate_nearby_mobs(
                &parrot,
                &world,
                &mut crate::mobs::world::level_random(seed),
                &mut events,
            );
            assert!(
                events.is_empty(),
                "the happy ghast is no candidate: {events:?}"
            );
        });
        assert!(ran, "vanilla data is missing");
    }
}
