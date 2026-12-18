//! The `night_vision_scale` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// `GameRenderer.getNightVisionScale`: how strong the night vision effect lights the world this
    /// frame, 0 to 1, asked while the local player has the effect. `ticks_left` is the effect's
    /// remaining duration (-1 for an infinite one) and `partial_tick` the frame's; `scale` starts
    /// as vanilla's answer (1 until the last 200 ticks, then the flicker) and is what the
    /// lightmap uses once the listeners have changed it: Subtle Effects fades it out over a
    /// configured time instead. A value that is not a number leaves vanilla's, others are cut to 0
    /// to 1. Conduit power's water vision is not asked. Client-side. Diverges from upstream: new
    /// hook (NeoForge has no event for it; Java mods mix into `GameRenderer`).
    #[hook(
        side = "client",
        contract = "listen",
        neoforge = "none (vanilla GameRenderer.getNightVisionScale; Java mods mix into it)",
        cancellable = false
    )]
    fn night_vision_scale();
}
