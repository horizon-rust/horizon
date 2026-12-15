//! The `entity_in_rain` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// `Entity.isInRain` is about to be answered for `entity` (of `kind`) at `pos`, after
    /// vanilla's answer `vanilla` (rain at the feet or at the top of the box). `in_rain` starts
    /// empty, meaning `vanilla`; set `Some(true)` to make the entity wet (a leaking pipe above
    /// it), `Some(false)` to keep it dry. Everything that reads `isInRain`, `isInWaterOrRain`
    /// or `isInWaterRainOrBubble` follows: burning mobs, endermen and snow golems hurt by
    /// water, wolves shaking, riptide, powder snow. Asked with the loop `context` of the side
    /// that ticks the entity, which reads no blocks (use the mod's own index); with no listener
    /// the cost is one `listened` check. Diverges from upstream: new hook (NeoForge has no
    /// event; Java mods mix into `Entity.isInRain`).
    #[hook(
        side = "both",
        contract = "replace",
        out = "in_rain",
        context = "loop",
        cancellable = false,
        target = "horizon_client_lib::rain::native_entity_in_rain",
        neoforge = "none (vanilla Entity.isInRain; Java mods mix into it)"
    )]
    fn entity_in_rain();
}
