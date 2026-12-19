//! The `block_destroy_as` hooks and helpers: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// A player's dig of the block `state` at `pos` is about to work out its progress (`BlockBehaviour.getDestroyProgress`).
    /// Set `destroy_as` to `Some(other)` to have the game dig it as that state: `other`'s hardness (a
    /// negative one cannot be dug), tool requirement, harvest rule and tool speed replace the block's own, and the player's
    /// modifiers and `player_break_speed` apply as always. Create's copycat is dug as its material. `None` (the start)
    /// digs the block as itself. Asked on the client and the server, only while a mod listens.
    #[hook(
        side = "both",
        contract = "cancel",
        out = "cancel",
        host = "read",
        neoforge = "none (a block's getDestroyProgress override)",
        cancellable = false
    )]
    fn block_destroy_as();
}
