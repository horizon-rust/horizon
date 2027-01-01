//! arismoko/horizon#968/#3720: crack effects wait for commit; explicit block-update requests survive abort.
use super::native_entity_refs::tests::with_game;
use horizon_client::chunk::Chunk;
use mod_api::HostTransaction;
use std::sync::Arc;

#[test]
#[ignore = "daily"]
fn crack_packets_wait_for_root_commit_and_preserve_fifo() {
    use super::native_guest_turn_tests::with_guests;
    use horizon_client::lan::{Out, PlayerSender};
    use horizon_protocol::{buf::Reader, packets::play::Clientbound};
    with_guests(|game| {
        game.options.dedicated = Some(Vec::new());
        game.world
            .chunks
            .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
        let (tx, rx) = std::sync::mpsc::channel();
        game.lan
            .as_mut()
            .unwrap()
            .hub
            .update_guest(12, |guest| {
                guest.sender = PlayerSender::new(tx, Arc::default());
            })
            .unwrap();
        let level = game.level(game.dim.id()).unwrap();
        let host: &mut dyn mod_api::ServerHost = game;
        let aborted: Result<(), ()> = host.transaction(|host, _| {
            host.transaction(|host, _| {
                assert!(level.set_break_progress(host, -7, [1, 64, 1], 2));
                Ok::<_, ()>(())
            })?;
            assert!(rx.try_recv().is_err());
            Err(())
        });
        assert!(aborted.is_err());
        assert!(rx.try_recv().is_err());
        let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let host: &mut dyn mod_api::ServerHost = game;
            let _: Result<(), ()> = host.transaction(|host, _| {
                assert!(level.set_break_progress(host, -7, [1, 64, 1], 4));
                assert!(rx.try_recv().is_err());
                panic!("abort crack transaction");
            });
        }));
        assert!(panic.is_err());
        assert!(rx.try_recv().is_err());
        let host: &mut dyn mod_api::ServerHost = game;
        host.transaction(|host, _| {
            assert!(level.set_break_progress(host, -7, [1, 64, 1], 1));
            host.transaction(|host, _| {
                assert!(level.set_break_progress(host, -7, [1, 64, 1], 6));
                Ok::<_, ()>(())
            })?;
            assert!(level.set_break_progress(host, -7, [1, 64, 1], -1));
            assert!(rx.try_recv().is_err());
            Ok::<_, ()>(())
        })
        .unwrap();
        let stages: Vec<_> = rx
            .try_iter()
            .map(|out| {
                let Out::Packet(body) = out else {
                    panic!("expected packet")
                };
                let mut reader = Reader::new(&body);
                let id = reader.varint().unwrap();
                let Clientbound::BlockDestruction(packet) =
                    Clientbound::decode(id, reader.rest()).unwrap()
                else {
                    panic!("expected crack packet")
                };
                assert_eq!(packet.id, -7);
                assert_eq!(packet.pos, [1, 64, 1]);
                packet.progress
            })
            .collect();
        assert_eq!(stages, [1, 6, 255]);
    });
}

#[test]
#[ignore = "daily"]
fn break_progress_waits_for_commit_but_explicit_block_updates_survive_abort() {
    with_game(|game| {
        game.options.dedicated = Some(Vec::new());
        game.world
            .chunks
            .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
        game.world.block_log = Some(Vec::new());
        let level = game.level(game.dim.id()).unwrap();
        let host: &mut dyn mod_api::ServerHost = game;
        let aborted: Result<(), ()> = host.transaction(|host, _| {
            assert!(level.set_break_progress(host, -7, [1, 64, 1], 3));
            assert!(level.send_block_updated(host, [2, 64, 2]));
            Err(())
        });
        assert!(aborted.is_err());
        assert!(!game.destroying.contains_key(&-7), "no crack after abort");
        assert!(game.world.block_log.as_ref().unwrap().contains(&(2, 64, 2)));

        let host: &mut dyn mod_api::ServerHost = game;
        host.transaction(|host, _| {
            assert!(level.set_break_progress(host, -7, [1, 64, 1], 3));
            assert!(level.send_block_updated(host, [2, 64, 2]));
            Ok::<_, ()>(())
        })
        .unwrap();
        assert_eq!(
            game.destroying.get(&-7).map(|c| (c.0, c.1)),
            Some(([1, 64, 1], 3))
        );
        assert_eq!(game.world.block_log.as_ref().unwrap(), &vec![(2, 64, 2)]);

        // Outside a transaction the crack is cleared at once (any stage outside 0..10).
        assert!(game.level_set_break_progress(level, -7, [1, 64, 1], -1));
        assert!(!game.destroying.contains_key(&-7));
    });
}

