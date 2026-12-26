//! The `block_entity_item_extract_request` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// A hopper or pipe has requested extraction from the mod block entity
    /// `entity` at `pos` in `level`. `item` is the item to extract, `amount`
    /// is the amount requested. Fires on the server when a hopper tries to
    /// pull items from a machine's output slot. `entity` is read-only; use
    /// `native_block_entity_item_extract` to perform the extraction.
    #[hook(
        side = "server",
        contract = "listen",
        scope = "block_entity",
        key = "entity",
        neoforge = "none (vanilla Hopper has no extract request event; NeoForge adds no extension)"
    )]
    fn block_entity_item_extract_request(
        entity: BlockEntityRef,
        pos: [i32; 3],
        level: LevelRef,
        item: ItemStack,
        amount: u32,
    );
}
