//! A level's numbers as the shaders read them: the blocks, the `world` buffer and the climate boxes.
use crate::{Error, rules::CONTEXT};
use horizon_core::{
    biome::obfuscate_seed,
    position::ChunkPos,
    random::{PositionalRandom, RandomSource, XoroshiroRandom},
};
use horizon_world::{
    registry::BlockStateId,
    worldgen::{
        carver::WorldCarver,
        generator::gpu::{MIN_Y, Parts},
        height_provider::HeightProvider,
        value_provider::{FloatProvider, IntProvider},
    },
};
use std::sync::Arc;

/// The blocks the shaders know by their number (`names.glsl`).
const FIRST_BLOCKS: [&str; 6] = [
    "minecraft:air",
    "minecraft:water",
    "minecraft:lava",
    "minecraft:stone",
    "minecraft:packed_ice",
    "minecraft:snow_block",
];
/// How many blocks `pack.comp` can tell apart.
const MOST_BLOCKS: usize = 40;

/// The blocks of a level's terrain by the numbers the shaders give them.
pub struct Palette(Vec<BlockStateId>);
impl Palette {
    pub fn new(parts: &Parts<'_>) -> Result<Self, Error> {
        let registry = parts.data.registry();
        let states = FIRST_BLOCKS.map(|name| registry.default_state(name));
        let states: Option<Vec<_>> = states.into_iter().collect();
        Ok(Self(states.ok_or("a block is missing")?))
    }
    /// The block's number, a new one if it has none.
    pub fn number(&mut self, block: BlockStateId) -> u32 {
        let known = self.0.iter().position(|b| *b == block);
        known.unwrap_or_else(|| {
            self.0.push(block);
            self.0.len() - 1
        }) as u32
    }
    pub fn blocks(&self) -> Arc<[BlockStateId]> {
        self.0.as_slice().into()
    }
}

/// The `world` buffer, but for the tile's place in it (`common.glsl`).
pub struct World {
    words: Vec<u32>,
}
/// Where the buffer has the tile's first chunk: after five random pairs and two seeds.
const PLACE: usize = 24;
impl World {
    pub fn new(parts: &Parts<'_>, palette: &mut Palette, size: [i32; 2]) -> Result<Self, Error> {
        let bands: Vec<u32> = parts.bands.iter().map(|b| palette.number(*b)).collect();
        if bands.len() != 192 || palette.0.len() > MOST_BLOCKS {
            return Err("the surface has too many blocks".into());
        }
        let root = XoroshiroRandom::new(parts.seed).fork_positional();
        let named = |name| root.from_hash_of(name).fork_positional().halves();
        let randoms = [
            root.halves(),
            named("minecraft:aquifer"),
            named("minecraft:ore"),
            named("minecraft:bedrock_floor"),
            named("minecraft:deepslate"),
        ];
        let longs = (randoms.into_iter().flat_map(|(low, high)| [low, high]))
            .chain([obfuscate_seed(parts.seed) as u64, parts.seed as u64]);
        let mut words: Vec<u32> = longs.flat_map(|v| [v as u32, (v >> 32) as u32]).collect();
        words.extend([0, 0, size[0] as u32, size[1] as u32]);
        words.extend(bands);
        words.extend(carvers(parts.carvers)?);
        for block in palette.0.iter() {
            let facts = parts.block(*block);
            let maps = facts.heightmaps;
            if (0..3).any(|k| maps[2 * k] != maps[2 * k + 1]) {
                return Err("a block's heightmaps differ in pairs".into());
            }
            let bits = (maps.into_iter()).chain([facts.uncarvable, facts.dirt, facts.fluid]);
            words.push(bits.enumerate().map(|(i, on)| u32::from(on) << i).sum());
        }
        words.resize(words.len() + 64 - palette.0.len(), 0);
        Ok(Self { words })
    }
    /// The buffers `world` and `origins` of the tile whose first chunk is at `corner`.
    pub fn place(&self, corner: ChunkPos) -> [Vec<u32>; 2] {
        let place = [corner.x, corner.z].map(|v| v as u32);
        let mut world = self.words.clone();
        world[PLACE..PLACE + 2].copy_from_slice(&place);
        let origin = [corner.x * 16, MIN_Y, corner.z * 16, 0].map(|v| v as u32);
        [world, origin.to_vec()]
    }
    /// How many bytes `world` has.
    pub fn size(&self) -> u64 {
        self.words.len() as u64 * 4
    }
}

