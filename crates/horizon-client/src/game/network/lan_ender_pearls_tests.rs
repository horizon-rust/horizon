//! A player's ender pearls leave with them and come back at login
//! (`PlayerList.remove`, `ServerPlayer.saveEnderPearls`,
//! `ServerPlayer.loadAndSpawnEnderPearl`): #20694.
use crate::game::{Game, lan::LanSettings};
use horizon_client::{
    chunk::Chunk,
    lan::{Joined, NetConfig, PlayerSender, guest::Guest, hub::HubConfig},
    projectiles::ProjectileKind,
};
use horizon_core::nbt::{Tag, parse_snbt};
use horizon_protocol::packets::configuration::ClientInformation;
use std::sync::{Arc, atomic::AtomicI32, mpsc};

/// The guest's UUID, 1, as the `[I; ...]` ints a save writes.
const OWNER: [i32; 4] = [0, 0, 0, 1];

/// A server with one placed guest, connection 1 and UUID 1, in the Overworld.
fn server_with_guest() -> Game<'static> {
    let mut game = crate::game::native_machines::tests::server_game();
    game.lan_host(
        LanSettings {
            port: 0,
            guest_commands: false,
            force_game_mode: false,
        },
        NetConfig {
            listen: false,
            announce: false,
            ..NetConfig::loopback(0, "ender-pearl-unit".into(), 2)
        },
        HubConfig {
            default_game_mode: 0,
            guest_commands: false,
            force_game_mode: false,
            hardcore: false,
            view_distance: 2,
            simulation_distance: 2,
            dimension: "minecraft:overworld".into(),
            allow_flight: false,
            seed: 0,
            max_players: 2,
            integrated: false,
            levels: Default::default(),
            level_seeds: Default::default(),
        },
    )
    .expect("the level opens to a guest");
    let (tx, _rx) = mpsc::channel();
    let entity = game.take_entity_id() as i32;
    let mut guest = Guest::new(
        Joined {
            conn: 1,
            uuid: 1,
            name: "Pearler".into(),
            properties: Vec::new(),
            info: ClientInformation::new(2),
            brand: "unit".into(),
            sender: PlayerSender::new(tx, Arc::default()),
            latency: Arc::new(AtomicI32::new(0)),
            address: "127.0.0.1:1".parse().unwrap(),
            expected: false,
        },
        entity,
        [8.5, 100.0, 8.5],
        2,
    );
    guest.placed = true;
    guest.loaded = true;
    guest.dimension = "minecraft:overworld".into();
    game.lan.as_mut().unwrap().hub.guests.push(guest);
    game
}

/// A saved ender pearl at `pos`, thrown by the player `owner`.
fn pearl(uuid: i32, owner: [i32; 4], pos: [f64; 3]) -> Tag {
    let [x, y, z] = pos;
    let [a, b, c, d] = owner;
    parse_snbt(&format!(
        "{{id:\"minecraft:ender_pearl\",Pos:[{x}d,{y}d,{z}d],Motion:[0d,0d,0d],NoGravity:1b,\
         UUID:[I;7,7,7,{uuid}],Owner:[I;{a},{b},{c},{d}]}}"
    ))
    .unwrap()
    .0
}

fn pearls_of(game: &Game<'_>, owner: [i32; 4]) -> Vec<[f64; 3]> {
    game.creatures
        .projectiles
        .iter()
        .filter(|p| matches!(p.kind, ProjectileKind::EnderPearl) && p.owner_uuid == Some(owner))
        .map(|p| [p.position.x, p.position.y, p.position.z])
        .collect()
}

/// A guest who leaves takes the pearl they threw out of the world and into
/// their file, with its level; another player's pearl stays.
#[test]
#[ignore = "daily"]
fn a_leaving_guests_pearl_goes_into_their_file() {
    let mut game = server_with_guest();
    game.load_throwable(pearl(1, OWNER, [4.5, 101.0, 4.5]), Some([7, 7, 7, 1]), None);
    game.load_throwable(
        pearl(2, [9; 4], [6.5, 101.0, 6.5]),
        Some([7, 7, 7, 2]),
        None,
    );
    assert_eq!(pearls_of(&game, OWNER), vec![[4.5, 101.0, 4.5]]);

    let mut guest = game.lan.as_mut().unwrap().hub.guests.remove(0);
    game.take_ender_pearls(&mut guest);

    assert!(
        pearls_of(&game, OWNER).is_empty(),
        "the pearl left the world"
    );
    assert_eq!(
        pearls_of(&game, [9; 4]).len(),
        1,
        "another player's pearl stays"
    );
    let Some(Tag::List(saved)) = guest.saved.as_ref().and_then(|f| f.get("ender_pearls")) else {
        panic!("the file holds ender_pearls: {:?}", guest.saved);
    };
    assert_eq!(saved.len(), 1);
    assert_eq!(
        saved[0].get("ender_pearl_dimension"),
        Some(&Tag::String("minecraft:overworld".into()))
    );
    assert_eq!(saved[0].get("UUID"), Some(&Tag::IntArray(vec![7, 7, 7, 1])));
    assert_eq!(
        saved[0].get("id"),
        Some(&Tag::String("minecraft:ender_pearl".into()))
    );
}

