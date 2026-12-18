//! The `fire_overlay` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// The first-person fire overlay (`ScreenEffectRenderer.renderFire`) is about to be drawn this
    /// frame, after `extract_block_screen_effect` let it stand. `lower` starts at 0 and moves the
    /// overlay down by that many of its own heights (negative raises it; it is `renderFire`'s
    /// translate, added to the PvP lower-fire setting) and `alpha` starts at vanilla's 0.9 (0xE5/255)
    /// and is the overlay's alpha, 0 to 1 (0 draws nothing). A value that is not a number leaves
    /// vanilla's. Only asked while the overlay is shown; client-side. Diverges from upstream: new
    /// hook (NeoForge has no event for it; Java mods mix into `ScreenEffectRenderer`).
    #[hook(
        side = "client",
        contract = "listen",
        neoforge = "none (vanilla ScreenEffectRenderer.renderFire; Java mods mix into it)",
        cancellable = false
    )]
    fn fire_overlay();
}
