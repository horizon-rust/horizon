//! The tables `Mesher` reads, as `u32` buffers for the compute shaders in `shaders/gpu_mesh`, whose
//! `common.glsl` describes the layouts, and what comparing a mesh of theirs needs. What the shaders have no
//! room or rule for (a mod's or pack's) is an error, and the CPU then does all the meshing.
use super::{
    Info, MeshTables, OPAQUE_LAYER, TerrainVertex, Tint, fluid, hdr_tier, lighting, packed,
    redstone_color, sides, stem_color,
};
use crate::{
    biome::{Biomes, GrassModifier},
    models::catalog::{BakedFace, StateModels},
};
use horizon_assets::model::Direction as D;
use horizon_gpu_compute::{
    Error,
    spirv::{Module, Value},
};
use horizon_world::{fluid::FluidKind, registry::BlockStateId};
use std::collections::HashMap;

const COLD: usize = 20;
const FACE: usize = 32;

/// The part of a sorted mesh (`Sides::part_end`) a solid quad goes to, sorted for one pass.
pub fn part(quad: &[TerrainVertex; 4]) -> usize {
    sides::bucket(quad) * 2 + usize::from(quad[0].layer & OPAQUE_LAYER == 0)
}
/// Every solid quad of a finished mesh with its part, in one order: what two meshes of the same quads share.
pub fn packed_quads(mesh: &super::SectionMesh) -> Vec<(usize, [u32; 24])> {
    let mut part = 0;
    let mut out: Vec<_> = (0..mesh.solid_quads())
        .map(|q| {
            while mesh.sides.part_end(part) as usize <= q {
                part += 1;
            }
            let (words, slot) = if mesh.packed.is_empty() {
                return (
                    part,
                    bytemuck::cast_slice(&mesh.solid)[q * 24..][..24]
                        .try_into()
                        .expect("a quad"),
                );
            } else if mesh.narrow {
                super::narrow::wide_record(&mesh.packed, q, mesh.narrow_sourced)
            } else {
                (mesh.packed[q], q)
            };
            let quad: [TerrainVertex; 4] = std::array::from_fn(|corner| {
                if words[5] & packed::FULL == 0 {
                    packed::packed_vertex(&words, corner)
                } else if words[5] & packed::BOX != 0 {
                    let ends = &mesh.packed[slot + (words[5] & 0xFFFF) as usize];
                    packed::box_vertex(&words, ends, corner)
                } else {
                    bytemuck::cast(mesh.packed[slot + words[0] as usize + corner])
                }
            });
            (part, bytemuck::cast(quad))
        })
        .collect();
    out.sort_unstable();
    out
}
/// The UV words of a vertex, which only this crate can read.
pub fn uv(v: &TerrainVertex) -> [u16; 2] {
    v.uv
}

