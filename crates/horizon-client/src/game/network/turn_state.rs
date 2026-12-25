//! State that can outlive a guest turn, and the records lent to a nested turn.

use super::*;

#[derive(Default)]
pub(super) struct ItemUse {
    /// Item being used (eaten): hotbar slot and ticks used.
    pub(super) active: Option<(usize, u32)>,
    /// `getUseDuration` at the use's start, as a mod left it (`game/items/item_use.rs`).
    pub(super) duration: i32,
    /// What that use began with (`useItem`) and whether a mod set its ticks left
    /// (`game/items/item_use.rs`).
    pub(super) start: using_item::UseStart,
}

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
pub(super) struct ActingGuest {
    pub(super) connection: Option<u32>,
    /// The name of the guest `connection` acts for (`Player.getName`).
    pub(super) name: Option<String>,
    /// Their UUID (`Player.getUUID`).
    pub(super) uuid: Option<u128>,
    /// Their permission level: an op's above 0 (`PlayerList.isOp`).
    pub(super) permission: Option<u8>,
    /// The spawn protection radius that holds the acting guest back
    /// (`DedicatedServer.isUnderSpawnProtection` before the position test):
    /// None for an operator, without operators, or off a dedicated server.
    pub(super) spawn_protection: Option<i32>,
    /// Their entity id, which the hub (often taken out of `lan` while they
    /// act) would otherwise have to be asked for.
    pub(super) entity: Option<u32>,
    /// Whether the player currently swapped into the game is connectionless.
    pub(super) fake: bool,
    /// Whether the player currently swapped into the game is the hidden virtual operator.
    pub(super) virtual_operator: bool,
}

#[derive(Default)]
pub(super) struct GuestOutbox {
    /// Packets for the guest acting now, sent once its action returns.
    pub(super) packets: Vec<horizon_protocol::packets::play::Clientbound>,
    /// The acting guest's cooldowns, as (item, ticks): their packet needs the
    /// hub's item registry, which the guest's turn does not hold.
    pub(super) cooldowns: Vec<(Arc<str>, i32)>,
    /// The acting guest's own entity events (`ServerPlayer.connection.send`),
    /// sent with their entity id, which the guest's turn does not hold.
    pub(super) entity_events: Vec<i8>,
    /// The acting guest's equipment breaks (`onEquippedItemBroken`'s entity
    /// events), broadcast with their entity id once their turn ends.
    pub(super) equipment_breaks: Vec<i8>,
    /// `Level.playSound(player, …)` of the acting guest (event, position,
    /// volume, pitch and the `SoundSource` the vanilla caller names): sent to
    /// everyone near but that guest, whose own client plays it.
    pub(super) level_sounds: Vec<(String, [f64; 3], f32, f32, mod_api::SoundSource)>,
    /// `Player.playSound` of the acting guest (event, position, volume,
    /// pitch): `level.playSound(player, ...)` leaves the guest out, whose
    /// own client plays it.
    pub(super) player_sounds: Vec<(String, [f64; 3], f32, f32)>,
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
