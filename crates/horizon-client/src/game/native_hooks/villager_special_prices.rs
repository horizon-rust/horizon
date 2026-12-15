use super::*;

impl Game<'_> {
    /// A player starts trading with villager `merchant` (`Villager.startTrading`), right after
    /// `updateSpecialPrices` gave each offer its `special_price_diff` for that player (gossip
    /// reputation, Hero of the Village). A mod may change `special_price_diff` of any offer in
    /// `offers` (Brewery's Pint Charisma discount); only that field is read back. The change
    /// stays for the trading session, kept on top of every later vanilla recompute (gossip,
    /// restock). The trading player's state is swapped in (`native_acting_player`).
    /// Server-side; not asked for a wandering trader.
    pub(in crate::game) fn native_villager_special_prices(
        &mut self,
        merchant: u32,
        offers: &mut Vec<MerchantOffer>,
    ) {
        self.fire_villager_special_prices(merchant, offers);
    }
}