/// A tint's kind (0 none, 1 grass, 2 foliage, 3 dry foliage, 4 water, 5 constant) and constant:
/// `world_tint` without packs.
fn tint(t: Tint) -> Result<(u32, u32), Error> {
    Ok(match t {
        Tint::None => (0, 0),
        Tint::Grass | Tint::GrassBlock | Tint::SugarCane | Tint::TallGrassUpper => (1, 0),
        Tint::Foliage => (2, 0),
        Tint::DryFoliage => (3, 0),
        Tint::Water => (4, 0),
        Tint::Constant(c) => (5, c),
        Tint::LilyPad => (5, 0x20_8030),
        Tint::Redstone(p) => (5, redstone_color(p)),
        Tint::Stem(age) => (5, stem_color(age)),
        Tint::Mod(_) => return Err("a mod's or pack's block colour".into()),
    })
}
fn family(kind: FluidKind) -> Result<u32, Error> {
    Ok(match kind {
        FluidKind::Empty => 0,
        FluidKind::Water | FluidKind::FlowingWater => 1,
        FluidKind::Lava | FluidKind::FlowingLava => 2,
        _ => return Err("a mod's fluid".into()),
    })
}
fn hot(s: &Info) -> Result<u32, Error> {
    let bits = [
        s.shade == 0.2,
        s.permeable,
        s.solid,
        s.emissive,
        s.full,
        s.model,
        s.block_entity,
        s.leaves,
        s.legacy_solid,
        s.overlay,
        s.blocks_flow,
        s.ice,
    ];
    if s.emission >= 16 || (s.shade != 0.2 && s.shade != 1.0) || s.colormap.is_some() {
        return Err("a block's light, shade or colormap".into());
    }
    let mut out = u32::from(s.emission);
    for (i, bit) in bits.into_iter().enumerate() {
        out |= u32::from(bit) << (4 + i);
    }
    Ok(out
        | u32::from(s.sturdy) << 16
        | family(s.fluid.kind())? << 22
        | u32::from(s.fluid.falling()) << 24)
}
fn face(f: &BakedFace, animated: &HashMap<u16, u32>) -> Result<[u32; FACE], Error> {
    let q = &f.quad;
    if f.fusion.is_some() || q.color.is_some() || q.ambient_occlusion.is_some() {
        return Err("a face only a resource pack or mod makes".into());
    }
    let mut w = [0u32; FACE];
    for i in 0..4 {
        for k in 0..3 {
            w[i * 3 + k] = q.positions[i][k].to_bits();
        }
        w[12 + i] = u32::from(f.uv_fixed[i][0]) | u32::from(f.uv_fixed[i][1]) << 16;
    }
    let opaque = f.opaque && !f.translucent;
    let layer = f.layer as u16 | if opaque { OPAQUE_LAYER } else { 0 };
    let quad: [TerrainVertex; 4] = std::array::from_fn(|i| TerrainVertex {
        pos: q.positions[i],
        uv: f.uv_fixed[i],
        layer,
        light: 0,
        color: u32::MAX,
    });
    // Exact on the 1/16 grid at any cell of the section, so the block's place changes nothing.
    let fixed = (q.positions.iter().flatten()).all(|&p| {
        p.abs() <= 32.0 && (p * 16.0).fract() == 0.0 && p.to_bits() != (-0.0f32).to_bits()
    });
    let record = packed::pack_quad(&quad, packed::WHITE).filter(|r| r[5] & packed::RECT == 0);
    let cube = record.filter(|_| fixed);
    if q.tint_index >= 14 || f.layer >= 1 << 15 {
        return Err("a face's tint or sprite number".into());
    }
    w[16] = q.cull.map_or(7, |d| d as u32)
        | (q.facing as u32) << 3
        | (q.shade_direction_override.unwrap_or(q.facing) as u32) << 6
        | u32::from(!q.shade) << 9
        | ((q.tint_index.max(-1) + 1) as u32) << 10
        | u32::from(f.shape.partial) << 14
        | u32::from(f.shape.cubic(false)) << 15
        | u32::from(f.shape.cubic(true)) << 16
        | u32::from(q.light[0].min(15)) << 17
        | u32::from(q.light[1].min(15)) << 21
        | u32::from(f.opaque) << 25
        | u32::from(f.translucent) << 26
        | u32::from(cube.is_some()) << 27
        | u32::from(fixed) << 28
        | (sides::bucket(&quad) as u32) << 29;
    w[17] = u32::from(layer)
        | u32::from(hdr_tier("", q.light[0])) << 16
        | animated.get(&(f.layer as u16)).copied().unwrap_or(0) << 20
        | u32::from(!opaque) << 28;
    if let Some(record) = cube {
        w[18] = record[2];
        w[19] = record[5] >> 12 & 0x3_FFFF;
    }
    for (to, b) in w[20..].iter_mut().zip(f.shape.bounds) {
        *to = b.to_bits();
    }
    Ok(w)
}

