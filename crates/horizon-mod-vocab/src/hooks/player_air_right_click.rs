//! The `player_air_right_click` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// A guest's `UseItem` packet reached the server. This is a raw packet notice, not a guarantee of a
    /// right click on air: the client sends `UseItem` only while it holds an item, so an empty-hand
    /// click sends nothing and this hook is not heard for it (`item` is `minecraft:air` only for a
    /// client that sends the packet anyway). A click on a block that did nothing can also fall through
    /// to `UseItem`. It is heard before the server uses the item. `hand` is `mainhand` or `offhand`;
    /// `player` and `name` identify the guest, whose state is swapped in. A notice only: it cannot
    /// cancel the click. Server-side.
    #[hook(
        side = "server",
        contract = "listen",
        neoforge = "none (NeoForge's PlayerInteractEvent.RightClickEmpty is client-only; Bukkit's PlayerInteractEvent RIGHT_CLICK_AIR)"
    )]
    fn player_air_right_click(player: u128, name: &str, hand: &str, item: &str);
}
