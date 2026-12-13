#![cfg(feature = "state-digest")]
//! Per-level-tick state digest to `HORIZON_STATE_DIGEST` (`_DETAIL=1` adds per-entity lines), and the
//! shared state dump to `HORIZON_STATE_DUMP`: JSONL in the format vanilla's StateDumpAgent writes
//! (docs/shared-state-dump.md), so the two engines' ticks can be diffed field by field.
use super::{
    Dim, FallingBlock, Game, boats,
    entity::{Entity as _, EntityHandle, entity_lists_of, with_entity},
    fireworks, general, minecarts,
    persist::{OffLevel, PassengerSlot, RemovedVehicle},
    tnt, trident,
};
use horizon_client::join_seq::JoinSeq;
use horizon_core::{geometry::Vec3, nbt::Tag, random::LegacyRandom};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    io::Write,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Instant,
};

struct Sink {
    out: std::io::BufWriter<std::fs::File>,
    detail: bool,
    nanos: u128,
    lines: u64,
}

fn sink() -> Option<&'static Mutex<Sink>> {
    static SINK: OnceLock<Option<Mutex<Sink>>> = OnceLock::new();
    SINK.get_or_init(|| {
        let path = std::env::var_os("HORIZON_STATE_DIGEST")?;
        let file = std::fs::File::create(&path).ok()?;
        Some(Mutex::new(Sink {
            out: std::io::BufWriter::new(file),
            detail: std::env::var("HORIZON_STATE_DIGEST_DETAIL").is_ok_and(|v| v == "1"),
            nanos: 0,
            lines: 0,
        }))
    })
    .as_ref()
}

fn dump_sink() -> Option<&'static Mutex<std::io::BufWriter<std::fs::File>>> {
    static SINK: OnceLock<Option<Mutex<std::io::BufWriter<std::fs::File>>>> = OnceLock::new();
    SINK.get_or_init(|| {
        let path = std::env::var_os("HORIZON_STATE_DUMP")?;
        match std::fs::File::create(&path) {
            Ok(file) => Some(Mutex::new(std::io::BufWriter::new(file))),
            Err(err) => {
                eprintln!(
                    "HORIZON_STATE_DUMP: cannot open {}: {err}",
                    std::path::Path::new(&path).display()
                );
                None
            }
        }
    })
    .as_ref()
}

/// Set once a dump write or flush has failed, so the loss is reported once, not per tick.
static DUMP_FAILED: AtomicBool = AtomicBool::new(false);

/// `JoinSeq::upcoming()` at `digest-sync`: join numbers are hashed relative to it, as the counter is process-wide.
static JOIN_BASE: AtomicU64 = AtomicU64::new(0);

fn relative(seq: u64) -> u64 {
    seq.wrapping_sub(JOIN_BASE.load(Ordering::Relaxed))
}

/// Set by `digest-sync` on the integrated server. The join counter is one per process, and the window's own
/// client world joins entities into it between the server thread's joins, so its numbers are not
/// reproducible there. The digest then hashes the entity's place in the join-order walk instead, which keeps the order.
static RANKED_JOINS: AtomicBool = AtomicBool::new(false);

/// What the digest records of a join number: the number relative to the sync, or the entity's rank in the walk.
fn join_key(seq: u64, rank: u64) -> u64 {
    if RANKED_JOINS.load(Ordering::Relaxed) {
        rank
    } else {
        relative(seq)
    }
}

fn hasher() -> DefaultHasher {
    DefaultHasher::new()
}

fn vec3(h: &mut impl Hasher, v: Vec3) {
    v.x.to_bits().hash(h);
    v.y.to_bits().hash(h);
    v.z.to_bits().hash(h);
}

fn random_words(r: &LegacyRandom) -> (u64, Option<u64>) {
    (r.state(), r.cached_gaussian().map(f64::to_bits))
}

/// Health, own random and kind fields the `Entity` trait does not expose.
trait DigestParts {
    fn health_bits(&self) -> Option<u64> {
        None
    }
    fn own_random(&self) -> Option<&LegacyRandom> {
        None
    }
    fn extra(&self) -> i64 {
        0
    }
}

impl DigestParts for horizon_client::mobs::Mob {
    fn health_bits(&self) -> Option<u64> {
        Some(u64::from(self.health.to_bits()))
    }
    fn own_random(&self) -> Option<&LegacyRandom> {
        Some(&self.random)
    }
}
impl DigestParts for horizon_client::entities::ItemEntity {
    fn health_bits(&self) -> Option<u64> {
        Some(self.health as u64)
    }
    fn own_random(&self) -> Option<&LegacyRandom> {
        Some(&self.random)
    }
    fn extra(&self) -> i64 {
        (i64::from(self.stack.count) << 32) | i64::from(self.age as u32)
    }
}
impl DigestParts for boats::Boat {
    fn own_random(&self) -> Option<&LegacyRandom> {
        Some(&self.random)
    }
}
impl DigestParts for minecarts::Minecart {
    fn health_bits(&self) -> Option<u64> {
        Some(u64::from(self.damage.to_bits()))
    }
    fn own_random(&self) -> Option<&LegacyRandom> {
        Some(&self.random)
    }
}
impl DigestParts for horizon_client::entities::ArmorStand {
    fn health_bits(&self) -> Option<u64> {
        Some(u64::from(self.health.to_bits()))
    }
}
impl DigestParts for tnt::PrimedTnt {
    fn extra(&self) -> i64 {
        i64::from(self.fuse)
    }
}
impl DigestParts for FallingBlock {}
impl DigestParts for horizon_client::entities::ExperienceOrb {
    fn health_bits(&self) -> Option<u64> {
        Some(self.health as u64)
    }
    fn extra(&self) -> i64 {
        i64::from(self.value)
    }
}
impl DigestParts for horizon_client::projectiles::Projectile {
    fn own_random(&self) -> Option<&LegacyRandom> {
        self.arrow.as_ref().map(|_| &*self.random.0)
    }
}
impl DigestParts for fireworks::Rocket {}
impl DigestParts for general::GeneralRow {}
impl DigestParts for trident::ThrownTrident {
    fn own_random(&self) -> Option<&LegacyRandom> {
        Some(&self.random)
    }
}

