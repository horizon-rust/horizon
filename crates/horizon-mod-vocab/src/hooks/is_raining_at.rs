//! The `is_raining_at` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// `Level.isRainingAt(pos)` is about to be answered: the farmland, fire and lightning
    /// rules of the level, the rain a mob, an arrow or the player stands in, and what
    /// `LevelHost::is_raining_at` tells mods. `raining` starts empty, meaning vanilla's answer
    /// (the weather, sky light, height map and biome rule); set it to `true` or `false` to
    /// answer instead, even when it is not raining (a sprinkler's wet air, a roof). The game
    /// asks it with the loop `context` of the side that ticks, which reads no blocks: keep the
    /// positions you care about in the mod's own index. Fires on both sides and on the
    /// client's replayed ticks, so the answer must be a pure function of its inputs and the
    /// mod's own state. With no listener the cost is one `listened` check. Diverges from
    /// upstream: new hook (NeoForge has no event; Java mods mix into `Level.isRainingAt`).
    #[hook(
        side = "both",
        contract = "replace",
        out = "raining",
        context = "loop",
        cancellable = false,
        target = "horizon_client_lib::rain::native_is_raining_at",
        neoforge = "none (vanilla Level.isRainingAt; Java mods mix into it)"
    )]
    fn is_raining_at();
}
