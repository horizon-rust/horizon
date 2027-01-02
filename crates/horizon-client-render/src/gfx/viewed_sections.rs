//! Terrain owned by a viewed level's mesher. Its sections need neither the player's world
//! coordinates nor entries in the player's occlusion graph, flat draw tables, ray scene or
//! compacting arenas. Each uploaded mesh owns its buffer. The renderer holds weak references
//! between preparing and drawing a frame, so closing the level also drops its GPU set.

use super::{
    Frame, Renderer, SectionKey, SectionMesh, Sky, Vertex, arena, collect_animated_layers, flat,
    native_render, resident, section_instance, translucency, view_sections,
};
use crate::{
    fast_hash::{FxHashMap, FxHashSet},
    fog::FogData,
    mesher::{narrow, packed},
    streaming::ViewedMeshing,
};
use std::sync::{Arc, Weak};

/// The client's sample of a different level at one accepted view's camera. Vertices are
/// relative to this camera, even if the player is millions of blocks away in their level.
pub struct ViewedFrame {
    pub sky: Sky,
    pub fog: FogData,
    pub skybox: bool,
    pub end_sky: bool,
    pub dark_disc: bool,
    pub nether_lighting: bool,
    pub game_time: i64,
    pub partial: f32,
    /// Includes this level's block-entity models, expanded in the same camera space.
    pub entities: Vec<Vertex>,
}

/// A GPU set lives with its CPU set, including while it lingers. The renderer generation also
/// identifies the atlas and pipelines with which the meshes were uploaded.
#[derive(Default)]
pub(crate) struct ViewedSections {
    generation: u64,
    resident: Arc<resident::Resident<Mesh>>,
    changed: FxHashSet<SectionKey>,
}

impl ViewedSections {
    pub(crate) fn changed(&mut self, key: SectionKey) {
        self.changed.insert(key);
    }

    pub(crate) fn sync(
        &mut self,
        renderer: &Renderer,
        min_y: i32,
        meshes: &FxHashMap<SectionKey, SectionMesh>,
        room: &mut usize,
    ) {
        // The previous frame's views have gone by now. A replaced renderer may still hold
        // weak references. Its device and pipelines must never leak into this frame.
        let generation = renderer.world_views.viewed.generation;
        if generation != self.generation || Arc::get_mut(&mut self.resident).is_none() {
            self.generation = generation;
            self.resident = Arc::default();
            self.changed.clear();
            self.changed.extend(meshes.keys().copied());
        }
        let sections = Arc::get_mut(&mut self.resident).expect("only this set holds it");
        sections.set_min_y(min_y);
        if self.changed.is_empty() {
            return;
        }
        // Edits can coalesce between frames. Removal, including a remesh to air, costs no
        // upload. A device short of memory can try again without asking the worker to remesh.
        self.changed.retain(|&key| {
            let Some(mesh) = meshes.get(&key) else {
                sections.remove(key);
                return false;
            };
            if mesh.solid.is_empty() && mesh.translucent.is_empty() {
                sections.remove(key);
                return false;
            }
            if *room == 0 {
                return true;
            }
            *room -= 1;
            let Some(gpu) = Mesh::upload(renderer, mesh) else {
                return true;
            };
            sections.insert_marked(key, gpu, mesh.bounds, false);
            false
        });
    }
}

/// One vertex stream, solids first. Both pipelines read it as storage on devices
/// with `vs_section` and as a vertex buffer on the other devices.
struct Mesh {
    buffer: wgpu::Buffer,
    group: Option<wgpu::BindGroup>,
    solid_base: i32,
    solid: u32,
    translucent_start: u64,
    translucent: u32,
    sort: translucency::SortState,
    animated: Box<[u16]>,
}