impl Game<'_> {
    /// The end of one level's tick: append its digest line.
    pub(super) fn state_digest_tick(&mut self, dim: Dim, running: Option<bool>) {
        // The digest and the dump are independent sinks: either env var alone turns its half on.
        let dumping = dump_sink().is_some();
        let mut sink = sink().map(|sink| sink.lock().unwrap());
        if sink.is_none() && !dumping {
            return;
        }
        let start = Instant::now();
        let detail = sink.as_ref().is_some_and(|sink| sink.detail);
        let mut details = String::new();
        let mut dump_entities: Vec<serde_json::Value> = Vec::new();
        let (mut entities, mut randoms) = (hasher(), hasher());
        let (mut count, mut with_random) = (0u64, 0u64);
        let mut visit = |handle: EntityHandle, seq: JoinSeq| {
            with_entity!(self, handle, e => {
                let mut one = hasher();
                std::mem::discriminant(&handle).hash(&mut one);
                e.native_type().hash(&mut one);
                e.id().hash(&mut one);
                join_key(seq.get(), count).hash(&mut one);
                vec3(&mut one, e.position());
                vec3(&mut one, e.velocity());
                let [yaw, pitch] = e.rotation();
                yaw.to_bits().hash(&mut one);
                pitch.to_bits().hash(&mut one);
                e.health_bits().hash(&mut one);
                e.is_removed().hash(&mut one);
                e.extra().hash(&mut one);
                let one = one.finish();
                one.hash(&mut entities);
                count += 1;
                let random = e.own_random().map(random_words);
                if dumping {
                    let (p, v) = (e.position(), e.velocity());
                    let health = if e.is_living() {
                        e.health_bits().map(|bits| num(f64::from(f32::from_bits(bits as u32))))
                    } else {
                        None
                    };
                    dump_entities.push(serde_json::json!({
                        "health": health.unwrap_or(serde_json::Value::Null),
                        "id": e.id(),
                        "motion": [num(v.x), num(v.y), num(v.z)],
                        "pos": [num(p.x), num(p.y), num(p.z)],
                        "random": e.own_random().map_or(serde_json::Value::Null, random_json),
                        "rotation": [num(f64::from(e.rotation()[0])), num(f64::from(e.rotation()[1]))],
                        "type": e.native_type().into_owned(),
                        "uuid": self.persist.uuid_of(e.id()).map(uuid_string),
                    }));
                }
                if let Some(words) = random {
                    e.id().hash(&mut randoms);
                    words.hash(&mut randoms);
                    with_random += 1;
                }
                if detail {
                    let (p, v) = (e.position(), e.velocity());
                    details.push_str(&format!(
                        "  e {} {} id={} join={} pos={:?} vel={:?} rot={:?} health={:?} removed={} extra={} random={:?}\n",
                        count - 1,
                        e.native_type(),
                        e.id(),
                        join_key(seq.get(), count - 1),
                        [p.x, p.y, p.z],
                        [v.x, v.y, v.z],
                        e.rotation(),
                        e.health_bits(),
                        e.is_removed(),
                        e.extra(),
                        random,
                    ));
                }
            })
        };
        let walk = entity_lists_of!(self).walk_in_join_order(&mut visit);
        let walk_error = walk.err().map(|e| format!("{e:?}"));
        if walk_error.is_some() {
            // The join-order walk refused the lists; hash them list by list instead.
            for handle in self.entity_handles() {
                visit(handle, JoinSeq::UNJOINED);
            }
        }

        let mut block_entities = hasher();
        let tickers = self.world.block_entities.ticker_slots();
        let mut be_count = 0u64;
        for &(pos, slot) in tickers.iter() {
            let Some(e) = self.world.block_entities.get(&pos) else {
                continue;
            };
            let name = self.data_block_name([pos.0, pos.1, pos.2]);
            let tag = horizon_client::save::block_entity_encode::encode(pos, e, &name);
            let mut one = hasher();
            pos.hash(&mut one);
            slot.hash(&mut one);
            name.hash(&mut one);
            tag.hash(&mut one);
            let one = one.finish();
            one.hash(&mut block_entities);
            be_count += 1;
            if detail {
                details.push_str(&format!("  be {pos:?} slot={slot} {name} {one:016x}\n"));
            }
        }

        let mut player_entries = self.collect_player_digest_entries(dim);
        let (player_count, players_hash) = hash_players(&mut player_entries, detail, &mut details);

        let mut seat_entries = self.collect_seat_digest_entries(dim);
        let (seat_count, seats_hash) = hash_seats(&mut seat_entries, detail, &mut details);

        let mut retained_entries = self.collect_retained_digest_entries();
        let (retained_count, retained_hash) =
            hash_retained(&mut retained_entries, detail, &mut details);

        let level_random = random_words(&self.world.random);
        let next_join = join_key(JoinSeq::upcoming().get(), count);
        let mut ticks = hasher();
        let block_ticks = sorted_ticks(&self.block_ticks.blocks);
        let fluid_ticks = sorted_ticks(&self.block_ticks.fluids);
        block_ticks.hash(&mut ticks);
        fluid_ticks.hash(&mut ticks);

        let line = format!(
            "tick={} dim={} run={} entities={count}:{:016x} randoms={with_random}:{:016x} \
             block_entities={be_count}:{:016x} players={player_count}:{players_hash:016x} \
             seats={seat_count}:{seats_hash:016x} retained={retained_count}:{retained_hash:016x} \
             level_random={:012x}/{:?}/{} counters={}/{} \
             scheduled={}/{}:{:016x}{}\n",
            self.world.game_time,
            dim.id(),
            match running {
                Some(true) => "1",
                Some(false) => "0",
                None => "-",
            },
            entities.finish(),
            randoms.finish(),
            block_entities.finish(),
            level_random.0,
            level_random.1,
            self.block_ticks.random_tick_value,
            self.next_entity,
            next_join,
            block_ticks.len(),
            fluid_ticks.len(),
            ticks.finish(),
            walk_error.map_or(String::new(), |e| format!(" walk_error={e}")),
        );
        if let Some(sink) = &mut sink {
            sink.nanos += start.elapsed().as_nanos();
            sink.lines += 1;
            let (nanos, lines) = (sink.nanos, sink.lines);
            let _ = sink.out.write_all(line.as_bytes());
            let _ = sink.out.write_all(details.as_bytes());
            let _ = writeln!(sink.out, "  cost_total_ns={nanos} lines={lines}");
            let _ = sink.out.flush();
        }
        drop(sink);

        if dumping {
            let bes: Vec<_> = self.world.block_entities.entries().collect();
            let modelled: std::collections::HashSet<(i32, i32, i32)> =
                bes.iter().map(|(pos, _)| **pos).collect();
            let table = &self.res.behaviours().table;
            let block_ticks = dump_ticks(&block_ticks, |kind| {
                if (kind as usize) < table.block_count() && kind <= u32::from(u16::MAX) {
                    table
                        .info(horizon_world::level::states::BlockId(kind as u16))
                        .name
                        .to_string()
                } else {
                    format!("block#{kind}")
                }
            });
            let fluid_ticks = dump_ticks(&fluid_ticks, |kind| {
                horizon_world::fluid::FluidKind::from_tick_id(kind)
                    .map(|fluid| fluid.name().to_string())
                    .unwrap_or_else(|| format!("fluid#{kind}"))
            });
            let mut be_rows: Vec<((i32, i32, i32), serde_json::Value)> = bes
                .iter()
                .map(|(pos, e)| {
                    let name = self.data_block_name([pos.0, pos.1, pos.2]);
                    let mut tag =
                        horizon_client::save::block_entity_encode::encode(**pos, e, &name);
                    // Transient machine state a save overlays on the encode (world/persist.rs):
                    // the hopper's transfer cooldown and the comparator's output signal.
                    if let horizon_core::nbt::Tag::Compound(c) = &mut tag {
                        if name == "minecraft:hopper"
                            && let Some(state) = self.hoppers.get(pos)
                        {
                            c.insert(
                                "TransferCooldown".into(),
                                horizon_core::nbt::Tag::Int(state.cooldown),
                            );
                        }
                        if name == "minecraft:comparator"
                            && let Some(output) = self.block_ticks.comparator_outputs.get(
                                &horizon_core::position::BlockPos {
                                    x: pos.0,
                                    y: pos.1,
                                    z: pos.2,
                                },
                            )
                        {
                            c.insert("OutputSignal".into(), horizon_core::nbt::Tag::Int(*output));
                        }
                    }
                    let (id, data) = be_bookkeeping(&tag);
                    (
                        **pos,
                        serde_json::json!({"data": data, "pos": [pos.0, pos.1, pos.2], "type": id}),
                    )
                })
                .collect();
            // A loaded comparator may have no modelled block entity: its saved compound stays in
            // the chunk's extras and only its signal is loaded (into `comparator_outputs`), which
            // save prep (`attach_save_data`) merges back. Mirror that here or the dump omits it.
            for (pos, output) in &self.block_ticks.comparator_outputs {
                let at = (pos.x, pos.y, pos.z);
                if modelled.contains(&at)
                    || self.data_block_name([pos.x, pos.y, pos.z]) != "minecraft:comparator"
                {
                    continue;
                }
                let mut tag = self
                    .world
                    .chunks
                    .get_chunk(pos.x >> 4, pos.z >> 4)
                    .and_then(|chunk| chunk.saved.as_deref())
                    .and_then(|saved| {
                        saved.block_entities.iter().find(|tag| {
                            let tagged = [tag.get("x"), tag.get("y"), tag.get("z")]
                                .map(|v| horizon_client::save::number(v).unwrap_or(0) as i32);
                            tagged == [pos.x, pos.y, pos.z]
                                && be_bookkeeping(tag).0 == "minecraft:comparator"
                        })
                    })
                    .cloned()
                    .unwrap_or_else(|| {
                        horizon_core::nbt::Tag::compound([
                            (
                                "id",
                                horizon_core::nbt::Tag::String("minecraft:comparator".into()),
                            ),
                            ("x", horizon_core::nbt::Tag::Int(pos.x)),
                            ("y", horizon_core::nbt::Tag::Int(pos.y)),
                            ("z", horizon_core::nbt::Tag::Int(pos.z)),
                        ])
                    });
                if let horizon_core::nbt::Tag::Compound(c) = &mut tag {
                    c.insert("OutputSignal".into(), horizon_core::nbt::Tag::Int(*output));
                }
                let (id, data) = be_bookkeeping(&tag);
                be_rows.push((
                    at,
                    serde_json::json!({"data": data, "pos": [pos.x, pos.y, pos.z], "type": id}),
                ));
            }
            be_rows.sort_by_key(|(pos, _)| *pos);
            let line = serde_json::json!({
                "block_entities": be_rows.into_iter().map(|(_, row)| row).collect::<Vec<_>>(),
                // `next_entity` holds the last assigned id (allocation increments then assigns);
                // the dump's counter is the next value, as vanilla's `ENTITY_COUNTER + 1` is.
                "counters": {"next_entity": self.next_entity.wrapping_add(1)},
                "dimension": dim.id(),
                "entities": dump_entities,
                "level_random": random_json(&self.world.random),
                "rand_value": self.block_ticks.random_tick_value,
                "scheduled_ticks": {"block": block_ticks, "fluid": fluid_ticks},
                "tick": self.world.game_time,
                "version": 1,
            });
            if let Some(sink) = dump_sink() {
                let mut sink = sink.lock().unwrap();
                let result = sink
                    .write_all(format!("{line}\n").as_bytes())
                    .and_then(|()| sink.flush());
                if let Err(err) = result
                    && !DUMP_FAILED.swap(true, Ordering::Relaxed)
                {
                    eprintln!("HORIZON_STATE_DUMP: writing the dump failed: {err}");
                }
            }
        }
    }

    /// The integrated server's `digest-sync` calls this: see `RANKED_JOINS`.
    pub(super) fn state_digest_rank_joins(&self) {
        RANKED_JOINS.store(true, Ordering::Relaxed);
    }

    /// `digest-sync U E S`: the command harness's `sync_randoms`, from a dedicated server's console or the integrated server's owner console (`horizon-ctl command`).
    pub(super) fn state_digest_sync(&mut self, args: &[&str]) -> Result<(), String> {
        let [u, e, s] = args else {
            return Err("digest-sync UNIQUIFIER ENTITY_ID LEVEL_SEED".into());
        };
        let num = |v: &str| v.parse::<i64>().map_err(|err| format!("{v}: {err}"));
        let (u, e, s) = (num(u)?, num(e)?, num(s)?);
        horizon_client::random_source::set_thread_uniquifier(u)?;
        self.next_entity = u32::try_from(e).map_err(|err| err.to_string())?;
        horizon_core::random::RandomSource::set_seed(&mut self.world.random, s);
        JOIN_BASE.store(JoinSeq::upcoming().get(), Ordering::Relaxed);
        Ok(())
    }

    fn collect_player_digest_entries(&self, dim: Dim) -> Vec<PlayerDigestEntry> {
        let mut entries = Vec::new();
        if let Some(p) = &self.player {
            entries.push(PlayerDigestEntry {
                sort_key: (0, 0, 0, 0),
                label: "local".to_owned(),
                name: String::new(),
                entity_id: 0,
                placed: true,
                dead: p.health.health() <= 0.0,
                death_time: 0,
                game_mode: self.mode_id(),
                ticks: 0,
                pos: [p.position.x, p.position.y, p.position.z],
                vel: [p.velocity.x, p.velocity.y, p.velocity.z],
                rot: [self.yaw, self.pitch, p.head_yaw],
                on_ground: p.ground.on_ground,
                is_passenger: p.is_passenger,
                flags: u8::from(p.swimming)
                    | (u8::from(p.flying) << 1)
                    | (u8::from(p.spectator) << 2),
                fire_ticks: p.fire_ticks,
                air: p.air,
                fall_distance: p.fall_distance,
                health: p.health.health(),
                absorption: p.health.absorption(),
                food: p.health.food.food,
                saturation: p.health.food.saturation,
                xp_level: self.experience.level,
                xp_total: self.experience.total,
                score: self.experience.score,
                vehicle: self.riding,
                vehicle_order: 0,
                random: Some(random_words(&p.random)),
            });
        }
        if let Some(host) = &self.lan {
            for g in host.hub.guests.as_slice() {
                if g.dimension != dim.id() {
                    continue;
                }
                let motion = g.motion.as_deref();
                entries.push(PlayerDigestEntry {
                    sort_key: (1, g.uuid, g.entity_id, g.conn),
                    label: format!("guest:{:032x}", g.uuid),
                    name: g.name.clone(),
                    entity_id: g.entity_id,
                    placed: g.placed,
                    dead: g.dead,
                    death_time: g.death_time,
                    game_mode: g.game_mode,
                    ticks: g.ticks,
                    pos: g.position,
                    vel: motion.map_or([0.0; 3], |m| [m.velocity.x, m.velocity.y, m.velocity.z]),
                    rot: [g.yaw, g.pitch, g.head_yaw],
                    on_ground: g.on_ground,
                    is_passenger: motion.is_some_and(|m| m.is_passenger),
                    flags: u8::from(g.sneaking)
                        | (u8::from(g.sprinting) << 1)
                        | (u8::from(g.fall_flying) << 2)
                        | (u8::from(g.sleeping) << 3),
                    fire_ticks: motion.map_or(0, |m| m.fire_ticks),
                    air: motion.map_or(0, |m| m.air),
                    fall_distance: motion.map_or(0.0, |m| m.fall_distance),
                    health: g.health,
                    absorption: motion
                        .map(|m| m.health.absorption())
                        .or(g.saved_absorption)
                        .unwrap_or(0.0),
                    food: g.food,
                    saturation: g.saturation,
                    xp_level: g.xp_level,
                    xp_total: g.xp_total,
                    score: g.score,
                    vehicle: g.vehicle,
                    vehicle_order: g.vehicle_order,
                    random: motion.map(|m| random_words(&m.random)),
                });
            }
        }
        entries
    }

    fn collect_seat_digest_entries(&self, dim: Dim) -> Vec<SeatDigestEntry> {
        let mut entries = Vec::new();
        for (&vehicle, slots) in &self.persist.passenger_slots {
            let slot_hashes: Vec<SeatSlotDigest> = slots
                .iter()
                .map(|slot| match slot {
                    PassengerSlot::Live(id) => SeatSlotDigest::Live(*id),
                    PassengerSlot::Saved(tag) => SeatSlotDigest::Saved(hash_tag(tag)),
                })
                .collect();
            entries.push(SeatDigestEntry::PassengerSlots {
                vehicle,
                slots: slot_hashes,
            });
        }
        for m in self.mobs.iter() {
            if m.extra.mount.is_some() || m.extra.rider.is_some() {
                entries.push(SeatDigestEntry::MobSeat {
                    id: m.id,
                    mount: m.extra.mount,
                    order: m.extra.vehicle_order,
                    rider: m.extra.rider,
                });
            }
            if let Some(owner) = m.extra.owner {
                entries.push(SeatDigestEntry::MobOwner { id: m.id, owner });
            }
        }
        if let Some(vehicle) = self.riding {
            entries.push(SeatDigestEntry::PlayerSeat {
                player: "local".to_owned(),
                vehicle,
                order: 0,
            });
        }
        if let Some(host) = &self.lan {
            for g in host.hub.guests.as_slice() {
                if g.dimension == dim.id()
                    && let Some(vehicle) = g.vehicle
                {
                    entries.push(SeatDigestEntry::PlayerSeat {
                        player: format!("guest:{:032x}", g.uuid),
                        vehicle,
                        order: g.vehicle_order,
                    });
                }
            }
        }
        for p in self.creatures.projectiles.iter() {
            if p.owner.is_some()
                || p.owner_vehicle.is_some()
                || p.owner_uuid.is_some()
                || p.guest.is_some()
            {
                entries.push(SeatDigestEntry::ProjectileOwner {
                    id: p.id,
                    owner: p.owner,
                    owner_vehicle: p.owner_vehicle,
                    owner_uuid: p.owner_uuid,
                    guest: p.guest,
                });
            }
        }
        entries
    }

    fn collect_retained_digest_entries(&self) -> Vec<RetainedDigestEntry> {
        let mut entries = Vec::new();
        for (&id, obj) in &self.persist.off_level {
            let entry = match obj {
                OffLevel::Mob(m) => RetainedDigestEntry::OffLevel {
                    id,
                    kind: "mob",
                    native_type: m.native_type().into_owned(),
                    pos: [m.position.x, m.position.y, m.position.z],
                    vel: [m.velocity.x, m.velocity.y, m.velocity.z],
                    rot: m.rotation(),
                    health_bits: m.health_bits(),
                    removed: m.is_removed(),
                    mount: m.extra.mount,
                    vehicle_order: m.extra.vehicle_order,
                    random: m.own_random().map(random_words),
                },
                OffLevel::Boat(b) => RetainedDigestEntry::OffLevel {
                    id,
                    kind: "boat",
                    native_type: b.native_type().into_owned(),
                    pos: [b.position.x, b.position.y, b.position.z],
                    vel: [b.velocity.x, b.velocity.y, b.velocity.z],
                    rot: b.rotation(),
                    health_bits: b.health_bits(),
                    removed: b.is_removed(),
                    mount: None,
                    vehicle_order: 0,
                    random: b.own_random().map(random_words),
                },
                OffLevel::Cart(c) => RetainedDigestEntry::OffLevel {
                    id,
                    kind: "cart",
                    native_type: c.native_type().into_owned(),
                    pos: [c.position.x, c.position.y, c.position.z],
                    vel: [c.velocity.x, c.velocity.y, c.velocity.z],
                    rot: c.rotation(),
                    health_bits: c.health_bits(),
                    removed: c.is_removed(),
                    mount: None,
                    vehicle_order: 0,
                    random: c.own_random().map(random_words),
                },
            };
            entries.push(entry);
        }
        for (&id, vehicle) in &self.persist.removed_vehicles {
            let (kind, native_type, pos, vel, rot) = match vehicle {
                RemovedVehicle::Boat(b) => (
                    "boat",
                    b.native_type().into_owned(),
                    [b.position.x, b.position.y, b.position.z],
                    [b.velocity.x, b.velocity.y, b.velocity.z],
                    b.rotation(),
                ),
                RemovedVehicle::Cart(c) => (
                    "cart",
                    c.native_type().into_owned(),
                    [c.position.x, c.position.y, c.position.z],
                    [c.velocity.x, c.velocity.y, c.velocity.z],
                    c.rotation(),
                ),
            };
            entries.push(RetainedDigestEntry::RemovedVehicle {
                id,
                kind,
                native_type,
                pos,
                vel,
                rot,
            });
        }
        for target in &self.persist.removals {
            entries.push(RetainedDigestEntry::PendingRemoval(format!("{target:?}")));
        }
        for target in &self.persist.destroying_vehicles {
            entries.push(RetainedDigestEntry::DestroyingVehicle(format!(
                "{target:?}"
            )));
        }
        entries
    }
}

