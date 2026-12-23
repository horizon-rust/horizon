//! `SpreadPlayersCommand.getNumberOfTeams` and `setPlayerPositions` key every
//! `Player` by `getTeam()`: a server's other players count by their team as
//! the player running the command does (#20669).
use super::*;
use crate::game::native_guest_turn_tests::with_guests;
use horizon_client::chunk::Chunk;
use horizon_core::position::ChunkPos;

#[test]
#[ignore = "daily"]
fn respect_teams_spreads_a_guest_with_its_team() {
    with_guests(|game| {
        game.build_registries();
        game.set_allow_commands(true);
        game.world
            .chunks
            .insert((0, 0), std::sync::Arc::new(Chunk::empty(0, 0)));
        game.block_ticks
            .add_empty_chunk(ChunkPos::new(0, 0))
            .unwrap();
        for command in [
            "forceload add 0 0",
            "fill 0 63 0 15 63 15 stone",
            "team add red",
            "team join red @a",
        ] {
            assert!(game.run_command(command), "{command}");
        }
        game.chat_capture = Some(Vec::new());
        assert!(game.run_command("spreadplayers 8 8 0 2 true @a"));
        let lines = game.chat_capture.take().unwrap();
        let line = lines
            .iter()
            .find(|l| l.translation_key() == Some("commands.spreadplayers.success.teams"))
            .unwrap_or_else(|| panic!("no spreadplayers reply in {lines:?}"));
        // Both players are on red: one team, one position.
        let teams = &line.component()["with"][0];
        assert_eq!(teams, 1, "{}", line.component());
        let first = game.target_position(Target::Guest(12)).unwrap();
        let second = game.target_position(Target::Guest(13)).unwrap();
        assert_eq!([first[0], first[2]], [second[0], second[2]]);
        assert_ne!([first[0], first[2]], [3.0, 5.0], "they were moved");
    });
}
