use super::*;

impl Game<'_> {
    /// Fire block_entity_progress_tick for the mod block entity at pos.
    pub(in crate::game) fn native_block_entity_progress_tick(
        &mut self,
        entity: mod_api::BlockEntityRef,
        pos: [i32; 3],
        level: mod_api::LevelRef,
        progress: u32,
        max_progress: u32,
    ) {
        self.fire_block_entity_progress_tick(entity, pos, level, progress, max_progress);
    }
}
