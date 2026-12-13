//! The `screen_pointer_motion` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// Unscaled raw relative pointer motion (`DeviceEvent::MouseMotion`) while
    /// the open screen holds the pointer grab, without turning the in-world
    /// camera. `delta` is `[dx, dy]` in raw device units (right and down
    /// positive). Not cancellable.
    #[hook(
        side = "client",
        contract = "listen",
        cancellable = false,
        target = "horizon_client::game::native_hooks::base::Game<'_>::native_screen_pointer_motion"
    )]
    #[notes = "- `screen_pointer_motion(screen, delta)` reports unscaled raw relative device motion (`[dx, dy]`, right and down positive) while a screen holds the pointer grab via `ScreensClientHost::set_pointer_grab` or `ScreensClientHost::mod_screen_grab_pointer`, without turning the in-world camera. While the screen holds the grab, `CursorMoved` is ignored so confined cursors do not move `screen.mouse` or fire hover/drag hooks."]
    fn screen_pointer_motion();
}
