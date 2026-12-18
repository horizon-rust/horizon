//! The colour of block light for Horizon's shader packs (`[[lights]]`, docs/api/shaders.md):
//! a grid of cells around the camera, each holding the colour of the light sources that
//! reach it, averaged by how near each is, which the material stage reads through the
//! prelude's `block_light_color`. Block light keeps its own brightness (the light engine's,
//! which walls stop): the grid only tints it, so it needs no occlusion of its own.
//!
//! The grid is rebuilt on the CPU when the camera moves on to another 16-block step or the
//! light sources change, from the sources the section meshes list (`SectionMesh::lights`).

use crate::{chunk::ColumnLayout, chunk_map::ChunkMap, fast_hash::FxHashMap, light::LightTables};
use glam::{DVec3, Vec3};

use super::SectionKey;

pub type DynamicRevision = (u64, u64, u64, u64, u64);

/// Cells along each side of the grid.
pub const SIZE: u32 = 64;
/// The side of a cell, in blocks: the grid spans 128 blocks.
pub const CELL: f32 = 2.0;
/// The grid moves in steps of this many blocks.
const STEP: i32 = 16;
/// The most sources one rebuild splats, the nearest first (a lava lake lists thousands).
const MAX_SOURCES: usize = 2048;
/// `[[lights]]` colours go up to 4; the cells keep them over 4 in 8 bits.
const COLOR_RANGE: f32 = 4.0;
/// Propagation includes enough block margin to let a source just outside the texture reach it.
const PROP_MARGIN: i32 = 15;
const PROP_SIZE: usize = SIZE as usize * CELL as usize + PROP_MARGIN as usize * 2;

/// The light-giving blocks each section mesh lists (`SectionMesh::lights`), `(block, state)`,
/// by section: shared, so the ray light sources' worker reads them without a copy.
pub type SectionLights = FxHashMap<SectionKey, std::sync::Arc<[([i32; 3], u32)]>>;

/// The light a block state gives off: its `[[lights]]` colour and its level, 1 to 15.
pub type LightTable = FxHashMap<u32, ([f32; 3], u8)>;

pub struct BlockLight {
    texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    /// `block_light_grid`: the grid's corner, camera-relative, and the side of a cell.
    pub grid: wgpu::Buffer,
    table: LightTable,
    /// The world corner and the sources' revision the texture was last built for.
    built: Option<([i32; 3], u64)>,
    /// Whether any stage reads `block_light_colors` or `block_light_grid` (`NativePack::new`).
    /// A pack that never reads them keeps the blank texture and grid untouched.
    used: bool,
}

impl BlockLight {
    pub fn new(device: &wgpu::Device, table: LightTable) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Native shader pack block light colours"),
            size: wgpu::Extent3d {
                width: SIZE,
                height: SIZE,
                depth_or_array_layers: SIZE,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let grid = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Native shader pack block light grid"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            view: texture.create_view(&Default::default()),
            texture,
            grid,
            table,
            built: None,
            used: true,
        }
    }

    /// Sets whether any stage reads the block light grid (`NativePack::new`): when none does,
    /// [`Self::update`] skips both the CPU rebuild and the uploads.
    pub fn set_used(&mut self, used: bool) {
        self.used = used;
    }

    /// Places the grid around `camera`, rebuilding it when it moved or `revision` (of
    /// `sections`' sources) changed.
    pub fn update(
        &mut self,
        queue: &wgpu::Queue,
        camera: DVec3,
        sections: &SectionLights,
        revision: u64,
    ) {
        if !self.used {
            return;
        }
        let half = (SIZE as f32 * CELL / 2.0) as f64;
        let origin = ((camera - half) / f64::from(STEP))
            .floor()
            .as_ivec3()
            .to_array()
            .map(|v| v * STEP);
        let corner = (glam::IVec3::from(origin).as_dvec3() - camera).as_vec3();
        queue.write_buffer(
            &self.grid,
            0,
            bytemuck::cast_slice(&[corner.x, corner.y, corner.z, CELL]),
        );
        if self.built == Some((origin, revision)) {
            return;
        }
        self.built = Some((origin, revision));
        let cells = build(&self.table, origin, camera, sections);
        queue.write_texture(
            self.texture.as_image_copy(),
            &cells,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(SIZE * 4),
                rows_per_image: Some(SIZE),
            },
            self.texture.size(),
        );
    }
}

