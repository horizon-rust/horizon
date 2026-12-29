use crate::game::Game;
use horizon_client::chunk::Chunk;
use horizon_client::command::Context;
use horizon_core::{
    biome::BiomeZoom, bounding_box::BoundingBox, paletted::Kind, position::BlockPos,
};
use horizon_gameplay::commands::{fillbiome::FillbiomeHost, host::R};
use std::collections::BTreeSet;

/// Resolves the biome at `at` in a legacy quart section using `zoom`, the dimension's inclusive
/// height range `y_bounds`, and pre-edit loaded chunks. Reads the chosen cell at `q << 2` to match
/// `execute.rs`, `native_level_refs.rs`, and `world.rs`; falls back to `chunk`'s own quart cell
/// if the selected chunk is absent.
fn resolve_legacy_biome<'a>(
    zoom: BiomeZoom,
    y_bounds: (i32, i32),
    chunk: &Chunk,
    get_chunk: impl Fn((i32, i32)) -> Option<&'a Chunk>,
    at: [i32; 3],
) -> u16 {
    let pos = BlockPos::new(at[0], at[1], at[2]);
    let (min_y, max_y) = y_bounds;
    if BiomeZoom::stays_in_column(pos)
        && let Some(biome) = chunk.uniform_zoomed_biome_y(at[1], min_y, max_y)
    {
        return biome;
    }
    let [qx, qy, qz] = zoom.quart_at_block(pos);
    let qy = qy.clamp(min_y >> 2, max_y >> 2);
    let Some(neighbor) = get_chunk((qx >> 2, qz >> 2)) else {
        return chunk.biome(at[0], at[1], at[2]);
    };
    neighbor.biome(qx << 2, qy << 2, qz << 2)
}

/// Expands one legacy quart section of `chunk` into per-block resolved biomes against pre-edit
/// chunks before any block edit mutates the section or its neighbors.
fn expand_legacy_section<'a>(
    zoom: BiomeZoom,
    y_bounds: (i32, i32),
    chunk: &Chunk,
    get_chunk: &impl Fn((i32, i32)) -> Option<&'a Chunk>,
    section_idx: usize,
) -> Box<[u32; 4096]> {
    let base_x = chunk.x << 4;
    let base_y = chunk.min_y() + section_idx as i32 * 16;
    let base_z = chunk.z << 4;
    let mut values = Box::new([0u32; 4096]);
    for (i, slot) in values.iter_mut().enumerate() {
        let lx = (i & 15) as i32;
        let lz = ((i >> 4) & 15) as i32;
        let ly = (i >> 8) as i32;
        *slot = u32::from(resolve_legacy_biome(
            zoom,
            y_bounds,
            chunk,
            get_chunk,
            [base_x + lx, base_y + ly, base_z + lz],
        ));
    }
    values
}

struct ColumnPlan {
    key: (i32, i32),
    expansions: Vec<(i32, Box<[u32; 4096]>)>,
    edits: Vec<[i32; 3]>,
}

/// Plans legacy section expansions and per-block edits for all `columns` while every chunk is
/// still unmodified, so cross-section and cross-column edits never leak into neighbor expansions.
fn plan_fillbiome<'a>(
    zoom: BiomeZoom,
    y_bounds: (i32, i32),
    columns: &[(i32, i32)],
    get_chunk: &impl Fn((i32, i32)) -> Option<&'a Chunk>,
    region: BoundingBox,
    filter: Option<&dyn Fn(u16) -> bool>,
    target: u16,
) -> (i32, Vec<ColumnPlan>) {
    let (lo, hi) = (region.min, region.max);
    let mut total = 0i32;
    let mut plans = Vec::new();
    for &key in columns {
        let Some(chunk) = get_chunk(key) else {
            continue;
        };
        let (base_x, base_z) = (key.0 << 4, key.1 << 4);
        let min_x = lo[0].max(base_x);
        let max_x = hi[0].min(base_x + 15);
        let mut edits = Vec::new();
        let mut quart_sections = BTreeSet::new();
        for z in lo[2].max(base_z)..=hi[2].min(base_z + 15) {
            for y in lo[1]..=hi[1] {
                let is_block = chunk.block_biomes_at_y(y);
                for x in min_x..=max_x {
                    let current = if is_block {
                        chunk.biome(x, y, z)
                    } else {
                        resolve_legacy_biome(zoom, y_bounds, chunk, get_chunk, [x, y, z])
                    };
                    if current != target && filter.is_none_or(|matches| matches(current)) {
                        edits.push([x, y, z]);
                        if !is_block
                            && let Ok(section_idx) = usize::try_from((y - chunk.min_y()) >> 4)
                            && chunk
                                .sections
                                .get(section_idx)
                                .is_some_and(|s| s.biomes.strategy().kind != Kind::BlockBiomes)
                        {
                            quart_sections.insert(section_idx);
                        }
                    }
                }
            }
        }
        if edits.is_empty() {
            continue;
        }
        let expansions = quart_sections
            .into_iter()
            .map(|section_idx| {
                let section_y = chunk.min_y() + section_idx as i32 * 16;
                (
                    section_y,
                    expand_legacy_section(zoom, y_bounds, chunk, get_chunk, section_idx),
                )
            })
            .collect();
        total += edits.len() as i32;
        plans.push(ColumnPlan {
            key,
            expansions,
            edits,
        });
    }
    (total, plans)
}

