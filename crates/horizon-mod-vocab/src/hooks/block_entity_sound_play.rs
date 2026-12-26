//! The `block_entity_sound_play` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// The mod block entity `entity` at `pos` in `level` needs to play a custom
    /// sound. `sound_id` is the sound identifier. Fires on the client when a
    /// machine needs to play custom sounds (machine hum, grinding noise,
    /// fluid sloshing). `entity` is read-only.
    #[hook(
        side = "client",
        contract = "listen",
        scope = "block_entity",
        key = "entity",
        neoforge = "none (vanilla BlockEntity has no sound play event; NeoForge adds no extension)"
    )]
    fn block_entity_sound_play(
        entity: BlockEntityRef,
        pos: [i32; 3],
        level: LevelRef,
        sound_id: &str,
    );
}
