//! The `block_entity_progress_tick` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// The mod block entity `entity` at `pos` in `level` has made progress.
    /// `progress` is the current progress value (0-100), `max_progress` is the maximum.
    /// Fires on the server every N ticks for machines with progress bars
    /// (furnaces, macerators, extractors). `entity` is read-only.
    #[hook(
        side = "server",
        contract = "listen",
        scope = "block_entity",
        key = "entity",
        neoforge = "none (vanilla BlockEntity has no progress tick event; NeoForge adds no extension)"
    )]
    fn block_entity_progress_tick(
        entity: BlockEntityRef,
        pos: [i32; 3],
        level: LevelRef,
        progress: u32,
        max_progress: u32,
    );
}
