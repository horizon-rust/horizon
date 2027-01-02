//! The `pressure_plate_change` hook (see `hooks/mod.rs`).

pub trait Hooks {
    /// A pressure plate at `pos` in `dimension` would change its signal
    /// from `from` to `to` (0..=15). `state` is the current plate state.
    /// Cancel to keep the old signal, without a click or neighbour updates.
    /// Occupied plates can try to activate again on the next contact. Powered
    /// plates keep checking on schedule, even after a vetoed release.
    #[hook(
        side = "server",
        contract = "cancel",
        out = "canceled",
        neoforge = "none (NeighborNotifyEvent follows the state change)",
        target = "horizon_client::game::native_hooks::pressure_plate_change::GameLevel<'_>::native_pressure_plate_change"
    )]
    fn pressure_plate_change();
}
