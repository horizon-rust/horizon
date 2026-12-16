//! The `cat_gift_chance` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// A tamed cat that lay beside its sleeping owner is about to roll for its morning gift
    /// (`Cat.CatRelaxOnOwnerGoal.stop`): the owner slept for at least 100 ticks and the time
    /// of day is the gift window, so `vanilla` is the engine's own chance (0.7 in the window).
    /// `chance` starts empty, meaning `vanilla`; set `Some(p)` (0.0 to 1.0) to roll against `p`
    /// instead (Farm & Charm's pet bowl: a fed cat always leaves a gift). Asked once a wake-up,
    /// only when the roll would happen, so it is also the place to reset a mod's "fed" flag.
    /// Server side. Asked with the loop `context` of the side that ticks the cat, which reads
    /// no blocks (use the mod's own index); with no listener the cost is one `listened` check.
    /// Diverges from upstream: new hook (NeoForge has no event; Java mods mix into
    /// `CatRelaxOnOwnerGoal.stop`).
    #[hook(
        side = "server",
        contract = "replace",
        out = "chance",
        context = "loop",
        cancellable = false,
        target = "horizon_client_lib::cat_gift::native_cat_gift_chance",
        neoforge = "none (vanilla Cat.CatRelaxOnOwnerGoal.stop; Java mods mix into it)"
    )]
    fn cat_gift_chance();
}