/// A change in a chunk loaded for a player's view but past the simulation distance is logged for
/// the players who hold it (`ChunkHolder.blockChanged` reads the full status): the chunk is never
/// sent again while it stays in view, so a change kept from it stayed missing there.
#[test]
#[ignore = "daily"]
fn a_change_past_the_simulation_distance_is_sent() {
    with_game(|game| {
        game.options.dedicated = Some(Vec::new());
        game.tickets.update(Some(crate::ticket_levels::Sources {
            players: vec![(0, 0)],
            view_distance: 8,
            simulation_distance: 4,
            ..Default::default()
        }));
        let levels = game.tickets.levels();
        assert!(!levels.block_ticking(7, 0) && levels.loaded_ticking(7, 0));
        game.world
            .chunks
            .insert((7, 0), Arc::new(Chunk::empty(7, 0)));
        game.world.block_log = Some(Vec::new());
        // as `setblock` writes it: `Level.setBlock` with `UPDATE_CLIENTS`
        let stone = game
            .pack
            .assets
            .registry
            .default_state("minecraft:stone")
            .unwrap();
        let pos = horizon_core::position::BlockPos::new(7 * 16 + 2, 64, 2);
        game.with_level(|b, level, ticks| {
            b.set_block(
                level,
                ticks,
                pos,
                stone,
                horizon_world::level::flags::UPDATE_CLIENTS,
            );
        });
        assert_eq!(game.world.block(7 * 16 + 2, 64, 2), stone);
        assert!(
            game.world
                .block_log
                .as_ref()
                .unwrap()
                .contains(&(7 * 16 + 2, 64, 2))
        );
        game.world.block_log = None;
    });
}

#[test]
#[ignore = "daily"]
fn asking_whether_bone_meal_would_work_grows_nothing() {
    with_game(|game| {
        game.options.dedicated = Some(Vec::new());
        game.world
            .chunks
            .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
        let registry = &game.pack.assets.registry;
        let wheat = |age| {
            registry
                .id_by_properties("minecraft:wheat", &[("age", age)])
                .unwrap()
        };
        let (young, ripe) = (wheat("0"), wheat("7"));
        let stone = registry.default_state("minecraft:stone").unwrap();
        game.world.set(5, 64, 5, young).unwrap();
        game.world.set(6, 64, 5, ripe).unwrap();
        game.world.set(7, 64, 5, stone).unwrap();
        game.world.modified.clear();
        let level = game.level(game.dim.id()).unwrap();
        for (x, expected) in [
            (5, Some(true)),
            (6, Some(false)),
            (7, Some(false)),
            (100_000, None),
        ] {
            let valid = level.is_valid_bonemeal_target(game, [x, 64, 5]);
            assert_eq!(valid, expected, "x = {x}");
        }
        // A listener that still sees the ripe wheat the young one has replaced.
        game.client_block_notice.set(Some(([5, 64, 5], ripe)));
        assert_eq!(level.is_valid_bonemeal_target(game, [5, 64, 5]), None);
        game.client_block_notice.set(None);
        assert_eq!(game.world.block(5, 64, 5), young);
        assert!(game.world.modified.is_empty());
    });
}

