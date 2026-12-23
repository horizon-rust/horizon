//! Client-only block changes ("ghost blocks"), reached by mods through [`ClientHost`].
use crate::*;

/// Changes to the client's own copy of the world that the server never hears of.
#[horizon_mod_api_macros::host_area]
pub trait ClientBlocksClientHost {
    /// Side: client.
    /// For a client mod: changes the block at `pos` in this client's copy of the world only
    /// (a ghost block), for what the player sees and collides with. Sends nothing, runs no
    /// block, neighbour or `on_block_state_change` listener, plays no sound, and leaves the
    /// position's block entity as it is.
    ///
    /// The server's word wins. The next block update for `pos` (a `BlockUpdate`, a section
    /// update, or the player's own predicted place or break there) replaces the ghost, and so
    /// does the column being sent again; unloading the column, a change of level and
    /// disconnecting forget it. A block the server never changes stays as the mod set it.
    /// [`Self::client_reset_block`] puts back the server's state.
    ///
    /// Because it changes what the player collides with, a client mod using it is a cheat on
    /// servers that forbid it: the server still moves the player by its own world.
    ///
    /// Returns true when the block was written. False, with nothing changed, when not
    /// connected to a server (an integrated or dedicated server's own level is never
    /// edited), when the position is outside the world's height or in a column the client
    /// has not loaded, when the client has a predicted change of its own at `pos` that the
    /// server has not acknowledged yet, and for a state this client does not know. Setting
    /// the state the position already has returns true and records nothing new.
    #[access(WorldOnly)]
    fn client_set_block(&mut self, _pos: [i32; 3], _state: BlockState) -> bool;
    /// Side: client.
    /// For a client mod: puts back the state the server last gave `pos`, undoing
    /// [`Self::client_set_block`] there. True when a ghost block was undone; false when
    /// `pos` holds none (it was never set, or the server replaced it since).
    #[access(WorldOnly)]
    fn client_reset_block(&mut self, _pos: [i32; 3]) -> bool;
}
