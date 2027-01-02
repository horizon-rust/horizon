//! A far move of a body reads the blocks on its way only (`resolve_world_movement`).
use horizon_client::{
    chunk::Chunk,
    collisions::{PowderSnowSubject, SceneCollisions},
};
use horizon_core::{
    geometry::{Aabb, Vec3},
    position::BlockPos,
};
use horizon_world::native_load_context::LoopContext;
use mod_api::{Hooks, ModEntry};
use std::{cell::RefCell, sync::Arc};

/// A mod with a rule for powder snow.
struct Snowshoes;
#[mod_api::__subscriptions]
impl Hooks for Snowshoes {
    fn powder_snow_walkable(
        &self,
        _: &dyn mod_api::LoopContext,
        _: &mut mod_api::PowderSnowWalkableEvent,
    ) {
    }
}

thread_local! {
    static HEARD: RefCell<Vec<BlockPos>> = const { RefCell::new(Vec::new()) };
}

/// The powder snow the event is asked about while a body flies far past it.
#[expect(
    clippy::disallowed_methods,
    reason = "this test exercises the collision resolver directly, without moving an entity"
)]
fn heard(game: &super::Game<'_>, movement: Vec3) -> Vec<BlockPos> {
    HEARD.take();
    let hear = |_: &LoopContext, _: u32, at: BlockPos, _: &mut bool| {
        HEARD.with_borrow_mut(|heard| heard.push(at));
    };
    let from = Vec3::new(0.01, 80.0, 0.01);
    let mut scene = SceneCollisions {
        world: &game.world,
        binding: game.collision,
        subject: Some(PowderSnowSubject::default().with_walkable(&game.loop_context, 7, hear)),
    };
    let moved = scene
        .resolve(
            Aabb::new(from, from.add_vector(Vec3::new(0.98, 0.98, 0.98))),
            movement,
            0.0,
            false,
        )
        .unwrap();
    assert_eq!(moved, movement, "powder snow stops nobody without boots");
    HEARD.take()
}

/// `powder_snow_walkable` is asked once for each powder snow in the box a move sweeps, in the order of the blocks
/// (z, y, x), however far the move goes. Without a mod that listens nothing is there to hear it, and only the blocks
/// on the way are read.
#[test]
#[ignore = "daily"]
fn a_far_move_asks_about_every_powder_snow_of_its_box_once() {
    let snow = [
        BlockPos::new(12, 84, 3),
        BlockPos::new(30, 81, 7),
        BlockPos::new(0, 83, 20),
        BlockPos::new(39, 89, 20),
        BlockPos::new(39, 89, 39),
    ];
    let movement = Vec3::new(40.0, 10.0, 40.0);
    let run = |mods: mod_api::Mods| {
        let mut asked = Vec::new();
        mod_platform::testing::with_mods(mods, || {
            super::native_entity_refs::tests::with_game(|game| {
                for (x, z) in (-1..=3).flat_map(|x| (-1..=3).map(move |z| (x, z))) {
                    let chunk = Arc::new(Chunk::empty(x, z));
                    game.world.chunks.insert((x, z), chunk);
                }
                let registry = &game.pack.assets.registry;
                let state = registry.default_state("minecraft:powder_snow").unwrap();
                for at in snow {
                    game.world.set(at.x, at.y, at.z, state).unwrap();
                }
                asked = heard(game, movement);
            });
        });
        asked
    };
    assert_eq!(
        run(vec![ModEntry::new("snowshoes", Box::new(Snowshoes))].into()),
        snow
    );
    assert!(run(Vec::new().into()).len() < snow.len());
}