/// The cells of the grid with its corner at `origin`: RGBA8, x fastest, then y, then z.
fn build(table: &LightTable, origin: [i32; 3], camera: DVec3, sections: &SectionLights) -> Vec<u8> {
    let n = SIZE as usize;
    let mut cells = vec![0u8; n * n * n * 4];
    if table.is_empty() {
        return cells;
    }
    let span = SIZE as i32 * CELL as i32;
    // Sections the grid or the light reaching into it (15 blocks) touches.
    let lo = origin.map(|v| (v - 15).div_euclid(16));
    let hi = origin.map(|v| (v + span + 15).div_euclid(16));
    let mut sources: Vec<(Vec3, [f32; 3], f32, f64)> = Vec::new();
    for (key, lights) in sections {
        let key = [key.0, key.1 + crate::chunk::MIN_Y.div_euclid(16), key.2];
        if (0..3).any(|i| key[i] < lo[i] || key[i] > hi[i]) {
            continue;
        }
        for &(pos, state) in lights.iter() {
            let Some(&(color, level)) = table.get(&state) else {
                continue;
            };
            let center = glam::IVec3::from(pos).as_dvec3() + 0.5;
            let local = (center - glam::IVec3::from(origin).as_dvec3()).as_vec3();
            sources.push((
                local,
                color,
                f32::from(level),
                center.distance_squared(camera),
            ));
        }
    }
    if sources.len() > MAX_SOURCES {
        sources.select_nth_unstable_by(MAX_SOURCES, |a, b| a.3.total_cmp(&b.3));
        sources.truncate(MAX_SOURCES);
    }
    let mut sum = vec![[0.0f32; 4]; n * n * n];
    for (at, color, reach, _) in sources {
        let first = ((at - reach) / CELL).floor().max(Vec3::ZERO).as_ivec3();
        let last = ((at + reach) / CELL)
            .ceil()
            .min(Vec3::splat(SIZE as f32 - 1.0))
            .as_ivec3();
        for z in first.z..=last.z {
            for y in first.y..=last.y {
                for x in first.x..=last.x {
                    let cell = (Vec3::new(x as f32, y as f32, z as f32) + 0.5) * CELL;
                    let d = cell.distance(at);
                    if d >= reach {
                        continue;
                    }
                    // As block light falls off: strongest at the source, gone at its level.
                    let w = (1.0 - d / reach).powi(2);
                    let s = &mut sum[x as usize + n * (y as usize + n * z as usize)];
                    s[0] += color[0] * w;
                    s[1] += color[1] * w;
                    s[2] += color[2] * w;
                    s[3] += w;
                }
            }
        }
    }
    for (cell, s) in cells.as_chunks_mut::<4>().0.iter_mut().zip(&sum) {
        if s[3] <= 0.0 {
            continue;
        }
        let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        for i in 0..3 {
            cell[i] = byte(s[i] / s[3] / COLOR_RANGE);
        }
        cell[3] = byte(s[3]);
    }
    cells
}

/// Read-only resident data used to propagate Horizon Extras' dynamic lights.
///
/// The renderer borrows this view for one frame; it does not retain the world or the light tables.
pub struct DynamicLightWorld<'a> {
    pub chunks: &'a ChunkMap,
    pub layout: ColumnLayout,
    pub tables: &'a LightTables,
    /// Block writes, membership changes, and chunk mutations since the last frame.
    pub revision: DynamicRevision,
}

