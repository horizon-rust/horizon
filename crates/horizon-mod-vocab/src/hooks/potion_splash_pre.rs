//! The `potion_splash_pre` hook (see `hooks/mod.rs`).

pub trait Hooks {
    /// A splash or lingering potion (`item`, the bottle's item id) landed at
    /// `pos`. Cancel to consume it without a burst, block or entity effects,
    /// a lingering cloud or the `potion_splash` notification. The landing
    /// itself still happened. Experience bottles skip both hooks.
    #[hook(
        side = "server",
        contract = "cancel",
        out = "canceled",
        neoforge = "none (NeoForge has no such event)"
    )]
    fn potion_splash_pre();
}
