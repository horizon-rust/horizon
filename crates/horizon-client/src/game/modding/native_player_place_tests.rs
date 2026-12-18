//! `player.place_block` against real LAN guests, through the public player handle, with a
//! literal test for each refusal.

use super::native_entity_refs::tests::with_client_game;
use super::native_guest_turn_tests::with_guests;
use mod_api::{EntityRef, PlayerWorldRefusal as Refusal, WorldEpoch};

/// The API's value for a block state of the world.
fn api_state(game: &super::Game<'_>, name: &str) -> mod_api::BlockState {
    use super::api_values::TryIntoApi;
    game.pack
        .assets
        .registry
        .default_state(name)
        .unwrap()
        .try_into_api()
        .unwrap()
}

fn loaded(game: &mut super::Game<'_>) {
    // The write is `level_set_block`'s, which an authoritative server only takes.
    game.options.dedicated = Some(Vec::new());
    game.world.chunks.insert(
        (0, 0),
        std::sync::Arc::new(horizon_client::chunk::Chunk::empty(0, 0)),
    );
}

/// A bed written for a player gets its head (`setPlacedBy`).
#[test]
#[ignore = "daily"]
fn a_block_placed_as_a_player_runs_set_placed_by() {
    with_guests(|game| {
        loaded(game);
        let b = game.player(13).unwrap();
        let level = game.level(game.dim.id()).unwrap();
        let bed = game
            .pack
            .assets
            .registry
            .default_state("minecraft:red_bed")
            .unwrap();
        let api_bed = api_state(game, "minecraft:red_bed");
        assert_eq!(
            b.place_block(game, level, [2, 70, 2], api_bed, true),
            Ok(())
        );
        assert_eq!(game.world.block(2, 70, 2), bed);
        let head = game.world.block(2, 70, 1);
        let facts = game.res.facts();
        assert_eq!(
            facts.get(head).name,
            facts.get(bed).name,
            "the head was placed"
        );
    });
}

/// Each refusal is its own name and writes nothing.
#[test]
#[ignore = "daily"]
fn each_place_block_refusal_has_its_own_name_and_writes_nothing() {
    with_guests(|game| {
        loaded(game);
        let b = game.player(13).unwrap();
        let level = game.level(game.dim.id()).unwrap();
        let stone = api_state(game, "minecraft:stone");
        let empty = game.world.block(3, 70, 3);
        let at = [2, 70, 2];
        assert_eq!(b.place_block(game, level, at, stone, false), Ok(()));
        assert_eq!(
            b.place_block(game, level, at, stone, false),
            Err(Refusal::Unchanged),
            "stone already stands there"
        );
        for pos in [[2, 400, 2], [2, -100, 2], [30_000_000, 70, 2]] {
            assert_eq!(
                b.place_block(game, level, pos, stone, true),
                Err(Refusal::OutOfWorld { pos })
            );
        }
        let far = [1600, 70, 1600];
        assert_eq!(
            b.place_block(game, level, far, stone, true),
            Err(Refusal::NotLoaded { pos: far })
        );
        // A mod cannot make a state the world lacks; the game's own check names one.
        let nothing = horizon_world::registry::BlockStateId(u32::MAX);
        assert_eq!(
            game.player_place_block(b, level, [3, 70, 3], nothing, true),
            Err(Refusal::UnknownState)
        );
        let old =
            mod_api::LevelRef::new(WorldEpoch::new(level.epoch().get() + 1), level.dimension());
        assert_eq!(
            b.place_block(game, old, [3, 70, 3], stone, true),
            Err(Refusal::StaleLevel)
        );
        let gone = mod_api::__private::game::player_ref(
            EntityRef::new(
                WorldEpoch::new(b.entity().epoch().get() + 1),
                b.entity().id(),
            ),
            b.uuid(),
        );
        assert_eq!(
            gone.place_block(game, level, [3, 70, 3], stone, true),
            Err(Refusal::Stale)
        );
        assert_eq!(game.world.block(3, 70, 3), empty, "nothing written");
        game.lan
            .as_mut()
            .unwrap()
            .hub
            .update_guest(13, |g| g.dead = true)
            .unwrap();
        assert_eq!(
            b.place_block(game, level, [3, 70, 3], stone, true),
            Err(Refusal::Dead)
        );
        assert_eq!(game.world.block(3, 70, 3), empty, "nothing written");
    });
}

/// A level that is open but is not the one the player is in is `OtherLevel`.
#[test]
#[ignore = "daily"]
fn another_level_is_not_where_the_player_is() {
    with_guests(|game| {
        loaded(game);
        let b = game.player(13).unwrap();
        let overworld = game.level("minecraft:overworld").unwrap();
        let stone = api_state(game, "minecraft:stone");
        game.enter_level(super::Dim::Nether).unwrap();
        assert_eq!(
            b.place_block(game, overworld, [2, 70, 2], stone, true),
            Err(Refusal::OtherLevel)
        );
    });
}

/// On a client it is `Client`.
#[test]
#[ignore = "daily"]
fn a_client_cannot_place_a_block_as_a_player() {
    with_client_game(|game| {
        let level = mod_api::LevelRef::new(WorldEpoch::new(0), game.dim.key());
        let ghost = mod_api::__private::game::player_ref(EntityRef::new(WorldEpoch::new(0), 1), 1);
        let stone = api_state(game, "minecraft:stone");
        assert_eq!(
            ghost.place_block(game, level, [2, 70, 2], stone, true),
            Err(Refusal::Client)
        );
    });
}

