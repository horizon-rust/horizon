//! The passes that make a tile's terrain, finished for one level.
use crate::{
    Error,
    density::{Graph, Kind, Sampler, Writer},
    rules::Rules,
    world::{Climate, Palette, World},
};
use horizon_core::{
    density::{Beardifier, BinaryOp, SamplerShape, UnaryOp},
    geometry::trig::sine_table,
    noise::SimplexNoise,
    random::LegacyRandom,
};
use horizon_gpu_compute::{
    Groups, Memory, Program, Step,
    spirv::{Module, Value},
};
use horizon_world::{
    registry::BlockStateId,
    worldgen::{
        aquifer::AquiferField, generator::gpu::Parts, material_condition::MaterialRule,
        router::RouterField,
    },
};
use std::{collections::HashMap, sync::Arc};

/// Chunks along X and Z in a tile.
pub const SIZE: [i32; 2] = [16, 16];
/// Bytes of structure pieces a tile may hold (32 each).
pub const PIECES: u64 = 2 << 20;
/// The depth intervals of the climate boxes that `names.glsl` has room for.
const DEPTHS: usize = 4;
/// The highest block of an ore vein plus one, there.
const VEIN_TOP: i32 = 51;

macro_rules! shaders {
    ($($name:literal),* $(,)?) => {
        [$(($name, include_bytes!(concat!("../shaders/spv/", $name, ".spv")).as_slice())),*]
    };
}
const SHADERS: [(&str, &[u8]); 20] = shaders![
    "args",
    "axes",
    "biomes",
    "blocks",
    "cells",
    "climate",
    "columns",
    "ellipsoids",
    "fiddles",
    "flatten",
    "info",
    "lattice",
    "near",
    "noises",
    "origins",
    "pack",
    "surface",
    "tops",
    "tunnels",
    "walk",
];
/// Every buffer by its binding.
const BIND: [&str; 38] = [
    "rows",
    "permutations",
    "origins",
    "axes",
    "columns",
    "lattice",
    "heads",
    "spline_nodes",
    "spline_points",
    "world",
    "surface",
    "cells",
    "info",
    "mask",
    "codes",
    "leaves",
    "biomes",
    "fiddles",
    "tops",
    "result",
    "updates",
    "heights",
    "beards",
    "pieces",
    "beard_kernel",
    "sine",
    "tunnels",
    "ellipsoids",
    "counts",
    "path",
    "widths",
    "checks",
    "climates",
    "packed",
    "sections",
    "near_axes",
    "flat_heights",
    "column_noises",
];

/// The two ore veins of the rules, in their order, and where they stand in `vein`'s answers.
struct Vein<'a> {
    blocks: [BlockStateId; 3],
    chance: f32,
    samplers: [&'a Sampler; 3],
}
/// Collects the veins that every block is asked about: the rules before the first other rule that has an
/// answer are not enough to look at, so a vein under a condition is refused.
fn veins<'a>(rule: &'a MaterialRule, out: &mut Vec<Vein<'a>>, always: bool) -> Result<(), Error> {
    match rule {
        MaterialRule::Reference(rule) => veins(rule, out, always)?,
        MaterialRule::Sequence(rules) => {
            for rule in rules {
                veins(rule, out, always)?;
            }
        }
        MaterialRule::Condition { then_run, .. } => veins(then_run, out, false)?,
        MaterialRule::OreVein {
            ore,
            raw_ore,
            filler,
            raw_ore_chance,
            density,
            richness,
            filler_gap,
            positive_y,
            ..
        } => {
            if !always || positive_y[1] >= VEIN_TOP {
                return Err("an ore vein that is not the Overworld's".into());
            }
            out.push(Vein {
                blocks: [*ore, *raw_ore, *filler],
                chance: *raw_ore_chance,
                samplers: [density, richness, filler_gap],
            });
        }
        MaterialRule::Block(_) | MaterialRule::Bandlands => {}
    }
    Ok(())
}

