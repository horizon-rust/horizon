//! Nether chunks as a Horizon build of December 2026 upgraded them, with a filling at both ends:
//! beside a chunk of 26.3, and loaded again.
use super::backend_tests::{biomes, registry};
use super::*;
use horizon_world::worldgen::biome_chunk::bake_block_biomes;

/// The biome of a 4x4x4 cell everywhere in this level.
fn cell([x, y, z]: [i32; 3]) -> &'static str {
    let names = [
        "minecraft:nether_wastes",
        "minecraft:soul_sand_valley",
        "minecraft:crimson_forest",
    ];
    names[(x + y + z).rem_euclid(3) as usize]
}

const SEED: i64 = 42;

fn blocks() -> impl Iterator<Item = [i32; 3]> {
    (0..256).flat_map(|y| (0..256).map(move |at| [at & 15, y, at >> 4]))
}

fn biome_of(chunk: &Chunk) -> Vec<u16> {
    blocks().map(|[x, y, z]| chunk.biome(x, y, z)).collect()
}

/// The finished chunk, where a cell past the level is the outermost one in it, or `filled`.
fn finished((x, z): (i32, i32), filled: bool) -> Chunk {
    let seed = horizon_core::biome::obfuscate_seed(SEED);
    let baked = bake_block_biomes(ChunkPos::new(x, z), 0, 256, seed, |[x, y, z]| {
        if filled && !(0..64).contains(&y) {
            0
        } else {
            biomes().saved_id(cell([x, y.clamp(0, 63), z]))
        }
    });
    let baked = baked.unwrap();
    let mut chunk = Chunk::with_layout(x, z, LevelShape::NETHER.column());
    for [bx, y, bz] in blocks() {
        chunk.set_biome_block(bx, y, bz, *baked.biome([x * 16 + bx, y, z * 16 + bz]));
    }
    chunk
}

/// The same chunk as 26.3 saves it: one biome a cell.
fn of_26_3((x, z): (i32, i32)) -> NamedTag {
    let mut names = [[0, 0, 0], [1, 0, 0], [2, 0, 0]].map(cell).to_vec();
    names.sort_unstable();
    let section = |section: i32| {
        let mut data = [0i64; 2];
        for at in 0..64 {
            let name = cell([
                x * 4 + (at & 3),
                section * 4 + (at >> 4),
                z * 4 + (at >> 2 & 3),
            ]);
            let index = names.iter().position(|n| *n == name).unwrap() as i64;
            data[at as usize / 32] |= index << (at % 32 * 2);
        }
        let names = names.iter().map(|name| string(name)).collect();
        let palette = [
            ("palette", Tag::List(names)),
            ("data", Tag::LongArray(data.to_vec())),
        ];
        Tag::compound([
            ("Y", Tag::Byte(section as i8)),
            ("biomes", Tag::compound(palette)),
        ])
    };
    NamedTag {
        name: "".into(),
        tag: Tag::compound([
            ("DataVersion", Tag::Int(5023)),
            ("xPos", Tag::Int(x)),
            ("zPos", Tag::Int(z)),
            ("yPos", Tag::Int(0)),
            ("Status", string("minecraft:full")),
            ("sections", Tag::List((0..16).map(section).collect())),
        ]),
    }
}

/// Chunk (3, -2) loaded from a level of these records.
fn load(records: impl Iterator<Item = ((i32, i32), NamedTag)>) -> Chunk {
    let world = tempfile::tempdir().unwrap();
    write_world_seed(world.path(), SEED).unwrap();
    let nether = world.path().join("dimensions/minecraft/the_nether");
    let save = SaveDir::new(nether, LevelShape::NETHER);
    let records = records.map(|(at, record)| (at, Some(record))).collect();
    save.write_records("region", records, true).unwrap();
    save.load(3, -2, registry(), biomes()).unwrap()
}

fn saved(chunk: &Chunk) -> NamedTag {
    encode_with(chunk, registry(), biomes(), None, LevelShape::NETHER)
}

#[test]
fn an_upgraded_chunk_takes_no_filling_from_its_neighbours() {
    let beside = |filled| {
        let around = (-1..=1).flat_map(|z| (-1..=1).map(move |x| (3 + x, -2 + z)));
        load(around.map(|at| match at {
            (3, -2) => (at, of_26_3(at)),
            _ => (at, saved(&finished(at, filled))),
        }))
    };
    let (sound, filled) = (biome_of(&beside(false)), biome_of(&beside(true)));
    assert!(!filled.contains(&0), "a filling from next door");
    assert!(filled == sound);
}

#[test]
fn a_filled_chunk_gets_its_own_biomes_back_when_it_is_loaded() {
    let at = (3, -2);
    let (filled, sound) = (finished(at, true), finished(at, false));
    let low = |biomes: &[u16]| biomes[..512].to_vec();
    assert!(low(&biome_of(&filled)).contains(&0));
    let loaded = load([(at, saved(&filled))].into_iter());
    for [x, y, z] in blocks() {
        // At the chunk's corners a block can follow a cell next door that decides no other block
        // here: it has a biome from beside it.
        let corner = [0, 1, 14, 15].contains(&x) && [0, 1, 14, 15].contains(&z);
        let (found, right) = (loaded.biome(x, y, z), sound.biome(x, y, z));
        assert!(found == right || corner && found != 0, "{x} {y} {z}");
    }
    let restored = biome_of(&loaded);
    // `/fillbiome` on one block: with a biome over the filling, and with the filling's over another.
    for (over_filling, biome) in [(true, biomes().saved_id(cell([0; 3]))), (false, 0)] {
        let mut changed = filled.clone();
        let [x, y, z] = blocks()
            .find(|&[x, y, z]| (filled.biome(x, y, z) == 0) == over_filling)
            .unwrap();
        changed.set_biome_block(x, y, z, biome);
        let loaded = biome_of(&load([(at, saved(&changed))].into_iter()));
        assert!(low(&loaded) == low(&biome_of(&changed)), "{x} {y} {z}");
        assert!(loaded[512..] == restored[512..], "the other end");
    }
}
