use super::*;

impl Game<'_> {
    /// A right click on a block was taken: `state` is the block's state from before the use.
    /// Client-side.
    pub(in crate::game) fn native_client_block_used(
        &mut self,
        pos: [i32; 3],
        state: BlockStateId,
        hand: Hand,
        item: &str,
    ) {
        self.fire_client_block_used(pos, state, hand, item);
    }
}