struct Modules(HashMap<&'static str, Module>);
impl Modules {
    fn set(&mut self, name: &str, value: Value) -> Result<(), Error> {
        for module in self.0.values_mut() {
            module.set(name, value)?;
        }
        Ok(())
    }
    /// Writes a list in every shader that has it.
    fn table(&mut self, name: &str, entries: &[Vec<Value>]) -> Result<(), Error> {
        for module in self.0.values_mut().filter(|m| m.has(name)) {
            module.table(name, entries)?;
        }
        Ok(())
    }
    fn get(&mut self, name: &str) -> &mut Module {
        self.0.get_mut(name).expect("a shader of this list")
    }
    /// Writes a function of the position alone.
    fn density<'a>(
        &mut self,
        shader: &str,
        name: &str,
        graph: &mut Graph<'a>,
        kind: Kind,
        sampler: &'a Sampler,
    ) -> Result<(), Error> {
        self.get(shader)
            .define(name, |body, p| -> Result<_, Error> {
                let mut writer = Writer::new(graph, kind, body, p[0], p.get(1).copied())?;
                if shader == "blocks" {
                    writer = writer.near();
                }
                if name == "final_density" {
                    writer = writer.beard();
                }
                Ok(Some(writer.value(body, sampler)?))
            })
    }
}

/// What a tile is made with.
pub struct Terrain {
    pub program: Program,
    pub world: World,
    pub palette: Arc<[BlockStateId]>,
}

