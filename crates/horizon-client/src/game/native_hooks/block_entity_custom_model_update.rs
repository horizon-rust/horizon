use super::*;

impl Game<'_> {
    /// Fire block_entity_custom_model_update for the block entity at pos.
    pub(in crate::game) fn native_block_entity_custom_model_update(
        &mut self,
        entity: mod_api::BlockEntityRef,
        pos: [i32; 3],
        level: mod_api::LevelRef,
        model_data: mod_api::CustomModelData,
    ) {
        self.fire_block_entity_custom_model_update(entity, pos, level, model_data);
    }
}
