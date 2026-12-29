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
    let mut stack = Vec::<String>::new();
    for span in spans.iter().rev() {
        stack.truncate(usize::from(span.depth.saturating_sub(1)));
        stack.push(span.name.to_owned());
        let path = format!("root.{}", stack.join("."));
        *result.entry(path).or_default() += 1;
    }
    result
}

fn capture(game: &mut Game<'_>, running: bool) -> BTreeMap<String, u64> {
    let _ = horizon_client::spans::take_raw();
    horizon_client::spans::record_for_chart(true);
    {
        let _tick = horizon_client::spans::guard("tick");
        {
            let _entities = horizon_client::spans::guard("entities");
            game.tick_remote_entities(running);
        }
        {
            let _block_entities = horizon_client::spans::guard("blockEntities");
            if running {
                game.tick_block_entity_anims();
                game.tick_remote_spawners();
            }
        }
    }
    let raw = horizon_client::spans::take_raw();
    horizon_client::spans::record_for_chart(false);
    paths(&raw)
}

#[test]
#[ignore = "daily"]
fn client_tick_profiler_paths_match_recorded_vanilla_fixture() {
    let mut output = Vec::new();
    with_client_game(|game| {
        let (client, _server) = Pipe::pair();
        game.connect_local(client, "TickProfilerFixture").unwrap();
        game.world
            .chunks
            .insert((0, 0), std::sync::Arc::new(Chunk::empty(0, 0)));
        game.load_ticking_neighbourhood(0, 0);
        assert!(
            game.renderer.is_none(),
            "ticker fixture must not need meshes"
        );

        let add_player = |game: &mut Game<'_>| {
            let remote = game.remote.as_mut().unwrap();
            remote.entities.clear();
            remote.entities.insert(1, tracked("minecraft:player", None));
            remote.level_players.clear();
            remote.level_players.insert(1, 1);
        };
        add_player(game);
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
        }
        let entity_counts = capture(game, true);
        for name in [
            "minecraft:player",
            "minecraft:item_frame",
            "minecraft:glow_item_frame",
            "minecraft:armor_stand",
            "minecraft:painting",
        ] {
            assert!(
                entity_counts.contains_key(&format!("root.tick.entities.{name}")),
                "missing {name}: {entity_counts:?}"
            );
        }
        assert!(!entity_counts.contains_key("root.tick.entities.minecraft:trident"));

        for (scenario, block) in [
            ("chest", Some("minecraft:chest")),
            ("trapped_chest", Some("minecraft:trapped_chest")),
            ("ender_chest", Some("minecraft:ender_chest")),
            ("red_shulker_box", Some("minecraft:shulker_box")),
            ("spawner", Some("minecraft:spawner")),
            ("trial_spawner", Some("minecraft:trial_spawner")),
            ("furnace", Some("minecraft:furnace")),
            ("air", None),
        ] {
            add_player(game);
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
        remote.entities.clear();
        remote.entities.insert(1, tracked("minecraft:player", None));
        remote
            .entities
            .insert(2, tracked("minecraft:item_frame", Some(1)));
        remote.level_players.clear();
        remote.level_players.insert(1, 1);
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
        let vehicle_counts = paths(&horizon_client::spans::take_raw());
        horizon_client::spans::record_for_chart(false);
        assert!(vehicle_counts.contains_key("root.tick.entities.minecraft:player"));
        assert!(vehicle_counts.contains_key("root.tick.entities.minecraft:oak_boat"));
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
