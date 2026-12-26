//! The `block_entity_neighbor_changed` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// The block at `pos` in `level` has changed state.
    /// `old_state` is the previous block state, `new_state` is the new block state.
    /// Fires on the server when a block adjacent to a mod machine changes.
    /// `pos` and `level` are read-only.
    #[hook(
        side = "server",
        contract = "listen",
        scope = "block_entity",
        key = "block_entity_ref",
        neoforge = "none (vanilla Level has no neighbor change event for block entities; NeoForge adds no extension)"
    )]
    fn block_entity_neighbor_changed(
        block_entity_ref: BlockEntityRef,
        level: LevelRef,
        pos: [i32; 3],
        old_state: BlockStateRecord,
        new_state: BlockStateRecord,
    );
}
