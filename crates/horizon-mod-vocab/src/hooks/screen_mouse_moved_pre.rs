//! The `screen_mouse_moved_pre` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// Before a real nonzero pointer movement over an open screen reaches drag
    /// hooks and screen handlers (vanilla's `Screen.mouseMoved` from
    /// `MouseHandler.handleAccumulatedMovement`).
    /// `screen.mouse` is the new GUI position; `delta` is its GUI-space movement.
    /// Cancel keeps the new cursor position and skips drag hooks and screen
    /// drag handlers. Skipped while a screen holds the pointer grab.
    #[hook(
        side = "client",
        contract = "cancel",
        out = "canceled",
        cancellable = true
    )]
    #[notes = "- `screen_mouse_moved_pre(screen, delta, modifiers, canceled)` runs before `screen_mouse_dragged_pre` and screen drag handlers for every real nonzero pointer movement over an open screen (matching vanilla's `Screen.mouseMoved` from `MouseHandler.handleAccumulatedMovement`). Same screen exclusions and GLFW modifier encoding as the other screen input hooks. `screen.mouse` is the new GUI position; `delta` is movement in GUI pixels. Cancel keeps the new cursor position and skips drag hooks and screen drag handlers. Skipped while a screen holds the pointer grab."]
    fn screen_mouse_moved_pre();
}