struct PlayerDigestEntry {
    sort_key: (u8, u128, i32, u32),
    label: String,
    name: String,
    entity_id: i32,
    placed: bool,
    dead: bool,
    death_time: u32,
    game_mode: i32,
    ticks: u64,
    pos: [f64; 3],
    vel: [f64; 3],
    rot: [f32; 3],
    on_ground: bool,
    is_passenger: bool,
    flags: u8,
    fire_ticks: i32,
    air: i32,
    fall_distance: f64,
    health: f32,
    absorption: f32,
    food: i32,
    saturation: f32,
    xp_level: i32,
    xp_total: i32,
    score: i32,
    vehicle: Option<u32>,
    vehicle_order: i64,
    random: Option<(u64, Option<u64>)>,
}

fn hash_players(
    entries: &mut [PlayerDigestEntry],
    detail: bool,
    details: &mut String,
) -> (u64, u64) {
    entries.sort_by_key(|e| e.sort_key);
    let mut group = hasher();
    for entry in entries.iter() {
        let mut one = hasher();
        entry.label.hash(&mut one);
        entry.name.hash(&mut one);
        entry.entity_id.hash(&mut one);
        entry.placed.hash(&mut one);
        entry.dead.hash(&mut one);
        entry.death_time.hash(&mut one);
        entry.game_mode.hash(&mut one);
        entry.ticks.hash(&mut one);
        for v in entry.pos {
            v.to_bits().hash(&mut one);
        }
        for v in entry.vel {
            v.to_bits().hash(&mut one);
        }
        for v in entry.rot {
            v.to_bits().hash(&mut one);
        }
        entry.on_ground.hash(&mut one);
        entry.is_passenger.hash(&mut one);
        entry.flags.hash(&mut one);
        entry.fire_ticks.hash(&mut one);
        entry.air.hash(&mut one);
        entry.fall_distance.to_bits().hash(&mut one);
        entry.health.to_bits().hash(&mut one);
        entry.absorption.to_bits().hash(&mut one);
        entry.food.hash(&mut one);
        entry.saturation.to_bits().hash(&mut one);
        entry.xp_level.hash(&mut one);
        entry.xp_total.hash(&mut one);
        entry.score.hash(&mut one);
        entry.vehicle.hash(&mut one);
        entry.vehicle_order.hash(&mut one);
        entry.random.hash(&mut one);
        one.finish().hash(&mut group);
        if detail {
            details.push_str(&format!(
                "  p {} name={} id={} placed={} dead={} death_time={} mode={} ticks={} \
                 pos={:?} vel={:?} rot={:?} ground={} passenger={} flags={} fire={} air={} \
                 fall={} health={} absorption={} food={} sat={} xp={}/{} score={} \
                 vehicle={:?} order={} random={:?}\n",
                entry.label,
                entry.name,
                entry.entity_id,
                entry.placed,
                entry.dead,
                entry.death_time,
                entry.game_mode,
                entry.ticks,
                entry.pos,
                entry.vel,
                entry.rot,
                entry.on_ground,
                entry.is_passenger,
                entry.flags,
                entry.fire_ticks,
                entry.air,
                entry.fall_distance,
                entry.health,
                entry.absorption,
                entry.food,
                entry.saturation,
                entry.xp_level,
                entry.xp_total,
                entry.score,
                entry.vehicle,
                entry.vehicle_order,
                entry.random,
            ));
        }
    }
    (entries.len() as u64, group.finish())
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum SeatSlotDigest {
    Live(u32),
    Saved(u64),
}

enum SeatDigestEntry {
    PassengerSlots {
        vehicle: u32,
        slots: Vec<SeatSlotDigest>,
    },
    MobSeat {
        id: u32,
        mount: Option<u32>,
        order: i64,
        rider: Option<u32>,
    },
    PlayerSeat {
        player: String,
        vehicle: u32,
        order: i64,
    },
    ProjectileOwner {
        id: u32,
        owner: Option<horizon_client_core::who::Who>,
        owner_vehicle: Option<u32>,
        owner_uuid: Option<[i32; 4]>,
        guest: Option<u32>,
    },
    MobOwner {
        id: u32,
        owner: [i32; 4],
    },
}

impl SeatDigestEntry {
    fn sort_key(&self) -> (u8, u32, &str) {
        match self {
            Self::PassengerSlots { vehicle, .. } => (0, *vehicle, ""),
            Self::MobSeat { id, .. } => (1, *id, ""),
            Self::PlayerSeat {
                player, vehicle, ..
            } => (2, *vehicle, player.as_str()),
            Self::ProjectileOwner { id, .. } => (3, *id, ""),
            Self::MobOwner { id, .. } => (4, *id, ""),
        }
    }
}

fn hash_tag(tag: &Tag) -> u64 {
    let mut h = hasher();
    tag.hash(&mut h);
    h.finish()
}

fn hash_seats(entries: &mut [SeatDigestEntry], detail: bool, details: &mut String) -> (u64, u64) {
    entries.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));
    let mut group = hasher();
    for entry in entries.iter() {
        let mut one = hasher();
        match entry {
            SeatDigestEntry::PassengerSlots { vehicle, slots } => {
                0u8.hash(&mut one);
                vehicle.hash(&mut one);
                slots.hash(&mut one);
                if detail {
                    let rendered: Vec<String> = slots
                        .iter()
                        .map(|s| match s {
                            SeatSlotDigest::Live(id) => format!("live:{id}"),
                            SeatSlotDigest::Saved(h) => format!("saved:{h:016x}"),
                        })
                        .collect();
                    details.push_str(&format!(
                        "  s slot:{vehicle} count={} entries=[{}]\n",
                        slots.len(),
                        rendered.join(","),
                    ));
                }
            }
            SeatDigestEntry::MobSeat {
                id,
                mount,
                order,
                rider,
            } => {
                1u8.hash(&mut one);
                id.hash(&mut one);
                mount.hash(&mut one);
                order.hash(&mut one);
                rider.hash(&mut one);
                if detail {
                    details.push_str(&format!(
                        "  s mob_seat:{id} mount={mount:?} order={order} rider={rider:?}\n",
                    ));
                }
            }
            SeatDigestEntry::PlayerSeat {
                player,
                vehicle,
                order,
            } => {
                2u8.hash(&mut one);
                player.hash(&mut one);
                vehicle.hash(&mut one);
                order.hash(&mut one);
                if detail {
                    details.push_str(&format!(
                        "  s player_seat:{player} vehicle={vehicle} order={order}\n",
                    ));
                }
            }
            SeatDigestEntry::ProjectileOwner {
                id,
                owner,
                owner_vehicle,
                owner_uuid,
                guest,
            } => {
                3u8.hash(&mut one);
                id.hash(&mut one);
                owner.hash(&mut one);
                owner_vehicle.hash(&mut one);
                owner_uuid.hash(&mut one);
                guest.hash(&mut one);
                if detail {
                    details.push_str(&format!(
                        "  s proj_owner:{id} owner={owner:?} owner_vehicle={owner_vehicle:?} \
                         owner_uuid={:?} guest={guest:?}\n",
                        owner_uuid.map(uuid_string),
                    ));
                }
            }
            SeatDigestEntry::MobOwner { id, owner } => {
                4u8.hash(&mut one);
                id.hash(&mut one);
                owner.hash(&mut one);
                if detail {
                    details.push_str(&format!(
                        "  s mob_owner:{id} owner={}\n",
                        uuid_string(*owner),
                    ));
                }
            }
        }
        one.finish().hash(&mut group);
    }
    (entries.len() as u64, group.finish())
}

