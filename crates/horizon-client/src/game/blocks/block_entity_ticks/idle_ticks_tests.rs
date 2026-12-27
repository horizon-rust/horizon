//! Block entities with nothing to do are left out of the pass or answered early: what they do
//! must stay what a full tick of every one of them does.
use super::{BlockEntityTick, BlockEntityTickSlot, LoopFlow};
use crate::game::Game;
use crate::game::game_tests::tests::server_game;
use crate::game::minecarts::{CartKind, Minecart};
use horizon_client::block_entities::Pos;
use horizon_client::containers::BlockEntity;
use horizon_client::items::ItemStack;
use horizon_core::geometry::Vec3;

/// Ticks before the hoppers in the list.
const FIRST: Pos = (1, 64, 1);
const HOPPER: Pos = (5, 64, 5);
const LOCKED: Pos = (11, 64, 5);

/// Moves the chest minecart over `HOPPER` at `at` of `FIRST`'s calls: right after it ticked, or
/// with `skip` before, leaving its tick out.
struct Arrive {
    at: usize,
    calls: usize,
    skip: bool,
}
impl BlockEntityTickSlot for Arrive {
    fn before(&mut self, tick: &mut BlockEntityTick<'_, '_>) -> LoopFlow {
        if self.skip && tick.pos == FIRST {
            self.calls += 1;
            if self.calls == self.at {
                put_cart(tick.game, Vec3::new(5.5, 65.1, 5.5));
                return LoopFlow::Skip;
            }
        }
        LoopFlow::Continue
    }
    fn after(&mut self, tick: &mut BlockEntityTick<'_, '_>) {
        if !self.skip && tick.pos == FIRST {
            self.calls += 1;
            if self.calls == self.at {
                put_cart(tick.game, Vec3::new(5.5, 65.1, 5.5));
            }
        }
    }
}

fn put_cart(game: &mut Game<'_>, to: Vec3) {
    game.carts.for_each_mut(|cart| {
        cart.position = to;
        cart.previous = to;
    });
}

fn items(game: &Game<'_>, pos: Pos) -> u32 {
    match game.world.block_entities.get(&pos) {
        Some(BlockEntity::Chest(items)) => items.iter().flatten().map(|s| s.count).sum(),
        other => panic!("no hopper at {pos:?}: {other:?}"),
    }
}

/// What the hoppers hold after each of 40 passes, with the cart arriving in the middle of one and
/// leaving later. `full`: every hopper is woken before each pass, as when none ever slept.
fn passes(full: bool, skip: bool, slept: &mut bool) -> Vec<(u32, u32)> {
    let mut resources = None;
    let mut game = server_game(&mut resources);
    let game = &mut game;
    game.player = Some(
        horizon_client::motion::PlayerMotion::new(game.motion, Vec3::new(8.5, 65.0, 8.5)).unwrap(),
    );
    game.update_chunk_tickets();
    for (pos, block) in [
        (FIRST, "minecraft:vault"),
        (HOPPER, "minecraft:hopper"),
        (LOCKED, "minecraft:hopper"),
    ] {
        let state = game.pack.assets.registry.default_state(block).unwrap();
        game.world.set(pos.0, pos.1, pos.2, state).unwrap();
        game.world
            .block_entities
            .insert(pos, BlockEntity::for_block(block).unwrap());
    }
    game.next_entity += 1;
    let mut cart = Minecart::new(
        game.next_entity,
        CartKind::Chest,
        Vec3::new(13.5, 70.0, 13.5),
    );
    cart.items = vec![Some(ItemStack::new("minecraft:stone", 64)); 27];
    game.carts.push(cart);
    let mut slot = Arrive {
        at: 10,
        calls: 0,
        skip,
    };
    let mut held = Vec::new();
    for tick in 0..40 {
        game.world.game_time += 1;
        if full {
            for pos in [HOPPER, LOCKED] {
                let _ = game.world.block_entities.get_mut(&pos);
            }
        }
        if tick == 30 {
            put_cart(game, Vec3::new(13.5, 70.0, 13.5));
        }
        game.tick_block_entities_with(&mut slot).unwrap();
        *slept |= tick < 9 && game.world.block_entities.is_asleep(&HOPPER);
        held.push((items(game, HOPPER), items(game, LOCKED)));
    }
    held
}

/// A minecart elsewhere in the level leaves an idle hopper asleep, and one with items that comes
/// over it in the middle of a pass is taken from in that pass, as by a hopper that never slept.
#[test]
#[ignore = "daily"]
fn a_sleeping_hopper_takes_from_a_minecart_when_one_that_never_slept_does() {
    for skip in [false, true] {
        let (mut slept, mut never) = (false, false);
        let sleeping = passes(false, skip, &mut slept);
        let full = passes(true, skip, &mut never);
        assert!(
            slept,
            "an idle hopper sleeps while the minecart is elsewhere"
        );
        assert_eq!(sleeping, full, "skip: {skip}");
        assert_eq!(sleeping[8], (0, 0));
        assert_eq!(
            sleeping[9].0, 1,
            "taken in the pass the minecart arrived in, skip: {skip}"
        );
        assert!(sleeping[39].0 > 1);
    }
}
