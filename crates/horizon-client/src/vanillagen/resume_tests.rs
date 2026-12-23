//! A saved proto chunk resumed against the path that generates its terrain first and then
//! overwrites it: the same chunks, saved, decorated and finished.
use super::*;
use crate::save::{Persistent, SaveDir, SaveTables, WorldGen, encode_with};
use horizon_core::nbt::NamedTag;

fn region_of(grid: &mut [Option<Proto>], side: usize, x: usize, z: usize) -> [Proto; 9] {
    std::array::from_fn(|i| {
        grid[(z + i / 3 - 1) * side + x + i % 3 - 1]
            .take()
            .expect("proto")
    })
}

fn decorate(
    terrain: &VanillaTerrain,
    worker: &mut GeneratorWorker,
    grid: &mut [Option<Proto>],
    side: usize,
    (x, z): (usize, usize),
) {
    let mut region = region_of(grid, side, x, z);
    terrain.decorate(worker, &mut region);
    for (i, proto) in region.into_iter().enumerate() {
        grid[(z + i / 3 - 1) * side + x + i % 3 - 1] = Some(proto);
    }
}

#[test]
#[ignore = "daily"]
fn a_resumed_proto_chunk_is_the_regenerated_one() {
    let root = std::path::PathBuf::from(
        std::env::var_os("HORIZON_TEST_RESOURCES").expect("prepared resources"),
    );
    // Chunks along each side of a level's square: larger for a wider comparison.
    let side: usize =
        std::env::var("HORIZON_RESUME_SIDE").map_or(5, |v| v.parse().expect("a side"));
    let assets = Arc::new(crate::assets::Assets::load(&root).expect("assets"));
    let biomes = Biomes::load(&horizon_assets::resource_source::ResourceRoot::directory(
        root.clone(),
    ))
    .expect("biomes");
    let item_data = crate::test_resources::item_data(
        &root,
        horizon_world::native_load_context::DataLoadOrigin::ServerDataLoad,
    )
    .expect("item data");
    let tables = Arc::new(SaveTables::new(&assets));
    for (dimension, shape, origin) in [
        (
            "minecraft:overworld",
            crate::chunk::LevelShape::OVERWORLD,
            (-3, -3),
        ),
        (
            "minecraft:the_nether",
            crate::chunk::LevelShape::NETHER,
            (40, 7),
        ),
        ("minecraft:the_end", crate::chunk::LevelShape::END, (70, -2)),
    ] {
        let terrain = Arc::new(
            VanillaTerrain::for_world_with_settings(
                TerrainResources {
                    data: None,
                    dir: &root.join("worldgen"),
                    registry: assets.registry,
                    biomes: &biomes,
                    item_data: &item_data,
                },
                &WorldgenOverrides::default(),
                12345,
                WorldGen::preset_from_settings(None),
                dimension,
                true,
                None,
                None,
            )
            .expect("terrain"),
        );
        let folder = tempfile::tempdir().expect("folder");
        let save = Arc::new(SaveDir::new(folder.path().into(), shape));
        let _ = save.tables.set(tables.clone());
        let generator = Persistent {
            inner: terrain.clone(),
            save: save.clone(),
            registry: assets.clone(),
            biomes: biomes.clone(),
        };
        let mut worker = generator.worker();
        let at: Vec<(i32, i32)> = (0..side * side)
            .map(|i| (origin.0 + (i % side) as i32, origin.1 + (i / side) as i32))
            .collect();

        // One half is decorated before the save, so the records are of both statuses, and the
        // undecorated ones beside it hold what their neighbours' features wrote into them.
        let mut grid: Vec<Option<Proto>> = at
            .iter()
            .map(|&(x, z)| Some(terrain.proto(&mut worker, x, z)))
            .collect();
        for z in 1..side - 1 {
            for x in 1..side / 2 {
                decorate(&terrain, &mut worker, &mut grid, side, (x, z));
            }
        }
        let protos: Vec<&Proto> = grid.iter().flatten().collect();
        generator.save_protos(&protos);

        let mut regenerated = Vec::new();
        let mut resumed = Vec::new();
        for &(x, z) in &at {
            let load = || {
                save.load_proto(x, z, assets.registry, &biomes)
                    .expect("saved proto chunk")
            };
            let mut proto = terrain.proto(&mut worker, x, z);
            terrain.restore_proto(&mut proto, load());
            regenerated.push(Some(proto));
            assert!(
                terrain.resume_proto(&mut worker, &load()).is_some(),
                "{dimension} {x} {z}: resumed"
            );
            resumed.push(Some(generator.proto(&mut worker, x, z)));
        }

        let record = |proto: &Option<Proto>| -> NamedTag {
            let saved = terrain
                .saved_proto(proto.as_ref().expect("proto"))
                .expect("saved form");
            crate::save::encode_proto(&saved, assets.registry, &biomes, Some(&tables), shape)
        };
        for (i, &(x, z)) in at.iter().enumerate() {
            let expected = record(&regenerated[i]);
            assert_eq!(record(&resumed[i]), expected, "{dimension} {x} {z}");
            let stored = save.read_record("region", x, z).expect("record");
            assert_eq!(
                record(&resumed[i]),
                stored,
                "{dimension} {x} {z}: saved again"
            );
        }
        for z in 1..side - 1 {
            for x in side / 2..side - 1 {
                decorate(&terrain, &mut worker, &mut regenerated, side, (x, z));
                decorate(&terrain, &mut worker, &mut resumed, side, (x, z));
            }
        }
        for (i, (a, b)) in regenerated.into_iter().zip(resumed).enumerate() {
            let a = terrain.finish(a.expect("proto"));
            let b = terrain.finish(b.expect("proto"));
            let full = |c: &Chunk| encode_with(c, assets.registry, &biomes, Some(&tables), shape);
            assert_eq!(full(&b), full(&a), "{dimension} {:?}", at[i]);
            assert_eq!(format!("{:?}", b.entities), format!("{:?}", a.entities));
        }
    }
}