enum RetainedDigestEntry {
    OffLevel {
        id: u32,
        kind: &'static str,
        native_type: String,
        pos: [f64; 3],
        vel: [f64; 3],
        rot: [f32; 2],
        health_bits: Option<u64>,
        removed: bool,
        mount: Option<u32>,
        vehicle_order: i64,
        random: Option<(u64, Option<u64>)>,
    },
    RemovedVehicle {
        id: u32,
        kind: &'static str,
        native_type: String,
        pos: [f64; 3],
        vel: [f64; 3],
        rot: [f32; 2],
    },
    PendingRemoval(String),
    DestroyingVehicle(String),
}

impl RetainedDigestEntry {
    fn sort_key(&self) -> (u8, u32, &str) {
        match self {
            Self::OffLevel { id, kind, .. } => (0, *id, kind),
            Self::RemovedVehicle { id, kind, .. } => (1, *id, kind),
            Self::PendingRemoval(target) => (2, 0, target.as_str()),
            Self::DestroyingVehicle(target) => (3, 0, target.as_str()),
        }
    }
}

fn hash_retained(
    entries: &mut [RetainedDigestEntry],
    detail: bool,
    details: &mut String,
) -> (u64, u64) {
    entries.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));
    let mut group = hasher();
    for entry in entries.iter() {
        let mut one = hasher();
        match entry {
            RetainedDigestEntry::OffLevel {
                id,
                kind,
                native_type,
                pos,
                vel,
                rot,
                health_bits,
                removed,
                mount,
                vehicle_order,
                random,
            } => {
                0u8.hash(&mut one);
                id.hash(&mut one);
                kind.hash(&mut one);
                native_type.hash(&mut one);
                for v in *pos {
                    v.to_bits().hash(&mut one);
                }
                for v in *vel {
                    v.to_bits().hash(&mut one);
                }
                for v in *rot {
                    v.to_bits().hash(&mut one);
                }
                health_bits.hash(&mut one);
                removed.hash(&mut one);
                mount.hash(&mut one);
                vehicle_order.hash(&mut one);
                random.hash(&mut one);
                if detail {
                    details.push_str(&format!(
                        "  r off_level:{id} kind={kind} type={native_type} pos={pos:?} \
                         vel={vel:?} rot={rot:?} health={health_bits:?} removed={removed} \
                         mount={mount:?} order={vehicle_order} random={random:?}\n",
                    ));
                }
            }
            RetainedDigestEntry::RemovedVehicle {
                id,
                kind,
                native_type,
                pos,
                vel,
                rot,
            } => {
                1u8.hash(&mut one);
                id.hash(&mut one);
                kind.hash(&mut one);
                native_type.hash(&mut one);
                for v in *pos {
                    v.to_bits().hash(&mut one);
                }
                for v in *vel {
                    v.to_bits().hash(&mut one);
                }
                for v in *rot {
                    v.to_bits().hash(&mut one);
                }
                if detail {
                    details.push_str(&format!(
                        "  r removed_vehicle:{id} kind={kind} type={native_type} pos={pos:?} \
                         vel={vel:?} rot={rot:?}\n",
                    ));
                }
            }
            RetainedDigestEntry::PendingRemoval(target) => {
                2u8.hash(&mut one);
                target.hash(&mut one);
                if detail {
                    details.push_str(&format!("  r pending_removal:{target}\n"));
                }
            }
            RetainedDigestEntry::DestroyingVehicle(target) => {
                3u8.hash(&mut one);
                target.hash(&mut one);
                if detail {
                    details.push_str(&format!("  r destroying_vehicle:{target}\n"));
                }
            }
        }
        one.finish().hash(&mut group);
    }
    (entries.len() as u64, group.finish())
}

