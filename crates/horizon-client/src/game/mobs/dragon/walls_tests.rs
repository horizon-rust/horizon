//! `can_entity_destroy` asked by the dragon's `checkWalls` and the wither's block break: a
//! block part decides what the entity may destroy, after the griefing gate and before
//! `living_destroy_block`.
use super::*;
use mod_api::{
    BlockPart, CanEntityDestroyEvent, Flow, Hooks, Host, LivingDestroyBlockEvent, Registrar,
    ServerHost,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

/// Answers whether any entity may destroy the block: always this answer.
struct May(bool);
#[mod_api::horizon_part]
impl BlockPart for May {
    fn can_entity_destroy(&self, _: &dyn Host, _: &mut CanEntityDestroyEvent) -> Option<bool> {
        Some(self.0)
    }
}
struct Walls {
    keep: Arc<AtomicBool>,
}
#[mod_api::__subscriptions]
impl Hooks for Walls {
    fn register(&self, r: &mut dyn Registrar, _: &mod_api::RegistrationContext) {
        for (name, may) in [
            ("minecraft:obsidian", true),
            ("minecraft:glass", true),
            ("minecraft:bedrock", true),
            ("minecraft:stone", false),
        ] {
            let key = r.block_key(name);
            r.block_part(key, May(may));
        }
    }
    fn living_destroy_block(
        &self,
        _: &mut dyn ServerHost,
        _: &mut LivingDestroyBlockEvent<'_>,
    ) -> Flow {
        if self.keep.load(Ordering::Relaxed) {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }
}

#[test]
#[ignore = "daily"]
fn block_parts_answer_what_the_dragon_and_the_wither_may_destroy() {
    let keep = Arc::new(AtomicBool::new(false));
    let mods: mod_api::Mods = vec![mod_api::ModEntry::new(
        "walls",
        Box::new(Walls { keep: keep.clone() }),
    )]
    .into();
    mod_platform::testing::with_mods(mods.clone(), || {
        crate::game::api_values::install_parts(&mods).unwrap();
        super::super::native_entity_refs::tests::with_game(|game| {
            game.options.dedicated = Some(Vec::new());
            game.world
                .chunks
                .insert((0, 0), Arc::new(horizon_client::chunk::Chunk::empty(0, 0)));
            game.dragon.discard();
            game.native_joins_skip();
            let id = game
                .spawn_mob_spawned(
                    "minecraft:ender_dragon",
                    [8.5, 70.0, 8.5],
                    super::super::creatures::SpawnSite::Finalizing(
                        horizon_client::mobs::spawn_rules::Reason::SpawnItemUse,
                    ),
                )
                .unwrap();
            game.place_dragon_parts();
            let registry = game.pack.assets.registry;
            let [obsidian, stone, bedrock, dirt, glass] = [
                "minecraft:obsidian",
                "minecraft:stone",
                "minecraft:bedrock",
                "minecraft:dirt",
                "minecraft:glass",
            ]
            .map(|name| registry.default_state(name).unwrap());
            // The chunk around the dragon, all of `state`; how many cells still are, after
            // `checkWalls`, and whether the dragon is in a wall.
            let walls = |game: &mut Game<'_>, state| {
                for x in 0..16 {
                    for y in 60..82 {
                        for z in 0..16 {
                            game.world.set(x, y, z, state).unwrap();
                        }
                    }
                }
                game.dragon_check_walls();
                let left = (0..16)
                    .flat_map(|x| (60..82).flat_map(move |y| (0..16).map(move |z| (x, y, z))))
                    .filter(|&(x, y, z)| game.world.block(x, y, z) == state)
                    .count();
                (16 * 22 * 16 - left, game.dragon.as_ref().unwrap().in_wall)
            };
            let griefing = |game: &mut Game<'_>, on: bool| {
                assert!(
                    game.ui
                        .rules
                        .set("mob_griefing", horizon_client::gamerules::Value::Bool(on),)
                );
            };
            griefing(game, true);
            // Glass answering yes (not #dragon_immune) breaks, and leaves no wall.
            let (broken, in_wall) = walls(game, glass);
            assert!(broken > 0 && !in_wall, "{broken} {in_wall}");
            // Obsidian is #dragon_immune: answering yes does not bypass it.
            assert_eq!(walls(game, obsidian), (0, true));
            // Stone answering no stays, and the dragon is in a wall.
            assert_eq!(walls(game, stone), (0, true));
            // A living_destroy_block cancel keeps a block the part allowed.
            keep.store(true, Ordering::Relaxed);
            assert_eq!(walls(game, glass), (0, true));
            keep.store(false, Ordering::Relaxed);
            // With mob_griefing off nothing breaks, whatever the part says.
            griefing(game, false);
            assert_eq!(walls(game, glass), (0, true));
            griefing(game, true);
            // The wither asks through its mob world: stone answering no is kept, and bedrock
            // (#wither_immune) answering yes breaks; an unanswered block keeps vanilla's rule.
            game.world.set(1, 64, 1, stone).unwrap();
            game.world.set(2, 64, 1, bedrock).unwrap();
            game.world.set(4, 64, 1, dirt).unwrap();
            let world = game.mob_world_base(&[]);
            assert!(!world.can_entity_destroy(id, [1, 64, 1], true));
            assert!(world.can_entity_destroy(id, [2, 64, 1], false));
            assert!(!world.can_entity_destroy(id, [4, 64, 1], false));
            assert!(world.can_entity_destroy(id, [4, 64, 1], true));
        });
    });
}

