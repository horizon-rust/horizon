use super::*;

impl Game<'_> {
    /// Fire block_entity_fluid_arrival for the tank at pos receiving fluid.
    pub(in crate::game) fn native_block_entity_fluid_arrival(
        &mut self,
        tank: mod_api::BlockEntityRef,
        pos: [i32; 3],
        level: mod_api::LevelRef,
        fluid_resource: mod_api::FluidResource,
        amount: u32,
    ) {
        self.fire_block_entity_fluid_arrival(tank, pos, level, fluid_resource, amount);
    }
}
