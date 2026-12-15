//! The `prepare_smithing` hook: declarations the mod API generator reads (see `hooks/mod.rs`).
// catalog-order: 0326

pub trait Hooks {
    /// A smithing result was prepared for a server player at `pos`. `template`, `base` and `addition` are the table's three input slots (None when empty), read-only. Change `result` before it is sent.
    #[hook(
        side = "server",
        contract = "replace",
        out = "result",
        neoforge = "none (NeoForge has no such event)",
        paper = "PrepareSmithingEvent"
    )]
    fn prepare_smithing(
        player: u128,
        name: &str,
        pos: [i32; 3],
        template: Option<&ItemStack>,
        base: Option<&ItemStack>,
        addition: Option<&ItemStack>,
        result: &mut Option<ItemStack>,
    );
}
