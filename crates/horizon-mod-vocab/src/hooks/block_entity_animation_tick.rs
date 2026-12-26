//! The `block_entity_animation_tick` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// The mod block entity `entity` at `pos` in `level` has ticked for animation.
    /// `tick` is the current animation frame (0-based). Fires on the client
    /// every client tick for animated machine parts (rotating gears, pistons,
    /// conveyor belts). `entity` is read-only.
    #[hook(
        side = "client",
        contract = "listen",
        scope = "block_entity",
        key = "entity",
        neoforge = "none (vanilla BlockEntity has no animation tick event; NeoForge adds no extension)"
    )]
    fn block_entity_animation_tick(
        entity: BlockEntityRef,
        pos: [i32; 3],
        level: LevelRef,
        tick: u32,
    );
}
