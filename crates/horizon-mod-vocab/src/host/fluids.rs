//! Reads of the current registered cauldron fluid contents and the world-fluid contact rules.
use crate::{BlockKey, BlockState, CauldronContent, Direction, FluidKey};
/// The host's current cauldron content table, including mod registrations.
#[horizon_mod_api_macros::host_area]
pub trait FluidsHost {
    /// Side: both.
    /// Contents registered for `block`, or none if absent or no table has been built.
    /// Reads the current resource generation, including after reload.
    #[access(WorldOnly)]
    fn cauldron_content_for_block(&self, block: BlockKey) -> Option<CauldronContent>;
    /// Side: both.
    /// Contents registered for `fluid`, or none if absent or no table has been built.
    #[access(WorldOnly)]
    fn cauldron_content_for_fluid(&self, fluid: FluidKey) -> Option<CauldronContent>;
    /// Side: both.
    /// Current level of `state`, or none without registered contents or a built table.
    /// Always-full contents answer their maximum level.
    #[access(WorldOnly)]
    fn cauldron_level(&self, state: BlockState) -> Option<u32>;
}

/// The server host's world-fluid contact queries, implemented by the game and reached through [`ServerHost`].
#[horizon_mod_api_macros::host_area]
pub trait FluidsServerHost {
    /// Side: server.
    /// Preview one contact without changing the level or running hooks: vanilla's reaction
    /// when it has one, else a mod's. `direction` points from the reacting liquid to
    /// `neighbour`; `support` is the block under the reacting cell (lava needs soul soil
    /// there for basalt). Down changes the neighbour, other directions the reacting cell.
    /// None if these states have no conversion.
    #[access(WorldOnly)]
    fn fluid_interaction_result(
        &self,
        reacting: BlockState,
        neighbour: BlockState,
        direction: Direction,
        support: BlockState,
    ) -> Option<BlockState>;
}
