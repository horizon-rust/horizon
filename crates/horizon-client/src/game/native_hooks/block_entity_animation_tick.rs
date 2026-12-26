use super::*;

impl Game<'_> {
    /// Fire block_entity_animation_tick for the mod block entity at pos.
    pub(in crate::game) fn native_block_entity_animation_tick(
        &mut self,
        entity: mod_api::BlockEntityRef,
        pos: [i32; 3],
        level: mod_api::LevelRef,
        animation_progress: u32,
    ) {
        self.fire_block_entity_animation_tick(entity, pos, level, animation_progress);
    }
}