impl Mesh {
    fn upload(renderer: &Renderer, mesh: &SectionMesh) -> Option<Self> {
        let device = &renderer.device;
        let mut usage = wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST;
        let pulled = renderer.flat.as_ref();
        if pulled.is_some() {
            usage |= wgpu::BufferUsages::STORAGE;
        }
        // The compact layout preserves greedy quads' repeated UVs. The same record bases
        // as SectionGpu::solid_base, starting at slot zero of the section's own buffer.
        let (solid, solid_base) = if pulled.is_some()
            && renderer
                .terrain_encoding
                .record_uploads(mesh, renderer.pack_needs_solid_sources())[0]
        {
            let base = if mesh.narrow {
                narrow::NARROW_BASE
            } else {
                packed::PACKED_BASE
            };
            (bytemuck::cast_slice::<_, u8>(&mesh.packed), base as i32)
        } else {
            (bytemuck::cast_slice(&mesh.solid), 0)
        };
        let translucent = bytemuck::cast_slice::<_, u8>(&mesh.translucent);
        let size = (solid.len() + translucent.len()) as u64;
        let limits = device.limits();
        if size > limits.max_buffer_size
            || (pulled.is_some() && size > limits.max_storage_buffer_binding_size)
        {
            return None;
        }
        let buffer = arena::try_create(device, "Viewed level section", size, usage)?;
        for (offset, bytes) in [(0, solid), (solid.len() as u64, translucent)] {
            if !bytes.is_empty() {
                renderer.queue.write_buffer(&buffer, offset, bytes);
            }
        }
        let group = pulled.map(|flat| {
            // Only the page binding is read by vs_section. The two tables read by flat
            // draws are unused here, the origin comes from the instance attribute.
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Viewed level section"),
                layout: &flat.draw_layout,
                entries: &[0, 1, flat::ARENA_BINDING].map(|binding| wgpu::BindGroupEntry {
                    binding,
                    resource: buffer.as_entire_binding(),
                }),
            })
        });
        Some(Self {
            buffer,
            group,
            solid_base,
            solid: (mesh.solid.len() / 4) as u32,
            translucent_start: solid.len() as u64,
            translucent: (mesh.translucent.len() / 4) as u32,
            sort: translucency::SortState::from_quads(mesh.translucent.as_chunks::<4>().0, |v| {
                v.pos
            }),
            animated: collect_animated_layers(mesh, |layer| renderer.animations.is_animated(layer)),
        })
    }
}

/// Only the views into other levels, indexed in the order WorldViews draws them.
pub(super) struct Scene {
    pub index: usize,
    pub frame: ViewedFrame,
    terrain: Weak<resident::Resident<Mesh>>,
    visible: Vec<resident::Visible>,
}

impl Scene {
    pub(super) fn walk(&mut self, view: &native_render::WorldView, frame: &Frame, radius: i32) {
        self.visible.clear();
        if let Some(level) = self.terrain.upgrade() {
            view_sections::view_sections(
                &level,
                view,
                view.camera,
                frame.depth_far,
                radius,
                &mut self.visible,
            );
        }
    }

    pub(super) fn activate(&self, active: &mut [u64]) {
        if let Some(level) = self.terrain.upgrade() {
            for section in &self.visible {
                for &layer in &level.get(section.slot).animated {
                    active[layer as usize / 64] |= 1_u64 << (layer % 64);
                }
            }
        }
    }
}

pub(super) struct Viewed {
    generation: u64,
    pub scenes: Vec<Scene>,
    scratch: Option<Box<Scratch>>,
    pub draws: usize,
}

impl Default for Viewed {
    fn default() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            generation: NEXT.fetch_add(1, Ordering::Relaxed),
            scenes: Vec::new(),
            scratch: None,
            draws: 0,
        }
    }
}

impl Renderer {
    /// Call once after resolving which levels are wanted, before staging their views.
    pub fn sync_viewed_sections(&self, meshing: &mut ViewedMeshing, wanted: impl Fn(u64) -> bool) {
        meshing.sync_gpu(self, wanted);
    }

