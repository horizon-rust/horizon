use super::*;

/// The hook points. Each does nothing in Horizon.
impl Game<'_> {
    /// `BlockBehaviour.getCloneItemStack`, asked by
    /// `ServerGamePacketListenerImpl.handlePickItemFromBlock`. `include_data`
    /// is true for a creative player picking with Ctrl. `player` is the
    /// requesting player, readable through the read-only host. Leave `stack`
    /// unset to keep the game's item. Creative breaking, such as a beehive's
    /// `playerWillDestroy`, does not ask this query. Server-side.
    #[inline(always)]
    pub(in crate::game) fn native_clone_item_stack(
        &self,
        call: super::fire::CloneItemStackCall<'_>,
    ) {
        self.fire_clone_item_stack(call);
    }

    /// Ask the block's `clone_item_stack` parts for a replacement pick stack
    /// on behalf of the acting player, returning `None` when no player is
    /// resolved or no part replaces the block's item.
    pub(in crate::game) fn clone_item_stack_replacement(
        &self,
        pos: [i32; 3],
        state: BlockStateId,
        include_data: bool,
    ) -> Option<ItemStack> {
        let player = self.native_acting_player()?;
        let mut replacement = None;
        self.native_clone_item_stack(super::fire::CloneItemStackCall {
            dimension: self.dim.level(),
            pos: BlockPos::new(pos[0], pos[1], pos[2]),
            block: &self.res.facts().get(state).name,
            state,
            include_data,
            player,
            stack: &mut replacement,
        });
        replacement
    }
}