/// The program for the level, or why its terrain can't be the GPU's.
pub fn terrain(parts: &Parts<'_>) -> Result<Terrain, Error> {
    let mut graph = Graph::default();
    let mut palette = Palette::new(parts)?;
    let mut modules = Modules(HashMap::new());
    for (name, spirv) in SHADERS {
        modules.0.insert(name, Module::new(spirv)?);
    }
    let router = |field| parts.router.get(field);

    // The climate's columns come first (`C_OFFSET` and so on).
    let depth = graph.shape(router(RouterField::Depth))?;
    let SamplerShape::Binary {
        operation: BinaryOp::Add,
        left: gradient,
        right: offset,
    } = *depth
    else {
        return Err("the biomes' depth is not a gradient and an offset".into());
    };
    let climate = [
        offset,
        router(RouterField::Temperature),
        router(RouterField::Vegetation),
        router(RouterField::Continents),
        router(RouterField::Erosion),
        router(RouterField::Ridges),
    ];
    for (k, sampler) in climate.into_iter().enumerate() {
        if graph.column(sampler)? != k as u32 {
            return Err("two climate values are the same".into());
        }
    }
    modules.density("biomes", "depth_gradient", &mut graph, Kind::Step, gradient)?;

    // Every block: this finds what is interpolated. The density's own corners come before the veins'.
    let density = router(RouterField::FinalDensity);
    modules.density("blocks", "final_density", &mut graph, Kind::Blocks, density)?;
    let density_lattices = graph.lattices.len();
    let mut found = Vec::new();
    veins(parts.rule, &mut found, true)?;
    let [first, second] = &found[..] else {
        return Err("there are not two ore veins".into());
    };
    if (1..3).any(|k| !Arc::ptr_eq(first.samplers[k], second.samplers[k])) {
        return Err("the ore veins differ in more than their density".into());
    }
    for (name, sampler) in [
        ("vein_density_0", first.samplers[0]),
        ("vein_density_1", second.samplers[0]),
        ("vein_richness", first.samplers[1]),
        ("vein_gap", first.samplers[2]),
    ] {
        modules.density("blocks", name, &mut graph, Kind::Blocks, sampler)?;
    }
    let barrier = parts.aquifer(AquiferField::Barrier);
    modules.density("blocks", "barrier", &mut graph, Kind::Point, barrier)?;
    modules.set("VEIN_CHANCE_0", Value::Float(first.chance))?;
    modules.set("VEIN_CHANCE_1", Value::Float(second.chance))?;
    let mut vein_blocks = vec![
        palette.number(
            parts
                .data
                .registry()
                .default_state("minecraft:stone")
                .ok_or("no stone")?,
        ),
    ];
    for vein in [first, second] {
        vein_blocks.extend(vein.blocks.map(|block| palette.number(block)));
    }

    // The corners. Their noises have to have the first rows: only those have their axes worked out.
    if graph.row_count() != 0 {
        return Err("a noise of a block that is not in `near_axes`".into());
    }
    modules
        .get("lattice")
        .define("lattice_at", |body, arguments| -> Result<_, Error> {
            let [p, column, at, points] = arguments[..] else {
                return Err("lattice_at".into());
            };
            let lattices = graph.lattices.clone();
            let (own, veins) = lattices.split_at(density_lattices);
            let place = [p, column, at, points];
            corners(&mut graph, body, place, 0, own)?;
            let low = body.call("under_vein_top", &[p])?;
            body.when(low, |body| {
                corners(&mut graph, body, place, density_lattices, veins)
            })?;
            Ok(None)
        })?;
    let table_rows = graph.row_count();

    surface(&mut modules, &mut graph, parts)?;
    aquifer(&mut modules, &mut graph, parts)?;

    let mut rules = Rules::new(&mut graph, parts, &mut palette, vein_blocks)?;
    rules.write(modules.get("walk"))?;
    let (column_noises, vein_blocks) = (rules.columns, rules.veins);
    let one = |v: u32| vec![Value::Uint(v)];
    modules.table(
        "vein_blocks",
        &vein_blocks.into_iter().map(one).collect::<Vec<_>>(),
    )?;
    let rows = column_noises
        .iter()
        .map(|(_, rows, _)| rows.map(Value::Uint).to_vec());
    modules.table("noise_rows", &rows.collect::<Vec<_>>())?;
    let scales = column_noises
        .iter()
        .map(|(.., scale)| vec![Value::Double(*scale)]);
    modules.table("noise_scale", &scales.collect::<Vec<_>>())?;

    let near_rows = graph.near_rows()?;
    modules.table(
        "near_row",
        &near_rows.iter().copied().map(one).collect::<Vec<_>>(),
    )?;
    let scales = graph
        .near
        .iter()
        .map(|near| near.scale.map(Value::Double).to_vec());
    modules.table("near_scale", &scales.collect::<Vec<_>>())?;

    let climate = Climate::new(parts)?;
    if climate.depths.len() != DEPTHS {
        return Err("the biomes have other depths".into());
    }
    modules.table(
        "depth_start",
        &climate.starts.iter().copied().map(one).collect::<Vec<_>>(),
    )?;
    let boxes = climate
        .depths
        .iter()
        .map(|depth| depth.map(Value::Int).to_vec());
    modules.table("depth_box", &boxes.collect::<Vec<_>>())?;

    // Nothing adds a column from here on.
    modules
        .get("columns")
        .define("columns_at", |body, arguments| -> Result<_, Error> {
            let keys = graph.columns.clone();
            let mut writer = Writer::new(&mut graph, Kind::Columns, body, arguments[0], None)?;
            for (k, value) in writer.values(body, &keys)?.into_iter().enumerate() {
                let k = body.uint(k as u32);
                body.call("set_column", &[arguments[1], k, value])?;
            }
            Ok(None)
        })?;

    // The frozen oceans' noises don't depend on the seed.
    let frozen = graph.tables.len() as u32;
    let mut random = LegacyRandom::new(3456);
    let mut simplex: Vec<_> = (0..3)
        .map(|_| SimplexNoise::with_skipped_offsets(&mut random, true))
        .collect();
    simplex.push(SimplexNoise::with_skipped_offsets(
        &mut LegacyRandom::new(2345),
        true,
    ));
    let tables = simplex
        .iter()
        .map(|s| (*s.table().offsets(), *s.table().permutations()));
    graph.tables.extend(tables);

    for (name, biome) in [
        ("ERODED_BADLANDS", "minecraft:eroded_badlands"),
        ("FROZEN_OCEAN", "minecraft:frozen_ocean"),
        ("DEEP_FROZEN_OCEAN", "minecraft:deep_frozen_ocean"),
    ] {
        let id = parts
            .data
            .biome_id(biome)
            .ok_or_else(|| format!("no {biome}"))?;
        modules.set(&format!("B_{name}"), Value::Uint(id.0))?;
        if name != "ERODED_BADLANDS" {
            let melts = parts.melts(id).ok_or("a frozen ocean of another kind")?;
            modules.set(&format!("MELTS_{name}"), Value::Bool(melts))?;
        }
    }
    let room = Room::new();
    let near = graph.near.len() as u32;
    for (name, value) in [
        ("COLUMNS", graph.columns.len() as u32),
        ("LATTICES", graph.lattices.len() as u32),
        ("COLUMN_NOISES", column_noises.len() as u32),
        ("NEAR_COUNT", near),
        ("TABLE_FROZEN", frozen),
        ("MAX_ELLIPSOIDS", room.ellipsoids),
        ("MAX_TUNNELS", room.tunnels),
        ("MAX_CANYONS", room.canyons),
        ("MAX_PACKED", room.packed),
    ] {
        modules.set(name, Value::Uint(value))?;
    }
    let world = World::new(parts, &mut palette, SIZE)?;
    let words = |values: &[f32]| values.iter().flat_map(|v| v.to_le_bytes()).collect();
    let [rows, permutations, spline_nodes, spline_points] = graph.buffers();
    let mut buffers = vec![
        ("rows", Memory::Table(rows)),
        ("permutations", Memory::Table(permutations)),
        ("spline_nodes", Memory::Table(spline_nodes)),
        ("spline_points", Memory::Table(spline_points)),
        ("leaves", Memory::Table(climate.leaves)),
        ("beard_kernel", Memory::Table(words(Beardifier::kernel()))),
        ("sine", Memory::Table(words(sine_table()))),
        ("world", Memory::Input(world.size())),
        ("origins", Memory::Input(16)),
        ("beards", Memory::Input(48 * CHUNKS)),
        ("pieces", Memory::Input(PIECES)),
    ];
    let counts = Counts {
        rows: table_rows,
        columns: graph.columns.len() as u32,
        lattices: graph.lattices.len() as u32,
        column_noises: column_noises.len() as u32,
        near: near * (16 * (SIZE[0] + SIZE[1]) as u32 + 384),
    };
    buffers.extend(memory(&counts, &room));
    let shaders = (SHADERS.into_iter()).map(|(name, _)| (name, modules.0[name].finish()));
    Ok(Terrain {
        program: Program {
            shaders: shaders.collect(),
            buffers,
            bind: BIND.to_vec(),
            steps: steps(&counts),
            frames: 1,
        },
        world,
        palette: palette.blocks(),
    })
}

