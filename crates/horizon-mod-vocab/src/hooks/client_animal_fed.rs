//! The `client_animal_fed` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// A player fed `item` to the animal `entity` and it entered love mode: heard on every client
    /// of the game that ran the feeding (the integrated game and its LAN guests), the feeder's own
    /// included, once per feeding, after the game's own eat sound. `entity` is the nearest mob the
    /// game found at the animal's block when the event arrived (0 when none), `item` the item that
    /// was fed (`minecraft:wheat`, a flower for a brown mooshroom). Only while a mod listens; sent to
    /// guests as level event 9101 (data: the item's place in the item registry, the same for every
    /// game with the same mods). Client-side. Diverges from upstream: new hook (Subtle Effects sends
    /// its own `ClientBoundAnimalFedPacket` for this).
    #[hook(
        side = "client",
        contract = "listen",
        neoforge = "none (Java mods send their own packet from the server)"
    )]
    fn client_animal_fed();
}
