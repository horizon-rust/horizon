//! The towing host calls through the game fixture: a general entity moves against the blocks and
//! follows a puller each tick of the general rows' pass. The physics and the plan are pinned in
//! `tow.rs`'s own tests; these pin the wiring (the row's position, the tick order, the ended tow).
//! Needs prepared resources (`HORIZON_TEST_RESOURCES`), like the other fixture tests.
use super::*;
use crate::game::api_values::TryIntoApi;
use crate::game::native_entity_refs::tests::with_game;
use mod_api::{
    BlockUpdateFlags, GeneralEntityCategory, GeneralSavePolicy, Hooks, Registrar, ServerHost,
    TowEnd, TowSpec,
};

/// Declares the two types of the fixture: a cart and the horse that pulls it.
struct Declare;

#[mod_api::__subscriptions]
impl Hooks for Declare {
    fn register(&self, r: &mut dyn Registrar, _: &mod_api::RegistrationContext) {
        for (path, width, height) in [("cart", 1.3, 1.4), ("horse", 0.8, 1.6)] {
            r.declare_general_entity(
                path,
                GeneralEntityCategory::Misc,
                width,
                height,
                GeneralSavePolicy::NoSave,
                true,
                8,
                3,
                1,
                &[],
            )
            .unwrap();
        }
    }
}

fn with_tow(test: impl FnOnce(&mut Game<'_>)) {
    mod_platform::__private::initialize().expect("test registration requires the mod API runtime");
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::Registration);
    let mods: mod_api::Mods = vec![mod_api::ModEntry::new("mymod", Box::new(Declare))].into();
    mod_platform::testing::with_mods(mods, || {
        with_game(|game| {
            game.options.dedicated = Some(Vec::new());
            game.native_level_opened(crate::game::Dim::Overworld);
            game.build_registries();
            game.reset_entity_residency();
            game.world.chunks.insert(
                (0, 0),
                std::sync::Arc::new(horizon_client::chunk::Chunk::empty(0, 0)),
            );
            let _world = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
            test(game)
        })
    });
}

fn state(game: &Game<'_>, name: &str) -> mod_api::BlockState {
    game.pack
        .assets
        .registry
        .default_state(name)
        .unwrap()
        .try_into_api()
        .unwrap()
}

/// A stone floor whose top is at y = 64 over the loaded chunk.
fn floor(game: &mut Game<'_>) {
    let level = game.level(game.dim.id()).unwrap();
    let stone = state(game, "minecraft:stone");
    for x in 0..16 {
        for z in 0..16 {
            assert_eq!(
                level.set_block(game, [x, 63, z], stone, BlockUpdateFlags::NONE),
                Ok(true)
            );
        }
    }
}

fn block(game: &mut Game<'_>, at: [i32; 3]) {
    let level = game.level(game.dim.id()).unwrap();
    let stone = state(game, "minecraft:stone");
    assert_eq!(
        level.set_block(game, at, stone, BlockUpdateFlags::NONE),
        Ok(true)
    );
}

fn spawn(game: &mut Game<'_>, kind: &str, uuid: [i32; 4], at: [f64; 3]) -> mod_api::EntityRef {
    let tag = GeneralEntityRecord {
        position: at,
        velocity: [0.0; 3],
        rotation: [0.0, 0.0],
        uuid,
        envelope: GeneralTypeEnvelope {
            type_key: kind.to_owned(),
            payload_version: 1,
            payload_bytes: Vec::new(),
        },
        passengers: Vec::new(),
        base: Default::default(),
    }
    .to_tag();
    game.load_listed(kind, None, None, tag).unwrap();
    let id = game
        .resident_entities
        .general
        .rows
        .iter()
        .find(|row| row.uuid == uuid)
        .unwrap()
        .id;
    game.entity(id).unwrap()
}

fn tick(game: &mut Game<'_>) {
    game.tickets.update(None);
    game.begin_ordered_ticks();
    game.tick_general().unwrap();
}

fn at(game: &mut Game<'_>, e: mod_api::EntityRef) -> [f64; 3] {
    e.position(game).unwrap()
}

/// A cart hitched behind a horse is drawn after it each tick, along the line to its hitch, stays
/// on the floor and settles near its rest distance; the horse going out of range ends the tow
/// (`TooFar`) and leaves the cart where it was.
#[test]
#[ignore = "daily"]
fn a_towed_entity_follows_its_puller_and_is_let_go_when_left_behind() {
    with_tow(|game| {
        floor(game);
        let cart = spawn(game, "mymod:cart", [1, 1, 1, 1], [4.5, 64.0, 4.5]);
        let horse = spawn(game, "mymod:horse", [2, 2, 2, 2], [4.5, 64.0, 7.5]);
        assert!(cart.tow(game, horse, TowSpec::new(1.6)));
        tick(game);
        let [x, y, z] = at(game, cart);
        assert!(
            (x - 4.5).abs() < 1e-6 && (y - 64.0).abs() < 1e-6,
            "{x} {y} {z}"
        );
        assert!(
            (z - 5.5).abs() < 1e-6,
            "one correction of 1.0 toward the hitch: {z}"
        );
        let state = cart.tow_state(game).unwrap();
        assert!(state.ended.is_none() && state.moved.vertical_collision);
        for _ in 0..10 {
            tick(game);
        }
        let state = cart.tow_state(game).unwrap();
        assert!(state.ended.is_none());
        assert!((1.8..=2.45).contains(&state.distance), "{}", state.distance);
        let before = at(game, cart);
        assert!(horse.teleport_to(game, [4.5, 64.0, 14.5], None));
        tick(game);
        assert_eq!(cart.tow_state(game).unwrap().ended, Some(TowEnd::TooFar));
        assert_eq!(
            at(game, cart),
            before,
            "a let-go tow does not move the cart"
        );
        assert!(cart.untow(game));
        assert!(cart.tow_state(game).is_none());
        assert!(!cart.untow(game));
    });
}

/// `entity_move_with_collision`: a wall cuts the move short; a block a step high is climbed
/// with a step height and is a wall without one.
#[test]
#[ignore = "daily"]
fn a_general_entity_moves_against_walls_and_over_steps() {
    with_tow(|game| {
        floor(game);
        block(game, [4, 64, 8]);
        let cart = spawn(game, "mymod:cart", [3, 3, 3, 3], [4.5, 64.0, 4.5]);
        let climbed = cart
            .move_with_collision(game, [0.0, 0.0, 3.0], 1.2)
            .unwrap();
        assert!(
            (climbed.delta[2] - 3.0).abs() < 1e-6 && climbed.delta[1] > 0.9,
            "{climbed:?}"
        );
        assert!(!climbed.horizontal_collision);
        let flat = spawn(game, "mymod:cart", [4, 4, 4, 4], [4.5, 64.0, 4.5]);
        let stopped = flat
            .move_with_collision(game, [0.0, 0.0, 3.0], 0.0)
            .unwrap();
        assert!((stopped.delta[2] - 2.85).abs() < 1e-6, "{stopped:?}");
        assert!(stopped.horizontal_collision && !stopped.vertical_collision);
        assert!(
            flat.move_with_collision(game, [f64::NAN, 0.0, 0.0], 0.0)
                .is_none()
        );
        assert!(flat.move_with_collision(game, [0.0; 3], -1.0).is_none());
    });
}
