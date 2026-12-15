//! The `player_post_effects` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// The screen effects (post chains) drawn over the world this frame (`GameRenderer.update`'s requested post effects), asked with the local player's active effects: `effects` as namespaced ids, `amplifiers` and `durations` (remaining ticks, -1 for infinite) in the same order. Push chain ids (`brewery:motion_blur`) into `chains` to draw them after vanilla's and the server's; a chain is an ordinary `assets/<namespace>/post_effect/<path>.json` the mod's assets supply, like the ones `register_entity_spectator_shaders` names. Asked once a frame while a world is shown; an id that is not namespaced is skipped. Beyond NeoForge: Java mods call `GameRenderer.loadEffect` themselves. Diverges from upstream: new hook.
    #[hook(
        side = "client",
        contract = "listen",
        neoforge = "none (Java mods call GameRenderer.loadEffect / setPostEffect themselves)"
    )]
    fn player_post_effects();
}
