//! The `block_entity_energy_arrival` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// Energy has arrived at the mod block entity `entity` at `pos` in `level`
    /// from a cable network. `amount` is the amount arrived. Fires on the
    /// server when an energy cable delivers energy to a machine's battery.
    /// `entity` is read-only; use `native_block_entity_energy_insert` to
    /// perform the insertion.
    #[hook(
        side = "server",
        contract = "listen",
        scope = "block_entity",
        key = "entity",
        neoforge = "none (vanilla EnergyHandler has no arrival event; NeoForge adds no extension)"
    )]
    fn block_entity_energy_arrival(
        entity: BlockEntityRef,
        pos: [i32; 3],
        level: LevelRef,
        amount: u32,
    );
}