/// A client asks through its own host, and as in vanilla leaves a sapling to the server.
#[test]
#[ignore = "daily"]
fn a_client_can_ask_whether_bone_meal_would_work() {
    let mut resources = None;
    let mut game = super::viewed_worlds::tests::client(&mut resources);
    game.world
        .chunks
        .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
    let registry = &game.pack.assets.registry;
    let wheat = |age| {
        registry
            .id_by_properties("minecraft:wheat", &[("age", age)])
            .unwrap()
    };
    let sapling = registry.default_state("minecraft:oak_sapling").unwrap();
    let (young, ripe) = (wheat("0"), wheat("7"));
    for (x, state) in [(5, young), (6, ripe), (7, sapling)] {
        game.world.set(x, 64, 5, state).unwrap();
    }
    let level = game.level(game.dim.id()).unwrap();
    let host = &game as &dyn mod_api::ClientHost;
    for (x, expected) in [
        (5, Some(true)),
        (6, Some(false)),
        (7, Some(false)),
        (100_000, None),
    ] {
        let valid = level.is_valid_bonemeal_target(host, [x, 64, 5]);
        assert_eq!(valid, expected, "x = {x}");
    }
}

#[test]
#[ignore = "daily"]
fn bone_meal_on_an_invalid_block_changes_nothing() {
    with_game(|game| {
        game.options.dedicated = Some(Vec::new());
        game.world
            .chunks
            .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
        let stone = game
            .pack
            .assets
            .registry
            .default_state("minecraft:stone")
            .unwrap();
        game.world.set(5, 64, 5, stone).unwrap();
        game.world.modified.clear();
        let level = game.level(game.dim.id()).unwrap();
        assert!(!game.level_bone_meal(level, [5, 64, 5]));
        assert!(!game.level_bone_meal(level, [100_000, 64, 0]));
        assert_eq!(game.world.block(5, 64, 5), stone);
        assert!(game.world.modified.is_empty());
    });
}

#[test]
#[ignore = "daily"]
fn an_aborted_biome_write_puts_back_every_block_of_a_mixed_cell() {
    with_game(|game| {
        let mut chunk = Chunk::empty(0, 0);
        // Two biomes inside the cell at (0, 64, 0), and one block of the cell next to it.
        chunk.set_biome_block(1, 65, 2, 2);
        chunk.set_biome_block(3, 67, 3, 3);
        chunk.set_biome_block(4, 64, 0, 2);
        game.world.chunks.insert((0, 0), Arc::new(chunk));
        let biomes = |chunk: &Chunk| -> Vec<u16> {
            (64..68)
                .flat_map(|y| (0..4).flat_map(move |z| (0..8).map(move |x| [x, y, z])))
                .map(|[x, y, z]| chunk.biome(x, y, z))
                .collect()
        };
        let before = biomes(&game.world.chunks[&(0, 0)]);
        let level = game.level(game.dim.id()).unwrap();
        let [first, second] = [1, 4].map(|id| world_biomes!(game).list[id].name.clone());
        let host: &mut dyn mod_api::ServerHost = game;
        let aborted: Result<(), ()> = host.transaction(|host, _| {
            // The nested edit commits into the outer one, which then aborts.
            host.transaction(|host, _| {
                assert!(level.set_biome(host, [0, 64, 0], &first));
                Ok::<_, ()>(())
            })?;
            assert!(level.set_biome(host, [0, 64, 0], &second));
            Err(())
        });
        assert!(aborted.is_err());
        assert_eq!(biomes(&game.world.chunks[&(0, 0)]), before);
    });
}

