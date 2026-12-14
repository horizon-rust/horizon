//! The `screen_mouse_moved_pre` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// Horizon-only hover hook before screen drag hooks and handlers.
    /// `screen.mouse` is the new GUI position; `delta` is its GUI-space movement.
    /// Cancel keeps the new cursor position and skips drag hooks and screen
    /// drag handlers. Skipped while a screen holds the pointer grab.
    #[hook(
        side = "client",
        contract = "cancel",
        out = "canceled",
        cancellable = true
    )]
    fn screen_mouse_moved_pre();
}