/// `carver_numbers` (`carve.glsl`): two caves, 16 words each, and a canyon, each with its chance first.
fn carvers(carvers: &[Arc<WorldCarver>]) -> Result<[u32; 48], Error> {
    let other = || Error::from("the level's caves are not the Overworld's");
    let range = |provider: &FloatProvider| match *provider {
        FloatProvider::Uniform { min, max } => Ok([min, max]),
        _ => Err(other()),
    };
    let spread = |provider: &FloatProvider| match *provider {
        FloatProvider::Trapezoid { min, max, plateau } => Ok([min, max, plateau]),
        _ => Err(other()),
    };
    let heights = |provider: &HeightProvider| match *provider {
        HeightProvider::Uniform { min, max } => {
            Ok([min, max].map(|anchor| anchor.resolve(CONTEXT) as u32))
        }
        _ => Err(other()),
    };
    let mut out = Vec::new();
    let [first, second, third] = carvers else {
        return Err(other());
    };
    for carver in [first, second] {
        let WorldCarver::Cave(cave) = &**carver else {
            return Err(other());
        };
        let IntProvider::VeryBiasedToBottom { min, max } = cave.count else {
            return Err(other());
        };
        let plain =
            matches!(cave.start_vertical_radius_multiplier, FloatProvider::Constant(v) if v == 1.0);
        if !cave.weird_thickness_bias || !plain {
            return Err(other());
        }
        out.extend([cave.probability.to_bits(), min as u32, max as u32]);
        out.extend(heights(&cave.y)?);
        for provider in [
            &cave.horizontal_radius_multiplier,
            &cave.vertical_radius_multiplier,
            &cave.floor_level,
            &cave.room_vertical_radius_multiplier,
        ] {
            out.extend(range(provider)?.map(f32::to_bits));
        }
        out.extend(spread(&cave.thickness)?.map(f32::to_bits));
    }
    let WorldCarver::Canyon(canyon) = &**third else {
        return Err(other());
    };
    let shape = &canyon.shape;
    let FloatProvider::Constant(y_scale) = shape.y_scale else {
        return Err(other());
    };
    out.push(canyon.probability.to_bits());
    out.extend(heights(&canyon.y)?);
    out.extend(range(&canyon.vertical_rotation)?.map(f32::to_bits));
    out.push(y_scale.to_bits());
    out.extend(spread(&shape.thickness)?.map(f32::to_bits));
    out.extend(range(&shape.distance_factor)?.map(f32::to_bits));
    out.push(shape.width_smoothness as u32);
    out.extend(range(&shape.horizontal_radius_factor)?.map(f32::to_bits));
    out.extend(
        [
            shape.vertical_radius_default_factor,
            shape.vertical_radius_center_factor,
        ]
        .map(f32::to_bits),
    );
    out.try_into().map_err(|_| other())
}

/// The climate boxes by depth interval, and in the order of the CPU's tree in each.
pub struct Climate {
    /// 24 bytes a box (`Leaf`).
    pub leaves: Vec<u8>,
    /// The depth intervals.
    pub depths: Vec<[i32; 2]>,
    /// The first box of each interval, and how many there are.
    pub starts: Vec<u32>,
}
impl Climate {
    pub fn new(parts: &Parts<'_>) -> Result<Self, Error> {
        let mut boxes = Vec::new();
        for (point, biome) in &parts.climate {
            if point.offset != 0 {
                return Err("a biome with a climate offset".into());
            }
            // `Parameter::distance`: a value at the maximum is one away, as if the maximum were one less.
            let mut box_ = [[0; 2]; 6];
            for (to, from) in box_.iter_mut().zip(point.coordinates) {
                *to = [i16::try_from(from.min)?, i16::try_from(from.max - 1)?];
            }
            boxes.push((box_, u8::try_from(biome.0)?));
        }
        let mut depths: Vec<[i16; 2]> = boxes.iter().map(|(b, _)| b[4]).collect();
        depths.sort_unstable();
        depths.dedup();
        let (mut leaves, mut starts) = (Vec::new(), vec![0]);
        for depth in &depths {
            for (order, (b, biome)) in boxes.iter().enumerate() {
                if b[4] == *depth {
                    let sides = [b[0], b[1], b[2], b[3], b[5]];
                    leaves.extend(sides.as_flattened().iter().flat_map(|v| v.to_le_bytes()));
                    leaves.extend(u16::try_from(order)?.to_le_bytes());
                    leaves.extend(u16::from(*biome).to_le_bytes());
                }
            }
            starts.push(leaves.len() as u32 / 24);
        }
        let depths = depths.into_iter().map(|d| d.map(i32::from)).collect();
        Ok(Self {
            leaves,
            depths,
            starts,
        })
    }
}
