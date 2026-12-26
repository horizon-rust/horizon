use super::*;

impl Game<'_> {
    /// Fire block_entity_item_extract_request for the machine at pos supplying item extraction.
    pub(in crate::game) fn native_block_entity_item_extract_request(
        &mut self,
        machine: mod_api::BlockEntityRef,
        pos: [i32; 3],
        level: mod_api::LevelRef,
        item: mod_api::ItemStack,
        amount: u32,
    ) {
        self.fire_block_entity_item_extract_request(machine, pos, level, item, amount);
    }
}
