use super::*;
use crate::game::Game;
use horizon_client::{chunk::Chunk, containers::BlockEntity};
use std::collections::BTreeMap;

fn tracked(kind: &str, vehicle: Option<u32>) -> super::super::Tracked {
    super::super::Tracked {
        kind: kind.into(),
        uuid: 0,
        position: [8.5, 81.0, 8.5],
        codec_base: [8.5, 81.0, 8.5],
        silent: false,
        spawn_data: 0,
        vehicle,
        pose: mod_api::Pose::Standing,
        size_answer: None,
        tick_count: 0,
    }
}

fn paths(spans: &[horizon_client::spans::Span]) -> BTreeMap<String, u64> {
    let mut result = BTreeMap::new();
    // Count individual visits, including repeated types that the pie sums together.
    let mut paths = vec![String::from("root")];
    horizon_client::profiler_chart::FrameProfile::visit_sections(spans, |parent, span, start| {
        let path = format!("{}.{}", paths[parent], span.name);
        if start {
            *result.entry(path.clone()).or_default() += 1;
        }
        paths.push(path);
        paths.len() - 1
    });
    result
}

fn capture(game: &mut Game<'_>, running: bool) -> BTreeMap<String, u64> {
    let _ = horizon_client::spans::take_raw();
    horizon_client::spans::record_for_chart(true);
    {
        let _tick = horizon_client::spans::guard("tick");
        game.tick_remote_player(running, !running && game.clock.still())
            .unwrap();
    }
    let raw = horizon_client::spans::take_raw();
    horizon_client::spans::record_for_chart(false);
    paths(&raw)
}

#[test]
#[ignore = "daily"]
fn bell_and_pot_animation_lifetimes_ignore_profiler_and_end_on_remote_unload() {
    use horizon_client::block_entity_anim::WobbleStyle;

    fn sequence(game: &mut Game<'_>, recording: bool) -> (Vec<(i32, bool, f32)>, (bool, bool)) {
        let bell = [8, 80, 8];
        let pot = [9, 80, 8];
        game.world
            .chunks
            .insert((0, 0), std::sync::Arc::new(Chunk::empty(0, 0)));
        game.load_ticking_neighbourhood(0, 0);
        let bell_state = game
            .pack
            .assets
            .registry
            .default_state("minecraft:bell")
            .unwrap();
        let pot_state = game
            .pack
            .assets
            .registry
            .default_state("minecraft:decorated_pot")
            .unwrap();
        game.world
            .set(bell[0], bell[1], bell[2], bell_state)
            .unwrap();
        let air = game.world.block(pot[0], pot[1], pot[2]);
        game.world.set(pot[0], pot[1], pot[2], pot_state).unwrap();
        game.world.block_entities.insert(
            (bell[0], bell[1], bell[2]),
            BlockEntity::for_block("minecraft:bell").unwrap(),
        );
        // Remote pot data goes straight into the chunk, bypassing the ticker store.
        let key = (pot[0], pot[1], pot[2]);
        assert!(!game.world.block_entities.contains_key(&key));
        game.world.game_time = 200;
        game.block_entity_event(bell, 1, 2);
        game.block_entity_event(pot, 1, 0);

        horizon_client::spans::record_for_chart(recording);
        let mut trace = Vec::new();
        for age in 0_i64..8 {
            game.world.game_time = 200 + age;
            game.tick_block_entity_anims();
            let bell_state = &game.be_anims.bells[&bell];
            let wobble = &game.be_anims.pots[&pot];
            assert_eq!(wobble.style, Some(WobbleStyle::Positive));
            let progress = wobble.progress(game.world.game_time, 0.5);
            assert_eq!(progress, (age as f32 + 0.5) / 7.0);
            assert_eq!(bell_state.ticks, age as i32 + 1);
            assert!(bell_state.shaking);
            trace.push((bell_state.ticks, bell_state.shaking, progress));
        }

        game.world.set(pot[0], pot[1], pot[2], air).unwrap();
        game.tick_block_entity_anims();
        assert!(!game.be_anims.pots.contains_key(&pot));
        game.world.set(pot[0], pot[1], pot[2], pot_state).unwrap();
        game.block_entity_event(pot, 1, 0);
        assert!(game.be_anims.pots.contains_key(&pot));

        // Exercise the same remote unload path used by ForgetLevelChunk.
        let mut gone = horizon_client::fast_hash::FxHashSet::default();
        gone.insert((0, 0));
        assert_eq!(game.forget_remote_columns(&mut gone, true), [(0, 0)]);
        game.tick_block_entity_anims();
        let removed = (
            !game.be_anims.bells.contains_key(&bell),
            !game.be_anims.pots.contains_key(&pot),
        );
        let recorded_bell_span = horizon_client::spans::take_raw()
            .iter()
            .any(|span| span.name == "minecraft:bell");
        assert_eq!(recorded_bell_span, recording);
        horizon_client::spans::record_for_chart(false);
        (trace, removed)
    }

    with_client_game(|game| {
        let (client, _server) = Pipe::pair();
        game.connect_local(client, "BellPotProfilerFixture")
            .unwrap();
        let without_profiler = sequence(game, false);
        let with_profiler = sequence(game, true);
        assert_eq!(without_profiler, with_profiler);
        assert_eq!(without_profiler.0.len(), 8);
        assert_eq!(without_profiler.1, (true, true));
    });
}

