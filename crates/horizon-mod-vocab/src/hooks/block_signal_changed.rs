//! The `block_signal_changed` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// The redstone signal at `pos` in `level` has changed. `old_signal` is
    /// the previous signal level (0-15), `new_signal` is the new signal level.
    /// Fires on the server when a redstone signal changes at a block.
    /// `pos` and `level` are read-only.
    #[hook(
        side = "server",
        contract = "listen",
        scope = "block",
        key = "block_state",
        neoforge = "none (vanilla Block has no signal change event; NeoForge adds no extension)"
    )]
    fn block_signal_changed(
        block_state: BlockState,
        level: LevelRef,
        pos: [i32; 3],
        old_signal: u8,
        new_signal: u8,
    );
}
