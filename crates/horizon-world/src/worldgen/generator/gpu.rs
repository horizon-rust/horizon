//! Overworld terrain that a GPU makes (`horizon-gpu-terrain`): what a level's terrain is made of
//! ([`Parts`]), what the CPU finds out about a chunk before ([`Prepared`]), and the proto chunk
//! [`GeneratorWorker::generate_proto`] would have made, from what the GPU gave back ([`Tile`]).
use super::super::{
    aquifer::AquiferField, biome_chunk::bake_block_biomes, biome_temperature::TemperatureModifier,
    blending::HEIGHT_BLENDING_RANGE_CHUNKS, climate::ParameterPoint, router::RouterSamplers,
};
use super::*;
use crate::{chunk::BlockSection, heightmap::Heightmap};
use horizon_core::density::{Beardifier, StructureBounds, TerrainAdjustment};

const SECTIONS: usize = 24;
pub const MIN_Y: i32 = -64;
pub const HEIGHT: i32 = 384;
pub const SEA_LEVEL: i32 = 63;

/// A level's terrain as its generator has it: everything that decides what block goes where.
pub struct Parts<'a> {
    pub seed: i64,
    pub router: &'a RouterSamplers,
    aquifer: &'a [Arc<dyn DensitySampler>; 6],
    pub rule: &'a MaterialRule,
    /// The surface rules' noises by name.
    pub noises: &'a BTreeMap<String, Arc<dyn Noise>>,
    /// The badlands' terracotta, from the bottom up.
    pub bands: &'a [BlockStateId],
    /// The climate boxes in the order the CPU's search finds them, and their biomes.
    pub climate: Vec<(ParameterPoint, BiomeId)>,
    /// Every biome of the level has these.
    pub carvers: &'a [Arc<WorldCarver>],
    pub data: &'a GeneratorData,
}
/// What the terrain steps ask about a block.
#[derive(Clone, Copy)]
pub struct BlockFacts {
    /// Whether it counts for each of [`HeightmapType::ALL`].
    pub heightmaps: [bool; 6],
    pub uncarvable: bool,
    pub dirt: bool,
    pub fluid: bool,
}
impl<'a> Parts<'a> {
    pub fn aquifer(&self, field: AquiferField) -> &'a Arc<dyn DensitySampler> {
        &self.aquifer[field as usize]
    }
    pub fn block(&self, id: BlockStateId) -> BlockFacts {
        let state = self.data.states.get(id);
        let blocks = &self.data.carving_blocks;
        BlockFacts {
            heightmaps: HeightmapType::ALL.map(|kind| kind.is_opaque(state)),
            uncarvable: blocks.is_uncarvable(id).unwrap_or(true),
            dirt: blocks.is_dirt(id).unwrap_or(true),
            fluid: state.fluid,
        }
    }
    /// Whether icebergs melt a little in this frozen ocean, which has to be one whose temperature varies.
    pub fn melts(&self, biome: BiomeId) -> Option<bool> {
        let settings = self.data.temperatures.get(biome.0 as usize)?;
        (settings.modifier == TemperatureModifier::Frozen)
            .then_some(settings.base_temperature > 0.1)
    }
}

/// What shapes a chunk's density around structures, as the shaders read it: its 12-word head (the
/// first word is for the place of its records), and 8 words a piece or junction.
/// None if a mod's own kernel is among them.
fn beard_words(beard: &Beardifier) -> Option<(Vec<u32>, Vec<u32>)> {
    let (pieces, junctions, affected) = beard.parts()?;
    let box_words = |b: StructureBounds| {
        b.minimum()
            .into_iter()
            .chain(b.maximum())
            .map(|v| v as u32)
            .collect::<Vec<_>>()
    };
    let mut records = Vec::new();
    for piece in pieces {
        records.extend(box_words(piece.bounds));
        records.push(match piece.adjustment {
            TerrainAdjustment::None => 0,
            TerrainAdjustment::Bury => 1,
            TerrainAdjustment::BeardThin => 2,
            TerrainAdjustment::BeardBox => 3,
            TerrainAdjustment::Encapsulate => 4,
        });
        records.push(piece.ground_level_delta as u32);
    }
    for j in junctions {
        records.extend([j.source_x, j.source_ground_y, j.source_z].map(|v| v as u32));
        records.extend([0; 5]);
    }
    let mut head = vec![0, pieces.len() as u32, junctions.len() as u32, 0];
    match affected {
        Some(b) => {
            head[3] = 1;
            head.extend(box_words(b));
        }
        None => head.extend([0; 6]),
    }
    head.extend([0; 2]);
    Some((head, records))
}
/// What the CPU found out about a chunk before the GPU ran.
pub struct Prepared {
    references: Vec<Arc<super::super::structure::start::StructureStart>>,
    own_starts: Starts,
    /// [`beard_words`], or an empty head's.
    pub beard: (Vec<u32>, Vec<u32>),
}

