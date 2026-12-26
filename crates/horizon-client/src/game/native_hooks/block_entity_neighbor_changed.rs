use super::*;

impl Game<'_> {
    /// Fire block_entity_neighbor_changed for the block entity at pos whose neighbor changed state.
    pub(in crate::game) fn native_block_entity_neighbor_changed(
        &mut self,
        entity: mod_api::BlockEntityRef,
        level: mod_api::LevelRef,
        old_state: mod_api::BlockStateRecord,
        new_state: mod_api::BlockStateRecord,
    ) {
        self.fire_block_entity_neighbor_changed(entity, level, old_state, new_state);
    }
}
