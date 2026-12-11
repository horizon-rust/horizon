//! Client crack state belongs to one level and expires independently of new updates.
use super::Game;

impl Game<'_> {
    pub(super) fn expire_client_cracks(&mut self) {
        // `ClientLevel.removeBlockBreakingProgress`: only every 20th tick,
        // when the game time is a multiple of 20, entries older than 400
        // ticks are dropped -- so a stale crack can linger up to 19 ticks
        // past 400, as vanilla draws it.
        let now = self.world.game_time;
        if now % 20 != 0 {
            return;
        }
        self.destroying
            .retain(|_, crack| now.saturating_sub(crack.2) <= 400);
    }

    pub(super) fn reset_client_world(&mut self, seed: i64) {
        self.destroying.clear();
        self.world = Game::world_for_mods(self.res.facts().air, seed);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "daily"]
    fn client_cracks_clear_expire_and_do_not_cross_worlds() {
        super::super::native_entity_refs::tests::with_client_game(|game| {
            let t0 = game.world.game_time;
            game.destroy_block_progress(-10, [1, 64, 1], 4);
            game.destroy_block_progress(-11, [2, 64, 1], 9);
            assert_eq!(game.destroying.len(), 2);
            game.destroy_block_progress(-10, [1, 64, 1], -1);
            assert!(!game.destroying.contains_key(&-10));
            assert!(game.destroying.contains_key(&-11));
            // Vanilla sweeps stale cracks only when the game time is a
            // multiple of 20: past 400 ticks old but before that sweep the
            // crack is still drawn, and the sweep tick drops it.
            let stale = t0 + 401;
            let sweep = stale + (20 - stale % 20) % 20;
            game.world.game_time = sweep - 1;
            game.tick().unwrap();
            assert!(
                game.destroying.contains_key(&-11),
                "not swept until a multiple-of-20 game time"
            );
            game.world.game_time = sweep;
            game.tick().unwrap();
            assert!(game.destroying.is_empty());
            game.destroy_block_progress(-11, [2, 64, 1], 3);
            game.reset_client_world(0);
            assert!(game.destroying.is_empty());
        });
    }
}
