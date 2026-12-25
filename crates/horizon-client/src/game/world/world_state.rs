//! World-local state and server work retained between ticks.

use super::*;

/// A level's loaded and ticking columns. Each dimension keeps its own tickets,
/// membership changes, warm-tier sweep and palette filters while parked.
#[derive(Default)]
pub(super) struct ChunkActivity {
    pub(super) tickets: horizon_client::ticket_levels::ChunkTickets,
    pub(super) ticking: horizon_client::tick_chunk_membership::TickChunkMembership,
    pub(super) tiers: horizon_client::terrain_tiers::TerrainTiers,
    pub(super) random_sections: horizon_client::random_tick_sections::RandomTickSections,
    /// Chunks ready for the marks generation left for `postprocess_chunks`.
    pub(super) postprocess: horizon_client::postprocess_ready::PostprocessReady,
}
#[derive(Default)]
pub(super) struct FarTerrain {
    pub(super) tiles: Option<horizon_client::lod::Lod>,
    pub(super) request: Option<integrated::LodRequest>,
    pub(super) source_attempted: bool,
    pub(super) cache_invalidated: bool,
    pub(super) cache_validated: bool,
    /// Whether the next far terrain created should arm its world-entry
    /// first-load hold (`Lod::arm_first_load`).
    pub(super) first_load: bool,
    pub(super) observe: horizon_client::fast_hash::FxHashSet<(i32, i32)>,
    /// The server level far terrain keeps the chunks of.
    pub(super) level: Option<String>,
    /// Beacon beam sections kept after their chunk unloads, so far terrain
    /// LOD still draws their beams (`beacon_geometry` refreshes them).
    pub(super) beacons: HashMap<(i32, i32, i32), Vec<(u32, i32)>>,
    /// The detail revision, centre and radius `Lod::update` last had covered for.
    pub(super) covered_at: Option<(u64, (i32, i32), i32)>,
}

impl FarTerrain {
    /// Caller cancels remote samplers first: dropping their tile source waits for them.
    pub(super) fn clear(&mut self) {
        self.tiles = None;
        if let Some(request) = self.request.take() {
            // The server may already have published edits for the next level.
            drop(horizon_client::lan::handoff::take_changed(request.dim.id()));
        }
        self.source_attempted = false;
        self.observe.clear();
        self.beacons.clear();
        self.covered_at = None;
    }
}

pub(super) struct ViewStatus {
    /// Whether the view's columns have all arrived, and how new it is: large
    /// translucent pages wait for both before they shrink (`set_terrain_loading`).
    pub(super) view: horizon_client::streaming::ViewArrival,
    /// Whether the view's outermost columns are still on their way from a
    /// server, as the last `update_world` saw them (`ViewArrival::arriving`):
    /// `Streaming` cannot see columns the server has not sent yet.
    pub(super) arriving: bool,
    pub(super) release: world_update::ViewRelease,
    /// When [`Game::trim_room`] last ran.
    pub(super) trimmed_at: Instant,
    /// The far terrain distance `apply_settings` last applied: a smaller one
    /// arms the same settled release as a smaller render distance (#19332).
    pub(super) applied_far_distance: u32,
}

impl Default for ViewStatus {
    fn default() -> Self {
        Self {
            view: Default::default(),
            arriving: false,
            release: Default::default(),
            trimmed_at: Instant::now(),
            applied_far_distance: 0,
        }
    }
}

impl ViewStatus {
    /// A far-distance decrease starts a fresh release, even if a previous shrink is still settling.
    pub(super) fn set_far_distance(&mut self, distance: u32) -> bool {
        let shrank = distance < std::mem::replace(&mut self.applied_far_distance, distance);
        if shrank {
            self.release.arm();
        }
        shrank
    }
}