/// What the shaders are finished with for one set of tables.
pub struct Export {
    pub buffers: Vec<(&'static str, Vec<u32>)>,
    /// The numbers and lists of `consts.glsl`.
    constants: Vec<(&'static str, u32)>,
    lists: Vec<(&'static str, Vec<u32>)>,
    /// Animated sprite layers by the index (from 1) the faces hold.
    pub animated: Vec<u16>,
}
impl Export {
    pub fn finish(&self, spirv: &[u8]) -> Result<Vec<u32>, Error> {
        let mut module = Module::new(spirv)?;
        for &(name, value) in &self.constants {
            module.set(name, Value::Uint(value))?;
        }
        for (name, list) in &self.lists {
            if module.has(name) {
                let entries: Vec<_> = list.iter().map(|&v| vec![Value::Uint(v)]).collect();
                module.table(name, &entries)?;
            }
        }
        Ok(module.finish())
    }
}

pub fn export(
    tables: &MeshTables,
    catalog: &StateModels,
    biomes: &Biomes,
) -> Result<Export, Error> {
    let states = tables.info.len();
    let animated: Vec<u16> = (0..OPAQUE_LAYER)
        .filter(|&l| tables.is_animated(l))
        .collect();
    let index: HashMap<u16, u32> = (animated.iter().enumerate())
        .map(|(i, &l)| (l, i as u32 + 1))
        .collect();
    if animated.len() >= 128 {
        return Err(format!("{} animated sprites", animated.len()).into());
    }
    let modded = tables.has_section_geometry() || !tables.face_pickers.is_empty();
    if modded || !tables.colormaps.is_empty() || tables.water_colormap.is_some() {
        return Err("a mod's geometry or sprites, or a pack's colormaps".into());
    }
    // The most models one state draws, and the full water block.
    let (mut parts, mut water) = (1, None);
    let (mut hots, mut cold) = (Vec::with_capacity(states), vec![0u32; states * COLD]);
    let mut choices = vec![0u32];
    let mut known: HashMap<Vec<u32>, u32> = HashMap::new();
    for id in 0..states {
        let s = &tables.info[id];
        hots.push(hot(s)?);
        // Water has no model; the first of its states is the full block.
        if water.is_none() && family(s.fluid.kind())? == 1 && !s.model {
            water = Some(id as u32);
        }
        let c = &mut cold[id * COLD..][..COLD];
        let (faces, block, [skip, bars, ice, connections, properties]) = tables
            .visibility
            .export_state(BlockStateId(id as u32))
            .ok_or("a state without a shape")?;
        let tints = [tint(s.tints[0])?, tint(s.tints[1])?];
        c[0] = u32::from(s.tier)
            | tints[0].0 << 4
            | tints[1].0 << 8
            | u32::from(s.tint_count) << 12
            | u32::from(s.offset.is_some()) << 14
            | u32::from(skip) << 16
            | u32::from(bars) << 19
            | u32::from(ice) << 20;
        (c[1], c[2]) = (tints[0].1, tints[1].1);
        // The lists a state draws its models from, equal ones kept once.
        if s.model
            && let Some((multipart, lists)) = catalog.draw_lists(BlockStateId(id as u32))
        {
            let draws = lists.iter().any(|l| l.0 != 0);
            let single = !multipart && !draws;
            parts = parts.max(lists.len() as u32);
            let mut words =
                vec![(u32::from(!single) + u32::from(multipart)) | ((lists.len() as u32) << 8)];
            for (total, entries) in &lists {
                words.extend([*total as u32, entries.len() as u32]);
                words.extend(entries.iter().flat_map(|&(end, slot)| [end as u32, slot]));
            }
            c[3] = *known.entry(words).or_insert_with_key(|words| {
                let at = choices.len() as u32;
                choices.extend(words);
                at
            });
        }
        c[4] = block;
        c[5] = u32::from(connections) | u32::from(properties) << 8;
        if faces.iter().any(|&f| f >= 1024) {
            return Err("too many shapes of faces".into());
        }
        c[6] = faces[0] | faces[1] << 10 | faces[2] << 20;
        c[7] = faces[3] | faces[4] << 10 | faces[5] << 20;
        c[8] = (0..6).map(|d| u32::from(s.face[d]) << (2 * d)).sum();
        c[9] = s.fluid.own_height().to_bits();
        for d in 0..6 {
            c[10 + d] = s.cover[d].to_bits();
        }
        let (h, v) = s.offset.unwrap_or_default();
        (c[16], c[17]) = (h.to_bits(), v.to_bits());
    }
    let (mut models, mut faces) = (Vec::new(), Vec::new());
    let flags = catalog.cull_flags();
    for (slot, flag) in flags.iter().enumerate() {
        let model = catalog
            .model_by_slot(slot as u32)
            .ok_or("a model that isn't there")?;
        let bits = u32::from(flag.cull_mask())
            | u32::from(flag.has_uncullable()) << 6
            | u32::from(model.ambient_occlusion) << 7;
        models.extend([(faces.len() / FACE) as u32, model.faces.len() as u32, bits]);
        for f in &model.faces {
            faces.extend(face(f, &index)?);
        }
    }
    let (shapes, joins) = tables.visibility.export_joins();
    let mut join_bits = vec![0u32; joins.len().div_ceil(32)];
    for (i, _) in joins.iter().enumerate().filter(|j| *j.1) {
        join_bits[i / 32] |= 1 << (i % 32);
    }
    let mut colors = Vec::new();
    for (id, b) in biomes.list.iter().enumerate() {
        // Swamp grass is by position: the kind alone.
        let swamp = matches!(b.modifier, GrassModifier::Swamp);
        let grass = if swamp {
            0
        } else {
            biomes.grass(id as u16, 0.0, 0.0)
        };
        colors.extend([grass, b.foliage, b.dry_foliage, b.water].map(|c| c & 0xFF_FFFF));
        colors.push(u32::from(swamp));
    }
    let noise = biomes.info_noise().table();
    let mut math: Vec<u32> = noise.permutations().iter().map(|&p| p.into()).collect();
    let mut f64s = |values: &[f64]| {
        for v in values {
            let bits = v.to_bits();
            math.extend([bits as u32, (bits >> 32) as u32]);
        }
    };
    let root3 = 3.0_f64.sqrt();
    // From word 256: the offsets, the skew and the unskew.
    f64s(&noise.offsets()[..2]);
    f64s(&[0.5 * (root3 - 1.0), (3.0 - root3) / 6.0]);
    // From word 264: `Mth.atan2`'s tables (`fluid::atan2`).
    let asin: Vec<f64> = (0..257).map(|i| (f64::from(i) / 256.0).asin()).collect();
    f64s(&asin);
    f64s(&asin.iter().map(|a| a.cos()).collect::<Vec<_>>());
    // From word 1292: the sine table.
    math.extend(
        horizon_core::geometry::trig::sine_table()
            .iter()
            .map(|v| v.to_bits()),
    );
    let bits = |v: f32| v.to_bits();
    let cardinal = |f| lighting::cardinal(false, f).to_bits();
    let layer = |l: u16| u32::from(l) | index.get(&l).copied().unwrap_or(0) << 16;
    let directions = [D::Down, D::Up, D::North, D::South, D::West, D::East];
    let adjacency = lighting::adjacency_words();
    Ok(Export {
        buffers: vec![
            ("hot", hots),
            ("cold", cold),
            ("choices", choices),
            ("models", models),
            ("faces", faces),
            ("joins", join_bits),
            ("colors", colors),
            ("math", math),
        ],
        constants: vec![
            ("SHAPES", shapes as u32),
            ("PLAINS", biomes.id("minecraft:plains").into()),
            ("WATER_STILL", layer(tables.water_still)),
            ("WATER_FLOW", layer(tables.water_flow)),
            ("WATER_OVERLAY", layer(tables.water_overlay)),
            ("LAVA_STILL", layer(tables.lava_still)),
            ("LAVA_FLOW", layer(tables.lava_flow)),
            ("LAVA_TIER", hdr_tier("lava", 15).into()),
            ("MAX_PARTS", parts),
            ("WATER_STATE", water.ok_or("no water")?),
        ],
        lists: vec![
            ("shades", directions.map(cardinal).to_vec()),
            ("fluid_shades", fluid::quantized_shades().map(bits).to_vec()),
            ("corners", adjacency.iter().map(|row| row[0]).collect()),
            (
                "weights",
                adjacency
                    .iter()
                    .flat_map(|row| &row[1..])
                    .copied()
                    .collect(),
            ),
        ],
        animated,
    })
}
