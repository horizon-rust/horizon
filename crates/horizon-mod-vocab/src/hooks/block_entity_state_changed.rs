//! The `block_entity_state_changed` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// The mod block entity `entity` at `pos` in `level` has changed state.
    /// `from_state` is the previous state id, `to_state` is the new state id.
    /// Fires on the server when a machine transitions between states
    /// (idle → processing → complete). `entity` is read-only; use
    /// `native_block_entity_set_state` to change it.
    #[hook(
        side = "server",
        contract = "listen",
        scope = "block_entity",
        key = "entity",
        neoforge = "none (vanilla BlockEntity has no state change event; NeoForge adds no extension)"
    )]
    fn block_entity_state_changed(
        entity: BlockEntityRef,
        pos: [i32; 3],
        level: LevelRef,
        from_state: u32,
        to_state: u32,
    );
}
