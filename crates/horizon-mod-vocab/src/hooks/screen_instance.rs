//! The `screen_instance` hooks and helpers: declarations the mod API generator reads (see `hooks/mod.rs`).

// catalog-order: append
pub trait Hooks {
    /// One open screen instance initialized or was removed, keyed by an
    /// opaque `token` (Fabric `ScreenEvents.AFTER_INIT` and the per-screen
    /// remove callback). `Initialized` fires on every initialization
    /// dispatch for the open screen, an open or a resize, matching
    /// `screen_init_post`; the token stays the same across resizes of that
    /// open screen, so a mod can keep per-open state across a resize.
    /// `Removed` fires once when that instance closes or is replaced,
    /// with the same token, before the next screen's `Initialized`, so
    /// cleanup deletes exactly the state that open created. Closing and
    /// reopening the same screen id assigns a new token. Tokens are
    /// opaque: compare them for equality or use them as map keys, never
    /// parse, order, or persist them; they mean nothing across sessions
    /// or worlds and are never reused within a session. Coverage matches
    /// `screen_opening`, `screen_closing`, and `screen_init_post`: game
    /// screens, overlays, and the title's own screens. `ScreenView`
    /// itself carries no instance identity; this hook carries it beside
    /// the view. It cannot cancel or replace the screen; that stays
    /// `screen_opening`.
    #[notes = r#"## Per-screen instance identity

`screen_instance(token, screen, phase)` gives one open screen an identity the `ScreenView` id cannot: the same screen id opened twice is two instances with two tokens, while a resize of the open screen keeps its token and fires `Initialized` again. Key per-open state (scroll position, a search string, per-open listeners) by `token`, refresh it on `Initialized`, and delete it on `Removed`, which fires once with the opening token when that instance closes or is replaced, before the next screen's `Initialized`. A menu swapped inside the open inventory screen is not a new instance. Tokens are opaque session-local values: equality and map keys only, never persisted, and a token means nothing after its `Removed`."#]
    #[hook(
        side = "client",
        contract = "listen",
        fabric = ["ScreenEvents.AFTER_INIT", "ScreenEvents.remove"],
        cancellable = false
    )]
    fn screen_instance();
}