#[test]
#[ignore = "daily"]
fn connection_groups_cross_border_and_abort_with_staged_blocks() {
    use horizon_assets::resource_source::ResourceSource;
    use horizon_client_render::{
        connected::{ConnectedTextures, Pick, TileLayer},
        sprites::Sprites,
    };
    use horizon_optifine::ctm::connect::Face;
    use mod_api::ServerHost;

    with_game(|game| {
        game.options.dedicated = Some(Vec::new());
        let level = game.level(game.dim.id()).unwrap();
        let registry = &game.pack.assets.registry;
        let stone = registry.default_state("minecraft:stone").unwrap();
        let glass = registry.default_state("minecraft:glass").unwrap();
        let a = [15, 63, 5];
        let b = [16, 63, 5];
        for [x, y, z] in [a, b] {
            let mut chunk = Chunk::empty(x >> 4, z >> 4);
            chunk.set(x & 15, y, z & 15, stone.0);
            game.world.chunks.insert((x >> 4, z >> 4), Arc::new(chunk));
        }
        game.world.block_log = Some(Vec::new());
        // Load a real horizontal rule: either end uses 0.png; no join keeps the face.
        let pack = tempfile::tempdir().unwrap();
        let dir = pack.path().join("assets/minecraft/optifine/ctm");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("stone.properties"),
            "matchBlocks=minecraft:stone\nmethod=horizontal\ntiles=0 0 0 <default>\nhorizon.connectGroup=true\n",
        )
        .unwrap();
        let mut png = png::Encoder::new(std::fs::File::create(dir.join("0.png")).unwrap(), 1, 1);
        png.set_color(png::ColorType::Rgba);
        png.set_depth(png::BitDepth::Eight);
        png.write_header()
            .unwrap()
            .write_image_data(&[255; 4])
            .unwrap();
        let source = ResourceSource::directory(pack.path().to_owned());
        let rules = ConnectedTextures::load(
            &source,
            horizon_optifine::ctm::load(&source),
            registry,
            &mut Sprites::new(source.clone()),
            |_| false,
            |_, _| None,
            |_| None,
        );
        let joined = |world: &horizon_client::world::World| {
            matches!(
                rules.pick_with_groups(
                    stone.0,
                    0,
                    Face::South,
                    a,
                    |[x, y, z]| world.block(a[0] + x, a[1] + y, a[2] + z).0,
                    |pos| world.connection_group(pos),
                    || None,
                    || None,
                    |_| {},
                ),
                Pick::Tile(TileLayer::Layer { .. })
            )
        };
        assert!(!joined(&game.world));
        let host: &mut dyn ServerHost = game;
        assert!(
            !level.set_connection_group(host, [1, 64, 0], Some(0)),
            "air"
        );
        assert!(
            !level.set_connection_group(host, [-1, 64, 0], Some(0)),
            "unloaded"
        );
        assert!(level.set_connection_group(host, a, Some(0)));
        let stale = mod_api::LevelRef::new(
            mod_api::WorldEpoch::new(level.epoch().get() + 1),
            level.dimension(),
        );
        assert_eq!(stale.connection_group(host, a), None);
        assert!(!stale.set_connection_group(host, a, None));
        assert_eq!(level.connection_group(host, a), Some(0));
        assert!(!level.set_connection_group(host, a, Some(0)));
        assert!(level.set_connection_group(host, b, Some(u64::MAX)));
        assert!(!joined(&game.world));
        assert!(level.set_connection_group(game, b, Some(0)));
        assert!(joined(&game.world));
        game.world.dirty_sections.clear();
        game.world.connection_group_log.clear();

        let outer = game.transaction_open();
        assert!(game.journal_set_block(a, glass));
        assert_eq!(level.connection_group(game, a), None);
        let inner = game.transaction_open();
        assert!(level.set_connection_group(game, a, Some(99)));
        assert!(game.journal_set_block(b, glass));
        game.transaction_close(&inner, true);
        assert_eq!(level.connection_group(game, a), Some(99));
        assert_eq!(level.connection_group(game, b), None);
        game.transaction_close(&outer, false);
        assert_eq!(game.world.block(15, 63, 5), stone);
        assert_eq!(game.world.block(16, 63, 5), stone);
        assert!(joined(&game.world));
        assert!(game.world.dirty_sections.is_empty());
        assert!(game.world.connection_group_log.is_empty());
        assert!(game.world.block_log.as_ref().unwrap().is_empty());

        let outer = game.transaction_open();
        assert!(level.set_connection_group(game, b, Some(1)));
        let inner = game.transaction_open();
        assert!(game.journal_set_block(b, glass));
        game.transaction_close(&inner, false);
        assert_eq!(level.connection_group(game, b), Some(1));
        assert!(game.world.dirty_sections.is_empty());
        assert!(game.world.connection_group_log.is_empty());
        game.transaction_close(&outer, true);
        assert!(!joined(&game.world));
        assert_eq!(game.world.connection_group_log.len(), 1);
        assert!(game.world.connection_group_log.contains(&(1, 0)));
        let sy = game.world.layout().section_index(a[1]).unwrap() as i32;
        for x in 0..=1 {
            for y in sy..=sy + 1 {
                assert!(game.world.dirty_sections.contains(&(x, y, 0)));
            }
        }

        game.world.connection_group_log.clear();
        let outer = game.transaction_open();
        let inner = game.transaction_open();
        assert!(game.journal_set_block(a, glass));
        assert!(level.set_connection_group(game, a, Some(0)));
        assert!(game.journal_set_block(b, glass));
        game.transaction_close(&inner, true);
        assert!(game.world.connection_group_log.is_empty());
        game.transaction_close(&outer, true);
        assert_eq!(game.world.block(15, 63, 5), glass);
        assert_eq!(level.connection_group(game, a), Some(0));
        assert_eq!(level.connection_group(game, b), None);
        assert_eq!(game.world.connection_group_log.len(), 2);
    });
}