/// `EnderDragon.checkWalls`: when a part's box breaks a block, the server
/// sends level event 2008 at a random block of that box — `x0 + nextInt`
/// per axis from the dragon's own random, x then y then z — and the puff is
/// drawn there (once) by whoever receives the event. A box that breaks
/// nothing sends nothing.
#[test]
#[ignore = "daily"]
fn a_breaking_dragon_sends_2008_at_a_random_block_of_the_box() {
    use horizon_client::particles::ParticleType;
    use horizon_core::random::{LegacyRandom, RandomSource};
    super::super::native_entity_refs::tests::with_game(|game| {
        game.options.dedicated = Some(Vec::new());
        game.world
            .chunks
            .insert((0, 0), Arc::new(horizon_client::chunk::Chunk::empty(0, 0)));
        game.dragon.discard();
        game.native_joins_skip();
        game.spawn_mob_spawned(
            "minecraft:ender_dragon",
            [8.5, 70.0, 8.5],
            super::super::creatures::SpawnSite::Finalizing(
                horizon_client::mobs::spawn_rules::Reason::SpawnItemUse,
            ),
        )
        .unwrap();
        game.place_dragon_parts();
        // A hosting game records level events for its guests and the puffs
        // its own copy draws.
        game.audio.capture = Some(Vec::new());
        game.particles.requested = Some(Vec::new());
        let griefing = |g: &mut Game<'_>, on: bool| {
            assert!(
                g.ui.rules
                    .set("mob_griefing", horizon_client::gamerules::Value::Bool(on))
            );
        };
        griefing(game, true);
        let glass = game
            .pack
            .assets
            .registry
            .default_state("minecraft:glass")
            .unwrap();
        let air = game.world.air;
        // One breakable block, at the head part's centre: only the head's
        // box has anything to break there.
        let head = game.dragon.as_ref().unwrap().parts[0].0;
        let at = [
            head.x.floor() as i32,
            head.y.floor() as i32,
            head.z.floor() as i32,
        ];
        game.world.set(at[0], at[1], at[2], glass).unwrap();
        // Vanilla's position from the dragon's random, seeded: the head
        // box's floors plus one nextInt per axis, x then y then z.
        let b = game.dragon.as_ref().unwrap().part_box(0);
        let (lo, hi) = (b.min_position(), b.max_position());
        let (x0, y0, z0) = (
            lo.x.floor() as i32,
            lo.y.floor() as i32,
            lo.z.floor() as i32,
        );
        let (x1, y1, z1) = (
            hi.x.floor() as i32,
            hi.y.floor() as i32,
            hi.z.floor() as i32,
        );
        let seed = 12345;
        let mut r = LegacyRandom::new(seed);
        let expected = [
            x0 + r.next_int_bound(x1 - x0 + 1).unwrap_or(0),
            y0 + r.next_int_bound(y1 - y0 + 1).unwrap_or(0),
            z0 + r.next_int_bound(z1 - z0 + 1).unwrap_or(0),
        ];
        game.dragon.as_mut().unwrap().random = LegacyRandom::new(seed);
        game.dragon_check_walls();
        assert_eq!(game.world.block(at[0], at[1], at[2]), air, "the block broke");
        assert!(!game.dragon.as_ref().unwrap().in_wall);
        let sent: Vec<([i32; 3], i32)> = game
            .lan_events
            .iter()
            .filter(|e| e.kind == 2008)
            .map(|e| (e.pos, e.data))
            .collect();
        assert_eq!(
            sent,
            [(expected, 0)],
            "one 2008 at the random block, for the guests"
        );
        let drawn: Vec<_> = game
            .particles
            .requested
            .take()
            .unwrap()
            .into_iter()
            .map(|(o, at, _)| (o.ty, at))
            .collect();
        assert_eq!(
            drawn,
            [(
                ParticleType::Explosion,
                [
                    f64::from(expected[0]) + 0.5,
                    f64::from(expected[1]) + 0.5,
                    f64::from(expected[2]) + 0.5
                ]
            )],
            "the host draws that one puff, at the event's block"
        );
        // With griefing off the block stays, the dragon is in a wall, and
        // neither a 2008 nor a puff goes out.
        game.particles.requested = Some(Vec::new());
        game.lan_events.clear();
        griefing(game, false);
        game.world.set(at[0], at[1], at[2], glass).unwrap();
        game.dragon_check_walls();
        assert_eq!(game.world.block(at[0], at[1], at[2]), glass);
        assert!(game.dragon.as_ref().unwrap().in_wall);
        assert!(
            game.lan_events.iter().all(|e| e.kind != 2008),
            "no 2008 when nothing broke"
        );
        assert!(
            game.particles.requested.as_ref().unwrap().is_empty(),
            "no puff when nothing broke"
        );
    });
}
