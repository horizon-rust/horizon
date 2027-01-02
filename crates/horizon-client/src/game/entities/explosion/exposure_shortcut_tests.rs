use super::super::game_tests::tests::server_game;

/// A box's exposure by the blast's collider table and the cell walk is, bit for bit, the exposure by
/// `clip_world`'s rays: among full blocks, partial shapes (slabs, fences, panes), blocks without a collision
/// shape (grass, water), contextual shapes (scaffolding, powder snow) and open air, for boxes of an item's,
/// a primed TNT's and a mob's size, near and far, past the table's reach, resting on the floor and on cell
/// borders, and with a block written between two centres of one cell (which keep the table's columns).
#[test]
#[ignore = "daily"]
fn exposure_by_the_table_and_the_cell_walk_is_the_rays_exposure() {
    let mut resources = None;
    let mut game = server_game(&mut resources);
    game.build_registries();
    game.set_allow_commands(true);
    // The four chunks the setup fills into: in the world, as an opened one has them, and in the block ticks.
    for (x, z) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        game.world.chunks.insert(
            (x, z),
            std::sync::Arc::new(horizon_client::chunk::Chunk::empty(x, z)),
        );
        let _ = game
            .block_ticks
            .add_empty_chunk(horizon_core::position::ChunkPos::new(x, z));
    }
    for command in [
        "fill 4 200 4 27 200 27 stone",
        "fill 10 201 10 12 203 12 tnt",
        "fill 14 201 8 14 202 20 oak_fence",
        "fill 8 201 16 20 201 16 stone_slab",
        "fill 18 201 18 22 201 22 short_grass",
        "fill 20 201 10 22 203 10 glass_pane",
        "fill 6 201 6 6 204 6 oak_leaves",
        "setblock 16 201 12 scaffolding",
        "setblock 12 201 20 powder_snow",
        "setblock 16 201 22 water",
    ] {
        assert!(game.run_command(command), "{command}");
    }
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 11) as f64 / (1u64 << 53) as f64
    };
    let (mut partial, mut open, mut hidden) = (0, 0, 0);
    for (center, write) in [
        ([16.5, 201.06, 14.5], ""),
        ([16.7, 201.3, 14.2], ""),
        ([16.6, 201.2, 14.4], "setblock 15 202 14 stone"),
        ([11.0, 204.5, 11.0], ""),
        ([19.3, 202.2, 19.7], ""),
        ([13.5, 201.5, 9.5], ""),
        ([16.5, 230.0, 16.5], ""),
    ] {
        assert!(write.is_empty() || game.run_command(write), "{write}");
        for k in 0..500 {
            let reach = if k % 5 == 0 { 30.0 } else { 14.0 };
            let half = [0.125, 0.49, 0.3][k % 3];
            let mut feet: [f64; 3] = std::array::from_fn(|i| center[i] + (next() - 0.5) * reach);
            if k % 4 == 0 {
                feet[1] = 201.0;
            }
            if k % 7 == 0 {
                feet = [feet[0].round() + half, feet[1], feet[2].round()];
            }
            let min = [feet[0] - half, feet[1], feet[2] - half];
            let max = [
                feet[0] + half,
                feet[1] + 2.0 * half * (1.0 + next()),
                feet[2] + half,
            ];
            let rays = game.seen_percent_rays(center, min, max, None, false, &mut true);
            let fast = game.seen_percent(center, min, max);
            // The same box again: the answer kept for it.
            assert_eq!(
                game.seen_percent(center, min, max).to_bits(),
                fast.to_bits()
            );
            assert_eq!(
                fast.to_bits(),
                rays.to_bits(),
                "box {min:?}..{max:?}, centre {center:?}: {fast} against the rays' {rays}"
            );
            if rays == 0.0 {
                hidden += 1;
            } else if rays == 1.0 {
                open += 1;
            } else {
                partial += 1;
            }
        }
    }
    assert!(
        partial > 50 && open > 50 && hidden > 50,
        "the case must have open, hidden and half-hidden boxes: {open} {hidden} {partial}"
    );
    // One box asked about one centre again and again, as TNT lying in one place is, while the world changes between
    // the questions: no answer outlives what it came from.
    let assets = game.pack.assets.clone();
    let registry = &assets.registry;
    let block = |name: &str| registry.default_state(name).unwrap();
    let stone = block("minecraft:stone");
    game.world.chunks.insert(
        (3, 1),
        std::sync::Arc::new(horizon_client::chunk::Chunk::empty(3, 1)),
    );
    let near = (
        [24.5, 201.06, 24.5],
        [25.51, 201.0, 24.01],
        [26.49, 201.98, 24.99],
    );
    // Beyond the collider table of its centre, and so are the blocks that change.
    let far = (near.0, [52.01, 201.0, 24.01], [52.99, 201.98, 24.99]);
    let set = |game: &mut crate::game::Game<'_>, p: [i32; 3], name: &str| {
        game.world.set(p[0], p[1], p[2], block(name)).unwrap();
    };
    let lid = |game: &mut crate::game::Game<'_>, progress: f32| {
        game.world.shulkers.insert(
            [25, 200, 24],
            horizon_client::block_entity_anim::Shulker {
                status: horizon_client::block_entity_anim::ShulkerStatus::Opening,
                progress,
                progress_old: progress,
                ..Default::default()
            },
        );
    };
    let piston = |game: &mut crate::game::Game<'_>, progress: f32| {
        game.world.moving_pistons.clear();
        game.world.moving_pistons.push((
            [25, 201, 24],
            horizon_world::piston_shape::MovingPistonState {
                moved_state: stone,
                direction: horizon_core::geometry::Direction::Up,
                extending: true,
                source: false,
                progress,
                previous_progress: progress,
            },
        ));
    };
    type Step<'a> = Box<dyn Fn(&mut crate::game::Game<'_>) + 'a>;
    let blocks: Vec<Step<'_>> = vec![
        Box::new(|g| set(g, [25, 201, 24], "minecraft:air")),
        Box::new(|g| set(g, [25, 201, 24], "minecraft:stone_slab")),
        Box::new(|g| set(g, [25, 201, 24], "minecraft:stone")),
        Box::new(|g| set(g, [25, 202, 24], "minecraft:stone")),
        Box::new(|g| set(g, [25, 201, 24], "minecraft:air")),
        Box::new(|g| set(g, [25, 202, 24], "minecraft:air")),
    ];
    // No block is written here: the lid and the piston move in a block entity.
    let lids: Vec<Step<'_>> = vec![
        Box::new(|g| {
            set(g, [25, 200, 24], "minecraft:shulker_box");
            lid(g, 0.0);
        }),
        Box::new(|g| lid(g, 1.0)),
        Box::new(|g| lid(g, 0.0)),
    ];
    let pistons: Vec<Step<'_>> = vec![
        Box::new(|g| {
            set(g, [25, 200, 24], "minecraft:stone");
            set(g, [25, 201, 24], "minecraft:moving_piston");
            piston(g, 0.0);
        }),
        Box::new(|g| piston(g, 0.5)),
        Box::new(|g| piston(g, 1.0)),
    ];
    let outside: Vec<Step<'_>> = vec![
        Box::new(|g| {
            g.world.moving_pistons.clear();
            set(g, [25, 201, 24], "minecraft:air");
            set(g, [49, 201, 24], "minecraft:stone_slab");
        }),
        Box::new(|g| set(g, [49, 201, 24], "minecraft:stone")),
        Box::new(|g| set(g, [49, 201, 24], "minecraft:air")),
    ];
    for (what, (center, min, max), steps) in [
        ("blocks", near, blocks),
        ("a shulker's lid", near, lids),
        ("a moving piston", near, pistons),
        ("blocks far from the centre", far, outside),
    ] {
        let mut answers = Vec::new();
        for (i, step) in steps.iter().enumerate() {
            step(&mut game);
            for _ in 0..4 {
                let rays = game.seen_percent_rays(center, min, max, None, false, &mut true);
                assert_eq!(
                    game.seen_percent(center, min, max),
                    rays,
                    "{what}, step {i}"
                );
                answers.push(rays);
            }
        }
        answers.dedup();
        assert!(
            answers.len() > 1,
            "{what} must change the answer: {answers:?}"
        );
    }
    // Bodies that move on leave their boxes behind: the store of answers stays small.
    set(&mut game, [25, 201, 24], "minecraft:stone_slab");
    let (center, min, max) = near;
    let mut kept = 0;
    for i in 0..10_000 {
        let by = f64::from(i) * 1.0e-5;
        game.seen_percent(
            center,
            [min[0] + by, min[1], min[2]],
            [max[0] + by, max[1], max[2]],
        );
        kept = kept.max(game.combat.air_memo.borrow().seen.len());
    }
    assert!((1_000..=5_000).contains(&kept), "{kept} answers kept");
}
