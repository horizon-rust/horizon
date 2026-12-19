#![cfg(test)]
use crate::game::{native_entity_refs::tests::with_game, *};
use crate::game::execution_role::ExecutionRole;
use horizon_core::random::{LegacyRandom, RandomSource};
use mod_api::{BlockAnimateEvent, BlockAnimateTickEvent, BlockPart, ClientHost, Hooks, ModEntry, Registrar};
use std::sync::{Arc, Mutex};

/// What each listener heard: (pos, the random's first draw).
type Log = Arc<Mutex<Vec<([i32; 3], i64)>>>;

/// A part on glass: told only the picks that found glass.
struct Glassy(Log);
#[mod_api::horizon_part]
impl BlockPart for Glassy {
    fn block_animate(&self, _: &mut dyn ClientHost, event: &mut BlockAnimateEvent<'_>) {
        let draw = event.random.next_long();
        self.0.lock().unwrap().push((event.pos, draw));
    }
}
struct Declares(Log);
#[mod_api::__subscriptions]
impl Hooks for Declares {
    fn register(&self, r: &mut dyn Registrar, _: &mod_api::RegistrationContext) {
        let glass = r.block_key("minecraft:glass");
        r.block_part(glass, Glassy(self.0.clone()));
    }
}
/// A mod that declares nothing: the global hook, told every pick.
struct Everything(Log);
#[mod_api::__subscriptions]
impl Hooks for Everything {
    fn block_animate_tick(&self, _: &mut dyn ClientHost, event: &mut BlockAnimateTickEvent<'_>) {
        let draw = event.random.next_long();
        self.0.lock().unwrap().push((event.pos, draw));
    }
}

fn picks(game: &Game<'_>) -> Vec<horizon_client::animate_tick::AnimatePick> {
    let registry = game.pack.assets.registry;
    let at = |name: &str, pos: [i32; 3]| horizon_client::animate_tick::AnimatePick {
        state: registry.default_state(name).unwrap(),
        pos,
        random: LegacyRandom::new(7),
    };
    vec![
        at("minecraft:stone", [1, 64, 1]),
        at("minecraft:glass", [2, 64, 2]),
        at("minecraft:air", [3, 64, 3]),
        at("minecraft:glass", [4, 64, 4]),
    ]
}

/// A part is told only the picks on its blocks, in pick order, each with its pick's own random;
/// the global listener of a mod that declares nothing still hears every pick; and the game collects
/// picks when either exists, none when neither does.
#[test]
#[ignore = "daily"]
fn block_animate_parts_hear_only_their_blocks_and_global_listeners_hear_all() {
    let (part_log, global_log) = (Log::default(), Log::default());
    let mods: mod_api::Mods = vec![
        ModEntry::new("declares", Box::new(Declares(part_log.clone()))),
        ModEntry::new("everything", Box::new(Everything(global_log.clone()))),
    ]
    .into();
    mod_platform::testing::with_mods(mods, || {
        with_game(|game| {
            game.options.execution_role = ExecutionRole::Client;
            assert!(Game::block_animate_wanted());
            let picks = picks(game);
            game.fire_block_animate_picks(picks);
        });
    });
    // The pick's random is shared: the global listener drew first, so the part sees the next draw.
    let mut random = LegacyRandom::new(7);
    random.next_long();
    let second = random.next_long();
    assert_eq!(*part_log.lock().unwrap(), [([2, 64, 2], second), ([4, 64, 4], second)]);
    assert_eq!(global_log.lock().unwrap().len(), 4);
}

/// With only a part installed the picks are still collected; with no mod they are not.
#[test]
#[ignore = "daily"]
fn block_animate_picks_are_wanted_only_when_something_listens() {
    mod_platform::testing::with_mods(Vec::new().into(), || {
        assert!(!Game::block_animate_wanted());
    });
    let log = Log::default();
    let mods: mod_api::Mods = vec![ModEntry::new("declares", Box::new(Declares(log.clone())))].into();
    mod_platform::testing::with_mods(mods, || {
        with_game(|game| {
            game.options.execution_role = ExecutionRole::Client;
            assert!(Game::block_animate_wanted());
            let picks = picks(game);
            game.fire_block_animate_picks(picks);
        });
    });
    assert_eq!(log.lock().unwrap().len(), 2);
}
