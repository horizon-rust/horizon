//! State that can outlive a guest turn, and the records lent to a nested turn.

use super::*;

#[derive(Default)]
pub(super) struct LevelOutbox {
    /// Level events of this tick for the guests, with their excluded source.
    pub(super) events: Vec<QueuedLevelEvent>,
    /// Jukebox level events 1010 (song name) and 1011 (`None`) for the guests;
    /// the song's network id is only known once the hub is in hand.
    pub(super) songs: Vec<([i32; 3], Option<String>)>,
    pub(super) cushion_breaks: Vec<(horizon_world::registry::BlockStateId, [f64; 3])>,
    /// Block events (position, b0, b1, state) and entity events (id, event) for the guests.
    pub(super) block_events: Vec<([i32; 3], i32, i32, u32)>,
    pub(super) entity_events: Vec<QueuedEntityEvent>,
    /// Successful crits (attacking guest, hit entity), queued while the hub is taken.
    pub(super) critical_hits: Vec<(Option<u32>, i32, bool)>,
    /// Spear stabs that landed (the stabbing guest), queued while the hub is
    /// taken: `broadcastEntityEvent(player, 2)`.
    pub(super) kinetic_hits: Vec<Option<u32>>,
    /// Global level events for every guest (`ServerLevel.globalLevelEvent`), with their level.
    pub(super) global_events: Vec<(&'static str, i32, [i32; 3], i32)>,
}

#[derive(Default)]
pub(super) struct GuestTurns {
    /// Other players in the current guest turn, including borrowed ancestor bodies.
    pub(super) building_boxes: building_players::BuildingPlayers,
    /// A guest's `/save-all`: one entry per execution that asked for a save,
    /// with the feedback it decided while its source was current, saved once
    /// their turn ends (`run_guest_command`), their state back in their record.
    pub(super) save_after: Vec<commands::DeferredSaveAll>,
    /// Guests whose records are displaced by nested player swaps, outer first.
    pub(super) swaps: Vec<u32>,
    /// Outer vehicle(s) displaced by nested guest turns, outer first.
    pub(super) outer_ridings: Vec<Option<u32>>,
    /// The players whose place a guest took for a turn, outer first: a hit in that turn can
    /// still lend the body of the one who caused it (`outer_body_of!`).
    pub(super) outer_players: Vec<lan_actions::OuterPlayer>,
    /// Guests whose turn a panic inside its swap left open inside another turn: that turn's
    /// restore forgets them while their record is still displaced (`leave_guest`), and crash
    /// teardown keeps their last saved file (`keep_interrupted_players`).
    /// Cleared as each server tick starts: a panic something caught leaves a game that carried on.
    pub(super) interrupted: Vec<u32>,
}

#[derive(Default)]
pub(super) struct PermissionQueries {
    /// The permission nodes and handler of the open server: gathered when it starts, dropped when it stops.
    pub(super) service: permission_service::PermissionService,
    /// The operator levels the built-in permission handler reads for the player a query asks
    /// about, and whether a query is being answered, so one asked again is refused as recursive.
    pub(super) state: native_permissions::QueryState,
    /// Boolean node answers kept per player for their command tree and what they see of players
    /// hidden by a node, until a resend or an operator change drops them.
    pub(super) node_answers: node_answers::NodeAnswerCache,
    /// Players `player_hide_node` hid, by UUID, and the node that lets a viewer see them. Mirrored
    /// from `Hub::node_hidden` (shared across hubs via `SharedNames`).
    pub(super) node_hidden: std::collections::HashMap<u128, mod_api::PermissionNode>,
}