fn num(value: f64) -> serde_json::Value {
    serde_json::Number::from_f64(value).map_or(serde_json::Value::Null, serde_json::Value::Number)
}

/// A legacy random's state, as vanilla's LegacyRandomSource exposes it: the scrambled seed and the pending gaussian's bits.
fn random_json(random: &LegacyRandom) -> serde_json::Value {
    serde_json::json!({
        "cached_gaussian_bits": random.cached_gaussian().map(f64::to_bits),
        "state": random.state(),
    })
}

/// A saved UUID's four ints (`UUIDUtil.uuidFromIntArray`) as a UUID string.
fn uuid_string(words: [i32; 4]) -> String {
    let uuid = words
        .iter()
        .fold(0u128, |uuid, w| (uuid << 32) | u128::from(*w as u32));
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        (uuid >> 96) as u32,
        (uuid >> 80) as u16,
        (uuid >> 64) as u16,
        (uuid >> 48) as u16,
        uuid & 0xffff_ffff_ffff
    )
}

/// A block entity's saved payload without the `id`/`x`/`y`/`z` bookkeeping (vanilla's `saveWithoutMetadata`):
/// the type, and the payload as shared-dump JSON. `keepPacked` is Horizon's chunk-save bookkeeping, not state.
fn be_bookkeeping(tag: &horizon_core::nbt::Tag) -> (String, serde_json::Value) {
    use horizon_core::nbt::Tag;
    let id = match tag.get("id") {
        Some(Tag::String(id)) => id.to_string_lossy(),
        _ => String::new(),
    };
    let data = match tag {
        Tag::Compound(map) => {
            let kept: horizon_core::nbt::Compound = map
                .iter()
                .filter(|(key, _)| {
                    !matches!(
                        key.to_string_lossy().as_str(),
                        "id" | "x" | "y" | "z" | "keepPacked"
                    )
                })
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
            tag_json(&Tag::Compound(kept))
        }
        other => tag_json(other),
    };
    (id, data)
}