/// Horizon Extras' dynamic lights for a `[frame] dynamic_lights = true` pack: a grid like
/// [`BlockLight`]'s around the camera, from the sources the game selected this frame (a torch
/// held or dropped, an entity on fire) rather than the sections' light-giving blocks. Each source
/// takes its `[[lights]]` colour from its item id, propagates one level per block with the resident
/// light engine's dampening and face-occlusion rules, and the grid carries the reached level and
/// the colour of whatever reaches each cell.
pub struct DynamicLight {
    texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    /// `dynamic_light_grid`: the grid's corner, camera-relative, and the side of a cell.
    pub grid: wgpu::Buffer,
    /// The `[[lights]]` the sources' item ids take their colours from.
    lights: Vec<horizon_shader_api::manifest::LightColor>,
    /// What the texture was last built for: world corner, world revision, sources and item ids.
    built: Option<([i32; 3], DynamicRevision, Vec<([f32; 4], Option<String>)>)>,
    /// Reused so a rebuild does not allocate: propagation levels, visited cells, colour sums,
    /// strongest levels and final cells.
    levels: Vec<u8>,
    visited: Vec<usize>,
    sum: Vec<[f32; 4]>,
    strongest: Vec<u8>,
    cells: Vec<u8>,
}

impl DynamicLight {
    pub fn new(
        device: &wgpu::Device,
        lights: Vec<horizon_shader_api::manifest::LightColor>,
    ) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Native shader pack dynamic light colours"),
            size: wgpu::Extent3d {
                width: SIZE,
                height: SIZE,
                depth_or_array_layers: SIZE,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let grid = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Native shader pack dynamic light grid"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let n = (SIZE as usize).pow(3);
        Self {
            view: texture.create_view(&Default::default()),
            texture,
            grid,
            lights,
            built: None,
            levels: vec![0; PROP_SIZE * PROP_SIZE * PROP_SIZE],
            visited: Vec::new(),
            sum: vec![[0.0; 4]; n],
            strongest: vec![0; n],
            cells: vec![0; n * 4],
        }
    }

    /// Places the grid around `camera`, rebuilding it when the grid's step, world, or sources
    /// (`entries`, with the item id of each in `items`) changed. A missing world produces a blank
    /// grid for renderer-only frames.
    pub fn update(
        &mut self,
        queue: &wgpu::Queue,
        camera: DVec3,
        entries: &[[f32; 4]],
        items: &[Option<String>],
        world: Option<&DynamicLightWorld<'_>>,
    ) {
        let half = (SIZE as f32 * CELL / 2.0) as f64;
        let origin = ((camera - half) / f64::from(STEP))
            .floor()
            .as_ivec3()
            .to_array()
            .map(|v| v * STEP);
        let corner = (glam::IVec3::from(origin).as_dvec3() - camera).as_vec3();
        queue.write_buffer(
            &self.grid,
            0,
            bytemuck::cast_slice(&[corner.x, corner.y, corner.z, CELL]),
        );
        let current: Vec<([f32; 4], Option<String>)> = (0..entries.len())
            .map(|i| (entries[i], items.get(i).cloned().flatten()))
            .collect();
        let revision = world.map_or((0, 0, 0, 0, 0), |world| world.revision);
        let unchanged =
            self.built
                .as_ref()
                .is_some_and(|(built_origin, built_revision, built_sources)| {
                    *built_origin == origin
                        && *built_revision == revision
                        && built_sources == &current
                });
        if world.is_some() && unchanged {
            return;
        }
        self.built = world.map(|_| (origin, revision, current));
        if let Some(world) = world {
            build_dynamic(
                &mut self.levels,
                &mut self.visited,
                &mut self.sum,
                &mut self.strongest,
                &mut self.cells,
                entries,
                items,
                &self.lights,
                corner,
                origin,
                world,
            );
        } else {
            self.cells.fill(0);
        }
        queue.write_texture(
            self.texture.as_image_copy(),
            &self.cells,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(SIZE * 4),
                rows_per_image: Some(SIZE),
            },
            self.texture.size(),
        );
    }
}

