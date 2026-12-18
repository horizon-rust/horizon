//! The `client_level_event` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// `LevelEventHandler.levelEvent`: a level event (vanilla's numeric `LevelEvent` ids: 2001 block
    /// destroyed with `data` the state id, 2002 and 2007 splash and lingering potions, 2004 spawner
    /// spawn effects, 1501 lava fizz, 1500 composter fill, 2009 sponge drying steam, 2006 dragon
    /// breath, 1505 bone meal growth) is about to be played by this client at block `pos`. Heard
    /// before the game plays its own sound and particles for the event, which still happen: the
    /// hook is a listener, to add effects of a mod's own beside them (Subtle Effects' bubbles,
    /// steam and clouds). Fired for each event the client's level raises or replays, once per
    /// event, only while a mod listens. Client-side. Diverges from upstream: new hook (NeoForge
    /// has no event for it; Java mods mix into `LevelEventHandler`). Block events (a chest lid's
    /// open count) are not covered. The 2002 an experience bottle raises when this game runs it
    /// (integrated or LAN host) carries the water colour with alpha 0xFE in `data`, a water
    /// bottle's splash alpha 0xFF; a remote vanilla server sends both as 0xFF.
    #[hook(
        side = "client",
        contract = "listen",
        neoforge = "none (vanilla LevelEventHandler.levelEvent; Java mods mix into it)"
    )]
    fn client_level_event();
}
