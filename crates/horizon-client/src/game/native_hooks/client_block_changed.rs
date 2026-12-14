use super::*;

impl Game<'_> {
    /// A changed state in a loaded column of the client level, after the write.
    pub(in crate::game) fn native_client_block_changed(
        &self,
        dimension: &str,
        pos: BlockPos,
        old: BlockStateId,
        new: BlockStateId,
        predicted: bool,
    ) {
        self.fire_client_block_changed(dimension, pos, old, new, predicted);
    }

    pub(in crate::game) fn client_block_changed(
        &self,
        pos: BlockPos,
        old: BlockStateId,
        new: BlockStateId,
        predicted: bool,
    ) {
        if let Some(dimension) = self.remote.as_ref().and_then(|r| r.heard_level.as_deref()) {
            self.native_client_block_changed(dimension, pos, old, new, predicted);
        }
    }
}
