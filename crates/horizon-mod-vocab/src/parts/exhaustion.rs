use super::*;

/// Whether a loaded mod asked for the local player's exhaustion.
// hidden: engine capture reads this through __private::game.
#[doc(hidden)]
pub fn asked_player_exhaustion() -> bool {
    installed().is_some_and(|installed| installed.keys.asked_player_exhaustion)
}

/// Registrar operations for asking the client to receive exhaustion.
pub trait ExhaustionRegistrar {
    /// Ask this client to offer `horizon:exhaustion_sync`, so `player.food(host).exhaustion`
    /// can report the value a Horizon server sends. Called from `Hooks::register`. A client
    /// with no asking mod does not offer the channel.
    fn ask_player_exhaustion(&mut self);
}
