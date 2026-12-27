//! The `darkness_scale` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// How strongly darkness dims the lightmap (`LightmapRenderStateExtractor`'s
    /// `darknessEffectScale`): asked while the local player has the effect, as a frame's
    /// lightmap is prepared. `partial` is the frame's fraction of a tick.
    /// `scale` starts as the Darkness Pulsing option. It sets both the dimming and its pulse:
    /// 0 for neither, 1 for the full effect. A value that is not finite or is outside 0..=1
    /// keeps the option's. The fog that darkness draws does not ask and is not changed.
    #[hook(
        side = "client",
        contract = "listen",
        neoforge = "none (NeoForge has no event for the darkness effect's scale)",
        cancellable = false
    )]
    fn darkness_scale();
}
