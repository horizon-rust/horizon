//! `player_open_sign_editor`: the sign editor for a mod block entity (Supplementaries' sign posts).
use super::Game;
use mod_api::PlayerRef;

impl Game<'_> {
    /// Opens the sign editor, with `lines`, on the mod block entity at `pos` for `player`, the player
    /// whose action runs (a block use, an item use). The text they write comes back through the
    /// `sign_changed` hook. False for a client, any other player, or a block entity that is not a
    /// mod's or is being edited by someone else.
    pub(super) fn player_open_sign_editor(
        &mut self,
        player: PlayerRef,
        pos: [i32; 3],
        front: bool,
        lines: Vec<String>,
    ) -> bool {
        if !self.is_logical_server()
            || self.native_lifecycle.epoch() != Some(player.entity().epoch())
            || self.native_acting_player() != Some(player)
        {
            return false;
        }
        self.open_mod_sign_editor(pos, front, &lines)
    }
}