/// Block-entity work that follows both a parked level and a worker's chunks.
#[derive(Default)]
pub(super) struct BlockActivity {
    pub(super) hoppers:
        horizon_client::fast_hash::FxHashMap<(i32, i32, i32), machines::HopperState>,
    /// `ContainerOpenersCounter`, including both the host and guests.
    pub(super) lid_openers: HashMap<(i32, i32, i32), i32>,
    pub(super) lectern_pulses: Vec<((i32, i32, i32), i32)>,
}

impl BlockActivity {
    pub(super) fn absorb(&mut self, region: &mut Self) {
        self.hoppers.extend(region.hoppers.drain());
        self.lid_openers.extend(region.lid_openers.drain());
        self.lectern_pulses.append(&mut region.lectern_pulses);
    }
}
pub(super) struct Autosave {
    pub(super) players: horizon_client::lan::playerdata::Autosaves,
    pub(super) notify: bool,
    /// This game's world is autosaving this tick (`MinecraftServer.isSaving`).
    pub(super) active: bool,
    /// `MinecraftServer.ticksUntilAutosave`: the ticks left before the next
    /// autosave, counted down a tick at a time.
    pub(super) ticks_until: i64,
    /// Autosaves that failed in a row since the last one that wrote the world: each is tried again
    /// `AUTOSAVE_RETRY_TICKS` later (game/world/levels.rs), and only some are logged.
    pub(super) failures: u32,
}

impl Default for Autosave {
    fn default() -> Self {
        Self {
            players: Default::default(),
            notify: false,
            active: false,
            // `computeNextAutosaveInterval` at the clock's 20 ticks a second.
            ticks_until: 6000,
            failures: 0,
        }
    }
}

#[derive(Default)]
pub(super) struct SpawnSearch {
    /// The world spawn search's origin chunk and fallback height, once known.
    pub(super) origin: Option<((i32, i32), i32)>,
    /// `native_create_spawn_position` was asked, and a mod chose the spawn.
    pub(super) hook_fired: bool,
    pub(super) hook_cancelled: bool,
    /// A reset of the vanilla levels cleared the world spawn: the Overworld's tick finds it again, in the new terrain.
    pub(super) world_pending: bool,
    pub(super) spiral: horizon_client::world_spawn::ChunkSpiral,
    /// A new player's spawn search, while its candidates' chunks load.
    pub(super) player: Option<horizon_client::world_spawn::PlayerSpawnFinder>,
    pub(super) pending: Vec<PendingJoin>,
    /// Chunks a spawn search waits for, by the level that must load them,
    /// kept loading beside that level's own (taken by its `update_world`;
    /// another level's update leaves them for their own).
    pub(super) wait: Vec<(Dim, (i32, i32))>,
}

/// The announcement and entity snapshot are retained only for an actual wait.
pub(super) struct PendingJoin {
    pub(super) conn: u32,
    pub(super) entities: Vec<horizon_client::lan::entity::EntityState>,
    pub(super) renamed: Option<String>,
    pub(super) spawn: initial_spawn::JoinSpawn,
}

impl SpawnSearch {
    pub(super) fn defer_join(
        &mut self,
        conn: u32,
        entities: &[horizon_client::lan::entity::EntityState],
        spawn: initial_spawn::JoinSpawn,
    ) {
        self.pending.push(PendingJoin {
            conn,
            entities: entities.to_vec(),
            renamed: None,
            spawn,
        });
    }
}
#[derive(Default)]
pub(super) struct MobCredit {
    /// Mobs a player hurt (`LivingEntity.lastHurtByPlayer`), by player UUID.
    pub(super) last_hurt_by_player: HashMap<u32, combat::PlayerCredit>,
    /// Leashed mobs a player killed, with the killer's UUID: the lead drops
    /// on the corpse's next tick (`Leashable.tickLeash`), for the mods. With
    /// the corpse's dimension: each level's tick prunes only its own.
    pub(super) lead_killers: HashMap<u32, (u128, Dim)>,
    /// Animals a player fed into love (`Animal.loveCause`), with the guest it was by
    /// connection (None: the host). Breeding credits them, wherever they are.
    pub(super) love_cause: HashMap<u32, Option<u32>>,
    /// Mobs whose death (`LivingEntity.die`) has been handled.
    /// Looked up per mob each tick: a fast hasher (never iterated).
    pub(super) died: horizon_client::fast_hash::FxHashSet<u32>,
}