/// What the GPU made of one tile of chunks (`pack.comp` of `horizon-gpu-terrain`).
pub struct Tile {
    pub corner: ChunkPos,
    pub size: [i32; 2],
    /// The blocks its palettes number.
    pub palette: Arc<[BlockStateId]>,
    /// Two words a chunk; the second is not 0 where the CPU has to make it.
    pub info: Vec<u32>,
    pub sections: Vec<u32>,
    pub heights: Vec<u32>,
    /// A byte a quart, bottom up, of each quart column of the tile and one around it.
    pub biomes: Vec<u32>,
    pub packed: Vec<u32>,
}
struct Section {
    blocks: BlockSection<'static>,
    non_air: u16,
    updates: Vec<u16>,
}
/// A section's palette indices of 1, 2 or 4 bits as the 4 bits a block section has, and in `counts` how
/// often each comes.
fn nibbles(data: &[u32], width: usize, counts: &mut [u16]) -> Vec<u64> {
    let spread = |mut x: u64, steps: &[(u32, u64)]| {
        for (shift, mask) in steps {
            x = (x | x << shift) & mask;
        }
        x
    };
    let words: Vec<u64> = match width {
        1 => (data.iter().flat_map(|word| [word & 0xffff, word >> 16]))
            .map(|half| {
                let steps = [
                    (24, 0x0000_00ff_0000_00ff),
                    (12, 0x000f_000f_000f_000f),
                    (6, 0x0303_0303_0303_0303),
                    (3, 0x1111_1111_1111_1111),
                ];
                spread(half.into(), &steps)
            })
            .collect(),
        2 => (data.iter())
            .map(|&word| {
                let steps = [
                    (16, 0x0000_ffff_0000_ffff),
                    (8, 0x00ff_00ff_00ff_00ff),
                    (4, 0x0f0f_0f0f_0f0f_0f0f),
                    (2, 0x3333_3333_3333_3333),
                ];
                spread(word.into(), &steps)
            })
            .collect(),
        _ => (data.as_chunks::<2>().0.iter())
            .map(|pair| u64::from(pair[0]) | u64::from(pair[1]) << 32)
            .collect(),
    };
    let mut pairs = [0u16; 256];
    for byte in words.iter().flat_map(|word| word.to_le_bytes()) {
        pairs[usize::from(byte)] += 1;
    }
    for (pair, count) in pairs.iter().enumerate().filter(|(_, count)| **count != 0) {
        counts[pair & 15] += count;
        counts[pair >> 4] += count;
    }
    words
}
impl Tile {
    /// The place of a chunk of this tile, unless the GPU left it to the CPU.
    pub fn index(&self, pos: ChunkPos) -> Option<usize> {
        let [x, z] = [pos.x - self.corner.x, pos.z - self.corner.z];
        let index = (x * self.size[1] + z) as usize;
        ((0..self.size[0]).contains(&x)
            && (0..self.size[1]).contains(&z)
            && self.info[index * 2 + 1] == 0)
            .then_some(index)
    }
    fn section(
        &self,
        registry: &'static BlockRegistry,
        chunk: usize,
        section: usize,
    ) -> Result<Section, GeneratorError> {
        let at = (chunk * SECTIONS + section) * 3;
        let [low, high, start] = [0, 1, 2].map(|i| self.sections[at + i]);
        let mut held = u64::from(low) | u64::from(high & 255) << 32;
        let air = held & 1 != 0;
        let mut palette = Vec::with_capacity(held.count_ones() as usize);
        while held != 0 {
            palette.push(self.palette[held.trailing_zeros() as usize]);
            held &= held - 1;
        }
        let mut at = start as usize;
        let width = match palette.len() {
            0 | 1 => 0,
            2 => 1,
            3 | 4 => 2,
            5..=16 => 4,
            _ => 8,
        };
        let mut counts = vec![0u16; palette.len()];
        let blocks = if width == 0 {
            counts[0] = 4096;
            BlockSection::uniform(palette[0], registry)
        } else {
            let data = &self.packed[at..at + 128 * width];
            at += 128 * width;
            let bits = (usize::BITS - (palette.len() - 1).leading_zeros()).max(4);
            let words = if width <= 4 {
                nibbles(data, width, &mut counts)
            } else {
                let per = 64 / bits as usize;
                let mut words = vec![0u64; 4096usize.div_ceil(per)];
                let mut indices = data.iter().flat_map(|word| word.to_le_bytes());
                for word in &mut words {
                    for (k, index) in indices.by_ref().take(per).enumerate() {
                        *word |= u64::from(index) << (k as u32 * bits);
                        counts[usize::from(index)] += 1;
                    }
                }
                words
            };
            BlockSection::from_packed(palette, counts.clone(), bits as u8, words, registry)
        }
        .map_err(stage("gpu"))?;
        let mut updates = Vec::new();
        if high >> 17 & 1 != 0 {
            for column in 0..256u16 {
                let mut bits =
                    (self.packed[at + usize::from(column) / 2] >> (column % 2 * 16)) as u16;
                while bits != 0 {
                    let y = 15 - bits.leading_zeros() as u16;
                    updates.push(column >> 4 | y << 4 | (column & 15) << 8);
                    bits &= !(1 << y);
                }
            }
        }
        Ok(Section {
            blocks,
            non_air: 4096 - if air { counts[0] } else { 0 },
            updates,
        })
    }
    /// The biome at an absolute quart of this tile or the ring of one quart around it.
    fn biome(&self, quart: [i32; 3]) -> BiomeId {
        let x = quart[0] - self.corner.x * 4 + 1;
        let z = quart[2] - self.corner.z * 4 + 1;
        let y = (quart[1] - (MIN_Y >> 2)).clamp(0, HEIGHT / 4 - 1) as usize;
        let column = (x * (4 * self.size[1] + 2) + z) as usize;
        BiomeId(self.biomes[column * SECTIONS + y / 4] >> (y % 4 * 8) & 255)
    }
}

