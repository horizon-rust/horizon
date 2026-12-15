//! Packs that name a block tag, while the world's tags change and
//! `Game::invalidate_tagged_shader_ids` builds them again, on a real offscreen renderer: a
//! Horizon pack's `[[materials]] blocks`, and a `shaders/` pack's `layer.*` lines.
use crate::game::native_entity_refs::tests::{run_fresh_cases, with_client_game};
use crate::game::native_hooks::particle_count_tests::frame_scene;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

const MANIFEST: &str = "schema = 1\nid = \"retag\"\nname = \"Retag\"\nversion = \"1\"\n\
                        api = \"0.2\"\n[material]\nfile = \"material.wgsl\"\n\
                        [[materials]]\nid = 7\nblocks = [\"#logs\"]\ntranslucent = true\n";
const MATERIAL: &str =
    "fn material(input: MaterialInput) -> Surface { return Surface(input.albedo); }\n";

/// The world's tags as they are, but `minecraft:logs` only `log`.
fn logs_are(game: &mut super::Game<'_>, log: &str) {
    let mut items = world_items!(game).clone();
    let tags: &mut HashMap<String, HashSet<String>> = &mut items.block_tags;
    tags.insert("minecraft:logs".into(), HashSet::from([log.to_owned()]));
    game.server_items = Some(Arc::new(items));
}

/// Whether the installed pack draws `sprite` (`minecraft:block/oak_log`) in the translucent
/// pass: its `#logs` material says so.
fn translucent(game: &super::Game<'_>, sprite: &str) -> bool {
    let layer = game.pack.render.sprite_layers[sprite] as usize;
    game.streaming.translucent_layers.get(layer) == Some(&true)
}

/// The tags change while the pack's first build, with the old tags, is still in flight: it is
/// built again with the new ones, and that build replaces the first, which never installs.
#[test]
#[ignore = "daily"]
fn new_tags_rebuild_a_pack_still_building_with_them() {
    // frame_scene builds a winit event loop, which a process builds only once.
    let name = "game::shader_pack_retag_tests::new_tags_rebuild_a_pack_still_building_with_them";
    if run_fresh_cases(name, "HORIZON_SHADER_PACK_RETAG_CHILD", &["retag"]) {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let pack = dir.path().join("retag");
    std::fs::create_dir(&pack).unwrap();
    std::fs::write(pack.join(horizon_shader_api::MANIFEST), MANIFEST).unwrap();
    std::fs::write(pack.join("material.wgsl"), MATERIAL).unwrap();
    with_client_game(|game| {
        let _event_loop = frame_scene(game);
        logs_are(game, "minecraft:oak_log");
        let path = game.native_shaders.resolve_path(dir.path(), "retag", true);
        assert_eq!(path, pack);
        assert!(!game.tick_native_shader_pack(&path));
        let loading = |game: &super::Game<'_>| {
            game.renderer
                .as_ref()
                .is_some_and(|r| r.native_pack_loading())
        };
        // Loading until the game polls it, finished or not.
        assert!(loading(game), "the first build is in flight");
        logs_are(game, "minecraft:birch_log");
        game.invalidate_tagged_shader_ids();
        let mut stale = game.tick_native_shader_pack(&path);
        for _ in 0..2 {
            stale |= game.wait_native_shader_pack();
            if !stale {
                break;
            }
            stale = game.tick_native_shader_pack(&path);
        }
        assert!(!stale && !loading(game), "the second build installed");
        assert!(
            translucent(game, "minecraft:block/birch_log"),
            "the new tag's log"
        );
        assert!(
            !translucent(game, "minecraft:block/oak_log"),
            "the old tag's log"
        );
    });
}

/// Whether the last `shader_pack_inputs` queued sections to mesh again; the queue is emptied.
fn remeshed(game: &mut super::Game<'_>) -> bool {
    let queued = game.world.dirty_sections.columns().next().is_some();
    let columns: Vec<_> = game
        .world
        .dirty_sections
        .columns()
        .map(|(c, _)| c)
        .collect();
    for (x, z) in columns {
        game.world.dirty_sections.take_column(x, z);
    }
    queued
}

/// A `shaders/` pack whose only tag is in a `layer.*` line: new tags replace its routing with
/// one remesh, the same tags cause none, and turning it off restores the default.
#[test]
#[ignore = "daily"]
fn new_tags_reroute_a_shaders_pack_s_layers() {
    let name = "game::shader_pack_retag_tests::new_tags_reroute_a_shaders_pack_s_layers";
    if run_fresh_cases(name, "HORIZON_SHADER_PACK_LAYERS_CHILD", &["layers"]) {
        return;
    }
    with_client_game(|game| {
        let _event_loop = frame_scene(game);
        let shaders = super::Game::shader_packs_dir().join("layers/shaders");
        std::fs::create_dir_all(&shaders).unwrap();
        let properties = "layer.translucent=%minecraft:logs\n";
        let file = shaders.join("block.properties");
        std::fs::write(&file, properties).unwrap();
        // A lit column, which a remesh queues again.
        let mut chunk = horizon_client::chunk::Chunk::empty(0, 0);
        chunk.lit = true;
        game.streaming.insert_remote(&mut game.world, chunk);
        let off = game.streaming.block_layers.clone();
        let frame = |game: &mut super::Game<'_>| {
            game.shader_pack_inputs(glam::DVec3::ZERO, 0.0, &Default::default());
        };

        logs_are(game, "minecraft:oak_log");
        game.settings.horizon.shader_pack = "layers".into();
        remeshed(game);
        frame(game);
        let oak = game.streaming.block_layers.clone();
        assert!(
            game.streaming.shader_pack && oak != off,
            "the pack routes oak logs"
        );
        assert!(remeshed(game), "and sections mesh with it");

        // Rewritten under the running pack, which the same tags must not load again.
        std::fs::write(&file, "layer.solid=%minecraft:logs\n").unwrap();
        game.invalidate_tagged_shader_ids();
        frame(game);
        assert!(
            game.streaming.block_layers == oak,
            "the same tags keep the pack"
        );
        assert!(!remeshed(game), "and queue nothing");
        std::fs::write(&file, properties).unwrap();

        logs_are(game, "minecraft:birch_log");
        game.invalidate_tagged_shader_ids();
        frame(game);
        assert!(game.streaming.shader_pack && game.streaming.block_layers != oak);
        assert!(remeshed(game), "the new tags queue the sections");
        frame(game);
        assert!(!remeshed(game), "once");

        game.settings.horizon.shader_pack.clear();
        frame(game);
        assert!(!game.streaming.shader_pack && game.streaming.block_layers == off);
        assert!(remeshed(game), "the pack's routing is gone");
    });
}
