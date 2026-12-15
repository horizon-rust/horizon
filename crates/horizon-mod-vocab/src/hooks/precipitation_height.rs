//! The `precipitation_height` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// The client is about to draw the rain or snow column at (`x`, `z`) and its splash
    /// particles: `height` starts at the motion-blocking height (the lowest y the column
    /// reaches), and a mod may raise it so the weather stops above its own shelter (an
    /// umbrella). Client-side, asked per column of the weather view each frame, so keep the
    /// answer cheap; with no listener the cost is one `listened` check. Diverges from
    /// upstream: new hook (NeoForge has no event; Java mods mix into the weather renderer).
    #[hook(
        side = "client",
        contract = "collect",
        out = "height",
        neoforge = "none (vanilla WeatherEffectRenderer; Java mods mix into it)"
    )]
    fn precipitation_height();
}