impl<R: RandomSource + 'static> Pipeline<R>
where
    R::Positional: Clone + Send + Sync,
{
    /// The level's terrain, or why only the CPU can make it.
    pub(super) fn gpu_level(&self) -> Result<Parts<'_>, String> {
        let settings = &self.settings;
        let block = |name| self.data.registry.default_state(name);
        let why = if self.flat.is_some() || self.mod_terrain.is_some() {
            "its terrain is not noise"
        } else if self.coordinate_map.is_some() {
            "a mod maps its coordinates"
        } else if (self.dimension.as_deref()).is_some_and(|d| d != "minecraft:overworld")
            || settings.legacy
            || [settings.noise_min_y, settings.level_min_y] != [MIN_Y; 2]
            || [settings.noise_height, settings.level_height] != [HEIGHT; 2]
            || settings.sea_level != SEA_LEVEL
            || block("minecraft:stone") != Some(settings.default_block)
            || block("minecraft:water") != Some(settings.default_fluid)
        {
            "it is not the Overworld"
        } else {
            ""
        };
        if !why.is_empty() {
            return Err(why.into());
        }
        let aquifer = self.aquifer.as_ref().ok_or("it has no aquifers")?;
        let ResolvedBiomeSource::MultiNoise(source) = &self.source else {
            return Err("its biomes are not vanilla's noise".into());
        };
        let entries = source.parameters().entries();
        let climate = (source.parameters().leaf_order().into_iter())
            .map(|leaf| {
                let (point, biome) = &entries[leaf];
                let id = self.data.biome_id(biome).ok_or("an unknown biome")?;
                Ok((*point, id))
            })
            .collect::<Result<Vec<_>, &str>>()?;
        let carvers = |id: BiomeId| &self.data.biome_carvers[id.0 as usize][..];
        let first = carvers(climate.first().ok_or("no biomes")?.1);
        let same = |other: &[Arc<WorldCarver>]| {
            other.len() == first.len() && other.iter().zip(first).all(|(a, b)| Arc::ptr_eq(a, b))
        };
        if !climate.iter().all(|(_, id)| same(carvers(*id))) {
            return Err("its biomes have different caves".into());
        }
        Ok(Parts {
            seed: self.seed,
            router: &self.router,
            aquifer,
            rule: &self.rule,
            noises: &self.noises,
            bands: self.surface.bands().states(),
            climate,
            carvers: first,
            data: &self.data,
        })
    }
    pub(super) fn gpu_prepare_chunk(
        &self,
        worker: &mut WorkerState,
        pos: ChunkPos,
    ) -> Option<Prepared> {
        // An older version's chunks: those near them blend, and so do the biomes one chunk further.
        let old = self
            .old_world
            .get()
            .is_some_and(|world| world.is_old_chunk_around(pos, HEIGHT_BLENDING_RANGE_CHUNKS + 1));
        if worker.alias.is_some() || old {
            return None;
        }
        let (mut references, mut own_starts) = (Vec::new(), Starts::default());
        let mut beard = (vec![0; 12], Vec::new());
        if let Some(structures) = &self.structures {
            let mut queries = StructureQueries {
                pipeline: self,
                worker,
                valid: BTreeSet::new(),
            };
            references = structures.references(&mut queries, pos);
            own_starts = structures.starts_at(&mut queries, pos);
            if let Some(shape) = structures.beardifier(&references, &[], pos) {
                beard = beard_words(&shape)?;
            }
        }
        Some(Prepared {
            references,
            own_starts,
            beard,
        })
    }
    pub(super) fn gpu_proto_chunk(
        &self,
        tile: &Tile,
        pos: ChunkPos,
        prepared: Prepared,
    ) -> Result<ProtoChunk, GeneratorError> {
        let index = tile
            .index(pos)
            .ok_or_else(|| stage("gpu")("not in the tile"))?;
        let data = &self.data;
        let mut biomes =
            BiomeChunk::new(pos, MIN_Y, HEIGHT, BiomeId(0)).map_err(stage("biomes"))?;
        let quart = [pos.x * 4, MIN_Y >> 2, pos.z * 4];
        for section in 0..SECTIONS {
            let values = std::array::from_fn(|i| {
                let i = i as i32;
                tile.biome([
                    quart[0] + (i & 3),
                    quart[1] + section as i32 * 4 + (i >> 4),
                    quart[2] + (i >> 2 & 3),
                ])
            });
            biomes.set_section(section, values);
        }
        let biomes = Arc::new(biomes);
        self.biome_cache.insert((pos.x, pos.z), biomes.clone());
        let baked_biomes = bake_block_biomes(pos, MIN_Y, HEIGHT, obfuscate_seed(self.seed), |q| {
            tile.biome(q)
        })
        .map_err(stage("biomes"))?;

        let mut sections = Vec::with_capacity(SECTIONS);
        let mut non_air = Vec::with_capacity(SECTIONS);
        let mut updates = Vec::with_capacity(SECTIONS);
        for section in 0..SECTIONS {
            let made = tile.section(data.registry, index, section)?;
            sections.push(made.blocks);
            non_air.push(made.non_air);
            updates.push(made.updates);
        }
        let columns = &tile.heights[index * 256..][..256];
        // The three maps differ in what they count: anything, what blocks motion, and that or fluid.
        let mut heightmaps: [Option<Heightmap>; 6] = Default::default();
        for kind in HeightmapType::ALL {
            let map = match kind {
                HeightmapType::WorldSurfaceWg | HeightmapType::WorldSurface => 0,
                HeightmapType::OceanFloorWg | HeightmapType::OceanFloor => 1,
                HeightmapType::MotionBlocking | HeightmapType::MotionBlockingNoLeaves => 2,
            };
            // The shaders go by X, then Z; a heightmap by Z, then X.
            let heights: [u32; 256] =
                std::array::from_fn(|i| columns[(i & 15) * 16 + (i >> 4)] >> (map * 10) & 1023);
            heightmaps[kind as usize] = Some(
                Heightmap::from_heights(kind, MIN_Y, HEIGHT, &heights)
                    .map_err(stage("heightmaps"))?,
            );
        }
        let mut terrain = TerrainChunk::new(pos, MIN_Y, HEIGHT, data.registry, data.states.clone())
            .map_err(stage("noise"))?;
        terrain.fill_with(sections, non_air, heightmaps, updates);
        terrain.set_generation_stage(PreLightChunkStage::Terrain);
        Ok(ProtoChunk {
            terrain,
            biomes,
            baked_biomes: Arc::new(baked_biomes),
            data: data.clone(),
            decorated: false,
            block_entities: Vec::new(),
            structure_starts: prepared.references,
            own_starts: prepared.own_starts,
            across_references: Vec::new(),
            entities: Vec::new(),
            saved_root: Default::default(),
            full: false,
        })
    }
}
impl OverworldGenerator {
    /// What this level's terrain is made of, or why only the CPU can make it.
    pub fn gpu_parts(&self) -> Result<Parts<'_>, String> {
        self.pipeline.gpu_parts()
    }
}
impl GeneratorWorker {
    /// The structures that shape the chunk at `pos`, for a tile's inputs. None if only the CPU can
    /// make its terrain.
    pub fn gpu_prepare(&mut self, pos: ChunkPos) -> Option<Prepared> {
        self.pipeline.gpu_prepare(&mut self.state, pos)
    }
    /// [`Self::generate_proto`] from what the GPU made of it.
    pub fn gpu_proto(
        &mut self,
        tile: &Tile,
        pos: ChunkPos,
        prepared: Prepared,
    ) -> Result<ProtoChunk, GeneratorError> {
        self.state.timings.chunks += 1;
        self.pipeline.gpu_proto(tile, pos, prepared)
    }
}
impl ProtoChunk {
    /// What of this new chunk's terrain, biomes or structures is not the same in `other`.
    pub fn first_difference(&self, other: &Self) -> Option<String> {
        let pos = self.position();
        if other.position() != pos {
            return Some("position".into());
        }
        for (x, z) in (0..16).flat_map(|x| (0..16).map(move |z| (pos.x * 16 + x, pos.z * 16 + z))) {
            for y in MIN_Y..MIN_Y + HEIGHT {
                if self.block(x, y, z) != other.block(x, y, z) {
                    return Some(format!("block at {x} {y} {z}"));
                }
            }
        }
        for kind in HeightmapType::ALL {
            if self.terrain.heightmap(kind) != other.terrain.heightmap(kind) {
                return Some(format!("{kind:?}"));
            }
        }
        if self.terrain.postprocessing() != other.terrain.postprocessing() {
            return Some("fluid updates".into());
        }
        if self.terrain.generation_stage() != other.terrain.generation_stage() {
            return Some("stage".into());
        }
        if format!("{:?}", self.biomes) != format!("{:?}", other.biomes) {
            return Some("biomes".into());
        }
        if format!("{:?}", self.baked_biomes) != format!("{:?}", other.baked_biomes) {
            return Some("block biomes".into());
        }
        let same = |a: &[Arc<_>], b: &[Arc<_>]| {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| Arc::ptr_eq(a, b))
        };
        if !same(&self.structure_starts, &other.structure_starts)
            || !same(&self.own_starts, &other.own_starts)
        {
            return Some("structures".into());
        }
        None
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn narrow_indices_become_nibbles() {
        for width in [1, 2, 4] {
            let index = |i: usize| (i * i / 7 + i / 300) as u32 & ((1 << width) - 1);
            let mut data = vec![0u32; 128 * width];
            for i in 0..4096 {
                data[i * width / 32] |= index(i) << (i * width % 32);
            }
            let mut counts = vec![0u16; 1 << width];
            let words = super::nibbles(&data, width, &mut counts);
            for i in 0..4096 {
                assert_eq!(words[i / 16] >> (i % 16 * 4) & 15, u64::from(index(i)));
            }
            for (value, count) in counts.iter().enumerate() {
                let held = (0..4096).filter(|&i| index(i) == value as u32).count();
                assert_eq!(usize::from(*count), held);
            }
        }
    }
}
