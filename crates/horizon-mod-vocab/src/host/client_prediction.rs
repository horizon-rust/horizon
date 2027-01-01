//! Changes a client mod shows ahead of the server while the player uses a block or an item.
use crate::*;

/// Predictions made from a client interaction callback, put right by the server's answer.
///
/// They are taken only while one of these callbacks runs on a client connected to a server, for
/// the local player's own use:
///
/// - with a block sequence (blocks, block entity data and inventory slots): `right_click_block`,
///   `use_item_on_block` and `use_on` of a click on a block, `right_click_item` and `use_item`
///   of a click with an item;
/// - without one (inventory slots alone): `living_entity_use_item_start`, `_tick`, `_stop` and
///   `_finish`, `on_use_tick`, `release_using` and `on_stop_using` of an item used over time.
///
/// Nothing is sent and nothing of the server's is written: the server's side of the same callback
/// makes the real change. What the server says meanwhile is kept, and shown once the server has
/// answered the click (`ClientboundBlockChangedAckPacket`). A change it did not make goes back.
///
/// The listeners of a predicted block change, `on_block_state_change` and `client_block_changed`,
/// only read, so they predict nothing in turn:
///
/// ```compile_fail,E0596
/// fn client_block_changed(host: &dyn mod_api::ClientHost, state: mod_api::BlockState) {
///     let _ = host.predict_block([0, 0, 0], state);
/// }
/// ```
#[horizon_mod_api_macros::host_area]
pub trait ClientPredictionClientHost {
    /// Side: client.
    /// Shows `state` at `pos` until the server answers this click, as the client's
    /// `Level.setBlock(pos, state, 3)` does inside `MultiPlayerGameMode.startPrediction`: the
    /// neighbours' shapes follow, `on_block_state_change` hears each block with `predicted` set,
    /// and every block changed goes back to the server's when the answer comes. Another prediction
    /// at `pos` from a later click waits for that click's answer. A prediction ends before its
    /// answer, with the server's block back, when the player respawns or the chunk unloads.
    ///
    /// Refused, with nothing changed: [`PredictionError::OutsideUse`],
    /// [`PredictionError::NoSequence`], [`PredictionError::Unloaded`],
    /// [`PredictionError::UnknownState`] and [`PredictionError::Unavailable`].
    #[access(WorldOnly)]
    fn predict_block(&mut self, pos: [i32; 3], state: BlockState) -> Result<(), PredictionError>;
    /// Side: client.
    /// Merges `data` into the client's copy of the mod block entity at `pos` until the server
    /// answers this click. The fields replace those of the same names, as an update tag's do
    /// (`BlockEntity.getUpdateTag`), and the block is drawn again. The server's own updates of the
    /// block entity are kept in order and loaded over the copy from before the prediction.
    /// `block_entity_data_received` hears each of those, not the prediction. A 65th update of one
    /// block entity before the answer ends what is predicted at `pos`, its block included.
    ///
    /// Refused, with nothing changed: as [`Self::predict_block`], and
    /// [`PredictionError::NoBlockEntity`] where no mod's block entity stands (one
    /// [`Self::predict_block`] just placed counts).
    #[access(WorldOnly)]
    fn predict_block_entity_data(
        &mut self,
        pos: [i32; 3],
        data: Compound,
    ) -> Result<(), PredictionError>;
    /// Side: client.
    /// Shows `stack` in the local player's inventory slot `slot`, numbered as the server's
    /// `PlayerRef::set_inventory_slot`: 0 to 8 the hotbar, 9 to 35 the main inventory, 36 to 39
    /// the feet, legs, chest and head, 40 the off hand. `None` empties it.
    ///
    /// The slot takes the server's stack when the server answers the click. A use over time has no
    /// such answer: its slots take the server's stack half a second and one round trip after the
    /// last prediction, and sooner when the server sends the stack predicted. A slot the player
    /// changed since is left to the server's ordinary updates; one they only dropped from goes on
    /// waiting, less what was dropped. In creative mode the prediction is
    /// not sent as the player's own change.
    ///
    /// Refused, with nothing changed: [`PredictionError::OutsideUse`],
    /// [`PredictionError::SlotOutOfRange`], [`PredictionError::Stack`] and
    /// [`PredictionError::Unavailable`].
    #[access(WorldOnly)]
    fn predict_inventory_slot(
        &mut self,
        slot: u32,
        stack: Option<ItemStack>,
    ) -> Result<(), PredictionError>;
}