/// A saved tag as shared-dump JSON (docs/shared-state-dump.md): the numeric type survives as a `$`-key.
fn tag_json(tag: &horizon_core::nbt::Tag) -> serde_json::Value {
    use horizon_core::nbt::Tag;
    match tag {
        Tag::End => serde_json::json!({"$end": null}),
        Tag::Byte(value) => serde_json::json!({"$b": value}),
        Tag::Short(value) => serde_json::json!({"$s": value}),
        Tag::Int(value) => serde_json::json!({"$i": value}),
        Tag::Long(value) => serde_json::json!({"$l": value}),
        Tag::Float(bits) => serde_json::json!({"$f": num(f64::from(f32::from_bits(*bits)))}),
        Tag::Double(bits) => serde_json::json!({"$d": num(f64::from_bits(*bits))}),
        Tag::String(value) => serde_json::json!({"$str": value.to_string_lossy()}),
        Tag::List(values) => {
            serde_json::json!({"$list": values.iter().map(tag_json).collect::<Vec<_>>()})
        }
        Tag::Compound(map) => serde_json::json!({
            "$c": map.iter().map(|(key, value)| (key.to_string_lossy(), tag_json(value))).collect::<serde_json::Map<String, serde_json::Value>>()
        }),
        // The bytes are signed on the wire (vanilla's byte[]); the tag holds their bits.
        Tag::ByteArray(values) => {
            serde_json::json!({"$ba": values.iter().map(|v| *v as i8).collect::<Vec<_>>()})
        }
        Tag::IntArray(values) => serde_json::json!({"$ia": values}),
        Tag::LongArray(values) => serde_json::json!({"$la": values}),
    }
}

