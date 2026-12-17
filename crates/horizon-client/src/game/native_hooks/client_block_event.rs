use super::*;

impl Game<'_> {
    /// `ClientPacketListener.handleBlockEvent(pos, block, id, param)` is about to run: the mods hear it first.
    /// Client-side.
    pub(in crate::game) fn native_client_block_event(&self, pos: [i32; 3], id: i32, param: i32) {
        self.fire_client_block_event(pos, id, param);
    }
}
