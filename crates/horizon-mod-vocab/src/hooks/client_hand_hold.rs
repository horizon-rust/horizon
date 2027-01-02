//! A client mod's held hand action for one tick.

pub trait Hooks {
    /// Request a held hand action for this tick. Called once on a focused, unpaused, loaded
    /// client with the world (`playing`), chat (`chat`) or the player's own inventory
    /// (`inventory` or `creative`) in front. A container, prompt or other screen
    /// excludes it. The host is read-only.
    ///
    /// Return the same hold every tick, including during play, to keep digging or
    /// using an item across the screen change. Answering `None` withdraws the
    /// request. The first listener to answer wins. The hold uses the current
    /// crosshair, reach, use delay, interaction hooks and server checks. It adds
    /// no clicks and changes no mappings. In a screen the player's own buttons
    /// stay with the screen and `client_click_input` stays inactive.
    #[hook(side = "client", contract = "replace", out = "hold")]
    fn client_hand_hold(screen: &str, hold: &mut Option<ClientHandHold>);
}
