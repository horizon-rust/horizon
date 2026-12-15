use super::*;

/// The hook points. Each does nothing in Horizon.
impl Game<'_> {
    /// Before an actual connection is discarded, not on a dimension change.
    /// NeoForge's `ClientPlayerNetworkEvent.LoggingOut`, told here after
    /// `native_client_level_unload` and only when a connection ends.
    pub(in crate::game) fn native_client_disconnecting(&self) {
        self.fire_client_disconnecting();
    }
    /// The post chains mods draw over the world this frame for the local player effects
    /// (the player_post_effects hook): they push chain ids into chains.
    pub(in crate::game) fn native_player_post_effects(
        &self,
        effects: &[String],
        amplifiers: &[i32],
        durations: &[i32],
        chains: &mut Vec<String>,
    ) {
        self.fire_player_post_effects(effects, amplifiers, durations, chains);
    }
    /// The normal menu blur request, before finite/range validation. None disables it.
    pub(in crate::game) fn native_menu_background(&self, radius: &mut Option<f32>) {
        self.fire_menu_background(radius);
    }
    /// The client reads this once, before any world or server can populate chat.
    pub(in crate::game) fn native_chat_history_capacity(
        &self,
        vanilla: u32,
        capacity: &mut Option<u32>,
    ) {
        self.fire_chat_history_capacity(vanilla, capacity);
    }
}