/// Queued ticks as dump JSON, sorted by `(trigger_tick, type, pos, priority, sub_tick_order)`: the order the
/// vanilla agent writes, so the lists compare element by element.
fn dump_ticks(
    rows: &[(i64, u32, [i32; 3], i8, i64)],
    name: impl Fn(u32) -> String,
) -> Vec<serde_json::Value> {
    let mut named: Vec<(i64, String, [i32; 3], i8, i64)> = rows
        .iter()
        .map(|&(trigger, kind, pos, priority, sub)| (trigger, name(kind), pos, priority, sub))
        .collect();
    named.sort();
    named
        .iter()
        .map(|(trigger, kind, pos, priority, sub)| {
            serde_json::json!({
                "pos": pos,
                "priority": priority,
                "sub_tick_order": sub,
                "trigger_tick": trigger,
                "type": kind,
            })
        })
        .collect()
}

/// Every queued tick of `ticks`, in a fixed order.
fn sorted_ticks(ticks: &horizon_core::ticks::LevelTicks) -> Vec<(i64, u32, [i32; 3], i8, i64)> {
    let mut all: Vec<_> = ticks
        .all_queued()
        .map(|t| {
            (
                t.trigger_tick,
                t.kind.0,
                [t.pos.x, t.pos.y, t.pos.z],
                t.priority as i8,
                t.sub_tick_order,
            )
        })
        .collect();
    all.sort_unstable();
    all
}

#[cfg(test)]
mod tests {
    use super::{
        PlayerDigestEntry, RetainedDigestEntry, SeatDigestEntry, SeatSlotDigest, be_bookkeeping,
        hash_players, hash_retained, hash_seats, tag_json,
    };
    use horizon_client_core::who::Who;
    use horizon_core::nbt::{Compound, Tag};

    fn sample_player(uuid: u128, name: &str, vehicle: Option<u32>) -> PlayerDigestEntry {
        PlayerDigestEntry {
            sort_key: (1, uuid, uuid as i32, 1),
            label: format!("guest:{uuid:032x}"),
            name: name.to_owned(),
            entity_id: uuid as i32,
            placed: true,
            dead: false,
            death_time: 0,
            game_mode: 0,
            ticks: 10,
            pos: [1.0, 64.0, 2.0],
            vel: [0.0, 0.0, 0.0],
            rot: [90.0, 0.0, 90.0],
            on_ground: true,
            is_passenger: vehicle.is_some(),
            flags: 0,
            fire_ticks: -20,
            air: 300,
            fall_distance: 0.0,
            health: 20.0,
            absorption: 0.0,
            food: 20,
            saturation: 5.0,
            xp_level: 0,
            xp_total: 0,
            score: 0,
            vehicle,
            vehicle_order: 1,
            random: Some((42, None)),
        }
    }