#[test]
#[ignore = "daily"]
fn biome_writes_roll_back_and_only_the_root_commit_notifies_clients() {
    use super::native_guest_turn_tests::with_guests;
    use horizon_client::lan::PlayerSender;

    with_guests(|game| {
        game.options.dedicated = Some(Vec::new());
        game.world
            .chunks
            .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
        game.world.modified.clear();
        game.world.dirty_sections.clear();
        let (tx, rx) = std::sync::mpsc::channel();
        game.lan
            .as_mut()
            .unwrap()
            .hub
            .update_guest(12, |guest| {
                guest.sender = PlayerSender::new(tx, Arc::default());
                guest.sent_chunks.insert((0, 0));
            })
            .unwrap();
        let level = game.level(game.dim.id()).unwrap();
        let pos = [0, 64, 0];
        let old = 0_u16;
        assert_eq!(game.world.chunks[&(0, 0)].biome(0, 64, 0), 0);
        let target = 1_u16;
        let name = world_biomes!(game).list[usize::from(target)].name.clone();
        let old_name = world_biomes!(game).list[usize::from(old)].name.clone();
        let host: &mut dyn mod_api::ServerHost = game;
        let aborted: Result<(), ()> = host.transaction(|host, _| {
            assert!(level.set_biome(host, pos, &name));
            assert!(rx.try_recv().is_err());
            host.transaction(|host, _| {
                assert!(level.set_biome(host, [4, 64, 0], &name));
                Ok::<_, ()>(())
            })?;
            assert!(
                !level.set_biome(host, pos, &name),
                "unchanged cell is refused"
            );
            Err(())
        });
        assert!(aborted.is_err());
        assert_eq!(game.world.chunks[&(0, 0)].biome(0, 64, 0), 0);
        assert_eq!(game.world.chunks[&(0, 0)].biome(4, 64, 0), 0);
        assert!(game.world.modified.is_empty());
        assert!(game.world.dirty_sections.is_empty());
        assert!(rx.try_recv().is_err());

        // LevelReader.getBiome reads the cell its fuzzy zoom selects, which for a block on a
        // cell's edge such as `pos` can be a neighbour in an unloaded chunk: read back through a
        // block whose zoomed cell is `pos`'s own.
        let zoom = game.streaming.biome_zoom;
        let probe = (0..16)
            .flat_map(|x| (64..68).flat_map(move |y| (0..16).map(move |z| [x, y, z])))
            .find(|&[x, y, z]| {
                zoom.quart_at_block(horizon_core::position::BlockPos::new(x, y, z)) == [0, 16, 0]
            })
            .expect("a block in the chunk whose zoomed cell is pos's");
        let host: &mut dyn mod_api::ServerHost = game;
        host.transaction(|host, _| {
            assert!(level.set_biome(host, pos, &name));
            let inner: Result<(), ()> = host.transaction(|host, _| {
                assert!(level.set_biome(host, pos, &old_name));
                Err(())
            });
            assert!(inner.is_err());
            assert_eq!(level.biome_at(host, probe).as_deref(), Some(name.as_str()));
            host.transaction(|host, _| {
                assert!(level.set_biome(host, pos, &old_name));
                assert!(level.set_biome(host, [3, 67, 3], &name));
                Ok::<_, ()>(())
            })?;
            assert!(rx.try_recv().is_err());
            Ok::<_, ()>(())
        })
        .unwrap();
        assert_eq!(game.world.chunks[&(0, 0)].biome(3, 67, 3), target);
        assert!(game.world.modified.contains(&(0, 0)));
        assert!(!game.world.dirty_sections.is_empty());
        let horizon_client::lan::Out::Packet(body) = rx.try_recv().unwrap() else {
            panic!("expected a biome packet");
        };
        let mut reader = horizon_protocol::buf::Reader::new(&body);
        let id = reader.varint().unwrap();
        let packet =
            horizon_protocol::packets::play::Clientbound::decode(id, reader.rest()).unwrap();
        let horizon_protocol::packets::play::Clientbound::ChunksBiomes(packet) = packet else {
            panic!("expected biome contents");
        };
        assert_eq!(packet.chunks.len(), 1);
        assert_eq!(packet.chunks[0].pos, [0, 0]);
        // 26.4 sends a biome per block; each quart cell's centre block holds the cell's biome.
        let sections: Vec<_> = packet.chunks[0]
            .biomes(24, 8)
            .unwrap()
            .iter()
            .map(|b| horizon_protocol::chunk::noise_biomes_of(b, 7))
            .collect();
        // Y = 64 is section 8 above min-y -64; local quart (0, 0, 0).
        assert_eq!(sections[8].get(0), 1);
        assert_eq!(sections[8].get(1), 0);
        assert_eq!(sections[0].get(0), 0);
        assert!(rx.try_recv().is_err(), "one biome notification per column");
    });
}

