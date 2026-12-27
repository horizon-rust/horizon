use crate::game::Game;
use horizon_client::{command::Context, text::Text};
use horizon_gameplay::commands::{forceload::ForceloadHost, host::R};

impl ForceloadHost for Game<'_> {
    fn dimension_id(&self) -> String {
        self.dim.id().to_string()
    }
    fn commanded_chunks(&self) -> Vec<(i32, i32)> {
        self.streaming.commanded().iter().copied().collect()
    }
    fn is_commanded(&self, key: (i32, i32)) -> bool {
        // Forced columns are stored ones: on an aliased level an alias names its stored column.
        let key = self.world.chunks.canonical(key);
        self.streaming.commanded().contains(&key)
    }
    fn command_failure(&mut self, message: Text) {
        Game::command_failure(self, message);
    }
    fn column_arg(&self, ctx: &Context, name: &str) -> R<[i32; 2]> {
        Game::column_arg(self, ctx, name)
    }
    fn clear_forced(&mut self) {
        self.streaming.clear_forced();
    }
    fn max_forced(&self) -> Option<usize> {
        Some(self.tick_guards.max_forced_chunks? as usize)
    }
    fn set_forced_loaded(&mut self, x: i32, z: i32, forced: bool) -> bool {
        // Kept by the world's stored column, whether or not streaming has its alias yet.
        let (x, z) = self.world.chunks.canonical((x, z));
        self.streaming
            .set_forced_loaded(&mut self.world, x, z, forced)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "daily"]
    fn forceload_stops_at_the_limit_only_when_it_is_set() {
        let mut resources = None;
        let mut game = crate::game::native_machines::tests::server_game(&mut resources);
        game.build_registries();
        game.set_allow_commands(true);
        // The test game loads no chunks itself; a forced one that is there already needs no load.
        for (x, z) in (0..=8).flat_map(|x| (0..=8).map(move |z| (x, z))) {
            let chunk = horizon_client::chunk::Chunk::empty(x, z);
            game.world.chunks.insert((x, z), std::sync::Arc::new(chunk));
        }
        let forced = |game: &crate::game::Game<'_>| game.streaming.commanded().len();
        assert!(game.run_command("forceload remove all"));
        assert_eq!(forced(&game), 0);
        // Vanilla: sixteen chunks twice.
        assert!(game.run_command("forceload add 0 0 63 63"));
        assert!(game.run_command("forceload add 64 0 127 63"));
        assert_eq!(forced(&game), 32);
        game.tick_guards.max_forced_chunks = Some(40);
        assert!(!game.run_command("forceload add 0 64 63 127"), "8 free");
        assert_eq!(forced(&game), 32, "none of a refused command's chunks");
        // Eight new ones among sixteen, the rest forced already.
        assert!(game.run_command("forceload add 0 32 63 95"));
        assert_eq!(forced(&game), 40);
        assert!(game.run_command("forceload remove 0 0 63 63"));
        assert!(game.run_command("forceload add 128 0"));
    }
}