    /// The frame's sample for view `index`, one of `viewed_views`. The first frame can have
    /// sky and entities before even the first section has entered its set.
    pub fn stage_viewed_frame(
        &mut self,
        index: usize,
        frame: ViewedFrame,
        meshing: Option<&ViewedMeshing>,
        level: u64,
    ) {
        let terrain = meshing
            .and_then(|m| m.gpu(level))
            .map(|s| Arc::downgrade(&s.resident))
            .unwrap_or_default();
        self.world_views.viewed.scenes.push(Scene {
            index,
            frame,
            terrain,
            visible: Vec::new(),
        });
    }
}

/// One range of origin instances, then the entities and then the sorted translucent indices.
/// All views reuse this buffer in encoder order. Nothing is appended to the player's lists.
#[derive(Default)]
struct Scratch {
    buffer: Option<wgpu::Buffer>,
    origins: Vec<[f32; 4]>,
    sorted: Vec<u32>,
    sorter: translucency::Sorter,
    entities_at: u64,
    sorted_at: u64,
    ready: bool,
}

impl Viewed {
    pub(super) fn scene(&self, index: usize) -> Option<&Scene> {
        self.scenes.iter().find(|s| s.index == index)
    }

    pub(super) fn finish_frame(&mut self) {
        if self.scenes.is_empty() {
            self.scratch = None;
        }
        self.scenes.clear();
    }

    pub(super) fn prepare(
        &mut self,
        device: &wgpu::Device,
        uploads: &mut super::upload::Uploads,
        encoder: &mut wgpu::CommandEncoder,
        index: usize,
        view: &native_render::WorldView,
    ) {
        let Some(scene) = self.scenes.iter().find(|s| s.index == index) else {
            return;
        };
        let scratch = self.scratch.get_or_insert_default();
        scratch.ready = false;
        scratch.origins.clear();
        scratch.sorted.clear();
        let mut draws = 0;
        if let Some(level) = scene.terrain.upgrade() {
            for v in &scene.visible {
                scratch.origins.push(section_instance(v.origin, 0, 1.0));
                draws += usize::from(level.get(v.slot).solid != 0);
            }
            // Each camera gets its own back-to-front order, even when two views of the
            // same level look at the same glass or water from opposite sides.
            for v in scene.visible.iter().rev() {
                let mesh = level.get(v.slot);
                if mesh.translucent > 0 {
                    let (x, y, z) = v.key;
                    let origin = [x * 16, level.min_y() + y * 16, z * 16];
                    let indices =
                        mesh.sort
                            .sort_now(view.camera.to_array(), origin, &mut scratch.sorter);
                    scratch.sorted.extend_from_slice(indices);
                    draws += 1;
                }
            }
        }
        let origins = bytemuck::cast_slice::<_, u8>(&scratch.origins);
        let entities = bytemuck::cast_slice::<_, u8>(&scene.frame.entities);
        let sorted = bytemuck::cast_slice::<_, u8>(&scratch.sorted);
        scratch.entities_at = origins.len() as u64;
        scratch.sorted_at = scratch.entities_at + entities.len() as u64;
        let size = scratch.sorted_at + sorted.len() as u64;
        if size == 0 || size > device.limits().max_buffer_size {
            return;
        }
        if scratch.buffer.as_ref().is_none_or(|b| b.size() < size) {
            let usage = wgpu::BufferUsages::VERTEX
                | wgpu::BufferUsages::INDEX
                | wgpu::BufferUsages::COPY_DST;
            let size = size
                .next_power_of_two()
                .min(device.limits().max_buffer_size);
            scratch.buffer = arena::try_create(device, "Viewed level draws", size, usage);
        }
        if let Some(buffer) = &scratch.buffer {
            uploads.buffer(encoder, buffer, 0, origins);
            uploads.buffer(encoder, buffer, scratch.entities_at, entities);
            uploads.buffer(encoder, buffer, scratch.sorted_at, sorted);
            scratch.ready = true;
            self.draws += draws;
        }
    }
}

