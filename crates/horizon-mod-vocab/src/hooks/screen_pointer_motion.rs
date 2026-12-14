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
    fn screen_pointer_motion();
}