impl FillbiomeHost for Game<'_> {
    fn block_pos_arg(&self, ctx: &Context, name: &str) -> R<[i32; 3]> {
        Game::block_pos_arg(self, ctx, name)
    }
    fn max_block_modifications(&mut self) -> i32 {
        let vanilla_limit = self
            .ui
            .rules
            .int_at(horizon_client::gamerules::vanilla::MAX_BLOCK_MODIFICATIONS);
        let mut limit_override = None;
        self.native_command_block_modification_limit(vanilla_limit, &mut limit_override);
        limit_override.unwrap_or(vanilla_limit).max(1)
    }
    fn biome_index(&self, name: &str) -> Option<usize> {
        world_biomes!(self).list.iter().position(|b| b.name == name)
    }
    fn column_loaded(&self, key: (i32, i32)) -> bool {
        self.world.chunks.contains_key(&key)
    }
    /// `FillBiomeCommand.makeResolver`: preserve the biome outside the box or filter.
    fn fill_biomes_in_columns(
        &mut self,
        columns: &[(i32, i32)],
        region: BoundingBox,
        filter: Option<&str>,
        target: u16,
    ) -> (i32, Vec<(i32, i32)>) {
        let (total, plans) = {
            let chunks = &self.world.chunks;
            let get_chunk = |key: (i32, i32)| chunks.get(&key).map(std::sync::Arc::as_ref);
            let biomes = world_biomes!(self);
            let filter = filter.map(|wanted| self.biome_filter(wanted));
            let match_id = filter
                .as_ref()
                .map(|matches| move |id: u16| matches(biomes.name(id)));
            let y_bounds = (self.world.shape.min_y, self.world.shape.max_y() - 1);
            plan_fillbiome(
                self.streaming.biome_zoom,
                y_bounds,
                columns,
                &get_chunk,
                region,
                match_id.as_ref().map(|f| f as &dyn Fn(u16) -> bool),
                target,
            )
        };
        let mut changed_columns = Vec::with_capacity(plans.len());
        for plan in plans {
            changed_columns.push(plan.key);
            self.world.chunks.mutate_chunk(plan.key, |chunk| {
                let chunk = std::sync::Arc::make_mut(chunk);
                for (section_y, values) in &plan.expansions {
                    chunk.set_section_block_biomes_if_quart(*section_y, values);
                }
                for &[x, y, z] in &plan.edits {
                    chunk.set_biome_block(x, y, z, target);
                }
            });
        }
        (total, changed_columns)
    }
    fn commit_biome_columns(
        &mut self,
        touched: &std::collections::HashSet<(i32, i32)>,
        columns: &[(i32, i32)],
    ) {
        Game::commit_biome_columns(self, touched, columns);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_client::chunk::ColumnLayout;
    use std::collections::HashMap;

    fn quart_chunk(cx: i32, cz: i32, biome: u16) -> Chunk {
        let mut chunk = Chunk::with_layout(cx, cz, ColumnLayout::new(0, 32).unwrap());
        for qy in 0..8 {
            for qz in 0..4 {
                for qx in 0..4 {
                    chunk.set_biome_cell(qx, qy, qz, biome);
                }
            }
        }
        chunk
    }

    fn block_chunk(cx: i32, cz: i32, biome: u16) -> Chunk {
        let mut chunk = quart_chunk(cx, cz, biome);
        let values = [u32::from(biome); 4096];
        for section_y in [0, 16] {
            chunk.set_section_block_biomes_if_quart(section_y, &values);
        }
        chunk
    }

    /// Independent copy of the live lookup (`execute.rs` / `native_level_refs.rs` / `world.rs`):
    /// block sections read directly; quart sections zoom and read the winning cell at `q << 2`.
    fn live_biome(chunks: &HashMap<(i32, i32), Chunk>, zoom: BiomeZoom, at: [i32; 3]) -> u16 {
        let chunk = &chunks[&(at[0] >> 4, at[2] >> 4)];
        if chunk.block_biomes_at_y(at[1]) {
            return chunk.biome(at[0], at[1], at[2]);
        }
        let [qx, qy, qz] = zoom.quart_at_block(BlockPos::new(at[0], at[1], at[2]));
        let qy = qy.clamp(0, (chunk.sections.len() as i32 * 16 - 1) >> 2);
        chunks.get(&(qx >> 2, qz >> 2)).map_or_else(
            || chunk.biome(at[0], at[1], at[2]),
            |neighbor| neighbor.biome(qx << 2, qy << 2, qz << 2),
        )
    }

    #[test]
    fn legacy_expansion_preserves_resolved_boundary_biomes_across_columns_and_sections() {
        let zoom = BiomeZoom::new(0x5eed_1234_i64);
        let plains = 1u16;
        let desert = 2u16;
        let forest = 3u16;
        let swamp = 4u16;
        let mut chunks = HashMap::new();
        chunks.insert((0, 0), quart_chunk(0, 0, plains));
        // Neighbor already uses block biomes, with `q << 2` corner (16, 12, 0) differing from its
        // center (18, 14, 2) so reading 4 * q + 2 would give the wrong biome.
        let mut east = block_chunk(1, 0, desert);
        east.set_biome_block(16, 12, 0, swamp);
        chunks.insert((1, 0), east);

        let pre_edit = chunks.clone();
        let get_pre = |key: (i32, i32)| pre_edit.get(&key);

        // Find a block in legacy column (0, 0) whose BiomeZoom selects cell (4, 3, 0) in (1, 0).
        let boundary = (14..=17)
            .flat_map(|y| (0..16).map(move |z| [15, y, z]))
            .find(|&at| zoom.quart_at_block(BlockPos::new(at[0], at[1], at[2])) == [4, 3, 0])
            .expect("expected a boundary block in (0, 0) zooming to cell (4, 3, 0)");
        assert_eq!(live_biome(&pre_edit, zoom, boundary), swamp);
        let edit_z = if boundary[2] == 0 { 1 } else { 0 };

        // Edit across both columns, both sections, and the `q << 2` corners (12,12,0)/(16,12,0),
        // leaving `boundary` outside the z range. Any mutation before expanding neighbors would
        // leak `forest` into the expanded section(s).
        let region = BoundingBox::from_corners([12, 12, edit_z], [16, 16, edit_z]);
        let columns = [(0, 0), (1, 0)];
        let (total, plans) = plan_fillbiome(
            zoom,
            (0, 31),
            &columns,
            &(|key| chunks.get(&key)),
            region,
            None,
            forest,
        );
        assert!(total > 0);

        for plan in plans {
            let chunk = chunks.get_mut(&plan.key).unwrap();
            for (section_y, values) in &plan.expansions {
                chunk.set_section_block_biomes_if_quart(*section_y, values);
            }
            for &[x, y, z] in &plan.edits {
                chunk.set_biome_block(x, y, z, forest);
            }
        }

        // Every untouched block in both columns and sections must match its live pre-edit biome.
        for &(cx, cz) in &columns {
            let chunk = &chunks[&(cx, cz)];
            assert!(chunk.block_biomes_at_y(0));
            assert!(chunk.block_biomes_at_y(16));
            for y in 0..32 {
                for z in 0..16 {
                    for x in (cx * 16)..(cx * 16 + 16) {
                        let expected = if region.is_inside([x, y, z]) {
                            forest
                        } else {
                            live_biome(&pre_edit, zoom, [x, y, z])
                        };
                        assert_eq!(chunk.biome(x, y, z), expected, "at ({x}, {y}, {z})");
                    }
                }
            }
        }
        assert_eq!(
            chunks[&(0, 0)].biome(boundary[0], boundary[1], boundary[2]),
            swamp
        );

        // Filling with the raw quart value (plains) must still recolor a block whose zoomed biome
        // is swamp, and leave the resolved change count accurate.
        let (recolored, _) = plan_fillbiome(
            zoom,
            (0, 31),
            &[(0, 0)],
            &get_pre,
            BoundingBox::from_corners(boundary, boundary),
            None,
            plains,
        );
        assert_eq!(recolored, 1);

        // When a neighbor column is unloaded, fall back to the block's own quart cell.
        let mut isolated = HashMap::new();
        isolated.insert((0, 0), quart_chunk(0, 0, plains));
        assert_eq!(
            resolve_legacy_biome(
                zoom,
                (0, 31),
                &isolated[&(0, 0)],
                |key| isolated.get(&key),
                boundary
            ),
            plains
        );

        // Padded storage (e.g. End/Nether) must clamp legacy zoom to dimension bounds, not storage
        // padding below min_y.
        let mut padded = Chunk::with_layout(0, 0, ColumnLayout::new(-16, 48).unwrap());
        for qy in 0..4 {
            for qz in 0..4 {
                for qx in 0..4 {
                    padded.set_biome_cell(qx, qy, qz, swamp);
                }
            }
        }
        for qy in 4..12 {
            for qz in 0..4 {
                for qx in 0..4 {
                    padded.set_biome_cell(qx, qy, qz, plains);
                }
            }
        }
        assert_eq!(zoom.quart_at_block(BlockPos::new(2, 0, 2))[1], -1);
        assert_eq!(
            resolve_legacy_biome(zoom, (0, 31), &padded, |_| Some(&padded), [2, 0, 2]),
            plains
        );
    }
}
