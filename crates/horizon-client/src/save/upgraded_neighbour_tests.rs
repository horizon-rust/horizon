//! A 26.3 Nether chunk upgraded beside finished ones, those of Horizon builds of December 2026 too.
use super::backend_tests::{biomes, registry};
use super::*;
use horizon_world::worldgen::biome_chunk::bake_block_biomes;

/// The biome of a 4x4x4 cell everywhere in this level. Plains, which has id 0 here, is in a few
/// cells at one side of each chunk, as `/fillbiome` can set it.
fn cell([x, y, z]: [i32; 3]) -> &'static str {
    if (x & 3, y & 7, z & 3) == (0, 2, 2) {
        return "minecraft:plains";
    }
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

/// Chunk `at` upgraded from 26.3 next to the finished chunks `beside` and the chunks `old` of 26.3:
/// as vanilla does, or as a Horizon build of December 2026 did, with biome 0 past the level.
fn upgraded(at: (i32, i32), beside: &[Chunk], old: &[(i32, i32)], december: bool) -> Chunk {
    let seed = horizon_core::biome::obfuscate_seed(SEED);
    let baked = bake_block_biomes(ChunkPos::new(at.0, at.1), 0, 256, seed, |[x, y, z]| {
        if december && !(0..64).contains(&y) {
            return 0;
        }
        match beside.iter().find(|c| (c.x, c.z) == (x >> 2, z >> 2)) {
            Some(c) if december => c.biome((x * 4 + 2) & 15, y * 4 + 2, (z * 4 + 2) & 15),
            Some(c) => c.biome((x * 4) & 15, (y * 4).clamp(0, 255), (z * 4) & 15),
            None if old.contains(&(x >> 2, z >> 2)) => {
                biomes().saved_id(cell([x, y.clamp(0, 63), z]))
            }
            None => {
                let [x, z] = [(x, at.0), (z, at.1)].map(|(v, c)| v.clamp(c * 4, c * 4 + 3));
                biomes().saved_id(cell([x, y.clamp(0, 63), z]))
            }
        }
    });
    let baked = baked.unwrap();
    let mut chunk = Chunk::with_layout(at.0, at.1, LevelShape::NETHER.column());
    for [x, y, z] in blocks() {
        chunk.set_biome_block(x, y, z, *baked.biome([at.0 * 16 + x, y, at.1 * 16 + z]));
    }
    chunk
}

