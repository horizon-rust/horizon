//! The `block_animate` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// `Block.animateTick` for the blocks this part is attached to: the client picked the block
    /// `state` at `pos` for a random display tick, as for `block_animate_tick`, but only the parts
    /// attached to that block are asked (`block_part` for one block, `block_part_tag` for a tag).
    /// Ambient particles and sounds on a block go here: a mod that listens with the global
    /// `block_animate_tick` is asked for each of the ~1,334 picks a tick, air and stone included;
    /// a part is asked for the picks that found one of its blocks, and the game checks that with
    /// one table lookup per pick, so a mod animating one block or a tag pays nothing for the rest.
    /// `random` is the pick's copy of the client's animate random, shared by `block_animate_tick`
    /// listeners and parts of that pick in turn (listeners first, then parts, in mod order);
    /// drawing from it does not move vanilla's stream. Told after the tick's vanilla animate
    /// ticks, in pick order, with the state each pick found: add particles with `add_particle`
    /// and play sounds through the `ClientHost`. A screen scene's picks are not told.
    /// Client-side only.
    #[hook(
        side = "client",
        contract = "listen",
        scope = "block",
        key = "state",
        neoforge = "none (vanilla Block.animateTick; NeoForge adds no event, mods mixin into Block.animateTick)"
    )]
    fn block_animate(state: BlockState, pos: [i32; 3], random: &mut LegacyRandom);
}
