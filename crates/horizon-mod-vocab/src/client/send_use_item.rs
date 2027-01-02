//! Why `PlayersClientHost::send_use_item` sent nothing.

/// Why [`PlayersClientHost::send_use_item`](crate::prelude::PlayersClientHost) sent nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, horizon_mod_api_macros::Wire)]
#[non_exhaustive]
pub enum SendUseItemError {
    /// No logged-in client world.
    NoWorld,
    /// A spectator uses no item.
    Spectator,
    /// The hand holds nothing.
    EmptyHand,
    /// A mod claims the item's input, so the server is never told of its use.
    Claimed,
    /// The packet was not queued: a mod's `client_packet_send` cancelled it, or the
    /// connection is closing. The client's prediction was made all the same, as for any
    /// cancelled packet.
    NotSent,
}

impl std::fmt::Display for SendUseItemError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NoWorld => "no client world",
            Self::Spectator => "a spectator uses no item",
            Self::EmptyHand => "the hand is empty",
            Self::Claimed => "a mod claims the item's input",
            Self::NotSent => "the packet was not sent",
        })
    }
}

impl std::error::Error for SendUseItemError {}
