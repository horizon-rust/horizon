//! The `campfire_smoke` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// Whether a lit campfire at `pos` makes its smoke (`CampfireBlock.makeParticles`): the
    /// cosy or signal smoke column it puffs a few times a tick, and the twenty puffs when it
    /// is doused. `smoke` starts true; set it false to make none (a Java mod cancels
    /// `makeParticles` at its head). `above` is the block state on the campfire, which is
    /// what such mods test, for example a block tag of cooking pots. The smoke over a cooking
    /// item on the campfire is not `makeParticles` and stays. Asked for each lit campfire in
    /// view every client tick, so keep the answer cheap. Client-side. Diverges from
    /// upstream: new hook (NeoForge has no counterpart; Java mods mix into `CampfireBlock`).
    #[hook(
        side = "client",
        contract = "collect",
        out = "smoke",
        neoforge = "none (vanilla CampfireBlock.makeParticles; Java mods mix into it)"
    )]
    fn campfire_smoke();
}
