//! The `block_entity_custom_model` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// The mod block entity `entity` at `pos` in `level` needs a custom model.
    /// `model_id` is the model identifier to use. Fires on the client when a
    /// machine block needs a custom rendering model (animated parts, custom
    /// textures). `entity` is read-only.
    #[hook(
        side = "client",
        contract = "listen",
        scope = "block_entity",
        key = "entity",
        neoforge = "none (vanilla BlockEntity has no custom model event; NeoForge adds no extension)"
    )]
    fn block_entity_custom_model(
        entity: BlockEntityRef,
        pos: [i32; 3],
        level: LevelRef,
        model_id: &str,
    );
}
