use super::*;

impl Game<'_> {
    /// Fire block_entity_energy_arrival for the machine at pos receiving energy.
    pub(in crate::game) fn native_block_entity_energy_arrival(
        &mut self,
        machine: mod_api::BlockEntityRef,
        pos: [i32; 3],
        level: mod_api::LevelRef,
        energy_amount: u32,
    ) {
        self.fire_block_entity_energy_arrival(machine, pos, level, energy_amount);
    }
}
