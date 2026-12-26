use super::*;

impl Game<'_> {
    /// Fire block_entity_property_changed for the block entity at pos whose property changed.
    pub(in crate::game) fn native_block_entity_property_changed(
        &mut self,
        entity: mod_api::BlockEntityRef,
        pos: [i32; 3],
        level: mod_api::LevelRef,
        property_name: String,
        old_value: mod_api::PropertyValue,
        new_value: mod_api::PropertyValue,
    ) {
        self.fire_block_entity_property_changed(entity, pos, level, property_name, old_value, new_value);
    }
}
