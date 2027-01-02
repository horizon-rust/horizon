//! A TNT cannon's shot: a charge in one cell of water inside obsidian ends its fuses in one tick, and one primed TNT
//! beside it takes every push. The numbers are an unmodified 26.4.1 server's (`summon` of the same TNT, one
//! `tick step`, `data get entity`).
use horizon_client::{chunk::Chunk, join_seq::JoinSeq};
use horizon_core::{
    geometry::Vec3,
    position::{BlockPos, ChunkPos},
};
use std::sync::Arc;

/// How many TNT, whether they lie spread over the cell or in one point, and where the shot is and how fast after
/// the tick.
const SHOTS: [(i32, bool, [f64; 3], [f64; 3]); 6] = [
    (
        100,
        false,
        [19.98977268999215, 95.83564545233745, 18.713131279993014],
        [10.377977438176192, 14.244932820536137, 9.224868833934382],
    ),
    (
        300,
        false,
        [41.16931806997658, 124.98693635701231, 37.53939383997917],
        [31.133932314528703, 42.81319846313425, 27.674606501803282],
    ),
    (
        300,
        true,
        [29.913916832966052, 107.9383505787757, 26.40168771166068],
        [20.10363888757864, 26.105584075286398, 16.759654283616275],
    ),
    (
        600,
        true,
        [49.807865394212556, 135.32122974436538, 44.129925218892936],
        [39.599708857047176, 52.94080617985125, 34.133327378843184],
    ),
    (
        600,
        false,
        [72.93863613995218, 168.71387271402511, 65.77878767995841],
        [62.26786462905644, 85.66559692703194, 55.34921300360663],
    ),
    (
        1000,
        false,
        [115.29772689992244, 227.01645452337516, 103.43131279993074],
        [103.77977438176283, 142.80212821222847, 92.24868833934443],
    ),
];

#[test]
#[ignore = "daily"]
fn a_cannons_shot_flies_as_vanillas() {
    super::native_entity_refs::tests::with_game(|game| {
        game.build_registries();
        for (x, z) in (-1..=7).flat_map(|x| (-1..=7).map(move |z| (x, z))) {
            let chunk = Arc::new(Chunk::empty(x, z));
            game.world.chunks.insert((x, z), chunk);
            game.block_ticks
                .add_empty_chunk(ChunkPos::new(x, z))
                .unwrap();
        }
        let registry = &game.pack.assets.registry;
        let obsidian = registry.default_state("minecraft:obsidian").unwrap();
        let water = registry.default_state("minecraft:water").unwrap();
        for (x, z) in (6..=10).flat_map(|x| (6..=10).map(move |z| (x, z))) {
            game.world.set(x, 79, z, obsidian).unwrap();
            game.world.set(x, 80, z, obsidian).unwrap();
        }
        game.world.set(8, 80, 8, water).unwrap();
        for (charge, spread, at, speed) in SHOTS {
            for i in 0..=charge {
                let shot = i == charge;
                game.add_primed_tnt(
                    BlockPos::new(8, 80, 8),
                    0.0,
                    if shot { 80 } else { 1 },
                    None,
                    None,
                );
                let a = f64::from(i * 37 % 101) / 101.0 * 0.02;
                let b = f64::from(i * 53 % 103) / 103.0;
                game.tnts.update(i as usize, |tnt| {
                    tnt.velocity = Vec3::ZERO;
                    tnt.position = match (shot, spread) {
                        (true, _) => Vec3::new(9.4, 81.3, 9.3),
                        (false, true) => Vec3::new(8.49 + a, 80.0 + 0.1 * b, 8.49 + b * 0.02),
                        (false, false) => Vec3::new(8.5, 80.0, 8.5),
                    };
                });
            }
            game.ordered.announced = JoinSeq::MAX;
            game.tickets.update(None);
            game.begin_ordered_ticks();
            let start = std::time::Instant::now();
            game.run_ordered_ticks(JoinSeq::MAX, false).unwrap();
            let elapsed = start.elapsed();
            let left: Vec<_> = game
                .tnts
                .iter()
                .map(|t| (t.position.components(), t.velocity.components()))
                .collect();
            assert_eq!(left, [(at, speed)], "{charge} TNT, spread {spread}");
            eprintln!("{charge} TNT, spread {spread}: {elapsed:?}");
            game.tnts.clear();
        }
    });
}
