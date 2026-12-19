//! The `block_entity_collect_components` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// The data components the mod block entity `entity` at `pos` in `level` puts on
    /// the item it becomes (`BlockEntity.collectImplicitComponents`): set `components`
    /// to a compound of component id to value. Asked on the server when a loot table
    /// copies components from the block entity (`copy_components` with `source` of
    /// `block_entity`, as a block broken by a player or an explosion rolls), and when a
    /// creative player picks the block with Ctrl. The values go over the entity's saved
    /// `components`. Leave it unset to add none. Read from `pos`, `level` and `entity`
    /// alone; the block entity is not changed. Its counterpart in the other direction is
    /// `ItemPart::on_block_placed_by`.
    #[notes = r##"### Components a block entity puts on its item

`BlockEntityPart::block_entity_collect_components` is the server-side
`BlockEntity.collectImplicitComponents` (hook version 1). It runs for a mod block entity
whose type your Part owns, when its block's loot table copies components from the block
entity (`minecraft:copy_components` with `source: block_entity`, rolled for a block a player
breaks or an explosion destroys) and when a creative player Ctrl + picks the block. Return a
compound of component id to value, such as `mymod:energy`; it is added over the components
the entity already stores, and the loot function's `include` and `exclude` lists still filter
it. Returning `None` adds nothing, and an entity whose type has no subscribed Part costs one
`has_part_hook` check. A block destroyed without a loot roll that names the block entity
(`/setblock ... destroy`, a piston) does not ask yet.
"##]
    #[hook(
        side = "server",
        contract = "replace",
        out = "components",
        scope = "block_entity",
        key = "entity",
        neoforge = "BlockEntity.collectImplicitComponents"
    )]
    fn block_entity_collect_components();
}