#[test]
#[ignore = "daily"]
fn client_tick_profiler_paths_match_recorded_vanilla_fixture() {
    let mut output = Vec::new();
    with_client_game(|game| {
        let (client, _server) = Pipe::pair();
        game.connect_local(client, "TickProfilerFixture").unwrap();
        game.load_ticking_neighbourhood(0, 0);
        assert!(
            game.renderer.is_none(),
            "ticker fixture must not need meshes"
        );

        // Materialize the simulation objects as well as their tracking rows.
        game.spawn_entity(1, 1, "minecraft:player", [8.5, 81.0, 8.5], [0.0; 3]);
        game.remote.as_mut().unwrap().level_players.insert(1, 1);
        game.armor_stands
            .push(horizon_client::entities::ArmorStand::new(
                4,
                Vec3::new(8.5, 81.0, 8.5),
                0.0,
            ));
        {
            let remote = game.remote.as_mut().unwrap();
            remote
                .entities
                .insert(2, tracked("minecraft:item_frame", None));
            remote
                .entities
                .insert(3, tracked("minecraft:glow_item_frame", None));
            remote
                .entities
                .insert(4, tracked("minecraft:armor_stand", None));
            remote
                .entities
                .insert(5, tracked("minecraft:painting", None));
            remote
                .entities
                .insert(6, tracked("minecraft:trident", None));
            remote
                .entities
                .insert(7, tracked("minecraft:item_frame", None));
        }
        let tracking_only = [
            (8, "minecraft:interaction"),
            (9, "minecraft:leash_knot"),
            (10, "minecraft:cushion"),
        ];
        for (id, kind) in tracking_only {
            let at = [8.5, 81.0, 8.5];
            game.spawn_entity(id, id as u128, kind, at, [0.0; 3]);
            assert!(game.spawn_remote_object(id, kind, at, (0.0, 0.0, 0.0), 0));
        }
        let entity_counts = capture(game, true);
        assert_eq!(entity_counts["root.tick.entities.minecraft:item_frame"], 2);
        assert_eq!(entity_counts["root.tick.entities.minecraft:player"], 1);
        assert_eq!(entity_counts["root.tick.entities.minecraft:armor_stand"], 1);
        for name in ["minecraft:glow_item_frame", "minecraft:painting"] {
            assert!(
                entity_counts.contains_key(&format!("root.tick.entities.{name}")),
                "missing {name}: {entity_counts:?}"
            );
        }
        assert!(!entity_counts.contains_key("root.tick.entities.minecraft:trident"));

        let frozen = capture(game, false);
        for (id, kind) in tracking_only {
            let path = format!("root.tick.entities.{kind}");
            assert_eq!(entity_counts[&path], 1, "{kind}");
            assert!(!frozen.contains_key(&path), "{kind}");
            game.remove_remote_object(id as u32);
        }
        game.armor_stands.clear();
        game.remote
            .as_mut()
            .unwrap()
            .entities
            .retain(|&id, _| id == 1);
        for (scenario, block) in [
            ("chest", Some("minecraft:chest")),
            ("trapped_chest", Some("minecraft:trapped_chest")),
            ("ender_chest", Some("minecraft:ender_chest")),
            ("red_shulker_box", Some("minecraft:red_shulker_box")),
            ("spawner", Some("minecraft:spawner")),
            ("trial_spawner", Some("minecraft:trial_spawner")),
            ("furnace", Some("minecraft:furnace")),
            ("air", None),
        ] {
            game.world.block_entities.clear();
            let pos = (8, 80, 8);
            let id = block.unwrap_or("minecraft:air");
            let state = game.pack.assets.registry.default_state(id).unwrap();
            game.world.set(pos.0, pos.1, pos.2, state).unwrap();
            if let Some(block) = block {
                game.world
                    .block_entities
                    .insert(pos, BlockEntity::for_block(block).unwrap());
            }
            let counts = capture(game, true);
            let expected = match scenario {
                "chest" => "minecraft:chest",
                "trapped_chest" => "minecraft:trapped_chest",
                "ender_chest" => "minecraft:ender_chest",
                "red_shulker_box" => "minecraft:shulker_box",
                "spawner" => "minecraft:mob_spawner",
                "trial_spawner" => "minecraft:trial_spawner",
                _ => "",
            };
            assert!(counts.contains_key("root.tick.entities.minecraft:player"));
            assert!(counts.contains_key("root.tick.blockEntities"));
            assert_eq!(
                counts.keys().any(|path| {
                    if expected.is_empty() {
                        path.starts_with("root.tick.blockEntities.minecraft:")
                    } else {
                        path == &format!("root.tick.blockEntities.{expected}")
                    }
                }),
                !expected.is_empty(),
                "unexpected profiler child in {scenario}: {counts:?}"
            );
            output.push(serde_json::json!({"chart": true, "scenario": scenario, "counts": counts}));
        }

        // Frozen ClientLevel.tickEntities keeps its parent and player, while a
        // passenger frame is excluded. Block entities keep their parent only.
        let remote = game.remote.as_mut().unwrap();
        remote
            .entities
            .insert(2, tracked("minecraft:item_frame", Some(1)));
        game.world.block_entities.clear();
        let pos = (8, 80, 8);
        let state = game
            .pack
            .assets
            .registry
            .default_state("minecraft:chest")
            .unwrap();
        game.world.set(pos.0, pos.1, pos.2, state).unwrap();
        game.world
            .block_entities
            .insert(pos, BlockEntity::for_block("minecraft:chest").unwrap());
        let counts = capture(game, false);
        assert!(counts.contains_key("root.tick.entities.minecraft:player"));
        assert!(!counts.contains_key("root.tick.entities.minecraft:item_frame"));
        assert!(counts.contains_key("root.tick.blockEntities"));
        assert!(
            !counts
                .keys()
                .any(|path| path.starts_with("root.tick.blockEntities.minecraft:")),
            "frozen level ticked a block entity: {counts:?}"
        );
        output.push(
            serde_json::json!({"chart": true, "scenario": "eligibility-frozen", "counts": counts}),
        );

        // Additional dispatch regressions outside the recorded oracle scenarios.
        // An extending piston facing empty space has just one moving head.
        let registry = &game.pack.assets.registry;
        for (x, name) in [(4, "minecraft:beacon"), (5, "minecraft:potent_sulfur")] {
            game.world
                .set(x, 80, 8, registry.default_state(name).unwrap())
                .unwrap();
            game.world
                .block_entities
                .insert((x, 80, 8), BlockEntity::for_block(name).unwrap());
        }
        game.world
            .set(
                10,
                80,
                8,
                registry.default_state("minecraft:piston").unwrap(),
            )
            .unwrap();
        game.with_level(|b, level, ticks| {
            assert!(b.client_block_event(
                level,
                ticks,
                horizon_core::position::BlockPos::new(10, 80, 8),
                0,
                horizon_core::geometry::Direction::North as i32
            ));
        });
        game.add_remote_ominous_item_spawner(12, [6.5, 81.0, 8.5]);
        let sulfur = game
            .pack
            .assets
            .registry
            .default_state("minecraft:potent_sulfur")
            .unwrap();
        for (time, state, visits) in [(4, "dry", 0), (5, "wet", 1)] {
            let registry = &game.pack.assets.registry;
            let mut block = registry.state(sulfur).unwrap().clone();
            block
                .properties
                .insert("potent_sulfur_state".into(), state.into());
            game.world
                .set(5, 80, 8, registry.id(&block).unwrap())
                .unwrap();
            game.world.game_time = time;
            let counts = capture(game, true);
            assert_eq!(
                counts["root.tick.entities.minecraft:ominous_item_spawner"],
                1
            );
            assert_eq!(
                counts
                    .get("root.tick.blockEntities.minecraft:potent_sulfur")
                    .copied()
                    .unwrap_or(0),
                visits,
                "{state}"
            );
            for kind in ["beacon", "piston"] {
                assert_eq!(
                    counts[&format!("root.tick.blockEntities.minecraft:{kind}")],
                    1
                );
            }
        }

        // A driven boat and the local player own sibling scopes beneath the
        // same entities parent. The boat loop skips the driven boat, so this
        // is its only attribution for the tick.
        game.remote.as_mut().unwrap().first_passenger = true;
        game.remote.as_mut().unwrap().level_load.finish();
        game.screen = Screen::Playing;
        game.player = Some(PlayerMotion::new(game.motion, Vec3::new(1.5, 64.0, 1.5)).unwrap());
        game.boats.push(crate::game::boats::Boat::new(
            9,
            "oak".into(),
            Vec3::new(1.5, 64.0, 1.5),
            0.0,
        ));
        game.riding = Some(9);
        let _ = horizon_client::spans::take_raw();
        horizon_client::spans::record_for_chart(true);
        {
            let _tick = horizon_client::spans::guard("tick");
            let _entities = horizon_client::spans::guard("entities");
            game.tick_local_player(Vec::new(), Vec3::ZERO, 7, None)
                .unwrap();
        }
        let raw = horizon_client::spans::take_raw();
        horizon_client::spans::record_for_chart(false);
        let vehicle_counts = paths(&raw);
        let depth = |name| raw.iter().find(|s| s.name == name).unwrap().depth;
        assert_eq!(depth("ct_player_resume"), depth("minecraft:oak_boat"));
        assert_eq!(depth("ct_player_ride"), depth("ct_player_resume") + 1);
        assert_eq!(vehicle_counts["root.tick.entities.minecraft:player"], 1);
        assert_eq!(vehicle_counts["root.tick.entities.minecraft:oak_boat"], 1);
        assert!(
            !vehicle_counts
                .keys()
                .any(|path| path.starts_with("root.tick.entities.minecraft:player.")),
            "vehicle scope nested under the player: {vehicle_counts:?}"
        );
    });

    if let Some(path) = std::env::var_os("HORIZON_CLIENT_TICK_PROFILER_OUTPUT") {
        let contents = output
            .into_iter()
            .map(|row| row.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(path, format!("{contents}\n")).unwrap();
    }
}

#[test]
#[ignore = "daily"]
fn deferred_wither_smoke_resumes_each_tick_once() {
    use horizon_client::particles::ParticleType;
    with_client_game(|game| {
        let (client, _server) = Pipe::pair();
        game.connect_local(client, "WitherProfilerFixture").unwrap();
        game.load_ticking_neighbourhood(0, 0);
        for id in [71, 72] {
            game.spawn_entity(
                id,
                id as u128,
                "minecraft:wither",
                [8.5, 81.0, 8.5],
                [0.0; 3],
            );
        }
        game.particles.requested = Some(Vec::new());
        let _ = horizon_client::spans::take_raw();
        horizon_client::spans::record_for_chart(true);
        {
            let _entities = horizon_client::spans::guard("entities");
            game.tick_remote_entities(true);
        }
        let raw = horizon_client::spans::take_raw();
        horizon_client::spans::record_for_chart(false);
        // Three heads per wither, one smoke request per head.
        let requests = game.particles.requested.as_ref().unwrap();
        assert_eq!(
            requests
                .iter()
                .filter(|(p, _, _)| p.ty == ParticleType::Smoke)
                .count(),
            6
        );
        assert_eq!(paths(&raw)["root.entities.minecraft:wither"], 2);
        let mut resumed = 0;
        horizon_client::profiler_chart::FrameProfile::visit_sections(&raw, |_, span, start| {
            if !start && span.name == "minecraft:wither" {
                resumed += 1;
            }
            0
        });
        assert_eq!(resumed, 2);
    });
}