impl Renderer {
    /// The viewed level alone. No static or prepared models from the screen pass, even if
    /// the two levels happen to have identical section coordinates or entity ids.
    pub(super) fn draw_viewed_level(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        view: &native_render::WorldView,
        scene: &Scene,
    ) {
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        if scene.frame.end_sky {
            pass.set_pipeline(&self.celestial.added);
            pass.set_bind_group(0, &self.entity_group, &[]);
            self.end_sky.draw(pass);
            pass.set_bind_group(0, &self.group, &[]);
        }
        let Some(scratch) = self.world_views.viewed.scratch.as_ref().filter(|s| s.ready) else {
            return;
        };
        let Some(buffer) = scratch.buffer.as_ref() else {
            return;
        };
        let level = scene.terrain.upgrade();
        let flipped = view.mirror.then_some(&self.world_views.flipped);
        let clipped = view.clip_plane.is_some();
        let hdr = self.hdr.is_some();
        if let Some(level) = &level
            && !scene.visible.is_empty()
        {
            pass.set_pipeline(flipped.map_or(self.solid.get(hdr), |f| f.solid.get(hdr)));
            pass.set_vertex_buffer(1, buffer.slice(..scratch.entities_at));
            for (i, section) in scene.visible.iter().enumerate() {
                let mesh = level.get(section.slot);
                if mesh.solid == 0 {
                    continue;
                }
                if let Some(group) = &mesh.group {
                    pass.set_bind_group(1, group, &[]);
                } else {
                    pass.set_vertex_buffer(0, mesh.buffer.slice(..));
                }
                self.draw_viewed_quads(pass, mesh.solid, mesh.solid_base, i as u32);
            }
        }
        if !scene.frame.entities.is_empty() {
            pass.set_pipeline(if clipped {
                &self.world_views.clipped_entities
            } else {
                &self.entity_pipeline
            });
            pass.set_bind_group(0, &self.entity_group, &[]);
            pass.set_vertex_buffer(0, buffer.slice(scratch.entities_at..scratch.sorted_at));
            self.draw_viewed_quads(pass, (scene.frame.entities.len() / 4) as u32, 0, 0);
        }
        if let Some(level) = level
            && !scratch.sorted.is_empty()
        {
            pass.set_pipeline(flipped.map_or(&self.translucent, |f| &f.translucent));
            pass.set_bind_group(0, &self.group, &[]);
            pass.set_vertex_buffer(1, buffer.slice(..scratch.entities_at));
            pass.set_index_buffer(buffer.slice(scratch.sorted_at..), wgpu::IndexFormat::Uint32);
            let mut first = 0;
            for (i, section) in scene.visible.iter().enumerate().rev() {
                let mesh = level.get(section.slot);
                if mesh.translucent > 0 {
                    let base = if let Some(group) = &mesh.group {
                        pass.set_bind_group(1, group, &[]);
                        // Packed and ordinary records occupy one TerrainVertex apiece.
                        (mesh.translucent_start / size_of::<crate::mesher::TerrainVertex>() as u64)
                            as i32
                    } else {
                        pass.set_vertex_buffer(0, mesh.buffer.slice(mesh.translucent_start..));
                        0
                    };
                    let end = first + mesh.translucent * 6;
                    let i = i as u32;
                    pass.draw_indexed(first..end, base, i..i + 1);
                    first = end;
                }
            }
        }
    }

    /// The shared sequential indices can be smaller than a viewed level's largest mesh.
    fn draw_viewed_quads(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        quads: u32,
        base: i32,
        instance: u32,
    ) {
        for first in (0..quads).step_by(self.index_quads as usize) {
            let count = self.index_quads.min(quads - first);
            pass.draw_indexed(
                0..count * 6,
                base + (4 * first) as i32,
                instance..instance + 1,
            );
        }
    }
}