#[test]
#[ignore = "daily"]
fn biome_negative_min_y_and_unwind_restore_without_publication() {
    use super::native_guest_turn_tests::with_guests;
    use horizon_client::lan::PlayerSender;
    with_guests(|game| {
        game.options.dedicated = Some(Vec::new());
        game.world
            .chunks
            .insert((-1, -1), Arc::new(Chunk::empty(-1, -1)));
        game.world.modified.clear();
        game.world.dirty_sections.clear();
        let (tx, rx) = std::sync::mpsc::channel();
        game.lan
            .as_mut()
            .unwrap()
            .hub
            .update_guest(12, |guest| {
                guest.sender = PlayerSender::new(tx, Arc::default());
                guest.sent_chunks.insert((-1, -1));
            })
            .unwrap();
        assert_eq!(game.world.bottom_y(), -64);
        assert_eq!(game.world.chunks[&(-1, -1)].biome(-1, -64, -1), 0);
        let name = world_biomes!(game).list[1].name.clone();
        let level = game.level(game.dim.id()).unwrap();
        let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let host: &mut dyn mod_api::ServerHost = game;
            let _: Result<(), ()> = host.transaction(|host, _| {
                assert!(!level.set_biome(host, [-1, -65, -1], &name));
                assert!(!level.set_biome(host, [-1, 320, -1], &name));
                assert!(level.set_biome(host, [-1, -64, -1], &name));
                assert_eq!(
                    level.biome_at(host, [-4, -61, -4]).as_deref(),
                    Some(name.as_str())
                );
                assert!(rx.try_recv().is_err());
                panic!("abort biome transaction");
            });
        }));
        assert!(panic.is_err());
        assert_eq!(game.world.chunks[&(-1, -1)].biome(-1, -64, -1), 0);
        assert!(game.world.modified.is_empty());
        assert!(game.world.dirty_sections.is_empty());
        assert!(rx.try_recv().is_err());
    });
}