#[derive(Default)]
pub(super) struct LevelTransfers {
    /// A server's players on their way to another level, each waiting for
    /// the destination to load around them.
    pub(super) server_trips: Vec<server_travel::Trip>,
    /// Players a command sends to another level, once it has run.
    pub(super) teleports: Vec<server_travel::LevelTeleport>,
    /// Teleports a command made inside a level, for `native_player_teleported`
    /// once the player's move has reached their client (`leave_guest`).
    pub(super) teleport_notes: Vec<server_travel::TeleportNote>,
    /// The next enter_dimension call comes from an End portal.
    pub(super) end_portal_travel: bool,
}

#[derive(Default)]
pub(super) struct SpatialIndexes {
    /// Scratch for one falling model's slot list, reused across the blocks of a frame.
    pub(super) falling_slots: RefCell<Vec<u32>>,
    /// `falling` by network id, for the packets that name one (`mob_index::IdIndex`).
    pub(super) falling: mob_index::IdIndex,
    /// `tnts` by network id, likewise.
    pub(super) tnt: mob_index::IdIndex,
    /// `dropped` by network id, likewise.
    pub(super) dropped: mob_index::IdIndex,
    /// `orbs` by network id, likewise.
    pub(super) orbs: mob_index::IdIndex,
}

#[derive(Default)]
pub(super) struct GameTestState {
    /// The resolved batches and test functions of the open world.
    pub(super) defs: test_instances::Tests,
    /// An empty registry after world open is authoritative, not a prepared-data lookup.
    pub(super) defs_snapshot: bool,
    pub(super) timelines: HashMap<Dim, (Vec<String>, Environment)>,
    /// `GameTestBlockHighlightRenderer.markers`: block, text, removal time.
    pub(super) highlights: HashMap<(i32, i32, i32), (String, std::time::Instant)>,
    /// `GameTestTicker.SINGLETON`: the game tests running on this server.
    pub(super) tests: game_tests::GameTests,
}

#[derive(Default)]
pub(super) struct KineticHits {
    /// `LivingEntity.recentKineticEnemies`: when each player (a guest, or the
    /// window's own) last stabbed each entity this use.
    pub(super) stabbed: HashMap<(Option<u32>, u32), i64>,
    /// The `stabbed` keys this use stabbed on a projectile: the spear_mobs
    /// trigger counts only living entities among the stabbed.
    pub(super) stabbed_projectiles: HashSet<(Option<u32>, u32)>,
    /// End crystals are also excluded from the living-entity count.
    pub(super) stabbed_crystals: HashSet<(Option<u32>, u32)>,
    /// The other players the acting player's spear can reach this turn,
    /// taken from the hub before it (`spear_players`).
    pub(super) stab_players: Vec<spear_players::StabPlayer>,
    /// Spear stabs on players worked out in a guest's turn, landed once the
    /// hub is back (`land_player_stabs`).
    pub(super) player_stabs: Vec<spear_players::StabBatch>,
    /// `LivingEntity.lastKineticHitFeedbackTime` of the entities that felt a
    /// spear's hit (`spear::OWN` is this window's player), in game time.
    pub(super) feedback: HashMap<i32, i64>,
}

#[derive(Default)]
pub(super) struct BlockEntityTick {
    pub(super) key: Option<block_entity_tick_items::Key>,
    pub(super) items: Option<Box<block_entity_tick_items::Scope>>,
    /// Shapes a block entity published from inside its own tick (`shapes`).
    pub(super) shapes: Option<Box<block_entity_tick_shapes::Scope>>,
}
