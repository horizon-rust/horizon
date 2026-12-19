use super::*;

/// The hook points. Each does nothing in Horizon.
impl Game<'_> {
    /// The block `state` at `pos` is dug as `destroy_as` when a mod sets it (see the hook's docs).
    #[inline(never)]
    pub(in crate::game) fn native_block_destroy_as(
        &self,
        pos: [i32; 3],
        state: BlockStateId,
        destroy_as: &mut Option<BlockStateId>,
        cancel: &mut bool,
    ) {
        self.fire_block_destroy_as(pos, state, destroy_as, cancel);
    }
}
