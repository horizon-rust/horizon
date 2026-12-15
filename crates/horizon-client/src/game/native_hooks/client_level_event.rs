use super::*;

impl Game<'_> {
    /// `LevelEventHandler.levelEvent(event, pos, data)` is about to play: the mods hear it first.
    /// Client-side.
    pub(in crate::game) fn native_client_level_event(&self, event: i32, pos: [i32; 3], data: i32) {
        self.fire_client_level_event(event, pos, data);
    }
}