/// A block already written gets its `setPlacedBy` step with no player and no stack, so a
/// bed's foot grows its head; air, an unloaded position and a stale level are refused.
#[test]
#[ignore = "daily"]
fn level_set_placed_by_runs_the_blocks_step_on_a_written_block() {
    use mod_api::StackWriteError;
    with_guests(|game| {
        loaded(game);
        let level = game.level(game.dim.id()).unwrap();
        let bed = game
            .pack
            .assets
            .registry
            .default_state("minecraft:red_bed")
            .unwrap();
        // Written alone: `level_set_block` runs no `setPlacedBy`.
        let flags = mod_api::BlockUpdateFlags::NEIGHBORS | mod_api::BlockUpdateFlags::CLIENTS;
        assert_eq!(game.level_set_block(level, [2, 70, 2], bed, flags), Ok(true));
        let air = game.world.block(2, 70, 1);
        assert_eq!(
            game.res.facts().get(air).name.as_ref(),
            "minecraft:air",
            "the head is not there yet"
        );
        assert_eq!(level.set_placed_by(game, [2, 70, 2], None), Ok(true));
        let head = game.world.block(2, 70, 1);
        let facts = game.res.facts();
        assert_eq!(facts.get(head).name, facts.get(bed).name, "the head follows");
        assert_eq!(
            level.set_placed_by(game, [6, 70, 6], None),
            Ok(false),
            "air has no setPlacedBy"
        );
        assert_eq!(
            level.set_placed_by(game, [1600, 70, 1600], None),
            Ok(false),
            "an unloaded position is refused"
        );
        let stale =
            mod_api::LevelRef::new(mod_api::WorldEpoch::new(level.epoch().get() + 1), level.dimension());
        assert_eq!(
            stale.set_placed_by(game, [2, 70, 2], None),
            Err(StackWriteError::Unavailable)
        );
    });
}

/// `living_set_sprinting` writes a guest's own sprint flag, which `is_sprinting` reads back.
#[test]
#[ignore = "daily"]
fn living_set_sprinting_writes_a_guests_body() {
    with_guests(|game| {
        let player = game.player(13).unwrap();
        let living = game.living(player.entity()).unwrap();
        let body = horizon_client::motion::PlayerMotion::new(
            game.motion,
            horizon_core::geometry::Vec3::new(3.0, 64.0, 5.0),
        )
        .unwrap();
        game.lan
            .as_mut()
            .unwrap()
            .hub
            .update_guest(13, |g| g.motion = Some(Box::new(body)))
            .unwrap();
        assert!(game.living_set_sprinting(living, true));
        assert_eq!(game.entity_is_sprinting(player.entity()), Some(true));
        assert!(game.living_set_sprinting(living, false));
        assert_eq!(game.entity_is_sprinting(player.entity()), Some(false));
    });
}

/// `level_play_sound_except` queues a sound for everyone but the player named; the player
/// must be one the game knows.
#[test]
#[ignore = "daily"]
fn level_play_sound_except_is_queued_with_and_without_a_player() {
    with_guests(|game| {
        loaded(game);
        let level = game.level(game.dim.id()).unwrap();
        let guest = game.player(13).unwrap();
        let at = [1.0, 70.0, 1.0];
        for except in [None, Some(guest)] {
            assert!(level.play_sound_except(
                game,
                "minecraft:block.stone.break",
                at,
                mod_api::SoundSource::Blocks,
                1.0,
                1.0,
                except,
            ));
        }
        let stale = mod_api::__private::game::player_ref(
            mod_api::EntityRef::new(
                mod_api::WorldEpoch::new(guest.entity().epoch().get() + 1),
                guest.entity().id(),
            ),
            guest.uuid(),
        );
        assert!(!level.play_sound_except(
            game,
            "minecraft:block.stone.break",
            at,
            mod_api::SoundSource::Blocks,
            1.0,
            1.0,
            Some(stale),
        ));
    });
}

/// `entity_set_fire_immunity` holds a guest's body fire immune (its fire resistance with it),
/// survives an effect rebuild of the status, ends cleanly and refuses a stale handle.
#[test]
#[ignore = "daily"]
fn entity_set_fire_immunity_holds_a_guests_body() {
    with_guests(|game| {
        let player = game.player(13).unwrap();
        let body = horizon_client::motion::PlayerMotion::new(
            game.motion,
            horizon_core::geometry::Vec3::new(3.0, 64.0, 5.0),
        )
        .unwrap();
        game.lan
            .as_mut()
            .unwrap()
            .hub
            .update_guest(13, |g| g.motion = Some(Box::new(body)))
            .unwrap();
        let state = |game: &super::Game<'_>| {
            let m = game.command_guest(13).unwrap().motion.as_deref().unwrap();
            (m.mod_fire_immune, m.status.fire_resistance)
        };
        assert_eq!(state(game), (false, false));
        assert!(game.entity_set_fire_immunity(player.entity(), true));
        assert_eq!(state(game), (true, true));
        assert!(game.entity_set_fire_immunity(player.entity(), false));
        assert_eq!(state(game), (false, false), "no effect: back to none");
        let stale = mod_api::EntityRef::new(
            mod_api::WorldEpoch::new(player.entity().epoch().get() + 1),
            player.entity().id(),
        );
        assert!(!game.entity_set_fire_immunity(stale, true));
    });
}
