//! The `block_entity_shape` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// The shape of one position of a block whose declaration sets `dynamic_shape` (`Block.getShape`,
    /// `getCollisionShape` and `getInteractionShape` when they read the block entity). `kind` says
    /// which one is asked: the selection outline, the collision, or the ray-face override. `nbt`
    /// is the block entity's data as this side has it: the saved compound on the server (and in
    /// a single-player world), the last update tag merged into the client's copy on a client;
    /// None when the position has no block entity yet (a client before its first chunk packet,
    /// the moment between placing a block and creating its entity). Set `shape` to the boxes,
    /// `[min_x, min_y, min_z, max_x, max_y, max_z]` in block units (0 to 1; a box may reach out
    /// of the cell as vanilla allows), at most 64; an empty list is an empty shape. Leave it None
    /// to use the shape the block declares for the state. The game asks once per position when
    /// the state or the block entity's data changes, on the tick that changed it, and keeps the
    /// answer: the physics of both sides, the selection and the ray tests then read the same
    /// boxes, so answer from `nbt`, `state` and `pos` alone and give the same boxes on every
    /// side. A box list that is not finite, inverted or longer than 64 is refused with a warning
    /// and the declared shape is used. With no part attached to the state, or the flag unset, the
    /// cost is nothing. Diverges from upstream: new hook.
    #[hook(
        side = "both",
        contract = "replace",
        out = "shape",
        scope = "block",
        key = "state",
        host = "read",
        neoforge = "none (NeoForge mods override Block.getShape in a mixin and read the block entity there)"
    )]
    fn block_entity_shape(
        pos: BlockPos,
        state: BlockState,
        kind: BlockEntityShapeKind,
        nbt: Option<&Compound>,
        shape: &mut Option<Vec<[f64; 6]>>,
    );
}
