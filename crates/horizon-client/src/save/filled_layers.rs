//! Layers that Horizon builds of December 2026 filled with a biome of no meaning, in finished
//! chunks they upgraded from 26.3.
//!
//! A level's column can have more sections than the level, as in the Nether and the End. Those
//! builds took what was there, the biome table's first, for the cells below and above the level,
//! which decide some of the blocks in its two lowest and two highest layers.
use super::*;
use horizon_core::{biome::BiomeZoom, position::BlockPos};

/// How many layers at an end of a level take a biome from the cells past it.
pub(super) const FILLED_LAYERS: i32 = 2;

/// Gives the filled blocks of such a chunk the biome of the level's own cell beside them, where
/// vanilla takes it from. Both ends are done on their own, and only while every block there that
/// such a cell decides, and no other, has the filling: `/fillbiome`, which sets boxes of blocks,
/// leaves no such pattern, and a chunk it changed there stays as it is.
pub(super) fn restore(chunk: &mut Chunk, shape: LevelShape, seed: impl Fn() -> i64) {
    let (floor, top) = (shape.min_y, shape.min_y + shape.height - 1);
    let layout = chunk.layout();
    for (filled, edge, inward) in [
        (layout.min_y() < floor, floor, 1),
        (layout.max_y() > top + 1, top, -1),
    ] {
        let has_filling = |index: usize| chunk.sections[index].biomes.maybe_has(|id| id == 0);
        if !filled || !layout.section_index(edge).is_some_and(has_filling) {
            continue;
        }
        let zoom = BiomeZoom::new(seed());
        let [west, north] = [chunk.x, chunk.z].map(|at| at.wrapping_mul(16));
        let cell = |[x, y, z]: [i32; 3]| {
            zoom.quart_at_block(BlockPos::new(
                west.wrapping_add(x),
                y,
                north.wrapping_add(z),
            ))
        };
        let past = |[_, y, _]: [i32; 3]| !(floor >> 2..=top >> 2).contains(&y);
        let layers = |count| {
            (0..count).flat_map(move |layer| {
                (0..256).map(move |at| [at & 15, edge + inward * layer, at >> 4])
            })
        };
        if !layers(FILLED_LAYERS)
            .all(|at| (chunk.biome(at[0], at[1], at[2]) == 0) == past(cell(at)))
        {
            continue;
        }
        // The blocks of the level's outermost cells have their biomes. At the chunk's corners one
        // of those cells can be without any here.
        let mut cells = HashMap::new();
        for at in layers(FILLED_LAYERS + 4) {
            let [x, y, z] = cell(at);
            if y == edge >> 2 {
                (cells.entry((x, z))).or_insert(chunk.biome(at[0], at[1], at[2]));
            }
        }
        for at in layers(FILLED_LAYERS) {
            let [x, y, z] = cell(at);
            if past([x, y, z]) {
                let beside = || chunk.biome(at[0], edge + inward * FILLED_LAYERS, at[2]);
                let biome = cells.get(&(x, z)).copied().unwrap_or_else(beside);
                chunk.set_biome_block(at[0], at[1], at[2], biome);
            }
        }
    }
}
