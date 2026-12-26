use super::*;

impl Game<'_> {
    /// Fire block_signal_changed for the block at pos whose signal changed.
    pub(in crate::game) fn native_block_signal_changed(
        &mut self,
        block: mod_api::BlockState,
        pos: [i32; 3],
        level: mod_api::LevelRef,
        old_signal: u8,
        new_signal: u8,
    ) {
        self.fire_block_signal_changed(block, pos, level, old_signal, new_signal);
    }
}
