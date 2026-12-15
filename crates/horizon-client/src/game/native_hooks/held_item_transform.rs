use super::*;

impl Game<'_> {
    /// `ItemInHandLayer.renderArmWithItem` has translated to the hand: a mod may turn or move the
    /// item that is about to be drawn (`transform`, row-major 3x4, in blocks, identity on entry).
    /// Client-side.
    pub(in crate::game) fn native_held_item_transform(
        &self,
        entity_id: u32,
        right_arm: bool,
        stack: &mod_api::ItemStack,
        humanoid: &mod_api::HumanoidRenderState<'_>,
        transform: &mut [f32; 12],
    ) {
        self.fire_held_item_transform(entity_id, right_arm, stack, humanoid, transform);
    }
}
