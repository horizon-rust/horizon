use super::*;

impl Game<'_> {
    /// Fire block_entity_particle_effect for the block entity at pos.
    pub(in crate::game) fn native_block_entity_particle_effect(
        &mut self,
        entity: mod_api::BlockEntityRef,
        pos: [i32; 3],
        level: mod_api::LevelRef,
        particle_type: mod_api::ParticleType,
    ) {
        self.fire_block_entity_particle_effect(entity, pos, level, particle_type);
    }
}
