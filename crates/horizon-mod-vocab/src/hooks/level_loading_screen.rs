//! The `level_loading_screen` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// A change of dimension is about to show its loading screen: a portal, a teleport to
    /// another level, or a respawn into one. Return `Flow::Cancel` to leave the screen
    /// undrawn, so the new level and the HUD show while it loads. Only the drawing changes:
    /// input stays held, the load waits for the same things, and the server is sent the same
    /// packets at the same points. `from` and `to` are the dimensions' ids, `reason` which of
    /// vanilla's three screens it would be and `cause` whether the player died or travelled.
    /// Asked once, as the change starts; not for joining a world, nor for a respawn or a
    /// teleport within one dimension. A screen from `register_dimension_transition_screen` is
    /// left undrawn too. Client-side.
    #[hook(
        side = "client",
        contract = "cancel",
        out = "cancel",
        cancellable = true,
        neoforge = "none (ScreenEvent.Opening; the loading screen is no screen of the game's)"
    )]
    fn level_loading_screen();
}