/// The cells of a [`DynamicLight`] grid whose corner is `corner` (camera-relative): RGBA8, x
/// fastest, then y, then z. Propagation happens at block resolution and is then averaged into the
/// texture's two-block cells.
#[allow(clippy::too_many_arguments)]
fn build_dynamic(
    levels: &mut [u8],
    visited: &mut Vec<usize>,
    sum: &mut [[f32; 4]],
    strongest: &mut [u8],
    cells: &mut [u8],
    entries: &[[f32; 4]],
    items: &[Option<String>],
    lights: &[horizon_shader_api::manifest::LightColor],
    corner: Vec3,
    origin: [i32; 3],
    world: &DynamicLightWorld<'_>,
) {
    sum.fill([0.0; 4]);
    strongest.fill(0);
    cells.fill(0);
    levels.fill(0);
    let n = SIZE as usize;
    let pn = PROP_SIZE;
    let propagation_origin = origin.map(|v| v - PROP_MARGIN);
    let propagation_hi = propagation_origin.map(|v| v + PROP_SIZE as i32 - 1);
    let bounds =
        |p: [i32; 3]| (0..3).all(|i| p[i] >= propagation_origin[i] && p[i] <= propagation_hi[i]);
    let index = |p: [i32; 3]| {
        let x = (p[0] - propagation_origin[0]) as usize;
        let y = (p[1] - propagation_origin[1]) as usize;
        let z = (p[2] - propagation_origin[2]) as usize;
        x + pn * (y + pn * z)
    };
    let output_index = |p: [i32; 3]| {
        let x = (p[0] - origin[0]) as usize;
        let y = (p[1] - origin[1]) as usize;
        let z = (p[2] - origin[2]) as usize;
        x + n * (y + n * z)
    };
    let resident = |p: [i32; 3]| {
        world
            .layout
            .section_index(p[1])
            .and_then(|_| {
                world
                    .chunks
                    .get_chunk(p[0].div_euclid(16), p[2].div_euclid(16))
            })
            .filter(|chunk| chunk.section_index(p[1]).is_some())
    };
    let state = |p: [i32; 3]| resident(p).map_or(0, |chunk| chunk.get(p[0], p[1], p[2]));
    let static_level = |p: [i32; 3]| {
        world
            .chunks
            .get_chunk(p[0].div_euclid(16), p[2].div_euclid(16))
            .map_or(0, |chunk| chunk.light(p[0], p[1], p[2]) & 15)
    };
    let source_block = |entry: [f32; 4]| {
        [
            (f64::from(origin[0]) + f64::from(entry[0] - corner.x)).floor() as i32,
            (f64::from(origin[1]) + f64::from(entry[1] - corner.y)).floor() as i32,
            (f64::from(origin[2]) + f64::from(entry[2] - corner.z)).floor() as i32,
        ]
    };
    let mut queue = std::collections::VecDeque::new();
    for (source, entry) in entries.iter().enumerate() {
        let name = items
            .get(source)
            .and_then(|item| item.as_deref())
            .unwrap_or("minecraft:fire");
        let Some(color) = horizon_shader_api::manifest::light_color(lights, name) else {
            continue;
        };
        let source_level = entry[3].clamp(0.0, 15.0) as u8;
        let start = source_block(*entry);
        if source_level == 0 || !bounds(start) || resident(start).is_none() {
            continue;
        }
        for &cell in visited.iter() {
            levels[cell] = 0;
        }
        visited.clear();
        queue.clear();
        let start_index = index(start);
        levels[start_index] = source_level;
        visited.push(start_index);
        queue.push_back((start, source_level));
        while let Some((position, level)) = queue.pop_front() {
            let position_index = index(position);
            if levels[position_index] != level {
                continue;
            }
            // A placed light wins per source, before this source contributes its colour. The
            // dynamic light still propagates through the block: static light is not a wall.
            if static_level(position) < level
                && position.iter().zip(origin).all(|(p, o)| *p >= o)
                && position
                    .iter()
                    .zip(origin)
                    .all(|(p, o)| *p < o + SIZE as i32 * CELL as i32)
            {
                let output_index = output_index(position);
                let contribution = &mut sum[output_index];
                contribution[0] += color[0] * f32::from(level);
                contribution[1] += color[1] * f32::from(level);
                contribution[2] += color[2] * f32::from(level);
                contribution[3] += f32::from(level);
                strongest[output_index] = strongest[output_index].max(level);
            }
            let from = state(position);
            for (direction, normal) in horizon_core::geometry::Direction::ALL
                .into_iter()
                .enumerate()
            {
                let npos = [
                    position[0] + normal.normal()[0],
                    position[1] + normal.normal()[1],
                    position[2] + normal.normal()[2],
                ];
                if !bounds(npos) || resident(npos).is_none() {
                    continue;
                }
                let to = state(npos);
                if world.tables.blocks_light(from, to, direction) {
                    continue;
                }
                let next = level.saturating_sub(world.tables.dampening(to).max(1));
                if next == 0 {
                    continue;
                }
                let next_index = index(npos);
                if next > levels[next_index] {
                    if levels[next_index] == 0 {
                        visited.push(next_index);
                    }
                    levels[next_index] = next;
                    queue.push_back((npos, next));
                }
            }
        }
    }
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    for z in 0..SIZE as i32 {
        for y in 0..SIZE as i32 {
            for x in 0..SIZE as i32 {
                let cell_index = x as usize + n * (y as usize + n * z as usize);
                let base = [
                    origin[0] + x * CELL as i32,
                    origin[1] + y * CELL as i32,
                    origin[2] + z * CELL as i32,
                ];
                let mut contribution = [0.0; 4];
                let mut maximum = 0;
                for dz in 0..CELL as i32 {
                    for dy in 0..CELL as i32 {
                        for dx in 0..CELL as i32 {
                            let sample = output_index([base[0] + dx, base[1] + dy, base[2] + dz]);
                            contribution[0] += sum[sample][0];
                            contribution[1] += sum[sample][1];
                            contribution[2] += sum[sample][2];
                            contribution[3] += sum[sample][3];
                            maximum = maximum.max(strongest[sample]);
                        }
                    }
                }
                if contribution[3] == 0.0 {
                    continue;
                }
                let output = &mut cells[cell_index * 4..cell_index * 4 + 4];
                for channel in 0..3 {
                    output[channel] = byte(contribution[channel] / contribution[3] / COLOR_RANGE);
                }
                output[3] = byte(f32::from(maximum) / 15.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_source_tints_the_cells_it_reaches_with_its_colour() {
        let mut table = LightTable::default();
        table.insert(7, ([2.0, 1.0, 0.0], 14));
        let mut sections = FxHashMap::default();
        // A torch at world (8, 64, 8): section y = (64 - MIN_Y) / 16.
        let sy = (64 - crate::chunk::MIN_Y) / 16;
        sections.insert((0, sy, 0), vec![([8, 64, 8], 7)].into());
        let camera = DVec3::new(8.0, 64.0, 8.0);
        let origin = [-64, 0, -64];
        let cells = build(&table, origin, camera, &sections);
        let n = SIZE as usize;
        let at = |p: [i32; 3]| {
            let c = p
                .iter()
                .zip(origin)
                .map(|(v, o)| ((v - o) as f32 / CELL) as usize)
                .collect::<Vec<_>>();
            let i = (c[0] + n * (c[1] + n * c[2])) * 4;
            [cells[i], cells[i + 1], cells[i + 2], cells[i + 3]]
        };
        let near = at([8, 64, 8]);
        // The colour over 4, whatever the weight: (2, 1, 0) / 4.
        assert_eq!(&near[..3], &[128, 64, 0]);
        assert!(near[3] > 150);
        assert_eq!(at([8, 64, 40]), [0; 4], "past its level, nothing");
        assert!(
            build(&LightTable::default(), origin, camera, &sections)
                .iter()
                .all(|&b| b == 0)
        );
    }
}
