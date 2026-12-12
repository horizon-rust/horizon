use super::*;

impl Game<'_> {
    /// The share of the block `state` at `pos` one tick of `player`'s dig breaks, when a block
    /// part answers (`BlockBehaviour.getDestroyProgress`, overridden per block).
    pub(in crate::game) fn native_destroy_progress(
        &mut self,
        player: u32,
        pos: [i32; 3],
        state: BlockStateId,
        progress: &mut Option<f32>,
    ) {
        self.fire_destroy_progress(player, pos, state, progress);
    }
}
