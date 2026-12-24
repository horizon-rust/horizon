use super::Game;

impl Game<'_> {
    /// The local player's move for this tick is made and the server not told yet. What a mod
    /// moves here (`move_local_player_by`) steps and splashes as the tick's own move does.
    pub(in crate::game) fn observe_local_player_moved(&mut self) {
        if !mod_api::__private::enabled_listened(mod_api::HookId::LocalPlayerMoved) {
            return;
        }
        let Some(player) = self.local_player() else {
            return;
        };
        self.native_local_player_moved(mod_api::__private::LocalPlayerMovedCall { player });
        if let Some(player) = &mut self.player {
            let events = std::mem::take(&mut player.events);
            self.play_remote_motion_events(events);
        }
    }

    pub(in crate::game) fn native_local_player_moved(
        &mut self,
        call: mod_api::__private::LocalPlayerMovedCall,
    ) {
        self.fire_local_player_moved(call);
    }
}
