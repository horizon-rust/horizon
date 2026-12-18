//! The `client_block_used` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// This client used an item on a block and the use was taken: the right click aimed at the block
    /// `pos` (with the hand `hand` holding `item`, `minecraft:air` for an empty hand) was not refused
    /// and did not fail, as the client's own game ran it (a prediction on a remote server, the
    /// authoritative result in the integrated game). `state` is the block state at `pos` from
    /// BEFORE the use, which the use may have changed already (a log an axe stripped, a pumpkin
    /// shears carved, a cauldron a bucket filled); read the level for what is there now. Heard once
    /// per taken click, after the game's own sound and effects, only while a mod listens. A mod
    /// that draws the crumbs of `state` breaking asks `Host::add_destroy_block_effect`. Client-side.
    /// Diverges from upstream: new hook (Java mods mix into `AxeItem`, `PumpkinBlock` and
    /// `AbstractCauldronBlock`, as Subtle Effects does).
    #[hook(
        side = "client",
        contract = "listen",
        neoforge = "none (a client-side RightClickBlock result; Java mods mix into the block and item classes)"
    )]
    fn client_block_used();
}
