//! The `chunk_tick` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// A ticking chunk of an authoritative server level got its tick: the chunks the spawning pass
    /// walks every tick (`ServerChunkCache.tickChunks`), the ones in which random ticks and weather
    /// run, as `ServerLevel.tickChunk` handles them. `chunk` is its `[x, z]` in chunks; `raining`
    /// and `thundering` are the level's weather as vanilla's lightning roll reads it
    /// (`Level.isRaining`: rain level over 0.2; `isThundering`: also thunder level over 0.9; both
    /// false where the dimension has no weather). A mod puts its own per-chunk roll here, as Java
    /// mods do that mix into the tail of `ServerLevel.tickChunk` (Friends & Foes' zombie horse
    /// trap: while thundering, one chunk in 100000 a tick). Draw from the level's random stream
    /// with `LevelRef::with_random`, so the rolls take their place in vanilla's stream; the rest
    /// of the chunk's tick has already run, and so, in the same tick, has the vanilla thunder
    /// roll of every chunk (the game does its chunks' rolls as one pass, then calls this once
    /// per chunk, in the same order). Change the world through the level's usual writes; queue
    /// work that needs more time to `server_tick`. Fired only while a mod listens, once for each
    /// ticking chunk each tick. A dimension with no player near a chunk never ticks it, and a
    /// level that does not simulate (a client following a server) never fires it.
    /// Server-side. Diverges from upstream: new hook (NeoForge has no event for it).
    #[hook(
        side = "server",
        contract = "listen",
        neoforge = "none (vanilla ServerLevel.tickChunk; NeoForge adds no event, mods mixin into it)"
    )]
    fn chunk_tick();
}
