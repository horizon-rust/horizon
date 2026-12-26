//! The `block_entity_fluid_arrival` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// Fluid has arrived at the mod block entity `entity` at `pos` in `level`
    /// from a pipe network. `fluid` is the fluid type, `amount` is the amount
    /// arrived. Fires on the server when a fluid pipe delivers fluid to a
    /// machine's input tank. `entity` is read-only; use
    /// `native_block_entity_fluid_insert` to perform the insertion.
    #[hook(
        side = "server",
        contract = "listen",
        scope = "block_entity",
        key = "entity",
        neoforge = "none (vanilla FluidHandler has no arrival event; NeoForge adds no extension)"
    )]
    fn block_entity_fluid_arrival(
        entity: BlockEntityRef,
        pos: [i32; 3],
        level: LevelRef,
        fluid: FluidResource,
        amount: u32,
    );
}