/// The chunk as 26.3 saves it: one biome a cell.
fn of_26_3((x, z): (i32, i32)) -> NamedTag {
    let mut names = [[0, 0, 0], [1, 0, 0], [2, 0, 0], [0, 2, 2]]
        .map(cell)
        .to_vec();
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

/// Chunk `at` of 26.3 loaded from a level that has the finished chunks `beside` and `old` of 26.3.
fn load(at: (i32, i32), beside: &[Chunk], old: &[(i32, i32)]) -> Chunk {
    let world = tempfile::tempdir().unwrap();
    write_world_seed(world.path(), SEED).unwrap();
    let nether = world.path().join("dimensions/minecraft/the_nether");
    let save = SaveDir::new(nether, LevelShape::NETHER);
    let finished = |c: &Chunk| encode_with(c, registry(), biomes(), None, LevelShape::NETHER);
    let old = old.iter().chain([&at]);
    let mut records: Vec<_> = old.map(|&at| (at, Some(of_26_3(at)))).collect();
    records.extend(beside.iter().map(|c| ((c.x, c.z), Some(finished(c)))));
    save.write_records("region", records, true).unwrap();
    save.load(at.0, at.1, registry(), biomes()).unwrap()
}

fn around(at: (i32, i32), december: bool) -> Vec<Chunk> {
    let all = (-1..=1).flat_map(|z| (-1..=1).map(move |x| (at.0 + x, at.1 + z)));
    let beside = all.filter(|next| *next != at);
    beside
        .map(|next| upgraded(next, &[], &[], december))
        .collect()
}

#[test]
fn an_upgraded_chunk_takes_its_neighbours_biomes_as_vanilla_does() {
    let at = (3, -2);
    let mut beside = around(at, false);
    // Biome 0 set by a player, up to the level's lowest and highest block.
    for [x, y, z] in blocks().filter(|[_, y, _]| !(8..240).contains(y)) {
        beside[3].set_biome_block(x, y, z, 0);
    }
    let found = biome_of(&load(at, &beside, &[]));
    assert!(found[..256].contains(&0) && found[255 * 256..].contains(&0));
    assert!(found == biome_of(&upgraded(at, &beside, &[], false)));
    // Beside chunks of 26.3, one with biome 0 at that side.
    let (at, old) = ((0, 0), [(1, 0), (0, 1)]);
    let found = load(at, &[], &old);
    assert!(blocks().any(|[x, y, z]| x == 15 && found.biome(x, y, z) == 0));
    assert!(biome_of(&found) == biome_of(&upgraded(at, &[], &old, false)));
}

/// The biome 0 of such a build's upgrades stays out, also where one of them had it from another:
/// the last chunk here is next to one that took it up to y 252 from the first.
#[test]
fn an_upgraded_chunk_takes_no_filling_from_its_neighbours() {
    let first = upgraded((427, 0), &[], &[], true);
    let second = upgraded((428, 0), std::slice::from_ref(&first), &[], true);
    for (at, mut beside) in [
        ((3, -2), around((3, -2), true)),
        ((428, 1), vec![first, second]),
    ] {
        let found = biome_of(&load(at, &beside, &[]));
        assert!(
            found != biome_of(&upgraded(at, &beside, &[], false)),
            "{at:?}"
        );
        for chunk in &mut beside {
            for [x, y, z] in blocks().filter(|[_, y, _]| !(4..252).contains(y)) {
                if chunk.biome(x, y, z) == 0 {
                    let further_in = if y < 4 { [2, 2] } else { [252, 249] };
                    let ids = further_in.map(|y| chunk.biome(x, y, z));
                    chunk.set_biome_block(x, y, z, ids[usize::from(ids[0] == 0)]);
                }
            }
        }
        assert!(
            found == biome_of(&upgraded(at, &beside, &[], false)),
            "{at:?}"
        );
        assert!(
            !found[..1024].contains(&0) && !found[249 * 256..].contains(&0),
            "{at:?}"
        );
    }
}

#[test]
fn loading_a_finished_nether_chunk_leaves_column_padding_unbaked() {
    let world = tempfile::tempdir().unwrap();
    let save = SaveDir::new(world.path().to_owned(), LevelShape::NETHER);
    let chunk = upgraded((0, 0), &[], &[], false);
    let record = encode_with(&chunk, registry(), biomes(), None, LevelShape::NETHER);
    save.write_records("region", vec![((0, 0), Some(record))], true)
        .unwrap();

    let loaded = save.load(0, 0, registry(), biomes()).unwrap();
    assert_eq!(biome_of(&loaded), biome_of(&chunk));
    assert!(!loaded.block_biomes_at_y(-1));
    assert!(!loaded.block_biomes_at_y(256));
}

#[test]
fn leftover_quart_sections_bake_on_load_without_retrogen_or_save_markers() {
    let world = tempfile::tempdir().unwrap();
    write_world_seed(world.path(), SEED).unwrap();
    let nether = world.path().join("dimensions/minecraft/the_nether");
    let save = SaveDir::new(nether, LevelShape::NETHER);

    let wastes = biomes().saved_id("minecraft:nether_wastes");
    let soul = biomes().saved_id("minecraft:soul_sand_valley");
    let crimson = biomes().saved_id("minecraft:crimson_forest");

    // A 5136 full chunk with no retrogen: section 0 is a leftover 4x4x4 quart section,
    // section 1 is already per-block (with a distinct biome at (1, 17, 1)).
    let quart_section = |y: i8, main: &str, corner: &str| {
        Tag::compound([
            ("Y", Tag::Byte(y)),
            (
                "biomes",
                Tag::compound([
                    ("palette", Tag::List(vec![string(main), string(corner)])),
                    ("data", Tag::LongArray(vec![1i64])),
                ]),
            ),
        ])
    };
    let mut block_values = [u32::from(wastes); 4096];
    block_values[1 << 8 | 1 << 4 | 1] = u32::from(crimson);
    let block_section = Tag::compound([
        ("Y", Tag::Byte(1)),
        (
            "biomes",
            PalettedContainer::from_values(BLOCK_BIOME_STRATEGY, &block_values)
                .pack_nbt(None, |id| string(&biomes().saved_name(id as u16))),
        ),
    ]);
    let record = |x: i32, z: i32, sections: Vec<Tag>| NamedTag {
        name: "".into(),
        tag: Tag::compound([
            ("DataVersion", Tag::Int(5136)),
            ("isLightOn", Tag::Byte(1)),
            ("xPos", Tag::Int(x)),
            ("zPos", Tag::Int(z)),
            ("yPos", Tag::Int(0)),
            ("Status", string("minecraft:full")),
            ("sections", Tag::List(sections)),
        ]),
    };
    let mut center_sections = vec![
        quart_section(0, "minecraft:nether_wastes", "minecraft:crimson_forest"),
        block_section,
    ];
    for y in 2..16 {
        center_sections.push(Tag::compound([
            ("Y", Tag::Byte(y)),
            (
                "biomes",
                Tag::compound([(
                    "palette",
                    Tag::List(vec![string("minecraft:nether_wastes")]),
                )]),
            ),
        ]));
    }
    let mut west_sections = vec![quart_section(
        0,
        "minecraft:soul_sand_valley",
        "minecraft:crimson_forest",
    )];
    for y in 1..16 {
        west_sections.push(Tag::compound([
            ("Y", Tag::Byte(y)),
            (
                "biomes",
                Tag::compound([(
                    "palette",
                    Tag::List(vec![string("minecraft:soul_sand_valley")]),
                )]),
            ),
        ]));
    }
    save.write_records(
        "region",
        vec![
            ((0, 0), Some(record(0, 0, center_sections))),
            ((-1, 0), Some(record(-1, 0, west_sections))),
        ],
        true,
    )
    .unwrap();

    let center = save.load(0, 0, registry(), biomes()).unwrap();
    let west = save.load(-1, 0, registry(), biomes()).unwrap();
    assert!(center.block_biomes_at_y(0));
    assert!(center.block_biomes_at_y(16));
    assert!(west.block_biomes_at_y(0));
    assert_eq!(center.biome(1, 17, 1), crimson);

    let zoom = horizon_core::biome::BiomeZoom::new(horizon_core::biome::obfuscate_seed(SEED));
    let mut zoomed_from_west = false;
    for y in 0..16 {
        for z in 0..16 {
            let [qx, qy, qz] = zoom.quart_at_block(horizon_core::position::BlockPos::new(0, y, z));
            if qx < 0 && qy < 4 && (0..4).contains(&qz) {
                assert_eq!(center.biome(0, y, z), soul, "at (0, {y}, {z})");
                zoomed_from_west = true;
            }
        }
    }
    assert!(zoomed_from_west);

    let mut zoomed_from_center = false;
    for y in 0..16 {
        for z in 0..16 {
            let [qx, qy, qz] = zoom.quart_at_block(horizon_core::position::BlockPos::new(-1, y, z));
            if qx >= 0 && qy < 4 && (0..4).contains(&qz) {
                let expected = if [qx, qy, qz] == [0, 0, 0] {
                    crimson
                } else {
                    wastes
                };
                assert_eq!(west.biome(-1, y, z), expected, "at (-1, {y}, {z})");
                zoomed_from_center = true;
            }
        }
    }
    assert!(zoomed_from_center);

    // The direct far decoder must preserve the same per-block edits as gameplay.
    let far = save.load_far(0, 0, registry(), biomes()).unwrap();
    assert_eq!(biome_of(&far), biome_of(&center));

    let resaved = encode_with(&center, registry(), biomes(), None, LevelShape::NETHER);
    assert!(resaved.tag.get("horizon:legacy_biomes").is_none());
    assert!(resaved.tag.get("horizon:quart_sections").is_none());
}

/// The neighbour's large, unrelated fields need not be materialized on each upgrade.
/// Replacing that neighbour still changes the cells that win at the border.
#[test]
fn repeated_upgrades_skip_neighbour_payloads_and_see_new_borders() {
    let world = tempfile::tempdir().unwrap();
    write_world_seed(world.path(), SEED).unwrap();
    let dir = world.path().join("dimensions/minecraft/the_nether");
    let save = SaveDir::new(dir, LevelShape::NETHER);
    let at = (31, -1);
    let east = (32, -1);
    let mut centre = of_26_3(at);
    let Tag::Compound(fields) = &mut centre.tag else {
        unreachable!()
    };
    fields.insert("isLightOn".into(), Tag::Byte(1));
    fields.insert("InhabitedTime".into(), Tag::Long(12345));
    let Some(Tag::List(sections)) = centre.tag.get_mut("sections") else {
        unreachable!()
    };
    let Tag::Compound(first) = &mut sections[0] else {
        unreachable!()
    };
    first.insert("BlockLight".into(), Tag::ByteArray(vec![0x21; 2048]));
    first.insert(
        "block_states".into(),
        Tag::compound([("palette", Tag::List(vec![string("minecraft:bell")]))]),
    );
    let mut neighbour = of_26_3(east);
    let Tag::Compound(fields) = &mut neighbour.tag else {
        unreachable!()
    };
    const PAYLOAD: usize = 1 << 20;
    fields.insert("unrelated".into(), Tag::ByteArray(vec![1; PAYLOAD]));
    save.write_records(
        "region",
        vec![(at, Some(centre)), (east, Some(neighbour))],
        true,
    )
    .unwrap();
    let load = || save.load(at.0, at.1, registry(), biomes()).unwrap();
    let far = || save.load_far(at.0, at.1, registry(), biomes()).unwrap();
    let old = biome_of(&upgraded(at, &[], &[east], false));
    let loaded = load();
    assert!(biome_of(&loaded) == old);
    let (again, allocations) = horizon_threads::allocation_probe::measure(far);
    assert!(biome_of(&again) == old);
    let encoded =
        |chunk: &Chunk| encode_with(chunk, registry(), biomes(), None, LevelShape::NETHER);
    assert_eq!(encoded(&again), encoded(&loaded));
    assert!(allocations.bytes < PAYLOAD, "{allocations:?}");

    let finished = Chunk::with_layout(east.0, east.1, LevelShape::NETHER.column());
    let new = biome_of(&upgraded(at, std::slice::from_ref(&finished), &[], false));
    assert!(new != old);
    let record = encode_with(&finished, registry(), biomes(), None, LevelShape::NETHER);
    save.write_records("region", vec![(east, Some(record))], false)
        .unwrap();
    assert!(biome_of(&far()) == new);
    save.flush().unwrap();
    assert!(biome_of(&load()) == new);
}

#[test]
fn an_upgrade_sees_a_neighbour_file_replaced_or_removed_before_saving() {
    let world = tempfile::tempdir().unwrap();
    write_world_seed(world.path(), SEED).unwrap();
    let dir = world.path().join("dimensions/minecraft/the_nether");
    let at = (31, -1);
    let east = (32, -1);
    let shape = LevelShape::NETHER;
    let save = SaveDir::new(dir.clone(), shape);
    save.write_records("region", vec![(at, Some(of_26_3(at)))], true)
        .unwrap();
    // A separate writer changes the file without advancing this reader's stamp.
    let write_east = |record| {
        SaveDir::new(dir.clone(), shape)
            .write_records("region", vec![(east, Some(record))], true)
            .unwrap();
    };
    write_east(of_26_3(east));
    let load = |save: &SaveDir| save.load(at.0, at.1, registry(), biomes()).unwrap();
    let old = biome_of(&load(&save));
    assert!(old == biome_of(&upgraded(at, &[], &[east], false)));

    let finished = Chunk::with_layout(east.0, east.1, shape.column());
    std::fs::remove_file(save.region_path("region", 1, -1)).unwrap();
    write_east(encode_with(&finished, registry(), biomes(), None, shape));
    let replaced = biome_of(&upgraded(at, &[finished], &[], false));
    assert!(replaced != old);
    assert!(biome_of(&load(&save)) == replaced);

    std::fs::remove_file(save.region_path("region", 1, -1)).unwrap();
    let edge = biome_of(&upgraded(at, &[], &[], false));
    assert!(edge != replaced);
    save.save(&[Arc::new(load(&save))], registry(), biomes())
        .unwrap();
    drop(save);
    assert!(biome_of(&load(&SaveDir::new(dir, shape))) == edge);
}

#[test]
fn a_far_upgrade_resolves_implicit_minecraft_biomes_like_gameplay() {
    let world = tempfile::tempdir().unwrap();
    write_world_seed(world.path(), SEED).unwrap();
    let dir = world.path().join("dimensions/minecraft/the_nether");
    let save = SaveDir::new(dir, LevelShape::NETHER);
    let mut record = of_26_3((0, 0));
    let Tag::Compound(fields) = &mut record.tag else {
        unreachable!()
    };
    fields.insert("isLightOn".into(), Tag::Byte(1));
    let Some(Tag::List(sections)) = record.tag.get_mut("sections") else {
        unreachable!()
    };
    for (i, section) in sections.iter_mut().enumerate() {
        let name = if i % 2 == 0 { "plains" } else { ":plains" };
        *section.get_mut("biomes").unwrap() =
            Tag::compound([("palette", Tag::List(vec![string(name)]))]);
    }
    save.write_records("region", vec![((0, 0), Some(record))], true)
        .unwrap();
    let far = save.load_far(0, 0, registry(), biomes()).unwrap();
    let loaded = save.load(0, 0, registry(), biomes()).unwrap();
    let plains = biomes().saved_id("minecraft:plains");
    assert!(biome_of(&loaded).iter().all(|&id| id == plains));
    assert!(biome_of(&far) == biome_of(&loaded));
}

#[test]
fn direct_far_decode_keeps_legacy_fields_before_the_version() {
    let dir = tempfile::tempdir().unwrap();
    let save = SaveDir::new(
        dir.path().join("dimensions/minecraft/the_nether"),
        LevelShape::NETHER,
    );
    let decoder = far_decode::FarDecoder {
        registry: registry(),
        biomes: biomes(),
        tables: None,
        shape: LevelShape::NETHER,
        limits: Limits::default(),
    };
    let mut record = of_26_3((0, 0));
    let Tag::Compound(fields) = &mut record.tag else {
        unreachable!()
    };
    fields.insert("isLightOn".into(), Tag::Byte(1));
    fields.insert("LastUpdate".into(), Tag::Long(123));
    let version = fields
        .remove(&nbt::JavaString::from("DataVersion"))
        .unwrap();
    // Append DataVersion last, after even the sections, instead of in sorted order.
    let mut bytes = nbt::write_named(&record, decoder.limits).unwrap();
    let tail =
        nbt::write_network(&Tag::compound([("DataVersion", version)]), decoder.limits).unwrap();
    bytes.pop(); // End of root
    bytes.extend_from_slice(&tail[1..]); // Compound payload, including its end
    let (chunk, _) = decoder.decode(&bytes, &save).unwrap().unwrap();
    assert_eq!(chunk.saved.unwrap().last_update, 123);
}