/// Writes the values of `samplers` at a corner to their places, from `first` on.
fn corners<'a>(
    graph: &mut Graph<'a>,
    body: &mut horizon_gpu_compute::spirv::Body<'_>,
    [p, column, at, points]: [u32; 4],
    first: usize,
    samplers: &[&'a Sampler],
) -> Result<(), Error> {
    let mut writer = Writer::new(graph, Kind::Lattice, body, p, Some(column))?;
    let values = writer.all(body, samplers)?;
    for (k, value) in values.into_iter().enumerate() {
        let k = body.uint((first + k) as u32);
        body.call("set_lattice", &[k, at, points, value])?;
    }
    Ok(())
}

/// The highest block of the ground, which the aquifers and the surface rules search for in the same way.
fn surface<'a>(
    modules: &mut Modules,
    graph: &mut Graph<'a>,
    parts: &Parts<'a>,
) -> Result<(), Error> {
    let other = "the surface is not searched for as in the Overworld";
    let search = graph.unwrapped(parts.aquifer(AquiferField::SurfaceLevel))?;
    let shape = graph.shape(search)?;
    let SamplerShape::Surface {
        density,
        upper,
        lower: -64,
        height: 8,
    } = *shape
    else {
        return Err(other.into());
    };
    let level = graph.unwrapped(parts.router.get(RouterField::ChunkSurfaceLevel))?;
    let input = match *graph.shape(level)? {
        SamplerShape::Interpolated {
            input,
            cell_size: [16, 1, 16],
        } => input,
        SamplerShape::Upscale { input, axes } if axes.map(|a| a.cell_size) == [16, 1, 16] => input,
        _ => return Err(other.into()),
    };
    if !Arc::ptr_eq(graph.unwrapped(input)?, search) {
        return Err(other.into());
    }
    let upper = graph.column(upper)?;
    modules.density("surface", "surface_density", graph, Kind::Step, density)?;
    modules
        .get("surface")
        .define("surface_upper", |body, column| -> Result<_, Error> {
            let k = body.uint(upper);
            Ok(Some(body.call("column_value", &[column[0], k])?))
        })
}

