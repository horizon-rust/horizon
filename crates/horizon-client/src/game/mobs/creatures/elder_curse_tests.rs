//! `MobEffectUtil.addEffectToPlayersAround` around an elder guardian's curse:
//! vanilla's `GameType.isSurvival` covers survival and adventure, so only
//! creative and spectator are spared, and never a player allied to the elder.
use crate::game::native_entity_refs::tests::bind_local_player;
use crate::game::native_machines::tests::server_game;
use horizon_client::{command::args::GameMode, mobs::Mob, motion::PlayerMotion, save::uuid_text};
use horizon_core::geometry::Vec3;

const ELDER_UUID: [i32; 4] = [10, 20, 30, 40];
const PLAYER_NAME: &str = "ElderTester";

/// A survival player at the origin, an elder guardian (id 9) beside them.
fn scene() -> (crate::game::Game<'static>, u32) {
    let mut game = server_game();
    game.player = Some(PlayerMotion::new(game.motion, Vec3::ZERO).unwrap());
    bind_local_player(&mut game, 7, 7);
    game.lan_acting_name = Some(PLAYER_NAME.into());
    game.lan_acting_permission = Some(4);
    game.set_game_mode(GameMode::Survival);
    let elder = game
        .res
        .mob_types()
        .get("minecraft:elder_guardian")
        .unwrap()
        .clone();
    game.mobs.push(Mob::new(9, elder, Vec3::ZERO, 0.0));
    game.persist.uuids.insert(9, ELDER_UUID);
    (game, 9)
}

fn cursed(game: &mut crate::game::Game<'_>, elder: u32) -> bool {
    game.elder_curse_player(elder, [0.0, 0.0, 0.0], false)
}

#[test]
#[ignore = "daily"]
fn the_elder_curse_spares_creative_spectator_and_allied_players() {
    let (mut game, elder) = scene();
    // Survival, no teams: cursed (mining fatigue III).
    assert!(cursed(&mut game, elder), "survival enemy is cursed");
    assert!(
        game.potions.effects.get("mining_fatigue").is_some(),
        "mining fatigue applied"
    );

    // Adventure: vanilla's `GameType.isSurvival` covers adventure too, so
    // the player is cursed; only creative and spectator are spared.
    game.potions.effects.clear();
    game.set_game_mode(GameMode::Adventure);
    assert!(cursed(&mut game, elder), "adventure player is cursed");
    assert!(game.potions.effects.get("mining_fatigue").is_some());

    game.potions.effects.clear();
    game.set_game_mode(GameMode::Creative);
    assert!(!cursed(&mut game, elder), "creative player is not cursed");
    assert!(game.potions.effects.get("mining_fatigue").is_none());

    game.set_game_mode(GameMode::Spectator);
    assert!(!cursed(&mut game, elder), "spectator player is not cursed");
    assert!(game.potions.effects.get("mining_fatigue").is_none());

    // Survival on the elder's team: `!isAlliedTo` spares the player.
    game.set_game_mode(GameMode::Survival);
    game.score.board.add_team("red");
    game.score.board.add_to_team(PLAYER_NAME, "red");
    game.score.board.add_to_team(&uuid_text(ELDER_UUID), "red");
    assert!(!cursed(&mut game, elder), "same-team player is not cursed");
    assert!(game.potions.effects.get("mining_fatigue").is_none());

    // Survival on an enemy team: cursed again.
    game.score.board.add_team("blue");
    game.score.board.add_to_team(&uuid_text(ELDER_UUID), "blue");
    assert!(cursed(&mut game, elder), "enemy-team player is cursed");
    assert!(game.potions.effects.get("mining_fatigue").is_some());
}
