//! The `can_see_sky` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// `LevelAccessor.canSeeSky(pos)` answered `true` (the sky light there is 15): `sees`
    /// starts true; set it false to shelter the position (an umbrella, an awning). The rain
    /// and snow rules (`isRainingAt`), sun burning and the mobs' sky reads all ask it. Fired
    /// only when vanilla's answer is true. The loop `context` reads no blocks: keep the
    /// shelters in the mod's own index. With no listener the cost is one `listened` check.
    /// Diverges from upstream: new hook (NeoForge has no event; Java mods mix into
    /// `canSeeSky`).
    #[hook(
        side = "both",
        contract = "listen",
        context = "loop",
        cancellable = false,
        target = "horizon_client_lib::rain::native_can_see_sky",
        neoforge = "none (vanilla LevelAccessor.canSeeSky; Java mods mix into it)"
    )]
    fn can_see_sky();
}