fn aquifer<'a>(
    modules: &mut Modules,
    graph: &mut Graph<'a>,
    parts: &Parts<'a>,
) -> Result<(), Error> {
    let other = "the aquifers are not the Overworld's";
    let SamplerShape::Binary {
        operation: BinaryOp::Minimum { .. },
        left: exclusion_a,
        right,
    } = *graph.shape(parts.aquifer(AquiferField::Exclusion))?
    else {
        return Err(other.into());
    };
    let SamplerShape::Unary {
        operation: UnaryOp::Maximum(0.0),
        input: exclusion_b,
    } = *graph.shape(right)?
    else {
        return Err(other.into());
    };
    for (name, sampler) in [
        ("exclusion_a", exclusion_a),
        ("exclusion_b", exclusion_b),
        ("floodedness", parts.aquifer(AquiferField::Floodedness)),
        ("spread", parts.aquifer(AquiferField::Spread)),
        ("lava", parts.aquifer(AquiferField::Lava)),
    ] {
        modules.density("cells", name, graph, Kind::Point, sampler)?;
    }
    Ok(())
}

const CHUNKS: u64 = (SIZE[0] * SIZE[1]) as u64;
/// Room in the lists: a wide margin over what a tile holds, and `overflow` tells if it isn't enough.
struct Room {
    ellipsoids: u32,
    tunnels: u32,
    canyons: u32,
    packed: u32,
}
impl Room {
    fn new() -> Self {
        let chunks = CHUNKS as u32;
        Self {
            ellipsoids: (chunks * 700).max(60_000),
            tunnels: (chunks * 6).max(4_000) + 3_000,
            canyons: chunks / 4 + 200,
            packed: (chunks * 6_000).max(200_000),
        }
    }
}
struct Counts {
    rows: u32,
    columns: u32,
    lattices: u32,
    column_noises: u32,
    near: u32,
}
/// The density's corners in a tile.
const POINTS: [u32; 3] = [4 * SIZE[0] as u32 + 1, 49, 4 * SIZE[1] as u32 + 1];
/// Quart columns: with the climate's border, with the biomes' and with the zoom's.
const fn quarts(border: u32) -> u32 {
    (4 * SIZE[0] as u32 + border) * (4 * SIZE[1] as u32 + border)
}
const BORDERED: u32 = quarts(24);
const CLIMATES: u32 = quarts(8);
const BIOMES: u32 = quarts(2);
const CELLS: u32 = 35 * (SIZE[0] as u32 + 2) * (SIZE[1] as u32 + 2);

/// What comes back, and the buffer it comes back in.
const COPIED: [(&str, &str); 6] = [
    ("counts", "host_counts"),
    ("info", "host_info"),
    ("sections", "host_sections"),
    ("flat_heights", "host_flat_heights"),
    ("biomes", "host_biomes"),
    ("packed", "host_packed"),
];
/// The word of `counts` that counts the words of `packed`.
const PACKED_WORDS: usize = 12;

fn memory(counts: &Counts, room: &Room) -> Vec<(&'static str, Memory)> {
    let chunks = CHUNKS;
    let points: u64 = POINTS.iter().map(|v| u64::from(*v)).product();
    let words = [
        (
            "axes",
            u64::from(3 * counts.rows * POINTS.iter().sum::<u32>()),
        ),
        ("columns", u64::from(counts.columns * BORDERED)),
        ("lattice", u64::from(counts.lattices) * points),
        ("heads", chunks),
        ("surface", u64::from(BORDERED)),
        ("cells", u64::from(CELLS)),
        ("info", 2 * chunks),
        ("mask", 3072 * chunks),
        ("codes", 24576 * chunks),
        ("biomes", 24 * u64::from(BIOMES)),
        ("fiddles", 98 * u64::from(BIOMES)),
        ("tops", 13 * 256 * chunks),
        ("result", 24576 * chunks),
        ("updates", 3072 * chunks),
        ("heights", 1536 * chunks),
        ("tunnels", 26 * u64::from(room.tunnels)),
        ("ellipsoids", 24 * u64::from(room.ellipsoids)),
        ("counts", 13),
        ("path", 6 * 112 * u64::from(room.tunnels)),
        ("widths", 384 * u64::from(room.canyons)),
        ("checks", 4 * u64::from(room.tunnels)),
        ("climates", (6 + 3 * DEPTHS as u64) * u64::from(CLIMATES)),
        ("packed", u64::from(room.packed)),
        ("sections", 72 * chunks),
        ("near_axes", 3 * u64::from(counts.near)),
        ("flat_heights", 256 * chunks),
        (
            "column_noises",
            256 * u64::from(counts.column_noises) * chunks,
        ),
    ];
    let size = |name| {
        let found = words.iter().find(|(n, _)| *n == name);
        4 * found.expect("a buffer of this list").1
    };
    let copied = COPIED.map(|(from, to)| (to, Memory::Output(size(from))));
    let own = words.map(|(name, words)| (name, Memory::Gpu(4 * words)));
    own.into_iter().chain(copied).collect()
}