    #[test]
    fn players_digest_is_order_independent_and_localizes_changes() {
        let mut a = vec![
            sample_player(2, "Bob0", None),
            sample_player(1, "Alice0", Some(10)),
        ];
        let mut b = vec![
            sample_player(1, "Alice0", Some(10)),
            sample_player(2, "Bob0", None),
        ];
        let (mut det_a, mut det_b) = (String::new(), String::new());
        assert_eq!(
            hash_players(&mut a, true, &mut det_a),
            hash_players(&mut b, true, &mut det_b)
        );
        assert_eq!(det_a, det_b);
        assert!(det_a.contains("  p guest:00000000000000000000000000000001 "));

        // Changing one player's ticks changes the hash and only that player's detail line.
        b[1].ticks = 11;
        let mut det_changed = String::new();
        let before = hash_players(&mut a, false, &mut String::new());
        let after = hash_players(&mut b, true, &mut det_changed);
        assert_ne!(before, after);
        let lines_a: Vec<&str> = det_a.lines().collect();
        let lines_c: Vec<&str> = det_changed.lines().collect();
        assert_eq!(lines_a[0], lines_c[0]);
        assert_ne!(lines_a[1], lines_c[1]);
        assert!(lines_c[1].contains("ticks=11"));
    }

    #[test]
    fn seats_digest_is_order_independent_and_localizes_seat_and_owner_changes() {
        let make = |owner_vehicle: Option<u32>, seat_order: i64| {
            vec![
                SeatDigestEntry::ProjectileOwner {
                    id: 50,
                    owner: Some(Who::Player),
                    owner_vehicle,
                    owner_uuid: None,
                    guest: Some(1),
                },
                SeatDigestEntry::PlayerSeat {
                    player: "guest:00000000000000000000000000000001".to_owned(),
                    vehicle: 20,
                    order: seat_order,
                },
                SeatDigestEntry::PassengerSlots {
                    vehicle: 20,
                    slots: vec![SeatSlotDigest::Live(30), SeatSlotDigest::Saved(0x1234)],
                },
                SeatDigestEntry::MobSeat {
                    id: 30,
                    mount: Some(20),
                    order: 1,
                    rider: None,
                },
            ]
        };
        let mut a = make(Some(20), 2);
        let mut b = make(Some(20), 2);
        b.reverse();
        let (mut det_a, mut det_b) = (String::new(), String::new());
        assert_eq!(
            hash_seats(&mut a, true, &mut det_a),
            hash_seats(&mut b, true, &mut det_b)
        );
        assert_eq!(det_a, det_b);

        let mut changed_owner = make(Some(21), 2);
        let mut det_owner = String::new();
        assert_ne!(
            hash_seats(&mut a, false, &mut String::new()),
            hash_seats(&mut changed_owner, true, &mut det_owner)
        );
        assert!(det_owner.contains("s proj_owner:50"));
        assert!(det_owner.contains("owner_vehicle=Some(21)"));
    }

    #[test]
    fn retained_digest_is_order_independent_and_detects_off_level_changes() {
        let make = |removed: bool| {
            vec![
                RetainedDigestEntry::PendingRemoval("Mob(9)".to_owned()),
                RetainedDigestEntry::RemovedVehicle {
                    id: 7,
                    kind: "boat",
                    native_type: "minecraft:oak_boat".to_owned(),
                    pos: [3.0, 64.0, 4.0],
                    vel: [0.0; 3],
                    rot: [0.0; 2],
                },
                RetainedDigestEntry::OffLevel {
                    id: 8,
                    kind: "mob",
                    native_type: "minecraft:zombie".to_owned(),
                    pos: [3.0, 64.5, 4.0],
                    vel: [0.0; 3],
                    rot: [0.0; 2],
                    health_bits: Some(u64::from(20.0f32.to_bits())),
                    removed,
                    mount: Some(7),
                    vehicle_order: 1,
                    random: Some((99, None)),
                },
            ]
        };
        let mut a = make(false);
        let mut b = make(false);
        b.reverse();
        let (mut det_a, mut det_b) = (String::new(), String::new());
        assert_eq!(
            hash_retained(&mut a, true, &mut det_a),
            hash_retained(&mut b, true, &mut det_b)
        );
        assert_eq!(det_a, det_b);

        let mut changed = make(true);
        let mut det_c = String::new();
        assert_ne!(
            hash_retained(&mut a, false, &mut String::new()),
            hash_retained(&mut changed, true, &mut det_c)
        );
        assert!(det_c.contains("r off_level:8"));
        assert!(det_c.contains("removed=true"));
    }

    #[test]
    fn tag_json_keeps_each_numeric_type() {
        let tag = Tag::Compound(Compound::from_iter([
            ("b".into(), Tag::Byte(-2)),
            ("s".into(), Tag::Short(300)),
            ("i".into(), Tag::Int(-70000)),
            ("l".into(), Tag::Long(5_000_000_000)),
            ("f".into(), Tag::Float(1.5f32.to_bits())),
            ("d".into(), Tag::Double(2.5f64.to_bits())),
            ("nan".into(), Tag::Double(f64::NAN.to_bits())),
            ("text".into(), Tag::String("stone".into())),
            ("list".into(), Tag::List(vec![Tag::Int(1), Tag::Int(2)])),
            ("bytes".into(), Tag::ByteArray(vec![1, 0xff])),
            ("ints".into(), Tag::IntArray(vec![3])),
            ("longs".into(), Tag::LongArray(vec![4])),
        ]));
        assert_eq!(
            serde_json::to_string(&tag_json(&tag)).unwrap(),
            "{\"$c\":{\"b\":{\"$b\":-2},\"bytes\":{\"$ba\":[1,-1]},\"d\":{\"$d\":2.5},\"f\":{\"$f\":1.5},\
             \"i\":{\"$i\":-70000},\"ints\":{\"$ia\":[3]},\"l\":{\"$l\":5000000000},\"list\":{\"$list\":[{\"$i\":1},{\"$i\":2}]},\
             \"longs\":{\"$la\":[4]},\"nan\":{\"$d\":null},\"s\":{\"$s\":300},\"text\":{\"$str\":\"stone\"}}}"
        );
    }

    #[test]
    fn block_entity_bookkeeping_is_stripped() {
        let tag = Tag::compound([
            ("id", Tag::String("minecraft:chest".into())),
            ("x", Tag::Int(1)),
            ("y", Tag::Int(2)),
            ("z", Tag::Int(3)),
            ("keepPacked", Tag::Byte(0)),
            ("Items", Tag::List(vec![])),
        ]);
        let (id, data) = be_bookkeeping(&tag);
        assert_eq!(id, "minecraft:chest");
        assert_eq!(
            serde_json::to_string(&data).unwrap(),
            "{\"$c\":{\"Items\":{\"$list\":[]}}}"
        );
    }
}
