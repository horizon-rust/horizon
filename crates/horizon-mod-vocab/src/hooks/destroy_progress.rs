//! The `destroy_progress` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// The share of the block `state` at `pos` that one tick of digging by the player `player`
    /// breaks (`BlockBehaviour.getDestroyProgress`): return it for your own block, and the first
    /// answer replaces vanilla's hardness, tool and speed rule; `can_harvest_block` and
    /// `player_break_speed` are not asked for that dig. Return `None` to leave a state to vanilla.
    /// `1.0` or more breaks the block in one tick, `0.0` never breaks it; a negative or non-finite
    /// answer counts as `0.0`. Answer from `state`, so a block's dig time can depend on its
    /// properties (an ore that digs as fast as the rock it sits in). Asked on both sides every tick
    /// of a dig, so a client predicts its own progress: answer the same on both, and keep it short.
    #[hook(
        side = "both",
        contract = "replace",
        out = "progress",
        scope = "block",
        key = "state",
        neoforge = "BlockBehaviour.getDestroyProgress (overridden per block)"
    )]
    fn destroy_progress();
}
