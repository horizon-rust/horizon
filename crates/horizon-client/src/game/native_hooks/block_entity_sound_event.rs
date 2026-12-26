use super::*;

impl Game<'_> {
    /// Fire block_entity_sound_event for the block entity at pos.
    pub(in crate::game) fn native_block_entity_sound_event(
        &mut self,
        entity: mod_api::BlockEntityRef,
        pos: [i32; 3],
        level: mod_api::LevelRef,
        sound_type: mod_api::SoundType,
    ) {
        self.fire_block_entity_sound_event(entity, pos, level, sound_type);
    }
}