/// At login, a pearl in the player's file joins its level again with an
/// `ENDER_PEARL` ticket on its chunk; one whose chunk is not loaded holds a
/// ticket there and joins once the chunk is in. The list leaves the file.
#[test]
#[ignore = "daily"]
fn a_joining_guests_pearls_come_back_with_a_ticket() {
    let mut game = server_with_guest();
    let near = pearl(1, OWNER, [4.5, 101.0, 4.5]);
    let far = pearl(2, OWNER, [1000.5, 101.0, 2000.5]);
    let mut file = Tag::Compound(Default::default());
    if let Tag::Compound(map) = &mut file {
        let with_level = |mut tag: Tag| {
            if let Tag::Compound(m) = &mut tag {
                m.insert(
                    "ender_pearl_dimension".into(),
                    Tag::String("minecraft:overworld".into()),
                );
            }
            tag
        };
        map.insert(
            "ender_pearls".into(),
            Tag::List(vec![with_level(near), with_level(far)]),
        );
    }
    game.lan
        .as_mut()
        .unwrap()
        .hub
        .guests
        .update(0, |g| g.saved = Some(file));

    game.load_and_spawn_ender_pearls(1);

    assert_eq!(pearls_of(&game, OWNER), vec![[4.5, 101.0, 4.5]]);
    let tickets: Vec<(i32, i32)> = game
        .tickets
        .ender_pearl_tickets()
        .iter()
        .map(|t| t.chunk)
        .collect();
    assert_eq!(tickets, vec![(0, 0), (62, 125)]);
    let guest = &game.lan.as_ref().unwrap().hub.guests[0];
    assert!(
        guest.saved.as_ref().unwrap().get("ender_pearls").is_none(),
        "the pearls are in the world, not the file"
    );
    let pearl = game
        .creatures
        .projectiles
        .iter()
        .find(|p| p.owner_uuid == Some(OWNER))
        .unwrap();
    assert_eq!(pearl.guest, Some(1), "the pearl is the guest's again");

    // The far chunk loads: its pearl joins.
    game.world
        .chunks
        .insert((62, 125), Arc::new(Chunk::empty(62, 125)));
    game.land_waiting_ender_pearls();
    assert_eq!(
        pearls_of(&game, OWNER),
        vec![[4.5, 101.0, 4.5], [1000.5, 101.0, 2000.5]]
    );
}

/// A live pearl refreshes its `ENDER_PEARL` ticket every level tick, keeping
/// its distant chunk entity-ticking after its owner leaves.
#[test]
#[ignore = "daily"]
fn a_live_ender_pearl_keeps_refreshing_its_chunk_ticket() {
    let mut game = server_with_guest();
    let chunk = (62, 125);
    game.load_throwable(
        pearl(1, OWNER, [1000.5, 101.0, 2000.5]),
        Some([7, 7, 7, 1]),
        None,
    );
    game.tickets.add_ender_pearl(chunk);

    for _ in 0..45 {
        game.tickets.tick_portal(|_| true);
        game.update_chunk_tickets();
        game.tick_projectiles_now().unwrap();
    }

    let ticket = game
        .tickets
        .ender_pearl_tickets()
        .iter()
        .find(|ticket| ticket.chunk == chunk)
        .expect("the live pearl continues to hold an ender-pearl ticket");
    assert_eq!(ticket.ticks_left, 40, "the live pearl resets the timeout");
    assert!(
        game.tickets.levels().entity_ticking(chunk.0, chunk.1),
        "the pearl keeps its chunk ticking beyond the owner's view"
    );
}

/// A ticket expires when the pearl's owner is offline or the pearl does not
/// tick, matching ThrownEnderpearl.tick's owner lookup and entity tick list.
#[test]
#[ignore = "daily"]
fn an_offline_or_unticked_ender_pearl_does_not_refresh_its_ticket() {
    let mut game = server_with_guest();
    let offline_owner = [0, 0, 0, 2];
    let offline_chunk = (62, 125);
    let unticked_chunk = (100, 150);
    game.load_throwable(
        pearl(1, offline_owner, [1000.5, 101.0, 2000.5]),
        Some([7, 7, 7, 1]),
        None,
    );
    game.load_throwable(
        pearl(2, OWNER, [1600.5, 101.0, 2400.5]),
        Some([7, 7, 7, 2]),
        None,
    );
    let offline_id = game
        .creatures
        .projectiles
        .iter()
        .find(|p| p.owner_uuid == Some(offline_owner))
        .expect("the offline owner's pearl loaded")
        .id;
    game.tickets.add_ender_pearl(offline_chunk);
    game.tickets.add_ender_pearl(unticked_chunk);

    // The first projectile ticks without its owner in the hub. The second
    // belongs to the online guest but falls beyond EntityTickList's cutoff.
    game.ticked_entities_through = offline_id;
    for _ in 0..45 {
        game.tickets.tick_portal(|_| true);
        game.update_chunk_tickets();
        game.tick_projectiles_now().unwrap();
    }

    assert!(
        game.tickets
            .ender_pearl_tickets()
            .iter()
            .all(|ticket| ticket.chunk != offline_chunk && ticket.chunk != unticked_chunk),
        "neither a ticked pearl with an offline owner nor an unticked pearl refreshes its ticket"
    );
}