/// The passes in their order. None may hold the GPU for long, not even an idle one whose clocks are a
/// twelfth of the full ones: big ones are cut into parts.
fn steps(counts: &Counts) -> Vec<Step> {
    let chunks = CHUNKS as u32;
    let mut out = Vec::new();
    let run = |shader, first: u32, groups| {
        let [x, y, z] = POINTS;
        Step::Run {
            shader,
            push: vec![x, y, z, 1, 4, 8, 4, counts.rows, first, SIZE[1] as u32],
            groups,
        }
    };
    // One invocation an item, at most `step` items at once.
    let each = |out: &mut Vec<Step>, shader, items: u32, step: u32, local: u32| {
        for first in (0..items).step_by(step as usize) {
            let groups = step.min(items - first).div_ceil(local);
            out.push(run(shader, first, Groups::Direct([groups, 1, 1])));
        }
    };
    out.extend(["counts", "mask", "heads"].map(|name| Step::Fill(name, 0)));
    let coordinates: u32 = POINTS.iter().sum();
    out.push(run(
        "axes",
        0,
        Groups::Direct([coordinates.div_ceil(64), counts.rows, 1]),
    ));
    each(&mut out, "columns", BORDERED, 1 << 15, 64);
    each(&mut out, "surface", BORDERED, BORDERED, 64);
    each(&mut out, "cells", CELLS, 1 << 17, 64);
    each(&mut out, "info", chunks, chunks, 64);
    each(&mut out, "near", counts.near, counts.near, 64);
    each(&mut out, "lattice", POINTS.iter().product(), 1 << 19, 64);
    let origins = (SIZE[0] + 16) as u32 * (SIZE[1] + 16) as u32;
    each(&mut out, "origins", origins, origins, 64);
    // The tunnels, and then those they split into.
    for round in 0..2 {
        out.push(run("args", round, Groups::Direct([1; 3])));
        out.push(run("tunnels", 0, Groups::Indirect("counts", 0)));
    }
    each(&mut out, "ellipsoids", chunks, 256, 1);
    for first in (0..chunks).step_by(128) {
        let groups = [768, (chunks - first).min(128), 1];
        out.push(run("blocks", first, Groups::Direct(groups)));
    }
    each(&mut out, "tops", chunks * 256, 1 << 18, 64);
    each(&mut out, "climate", CLIMATES, 1 << 15, 64);
    each(&mut out, "biomes", BIOMES, 1 << 18, 64);
    each(&mut out, "fiddles", BIOMES * 98, 1 << 22, 64);
    each(&mut out, "noises", chunks, 512, 1);
    each(&mut out, "walk", chunks * 256, 1 << 15, 64);
    each(&mut out, "flatten", chunks * 256, 1 << 18, 64);
    for first in (0..chunks).step_by(1024) {
        let groups = [24, (chunks - first).min(1024), 1];
        out.push(run("pack", first, Groups::Direct(groups)));
    }
    let [copied @ .., (packed, host_packed)] = COPIED;
    out.extend(copied.map(|(from, to)| Step::Copy(from, to)));
    out.push(Step::CopyCounted {
        from: packed,
        to: host_packed,
        counts: "host_counts",
        word: PACKED_WORDS,
        unit: 4,
    });
    out
}
