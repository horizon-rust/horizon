//! The `villager_special_prices` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// A player starts trading with a villager (`Villager.startTrading`), right after
    /// `updateSpecialPrices` gave each offer its `special_price_diff` for that player (gossip
    /// reputation, Hero of the Village): `merchant` is the villager's entity id and `offers`
    /// its offers. Change `special_price_diff` to give a discount (negative) or a surcharge;
    /// the other fields are read-only here (use `trade_with_villager` for uses and xp). The
    /// change stays for the whole trading session, kept on top of each later vanilla
    /// recompute of the prices (gossip, restocks). The trading player's state is swapped in
    /// (`host.players().acting_player()`), so its effects and equipment can be read. Not
    /// asked for a wandering trader, which has no special prices. Server-side. Diverges from
    /// upstream: new hook (NeoForge has no counterpart; Java mods mix into
    /// `Villager.updateSpecialPrices`).
    #[hook(
        side = "server",
        contract = "collect",
        out = "offers",
        neoforge = "none (vanilla Villager.updateSpecialPrices; Java mods mix into it)"
    )]
    fn villager_special_prices();
}
