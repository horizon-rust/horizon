//! The `block_entity_item_insert_request` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// A hopper or pipe has requested insertion into the mod block entity
    /// `entity` at `pos` in `level`. `item` is the item to insert, `amount`
    /// is the amount requested. Fires on the server when a hopper tries to
    /// push items into a machine's input slot. `entity` is read-only; use
    /// `native_block_entity_item_insert` to perform the insertion.
    #[hook(
        side = "server",
        contract = "listen",
        scope = "block_entity",
        key = "entity",
        neoforge = "none (vanilla Hopper has no insert request event; NeoForge adds no extension)"
    )]
    fn block_entity_item_insert_request(
        entity: BlockEntityRef,
        pos: [i32; 3],
        level: LevelRef,
        item: ItemStack,
        amount: u32,
    );
}
