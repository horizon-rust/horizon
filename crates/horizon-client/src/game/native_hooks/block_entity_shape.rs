use super::*;

impl Game<'_> {
    /// `Block.getShape`, `getCollisionShape` and `getInteractionShape` of a block whose shapes
    /// come from its block entity: the parts of `state` may set `shape` to the boxes of `kind`
    /// at `pos`, read from the block entity's data `nbt`. None keeps the declared shape.
    /// Asked by `sync_dynamic_shapes` when the state or the data changed, never from inside
    /// physics, so both sides read the same stored answer.
    #[inline(always)]
    pub(in crate::game) fn native_block_entity_shape(
        &self,
        call: super::fire::BlockEntityShapeCall<'_>,
    ) {
        self.fire_block_entity_shape(call);
    }
}
