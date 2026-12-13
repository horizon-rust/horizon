use super::*;

/// The hook points. Each does nothing in Horizon.
impl Game<'_> {
    /// A player's break removed the block `state` from `pos`:
    /// `ServerPlayerGameMode.destroyBlock`'s `Block.destroy` call on the server
    /// once `Level.removeBlock` succeeded (with `state` and `block_entity` read
    /// just before the removal), or `MultiPlayerGameMode.destroyBlock`'s
    /// `Block.destroy` call on the breaking client once the predicted removal
    /// changed the block (with pre-removal `state` and `block_entity` none).
    pub(in crate::game) fn native_player_destroyed_block(
        &mut self,
        pos: [i32; 3],
        state: BlockStateId,
        block_entity: Option<Compound>,
    ) {
        self.fire_player_destroyed_block(pos, state, block_entity);
    }
}
