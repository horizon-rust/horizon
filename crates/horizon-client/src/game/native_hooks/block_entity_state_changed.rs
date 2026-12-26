use super::*;

impl Game<'_> {
    /// Fire block_entity_state_changed for the block entity at pos.
    pub(in crate::game) fn native_block_entity_state_changed(
        &mut self,
        entity: mod_api::BlockEntityRef,
        pos: [i32; 3],
        level: mod_api::LevelRef,
        old_state: mod_api::BlockStateRecord,
        new_state: mod_api::BlockStateRecord,
    ) {
        self.fire_block_entity_state_changed(entity, pos, level, old_state, new_state);
    }
}
