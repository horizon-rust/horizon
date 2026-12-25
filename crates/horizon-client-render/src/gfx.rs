//! GPU renderer: terrain, sky, block outline and HUD. Camera-relative section origins keep world coordinates precise.
use crate::{
    Result,
    block_entity_render::{StaticCacheFrameStats, StaticSectionRevision, StaticSectionSnapshot},
    environment::Sky,
    fast_hash::FxHashMap,
    graphics::GraphicsApi,
    hud::{HudBatch, HudRenderer},
    mesher::{Part as Quads, SectionMesh, Sides, TerrainVertex, Vertex, narrow, packed},
    section_mask::SectionMask,
    sprites::SpriteAnimation,
};
use clouds::PreparedClouds;
use display_watch::{
    DISPLAY_POLL, DisplayWatch, flush_display_log, log_os_reported, window_on_wayland,
};
#[cfg(test)]
use display_watch::{macos_hdr, os_reported};
#[cfg(any(test, feature = "test-support"))]
use glam::Vec4;
use glam::{DVec3, Mat4, Vec3};
use pack_atlas::TerrainInput;
use shadow_lists::ShadowRanges;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use wgpu::util::DeviceExt;
use winit::window::Window;
use world_features::QuadCounts;
// RenderPipelines.CRUMBLING: dst * src + src * dst, alpha replaced.
const CRUMBLING_BLEND: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::Dst,
        dst_factor: wgpu::BlendFactor::Src,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent::REPLACE,
};
/// `TerrainVertex` for `vs_terrain`: position, UV, layer, light, colour.
const TERRAIN_ATTRIBUTES: [wgpu::VertexAttribute; 5] =
    wgpu::vertex_attr_array![0=>Float32x3,1=>Uint16x2,2=>Uint16,4=>Uint8x2,3=>Unorm8x4];

/// entity.wgsl after the OverlayTexture constants it reads.
fn entity_shader() -> String {
    world_warp::with_warp(
        &(crate::overlay::wgsl_constants() + wgsl_prefix::HDR_LIGHT + include_str!("entity.wgsl")),
    )
}

fn no_pack_hdr_gain(layered: bool, pack: bool, world: bool) -> bool {
    layered && !pack && world
}

/// Whether the player's TAA may run this frame: not at the title, not under a `shaders/` pack
/// (`shaders_pack`), and under a native one only where the renderer resolves its world
/// (`Capabilities::engine_resolve`: no post chain, a frame of gamma light).
fn taa_allowed(title: bool, shaders_pack: bool, executor: Option<external::Capabilities>) -> bool {
    !title && !shaders_pack && executor.is_none_or(|c| c.engine_resolve || c.chain_resolve)
}

/// Engine TAA and frame generation reproject the world with its depth, which the hand
/// leaves untouched. Keep the hand in the overlay when either resolves this frame.
fn scene_hand_allowed(taa_allowed: bool, taa_enabled: bool, frame_generation: bool) -> bool {
    !(frame_generation || (taa_allowed && taa_enabled))
}

/// What TAA's history is drawn under this frame: a native pack's world frame (`pack`) is lit
/// for the display its `Frame` describes; any other frame keys as without a pack.
fn taa_light_key(
    pack: bool,
    display: output::DisplayValues,
    gain: bool,
    settings: [f32; 4],
) -> world_post::LightKey {
    if pack {
        world_post::LightKey::Pack(display)
    } else {
        world_post::LightKey::engine(gain, settings)
    }
}

pub(in crate::gfx) fn terrain_shader() -> String {
    let terrain = include_str!("terrain.wgsl");
    let terrain = match bound_sprite_arrays() > SPRITE_ARRAYS {
        true => more_sprite_arrays(terrain),
        false => terrain.to_owned(),
    };
    world_warp::with_warp(&(wgsl_prefix::HDR_LIGHT.to_owned() + &terrain))
}

/// terrain.wgsl with [`MORE_SPRITE_ARRAYS`] arrays: `sprites_8`... at bindings 13 and up,
/// and the samplers' switches reaching them.
fn more_sprite_arrays(terrain: &str) -> String {
    let last = "@group(0) @binding(11) var sprites_7: texture_2d_array<f32>;";
    let more: String = (SPRITE_ARRAYS..MORE_SPRITE_ARRAYS)
        .map(|i| {
            format!(
                "\n@group(0) @binding({}) var sprites_{i}: texture_2d_array<f32>;",
                MORE_ARRAYS_BINDING + i - SPRITE_ARRAYS
            )
        })
        .collect();
    let mut out = terrain.replacen(last, &format!("{last}{more}"), 1);
    for (call, args) in [
        ("textureSampleGrad", "sprite_sampler, uv, l, dx, dy"),
        ("textureSampleLevel", "sprite_sampler, uv, l, lod"),
    ] {
        let default = format!("default: {{ return {call}(sprites_7, {args}); }}");
        let cases: String = (SPRITE_ARRAYS - 1..MORE_SPRITE_ARRAYS - 1)
            .map(|i| format!("case {i}u: {{ return {call}(sprites_{i}, {args}); }}\n        "))
            .collect();
        let last = MORE_SPRITE_ARRAYS - 1;
        let new_default = format!("default: {{ return {call}(sprites_{last}, {args}); }}");
        out = out.replacen(&default, &format!("{cases}{new_default}"), 1);
    }
    out
}

fn border_shader() -> String {
    world_warp::with_warp(&(wgsl_prefix::HDR_LIGHT.to_owned() + include_str!("border.wgsl")))
}

fn entity_binding_entries() -> [wgpu::BindGroupLayoutEntry; 8] {
    let vf = wgpu::ShaderStages::VERTEX_FRAGMENT;
    let entry = |binding, visibility, ty| wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty,
        count: None,
    };
    [
        entry(
            0,
            vf,
            wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
        ),
        entry(
            1,
            vf,
            wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
        ),
        entry(
            2,
            vf,
            wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        ),
        entry(
            3,
            vf,
            wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
        ),
        entry(
            4,
            vf,
            wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        ),
        entry(
            5,
            vf,
            wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
        ),
        entry(
            6,
            vf,
            wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        ),
        entry(
            7,
            vf,
            wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
        ),
    ]
}

const ENTITY_ATTRIBUTES: [wgpu::VertexAttribute; 7] = wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x2,2=>Uint32,3=>Unorm8x4,4=>Uint8x4,5=>Snorm8x4,6=>Float32x2];

struct EntityPipelineOptions<'a> {
    label: &'a str,
    cull_mode: Option<wgpu::Face>,
    depth_write: bool,
    compare: wgpu::CompareFunction,
    bias: wgpu::DepthBiasState,
    blend: wgpu::BlendState,
    clouds: bool,
    /// `vs_entity` for the entity vertex layout. Clouds enter at `vs_cloud` and `fs_cloud`.
    vertex: &'a str,
    fragment: &'a str,
    write_mask: wgpu::ColorWrites,
}

/// Constructs the entity shader pipelines shared by the renderer and its pixel tests.
fn entity_pipeline_factory<'a>(
    kept: &'a reuse::On<'a>,
    entity_layout: &'a wgpu::PipelineLayout,
    cloud_layout: &'a wgpu::PipelineLayout,
    entity_shader: &'a wgpu::ShaderModule,
    entity_vertex: &'a [Option<wgpu::VertexBufferLayout<'a>>],
    frame_format: wgpu::TextureFormat,
    linear: bool,
) -> impl Fn(EntityPipelineOptions<'_>) -> wgpu::RenderPipeline + Copy + 'a {
    move |options| {
        let EntityPipelineOptions {
            label,
            cull_mode,
            depth_write,
            compare,
            bias,
            blend,
            clouds,
            vertex,
            fragment,
            write_mask,
        } = options;
        kept.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(if clouds { cloud_layout } else { entity_layout }),
            vertex: wgpu::VertexState {
                module: entity_shader,
                entry_point: Some(if clouds { "vs_cloud" } else { vertex }),
                compilation_options: Default::default(),
                buffers: if clouds {
                    &crate::clouds::INSTANCES
                } else {
                    entity_vertex
                },
            },
            primitive: wgpu::PrimitiveState {
                cull_mode,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(depth_write),
                depth_compare: Some(compare),
                stencil: Default::default(),
                bias,
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: entity_shader,
                entry_point: Some(if clouds { "fs_cloud" } else { fragment }),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &linear_blend::frame_constants(frame_format, linear),
                    ..Default::default()
                },
                targets: &[Some(wgpu::ColorTargetState {
                    format: frame_format,
                    blend: Some(blend),
                    write_mask,
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
    }
}

/// The static block-entity vertex entry point shares entity shading but lives
/// in its own source file and pipeline.
fn static_entity_shader() -> String {
    entity_shader() + include_str!("static_entity.wgsl")
}

mod block_instances;
#[cfg(test)]
mod crumbling_tests;
mod entity_batch;
mod entity_outline;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod entity_pixel_test;
mod fluid;
mod prepared_model;
pub use block_instances::BlockInstances;
#[cfg(feature = "test-support")]
thread_local! {
    static FAIL_CLASSIC_PACK_THREAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Make the next classic pack build on this thread fail to start.
#[cfg(feature = "test-support")]
pub fn fail_next_classic_pack_thread() {
    FAIL_CLASSIC_PACK_THREAD.with(|flag| flag.set(true));
}

#[cfg(feature = "test-support")]
pub use prepared_model::fail_next_prepared_upload;
pub use prepared_model::{
    PreparedInstanceBuilder, PreparedModelDraw, PreparedModelInstance, PreparedModelVertex,
    PreparedModels, camera_matrix,
};
#[cfg(feature = "test-support")]
pub use prepared_model::{
    cap_prepared_instance_slots, capped_prepared_room, set_test_prepared_generation,
    test_prepared_generation,
};
mod block_entity_positions;
#[cfg(test)]
mod inter_stage_tests;
#[cfg(test)]
mod look_pack_tests;
mod msaa;
mod particle_expand;
pub use particle_expand::{ParticleQuad, ParticleQuads};
mod section_fade;
mod section_store;
#[cfg(test)]
mod sprite_arrays_tests;
mod terrain_layout;
mod terrain_model;
#[cfg(any(test, feature = "test-support"))]
pub(crate) mod test_gpu;
mod weather;
mod world_text;
use cull::occlusion_culling_requested;
use entity_batch::EntityBatch;
pub use entity_batch::{
    ADDITIVE_PARTICLE_OVERLAY, ARMOR_GLINT_ONLY_OVERLAY, BANNER_PATTERN, CORE_ITEM_QUAD,
    DISSOLVE_OVERLAY, DRAGON_RAYS_OVERLAY, DYNAMIC_OPAQUE_OVERLAY, DYNAMIC_TRANSLUCENT_OVERLAY,
    ENERGY_SWIRL_OVERLAY, FADED_GLINT_ITEM_OVERLAY, FLUID_OVERLAY, OIT_ENTITY, SHADOW_OVERLAY,
    TERRAIN_MODEL_CUTOUT_MIPPED_OVERLAY, TERRAIN_MODEL_CUTOUT_OVERLAY, TERRAIN_MODEL_SOLID_OVERLAY,
    TERRAIN_MODEL_TRANSLUCENT_OVERLAY, TEXT_POLYGON_OFFSET_OVERLAY, TRANSLUCENT_GLINT_ITEM_OVERLAY,
    TRANSLUCENT_ITEM_OVERLAY, TRANSLUCENT_PARTICLE_OVERLAY, WATER_MASK_OVERLAY, WORLD_TEXT_OVERLAY,
    WORLD_TEXT_POLYGON_OFFSET_OVERLAY, collect_dynamic_texture_runs, dynamic_texture_handle,
    encode_dynamic_texture_handle, is_dynamic_overlay, is_native_terrain, mark_oit,
};
use external::{shadow_box, shadow_runs, sort_shadow_sections};
pub use frustum::{Cull, Frusta, JoinedFrusta, ShadowCull};
use frustum::{block_entities_within_reach, frustum, shadow_casters, taa_frustum};
use section_fade::{
    CHUNK_VISIBILITY_THRESHOLD, FadeInputs, chunk_visibility, fade_millis, section_instance,
    section_visibility,
};
pub use view::{View, ViewSet};

/// Window.getAppropriateLineWidth, in framebuffer pixels.
pub fn outline_width(width: u32) -> f32 {
    2.5f32.max(width as f32 / 1920.0 * 2.5)
}

/// ScreenSize, stroke width and ProjectionType.PERSPECTIVE layering.
pub fn outline_params(width: u32, height: u32) -> [f32; 4] {
    [
        width as f32,
        height.max(1) as f32,
        outline_width(width),
        1.0 - 1.0 / 4096.0,
    ]
}

/// Camera-relative segment endpoints; no shape expansion in vanilla 26.3.
pub fn outline_vertices(edges: &[[f64; 6]], camera: glam::DVec3) -> Vec<[f32; 6]> {
    let mut out = Vec::with_capacity(edges.len());
    outline_vertices_into(edges, camera, &mut out);
    out
}

fn outline_vertices_into(edges: &[[f64; 6]], camera: glam::DVec3, out: &mut Vec<[f32; 6]>) {
    let camera = camera.to_array();
    out.clear();
    out.extend(
        edges
            .iter()
            .map(|e| std::array::from_fn(|i| (e[i] - camera[i % 3]) as f32)),
    );
}

/// `DrawableGizmoPrimitives.getGroup`: a line whose ARGB alpha is 255 joins the
/// opaque group, drawn with `RenderTypes.lines` (depth written); the rest
/// with `RenderTypes.linesTranslucentNoDepthWrite`.
fn debug_line_opaque(line: &[f32; 8]) -> bool {
    line[6].to_bits() >> 24 == 0xFF
}

/// The depth-tested gizmo lines in their upload order: the opaque group first,
/// then the translucent one, each in submission order.
fn debug_lines_opaque_first(lines: &[[f32; 8]]) -> impl Iterator<Item = &[f32; 8]> {
    let opaque = lines.iter().filter(|l| debug_line_opaque(l));
    opaque.chain(lines.iter().filter(|l| !debug_line_opaque(l)))
}

/// Whether Translucent Batching is offered (`graphics::offer_translucent_batching`): where
/// indirect multi-draws (`multi_draw`) take its batches, but not OpenGL's, which loop over
/// their entries on the CPU (and without them every section is a call of its own anyway).
/// Frames drawn flat (Metal, Intel Gen11/Gen12's Vulkan driver) take it too: their
/// translucent calls then come one per page of its arena rather than about one per section.
fn translucent_batchable(info: &wgpu::AdapterInfo, multi_draw: bool) -> bool {
    multi_draw && info.backend != wgpu::Backend::Gl
}

/// The parts of a mesh's solid quads that its draws hold, each with its group: group 0's draws
/// come first (`[..opaque_end]`), then group 1's (`[cutout_start..]`). Without `split`, one
/// group of every quad. Metal's two solid passes (`tiled_solid_gpu`) put a fading mesh's quads
/// all in the cutout pass, whose shader fades them. A shader pack drawing solid and cutout
/// terrain with programs of their own (`pack`, `PackPost::split_terrain`) picks a quad's part by
/// its layer alone, fading or not, but a distant tile's lava by its sprite, which the mesh's
/// parts don't know: each part's program gets all of a tile's quads, and leaves out the others.
fn solid_parts(split: bool, pack: bool, fading: bool, tile: bool) -> &'static [(u8, Quads)] {
    match (split, pack, fading, tile) {
        (false, ..) => &[(0, Quads::All)],
        (true, true, _, true) => &[(0, Quads::All), (1, Quads::All)],
        (true, true, _, false) | (true, false, false, _) => {
            &[(0, Quads::Opaque), (1, Quads::Cutout)]
        }
        (true, false, true, _) => &[(1, Quads::All)],
    }
}

/// Where Metal's opaque pass ends and its cutout pass starts in phase 1's draws, for the game's
/// own passes. Lists laid out for a split pack (`pack_split`) put a fading section's opaque
/// quads in the first group, which the opaque pass clips: both passes then take all of phase 1.
fn metal_solid_bounds(
    pack_split: bool,
    opaque_end: usize,
    cutout_start: usize,
    phase1_draws: u32,
) -> (u32, u32) {
    if pack_split {
        (phase1_draws, 0)
    } else {
        (opaque_end as u32, cutout_start as u32)
    }
}

/// Whether the adapter is one of Apple's tiled GPUs: the only ones where a
/// discard costs hidden-surface removal enough to split solid terrain into
/// opaque and cutout passes. Metal is just the API on a Mac — Intel and AMD
/// Macs use it too, with no tiled-memory discard penalty. Metal reports no PCI
/// vendor, so the name is what tells Apple's GPUs apart.
fn tiled_solid_gpu(info: &wgpu::AdapterInfo) -> bool {
    info.backend == wgpu::Backend::Metal && info.name.starts_with("Apple")
}

/// The vertices flat draws bind for a call's page key: a page of the section arena, or of
/// the translucent arena up to its last range in use (`flat::TRANSLUCENT_KEYS`).
fn flat_vertices<'a>(
    arena: &'a arena::Arena,
    translucent: Option<&'a arena::Arena>,
) -> impl Fn(u32) -> wgpu::BufferSlice<'a> + Copy {
    move |key| match (translucent, key.checked_sub(flat::TRANSLUCENT_KEYS)) {
        (Some(translucent), Some(page)) => translucent.binding(page),
        _ => arena.buffer(key).slice(..),
    }
}

/// Sentinel `index_page` in `draw_pages` for translucent draws that bind the
/// shared sequential quad index buffer `self.indices` directly (order-independent
/// transparency and flat `Centers::Coplanar` sections): vertices still come from
/// `translucent_arena`, with zero per-section `sorted_indices` VRAM allocation,
/// CPU upload, or `sorted_indices` page switches.
const UNSORTED_TRANSLUCENT_INDEX: u32 = u32::MAX;

/// Whether a section with `translucent` quads needs a dedicated slice in
/// `sorted_indices`: coplanar horizontal sections draw in exact order directly
/// through `UNSORTED_TRANSLUCENT_INDEX` (`self.indices`).
#[inline]
fn needs_sorted_indices(translucent: u32, sort: &translucency::SortState) -> bool {
    translucent > 0 && !sort.is_coplanar()
}

/// Quads of `Renderer::shared_quads`: a flat water plane is 256 faces, seen from both sides.
const SHARED_QUADS: u32 = 1024;

/// Puts a copy of the first `SHARED_QUADS` quads' indices in `arena`, the sorted indices,
/// unless `shared` already names one: coplanar sections draw them from the page sorted
/// sections bind, so that the two kinds share a multi-draw instead of each ending the
/// other's. Without room they draw through `indices`, as longer ones do.
fn share_quads(
    shared: &mut Option<(u32, u64)>,
    arena: &mut arena::Arena,
    uploads: &mut upload::Uploads,
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
) {
    if shared.is_some() {
        return;
    }
    *shared = arena.alloc(device, encoder, u64::from(SHARED_QUADS) * 6);
    if let Some((page, start)) = *shared {
        let indices = rt::query::quad_index_data(SHARED_QUADS);
        uploads.buffer(
            encoder,
            arena.buffer(page),
            start * 4,
            bytemuck::cast_slice(&indices),
        );
    }
}

/// The index page and first index a section of `quads` translucent quads with no sorted
/// indices of its own (or, under OIT, any) draws through: `shared`'s where it holds them.
fn unsorted_indices(quads: u32, shared: Option<(u32, u64)>) -> (u32, u32) {
    match shared {
        Some((page, start)) if quads <= SHARED_QUADS => (page, start as u32),
        _ => (UNSORTED_TRANSLUCENT_INDEX, 0),
    }
}

/// The world's section lists and the arena pages they draw from, borrowed apart from the rest
/// of the renderer: a shader pack's shadow passes draw the light's lists through them.
#[derive(Clone, Copy)]
pub struct SectionLists<'a> {
    draws: &'a [[u32; 5]],
    pages: &'a [(u32, Option<u32>)],
    arena: &'a arena::Arena,
    translucent_arena: Option<&'a arena::Arena>,
    sorted_indices: &'a arena::Arena,
    /// The quad indices.
    pub indices: &'a wgpu::Buffer,
    /// The flat draws' lists, where they are made.
    pub flat: Option<&'a flat::Flat>,
    multi_draw: bool,
    /// The pages' quad looks, bound beside them while the pack's pipelines take them.
    looks: Option<&'a looks::LookGroups>,
}

impl<'a> SectionLists<'a> {
    /// `Renderer::draw_sections_from`.
    pub(super) fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        indirect: &wgpu::Buffer,
        base: u32,
        first: u32,
        count: u32,
        pulled: bool,
    ) {
        self.draw_paged(pass, indirect, base, first, count, pulled, &|_, _| {});
    }
    /// `draw`, calling `paged` with each run's arena page before drawing it: a shader pack's
    /// flat program binds that page's vertices for reading there, as it does before each of
    /// `flat::Flat::draw_with`'s calls.
    pub(super) fn draw_paged(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        indirect: &wgpu::Buffer,
        base: u32,
        first: u32,
        count: u32,
        pulled: bool,
        paged: &dyn Fn(&mut wgpu::RenderPass<'_>, u32),
    ) {
        let (draws, pages) = (self.draws, self.pages);
        let (mut i, end) = (first as usize, (first + count) as usize);
        while i < end {
            let (page, index_page) = pages[i];
            let run = pages[i..end]
                .iter()
                .take_while(|&&p| p == (page, index_page))
                .count();
            // Translucent draws, and only they, have sorted (or OIT-unsorted) index tags;
            // split, their large pages are bound up to their last range in use (`Arena::binding`).
            let (vertices, indices) = match (self.translucent_arena, index_page) {
                (Some(arena), Some(UNSORTED_TRANSLUCENT_INDEX)) => {
                    (arena.binding(page), self.indices.slice(..))
                }
                (Some(arena), Some(p)) => (arena.binding(page), self.sorted_indices.binding(p)),
                (None, Some(UNSORTED_TRANSLUCENT_INDEX)) => {
                    (self.arena.buffer(page).slice(..), self.indices.slice(..))
                }
                (_, p) => (
                    self.arena.buffer(page).slice(..),
                    p.map_or(self.indices, |p| self.sorted_indices.buffer(p))
                        .slice(..),
                ),
            };
            pass.set_vertex_buffer(0, vertices);
            if let Some(looks) = self.looks {
                let translucent = self.translucent_arena.is_some() && index_page.is_some();
                pass.set_bind_group(looks::GROUP, looks.page(page, translucent), &[]);
            }
            // The page's group, of the arena the draw's quads are in.
            let key = if index_page.is_some() && self.translucent_arena.is_some() {
                page + flat::TRANSLUCENT_KEYS
            } else {
                page
            };
            if pulled && let Some(group) = self.flat.and_then(|f| f.page_group(key)) {
                pass.set_bind_group(1, group, &[]);
            }
            paged(pass, page);
            pass.set_index_buffer(indices, wgpu::IndexFormat::Uint32);
            if self.multi_draw {
                let offset = indirect_offset(i, base);
                pass.multi_draw_indexed_indirect(indirect, offset, run as u32);
            } else {
                for d in &draws[i..i + run] {
                    pass.draw_indexed(d[2]..d[2] + d[0], d[3] as i32, d[4]..d[4] + 1);
                }
            }
            i += run;
        }
        if pages[first as usize..end]
            .iter()
            .any(|(_, sorted)| sorted.is_some_and(|p| p != UNSORTED_TRANSLUCENT_INDEX))
        {
            pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        }
    }
    /// `flat_vertices` of these arenas.
    pub(super) fn flat_vertices(&self) -> impl Fn(u32) -> wgpu::BufferSlice<'a> + Copy {
        flat_vertices(self.arena, self.translucent_arena)
    }
}

/// Bytes of `texture` with every mip level of every layer.
pub(crate) fn texture_bytes(texture: &wgpu::Texture) -> u64 {
    let size = texture.size();
    let block = u64::from(texture.format().block_copy_size(None).unwrap_or(4));
    (0..texture.mip_level_count())
        .map(|level| {
            let side = |v: u32| u64::from((v >> level).max(1));
            side(size.width) * side(size.height) * block
        })
        .sum::<u64>()
        * u64::from(size.depth_or_array_layers)
        * u64::from(texture.sample_count())
}

/// Whether translucent quads have an arena of their own: with Translucent Batching
/// (`batching`), unless a shader pack's frames can draw terrain flat (as for `flat_frame`),
/// which reads them in the section arena through its tables: where flat draws exist and
/// are on (`flat_draws`), for a `shaders/` pack's terrain programs (`terrain`) or a shadow
/// pass (`shadow`: a `shaders/` pack's, or the `[shadow]` of one of Horizon's own).
fn translucent_split(batching: bool, flat_draws: bool, terrain: bool, shadow: bool) -> bool {
    batching && !(flat_draws && (terrain || shadow))
}

/// Windows Vulkan drivers on both GeForce and Radeon have drawn corrupt terrain
/// after travelling (#28198). Keep the wide layout there until the cause is isolated.
fn packed_wanted(backend: wgpu::Backend, windows: bool, setting: Option<&str>) -> bool {
    match setting {
        Some("0") => false,
        Some("1") => true,
        _ => !(windows && backend == wgpu::Backend::Vulkan),
    }
}

/// Whether a `shaders/` pack's shadow pass draws its solid list (draws `solid` of `draws`) with
/// indirect multi-draws over the quad indices, each at its section's base vertex, rather than
/// from the flat list (`flat::Flat::prepare`'s `skip`). Its program reads the arena page
/// itself and sees the same vertex index either way, the base vertex plus the quad's corner;
/// the frame no longer copies every index of the light's sections, its largest list, into the
/// flat list each frame and reads them back. Only where frames without a pack draw section by
/// section (`vanilla_flat` false, `flat::for_vanilla`: not where multi-draws are emulated or
/// mishandled), where the device runs each of the list's multi-draws as one command (`limit`,
/// `native_multi_draw_limit`; a page's run holds at most the whole list), as one replayed draw
/// by draw would turn the flat list's few calls into a command a draw, for a shadow program
/// without a geometry stage, which reads the flat list's indices itself (`program`), while
/// another draw keeps the frame flat, and unless `HORIZON_PACK_SHADOW_INDIRECT=0` (`wanted`).
fn pack_shadow_indirect(
    wanted: bool,
    limit: u32,
    vanilla_flat: bool,
    program: bool,
    draws: &[[u32; 5]],
    solid: std::ops::Range<usize>,
) -> bool {
    wanted
        && solid.len() <= limit as usize
        && !vanilla_flat
        && program
        && !solid.is_empty()
        && (draws.iter().enumerate()).any(|(i, d)| !solid.contains(&i) && d[0] > 0)
}

/// `pack_shadow_indirect`'s switch, for A/B checks: on unless `HORIZON_PACK_SHADOW_INDIRECT=0`.
fn pack_shadow_indirect_wanted() -> bool {
    static WANTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *WANTED.get_or_init(|| std::env::var("HORIZON_PACK_SHADOW_INDIRECT").as_deref() != Ok("0"))
}

/// The most draws one of the device's indirect multi-draws may hold and still be one command,
/// 0 where they are replayed draw by draw or missing (`multi_draw`): all of them under DirectX 12
/// (`ExecuteIndirect`); on Vulkan up to `maxDrawIndirectCount` with `multiDrawIndirect`
/// (`horizon_hdr::vulkan_multi_draw_limit`), past which wgpu-hal issues one
/// `vkCmdDrawIndexedIndirect` a draw; none under OpenGL and Metal. wgpu reports none of it.
fn native_multi_draw_limit(adapter: &wgpu::Adapter, multi_draw: bool) -> u32 {
    match adapter.get_info().backend {
        _ if !multi_draw => 0,
        wgpu::Backend::Dx12 => u32::MAX,
        #[cfg(not(target_os = "macos"))]
        wgpu::Backend::Vulkan => horizon_hdr::vulkan_multi_draw_limit(adapter).unwrap_or(0),
        _ => 0,
    }
}

/// Where draw `i`'s `DrawIndexedIndirectArgs` sit in an indirect buffer that holds them from
/// draw `base` on: 20 bytes a draw.
fn indirect_offset(i: usize, base: u32) -> u64 {
    (i - base as usize) as u64 * 20
}

/// What a frame writes to its indirect buffer: the byte offset, and the draws whose
/// `DrawIndexedIndirectArgs` (index count, instance count, first index, base vertex, first
/// instance) go there, each where `SectionLists::draw_paged` reads it (`indirect_offset` from
/// draw 0). A frame drawn section by section gives all of its draws, as listed, where it has
/// indirect multi-draws (`multi_draw`; elsewhere each draw is a call of its own). A flat frame
/// gives only the shadow camera's solid draws a `shaders/` pack draws indirectly (`shadow`,
/// `pack_shadow_indirect`), at their base vertices, each turned into instance 0 as the flat
/// list's calls draw theirs, which is what `gl_InstanceID` reads there.
fn indirect_upload(
    draws: &mut [[u32; 5]],
    flat_frame: bool,
    shadow: Option<std::ops::Range<usize>>,
    multi_draw: bool,
) -> Option<(u64, std::ops::Range<usize>)> {
    let range = if flat_frame {
        let range = shadow?;
        for d in &mut draws[range.clone()] {
            d[4] = 0;
        }
        range
    } else if multi_draw && !draws.is_empty() {
        0..draws.len()
    } else {
        return None;
    };
    Some((indirect_offset(range.start, 0), range))
}

/// Whether a frame may use the visibility buffer alongside mesh shaders: visibility
/// resolve only shades mesh pages, so resident far-terrain LOD tiles disable it on mesh
/// frames (keeping hardware mesh shaders active via the color pass).
fn mesh_vis_frame_allowed(mesh_frame: bool, lods_empty: bool) -> bool {
    !mesh_frame || lods_empty
}

/// Indirect draw ranges (`0..solid_draws`) for far-terrain LOD solid draws in a mesh
/// frame, where near-section solid draws are handled by the mesh pipeline and `self.draws`
/// begins with the LOD solid draws. Returns `(opaque_or_all, cutout)` ranges; when
/// `solid_draws == 0`, both ranges are empty.
fn mesh_lod_solid_ranges(
    split_solid: bool,
    opaque_end: usize,
    cutout_start: usize,
    solid_draws: u32,
) -> (std::ops::Range<u32>, std::ops::Range<u32>) {
    if solid_draws == 0 {
        return (0..0, 0..0);
    }
    if split_solid {
        (0..opaque_end as u32, cutout_start as u32..solid_draws)
    } else {
        (0..solid_draws, 0..0)
    }
}

/// On Vulkan and Metal, naga's SPIR-V and MSL writers leave a loop they prove finite without the
/// bound wgpu forces on every loop (`naga::back::bounded_loop`, THIRD_PARTY_NOTICES.md), so the
/// driver's compiler sees its trip count; its HLSL writer still bounds them all.
/// `HORIZON_SHADER_LOOP_PROOFS=0` bounds every loop of every shader again, for A/B checks: read
/// once, before the renderer makes its first pipeline.
fn shader_loop_proofs() {
    static READ: std::sync::Once = std::sync::Once::new();
    READ.call_once(|| {
        if std::env::var("HORIZON_SHADER_LOOP_PROOFS").as_deref() == Ok("0") {
            naga::back::bounded_loop::set_enabled(false);
            log::info!(
                "Horizon renderer: HORIZON_SHADER_LOOP_PROOFS=0: every shader loop keeps wgpu's bound"
            );
        }
    });
}

pub(crate) mod animate;
pub mod api_trial;
mod arena;
pub mod capture;
mod celestial;
mod census;
mod clouds;
pub mod compositor;
pub(crate) mod core_lightmap;
pub(crate) mod core_lines;
pub(crate) mod core_models;
pub(crate) mod core_sky;
pub(crate) mod core_text;
mod core_uniforms;
pub(crate) mod core_water;
mod cull;
mod display_watch;
mod dx12_compiler;
mod end_sky;
pub mod entity_skin;
pub mod external;
mod flat;
mod frame;
mod frame_export;
mod frame_gen;
#[cfg(any(test, feature = "test-support"))]
mod lightmap_test_support;
pub use frame_export::{ExportFrame, FRAME_EXPORT_STALL_TIMEOUT};
pub(crate) mod frame_targets;
mod frustum;
mod gpu_culling;
mod gpu_wait;
mod hdr;
mod hdr_icc;
mod hdr_start;
mod hdr_stats;
pub(crate) mod hud_coverage;
mod in_flight;
mod material_animate;
#[cfg(test)]
mod material_animation_tests;
mod quad_cull;
pub mod safe_start;
pub use hdr::{Calibration as HdrCalibration, Output as HdrOutput};
pub use output::{DisplayReading, EffectiveOutput, FrameConfiguration, FrameRequest};

pub mod block_grid;
pub mod block_light;
mod custom_sky;
mod displace;
mod frame_policy;
pub mod lightning;
mod linear_blend;
pub mod ray_lights;
#[cfg(test)]
use frame_policy::frame_format;
use frame_policy::{frame_configuration, hand_depth_store, horizon_tone_curve, overlay_format};
mod lod;
mod looks;
#[cfg(any(test, feature = "test-support"))]
pub use looks::PartLooks;
mod mod_celestial;
pub mod mod_pipelines;
pub mod native_entity;
mod native_executor;
mod native_material;
mod native_pack;
mod native_pack_async;
pub use native_pack_async::{NativePackData, NativePackOutcome};
mod motion_field;
mod motion_guide;
mod native_post;
use crate::render_slots as native_render;
mod deferred;
mod native_shadow;
mod native_sky;
mod occlusion;
pub use occlusion::Occlusion;
mod oit;
mod oit_features;
pub(crate) mod output;
mod output_apply;
mod pack_atlas;
mod pack_center_depth;
pub mod pack_draw;
mod pack_entities;
mod pack_hand;
mod pack_images;
mod pack_lines;
mod pack_loading;
mod pack_post;
mod pack_primitives;
mod pack_shadow;
mod pack_sky;
mod pack_textures;
pub mod pack_timing;
pub mod pack_uniforms;
mod pack_visibility;
mod pack_weather;
mod pass_timing_api;
mod prepass_tune;
use pass_timing_api::{after_culling_pass, pixel_count, world_pass_after_culling};
mod not_drawn;
pub use not_drawn::NotDrawn;
mod page_runs;
pub mod panorama;
mod readback;
mod resident;
pub(crate) mod reuse;
use reuse::together;
mod rt;
mod screenshot;
pub use screenshot::{PendingScreenshot, ScreenshotSave};
mod screenshot_readback;
mod setup;
mod shadow_lists;
#[doc(hidden)]
pub mod stars;
mod static_block_entities;
mod surface_setup;
use surface_setup::{AdapterChoice, AdapterFailure, open_adapter, pick_adapter, set_up_surface};
mod off_page;
use off_page::move_off_page;
pub mod submit;
mod sunrise_fan;
mod timing;
pub mod translucency;
pub(crate) mod upload;
mod upload_retry;
use upload_retry::UploadRetries;
pub mod cube_capture;
mod view;
mod view_sections;
mod visbuffer;
mod water_mirror;
mod wgsl_prefix;
mod world_features;
mod world_handover;
mod world_oit;
mod world_post;
pub mod world_primitives;
mod world_views;
pub mod world_warp;
pub use world_warp::WorldWarp;

/// A section's instance: its camera-relative origin and, in `w`, the step of
/// its fixed-point UVs (`terrain.wgsl`'s `terrain_uv`).
/// The world pass again after occlusion culling's test: it loads both
/// targets (phase 2 draws over phase 1, reading the test's results).
/// `LevelRenderer.addSkyPass`: fluids and camera effects block the sky pass.
/// The fog colour and distances of the renderer's `Globals` (`fog_color`; `fog`: the
/// environment's start and end, the render distance's start and end): what terrain.wgsl's
/// `apply_fog` mixes, and what a shader pack that fogs its stages itself reads
/// (`Frame.fog_environment`, `fog_render`).
pub(crate) fn fog_uniform(frame: &Frame) -> ([f32; 4], [f32; 4]) {
    if let Some(f) = frame.fog {
        (
            f.color,
            [
                f.environmental_start,
                f.environmental_end,
                f.render_distance_start,
                f.render_distance_end,
            ],
        )
    } else if frame.underwater {
        (
            [
                frame.water_fog[0],
                frame.water_fog[1],
                frame.water_fog[2],
                1.0,
            ],
            [-8.0, 96.0, -8.0, 96.0],
        )
    } else {
        let d = frame.distance;
        (
            [
                frame.sky.fog_color[0],
                frame.sky.fog_color[1],
                frame.sky.fog_color[2],
                1.0,
            ],
            // FogRenderer: render-distance fog starts at max(d - 16, 0)... d.
            {
                let (start, end) = frame.environment_fog.unwrap_or((f32::MAX, f32::MAX));
                [start, end, (d - d.min(64.0) * 0.25).max(0.0), d]
            },
        )
    }
}

fn sky_open(frame: &Frame) -> bool {
    !frame.sky_blocked
}

/// The Overworld-style sky (disc, sunset, stars, void) draws this frame.
fn sky_visible(frame: &Frame) -> bool {
    !frame.title && frame.skybox && sky_open(frame)
}

/// The End during the dragon fight, whose world fog leaves out vanilla's sky: a shader pack's
/// `gbuffers_skybasic` still draws a fan around the horizon (`pack_sky`), as our probe packs read
/// it in Iris 1.11.7.
fn end_fog_sky(frame: &Frame) -> bool {
    !frame.title && frame.end_sky && frame.boss_world_fog
}

/// The vanilla-equivalent celestial parts the renderer leaves out for a mod-owned dimension.
/// A shader pack's own replacement sky remains responsible for its custom output.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CelestialVisibility {
    pub hide_sun: bool,
    pub hide_moon: bool,
    pub hide_sunrise: bool,
}

/// The world pass's part that draws a shader pack's solid terrain: the world's colour and
/// depth loaded, and its `surface` target, cleared on the first of these passes, with its
/// `albedo` target where the pack has one (`[material] surface_albedo`). The translucent terrain's
/// pass is the same with the translucent surface as `surface` (`[material] translucent_surface`).
fn surface_pass<'e>(
    encoder: &'e mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    surface: &wgpu::TextureView,
    albedo: Option<&wgpu::TextureView>,
    depth: &wgpu::TextureView,
    clear_surface: bool,
    clear_albedo: bool,
    timestamp_writes: Option<wgpu::RenderPassTimestampWrites<'_>>,
) -> wgpu::RenderPass<'e> {
    let keep = |load| wgpu::Operations {
        load,
        store: wgpu::StoreOp::Store,
    };
    let pack_load = |clear| {
        if clear {
            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
        } else {
            wgpu::LoadOp::Load
        }
    };
    let mut targets = vec![
        Some(wgpu::RenderPassColorAttachment {
            view,
            resolve_target: None,
            depth_slice: None,
            ops: keep(wgpu::LoadOp::Load),
        }),
        Some(wgpu::RenderPassColorAttachment {
            view: surface,
            resolve_target: None,
            depth_slice: None,
            ops: keep(pack_load(clear_surface)),
        }),
    ];
    if let Some(albedo) = albedo {
        targets.push(Some(wgpu::RenderPassColorAttachment {
            view: albedo,
            resolve_target: None,
            depth_slice: None,
            ops: keep(pack_load(clear_albedo)),
        }));
    }
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("Horizon world, pack terrain"),
        timestamp_writes,
        color_attachments: &targets,
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: depth,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: None,
        }),
        ..Default::default()
    })
}
/// The point a `shaders/` pack's terrain is drawn relative to: the camera with the fraction of
/// each coordinate rounded to the nearest 1/65536 block. Read back with a probe pack of ours,
/// Iris 1.11.7's terrain `gl_Vertex` is the block's position minus this, for cameras from 13
/// to 40000 blocks out (#8464); `cameraPosition` and the matrices keep the exact camera. Off by
/// up to 2^-17 blocks, a fragment on a texel boundary of the shadow map reads the other texel.
fn pack_terrain_camera(camera: DVec3) -> DVec3 {
    let whole = camera.floor();
    whole + ((camera - whole) * 65536.0).round() / 65536.0
}
/// A new value for `Renderer::block_entity_revision`.
fn next_block_entity_revision() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Globals {
    view_proj: [[f32; 4]; 4],
    fog_color: [f32; 4],
    fog: [f32; 4],
    sky_color: [f32; 4],
    misc: [f32; 4],
    inverse_view: [[f32; 4]; 4],
    sunrise: [f32; 4],
    sun: [f32; 4],
    /// x: sky fog end, y: cloud fog end, z: dark disc (camera below the horizon),
    /// w: the glint strength (`GlintAlpha`).
    fog_ends: [f32; 4],
    /// Atlas rects (u0, v0, width, height) of end_sky.png and end_portal.png.
    end_portal_sprites: [[f32; 4]; 2],
    /// x: vanilla's `GameTime` uniform; y: nether cardinal lighting; z: how many
    /// `dynamic_lights` are set; w: the glint scroll clock (`Glint::scroll_ticks`).
    time: [f32; 4],
    /// Atlas rect of a destroy stage (entity.wgsl takes only its size: every stage's is the same,
    /// and each crack carries its own stage's origin).
    crumbling_sprite: [f32; 4],
    /// Framebuffer size, selection stroke width, perspective layering scale.
    outline_params: [f32; 4],
    /// Horizon Extras' dynamic lights: camera-relative position and level (`dynamic_light`).
    dynamic_lights: [[f32; 4]; crate::dynamic_light::MAX],
    colored_lights: [crate::dynamic_light::Colored; crate::dynamic_light::MAX],
    colored_count: [u32; 4],
    emissive_layers: [[u32; 4]; crate::native_emissive::MAX],
    emissive_count: [u32; 4],
    /// The sunrise fan's triangles as the sky shader tests them (`sunrise_fan::normals`).
    sunrise_fan: [[f32; 4]; 2 * sunrise_fan::TRIANGLES],
    /// x: `Options.textureFiltering` (0 none, 1 RGSS, 2 anisotropic); y: the sprite arrays' width;
    /// z: the mip level at which a sprite is one texel, when the views reach it, else 0;
    /// w: `log2(y)` for `terrain.wgsl`'s `rotated_grid` and `sample_nearest`.
    filtering: [f32; 4],
    /// x and y unused; z 1 with HDR output on; w the world's writers write light (terrain.wgsl).
    hdr_light: [f32; 4],
    /// The display's headroom, an unused lane, world/look and debug (`Hdr::draw_params`).
    hdr_settings: [f32; 4],
    /// The camera-relative eye fog is measured from: zero but in a mod's world view.
    view_origin: [f32; 4],
    /// A mod's world view's own (`world_views::ViewCamera`), zero outside one: x -1 when it is
    /// mirrored, else 1; y the clip-space depth its entities come forward; z 1 with a clip plane.
    world_view: [f32; 4],
    /// The world warp (`world_warp::WorldWarp::uniform`): `[0].x` 1 with one, `[1]` its
    /// parameters; zero draws the world flat.
    world_warp: world_warp::WarpUniform,
}
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct StaticEntityUniform {
    camera_block: [i32; 4],
    camera_fraction: [f32; 4],
}
struct GpuStaticEntitySection {
    buffer: wgpu::Buffer,
    origin_buffer: wgpu::Buffer,
    origin: Option<[i32; 3]>,
    capacity: u64,
    revision: u64,
    vertices: u32,
    blended: bool,
}
const STATIC_ENTITY_POOL_MAX_BYTES: u64 = 16 << 20;
const STATIC_ENTITY_POOL_MAX_ORIGINS: usize = 256;
#[derive(Default)]
struct StaticEntityBufferPool {
    vertices: Vec<(u64, wgpu::Buffer)>,
    origins: Vec<wgpu::Buffer>,
    pooled_vertex_bytes: u64,
}
impl StaticEntityBufferPool {
    fn take_vertex(&mut self, needed: u64) -> Option<(u64, wgpu::Buffer)> {
        let max_cap = needed.saturating_mul(4);
        let best = self
            .vertices
            .iter()
            .enumerate()
            .filter(|(_, (cap, _))| *cap >= needed && *cap <= max_cap)
            .min_by_key(|(_, (cap, _))| *cap)
            .map(|(idx, _)| idx)?;
        let (cap, buffer) = self.vertices.swap_remove(best);
        let bytes = cap.saturating_mul(std::mem::size_of::<Vertex>() as u64);
        self.pooled_vertex_bytes = self.pooled_vertex_bytes.saturating_sub(bytes);
        Some((cap, buffer))
    }
    fn put_vertex(&mut self, capacity: u64, buffer: wgpu::Buffer) {
        let bytes = capacity.saturating_mul(std::mem::size_of::<Vertex>() as u64);
        if self.pooled_vertex_bytes.saturating_add(bytes) <= STATIC_ENTITY_POOL_MAX_BYTES {
            self.pooled_vertex_bytes += bytes;
            self.vertices.push((capacity, buffer));
        }
    }
    fn take_origin(&mut self) -> Option<wgpu::Buffer> {
        self.origins.pop()
    }
    fn put_origin(&mut self, buffer: wgpu::Buffer) {
        if self.origins.len() < STATIC_ENTITY_POOL_MAX_ORIGINS {
            self.origins.push(buffer);
        }
    }
    fn clear(&mut self) {
        self.vertices.clear();
        self.origins.clear();
        self.pooled_vertex_bytes = 0;
    }
    fn shrink_to_fit(&mut self) {
        self.vertices.shrink_to_fit();
        self.origins.shrink_to_fit();
    }
}
pub type SectionKey = (i32, i32, i32);
/// What `Renderer::section_columns` answers with.
pub struct SectionColumns {
    /// The camera's column.
    pub center: (i32, i32),
    /// The render distance in chunks.
    pub radius: i32,
    /// The columns with a mesh, and whether one of their sections was in view.
    pub meshed: crate::fast_hash::FxHashMap<(i32, i32), bool>,
}
/// What a section's mesh brings with it besides its quads (`Renderer::upload`): placed with
/// the mesh.
struct MeshFacts<'a> {
    visibility: u64,
    block_entities: &'a [([i32; 3], u32)],
    lights: &'a [([i32; 3], u32)],
    bounds: Option<[glam::Vec3; 2]>,
    /// It has no quads at all: that is its mesh.
    empty: bool,
    deferred: bool,
}
impl<'a> MeshFacts<'a> {
    fn of(mesh: &'a SectionMesh) -> Self {
        Self {
            visibility: mesh.visibility,
            block_entities: &mesh.block_entities,
            lights: &mesh.lights,
            bounds: mesh.bounds,
            empty: mesh.solid.is_empty() && mesh.translucent.is_empty(),
            deferred: mesh.deferred,
        }
    }
}
/// The water mirror's targets: the world as a camera mirrored about the water plane sees
/// it, at half or full resolution (`[reflection] scale`; the material stage's `reflection`).
struct MirrorTarget {
    size: [u32; 2],
    color: wgpu::TextureView,
    depth: wgpu::TextureView,
}
struct SectionGpu {
    /// Arena page and first vertex of its solid quads, and after them its
    /// translucent quads unless those have an arena of their own; (0, 0),
    /// unused, when that leaves it no quads in `arena`.
    page: u32,
    start: u64,
    /// The page and first vertex of its translucent quads: in
    /// `translucent_arena` when there is one, else after the solid quads.
    /// Unused without translucent quads.
    translucent_at: (u32, u64),
    solid: u32,
    /// Slots its solid quads take in `arena`: four vertices each, or in the compact layout
    /// (`packed`, `mesher::packed`) a record each and the vertices of those without one.
    solid_slots: u64,
    packed: bool,
    /// Its records are a far tile's (`lod::packed`), not a section's: the two
    /// layouts are told apart by the base vertex its draws use.
    packed_far: bool,
    /// Its records are the 12-byte ones (`mesher::narrow`), told apart the same way.
    narrow: bool,
    /// Where the solid quads' buckets by facing side end (`mesher::Sides`).
    sides: Sides,
    translucent: u32,
    /// Arena slots of its translucent range: its vertices, or their records
    /// (`translucent_packed`).
    translucent_slots: u64,
    translucent_packed: bool,
    /// Whether any translucent quad in this section uses a sprite with alpha > 252
    /// (`> 0.99`, OIT's `OIT_FULLY_OPAQUE_ALPHA` threshold).
    has_opaque_translucent: bool,
    sort: translucency::SortState,
    sorted_indices: Option<(u32, u64)>,
    /// Its id for flat draws (`flat::Flat::add`), when they are on.
    flat_id: Option<u32>,
    /// Its record's id in GPU culling's table (`gpu_culling::Records`), while
    /// that is on and it has solid quads.
    gpu_id: Option<u32>,
    /// Its record is `FADING` (GPU culling on): the CPU draws its solid quads
    /// while its instance carries a fade (`drawn_faded`), and GPU culling's
    /// pass leaves it out.
    gpu_fading: bool,
    /// First upload in this column's lifetime, also kept by key for empty
    /// sections and remeshes. Visible draws already have the resident slot.
    uploaded: Option<Instant>,
    /// When it came in over the far terrain it replaces (drawn whole at once,
    /// `fade`): a section new where far tiles are drawn, which skips vanilla's
    /// fade-in. Meshed again, it stays as it was.
    fading: Option<std::time::Instant>,
    /// When it began to fade out, its column gone over far terrain that
    /// stays behind it (`Renderer::leave_section`); released once it has.
    leaving: Option<std::time::Instant>,
    /// Animated sprite layers present in this section.
    animated_layers: Box<[u16]>,
    /// Its solid then its translucent quads' looks, one a quad, when it was uploaded while the
    /// ray scene keeps them (`Renderer::ray_looks`): the scene writes them with a part's BLAS.
    /// Replaced only by its next mesh.
    ray_looks: [Box<[crate::mesher::QuadLook]>; 2],
}
/// Extracts the animated sprite layers present in a section mesh. Meshing
/// records the distinct layers, so uploading does not rescan every vertex.
pub(crate) fn collect_animated_layers(
    mesh: &SectionMesh,
    is_animated: impl Fn(u16) -> bool,
) -> Box<[u16]> {
    mesh.sprite_layers
        .iter()
        .copied()
        .filter(|&layer| is_animated(layer))
        .collect()
}

impl SectionGpu {
    /// Its fade code this frame: 0, drawn whole, or `lod::HELD` (whole, in
    /// front of far terrain) while it leaves (`leaving`) or its column has left
    /// the render distance and far terrain is coming in under it (`retiring`).
    /// A near section never dithers over far terrain: the holes of its pattern
    /// showed its own inside (cave walls, the stone under the grass), nearer
    /// than the tile behind, an x-ray of each column coming in or going out.
    /// It comes in whole over the tile it replaces, which stays behind it until
    /// `fading` is `lod::FADE` old, and leaves whole after as long.
    fn fade(&self, retiring: bool) -> u32 {
        if self.leaving.is_some() || retiring {
            lod::HELD
        } else {
            0
        }
    }
    /// Its vertices in `arena`, and in `translucent_arena` when `split` (there
    /// is one): (page, first vertex, vertices) of each.
    fn vertex_ranges(&self, split: bool) -> (Option<(u32, u64, u64)>, Option<(u32, u64, u64)>) {
        if !split {
            let vertices = self.solid_slots + self.translucent_slots;
            return (Some((self.page, self.start, vertices)), None);
        }
        let (page, start) = self.translucent_at;
        (
            (self.solid > 0).then_some((self.page, self.start, self.solid_slots)),
            (self.translucent > 0).then_some((page, start, self.translucent_slots)),
        )
    }
    /// The base vertex of its translucent draws: index `4 * q + corner` on from it is a
    /// corner of quad `q` (the quad indices, sorted or not), in vertices or in records
    /// (`fluid_records::RECORD_BASE`, three a slot).
    fn translucent_base(&self) -> u32 {
        let start = self.translucent_at.1 as u32;
        if self.translucent_packed {
            crate::mesher::fluid_records::RECORD_BASE + 12 * start
        } else {
            start
        }
    }
    /// Whether GPU culling keeps a record of it at `key` while it is on (`gpu_id`):
    /// it has solid quads, in one of the level's `sections`, which the pass's
    /// tables span.
    fn gpu_recorded(&self, key: SectionKey, sections: usize) -> bool {
        self.solid > 0 && (0..sections as i32).contains(&key.1)
    }
    /// The base vertex of its solid draws: quad `q`'s corners are `base + 4 * q` on (the
    /// quad indices). In a compact layout they name its record's slot past
    /// `PACKED_BASE`, or past `FAR_BASE` for a far tile's records, which is how
    /// terrain.wgsl's `section_corner` tells the two apart.
    fn solid_base(&self) -> u32 {
        if !self.packed {
            return self.start as u32;
        }
        if self.narrow {
            let base = if self.packed_far {
                crate::lod::packed::FAR_NARROW_BASE
            } else {
                narrow::NARROW_BASE
            };
            return base + 8 * self.start as u32;
        }
        let base = if self.packed_far {
            crate::lod::packed::FAR_BASE
        } else {
            packed::PACKED_BASE
        };
        base + 4 * self.start as u32
    }
    /// GPU culling's record of it at `key`, its quads within `bounds`
    /// (`SectionMesh::bounds`) and in their buckets by facing side (`sides`),
    /// `FADING` while it fades (`gpu_fading`).
    fn record(&self, key: SectionKey, bounds: Option<[Vec3; 2]>) -> gpu_culling::Record {
        let boxed = gpu_culling::rounded_box(bounds);
        gpu_culling::Record::new(
            key,
            self.page,
            u64::from(self.solid_base()),
            self.solid,
            boxed,
        )
        .facing(&self.sides)
        .fading(self.gpu_fading)
    }
    /// Whether GPU frames' walk lists it within the render distance
    /// (`Resident::walk`): its mark. Its translucent quads are the CPU's, or
    /// GPU culling can have no record of it, which holds whether GPU culling is
    /// on or not; or, while it is, its solid quads are the CPU's while it fades
    /// (`gpu_fading`).
    fn listed(&self, key: SectionKey, sections: usize) -> bool {
        self.translucent > 0 || !self.gpu_recorded(key, sections) || self.gpu_fading
    }
    /// Whether GPU culling draws its solid quads in a GPU frame, `near`: its
    /// column within the render distance.
    fn gpu_draws_solid(&self, near: bool) -> bool {
        near && self.gpu_id.is_some() && !self.gpu_fading
    }
    /// Whether frames draw it faded at `f.now`: its instance, as the instance
    /// loop makes it (`section_instance` with its `fade` and its vanilla
    /// visibility), is not a whole section's. As time goes on a fade only ends:
    /// once false, this stays false until the section is meshed again, leaves,
    /// is held (`lod_retiring`), or the chunk fade-in time changes.
    fn drawn_faded(&self, key: SectionKey, f: FadeInputs<'_>) -> bool {
        let fade = self.fade(f.retiring.contains(&key));
        let visibility = section_visibility(f.uploaded.get(&key), f.fade_ms, f.now);
        section_instance([0.0; 3], fade, visibility)[3].to_bits()
            != section_instance([0.0; 3], 0, 1.0)[3].to_bits()
    }
    /// When its fade is over at the latest (`drawn_faded`): the end of
    /// vanilla's fade-in (its first upload and `f.fade_ms`; one coming in over
    /// far terrain is whole at once, `fade`). None while it leaves or is held,
    /// which ends only when it goes or is meshed again, and without a fade-in.
    fn fade_end(&self, key: SectionKey, f: FadeInputs<'_>) -> Option<Instant> {
        if self.leaving.is_some() || f.retiring.contains(&key) {
            return None;
        }
        let vanilla = f.uploaded.get(&key).filter(|_| f.fade_ms > 0);
        vanilla.map(|&t| t + std::time::Duration::from_millis(f.fade_ms))
    }
}
/// Which of a mesh's ranges `move_off_page` moves: what it holds in the section
/// arena (`split`: its solid quads alone, `SectionGpu::vertex_ranges`), its
/// translucent quads in `translucent_arena`, or its sorted indices.
#[derive(Clone, Copy)]
enum Part {
    Section { split: bool },
    Translucent,
    Indices,
}
impl Part {
    /// (page, first vertex or index, count), as the release paths free it.
    fn of(self, s: &SectionGpu) -> Option<(u32, u64, u64)> {
        match self {
            Self::Section { split } => s.vertex_ranges(split).0,
            Self::Translucent => s.vertex_ranges(true).1,
            Self::Indices => s
                .sorted_indices
                .map(|(page, at)| (page, at, u64::from(s.translucent) * 6)),
        }
    }
    /// Points the mesh where its range moved.
    fn set(self, s: &mut SectionGpu, to: (u32, u64)) {
        match self {
            Self::Section { split } => {
                (s.page, s.start) = to;
                if !split {
                    // Its translucent quads came along, after the solid ones.
                    s.translucent_at = (to.0, to.1 + s.solid_slots);
                }
            }
            Self::Translucent => s.translucent_at = to,
            Self::Indices => s.sorted_indices = Some(to),
        }
    }
}
/// Starts moving a page far larger than its ranges in use (`pick`:
/// `Arena::oversized` for `Renderer::shrink_translucent`'s large pages,
/// `Arena::settled_oversized` for `Renderer::compact_arena`'s section pages) into
/// a new page of the size they get (`Arena::open_page`): the page closes and
/// `move_off_page` empties it. None: no page to shrink. False, and nothing changes: no video memory for
/// the new page, or a range there without its mesh in `meshes`, which would keep
/// the page from ever emptying. `loose`: (page, length) of a range no mesh holds that
/// the caller moves itself (`Renderer::shared_quads`).
fn begin_shrink<'a>(
    arena: &mut arena::Arena,
    device: &wgpu::Device,
    meshes: impl Iterator<Item = &'a mut SectionGpu>,
    part: Part,
    loose: Option<(u32, u64)>,
    pick: fn(&arena::Arena) -> Option<(u32, u64)>,
) -> Option<bool> {
    let (page, capacity) = pick(arena)?;
    let held: u64 = meshes
        .filter_map(|s| part.of(s).map(|(page, _, n)| (page, n)))
        .chain(loose)
        .filter(|r| r.0 == page)
        .map(|(_, n)| arena::Arena::span(n))
        .sum();
    debug_assert_eq!(held, arena.used(page), "a range in use without its mesh");
    if held != arena.used(page) || !arena.open_page(device, capacity) {
        return Some(false);
    }
    arena.close(page);
    Some(true)
}
/// GPU culling's flag (`SectionGpu::gpu_fading`) for its recorded section `s`
/// at `key`, decided at `f.now`: whether it draws faded (`drawn_faded`), and if
/// time ends that, its end waited for in `fades` (`fade_end`).
fn decide_fade(
    s: &SectionGpu,
    key: SectionKey,
    fades: &mut gpu_culling::Fades,
    f: FadeInputs<'_>,
) -> bool {
    let fading = s.drawn_faded(key, f);
    if let Some(end) = s.fade_end(key, f).filter(|_| fading) {
        fades.push(end, key);
    }
    fading
}
/// GPU culling: the section at `key` began to fade out over far terrain
/// (`Renderer::leave_section`), or is held while far terrain comes in
/// (`Renderer::lod_retiring`). It draws faded until it goes or is meshed again,
/// so its record is flagged and the CPU draws it, with no end to wait for.
fn hold_fading(
    sections: &mut resident::Resident<SectionGpu>,
    records: &mut gpu_culling::Records,
    key: SectionKey,
) {
    let Some(s) = sections.find_mut(key).filter(|s| !s.gpu_fading) else {
        return;
    };
    let Some(id) = s.gpu_id else {
        return;
    };
    s.gpu_fading = true;
    records.set_fading(id, true);
    sections.set_marked(key, true);
}
/// GPU culling switched off (`Renderer::set_gpu_culling`): no section keeps a
/// record or a flag, and those it flagged get back the walk marks they have
/// while it is off (`SectionGpu::listed`). `rows`: the level's sections.
fn forget_records(sections: &mut resident::Resident<SectionGpu>, rows: usize) {
    let mut marks = Vec::new();
    for (key, s, _) in sections.iter_mut() {
        s.gpu_id = None;
        if std::mem::take(&mut s.gpu_fading) {
            marks.push((key, s.listed(key, rows)));
        }
    }
    for (key, marked) in marks {
        sections.set_marked(key, marked);
    }
}
/// GPU culling's fading sections brought up to `f.now`, before a frame's gate
/// and `prepare`: every recorded section anew when the flags were decided with
/// another chunk fade-in time (GPU culling just switched on, or Video Settings
/// changed it), else those whose fade was due to end, handed back to the GPU if
/// whole by then. A section's record (`FADING`) and its walk mark follow its
/// `gpu_fading`. `rows`: the level's sections.
fn mark_fades(
    sections: &mut resident::Resident<SectionGpu>,
    records: &mut gpu_culling::Records,
    fades: &mut gpu_culling::Fades,
    rows: usize,
    f: FadeInputs<'_>,
) {
    let mut marks = Vec::new();
    if fades.fade_ms != Some(f.fade_ms) {
        fades.clear();
        fades.fade_ms = Some(f.fade_ms);
        for (key, s, _) in sections.iter_mut() {
            let Some(id) = s.gpu_id else {
                continue;
            };
            let fading = decide_fade(s, key, fades, f);
            if fading != s.gpu_fading {
                s.gpu_fading = fading;
                records.set_fading(id, fading);
                marks.push((key, s.listed(key, rows)));
            }
        }
    } else {
        while let Some(key) = fades.pop_due(f.now) {
            // Gone since, or no longer flagged.
            let Some(s) = sections.find_mut(key).filter(|s| s.gpu_fading) else {
                continue;
            };
            // Still fading: meshed again since, with its own end waited for
            // (`decide_fade`), or leaving or held, with none.
            if s.drawn_faded(key, f) {
                continue;
            }
            s.gpu_fading = false;
            records.set_fading(s.gpu_id.expect("flagged sections have records"), false);
            marks.push((key, s.listed(key, rows)));
        }
    }
    for (key, marked) in marks {
        sections.set_marked(key, marked);
    }
}
/// Line segments the hit outline can hold.
const MAX_OUTLINE_EDGES: u64 = 256;
/// Staging buffer size for section meshes: a frame of uploads while
/// exploring fits in a few.
const SECTION_UPLOAD_CHUNK: u64 = 4 << 20;
/// Section copies are submitted early past this many staged bytes, which
/// bounds the staging memory frames that are not drawn can hold.
const SECTION_COPY_LIMIT: u64 = 64 << 20;
/// What compaction copies in a frame, `compact_arena` first and
/// `shrink_translucent` with what it left, and a range more where a call's
/// first is larger (`move_off_page`): a page empties over a few frames, with
/// no hitch.
const COMPACT_BUDGET: u64 = 32 << 20;
/// Arena compaction may reclaim below-half-free pages this long after terrain
/// last arrived; large translucent pages also start to shrink then. Retry a
/// failed shrink after `SHRINK_RETRY`.
/// `Renderer::remove_columns` filters each store once rather than looking up every
/// section key from this many keys, or from as many as there are resident sections.
const BULK_REMOVAL_KEYS: usize = 256;
const SHRINK_SETTLE: std::time::Duration = std::time::Duration::from_secs(1);
const SHRINK_RETRY: std::time::Duration = std::time::Duration::from_secs(5);
/// Not before then may settled-view arena compaction or translucent shrinking start.
#[derive(Default)]
struct ShrinkGate(Option<Instant>);
impl ShrinkGate {
    /// Not before `wait` from `now`, nor before an earlier wait is over.
    fn wait(&mut self, now: Instant, wait: std::time::Duration) {
        self.0 = self.0.max(Some(now + wait));
    }
    /// New section meshes can still grow the arenas; edits to resident sections cannot.
    fn mesh_arrived(&mut self, now: Instant, was_resident: bool) {
        if !was_resident {
            self.wait(now, SHRINK_SETTLE);
        }
    }
    /// Whether one may start now: the waits are over, and `compact_arena` copied
    /// nothing this frame (it `left` the whole budget).
    fn may_start(&self, now: Instant, left: u64) -> bool {
        left == COMPACT_BUDGET && self.0.is_none_or(|at| now >= at)
    }
}

/// Vanilla's `GlobalSettingsUniform.update` uses signed remainder. GUI packs
/// such as GameUI encode screen state in negative `GameTime` values.
pub fn shader_game_time(game_time: i64, partial: f32) -> f32 {
    ((game_time % 24_000) as f32 + partial) / 24_000.0
}

pub struct Frame<'a> {
    pub camera: DVec3,
    pub yaw: f32,
    pub pitch: f32,
    pub fov_degrees: f32,
    /// The camera entity's eye and view rotation (yaw, pitch): the camera's own except in a
    /// third-person view.
    pub eye: DVec3,
    pub eye_rotation: [f32; 2],
    /// The camera is the entity's eye: no third-person view.
    pub first_person: bool,
    /// The `GameRenderer.bobHurt`/`bobView` pose multiplied into the
    /// projection (`crate::camera::bob_matrix`).
    pub bob: Mat4,
    /// The spinning effect multiplied into the level's projection only
    /// (`crate::camera::spinning_effect_matrix`), not the hand's.
    pub spin: Mat4,
    pub sky: Sky,
    /// Vanilla celestial parts hidden by the active dimension's mod-owned sky settings.
    pub celestial_visibility: CelestialVisibility,
    /// Block edits and chunk membership that can change the shader pack's shadow map.
    pub shadow_scene_revision: (u64, u64),
    /// Opt-in reuse of the shader pack's last shadow map when the key still matches
    /// (`horizon-graphics.txt` `shadowCache`; off by default).
    pub shadow_cache: bool,
    /// Render distance in blocks (fog end).
    pub distance: f32,
    /// Full-detail terrain distance in blocks; distant LODs bypass the cave graph.
    pub detail_distance: f32,
    /// How the world shaders bend the world before projecting it (`world_warp`); `None`
    /// draws it flat. Culling bends what it tests the same way.
    pub world_warp: Option<WorldWarp>,
    /// `Camera.depthFar`: the far plane (`crate::camera::depth_far`).
    pub depth_far: f32,
    pub underwater: bool,
    /// The y of the horizontal water plane around the camera, in world blocks, while one
    /// of Horizon's own packs reads the water mirror (`Game::water_plane`,
    /// `Renderer::wants_water_plane`).
    pub water_plane: Option<f32>,
    /// Skip sections the camera cannot see through open faces (vanilla's
    /// occlusion graph; off in spectator-like views inside blocks).
    pub cave_culling: bool,
    /// Title screen: only the dedicated panorama cube map and the HUD.
    pub title: bool,
    /// Present the HUD and screens over black, without a world or a panorama.
    pub gui_only: bool,
    /// Lava, powder snow, blindness, darkness or a boss bar's world fog leaves out the sky pass
    /// (`fog::sky_pass_skipped`).
    pub sky_blocked: bool,
    /// Dimensions without a skybox (the Nether) clear to the fog colour.
    pub skybox: bool,
    /// The End: clear to black and draw the resident sky box behind the world.
    pub end_sky: bool,
    /// End sky atlas bounds (u0, v0, u1, v1); absent when the sprite is missing.
    pub end_sky_sprite: Option<[f32; 4]>,
    /// A boss bar makes world fog (`BossHealthOverlay.shouldCreateWorldFog`: the Ender Dragon's).
    pub boss_world_fog: bool,
    /// Environmental fog start/end (Nether 10..96), if any.
    pub environment_fog: Option<(f32, f32)>,
    pub water_fog: [f32; 3],
    /// `FogRenderer.setupFog` result; replaces the underwater/environment fields when set.
    pub fog: Option<crate::fog::FogData>,
    /// Camera eye below the horizon height and not under water (`shouldRenderDarkDisc`).
    pub dark_disc: bool,
    /// The hit block outline as line segments (from, to) in world space.
    pub outline: Vec<[f64; 6]>,
    /// `BlockOutlineRenderState.isTranslucent`: draw after translucent terrain.
    pub outline_after_terrain: bool,
    /// `BlockOutlineRenderState.highContrast`: a thick black outline under a bright one.
    pub outline_high_contrast: bool,
    /// The outline, hurt overlay and glint colours a crate above set (`horizon_hooks::look`).
    pub look: horizon_hooks::look::Frame,
    /// `lines` with a colour and pixel width (`gizmos::camera_relative`):
    /// the fishing line and debug gizmos, depth tested, then gizmos drawn
    /// over everything.
    pub debug_lines: &'a [[f32; 8]],
    pub debug_lines_on_top: &'a [[f32; 8]],
    /// `DebugCrosshairRenderer`'s axes, camera relative like `debug_lines`:
    /// drawn after the hand at its projection, without the bob or fog.
    pub debug_crosshair: &'a [[f32; 8]],
    pub hud: &'a HudBatch,
    /// `GlintAlpha` (accessibility Glint Strength); the entity shader uses it
    /// for held/world items, independent of what the HUD batch last drew.
    pub glint_alpha: f32,
    /// The glint scroll clock (`Glint::scroll_ticks`): entity.wgsl's
    /// `ARMOR_ENTITY_GLINT_TEXTURING` phase.
    pub glint_ticks: f32,
    /// CardinalLighting.Type.NETHER, otherwise DEFAULT.
    pub nether_lighting: bool,
    /// Camera-relative entity geometry textured from the shared atlas. Particle quads the game
    /// handed over as records (`Renderer::stage_particle_quads`) are not in it.
    pub entities: &'a [Vertex],
    /// Per-section cacheable block-entity models. Positions are section-local.
    pub static_block_entities: &'a [StaticSectionSnapshot],
    /// Sections currently intersecting the coarse camera frustum.
    pub visible_static_block_entity_sections: &'a [[i32; 3]],
    /// Cache work for this frame, reported in bench summaries.
    pub static_block_entity_stats: StaticCacheFrameStats,
    /// Which entity `entities`' vertices belong to: (first vertex, entity id), each run up
    /// to the next; id 0 for none. Frame generation follows these entities' own motion.
    pub entity_motion: &'a [(u32, u64)],
    /// For each mark of `entity_motion`, the GPU-posed vertex count at it (`skin`'s
    /// `vertices`): where that entity's posed vertices start. A shader pack's `at_velocity`
    /// matches both parts of an entity with last frame's.
    pub entity_motion_posed: &'a [u32],
    /// The glowing entities' silhouettes in their team colours (`OutlineBufferSource`),
    /// outlined through walls after the hand.
    pub glowing: &'a [Vertex],
    /// Runs of `entities` by entity, while a shader pack draws them (`pack_draw::EntitySpan`).
    pub entity_spans: &'a [pack_draw::EntitySpan],
    /// Ordinary entity models posed on the GPU (`entity_skin`), drawn before `entities`'
    /// ordinary ones; only when `Renderer::skins_entities` said so.
    pub skin: Option<&'a entity_skin::SkinFrame>,
    pub weather: &'a [crate::weather::Vertex],
    pub weather_time: crate::weather::Time,
    /// Horizon Extras' dynamic lights, nearest first (`dynamic_light::select`); empty when off.
    pub dynamic_lights: &'a [[f32; 4]],
    pub colored_lights: &'a [crate::dynamic_light::Colored],
    pub emissive_layers: &'a [[u32; 4]],
    /// Cloud mesh inputs; geometry and GPU storage are retained by the renderer.
    pub clouds: Option<crate::clouds::Input<'a>>,
    /// Retained lightning bolts, drawn before the other additive entities.
    pub lightning: lightning::Input<'a>,
    /// Additive translucent geometry after lightning (dragon rays).
    pub additive: &'a [Vertex],
    /// Name tags over everything, without depth (`TEXT_SEE_THROUGH`).
    pub see_through: &'a [Vertex],
    /// Native mods' lines, boxes, beams and text (`native_world_primitives`), drawn at the end
    /// of the world pass, before the first-person hand.
    pub world_primitives: world_primitives::Batch<'a>,
    /// Opaque entity quads only a native pack's shadow pass draws (the local player in first
    /// person).
    pub shadow_only: &'a [Vertex],
    /// Camera-relative sun and moon, or the animated End flash (additive,
    /// behind everything and after the resident End sky box).
    pub celestial: &'a [Vertex],
    /// The stars, drawn from their static buffer after the sun and moon:
    /// the sky's rotation (camera-relative world from star space) and the
    /// star brightness.
    pub stars: Option<(Mat4, f32)>,
    /// First-person hand and held item, drawn after clearing depth.
    pub hand: &'a [Vertex],
    /// Where the arm and each held item start in `hand` (first vertex), with the
    /// `currentRenderedItemId` a shader pack's `gbuffers_hand` reads for them.
    pub hand_items: &'a [(u32, i32)],
    /// `CameraRenderState.hudFov`: the hand's own field of view
    /// (`GameRenderer.render3dHud`).
    pub hand_fov_degrees: f32,
    /// Full-screen camera effects drawn over the world and hand, under the HUD.
    pub screen: &'a [crate::screen_effects::ScreenQuad],
    /// What a shader pack's uniforms need from the game.
    pub pack: pack_uniforms::PackInputs,
    /// The world border wall, when near enough to be drawn.
    pub border: Option<BorderDraw>,
    pub game_time: f32,
    /// `GlobalSettingsUniform` GameTime: (game time % 24000 + partial tick) / 24000.
    pub shader_game_time: f32,
    /// Atlas rects (u0, v0, width, height) of end_sky.png and end_portal.png
    /// (`rendertype_end_portal`'s Sampler0 and Sampler1).
    pub end_portal_sprites: [[f32; 4]; 2],
    /// A destroy-stage sprite: projected UVs repeat inside a rect of this size, from the
    /// origin each crack vertex carries (`breaking::stage_light`).
    pub crumbling_sprite: [f32; 4],
    pub ticks: u64,
    /// The darkness effect on the lightmap: the brightness it takes off the
    /// gamma option and the pulsing scale subtracted from the light.
    pub darkness: (f32, f32),
    /// Night vision (or conduit water vision) intensity on the lightmap.
    pub night_vision: f32,
    /// Torch flicker added to the block light factor of 1.4.
    pub block_flicker: f32,
    /// `lightmap.fsh` BossOverlayWorldDarkeningFactor (a wither's bar).
    pub boss_darken: f32,
    /// `Screen.extractBlurredBackground`: blur the frame by this radius
    /// (`menuBackgroundBlurriness`) before the screen is drawn over it.
    pub menu_blur: Option<f32>,
    /// `Options.chunkSectionFadeInTime`, in seconds: how long a section takes to fade in once
    /// uploaded (0 draws it whole at once).
    pub chunk_fade: f32,
    /// `GameRenderer.requestedPostEffects`: the chains that run over the world.
    pub post_effects: crate::post_chain::Request<'a>,
}
/// One frame of the world border wall (`WorldBorderRenderer.render`).
#[derive(Clone, Debug)]
pub struct BorderDraw {
    /// The cached wall buffer; uploaded only when `rebuilt`.
    pub vertices: [crate::border_render::BorderVertex; 16],
    pub rebuilt: bool,
    pub transforms: crate::border_render::BorderTransforms,
    /// Walls to draw (indices of four-vertex quads), nearest first.
    pub sides: Vec<usize>,
}
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct BorderUniform {
    color: [f32; 4],
    offset: [f32; 4],
    /// `WorldWarp::uniform` of the frame's warp.
    warp: world_warp::WarpUniform,
}
/// A frame to save as a PNG: F2's screenshot, an agent's `game_screenshot`,
/// or the icon the Select World list shows.
pub struct ScreenshotRequest {
    pub path: PathBuf,
    /// `GameRenderer.takeAutoScreenshot`: centre-crop the frame to a square
    /// and average it down to this size. `None` saves the frame as drawn.
    pub size: Option<[u32; 2]>,
    /// F2's: drawn at the game's resolution (Resolution Scale above 100%) times
    /// `Renderer::screenshot_quality`, not the window's.
    pub scaled: bool,
    /// Read back on a worker (F2 and world icons); CPU pixels arrive in
    /// `Renderer::screenshot_result` for the owning thread's hook before encoding.
    pub background: bool,
}
/// A solid terrain pipeline without HDR output's lighting (terrain.wgsl's `HDR_LIGHTING`),
/// for the frames HDR is off, and with it where the display offers HDR output: the
/// lighting's code, even never run, slows the shader on Apple GPUs (~15% of the solid
/// pass at Retina sizes).
pub struct SolidPipeline {
    plain: wgpu::RenderPipeline,
    hdr: Option<wgpu::RenderPipeline>,
    /// Its four-sample variant (`msaa::Msaa::built`).
    msaa: Option<Box<SolidPipeline>>,
}

impl SolidPipeline {
    /// The pipeline for a frame with HDR output on (`hdr`) or off.
    pub fn get(&self, hdr: bool) -> &wgpu::RenderPipeline {
        match &self.hdr {
            Some(lit) if hdr => lit,
            _ => &self.plain,
        }
    }
}

/// The final steps of `lightmap.fsh` apply equally to vanilla and pack light sources.
fn lightmap_table(
    darkness: f32,
    gamma: f32,
    boss_darken: f32,
    source: impl Fn(usize, usize) -> Vec3,
) -> [u8; 16 * 16 * 4] {
    let mut pixels = [0u8; 16 * 16 * 4];
    for s in 0..16 {
        for b in 0..16 {
            let mut color = source(s, b);
            // A boss bar mixes the light toward 70/60/60%.
            color = color.lerp(color * Vec3::new(0.7, 0.6, 0.6), boss_darken);
            color -= Vec3::splat(darkness);
            color = color.clamp(Vec3::ZERO, Vec3::ONE);
            let max = color.max_element().max(1e-6);
            let inverted = 1.0 - max;
            let scaled = 1.0 - inverted.powi(4);
            let not_gamma = color * (scaled / max);
            color = color.lerp(not_gamma, gamma);
            let i = (s * 16 + b) * 4;
            pixels[i] = (color.x * 255.0) as u8;
            pixels[i + 1] = (color.y * 255.0) as u8;
            pixels[i + 2] = (color.z * 255.0) as u8;
            pixels[i + 3] = 255;
        }
    }
    pixels
}

/// Exact bit-pattern key for `Renderer::update_lightmap`'s inputs. Skipping
/// the 256-texel recompute on unchanged frames keeps high-FPS frames free of
/// redundant lightmap math (fullbright still invalidates via its own bool).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LightmapKey {
    sky_light_factor: u32,
    ambient_light_color: [u32; 3],
    sky_light_color: [u32; 3],
    block_light_tint: [u32; 3],
    darkness: u32,
    gamma: u32,
    night_vision: u32,
    flicker: u32,
    boss_darken: u32,
    fullbright: bool,
    palette: Option<(i32, u32, u32, bool)>,
}

impl LightmapKey {
    fn new(
        sky: &Sky,
        darkness: f32,
        gamma: f32,
        night_vision: f32,
        flicker: f32,
        boss_darken: f32,
        fullbright: bool,
    ) -> Self {
        if fullbright {
            return Self {
                sky_light_factor: 0,
                ambient_light_color: [0; 3],
                sky_light_color: [0; 3],
                block_light_tint: [0; 3],
                darkness: 0,
                gamma: 0,
                night_vision: 0,
                flicker: 0,
                boss_darken: 0,
                fullbright: true,
                palette: None,
            };
        }
        Self {
            sky_light_factor: sky.sky_light_factor.to_bits(),
            ambient_light_color: sky.ambient_light_color.map(f32::to_bits),
            sky_light_color: sky.sky_light_color.map(f32::to_bits),
            block_light_tint: sky.block_light_tint.map(f32::to_bits),
            darkness: darkness.to_bits(),
            gamma: gamma.to_bits(),
            night_vision: night_vision.to_bits(),
            flicker: flicker.to_bits(),
            boss_darken: boss_darken.to_bits(),
            fullbright: false,
            palette: None,
        }
    }
}

/// Tracks which animated sprite layers have already been processed on the
/// current game tick so repeated renders of the same tick skip redundant
/// animation walks and dispatches while still updating newly visible sprites
/// immediately on CPU-culled frames.
struct AnimatedTickCache {
    /// Last game tick whose animated layers were processed (`None` initially or after OOM forget).
    tick: Option<u64>,
    /// True once an unculled pass (`!cull_inactive`, e.g. GPU-culled or title frame)
    /// has processed every animated sprite for `tick`.
    all_layers: bool,
    /// Bitset of sprite layers already processed for `tick` when `!all_layers`.
    layers: Vec<u64>,
}

impl AnimatedTickCache {
    fn new(words: usize) -> Self {
        Self {
            tick: None,
            all_layers: false,
            layers: vec![0; words],
        }
    }

    /// Drops cached tick state when a frame is abandoned before submission (#13624).
    fn forget(&mut self) {
        self.tick = None;
        self.all_layers = false;
        self.layers.fill(0);
    }

    /// Whether every animated layer has already been processed for `tick`.
    fn all_done_for(&self, tick: u64) -> bool {
        self.tick == Some(tick) && self.all_layers
    }

    /// Records that an unculled pass processed every animated layer for `tick`.
    fn mark_all(&mut self, tick: u64) {
        self.tick = Some(tick);
        self.all_layers = true;
    }

    /// Returns whether `active` contains any animated layer not yet processed
    /// for `tick`, updating cached state to mark every bit in `active` as
    /// processed for `tick`.
    fn needs_culled_pass(&mut self, tick: u64, active: &[u64]) -> bool {
        if self.all_done_for(tick) {
            return false;
        }
        if self.tick != Some(tick) {
            self.tick = Some(tick);
            self.all_layers = false;
            self.layers.clear();
            self.layers.extend_from_slice(active);
            return active.iter().any(|&word| word != 0);
        }
        if self.layers.len() < active.len() {
            self.layers.resize(active.len(), 0);
        }
        let mut newly_visible = false;
        for (done, &word) in self.layers.iter_mut().zip(active) {
            newly_visible |= (word & !*done) != 0;
            *done |= word;
        }
        newly_visible
    }
}

/// Pins a clip-space projection matrix to reversed-Z `z = 0.0` (the cleared
/// far plane) while keeping `x`, `y` and `w` bit-identical so sky geometry
/// drawn after solid terrain passes `CompareFunction::Equal` only on pixels
/// untouched by opaque terrain.
fn zero_z_row(m: Mat4) -> [[f32; 4]; 4] {
    let mut cols = m.to_cols_array_2d();
    for col in &mut cols {
        col[2] = 0.0;
    }
    cols
}

/// Inputs that decide whether the world sky can be deferred until after solid
/// and cutout terrain at reversed-Z `z = 0.0` with `CompareFunction::Equal`.
#[derive(Clone, Copy)]
struct SkyDeferral {
    title: bool,
    msaa_on: bool,
    sky_visible: bool,
    skybox: bool,
    end_sky: bool,
    custom_sky_drawing: bool,
    /// A mod's `celestial_sky` draw is installed and this is an Overworld-style sky, the only
    /// sky it draws in. Its triangles go in the main sky pass's order (over the disc and
    /// sunrise, under the sun, moon and stars), which only the undeferred route draws.
    mod_celestial: bool,
    /// `!pack_post` already gates `pack_draws_sky`, `pack_draws_celestial`, and
    /// non-default `pack_sky_visibility`; loosening this check must also gate
    /// all three so the sky and celestial bodies are never drawn twice or when
    /// hidden by `shaders.properties`.
    pack_post: bool,
    external_pack: bool,
    executor_active: bool,
    visbuf_active: bool,
    world_primitives: bool,
    gl_backend: bool,
    has_stars: bool,
    core_sky_draws_disc: bool,
    core_sky_draws_stars: bool,
    core_sky_draws_sunrise: bool,
}

/// Whether the vanilla sky pass can run after solid and cutout terrain so
/// early-Z skips shading every sky pixel occluded by opaque terrain.
fn should_defer_sky(s: SkyDeferral) -> bool {
    !s.title
        && !s.msaa_on
        && s.sky_visible
        && (s.skybox || s.end_sky)
        && !s.custom_sky_drawing
        && !s.mod_celestial
        && !s.pack_post
        && !s.external_pack
        && !s.executor_active
        && !s.visbuf_active
        && !s.world_primitives
        && !s.gl_backend
        && !s.core_sky_draws_disc
        && !(s.has_stars && s.core_sky_draws_stars)
        && !s.core_sky_draws_sunrise
}

/// Texture inputs for a new renderer. The mip chains may already have been prepared
/// on a worker; otherwise the renderer builds them from these same pixels.
pub struct RendererTextures<'a> {
    pub sprite_pixels: &'a [u8],
    pub sprite_size: u32,
    pub sprite_minimum_size: u32,
    pub layers: u32,
    pub sprite_mips: &'a [crate::mipmap::Settings],
    pub animations: &'a [SpriteAnimation],
    pub hud_atlas: (&'a [u8], u32, u32),
    pub glint: (&'a [u8], u32, u32),
    pub glint_armor: (&'a [u8], u32, u32),
    pub forcefield: (&'a [u8], u32),
    pub panorama_faces: Arc<panorama::Faces>,
    pub prepared: Option<PreparedTextures>,
}

/// Device and frame choices at startup or resource reload.
pub struct RendererOptions<'a> {
    pub offscreen: bool,
    pub api: GraphicsApi,
    pub translucent_batching: bool,
    pub shader_pack: bool,
    pub pack_starts_wide: bool,
    pub settings: &'a crate::graphics::Graphics,
    pub request: FrameRequest,
    pub display: DisplayReading,
}

struct SkyResources {
    mirror: wgpu::RenderPipeline,
    /// The main sky without the sunrise fan, which `sunrise_pipeline` draws as
    /// geometry over it. The mirror keeps `mirror`: its per-pixel fan is cheap at
    /// the reflection's size and needs no second projection.
    base: wgpu::RenderPipeline,
    /// Depth-tested (`CompareFunction::Equal` at reversed-Z `z = 0.0`) variants
    /// drawn after solid terrain so occluded sky pixels are skipped by early-Z.
    base_after_solid: wgpu::RenderPipeline,
    sunrise_pipeline: wgpu::RenderPipeline,
    sunrise_after_solid: wgpu::RenderPipeline,
    sunrise_buffer: wgpu::Buffer,
    dark_disc: wgpu::RenderPipeline,
    dark_disc_after_solid: wgpu::RenderPipeline,
    /// The packs' `core/sky` and `core/stars`, drawn in place of the native sky and stars.
    core: Option<core_sky::CoreSky>,
    celestial: celestial::Celestial,
    /// Depth-equal (`CompareFunction::Equal` at reversed-Z `z = 0.0`) celestial
    /// pipelines and far-plane-pinned globals for drawing sun, moon and End sky
    /// after solid terrain.
    celestial_after_solid: celestial::Celestial,
    celestial_after_solid_globals: wgpu::Buffer,
    celestial_after_solid_group: wgpu::BindGroup,
    celestial_buffer: wgpu::Buffer,
    celestial_scratch: Vec<Vertex>,
    mod_celestial: Option<mod_celestial::Layer>,
    end_sky: end_sky::EndSky,
    stars: stars::Stars,
    /// Custom sky layers (`crate::custom_sky`), and the frame's from the game.
    custom: custom_sky::CustomSky,
    custom_draws: Vec<crate::custom_sky::Draw>,
    panorama: panorama::Panorama,
}

struct LineResources {
    outline_pipeline: wgpu::RenderPipeline,
    secondary: wgpu::RenderPipeline,
    /// A resource pack's `core/rendertype_lines`, which draws the block outline in their place.
    core: Option<core_lines::CoreLines>,
    /// Gizmo lines: opaque ones (`RenderTypes.lines`, which writes depth),
    /// translucent ones (`RenderTypes.linesTranslucentNoDepthWrite`) and the
    /// always-on-top ones.
    opaque: wgpu::RenderPipeline,
    translucent: wgpu::RenderPipeline,
    on_top: wgpu::RenderPipeline,
    debug_crosshair: Option<wgpu::RenderPipeline>,
    /// The debug crosshair and the first-person hand in `overlay_format`, where it isn't the
    /// frame's.
    overlay_crosshair: Option<wgpu::RenderPipeline>,
    buffer: wgpu::Buffer,
    capacity: u64,
    /// The terrain resources with the debug crosshair's projection
    /// (`crosshair_globals`).
    crosshair_group: wgpu::BindGroup,
    crosshair_globals: wgpu::Buffer,
    outline: wgpu::Buffer,
    /// Camera-relative selection outline vertices, retained between frames.
    outline_edges_scratch: Vec<[f32; 6]>,
    /// Selection outline line vertices, retained between frames.
    outline_lines_scratch: Vec<[f32; 8]>,
    /// Debug line vertices, retained between frames.
    scratch: Vec<[f32; 8]>,
}

struct FeaturePipelines {
    overlay_hand: Option<wgpu::RenderPipeline>,
    entity: wgpu::RenderPipeline,
    crumbling: wgpu::RenderPipeline,
    shadow_blob: wgpu::RenderPipeline,
    translucent_item: wgpu::RenderPipeline,
    /// `RenderPipelines.WATER_MASK`: depth writes only, no colour.
    water_mask: wgpu::RenderPipeline,
    additive: wgpu::RenderPipeline,
    dragon_rays: wgpu::RenderPipeline,
    /// `RenderPipelines.ENERGY_SWIRL`: additive, unlit, the sprite repeated within itself.
    energy_swirl: wgpu::RenderPipeline,
    lightning: wgpu::RenderPipeline,
    see_through: wgpu::RenderPipeline,
    /// `see_through` over a Java shader pack's picture: the hand's depth hides it.
    see_through_over_pack: wgpu::RenderPipeline,
    text_polygon_offset: wgpu::RenderPipeline,
    world_text: wgpu::RenderPipeline,
}

struct CloudResources {
    pipeline: wgpu::RenderPipeline,
    mesh: crate::clouds::Mesh,
    instances: wgpu::Buffer,
    /// The clouds' entity vertices, while a shader pack draws them.
    vertices: Option<wgpu::Buffer>,
    rebuild: crate::clouds::Rebuild,
    uniform: wgpu::Buffer,
    group: wgpu::BindGroup,
    /// Set 1 of the cloud pipeline, for a shader pack's `gbuffers_clouds`.
    bindings: wgpu::BindGroupLayout,
}

struct BorderResources {
    /// `RenderPipelines.WORLD_BORDER` and its buffers.
    pipeline: wgpu::RenderPipeline,
    group: wgpu::BindGroup,
    uniform: wgpu::Buffer,
    vertices: wgpu::Buffer,
    /// The world border's vertices go up on the next frame that draws it, rebuilt or not.
    stale: bool,
}

struct ScreenResources {
    /// Screen effects: alpha-blended, then vignette (`dst * (1 - src)`)
    /// pipelines, each for every sampling (index `blend * 4 + sampling`).
    pipelines: [wgpu::RenderPipeline; 8],
    buffer: wgpu::Buffer,
    capacity: u64,
    /// Screen effect vertices, retained between frames.
    vertices: Vec<crate::screen_effects::ScreenVertex>,
}

struct StaticEntities {
    pipeline: wgpu::RenderPipeline,
    /// The same, blending: for the sections holding sign text.
    text_pipeline: wgpu::RenderPipeline,
    group: wgpu::BindGroup,
    transform: wgpu::Buffer,
    camera: Option<DVec3>,
    catalog_revision: u64,
    frame_stats: StaticCacheFrameStats,
    sections: HashMap<[i32; 3], GpuStaticEntitySection>,
    pool: StaticEntityBufferPool,
    indices: wgpu::Buffer,
    index_quads: u32,
}

struct PreparedDraws {
    /// Generation-owned prepared model geometry. World block entities instance it
    /// when the draw is not kept, spinning, or claimed by a shader pack.
    models: Option<PreparedModels>,
    draws: Vec<PreparedModelDraw>,
    /// The blocks staged for this frame (`stage_block_instances`), and what draws them.
    block_instances: BlockInstances,
    block_draws: Option<block_instances::BlockDraws>,
    /// Ordinary-stream cuts for `draws`, filled once per frame.
    cuts: Vec<u32>,
    ranges: Vec<prepared_model::OrderedSpan>,
    instance_buffer: wgpu::Buffer,
    instance_capacity: u64,
}

#[derive(Default)]
struct PassTimers {
    /// Time the shader pack's passes on the GPU (F3, or a capture made with `--gpu`).
    enabled: bool,
    /// Times the parts of passes too (`set_pass_detail`).
    detail: bool,
    /// Least time between timed frames (`set_pass_timing_gap`).
    gap: std::time::Duration,
    /// Whether the timers keep every timed frame for `take_timed_frames`.
    keep_frames: bool,
    /// Times Horizon's own passes on the GPU, as `enabled` does (`own_pass_times`).
    own: Option<pack_timing::PassTiming>,
}

struct MirrorResources {
    /// The water mirror: its solid terrain pipeline, its camera's globals and their group,
    /// and its targets once drawn.
    solid: wgpu::RenderPipeline,
    globals: wgpu::Buffer,
    group: wgpu::BindGroup,
    target: Option<MirrorTarget>,
    /// The size the mirror's targets had no room at (#13624): not tried again there.
    no_room: Option<[u32; 2]>,
}

struct TerrainAnimations {
    sprites: animate::SpriteAnimator,
    /// Per block-sprite layer: whether any texel (including animated frames) has
    /// alpha > 252 (`> 0.99`, OIT's `OIT_FULLY_OPAQUE_ALPHA` threshold).
    has_opaque_alpha: Vec<bool>,
    materials: material_animate::MaterialAnimations,
    active_layers: Vec<u64>,
    tick: AnimatedTickCache,
    last_hud_tick: Option<u64>,
}

#[derive(Default)]
struct LodTransitions {
    /// The chunk columns the resident tiles leave out (`Lod::take_cutout`):
    /// their sections are drawn even past the render distance, so terrain
    /// leaving it never opens a hole before the tiles fill it in.
    cutout: crate::fast_hash::FxHashSet<(i32, i32)>,
    /// Removed sections of `cutout` columns, released once tiles cover them.
    retiring: crate::fast_hash::FxHashSet<SectionKey>,
    /// Removed sections fading out over far terrain (`leave_section`).
    leaving: Vec<(SectionKey, std::time::Instant)>,
    /// Finished tile meshes `upload_lods` has yet to upload.
    pending: Option<lod::Pending>,
    /// Tracks dying, stand-in, and unshown far tiles so calm frames
    /// (`upload_lods`) avoid scanning `lods`.
    tracker: lod::LodTracker,
    /// When a section last began to fade in over far terrain (`SectionGpu::fading`), for the
    /// same shortcut.
    newest_fade: Option<std::time::Instant>,
}

pub struct Renderer {
    /// The last frame's world warp (`Frame::world_warp`), for culls made outside its draw.
    world_warp: Option<WorldWarp>,
    msaa: msaa::Msaa,
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    /// Watched only while HDR is On or Auto, including Auto in SDR; before `surface` and
    /// `window`, so it's dropped first: its reader thread holds the surface.
    display: Option<DisplayWatch>,
    /// The window's swapchain; `None` when rendering offscreen (`--offscreen`). Shared
    /// with frame generation's present thread while it runs.
    surface: Option<Arc<wgpu::Surface<'static>>>,
    /// The surface `release_surface` set aside for the renderer that replaces
    /// this one on the same device: reused, not created again, as a new
    /// surface for the window can come back lost (Wayland on Mesa).
    spare_surface: std::sync::Mutex<Option<wgpu::Surface<'static>>>,
    /// The offscreen colour target, sized like `config`.
    offscreen: Option<wgpu::Texture>,
    frame_export: Option<frame_export::Readbacks>,
    /// Submissions still on the GPU that no swapchain paces (offscreen, or presented without
    /// VSync to a swapchain long enough for the compositor): at most two frames run ahead.
    in_flight: std::collections::VecDeque<wgpu::SubmissionIndex>,
    /// Splitscreen: the caller waits for the GPU once every player has submitted
    /// (`wait_in_flight`), so one player's work overlaps the GPU drawing another's.
    pub paced_elsewhere: bool,
    /// Which steps of the first frame on this device still go to the log
    /// (see `startup_step`).
    first_frame: FirstFrame,
    gpu_timer: Option<timing::GpuTimer>,
    /// GPU frame times (ms) read back since the caller last drained them.
    pub gpu_times: Vec<f32>,
    /// The last lightmap written, RGBA rows of sky level by block level
    /// (F3+4 shows it).
    pub lightmap_pixels: [u8; 16 * 16 * 4],
    /// The camera, render distance and view the last world draw culled sections with.
    section_view: Option<(DVec3, i32, Frustum)>,
    /// Time the last `render` spent blocked on the GPU or the display
    /// (acquiring, presenting, offscreen pacing, the submit thread holding the queue),
    /// excluded from CPU time.
    pub last_wait: std::time::Duration,
    /// CPU time of the last `render`, waits excluded.
    pub last_encode: std::time::Duration,
    /// What this renderer's display last reported (`DisplayWatch`), its own: another
    /// renderer's watch never changes it.
    reading: output::DisplayReading,
    /// The watch was just made: the settings' Auto values take what it reported.
    display_fresh: bool,
    window: Arc<Window>,
    pub device: wgpu::Device,
    /// The shader modules, layouts and pipelines kept for the next renderer on
    /// this device ([`reuse`]).
    reuse: Arc<reuse::Reuse>,
    /// Frames are finished and submitted on its submit thread ([`submit`]).
    pub queue: submit::Queue,
    /// The last frame went to the submit thread; whether the swapchain doesn't pace it
    /// ([`Self::unpaced`]). The next frame takes it in ([`Self::land_frame`]).
    deferred: Option<bool>,
    /// Set by the device's lost callback. wgpu reports nothing else when an
    /// operation fails on a lost device (no error scope sees it).
    device_lost: Arc<std::sync::atomic::AtomicBool>,
    pub config: wgpu::SurfaceConfiguration,
    solid: SolidPipeline,
    /// `solid` split in two passes for the world pass (terrain.wgsl's `opaque_quad`).
    solid_opaque: SolidPipeline,
    solid_cutout: SolidPipeline,
    translucent: wgpu::RenderPipeline,
    /// Flat section draws (`flat`), where multi-draw is emulated.
    flat: Option<flat::Flat>,
    /// Record formats and looks shared by resident geometry and the mesher.
    terrain_encoding: terrain_layout::TerrainLayout,
    /// Whether this renderer's shader pack already requested section sources.
    pack_laid_out: bool,
    /// Their groups, while they are on, and the layout the pack's terrain pipelines read them
    /// with (`looks`), made for the first pack that takes them.
    look_groups: Option<looks::LookGroups>,
    looks_layout: Option<wgpu::BindGroupLayout>,
    /// The world taken from a renderer that ran one of Horizon's packs (`take_world`) keeps
    /// the looks and layouts that pack had until the game gives this renderer a pack again,
    /// drops it or fails to load it (`set_native_shader_pack`, `drop_shader_packs`,
    /// `release_world`): a renderer made again for another frame draws before its pack is back,
    /// and following no pack then would mesh the world twice.
    world_held: bool,
    /// The terrain's acceleration structures, with ray tracing on (`rt::scene`).
    ray_scene: Option<rt::scene::RayScene>,
    /// The compact layout is allowed (`HORIZON_PACKED_QUADS`, `set_packed_layout`).
    packed_on: bool,
    /// The visibility buffer for flat frames' solid terrain (`visbuffer`,
    /// `HORIZON_VISBUFFER=1`).
    visbuf: Option<visbuffer::Visbuffer>,
    /// Hardware task+mesh solid terrain (`mesh_shader`, `HORIZON_MESH_SHADER=1`).
    mesh_terrain: Option<surface_setup::mesh_shader::MeshTerrain>,
    /// Remaining frames to fall back to the legacy solid path after a mesh page-buffer OOM.
    mesh_oom_fallback_frames: u32,
    /// `flat` draws this frame's sections (off: the per-section draws).
    flat_on: bool,
    /// Occlusion culling of solid section draws, where the GPU's instance
    /// counts reach a multi-draw's entries (Vulkan, Metal).
    cull: Option<cull::Cull>,
    cull_on: bool,
    /// Explicit non-Hi-Z occlusion override (`HORIZON_GPU_CULL=shader|early`).
    cull_non_hiz_override: bool,
    /// Solid quads facing away from the eye are left out (`mesher::Sides`).
    sides_on: bool,
    /// Per-quad culling of the solid draws (`quad_cull`), where it is wanted and the device
    /// makes it.
    quad_cull: Option<quad_cull::QuadCull>,
    /// The near solid sections culled and drawn on the GPU (`gpu_culling`): its pass,
    /// records and fades while it is on, where it is offered (`gpu_culling_offer`, mirrored
    /// for the settings in `graphics::gpu_culling_offer`), and whether the last frame drew
    /// them so (`gpu_frame`).
    gpu_culling: Option<gpu_culling::GpuCulling>,
    gpu_culling_offer: crate::graphics::GpuCullingOffer,
    gpu_frame: bool,
    /// Whether the last frame drew its terrain flat (`flat_frame`).
    drew_flat: bool,
    /// GPU frames since GPU culling was switched on: the first and every 64th after it
    /// check its records (`check_gpu_records`).
    #[cfg(debug_assertions)]
    gpu_checks: u32,
    sky: SkyResources,
    /// Clears the world pass's depth to the far plane so the first-person hand draws in the
    /// same pass (`hand_in_world`), as the hand's own pass would clear it.
    depth_reset: wgpu::RenderPipeline,
    lines: LineResources,
    core_text: Option<core_text::CoreText>,
    core_models: Option<core_models::World>,
    /// A pack's `core/position_tex_color` on the underwater overlay, drawn in place of the
    /// native one.
    core_water: Option<core_water::CoreWater>,
    /// A resource pack's `core/lightmap`, which draws the lightmap texture in place of the
    /// CPU-built vanilla formula.
    pack_lightmap: Option<core_lightmap::PackLightmap>,
    light_palettes: Option<Arc<dyn crate::pack_hooks::Lightmaps>>,
    /// Whether the CPU built the lightmap texture last: the pack's shader
    /// redraws over a fullbright's CPU build even with unchanged inputs.
    lightmap_from_cpu: bool,
    feature_pipelines: FeaturePipelines,
    mirror: MirrorResources,
    /// Native mods' world views' targets and pipelines, and the largest side the device gives one.
    world_views: world_views::Kept,
    world_view_side: u32,
    /// A panorama capture in progress (`cube_capture`).
    cube: cube_capture::Job,
    static_entities: StaticEntities,
    weather: weather::Weather,
    clouds: CloudResources,
    lightning: lightning::Renderer,
    /// Native mods' world primitives (`Frame::world_primitives`).
    world_primitives: world_primitives::WorldPrimitives,
    /// What draws them over a Java shader pack's picture, made with the first such frame.
    pack_primitives: Option<pack_primitives::PackPrimitives>,
    fluid_pipeline: wgpu::RenderPipeline,
    terrain_model_pipelines: [wgpu::RenderPipeline; 4],
    /// The glowing entities' outline (`LevelRenderer.entityOutlineTarget`).
    entity_outline: entity_outline::EntityOutline,
    border: BorderResources,
    screen: ScreenResources,
    entity_group: wgpu::BindGroup,
    /// The layout of `entity_group`, for the native shadow pass.
    entity_bindings: wgpu::BindGroupLayout,
    entity_dynamic: entity_batch::EntityDynamicTextures,
    prepared: PreparedDraws,
    /// The entity resources with the hand's projection (`hand_globals`).
    hand_group: wgpu::BindGroup,
    hand_globals: wgpu::Buffer,
    entity_buffer: wgpu::Buffer,
    entity_capacity: u64,
    entity_batch: EntityBatch,
    /// Ordinary entity models posed on the GPU; `None` without compute shaders.
    entity_skin: Option<entity_skin::EntitySkin>,
    /// This frame's particle quads as records (`stage_particle_quads`), and where they go.
    particle_quads: ParticleQuads,
    /// Writes the records' vertices on the GPU; `None` with `HORIZON_PARTICLES_GPU=0` or
    /// without compute shaders (`EntityBatch` writes them then).
    particle_expand: Option<particle_expand::ParticleExpand>,
    /// The entity buffer's per-quad `[[entity_materials]]` ids, for an entity stage that reads them.
    entity_quads: native_entity::EntityQuads,
    /// The held items' ids in the next frame's hand (`take_hand_materials`).
    hand_materials: Vec<(u32, u32)>,
    group: wgpu::BindGroup,
    fluid_group: wgpu::BindGroup,
    fluid_sampler: wgpu::Sampler,
    terrain_model_group: wgpu::BindGroup,
    terrain_model_sampler: wgpu::Sampler,
    globals: wgpu::Buffer,
    /// Resource-pack normal/specular maps, split like the colour sprite arrays.
    pbr_maps: Option<Vec<[wgpu::Texture; 2]>>,
    /// `pbr_maps` stacked into one texture for native shader packs, once one needs it
    /// (`native_pbr_maps`); none while they fit one array.
    native_pbr_maps: Option<[wgpu::Texture; 2]>,
    lightmap: wgpu::Texture,
    /// The block sprites, `sprite_split` layers per array (the first is
    /// `sprites` in terrain.wgsl, the others `sprites_1`...).
    sprite_textures: Vec<wgpu::Texture>,
    /// Block sprite layers per array on this device ([`layer_split`]).
    sprite_split: u32,
    /// A 1-layer array bound where a pack needs fewer arrays.
    sprite_unused: wgpu::TextureView,
    /// The sprite arrays its terrain layout binds ([`SPRITE_ARRAYS`] or [`MORE_SPRITE_ARRAYS`]),
    /// not the ones the pack fills: its views are rebuilt with this count, whatever a later
    /// renderer chose.
    sprite_arrays: u32,
    /// The sprite arrays as the terrain samples them (`SPRITE_ARRAYS` views, `sprite_unused`
    /// past the ones in use, the Mipmap Levels option's levels), for native mods
    /// (`WorldDrawn::block_sprites`).
    sprite_views: Vec<wgpu::TextureView>,
    /// Incremented whenever `sprite_views` is rebuilt (e.g. Mipmap Levels or texture filtering
    /// changes), so an in-flight async native RT pack build compiled against older views is
    /// rejected as stale and rebuilt.
    sprite_views_generation: u64,
    /// Nearest, repeating, nearest mip level: for drawing a sprite's texels sharp elsewhere.
    sprite_nearest: wgpu::Sampler,
    mip_levels: u32,
    /// The mipmap levels sampled (the Mipmap Levels option), at most `mip_levels - 1`.
    mipmaps: u32,
    terrain_layout: wgpu::BindGroupLayout,
    /// terrain.wgsl's `SPRITE_ARRAYS` and `SPRITE_SPLIT`, for a shader pack's terrain.
    terrain_sprites: [f64; 2],
    sprite_sampler: wgpu::Sampler,
    /// `Options.textureFiltering`: 0 none, 1 RGSS, 2 anisotropic.
    texture_filtering: u32,
    /// The anisotropic sampler's clamp (`Options.maxAnisotropyValue`); 1 unless anisotropic.
    max_anisotropy: u16,
    lightmap_view: wgpu::TextureView,
    lightmap_sampler: wgpu::Sampler,
    animated: TerrainAnimations,
    uploads: upload::Uploads,
    /// Section meshes are staged through their own belt into
    /// `section_copies`, which the next frame records its commands after:
    /// `Queue::write_buffer` would make a staging buffer per write.
    section_uploads: upload::Uploads,
    section_copies: Option<wgpu::CommandEncoder>,
    /// Bytes staged in `section_copies`.
    section_copy_bytes: u64,
    /// When settled-view section compaction and large translucent page shrinking may start.
    shrink_gate: ShrinkGate,
    /// Whether `lightmap` holds `lightmap_pixels` yet.
    lightmap_uploaded: bool,
    /// Inputs of the last lightmap computation, to skip 256-texel recompute on unchanged frames.
    lightmap_key: Option<LightmapKey>,
    /// A window frame was given up after it recorded uploads (#13624): the next one uploads
    /// what is uploaded only when it changes again (`upload_again`).
    frame_lost: bool,
    /// Window frames given up in a row (`frame_given_up`).
    given_up: u32,
    /// The last frame went to the submit thread, and whether it was given up there is not
    /// looked at yet.
    handed_off: bool,
    /// That frame's atlas patches, uploaded again where the submit thread gave it up.
    handed_patches: Vec<crate::font::Patch>,
    sprite_minimum_size: u32,
    /// Each sprite layer's own side, before the arrays scaled it up (`mipmap::Settings::native_size`).
    sprite_native: Vec<u32>,
    /// The Mipmap Levels option (`set_mipmap_levels`), which sets a shader pack atlas's padding.
    mipmap_option: u32,
    indices: wgpu::Buffer,
    index_quads: u32,
    instances: wgpu::Buffer,
    instance_capacity: u64,
    /// `None` while it has no room at the window's size (`remake_depth`): window frames are
    /// skipped until it does.
    depth: Option<wgpu::TextureView>,
    sections: resident::Resident<SectionGpu>,
    lods: lod::Tiles,
    /// Far tiles' occlusion culling slots (`lod::Tile::cull_slot`): those
    /// free, and the next never used.
    lod_cull_free: Vec<u32>,
    lod_cull_next: u32,
    lod_transitions: LodTransitions,
    detail_columns: FxHashMap<(i32, i32), SectionMask>,
    /// Bumped whenever a column becomes or stops being complete.
    detail_revision: u64,
    /// Sections whose mesh the arena refused (`upload`), waiting to be meshed again.
    upload_retries: UploadRetries,
    arena: arena::Arena,
    /// Translucent quads' own arena, with large pages, while the layout is split
    /// (`translucent_split`): the back-to-front list then stays in one page (and
    /// one sorted-index page) and draws in a few multi-draws rather than one per
    /// few sections.
    translucent_arena: Option<arena::Arena>,
    /// Translucent Batching (`Graphics::translucent_batching`, read when a renderer
    /// is made), where it is offered (`graphics::offer_translucent_batching`).
    translucent_batching: bool,
    /// Every section and far tile was dropped to change the layout since the game
    /// last asked (`take_dropped_sections`).
    sections_dropped: bool,
    sorted_indices: arena::Arena,
    /// Buffers of released arena pages, freed a few frames later on a thread of their own.
    graveyard: arena::Graveyard<wgpu::Buffer>,
    translucent_sorter: translucency::Sorter,
    translucency_cursor: usize,
    /// `DrawIndexedIndirectArgs` for this frame's solid then translucent draws.
    indirect: wgpu::Buffer,
    indirect_capacity: u64,
    /// Indirect draws may set `first_instance` (the section origin).
    pub multi_draw: bool,
    /// The most draws an indirect multi-draw may hold and still be one command
    /// (`native_multi_draw_limit`).
    multi_draw_limit: u32,
    /// Per-frame scratch, kept to avoid allocating every frame.
    visible: Vec<resident::Visible>,
    visible_lods: Vec<lod::Visible>,
    /// Far tiles the shadow camera's box sees, for the shadow pass's solid list.
    shadow_lods: Vec<lod::Visible>,
    /// The sections a shader pack's shadow camera sees (`external::ShadowView`).
    shadow_visible: Vec<resident::Visible>,
    /// The external shader pipeline world frames call (`external`); `None` draws vanilla's way.
    external: Option<Box<dyn external::ExternalPipeline>>,
    translucent_draws: Vec<(u64, usize, [u32; 5], (u32, Option<u32>))>,
    origins: Vec<[f32; 4]>,
    /// `DrawIndexedIndirectArgs` words: index count, instance count, first
    /// index, base vertex, first instance.
    draws: Vec<[u32; 5]>,
    /// Vertex arena page and optional sorted index arena page of each draw:
    /// with sorted indices (a translucent draw), a page of `translucent_arena`
    /// when there is one.
    draw_pages: Vec<(u32, Option<u32>)>,
    /// `share_quads`' range in `sorted_indices`: (page, first index).
    shared_quads: Option<(u32, u64)>,
    /// Solid draws left to occlusion culling's phase 2, while the list is
    /// built, and their pages.
    phase2_draws: Vec<[u32; 5]>,
    phase2_pages: Vec<(u32, Option<u32>)>,
    /// Camera-relative section tops for water-mirror occlusion culling, reused across frames.
    water_tops_scratch: Vec<f32>,
    /// Each section's solid draws, to group them by arena page.
    solid_runs: page_runs::PageRuns,
    phase2_runs: page_runs::PageRuns,
    /// The shadow camera's draws by page, in bands of distance from the light.
    shadow_runs: page_runs::PageRuns,
    /// Block-entity blocks per meshed section (world position, state id).
    block_entities: FxHashMap<SectionKey, Vec<([i32; 3], u32)>>,
    /// Changes on every mesh upload for that section; block-entity static
    /// geometry also depends on the section's packed light.
    block_entity_section_revisions: FxHashMap<SectionKey, u64>,
    /// Changes only when the block-entity positions/states in a section
    /// change. Empty-section tombstones remain until that section unloads so
    /// the static cache can remove deleted models without a global flush.
    block_entity_membership_revisions: FxHashMap<SectionKey, u64>,
    /// Each section's block-entity marks (`block_entity_sections`) put together,
    /// by the section's membership revision and the marks table they were worked out for.
    /// A frame asks this of every section within 256 blocks, and the lists hardly change.
    block_entity_marks: std::cell::RefCell<BlockEntityMarks>,
    /// When each section was first uploaded (`RenderSection.uploadedTime`): kept across meshing
    /// it again, gone with its column. Sections that fade in over far terrain are not in it.
    section_uploaded: FxHashMap<SectionKey, std::time::Instant>,
    /// When `section_uploaded` last gained a section: once the fade time has passed since,
    /// every section is whole and frames skip the per-section lookups.
    newest_upload: Option<std::time::Instant>,
    /// Changes whenever `block_entities` does (unique across renderers).
    block_entity_revision: u64,
    /// The light sources of each section and their revision, for `block_light`.
    light_blocks: block_light::SectionLights,
    light_revision: u64,
    /// VisGraph face connectivity per meshed section (cave culling).
    occlusion: occlusion::Occlusion,
    deferred_sections: deferred::Deferred,
    /// The column `occlusion`, `sections` and `detail_columns` count in: the
    /// level's (`clear_sections`).
    layout: crate::chunk::ColumnLayout,
    /// Resolution scale, FXAA and TAA (Horizon settings).
    world_post: world_post::Post,
    /// Frame generation (Horizon setting).
    frame_gen: frame_gen::FrameGen,
    /// The entities' texture atlas (`entity_group`'s), for frame generation's motion.
    entity_atlas: wgpu::TextureView,
    /// HDR output (Horizon setting): `Some` while the swapchain is HDR.
    hdr: Option<hdr::Hdr>,
    /// Which pixels of each block sprite may shine in HDR output (terrain.wgsl's
    /// `emission_thresholds`), measured when HDR output turns on.
    emission_stats: hdr_stats::EmissionStats,
    /// What this renderer's destination offers and its device draws.
    output_caps: output::OutputCapabilities,
    /// An output that failed to apply, not tried again until something it needs changes.
    output_rejected: Option<output_apply::Rejected>,
    /// Since when Auto keeps HDR on through the display's loss of its report.
    auto_off_since: Option<std::time::Instant>,
    /// The output applied (`update_output`), with the frame every pipeline that draws it
    /// targets: the swapchain's 8-bit format, or `LINEAR_FRAME` (`frame_format`). A float frame
    /// with HDR off since reaches the swapchain through `readback`.
    output: output::EffectiveOutput,
    /// Whether a pack picked or dropped since the renderer was made has been told it runs on
    /// the frame that exists (`set_native_shader_pack`).
    frame_kept_logged: bool,
    /// The marker file of an HDR output that has not presented a frame yet
    /// (`graphics::HDR_MARKER`).
    hdr_marker: Option<std::path::PathBuf>,
    /// The window's graphics driver (`hdr_start`); `None` offscreen.
    hdr_driver: Option<String>,
    /// Whether the Look setting is Horizon's, kept for the HDR output made when HDR turns on.
    hdr_lighting_setting: bool,
    /// Player's hardware ray tracing setting (`Graphics::ray_tracing`).
    ray_tracing_mode: crate::graphics::RayTracingMode,
    /// The shader pack's post-processing, and the dimension (legacy id) it was loaded for.
    pack_post: Option<(i32, Option<pack_post::PackPost>)>,
    /// A `shaders/` pack whose pipelines build on a thread of their own (`load_shader_pack`).
    pack_loading: Option<PackLoading>,
    /// Cancelled or superseded classic pack build threads kept until they exit or teardown.
    retired_pack_builds: RetiredPackBuilds,
    /// Horizon's own shader pack building on a background worker thread (`load_native_shader_pack`).
    native_pack_loader: native_pack_async::NativePackLoader,
    /// The manifest of the Horizon pack `external` runs, as the game reads it.
    pack_metadata: Option<native_pack::Metadata>,
    /// What `external` does in the renderer's place, kept from its install on (`replace_executor`).
    executor: Option<external::Capabilities>,
    /// How often the running shader pack was installed or dropped (`pack_loads`).
    pack_loads: u32,
    /// The motion guide of a pack with `[motion]` (`Capabilities::motion`), made on its first frame.
    motion_guide: Option<motion_guide::MotionGuide>,
    pass_times: PassTimers,
    /// The entity vertices Horizon draws itself while a shader pack draws the others.
    pack_entity_rest: Vec<Vertex>,
    /// Rain and snow handed to a shader pack's `gbuffers_weather`, once a pack draws them.
    pack_weather: Option<pack_weather::PackWeather>,
    /// The block sprites as one atlas, while a shader pack is loaded.
    pack_atlases: pack_atlas::Atlases,
    /// The shared atlas's LabPBR normal and specular paged maps (`set_shared_material_maps`),
    /// which shader packs read for entities, items and the hand.
    shared_material_maps: [Option<wgpu::Texture>; 2],
    /// The pack's terrain program uses the flat draw list rather than section draws.
    pack_terrain_flat: bool,
    /// Both flat and storage-capable section programs pull vertices from arena pages.
    pack_terrain_storage: bool,
    /// OptiFine/Iris separate ambient occlusion: pass vertex alpha to hz_Color.a.
    pub separate_ao: bool,
    /// Shader-pack terrain pages used by post processing, retained between frames.
    pack_pages: Vec<pack_post::TerrainPage>,
    /// LOD leaving chunk columns, retained between frames.
    lod_leaving_scratch: crate::fast_hash::FxHashSet<(i32, i32)>,
    /// Shadow visible boxed sections, retained between frames.
    shadow_boxed_scratch: Vec<resident::Visible>,
    /// Shadow visible seen section keys, retained between frames.
    shadow_seen_scratch: crate::fast_hash::FxHashSet<SectionKey>,
    /// Shadow translucent section draws, retained between frames.
    shadow_translucent_scratch: Vec<(u64, [u32; 5], (u32, Option<u32>))>,
    /// The frame's visible sections with translucent quads (`draw_frame`).
    translucent_scratch: Vec<u32>,
    /// Lava's sprite layers, which a pack's solid terrain draws (`pack_atlas::game_terrain`).
    pack_lava_layers: Vec<u16>,
    pub hud: HudRenderer,
    /// Vanilla's menu background blur, made on first use.
    menu_blur: Option<crate::menu_blur::MenuBlur>,
    region_blur: Option<crate::menu_blur::MenuBlur>,
    /// `post_effect` chains, made on first use.
    post_effects: Option<crate::post_chain::PostEffects>,
    /// Where a screenshot's frame is drawn when the swapchain cannot be read back.
    readback: readback::Readback,
    pub info: wgpu::AdapterInfo,
    pub suspended: bool,
    /// Why the last window frame was not drawn; `None` once one is (`not_drawn`).
    not_drawn: Option<NotDrawn>,
    /// The reason the frame being drawn names at its way out, for `render` to settle.
    refusal: Option<NotDrawn>,
    /// Consecutive frames whose surface acquisition failed validation. The
    /// first gets the swapchain a fresh configuration; later ones reattach
    /// the window, as a lost surface does.
    acquire_validation_failures: u32,
    /// A surface from `recreate_surface` whose configuration failed. wgpu
    /// panics when such a surface is acquired from (it never had one that
    /// worked), so frames configure it again first and skip until it takes.
    surface_unconfigured: bool,
    /// The last `configure_surface` failed, so a resize to the same size configures it again.
    configure_failed: bool,
    /// The last frame's statistics, all of one frame (`show_stats`): its sections drawn
    /// (F3's `C:`, the world icon's check), section draws (face ranges and translucent
    /// sections) and the draw calls the backend issued for them. A CPU frame's are its own;
    /// in GPU frames (`gpu_culling`) they are the newest GPU frame's whose counts came back,
    /// a frame or a few earlier (`stats_lag`).
    pub drawn_sections: usize,
    pub section_draws: usize,
    pub section_draw_calls: usize,
    /// `draw_frame`'s frames past its early returns, and the one whose statistics are shown.
    frame_serial: u64,
    stats_frame: u64,
    gui_only: bool,
    pub uploaded_bytes: u64,
    started: Instant,
    /// The next frame to write to a PNG path (control socket, F2, world icon).
    pub screenshot: Option<ScreenshotRequest>,
    /// Readback outcome: CPU pixels for the game to approve before writing, or an error.
    pub screenshot_result: Option<std::result::Result<PendingScreenshot, String>>,
    screenshot_readbacks: screenshot_readback::Readbacks,
    /// Screenshot Quality (Horizon setting): a `scaled` screenshot's frame is this many
    /// times the game's resolution (1, 2, 4 or 8).
    pub screenshot_quality: u32,
    /// How many times the pending scaled screenshot ran out of video memory: each
    /// halves its size, down to the window's.
    screenshot_halvings: u32,
    /// Brightness option (lightmap gamma), 0..1.
    pub gamma: f32,
    /// Optional full-light lightmap (Horizon Extras).
    pub fullbright: bool,
    /// The Improved transparency option (`GameRenderer.useImprovedTransparency`).
    pub improved_transparency: bool,
    /// The last frame drew translucent blocks' cracks through its path (`translucent_cracks_transparent`).
    cracks_transparent: bool,
    /// Its passes and targets, made when first drawn with.
    oit: Option<oit::Oit>,
    /// Advance animated block textures (Horizon setting; vanilla always does).
    pub animated_textures: bool,
    present_modes: Vec<wgpu::PresentMode>,
    /// CPU copies of the section and far tile meshes uploaded while `render-capture` is on
    /// (`keep_capture_copies`, or `HORIZON_RENDER_CAPTURE` at creation); `None` otherwise.
    capture_copies: Option<capture::Copies>,
    /// A scene to write from the next frame (`horizon-ctl render-capture DIR`).
    pub capture: Option<capture::Request>,
    /// Outcome of the last capture: its summary, or the error.
    pub capture_result: Option<std::result::Result<serde_json::Value, String>>,
}
/// Every layer's mip levels, layer major (`first` is the first layer's
/// index into `settings`), made by `MipmapGenerator`.
/// Block sprite layers per texture array at most: the
/// `max_texture_array_layers` of most GPUs. Mods add sprites past it into more
/// arrays (terrain.wgsl's `sprite`); a GPU with fewer layers per array gets a
/// smaller split ([`layer_split`]).
pub(crate) const SPRITE_SPLIT: u32 = 2048;
/// A smaller split from `HORIZON_SPRITE_SPLIT` (dev only: vanilla's sprites
/// drawn from several arrays must look the same).
fn requested_split() -> Option<u32> {
    std::env::var("HORIZON_SPRITE_SPLIT")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|&n| (1..=SPRITE_SPLIT).contains(&n))
}
fn adapter_requested_split(info: &wgpu::AdapterInfo, asked: Option<u32>, n: u32) -> Option<u32> {
    // Metal can fail on big mipmapped arrays (#8471): 512 layers each, more only for n > 8 x 512.
    asked.or((info.backend == wgpu::Backend::Metal).then(|| n.div_ceil(SPRITE_ARRAYS).max(512)))
}
/// The split the CPU mip chains are cut by before the adapter is known.
pub(crate) fn sprite_split() -> u32 {
    requested_split().unwrap_or(SPRITE_SPLIT)
}
/// [`layer_split_in`] for terrain.wgsl's first [`SPRITE_ARRAYS`] arrays.
fn layer_split(
    max_layers: u32,
    gl: bool,
    requested: Option<u32>,
    layers: u32,
) -> std::result::Result<u32, String> {
    layer_split_in(max_layers, gl, requested, layers, SPRITE_ARRAYS)
}
/// The block sprite layers per texture array on an adapter that holds
/// `max_layers` layers per array: [`SPRITE_SPLIT`], `requested`
/// (`HORIZON_SPRITE_SPLIT`) or `max_layers`, whichever is smallest, with a full
/// array still fitting once [`array_layers`] pads it for OpenGL. Errors when
/// `layers` sprites need more than `arrays` arrays.
fn layer_split_in(
    max_layers: u32,
    gl: bool,
    requested: Option<u32>,
    layers: u32,
    arrays: u32,
) -> std::result::Result<u32, String> {
    let mut split = requested.unwrap_or(SPRITE_SPLIT).min(max_layers).max(1);
    if split > 1 && array_layers(split, gl) > max_layers {
        split -= 1;
    }
    if layers > split * arrays {
        return Err(format!(
            "GPU supports {max_layers} texture layers per array; {layers} block textures need \
             more than the {arrays} arrays of {split} Horizon draws from"
        ));
    }
    Ok(split)
}
/// Sprite arrays terrain.wgsl binds (`sprites`, `sprites_1`...).
pub(crate) const SPRITE_ARRAYS: u32 = 8;
/// The arrays it binds instead when a pack's block textures need more than
/// [`SPRITE_ARRAYS`] and the GPU samples enough textures per stage
/// ([`MORE_ARRAYS_TEXTURES`]): `sprites_8`... at bindings from [`MORE_ARRAYS_BINDING`].
/// Shader packs and native mods' draws still see the first [`SPRITE_ARRAYS`].
pub(crate) const MORE_SPRITE_ARRAYS: u32 = 16;
/// The binding of `sprites_8`, past group 0's others.
const MORE_ARRAYS_BINDING: u32 = 13;
/// Sampled textures per shader stage a GPU needs for [`MORE_SPRITE_ARRAYS`].
const MORE_ARRAYS_TEXTURES: u32 = 32;
/// The arrays terrain.wgsl binds on this device: [`SPRITE_ARRAYS`], or
/// [`MORE_SPRITE_ARRAYS`] once [`device::check_layers`] found a pack that needs them.
static BOUND_SPRITE_ARRAYS: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(SPRITE_ARRAYS);
pub(crate) fn bound_sprite_arrays() -> u32 {
    BOUND_SPRITE_ARRAYS.load(std::sync::atomic::Ordering::Relaxed)
}
/// The most sprite arrays terrain.wgsl binds on an adapter with `limits`: [`MORE_SPRITE_ARRAYS`]
/// where it samples [`MORE_ARRAYS_TEXTURES`] textures per stage, else [`SPRITE_ARRAYS`].
pub(crate) fn sprite_arrays_for(limits: &wgpu::Limits) -> u32 {
    if limits.max_sampled_textures_per_shader_stage >= MORE_ARRAYS_TEXTURES {
        MORE_SPRITE_ARRAYS
    } else {
        SPRITE_ARRAYS
    }
}
/// [`sprite_arrays_for`] the adapter the last renderer opened, set as it opens. Until one has
/// (a resource load that plans before the boot renderer is up), the arrays every GPU binds.
static ADAPTER_SPRITE_ARRAYS: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(SPRITE_ARRAYS);
/// The most sprite arrays the opened adapter binds: what a resource load fits its block
/// textures into (`sprites::max_layers`), so an adapter that binds eight gets the missing
/// texture for the rest instead of a renderer it can't build.
pub(crate) fn adapter_sprite_arrays() -> u32 {
    ADAPTER_SPRITE_ARRAYS.load(std::sync::atomic::Ordering::Relaxed)
}
fn note_adapter_sprite_arrays(limits: &wgpu::Limits) {
    ADAPTER_SPRITE_ARRAYS.store(
        sprite_arrays_for(limits),
        std::sync::atomic::Ordering::Relaxed,
    );
    let mut wait = ADAPTER_WAIT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    wait.noted = true;
    ADAPTER_NOTED.notify_all();
}
/// Whether a renderer is on its way ([`expect_adapter`]) and whether one has noted its
/// adapter ([`note_adapter_sprite_arrays`]).
struct AdapterWait {
    expected: bool,
    noted: bool,
}
static ADAPTER_WAIT: std::sync::Mutex<AdapterWait> = std::sync::Mutex::new(AdapterWait {
    expected: false,
    noted: false,
});
static ADAPTER_NOTED: std::sync::Condvar = std::sync::Condvar::new();
/// How long [`await_adapter`] waits for the renderer it expects: opening a device takes
/// seconds on some drivers, and a boot renderer that fails ends the game anyway.
const ADAPTER_WAIT_LIMIT: std::time::Duration = std::time::Duration::from_secs(20);
/// A window renderer opens beside the resource load about to start (the loading screen's):
/// a load whose block textures don't fit the eight arrays every GPU binds waits for its
/// adapter ([`await_adapter`]) instead of giving textures up that sixteen arrays would hold
/// (#21509).
pub fn expect_adapter() {
    ADAPTER_WAIT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .expected = true;
}
/// Wait, at most [`ADAPTER_WAIT_LIMIT`], until the renderer [`expect_adapter`] announced has
/// noted its adapter's sprite arrays. Returns at once once one has, or when none is expected.
pub(crate) fn await_adapter() {
    let wait = ADAPTER_WAIT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !wait.expected || wait.noted {
        return;
    }
    let (mut wait, result) = ADAPTER_NOTED
        .wait_timeout_while(wait, ADAPTER_WAIT_LIMIT, |wait| !wait.noted)
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if result.timed_out() {
        // No renderer is coming: later loads must not each wait this out again.
        wait.expected = false;
        log::warn!(
            "Horizon: no renderer reported its GPU within {} s; block textures are planned \
             for the {SPRITE_ARRAYS} sprite arrays every GPU binds",
            ADAPTER_WAIT_LIMIT.as_secs()
        );
    }
}
/// [`BOUND_SPRITE_ARRAYS`] for a renderer being built; unless it is built (`kept`), the
/// count from before comes back, so a renderer kept after a failed replacement still
/// builds shaders for the arrays its layout binds.
struct BoundArrays<'a> {
    count: &'a std::sync::atomic::AtomicU32,
    previous: u32,
    kept: bool,
}
impl<'a> BoundArrays<'a> {
    fn set(count: &'a std::sync::atomic::AtomicU32, arrays: u32) -> Self {
        let previous = count.swap(arrays, std::sync::atomic::Ordering::Relaxed);
        Self {
            count,
            previous,
            kept: false,
        }
    }
}
impl Drop for BoundArrays<'_> {
    fn drop(&mut self) {
        if !self.kept {
            self.count
                .store(self.previous, std::sync::atomic::Ordering::Relaxed);
        }
    }
}
/// The layers to give a square texture of `count` layers viewed as a 2D
/// array. wgpu's OpenGL backend picks a texture's target from its layer
/// count when it is created: one layer makes a 2D texture and a multiple of
/// six a cube map, neither of which can be viewed as an array.
pub(crate) fn array_layers(count: u32, gl: bool) -> u32 {
    match count {
        _ if !gl => count,
        0 | 1 => 2,
        n if n % 6 == 0 => n + 1,
        n => n,
    }
}
/// The views of terrain.wgsl's sprite arrays, the unused ones a 1-layer
/// stand-in.
fn sprite_views(
    textures: &[wgpu::Texture],
    unused: &wgpu::TextureView,
    mips: Option<u32>,
    arrays: u32,
) -> Vec<wgpu::TextureView> {
    (0..arrays as usize)
        .map(|i| match textures.get(i) {
            Some(t) => t.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                mip_level_count: mips,
                ..Default::default()
            }),
            None => unused.clone(),
        })
        .collect()
}
/// The block sprites sampled sharp, for native mods (`WorldDrawn::block_sprites`): nearest,
/// repeating, the nearest mip level.
const SPRITE_NEAREST: wgpu::SamplerDescriptor<'static> = wgpu::SamplerDescriptor {
    label: Some("Block sprites (nearest)"),
    address_mode_u: wgpu::AddressMode::Repeat,
    address_mode_v: wgpu::AddressMode::Repeat,
    address_mode_w: wgpu::AddressMode::ClampToEdge,
    mag_filter: wgpu::FilterMode::Nearest,
    min_filter: wgpu::FilterMode::Nearest,
    mipmap_filter: wgpu::MipmapFilterMode::Nearest,
    lod_min_clamp: 0.0,
    lod_max_clamp: 32.0,
    compare: None,
    anisotropy_clamp: 1,
    border_color: None,
};
/// The terrain sprites' sampler: LevelRenderer.chunkLayerSampler's linear one (clamped to the
/// edge) in every Texture Filtering mode, with `anisotropy` samples when it is above 1 (wgpu
/// then needs a linear mipmap filter too).
fn sprite_sampler_descriptor(anisotropy: u16) -> wgpu::SamplerDescriptor<'static> {
    wgpu::SamplerDescriptor {
        label: Some("Block sprites (filtered)"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        anisotropy_clamp: anisotropy,
        ..Default::default()
    }
}
/// `Options.maxAnisotropyValue` for a `maxAnisotropyBit`: `1 << bit`, at most wgpu's 16.
fn sampler_anisotropy(bit: i32) -> u16 {
    1u16 << bit.clamp(0, 4)
}
/// The anisotropy bit a classic pack's stitched atlas is padded for: vanilla's `Stitcher`
/// counts Max Anisotropy only with anisotropic filtering on (`pack_terrain_inputs`).
fn pack_anisotropy_bit(filtering: u32, anisotropy: u16) -> u32 {
    if filtering == 2 {
        u32::from(anisotropy.max(1)).trailing_zeros()
    } else {
        0
    }
}
/// Whether a change of the anisotropy moves the padding of a classic pack's stitched atlas:
/// vanilla's `Stitcher` pads by `1 << mip << max(bit - 1, 0)`, so only 4x and 8x anisotropy
/// differ from no anisotropy, and a running pack whose atlas layout moves must be reloaded.
fn pack_atlas_padding_changes(
    old_filtering: u32,
    old_anisotropy: u16,
    filtering: u32,
    anisotropy: u16,
) -> bool {
    pack_anisotropy_bit(old_filtering, old_anisotropy).saturating_sub(1)
        != pack_anisotropy_bit(filtering, anisotropy).saturating_sub(1)
}
/// Uniform `Globals::filtering` for `terrain.wgsl`: mode, sprite width, single-texel mip level
/// (or 0 when the views stop before one), and `log2(sprite_width)`.
fn filtering_uniform(texture_filtering: u32, sprite_width: u32, mipmaps: u32) -> [f32; 4] {
    let size = sprite_width as f32;
    // The views' last level (`rebuild_terrain_group`), when a sprite is one texel
    // there: RGSS takes one tap from it on (terrain.wgsl's `rotated_grid`).
    let single = if sprite_width.checked_shr(mipmaps) == Some(1) {
        mipmaps as f32
    } else {
        0.0
    };
    [texture_filtering as f32, size, single, size.max(1.0).log2()]
}
/// terrain.wgsl's group 0.
pub(in crate::gfx) fn terrain_group(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::BindGroupLayout,
    globals: &wgpu::Buffer,
    sprites: &[wgpu::TextureView],
    sprite_sampler: &wgpu::Sampler,
    lightmap: &wgpu::TextureView,
    lightmap_sampler: &wgpu::Sampler,
    emission_thresholds: &wgpu::TextureView,
) -> wgpu::BindGroup {
    let view = |binding, view| wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::TextureView(view),
    };
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: globals.as_entire_binding(),
            },
            view(1, &sprites[0]),
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(sprite_sampler),
            },
            view(3, lightmap),
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::Sampler(lightmap_sampler),
            },
            view(5, &sprites[1]),
            view(6, &sprites[2]),
            view(7, &sprites[3]),
            view(8, &sprites[4]),
            view(9, &sprites[5]),
            view(10, &sprites[6]),
            view(11, &sprites[7]),
            view(12, emission_thresholds),
        ]
        .into_iter()
        .chain(
            sprites
                .iter()
                .enumerate()
                .skip(SPRITE_ARRAYS as usize)
                .map(|(i, s)| view(MORE_ARRAYS_BINDING + i as u32 - SPRITE_ARRAYS, s)),
        )
        .collect::<Vec<_>>(),
    })
}
/// CPU texture uploads prepared by the resource worker. Consumed by renderer
/// construction so the temporary mip chains are released after GPU upload.
pub struct PreparedTextures {
    sprites: Vec<(Vec<u8>, u32)>,
    /// The sprite layers per array `sprites` is cut by.
    split: u32,
    /// Per block-sprite layer: whether any texel has alpha > 252.
    sprite_has_opaque_alpha: Vec<bool>,
    forcefield: (Vec<u8>, u32),
    /// The LabPBR maps' mip chains (normals, specular), their levels, layers and size.
    pbr: Option<(Vec<u8>, Vec<u8>, u32, u32, u32)>,
    /// The HUD atlas's texture, when the GPU has it already ([`Self::with_atlas`]).
    atlas: Option<wgpu::Texture>,
    /// The textures `sprites` and `pbr` became ([`Self::uploaded`]).
    uploaded: Option<SpriteTextures>,
}
/// The block sprites' arrays, their mip levels, and each one's LabPBR maps (normals, specular).
struct SpriteTextures {
    sprites: Vec<wgpu::Texture>,
    levels: u32,
    pbr: Option<Vec<[wgpu::Texture; 2]>>,
}
/// A renderer's GPU, for uploads on another thread ([`PreparedTextures::uploaded`]).
pub struct Gpu {
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
}
/// Every level of `layers` square RGBA layers of `size`, each the mean of four texels of the
/// one above, layer major: the LabPBR maps' mips (their channels are data, not colour).
fn box_mip_chain(pixels: &[u8], size: u32, layers: u32) -> Vec<u8> {
    let layer_bytes = (size * size * 4) as usize;
    let mut out = Vec::new();
    for layer in pixels.chunks_exact(layer_bytes).take(layers as usize) {
        let mut level = layer.to_vec();
        let mut side = size as usize;
        out.extend_from_slice(&level);
        while side > 1 {
            let half = side / 2;
            let mut next = Vec::with_capacity(half * half * 4);
            for y in 0..half {
                for x in 0..half {
                    for c in 0..4 {
                        let at = |dx: usize, dy: usize| {
                            u32::from(level[((2 * y + dy) * side + 2 * x + dx) * 4 + c])
                        };
                        next.push(((at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1) + 2) / 4) as u8);
                    }
                }
            }
            out.extend_from_slice(&next);
            level = next;
            side = half;
        }
    }
    out
}
impl PreparedTextures {
    pub fn new(
        pixels: &[u8],
        size: u32,
        layers: u32,
        settings: &[crate::mipmap::Settings],
        forcefield: (&[u8], u32),
    ) -> Self {
        Self::with_split(pixels, size, layers, settings, forcefield, sprite_split())
    }

    fn with_split(
        pixels: &[u8],
        size: u32,
        layers: u32,
        settings: &[crate::mipmap::Settings],
        forcefield: (&[u8], u32),
        split: u32,
    ) -> Self {
        let layer_bytes = (size * size * 4) as usize;
        let sprites: Vec<_> = (0..layers.div_ceil(split).max(1))
            .map(|array| {
                let first = array * split;
                let count = layers.saturating_sub(first).clamp(1, split);
                let start = (first as usize * layer_bytes).min(pixels.len());
                mip_chain(&pixels[start..], size, settings, first, count)
            })
            .collect();
        // Scan the uploaded chains, not the base pixels: a mip level's alpha
        // can exceed the base level's (cutout strategies scale and bias alpha
        // towards coverage), and the OIT bounds shader samples those levels.
        // Each layer's slice of its array's chain holds every level's texels.
        let levels = size.trailing_zeros() + 1;
        let chain_bytes: usize = (0..levels).map(|l| layer_bytes >> (2 * l)).sum();
        let stride = split.max(1) as usize;
        let sprite_has_opaque_alpha = (0..layers as usize)
            .map(|layer| {
                let (array, within) = (layer / stride, layer % stride);
                sprites
                    .get(array)
                    .and_then(|(chain, _)| {
                        chain.get(within * chain_bytes..(within + 1) * chain_bytes)
                    })
                    .is_some_and(|slice| slice.as_chunks::<4>().0.iter().any(|p| p[3] > 252))
            })
            .collect();
        Self {
            sprites,
            split,
            sprite_has_opaque_alpha,
            forcefield: mip_chain(forcefield.0, forcefield.1, &[], 0, 1),
            pbr: None,
            atlas: None,
            uploaded: None,
        }
    }

    /// The block sprites' and LabPBR maps' textures of `size` and `layers`, unless
    /// [`Self::uploaded`] made them already.
    fn sprite_textures(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        gl: bool,
        size: u32,
        layers: u32,
    ) -> SpriteTextures {
        if let Some(textures) = self.uploaded.take() {
            return textures;
        }
        let split = self.split;
        let mut mip_levels = 1;
        // Keep every colour layer's companion, split by the same device limit. Native
        // material stages read the first array; terrain packs stitch all of them.
        let pbr = self
            .pbr
            .take()
            .map(|(normals, specular, levels, map_layers, size)| {
                let layer_bytes = normals.len() / map_layers as usize;
                (0..map_layers.div_ceil(split))
                    .map(|array| {
                        let first = array * split;
                        let used = (map_layers - first).min(split);
                        let count = array_layers(used, gl);
                        [("LabPBR normals", &normals), ("LabPBR specular", &specular)].map(
                            |(label, data)| {
                                let start = first as usize * layer_bytes;
                                let mut data =
                                    data[start..start + used as usize * layer_bytes].to_vec();
                                data.resize(layer_bytes * count as usize, 0);
                                upload::create_texture_with_data(
                                    device,
                                    queue,
                                    &wgpu::TextureDescriptor {
                                        label: Some(label),
                                        size: wgpu::Extent3d {
                                            width: size,
                                            height: size,
                                            depth_or_array_layers: count,
                                        },
                                        mip_level_count: levels,
                                        sample_count: 1,
                                        dimension: wgpu::TextureDimension::D2,
                                        format: wgpu::TextureFormat::Rgba8Unorm,
                                        usage: wgpu::TextureUsages::TEXTURE_BINDING
                                            | wgpu::TextureUsages::COPY_SRC
                                            | wgpu::TextureUsages::COPY_DST,
                                        view_formats: &[],
                                        texture_binding_view_dimension: None,
                                    },
                                    &data,
                                )
                            },
                        )
                    })
                    .collect()
            });
        let sprites = std::mem::take(&mut self.sprites)
            .into_iter()
            .enumerate()
            .map(|(array, (mut mips, levels))| {
                let first = array as u32 * split;
                let used = layers.saturating_sub(first).clamp(1, split);
                let count = array_layers(used, gl);
                // The extra layers are empty.
                mips.resize(mips.len() / used as usize * count as usize, 0);
                mip_levels = levels;
                upload::create_texture_with_data(
                    device,
                    queue,
                    &wgpu::TextureDescriptor {
                        label: Some("Block sprites"),
                        size: wgpu::Extent3d {
                            width: size,
                            height: size,
                            depth_or_array_layers: count,
                        },
                        mip_level_count: levels,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING
                            | wgpu::TextureUsages::COPY_DST
                            // Shader packs' atlas copies them (pack_atlas.rs).
                            | wgpu::TextureUsages::COPY_SRC
                            | wgpu::TextureUsages::STORAGE_BINDING,
                        view_formats: &[],
                        texture_binding_view_dimension: None,
                    },
                    &mips,
                )
            })
            .collect();
        SpriteTextures {
            sprites,
            levels: mip_levels,
            pbr,
        }
    }
    /// Make the block sprites' textures on `gpu` now, for a renderer that takes over from the
    /// one it is of: on a thread beside a menu that keeps drawing (#27765). Left to that renderer
    /// on OpenGL, whose one context the menu's frames would wait for, and where the GPU can't
    /// hold `layers`.
    pub fn uploaded(self, gpu: &Gpu, size: u32, layers: u32) -> Self {
        let Ok((_, split)) = check_layers(&gpu.adapter, layers) else {
            return self;
        };
        if gpu.adapter.get_info().backend == wgpu::Backend::Gl {
            return self;
        }
        let mut prepared = self.resplit(layers, split);
        let textures = prepared.sprite_textures(&gpu.device, &gpu.queue, false, size, layers);
        prepared.uploaded = Some(textures);
        prepared
    }
    /// The atlas texture of a renderer that is going away, made from the same `HudAtlas`: the
    /// new renderer draws from it, and nothing is unpacked or uploaded again.
    pub fn with_atlas(mut self, atlas: Option<wgpu::Texture>) -> Self {
        self.atlas = atlas;
        self
    }
    /// Whether the renderer needs no pixels of the HUD atlas.
    pub fn has_atlas(&self) -> bool {
        self.atlas.is_some()
    }

    /// With the resource packs' LabPBR `normals` and `specular` maps (`layers` layers of
    /// `size`, as `RenderAssets` holds them; nothing when empty).
    pub fn with_pbr(mut self, normals: &[u8], specular: &[u8], size: u32, layers: u32) -> Self {
        if !normals.is_empty() {
            self.pbr = Some((
                box_mip_chain(normals, size, layers),
                box_mip_chain(specular, size, layers),
                size.trailing_zeros() + 1,
                layers,
                size,
            ));
        }
        self
    }

    /// The same mip chains cut by `split` layers per array: chains made before
    /// the adapter was known, for a GPU with fewer layers per array.
    fn resplit(mut self, layers: u32, split: u32) -> Self {
        if self.split == split || layers <= split.min(self.split) {
            self.split = split;
            return self;
        }
        let levels = self.sprites[0].1;
        let all: Vec<u8> = self
            .sprites
            .drain(..)
            .flat_map(|(bytes, _)| bytes)
            .collect();
        // Every layer's mip levels are contiguous (layer major).
        let layer_bytes = all.len() / layers as usize;
        self.sprites = all
            .chunks(layer_bytes * split as usize)
            .map(|chunk| (chunk.to_vec(), levels))
            .collect();
        self.split = split;
        self
    }
}

fn mip_chain(
    pixels: &[u8],
    size: u32,
    settings: &[crate::mipmap::Settings],
    first: u32,
    layers: u32,
) -> (Vec<u8>, u32) {
    let levels = size.trailing_zeros() + 1;
    let layer_bytes = (size * size * 4) as usize;
    // Exactly the chain's size: cached animation frames count their capacity.
    let chain_bytes: usize = (0..levels).map(|l| layer_bytes >> (2 * l)).sum();
    let mut out = vec![0u8; chain_bytes * layers as usize];
    // Every layer makes its own mips from its own pixels, and a pack's array holds
    // thousands of them: the layers run on every thread, in chunks so a worker
    // takes one chunk at a time. Each chunk writes straight into its slice of
    // `out`, so no chunk chain is built only to be copied into it; the chunks
    // are layer major by construction.
    if !out.is_empty() {
        const LAYERS_PER_CHUNK: u32 = 16;
        let queue = std::sync::Mutex::new(
            out.chunks_mut(chain_bytes * LAYERS_PER_CHUNK as usize)
                .enumerate()
                .map(|(chunk, slice)| (chunk as u32 * LAYERS_PER_CHUNK, slice))
                .collect::<Vec<_>>(),
        );
        let process = |start: u32, slice: &mut [u8]| {
            mip_chain_layers(
                &pixels[start as usize * layer_bytes..],
                size,
                settings,
                first + start,
                (layers - start).min(LAYERS_PER_CHUNK),
                levels - 1,
                layer_bytes,
                chain_bytes,
                slice,
            );
        };
        let threads =
            horizon_threads::worker_count().min(layers.div_ceil(LAYERS_PER_CHUNK) as usize);
        if threads <= 1 {
            let queue = queue
                .into_inner()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            for (start, slice) in queue {
                process(start, slice);
            }
        } else {
            std::thread::scope(|scope| {
                for _ in 0..threads {
                    scope.spawn(|| {
                        loop {
                            let next = queue
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .pop();
                            let Some((start, slice)) = next else {
                                break;
                            };
                            process(start, slice);
                        }
                    });
                }
            });
        }
    }
    debug_assert_eq!(out.len(), chain_bytes * layers as usize);
    (out, levels)
}

/// The mip chain of `layers` layers from `pixels` that start at layer `first`,
/// written into `out` (exactly `chain_bytes` per layer): each layer's base
/// level followed by its reductions, layer major.
fn mip_chain_layers(
    pixels: &[u8],
    size: u32,
    settings: &[crate::mipmap::Settings],
    first: u32,
    layers: u32,
    levels: u32,
    layer_bytes: usize,
    chain_bytes: usize,
    out: &mut [u8],
) {
    for layer in 0..layers as usize {
        let src = &pixels[layer * layer_bytes..(layer + 1) * layer_bytes];
        let s = settings
            .get(first as usize + layer)
            .copied()
            .unwrap_or_default();
        let has_transparent = s.has_transparent || src.as_chunks::<4>().0.iter().any(|p| p[3] == 0);
        let settings = crate::mipmap::Settings {
            has_transparent,
            ..s
        };
        let dst = &mut out[layer * chain_bytes..(layer + 1) * chain_bytes];
        if crate::mipmap::generate_mean_into(src, size, levels, settings, dst) {
            continue;
        }
        let base = crate::mipmap::Image {
            width: size,
            height: size,
            pixels: src.as_chunks::<4>().0.to_vec(),
        };
        let mut cursor = 0;
        for image in crate::mipmap::generate(base, levels, settings) {
            for px in &image.pixels {
                dst[cursor..cursor + 4].copy_from_slice(px);
                cursor += 4;
            }
        }
        debug_assert_eq!(cursor, dst.len());
    }
}
mod device;
pub use device::*;
/// Logs a step of the renderer's start, for a native crash in the graphics
/// driver: it leaves no panic or crash report, so the log's last line is the
/// only sign of where the game stopped. The log file is written unbuffered;
/// the flush is for loggers that buffer.
fn startup_step(step: std::fmt::Arguments) {
    log::info!("Horizon renderer: {step}");
    log::logger().flush();
}
/// How far the first frame on a new device got, for `startup_step`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum FirstFrame {
    Acquire,
    Submit,
    Drawn,
}
fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}
impl Renderer {
    /// Uploads one generation of prepared geometry. A failed upload leaves the previous
    /// generation in place.
    pub fn install_prepared_models(
        &mut self,
        generation: u64,
        vertices: &[PreparedModelVertex],
        ranges: Vec<Option<(u32, u32)>>,
    ) -> Result<()> {
        if vertices.is_empty() {
            self.prepared.models = None;
            return Ok(());
        }
        let next = PreparedModels::create(
            &self.device,
            &self.reuse,
            &self.entity_bindings,
            prepared_model::prepared_attachment(self.output.frame.format),
            generation,
            vertices,
            ranges,
        )?;
        self.prepared.models = Some(next);
        Ok(())
    }

    /// The uploaded generation, when a prepared buffer is resident.
    pub fn prepared_generation(&self) -> Option<u64> {
        self.prepared
            .models
            .as_ref()
            .map(|models| models.generation())
    }

    /// Hand off this frame's draws in entity-stream order, returning the previous allocation.
    pub fn stage_prepared_draws(&mut self, draws: &mut Vec<PreparedModelDraw>) {
        std::mem::swap(&mut self.prepared.draws, draws);
        draws.clear();
    }

    /// Whether blocks staged as instances are drawn like their vertices in the entity stream:
    /// not while something reads that stream's vertices for motion (frame generation, the
    /// motion guide), a resource pack's own entity shaders draw it, or
    /// [`BlockInstances::usable`] says no.
    pub fn instances_blocks(&self) -> bool {
        self.core_models.is_none()
            && !self.frame_gen.on
            && !self.draws_motion_guide()
            && BlockInstances::usable(&self.device.limits())
    }

    /// This frame's blocks drawn as instances, their runs among the prepared draws. Leaves
    /// `blocks` with an earlier frame's room.
    pub fn stage_block_instances(&mut self, blocks: &mut BlockInstances) {
        std::mem::swap(&mut self.prepared.block_instances, blocks);
    }

    /// How many of `incoming` copies still fit after `already` are staged.
    pub fn prepared_instance_room(&self, already: u64, incoming: usize) -> usize {
        prepared_model::prepared_instance_room_for(
            already,
            incoming,
            self.device.limits().max_buffer_size,
        )
    }

    fn finish_prepared_frame(&mut self) {
        prepared_model::finish_staged(&mut self.prepared.draws);
        self.prepared.cuts.clear();
        self.prepared.ranges.clear();
    }

    /// The window whose surface was configured, including a replacement at startup.
    pub fn surface_window(&self) -> &Arc<Window> {
        &self.window
    }

    /// Classifies this renderer's active GPU adapter + system RAM for first-launch presets.
    pub fn hardware_tier(&self) -> crate::graphics::HardwareTier {
        crate::graphics::detect_hardware_tier(&self.adapter.get_info(), horizon_system::ram_bytes())
    }
    /// The first-person hand's quads, which follow `first` quads of the entity buffer.
    fn draw_hand(&self, pass: &mut wgpu::RenderPass<'_>, quads: u32, first: u32) {
        pass.set_pipeline(&self.feature_pipelines.entity);
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.set_vertex_buffer(0, self.entity_buffer.slice(..));
        self.draw_hand_runs(pass, quads, (first * 4) as i32);
    }

    fn draw_hand_runs(&self, pass: &mut wgpu::RenderPass<'_>, quads: u32, first_vertex: i32) {
        if self.entity_dynamic.hand_runs.is_empty() {
            pass.set_bind_group(0, &self.hand_group, &[]);
            pass.draw_indexed(0..quads * 6, first_vertex, 0..1);
            return;
        }
        for (handle, range) in &self.entity_dynamic.hand_runs {
            let group = handle
                .and_then(|h| self.entity_dynamic.hand_group(h))
                .unwrap_or(&self.hand_group);
            pass.set_bind_group(0, group, &[]);
            let count = range.end - range.start;
            pass.draw_indexed(0..count * 6, first_vertex + (range.start * 4) as i32, 0..1);
        }
    }
    /// The shared atlas's LabPBR maps (`HudAtlas::material_maps`), uploaded for the shader packs
    /// loaded from now on; a map too large for this GPU is left out.
    pub fn set_shared_material_maps(&mut self, maps: &[Option<crate::paged_maps::PagedMap>; 2]) {
        let limit = self.device.limits().max_texture_dimension_2d;
        let sizes: Vec<String> = (maps.iter().zip(["normals", "specular"]))
            .filter_map(|(m, name)| {
                m.as_ref()
                    .map(|m| format!("{name} {}x{}", m.width, m.height))
            })
            .collect();
        if !sizes.is_empty() {
            let bytes: usize = maps.iter().flatten().map(|m| m.pixels.len()).sum();
            log::info!(
                "shared atlas LabPBR maps: {} ({:.1} MiB)",
                sizes.join(", "),
                bytes as f64 / f64::from(1 << 20)
            );
        }
        self.shared_material_maps = maps.each_ref().map(|map| {
            let map = map.as_ref().filter(|m| m.width.max(m.height) <= limit)?;
            Some(self.device.create_texture_with_data(
                &self.queue,
                &wgpu::TextureDescriptor {
                    label: Some("Shared atlas material map"),
                    size: wgpu::Extent3d {
                        width: map.width,
                        height: map.height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                &map.pixels,
            ))
        });
    }
    /// The pack's custom sky layer textures (`crate::custom_sky::load`).
    pub fn set_custom_sky(&mut self, pack: &dyn crate::custom_sky::SkyLayers) {
        self.sky.custom.set_pack(&self.device, &self.queue, pack);
    }
    /// The custom sky layers the next frame draws (`SkyLayers::draws`): the game refills it each
    /// frame, empty when the world's sky has none.
    pub fn custom_sky_draws(&mut self) -> &mut Vec<crate::custom_sky::Draw> {
        &mut self.sky.custom_draws
    }
    /// The resource packs' `core/rendertype_lines` (`HudAtlas::lines_shader`) for the block
    /// outline, or the built-in one.
    pub fn set_lines_shader(&mut self, program: Option<&crate::core_shader::CoreProgram>) {
        let format = self.output.frame.format;
        // A pack's GLSL writes vanilla's gamma: a frame of linear light keeps the built-in one.
        let program = program.filter(|_| !self.output.frame.linear_light);
        self.lines.core =
            program.and_then(|program| core_lines::CoreLines::new(&self.device, format, program));
    }
    /// The resource packs' sky disc, stars, and sunrise/sunset programs, or the built-in sky.
    pub fn set_sky_shaders(
        &mut self,
        disc: Option<&crate::core_shader::CoreProgram>,
        stars: Option<&crate::core_shader::CoreProgram>,
        sunrise: Option<&crate::core_shader::CoreProgram>,
    ) {
        // As `set_lines_shader`: not on a frame of linear light.
        let keep = !self.output.frame.linear_light;
        self.sky.core = core_sky::CoreSky::new(
            &self.device,
            self.output.frame.format,
            disc.filter(|_| keep),
            stars.filter(|_| keep),
            sunrise.filter(|_| keep),
        );
    }
    /// Pictures for the CPU path, used when no `core/lightmap` shader draws the texture.
    pub fn set_light_palettes(&mut self, palettes: Option<Arc<dyn crate::pack_hooks::Lightmaps>>) {
        self.light_palettes = palettes;
        self.lightmap_key = None;
    }
    /// The GPU this renderer draws on.
    pub fn gpu(&self) -> Gpu {
        Gpu {
            adapter: self.adapter.clone(),
            device: self.device.clone(),
            queue: self.queue.clone(),
        }
    }
    /// The streaks of `atlas`'s rain and snow sprites, which the renderer
    /// holds, so the classic weather pass can draw only those.
    pub fn set_weather_streaks(&mut self, atlas: &crate::hud::HudAtlas) {
        for (kind, name) in crate::weather::SPRITES.into_iter().enumerate() {
            let rect = (atlas.sprites.get(name)).map_or([0.0; 2], |r| [r.u0, r.v0]);
            let streaks = atlas.weather_streaks[kind].as_deref();
            self.weather.set_streaks(&self.queue, kind, rect, streaks);
        }
    }
    /// The resource packs' `core/position_tex_color` on the underwater overlay
    /// (`HudAtlas::water_shader`) over `misc/underwater` of `atlas`, or the native overlay.
    pub fn set_water_shader(
        &mut self,
        program: Option<&crate::core_shader::CoreProgram>,
        atlas: &crate::hud::HudAtlas,
    ) {
        let sprite = "misc/underwater";
        self.core_water = program
            .zip(self.hud.atlas_texture.as_ref())
            .zip(atlas.sprites.get(sprite))
            .and_then(|((program, source), &rect)| {
                core_water::CoreWater::new(
                    &self.device,
                    &self.queue,
                    self.output.frame.overlay_format,
                    program,
                    source,
                    rect,
                    atlas.flags.get(sprite).copied().unwrap_or_default(),
                )
            });
    }
    /// A resource pack's `core/lightmap` (`HudAtlas::lightmap_shader`), which draws the
    /// lightmap texture in place of the CPU-built table.
    pub fn set_lightmap_shader(&mut self, program: Option<&crate::core_shader::CoreProgram>) {
        self.pack_lightmap =
            program.and_then(|p| core_lightmap::PackLightmap::new(&self.device, p));
        // The next frame draws the lightmap again, whichever shader won.
        self.lightmap_uploaded = false;
        self.lightmap_key = None;
        self.lightmap_from_cpu = false;
    }
    /// Resource-pack `core/item` and `core/entity`, bound to this generation's material images.
    pub fn set_core_model_shaders(
        &mut self,
        atlas: &crate::hud::HudAtlas,
        item_sheet: &std::collections::HashMap<String, crate::hud::Rect>,
        gui_lights: [[glam::Vec3; 2]; 2],
    ) -> std::collections::HashMap<String, crate::hud::Rect> {
        self.core_models = self.hud.atlas_texture.as_ref().and_then(|source| {
            core_models::World::new(
                &self.device,
                &self.queue,
                self.output.frame.format,
                source,
                atlas,
                (&self.lightmap_view, &self.lightmap_sampler),
            )
        });
        let gui = self.hud.atlas_texture.as_ref().and_then(|source| {
            core_models::Gui::new(
                &self.device,
                &self.queue,
                self.output.frame.overlay_format,
                self.hud.pack_model_coverage(),
                source,
                atlas,
                item_sheet,
                gui_lights,
                (&self.lightmap_view, &self.lightmap_sampler),
            )
        });
        let Some((gui, sprites)) = gui else {
            self.hud.pack_item = None;
            return Default::default();
        };
        self.hud.pack_item = Some(gui);
        sprites
    }
    /// LevelRenderer.submitBlockOutline: the buffer holds `edges` per stroke, the black
    /// secondary stroke first when high contrast is on.
    #[horizon_mod_api_macros::replaceable]
    fn draw_outline(&self, pass: &mut wgpu::RenderPass<'_>, edges: u32, high_contrast: bool) {
        pass.set_vertex_buffer(0, self.lines.outline.slice(..));
        // Both strokes are LINES: a pack's rendertype_lines draws them.
        if let Some(lines) = &self.lines.core {
            if high_contrast {
                lines.draw(pass, true, 0..edges);
            }
            let first = if high_contrast { edges } else { 0 };
            lines.draw(pass, false, first..first + edges);
            pass.set_bind_group(0, &self.group, &[]);
            return;
        }
        if high_contrast {
            pass.set_pipeline(&self.lines.secondary);
            pass.draw(0..4, 0..edges);
        }
        pass.set_pipeline(&self.lines.outline_pipeline);
        let first = if high_contrast { edges } else { 0 };
        pass.draw(0..4, first..first + edges);
    }
    /// The terrain's `quads` quad indices: `None` when the device would not make the
    /// buffer, a lost or full one (#15464).
    fn quad_indices(device: &wgpu::Device, quads: u32) -> Option<wgpu::Buffer> {
        rt::query::quad_indices(device, quads)
    }
    /// Room in the indirect buffer for the arguments of `draws` draws, grown to the next power
    /// of two: `false` where video memory had none (#13624, warned of once as `kind`), the
    /// buffer left as it was.
    /// Takes the fields it changes rather than `self`, so a frame can grow the buffer while it
    /// still holds other fields of the renderer.
    fn grow_indirect(
        device: &wgpu::Device,
        indirect: &mut wgpu::Buffer,
        indirect_capacity: &mut u64,
        draws: usize,
        kind: frame_targets::Kind,
    ) -> bool {
        if draws as u64 <= *indirect_capacity {
            return true;
        }
        // A scaled screenshot's `made` checks nothing, and a buffer that failed would replace
        // this one: the shadow's draws stay in the flat list instead (`pack_shadow_indirect`).
        if matches!(kind, frame_targets::Kind::ShadowDraws) && frame_targets::screenshot_frame() {
            return false;
        }
        let capacity = (draws as u64).next_power_of_two();
        let made = frame_targets::made(device, kind, || {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Section draws"),
                size: capacity * 20,
                usage: wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        let Some(buffer) = made else {
            return false;
        };
        *indirect_capacity = capacity;
        *indirect = buffer;
        true
    }

    /// A window frame was given up (#13624). Where video memory stays full, every frame would
    /// be: black frames, or the last one held, behind one warning. After `GIVEN_UP_LIMIT` in a
    /// row the game ends, as running out of memory did before.
    fn frame_given_up(&mut self) {
        self.static_entities.pool.clear();
        // Its last frame may be this one, never shown, and its target one that failed to be made.
        self.motion_guide = None;
        self.world_post.drop_motion();
        self.given_up += 1;
        if self.given_up >= GIVEN_UP_LIMIT {
            panic!(
                "Horizon renderer: video memory is full: {GIVEN_UP_LIMIT} frames in a row could                  not be drawn (#13624)"
            );
        }
    }
    /// After a frame given up whose uploads never reached the GPU (#13624): what frames upload
    /// only when it changes is uploaded again.
    fn upload_again(&mut self) {
        self.world_primitives.pipelines.forget();
        // The kept terrain shadow was saved by commands that never ran.
        if let Some(native) = &mut self.external {
            native.forget_kept_shadow();
        }
        if let Some((_, Some(pack))) = &mut self.pack_post {
            external::ExternalPipeline::forget_kept_shadow(pack);
        }
        self.lightmap_uploaded = false;
        self.lightmap_key = None;
        self.lightmap_from_cpu = false;
        self.static_entities.catalog_revision = 0;
        for section in self.static_entities.sections.values_mut() {
            section.revision = 0;
            section.origin = None;
        }
        // The camera's transform was written by commands that never ran.
        self.static_entities.camera = None;
        self.clouds.rebuild.forget();
        self.border.stale = true;
        self.animated.sprites.forget();
        self.animated.materials.forget();
        self.animated.tick.forget();
        self.animated.last_hud_tick = None;
        self.hud.forget_pictures();
        // The given-up frame's commands never reached the GPU, so TAA history from it is
        // stale (including an external-upscaler handoff recorded into its encoder): the
        // next frame resets instead of sampling it.
        self.world_post.forget_history();
        if let Some(gpu) = &mut self.gpu_culling {
            gpu.forget();
        }
        if let Some(vis) = &mut self.visbuf {
            vis.forget();
        }
        if let Some(mesh_terrain) = &mut self.mesh_terrain {
            mesh_terrain.forget_uploads();
        }
        // Its arena ranges' seen bits were to be cleared, as after `abandon_frame`.
        if let Some(quads) = &mut self.quad_cull {
            quads.remake();
        }
        if let Some(skin) = &mut self.entity_skin {
            skin.forget_uploads();
        }
        if let Some(rt) = &mut self.ray_scene {
            rt.forget(&self.device);
        }
        for section in self.sections.values_mut() {
            section.sort.forget();
        }
        for tile in self.lods.values_mut() {
            for mesh in tile.meshes_mut() {
                mesh.sort.forget();
            }
        }
    }
    /// The atlas patches of the frame the submit thread gave up (#13624), uploaded again.
    fn upload_handed_patches(&mut self) {
        if self.handed_patches.is_empty() {
            return;
        }
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Horizon atlas patches"),
            });
        self.hud
            .upload_patches(&mut self.uploads, &mut encoder, &self.handed_patches);
        self.uploads.finish(&encoder);
        self.queue.submit([encoder.finish()]);
        self.handed_patches.clear();
    }
    /// The index buffer of `quads` quads, for a frame that grows one: `None` where there was no
    /// room for it (#13624).
    fn grown_quad_indices(
        device: &wgpu::Device,
        queue: &submit::Queue,
        quads: u32,
    ) -> Option<wgpu::Buffer> {
        frame_targets::made(device, frame_targets::Kind::Buffers, || {
            rt::query::written_quad_indices(device, queue, quads)
        })
    }
    fn offscreen_target(
        device: &wgpu::Device,
        config: &wgpu::SurfaceConfiguration,
    ) -> wgpu::Texture {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Offscreen frame"),
            size: wgpu::Extent3d {
                width: config.width,
                height: config.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: config.format,
            usage: config.usage,
            view_formats: &config.view_formats,
            texture_binding_view_dimension: None,
        })
    }
    /// Hand the window surface over to the renderer that replaces this one on
    /// the same device (it takes `spare_surface`).
    #[horizon_mod_api_macros::replaceable]
    pub fn release_surface(&mut self) {
        self.finish_surface_work();
        *self
            .spare_surface
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            self.surface.take().and_then(|s| Arc::try_unwrap(s).ok());
    }

    fn finish_surface_work(&mut self) {
        self.frame_gen.stop();
        self.stop_display_reader();
        self.queue.wait();
    }

    /// Android destroys the native window after the suspend callback. Drop both
    /// surface slots and join any threads holding the old surface before returning.
    #[cfg(target_os = "android")]
    pub fn suspend_android_surface(&mut self) {
        self.finish_surface_work();
        let spare = self
            .spare_surface
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        drop_android_surfaces(&mut self.surface, spare, || {
            gpu_wait::before_surface_change(&self.device);
        });
        self.suspended = true;
    }

    /// Winit's Android Window resolves its handle through the activity's current
    /// native window. Only the swapchain and size-dependent targets need updating.
    #[cfg(target_os = "android")]
    pub fn resume_android_surface(&mut self) -> Result<Arc<Window>> {
        let window = self.window.clone();
        if self.device_lost() {
            // The caller can recover the device once the window is active again.
            return Ok(window);
        }
        if self.offscreen.is_none() {
            self.surface = Some(Arc::new(self.instance.create_surface(window.clone())?));
            // Even when the extent is unchanged, the new swapchain needs configuring.
            self.surface_unconfigured = true;
        }
        // An offscreen export keeps its own fixed extent (`resize` skips it).
        self.suspended = false;
        let size = window.inner_size();
        self.resize(size.width, size.height);
        if !self.suspended && !self.configure_failed {
            self.surface_unconfigured = false;
        }
        if self.surface.is_some() {
            self.surface_recreated();
        }
        Ok(window)
    }

    /// Reattach a window after surface loss or a failed renderer replacement.
    pub fn recreate_surface(&mut self) -> Result<()> {
        self.queue.wait();
        if self.offscreen.is_some() {
            return Ok(());
        }
        // The surface set aside for a replacement that failed, else a new one
        // (Wayland allows only one tearing-control object per window surface,
        // so the old one goes first).
        let spare = self
            .spare_surface
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        self.frame_gen.stop_to_configure();
        self.stop_display_reader();
        gpu_wait::before_surface_change(&self.device);
        self.surface = None;
        let surface = match spare {
            Some(surface) => surface,
            None => self.instance.create_surface(self.window.clone())?,
        };
        let configured = Self::configure(
            &self.device,
            &surface,
            &self.surface_config(),
            self.hdr.as_ref(),
            window_on_wayland(&self.window),
            &self.device_lost,
        );
        if let Err(e) = &configured {
            log::warn!(
                "Horizon renderer: the new window surface did not configure ({e}); retrying"
            );
        }
        self.surface_unconfigured = configured.is_err();
        self.surface = Some(Arc::new(surface));
        self.surface_recreated();
        Ok(())
    }
    /// The world's depth, which occlusion culling's test and post effects may read.
    fn depth(device: &wgpu::Device, config: &wgpu::SurfaceConfiguration) -> wgpu::TextureView {
        device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("Horizon depth"),
                size: wgpu::Extent3d {
                    width: config.width,
                    height: config.height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Depth32Float,
                // TEXTURE_BINDING: a post effect may read the depth buffer.
                // COPY_SRC: improved transparency and a native shader pack's
                // `opaque_depth` copy it.
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default())
    }
    /// Makes the window's depth again at its size. The old one is let go first, occlusion
    /// culling's binding of it too, so the two are never held together. Without the room for it
    /// (#13624) there is none, and window frames are skipped until a try finds room.
    fn remake_depth(&mut self) -> bool {
        self.depth = None;
        if let Some(cull) = &mut self.cull {
            cull.forget_depth();
        }
        self.depth = frame_targets::made(&self.device, frame_targets::Kind::Depth, || {
            Self::depth(&self.device, &self.config)
        });
        self.depth.is_some()
    }
    /// VSync on presents with Fifo first, capped to the display's refresh
    /// rate in a window and in fullscreen alike; Horizon's present-mode
    /// setting applies only with VSync off (`window::chosen_present_mode`).
    pub fn set_present_mode(&mut self, vsync: bool, mode: crate::graphics::PresentMode) {
        use crate::graphics::PresentMode as P;
        use crate::window::{PresentMode, chosen_present_mode};
        let supported: Vec<PresentMode> = self
            .present_modes
            .iter()
            .filter_map(|m| match m {
                wgpu::PresentMode::Fifo => Some(PresentMode::Fifo),
                wgpu::PresentMode::Mailbox => Some(PresentMode::Mailbox),
                wgpu::PresentMode::Immediate => Some(PresentMode::Immediate),
                _ => None,
            })
            .collect();
        let setting = match mode {
            P::Auto => None,
            P::Fifo => Some(PresentMode::Fifo),
            P::Mailbox => Some(PresentMode::Mailbox),
            P::Immediate => Some(PresentMode::Immediate),
        };
        let mode = match chosen_present_mode(&supported, vsync, setting) {
            Some(PresentMode::Mailbox) => wgpu::PresentMode::Mailbox,
            Some(PresentMode::Immediate) => wgpu::PresentMode::Immediate,
            Some(PresentMode::Fifo) => wgpu::PresentMode::Fifo,
            // No known mode is offered (an offscreen renderer was given
            // none): keep the configured mode instead of forcing a Fifo
            // the surface may not offer (#21436).
            None => return,
        };
        if self.config.present_mode != mode {
            self.config.present_mode = mode;
            // With no surface yet the mode is kept in the config, so the
            // surface takes it when one is made, instead of dropping the
            // caller's choice until the settings next apply.
            if self.surface.is_some() {
                self.configure_surface();
            }
        }
    }
    /// Follows the window to `width` x `height`. A size the swapchain can't take
    /// ([`drawable_size`]) keeps the last one and draws nothing until the next.
    pub fn resize(&mut self, width: u32, height: u32) {
        if self.frame_export.is_some() {
            return;
        }
        let max = self.device.limits().max_texture_dimension_2d;
        self.suspended = !drawable_size(width, height, max);
        if self.suspended {
            return;
        }
        if !resize_needs_reconfigure(
            [self.config.width, self.config.height],
            [width, height],
            self.surface_unconfigured || self.configure_failed,
            // A depth target that failed to allocate is retried too (frame export relies on it).
            (self.surface.is_some() || self.offscreen.is_some()) && self.depth.is_some(),
        ) {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        if self.surface.is_some() {
            self.configure_surface();
        } else {
            self.offscreen = Some(Self::offscreen_target(&self.device, &self.config));
        }
        self.remake_depth();
        // Effects that had no room try again at the new size (#13624).
        self.frame_gen.no_room = false;
        if let Some(oit) = &mut self.oit {
            oit.no_room = false;
        }
        if let Some(pipeline) = &mut self.external {
            pipeline.resize([width, height]);
        }
    }
    /// Whether sections are drawn as one index list per frame (`flat`).
    pub fn flat_draws(&self) -> bool {
        self.flat_on
    }
    /// Switches between flat and per-section draws, for A/B checks.
    pub fn set_flat_draws(&mut self, on: bool) -> Result<()> {
        if on && self.flat.is_none() {
            return Err("flat section draws are off on this device".into());
        }
        self.flat_on = on;
        Ok(())
    }
    /// Whether the running pack's passes read the blocks around the camera (`blocks = true`).
    pub fn reads_blocks(&self) -> bool {
        self.external.as_ref().is_some_and(|p| p.reads_blocks())
    }
    /// Each block state's texel of the blocks around the camera the running pack reads
    /// (`block_grid::word`).
    pub fn set_block_words(&mut self, words: block_grid::Words) {
        if let Some(pipeline) = &mut self.external {
            pipeline.set_block_words(words);
        }
    }
    /// The world's blocks around the player's `camera` this frame, for a pack that reads them,
    /// with their revision (blocks, loaded chunks).
    pub fn feed_blocks(
        &mut self,
        camera: DVec3,
        chunks: &crate::chunk_map::ChunkMap,
        revision: (u64, u64),
    ) {
        if let Some(pipeline) = self.external.as_mut().filter(|p| p.reads_blocks()) {
            pipeline.feed_blocks(&self.queue, camera, chunks, revision);
        }
    }
    /// Whether one of Horizon's own packs reads the water mirror, which needs the frame's
    /// `water_plane`.
    pub fn wants_water_plane(&self) -> bool {
        self.executor.is_some_and(|c| c.reflection)
    }
    /// Whether solid quads facing away from the eye are left out.
    pub fn section_sides(&self) -> bool {
        self.sides_on
    }
    /// Switches leaving out solid quads facing away, for A/B checks.
    pub fn set_section_sides(&mut self, on: bool) {
        self.sides_on = on;
    }
    /// Whether solid sections are occlusion culled (`cull`).
    pub fn section_cull(&self) -> bool {
        self.cull_on
    }
    /// Switches occlusion culling, for A/B checks.
    pub fn set_section_cull(&mut self, on: bool) -> Result<()> {
        if on && self.cull.is_none() {
            return Err("occlusion culling is off on this device".into());
        }
        self.cull_on = on;
        Ok(())
    }
    /// Of the boxes occlusion culling's last test read back drew, how many
    /// it did not see and how many it drew, and the share of solid indices
    /// it hid.
    pub fn culled_sections(&self) -> Option<([usize; 2], f32)> {
        if self.gpu_frame {
            // GPU culling's own test, on Vulkan.
            let gpu = self.gpu_culling.as_ref().filter(|_| self.cull_on);
            return gpu.and_then(|g| g.hidden());
        }
        self.cull
            .as_ref()
            .filter(|_| self.cull_on)
            .map(|c| c.hidden)
    }
    /// Whether the near solid sections are culled and drawn on the GPU where
    /// frames allow it (`gpu_culling`).
    pub fn gpu_culling(&self) -> bool {
        self.gpu_culling.is_some()
    }
    /// Whether the last frame GPU culling drew ran its occlusion test.
    pub fn gpu_occluding(&self) -> bool {
        self.gpu_frame && self.gpu_culling.as_ref().is_some_and(|g| g.occluding())
    }
    /// Whether the last frame drew them so.
    pub fn gpu_frame(&self) -> bool {
        self.gpu_frame
    }
    /// Of the sections GPU culling keeps records of, those it leaves to the CPU
    /// while they fade (`SectionGpu::gpu_fading`); `None` while it is off.
    pub fn gpu_fading(&self) -> Option<u32> {
        self.gpu_culling.as_ref().map(|g| g.records.fading())
    }
    /// Switches GPU culling: the GPU Culling setting sets it (`apply_ui_settings`, after
    /// every settings change and every new renderer), and so does the control word. It
    /// turns on only where it is offered (`gpu_culling_offer`); unchanged, it does nothing.
    /// Its pass, its records of the resident sections and their flags while they
    /// fade are made when it is switched on (the next world frame decides the
    /// flags, `mark_fades`) and dropped when it is switched off, with the walk
    /// marks the flags gave: nothing is kept for it while it is off but the
    /// sections' other walk marks (`SectionGpu::listed`) and the cave-culling
    /// graph's bits (`occlusion::Reach`), which are the same either way.
    pub fn set_gpu_culling(&mut self, on: bool) -> Result<()> {
        if !on {
            if self.gpu_culling.take().is_some() {
                forget_records(&mut self.sections, self.layout.sections());
            }
            self.gpu_frame = false;
            return Ok(());
        }
        if self.gpu_culling.is_some() {
            return Ok(());
        }
        if let Some(why) = self.gpu_culling_offer.reason() {
            return Err(why.into());
        }
        let gpu = match self.cull.as_ref().and_then(|c| c.hiz_read_layout()) {
            Some(hiz_layout) => gpu_culling::GpuCulling::new_hiz(&self.device, hiz_layout),
            None => {
                let test = self
                    .cull
                    .as_ref()
                    .filter(|c| c.early())
                    .map(|_| self.output.frame.format);
                gpu_culling::GpuCulling::new(&self.device, test)
            }
        };
        let Some(mut gpu) = gpu else {
            // Not offered from now on: its switch greys out.
            self.offer_gpu_culling(crate::graphics::GpuCullingOffer::Unsupported);
            return Err("GPU culling could not be set up on this device".into());
        };
        let sections = self.layout.sections();
        for (key, s, bounds) in self.sections.iter_mut() {
            if s.gpu_recorded(key, sections) {
                s.gpu_id = Some(gpu.records.insert(s.record(key, bounds)));
            }
        }
        self.gpu_culling = Some(gpu);
        #[cfg(debug_assertions)]
        {
            self.gpu_checks = 0;
        }
        Ok(())
    }
    /// GPU culling offered or not from now on, here and in the settings' switch.
    fn offer_gpu_culling(&mut self, offer: crate::graphics::GpuCullingOffer) {
        self.gpu_culling_offer = offer;
        crate::graphics::offer_gpu_culling(offer);
    }
    /// Whether GPU culling is offered here, and why not (the status's `gpu_culling_offer`).
    pub fn gpu_culling_offer(&self) -> crate::graphics::GpuCullingOffer {
        self.gpu_culling_offer
    }
    /// Debug builds: GPU culling's records are the sections' as they are now,
    /// compaction's moves included: each section it keeps a record of
    /// (`SectionGpu::gpu_recorded`) has its own, no record is left without its
    /// section, and each page they count is the arena's. A record left behind
    /// would draw another section's quads, or from a freed page. And each
    /// section's walk mark is `SectionGpu::listed`: one unmarked that should be
    /// would leave its translucent quads, or all of it, undrawn. And the bits
    /// the pass copies of the cave-culling graph are its cells'
    /// (`occlusion::Reach`): one off would hide a section the walk shows. And,
    /// at `f.now`, a recorded section draws faded only while it is flagged
    /// (`SectionGpu::gpu_fading`, its record's `FADING`), and an end is waited
    /// for while it is unless it leaves or is held: one the pass drew whole
    /// would pop in, one flagged for good would cost the CPU its draws.
    #[cfg(debug_assertions)]
    fn check_gpu_records(&self, f: FadeInputs<'_>) {
        let Some(gpu) = &self.gpu_culling else {
            return;
        };
        assert!(
            self.occlusion.reach_is_exact(),
            "the reach bits are the graph's cells"
        );
        let (records, sections) = (&gpu.records, self.layout.sections());
        let pending: crate::fast_hash::FxHashSet<SectionKey> = gpu.fades.pending().collect();
        let mut pages = vec![0; records.page_sections().len()];
        let (mut live, mut flagged) = (0, 0);
        for (key, s, bounds) in self.sections.iter() {
            let recorded = s.gpu_recorded(key, sections);
            assert_eq!(s.gpu_id.is_some(), recorded, "{key:?}: a record");
            let marked = self.sections.is_marked(key);
            assert_eq!(marked, s.listed(key, sections), "{key:?}: its walk mark");
            assert!(
                !s.gpu_fading || s.gpu_id.is_some(),
                "{key:?}: flagged without a record"
            );
            assert!(
                s.gpu_id.is_none() || s.gpu_fading || !s.drawn_faded(key, f),
                "{key:?}: GPU culling draws it whole while it fades"
            );
            assert!(
                !s.gpu_fading || s.fade_end(key, f).is_none() || pending.contains(&key),
                "{key:?}: flagged, with no end waited for"
            );
            if let Some(id) = s.gpu_id {
                let record = s.record(key, bounds);
                assert_eq!(records.at(id), Some(&record), "{key:?}: its record {id}");
                pages[s.page as usize] += 1;
                live += 1;
                flagged += u32::from(s.gpu_fading);
            }
        }
        assert_eq!(records.live(), live, "records of sections gone");
        assert_eq!(records.fading(), flagged, "flagged records");
        assert_eq!(records.page_sections(), pages, "records per page");
        for (page, &n) in pages.iter().enumerate() {
            assert!(
                n == 0 || self.arena.has_page(page as u32),
                "records on freed page {page}"
            );
        }
    }
    pub fn section_count(&self) -> usize {
        self.sections.len()
    }
    /// Whether the running native pack gives any block a `[[lights]]` colour.
    pub fn has_light_colors(&self) -> bool {
        self.pack_metadata
            .as_ref()
            .is_some_and(|pack| !pack.light_colors.is_empty())
    }
    /// The running native pack's `[[lights]]` colour of the block `name`.
    pub fn light_color(&self, name: &str) -> Option<[f32; 3]> {
        let pack = self.pack_metadata.as_ref()?;
        horizon_shader_api::manifest::light_color(&pack.light_colors, name)
    }
    /// The running native pack's `[[particle_lights]]`.
    pub fn particle_lights(&self) -> Option<&[horizon_shader_api::manifest::ParticleLight]> {
        (self.pack_metadata.as_ref()).map(|n| n.particle_lights.as_slice())
    }
    /// The running native pack's `frame.biome_key` for the biome `name`: the first
    /// `[[biomes]]` entry naming it, or 0 when none does or no pack runs.
    pub fn biome_key(&mut self, name: Option<&str>) -> u32 {
        self.pack_metadata
            .as_mut()
            .map_or(0, |pack| pack.biome_key(name))
    }
    /// Whether one of Horizon's own packs with `[shadow]` draws, whose shadow pass takes the
    /// frame's `shadow_only` quads.
    pub fn native_shadow(&self) -> bool {
        self.executor.is_some_and(|c| c.shadow)
    }
    /// Whether the running Horizon pack's shadow map takes the entities
    /// (`[shadow] entities_option`), in place of their round shadows.
    pub fn native_entity_shadow(&self) -> bool {
        self.executor.is_some_and(|c| c.entity_shadow)
    }
    /// What a shader pack's shadow pass draws of the entities this frame: (entities or block
    /// entities other than the player, so those Horizon's culling hides from the camera are
    /// kept for it; the local player, so its model is built in first person too). (false,
    /// false) without a pack or its shadow pass.
    pub fn pack_shadow_casters(&self) -> (bool, bool) {
        let Some((_, Some(post))) = &self.pack_post else {
            return (false, false);
        };
        let c = post.shadow_casters();
        ((c.entities && !c.only_player) || c.blocks, c.entities)
    }

    /// A standard pack replaces mobs' vanilla blob shadows only when its compiled
    /// shadow path actually draws entities other than the player.
    pub fn pack_entity_shadows(&self) -> bool {
        self.pack_post
            .as_ref()
            .and_then(|(_, post)| post.as_ref())
            .is_some_and(|post| {
                let casters = post.shadow_casters();
                casters.entities && !casters.only_player
            })
    }

    /// Horizon's resolution scale (world pixels per window pixel) and FXAA.
    /// Configures `surface` and, while HDR output is on, sends its HDR metadata
    /// again: a new swapchain starts without it. Errs when `surface` was left
    /// unconfigured (a validation error, or a lost device, which wgpu reports
    /// to no error scope).
    fn configure(
        device: &wgpu::Device,
        surface: &wgpu::Surface<'_>,
        config: &wgpu::SurfaceConfiguration,
        hdr: Option<&hdr::Hdr>,
        direct_scanout: bool,
        device_lost: &std::sync::atomic::AtomicBool,
    ) -> std::result::Result<(), String> {
        // Every configuration goes through here, so the frames ahead always follow the mode
        // (and the compositor, #23086): the first setup, a resize or HDR switch, and the
        // retry after a refusal or a lost device all configure the same way.
        let config = &wgpu::SurfaceConfiguration {
            desired_maximum_frame_latency: output_apply::frame_latency(
                config.present_mode,
                direct_scanout,
            ),
            ..config.clone()
        };
        // A lost device never configures it (wgpu errs before its own wait).
        if !device_lost.load(std::sync::atomic::Ordering::Relaxed) {
            gpu_wait::before_surface_change(device);
        }
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let memory = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        {
            let _queries = output_apply::SURFACE_QUERY
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            surface.configure(device, config);
        }
        let memory = pollster::block_on(memory.pop());
        if let Some(e) = memory.or(pollster::block_on(validation.pop())) {
            return Err(e.to_string());
        }
        if device_lost.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("the graphics device was lost".into());
        }
        if let Some(hdr) = hdr {
            let (peak, black) = hdr.metadata();
            horizon_hdr::set_metadata(device, surface, peak, black);
        }
        surface_setup::log_configured(config, None);
        Ok(())
    }
    /// Configures the window surface again. One that fails is still the one
    /// wgpu configured before, which acquisition reports as a validation error.
    fn configure_surface(&mut self) {
        self.frame_gen.stop_to_configure();
        // The submit thread may still present to the old swapchain.
        self.queue.wait();
        let Some(surface) = &self.surface else {
            return;
        };
        let configured = Self::configure(
            &self.device,
            surface,
            &self.surface_config(),
            self.hdr.as_ref(),
            window_on_wayland(&self.window),
            &self.device_lost,
        );
        self.configure_failed = configured.is_err();
        if let Err(e) = configured {
            log::warn!("Horizon renderer: the window surface did not configure ({e})");
            self.frame_gen.refused = true;
            self.surface_refused();
        }
    }
    /// HDR calibration's test picture (`crate::hdr_calibration`) while it runs, else None.
    pub fn set_hdr_calibration(&mut self, calibration: Option<HdrCalibration>) {
        let Some(hdr) = &mut self.hdr else {
            return;
        };
        if hdr.calibration == calibration {
            return;
        }
        let declared = hdr.declared_peak();
        hdr.calibration = calibration;
        if hdr.declared_peak() != declared {
            self.send_hdr_metadata();
        }
    }
    fn send_hdr_metadata(&self) {
        if let (Some(surface), Some(hdr)) = (&self.surface, &self.hdr) {
            let (peak, black) = hdr.metadata();
            horizon_hdr::set_metadata(&self.device, surface, peak, black);
        }
    }
    /// This renderer's output as applied, with what its destination offers and reports.
    pub fn output(&self) -> output::EffectiveOutput {
        output::EffectiveOutput {
            msaa: self.msaa_offered(),
            ..self.output_with_rays()
        }
    }
    /// What this renderer's display last reported: a renderer made again for the window
    /// starts from it (`Renderer::new`'s `display`).
    pub fn display_reading(&self) -> output::DisplayReading {
        self.reading
    }
    /// The selectable GPU graphics API this renderer is currently running on, if any.
    /// Software adapters (`Cpu`) return `None` so recovery does not treat WARP/llvmpipe as a GPU match.
    pub fn graphics_api(&self) -> Option<GraphicsApi> {
        if self.info.device_type == wgpu::DeviceType::Cpu {
            return None;
        }
        match self.info.backend {
            wgpu::Backend::Vulkan => Some(GraphicsApi::Vulkan),
            wgpu::Backend::Dx12 => Some(GraphicsApi::Dx12),
            wgpu::Backend::Gl => Some(GraphicsApi::OpenGl),
            _ => None,
        }
    }
    /// Whether this renderer draws with `api`, on a GPU or in software.
    pub fn runs_api(&self, api: GraphicsApi) -> bool {
        matches!(
            (api, self.info.backend),
            (GraphicsApi::Vulkan, wgpu::Backend::Vulkan)
                | (GraphicsApi::Dx12, wgpu::Backend::Dx12)
                | (GraphicsApi::OpenGl, wgpu::Backend::Gl)
        )
    }
    /// Whether HDR output is on: the setting, where the display offers it.
    pub fn hdr_on(&self) -> bool {
        self.output.hdr_on()
    }
    /// The F3 screen's HDR line while the setting is on: the swapchain HDR presents to with
    /// its paper white and peak, or that the surface offers none.
    pub fn hdr_line(&self) -> String {
        match &self.hdr {
            Some(hdr) => format!(
                "HDR: {}, {}/{} nits",
                hdr.output.name(),
                hdr.paper_white.round(),
                hdr.peak.round()
            ),
            None => "HDR: not offered by this display".into(),
        }
    }
    /// Whether the Look setting is Horizon's (`Hdr::look`).
    pub fn set_hdr_lighting(&mut self, on: bool) {
        self.hdr_lighting_setting = on;
        if let Some(hdr) = &mut self.hdr {
            hdr.look = on;
        }
    }
    /// Applies the player's `rayTracing` setting (`Graphics::ray_tracing`), dropping or building
    /// `RayScene` immediately when the device supports hardware ray queries.
    pub fn set_ray_tracing(&mut self, mode: crate::graphics::RayTracingMode) {
        if self.ray_tracing_mode == mode {
            return;
        }
        self.ray_tracing_mode = mode;
        let traces = self.executor.is_some_and(|c| c.ray_scene);
        let had = self.ray_scene.is_some();
        rt::scene::follow(
            &mut self.ray_scene,
            &self.device,
            rt::query::wanted(rt::query::switch_with(mode), traces),
        );
        // The pack's trace groups hold the dropped scene's buffers: they go with it, so a later
        // scene, whose generations start over, never draws with them.
        if had
            && self.ray_scene.is_none()
            && let Some(native) = &mut self.external
        {
            native.bind_scene(&self.device, None, glam::DVec3::ZERO);
        }
    }
    /// Measures which pixels of each block sprite may shine (`hdr_stats`), at the current
    /// masks. Only with HDR output on: nothing else reads them.
    pub fn measure_emission(&mut self) {
        if let Some(hdr) = &self.hdr {
            // The thresholds pass binds the first arrays only; past them the texels stay 0
            // and every pixel of a light source may shine, as with HDR off.
            let views = sprite_views(
                &self.sprite_textures,
                &self.sprite_unused,
                None,
                self.sprite_arrays,
            );
            let first = &views[..SPRITE_ARRAYS as usize];
            self.emission_stats
                .measure(&self.device, &self.queue, first, hdr.masks);
        }
    }
    /// The share of real frames frame generation shows a made frame before (1 while it
    /// keeps up), `None` while it isn't running.
    /// The posed models' store size (`SkinFrame::base`), with entity skinning.
    pub fn skinned_models(&self) -> Option<u32> {
        self.entity_skin
            .as_ref()
            .map(entity_skin::EntitySkin::stored)
    }

    /// Whether ordinary entity models may be posed on the GPU (`Frame::skin`, `entity_skin::poses`).
    /// Not while the ray scene has the entity layer (`traces_entities`): its BLAS is built from
    /// the CPU-posed vertices.
    pub fn skins_entities(&self) -> bool {
        self.entity_skin.is_some()
            // The ray scene's entity BLAS is built from the CPU-posed vertices.
            && !self.traces_entities()
            // So is the motion guide's entities' motion (#16011, until it matches posed ones).
            && !self.draws_motion_guide()
            && entity_skin::poses(
                self.frame_gen.on,
                (self.pack_post.as_ref())
                    .map(|(_, p)| p.as_ref().is_some_and(|p| p.skins_entities())),
                self.executor.is_some(),
                || native_render::needs().entity_spans,
            )
    }

    /// Whether this frame's particle quads may come as records (`stage_particle_quads`) instead
    /// of vertices in `Frame::entities`: unless `HORIZON_PARTICLES_GPU=0`, where nothing reads the stream
    /// they then stay out of. A shader pack's `gbuffers_particles` and `gbuffers_textured` draw
    /// its PARTICLES runs (and Horizon's own packs their entity stages), frame generation follows
    /// its motion, the ray scene's entity layer is built from its vertices, and a mod may read
    /// its spans or `world_drawn`'s entities: each keeps the vertices.
    pub fn expands_particles(&self) -> bool {
        particle_expand::wanted()
            && self.pack_post.as_ref().is_none_or(|p| p.1.is_none())
            && self.executor.is_none()
            && !self.frame_gen.on
            && !self.traces_entities()
            && !native_render::needs().entity_spans
            && !native_render::world_drawn_hooked()
    }

    /// This frame's particle quads as records (`ParticleEngine::render_quads_in_view`), for
    /// `render` to put where their `cut` says in the entity stream. They are swapped for the
    /// renderer's last ones, handed back empty.
    pub fn stage_particle_quads(&mut self, quads: &mut ParticleQuads) {
        std::mem::swap(&mut self.particle_quads, quads);
        quads.clear();
    }

    /// Whether the motion guide is drawn: for a `[motion]` pack's post passes, or for an
    /// upscaler that reads per-pixel motion (`Post::upscaler_wants_motion`).
    fn draws_motion_guide(&self) -> bool {
        self.executor.is_some_and(|c| c.motion) || self.world_post.upscaler_wants_motion()
    }

    /// Whether the layers tagged `OIT_ENTITY` (the eyes render type's, horse
    /// markings, a slime's outer cube) may be posed on the GPU too
    /// (`mobs::skin::SkinModels::tagged`): only with improved transparency off,
    /// where they are ordinary entity quads. On, `EntityBatch` sorts them into
    /// its stages by the CPU vertices' `OIT_ENTITY` tag.
    pub fn skins_tagged(&self) -> bool {
        self.skins_entities() && !self.improved_transparency && self.pack_post.is_none()
    }

    pub fn frame_generation_share(&self) -> Option<f32> {
        self.frame_gen.made_share
    }
    /// Frame generation on or off (FSR 3.1's frame interpolation).
    pub fn set_frame_generation(&mut self, on: bool) {
        if !on {
            self.frame_gen.stop();
        }
        self.frame_gen.on = on;
    }
    /// `upscale`: output pixels per rendered pixel, for TAA to rebuild (1: native).
    /// `sharpness`: how much TAA's upscaled picture is sharpened, 0..=1.
    pub fn set_world_post(
        &mut self,
        scale: f32,
        antialias: bool,
        taa: bool,
        upscale: f32,
        sharpness: f32,
    ) {
        self.world_post.set_sharpness(&self.device, sharpness);
        let taa = taa && self.world_post.supports_taa();
        self.world_post.scale = scale.clamp(0.25, 2.0);
        self.world_post.antialias = antialias && !taa;
        self.world_post.taa = taa;
        self.world_post.upscale = if taa { upscale.clamp(1.0, 4.0) } else { 1.0 };
    }
    /// The Texture Filtering and Max Anisotropy options (`filtering`: 0 none, 1 RGSS, 2
    /// anisotropic; `bit`: `maxAnisotropyBit`). All take LevelRenderer's chunk layer sampler
    /// (linear, clamped, `bit` anisotropy when anisotropic) and terrain.wgsl's sampleNearest,
    /// or sampleRGSS for RGSS. A classic pack's block atlas takes the anisotropy too (#23294):
    /// its sampler follows the change, and the pack reloads when its stitched atlas's padding
    /// for the anisotropy changes.
    pub fn set_texture_filtering(&mut self, filtering: i32, bit: i32) {
        let filtering = filtering.clamp(0, 2) as u32;
        let anisotropy = if filtering == 2 {
            sampler_anisotropy(bit)
        } else {
            1
        };
        if filtering == self.texture_filtering && anisotropy == self.max_anisotropy {
            return;
        }
        let (old_filtering, old_anisotropy) = (self.texture_filtering, self.max_anisotropy);
        self.texture_filtering = filtering;
        self.max_anisotropy = anisotropy;
        self.sprite_sampler = self
            .device
            .create_sampler(&sprite_sampler_descriptor(anisotropy));
        self.rebuild_terrain_group();
        if anisotropy != old_anisotropy {
            self.update_pack_texture_filtering(old_filtering, old_anisotropy);
        }
    }
    /// A classic pack samples its block atlas with the player's anisotropy and its atlas was
    /// stitched with an anisotropy padding: update the running pack's sampler where the atlas
    /// layout stays, and unload it where the atlas must be stitched again (#23294).
    fn update_pack_texture_filtering(&mut self, old_filtering: u32, old_anisotropy: u16) {
        let padding_moves = pack_atlas_padding_changes(
            old_filtering,
            old_anisotropy,
            self.texture_filtering,
            self.max_anisotropy,
        );
        // Only a changed stitched layout makes the atlas on hand wrong: a pack still building
        // gets the current sampler when it is installed (`install_shader_pack`), and a running
        // pack's sampler is updated below, so only a padding move needs the pack reloaded.
        let reload = padding_moves
            && (self.pack_loading.is_some()
                || self.pack_post.as_ref().is_some_and(|p| p.1.is_some()));
        if reload {
            self.unload_classic_shader_pack();
        } else if let Some((_, Some(post))) = &mut self.pack_post {
            post.set_texture_filtering(&self.device, self.texture_filtering, self.max_anisotropy);
        }
    }
    fn rebuild_terrain_group(&mut self) {
        self.sprite_views = sprite_views(
            &self.sprite_textures,
            &self.sprite_unused,
            Some(self.mipmaps + 1),
            self.sprite_arrays,
        );
        self.sprite_views_generation = self.sprite_views_generation.wrapping_add(1);
        self.group = terrain_group(
            &self.device,
            "Horizon terrain resources",
            &self.terrain_layout,
            &self.globals,
            &self.sprite_views,
            &self.sprite_sampler,
            &self.lightmap_view,
            &self.lightmap_sampler,
            &self.emission_stats.view,
        );
        self.fluid_group = terrain_group(
            &self.device,
            "Still fluid resources",
            &self.terrain_layout,
            &self.globals,
            &self.sprite_views,
            &self.fluid_sampler,
            &self.lightmap_view,
            &self.lightmap_sampler,
            &self.emission_stats.view,
        );
        self.terrain_model_group = terrain_group(
            &self.device,
            "Native terrain model resources",
            &self.terrain_layout,
            &self.globals,
            &self.sprite_views,
            &self.terrain_model_sampler,
            &self.lightmap_view,
            &self.lightmap_sampler,
            &self.emission_stats.view,
        );
    }
    /// Block sprite layers per array on this device: a sprite's array is its layer over it, its
    /// layer in that array the rest (`block_sprites::Lookup`).
    pub fn sprite_split(&self) -> u32 {
        self.sprite_split
    }
    /// The Mipmap Levels option: block textures sample at most `levels`
    /// reduced copies (0: none).
    pub fn set_mipmap_levels(&mut self, levels: u32) {
        self.mipmap_option = levels;
        let levels = crate::sprites::sprite_mipmap_limit(
            levels,
            self.sprite_textures[0].width(),
            self.sprite_minimum_size,
            self.mip_levels,
        );
        if levels == self.mipmaps {
            return;
        }
        self.mipmaps = levels;
        self.rebuild_terrain_group();
    }
    /// The views `render` draws `frame` from.
    pub fn views(&self, frame: &Frame) -> ViewSet {
        ViewSet::single(self.screen_view(
            frame.fov_degrees,
            frame.yaw,
            frame.pitch,
            frame.depth_far,
        ))
    }
    /// The section columns meshed around the camera of the last world draw, and whether one
    /// of their sections was in its view (`DebugEntryChunkSectionStatus`).
    pub fn section_columns(&self) -> Option<SectionColumns> {
        let (camera, radius, view) = &self.section_view?;
        let column = |k: &SectionKey| (k.0, k.2);
        let mut meshed: crate::fast_hash::FxHashMap<(i32, i32), bool> = self
            .sections
            .iter()
            .map(|(key, ..)| (column(&key), false))
            .collect();
        let mut visible = Vec::new();
        let reachable = self.occlusion.reach().is_some();
        self.sections.visible(
            *camera,
            *radius,
            view,
            |k| !reachable || self.occlusion.contains(k),
            |_, _| false,
            &mut visible,
        );
        meshed.extend(visible.iter().map(|v| (column(&v.key), true)));
        Some(SectionColumns {
            center: (
                (camera.x.floor() as i32) >> 4,
                (camera.z.floor() as i32) >> 4,
            ),
            radius: *radius,
            meshed,
        })
    }
    /// The frusta `render` will cull with from `camera`, for culling geometry built before the
    /// frame (entities, block entities) the same way: the camera's and this frame's world
    /// views', which it asks the mods for (once a frame, `view_sections`).
    pub fn camera_frustum(
        &mut self,
        camera: DVec3,
        fov_degrees: f32,
        yaw: f32,
        pitch: f32,
        bob: Mat4,
        depth_far: f32,
    ) -> JoinedFrusta {
        let views = ViewSet::single(self.screen_view(fov_degrees, yaw, pitch, depth_far));
        let planes = frustum(views.cull().view_proj(bob));
        let camera_view = Frustum::new(planes).warped(self.world_warp);
        self.ask_world_views(camera, depth_far, camera_view)
    }
    /// This frame's world warp (`Frame::world_warp`), set before the culls made outside its
    /// draw (`camera_frustum`, `camera_frustum_with_jitter`) so they bend each box as the draw
    /// will; the draw sets it again from its frame.
    pub fn set_world_warp(&mut self, warp: Option<WorldWarp>) {
        self.world_warp = warp.filter(WorldWarp::is_valid);
    }
    /// A conservative view for geometry built before TAA chooses this frame's
    /// jitter. Cover a whole rendered pixel on each side, at the configured
    /// resolution scale/upscale, rather than borrowing the previous frame's size.
    /// With `camera_frustum`'s world views.
    pub fn camera_frustum_with_jitter(
        &self,
        fov_degrees: f32,
        yaw: f32,
        pitch: f32,
        bob: Mat4,
        depth_far: f32,
    ) -> JoinedFrusta {
        let views = ViewSet::single(self.screen_view(fov_degrees, yaw, pitch, depth_far));
        let size = self
            .world_post
            .taa_render_size([self.config.width, self.config.height]);
        self.asked_world_views(
            taa_frustum(views.cull().view_proj(bob), size).warped(self.world_warp),
        )
    }
    fn screen_view(&self, fov_degrees: f32, yaw: f32, pitch: f32, far: f32) -> View {
        let aspect = self.config.width as f32 / self.config.height.max(1) as f32;
        View::screen(yaw, pitch, fov_degrees, aspect, far)
    }
    /// Select this frame's light sources once, before filling the 16×16 table.
    fn cpu_lightmap_pixels(
        palettes: Option<&dyn crate::pack_hooks::Lightmaps>,
        sky: &Sky,
        darkness: f32,
        gamma: f32,
        night_vision: f32,
        flicker: f32,
        boss_darken: f32,
    ) -> [u8; 16 * 16 * 4] {
        if let Some(rows) = palettes.and_then(|p| p.columns(sky, flicker, night_vision > 0.0)) {
            lightmap_table(darkness, gamma, boss_darken, |s, b| {
                (Vec3::from(rows[s]) + Vec3::from(rows[16 + b])) / 255.0
            })
        } else {
            Self::vanilla_lightmap_pixels(sky, darkness, gamma, night_vision, flicker, boss_darken)
        }
    }
    /// Vanilla's `lightmap.fsh` sources, also used for the debug table during a shader draw.
    fn vanilla_lightmap_pixels(
        sky: &Sky,
        darkness: f32,
        gamma: f32,
        night_vision: f32,
        flicker: f32,
        boss_darken: f32,
    ) -> [u8; 16 * 16 * 4] {
        let brightness = |level: f32| level / (4.0 - 3.0 * level);
        lightmap_table(darkness, gamma, boss_darken, |s, b| {
            let block_level = b as f32 / 15.0;
            let sky_level = s as f32 / 15.0;
            let block_brightness = brightness(block_level) * (1.4 + flicker);
            let sky_brightness = brightness(sky_level) * sky.sky_light_factor;
            // NightVisionColor defaults to 0x999999.
            let mut color =
                Vec3::from(sky.ambient_light_color).max(Vec3::splat(0.6 * night_vision));
            color += Vec3::from(sky.sky_light_color) * sky_brightness;
            let parabolic = (2.0 * block_level - 1.0).powi(2);
            let block_color = Vec3::from(sky.block_light_tint).lerp(Vec3::ONE, 0.9 * parabolic);
            color + block_color * block_brightness
        })
    }
    /// Whether the pack's lightmap shader redraws the texture this frame:
    /// nothing drew it yet, or the CPU built it last (a fullbright toggle
    /// overwrote the pack's draw), or an input changed.
    fn pack_lightmap_needs_draw(
        uploaded: bool,
        from_cpu: bool,
        key: Option<LightmapKey>,
        next: &LightmapKey,
    ) -> bool {
        !uploaded || from_cpu || key != Some(*next)
    }
    /// Whether the CPU-built lightmap re-uploads this frame: it differs from
    /// the last table, or the texture doesn't hold the CPU's table (including
    /// after a shader draw, when the debug table needn't match the texture).
    fn cpu_lightmap_needs_upload(
        pixels: &[u8; 16 * 16 * 4],
        table: &[u8; 16 * 16 * 4],
        uploaded: bool,
    ) -> bool {
        pixels != table || !uploaded
    }
    fn update_lightmap(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        sky: &Sky,
        darkness: f32,
        gamma: f32,
        night_vision: f32,
        flicker: f32,
        boss_darken: f32,
    ) {
        // A resource pack's core/lightmap draws the texture on the GPU
        // (`RenderPipelines.LIGHTMAP`, `Lightmap.render`), a fullbright pack's
        // lightmap shader among them. During a shader draw the debug table
        // and the external lightmap keep the vanilla formula's values.
        let mut key = LightmapKey::new(
            sky,
            darkness,
            gamma,
            night_vision,
            flicker,
            boss_darken,
            self.fullbright,
        );
        if !self.fullbright {
            if let Some(lightmap) = self.pack_lightmap.as_ref() {
                if Self::pack_lightmap_needs_draw(
                    self.lightmap_uploaded,
                    self.lightmap_from_cpu,
                    self.lightmap_key,
                    &key,
                ) {
                    let data = core_lightmap::uniforms(
                        sky,
                        darkness,
                        gamma,
                        night_vision,
                        flicker,
                        boss_darken,
                    );
                    lightmap.prepare(&mut self.uploads, encoder, &data);
                    let view = self.lightmap_view.clone();
                    {
                        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("Resource pack lightmap"),
                            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                view: &view,
                                depth_slice: None,
                                resolve_target: None,
                                ops: wgpu::Operations {
                                    load: wgpu::LoadOp::Load,
                                    store: wgpu::StoreOp::Store,
                                },
                            })],
                            depth_stencil_attachment: None,
                            ..Default::default()
                        });
                        lightmap.draw(&mut pass);
                    }
                    self.lightmap_uploaded = true;
                    self.lightmap_from_cpu = false;
                    self.lightmap_key = Some(key);
                    self.lightmap_pixels = Self::vanilla_lightmap_pixels(
                        sky,
                        darkness,
                        gamma,
                        night_vision,
                        flicker,
                        boss_darken,
                    );
                }
                return;
            }
            if self.light_palettes.is_some() {
                let (rain, thunder) = sky.lightmap_weather;
                key.palette = Some((
                    sky.lightmap_world,
                    rain.to_bits(),
                    thunder.to_bits(),
                    sky.lightning_flash,
                ));
            }
        }
        // Same inputs as the texture the CPU last built: nothing to redo.
        if self.lightmap_uploaded && self.lightmap_from_cpu && self.lightmap_key == Some(key) {
            return;
        }
        let pixels = if self.fullbright {
            [255; 16 * 16 * 4]
        } else {
            Self::cpu_lightmap_pixels(
                self.light_palettes.as_deref(),
                sky,
                darkness,
                gamma,
                night_vision,
                flicker,
                boss_darken,
            )
        };
        // The lightmap changes with the time of day, flicker and effects,
        // not every frame: upload only what differs from the texture.
        self.lightmap_key = Some(key);
        if !Self::cpu_lightmap_needs_upload(
            &pixels,
            &self.lightmap_pixels,
            self.lightmap_uploaded && self.lightmap_from_cpu,
        ) {
            return;
        }
        self.uploads.texture(
            encoder,
            wgpu::TexelCopyTextureInfo {
                texture: &self.lightmap,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            16,
            16,
            &pixels,
        );
        self.lightmap_pixels = pixels;
        self.lightmap_uploaded = true;
        self.lightmap_from_cpu = true;
    }
    /// The LabPBR maps native shader packs bind (`stages.rs` `horizon_block_pbr`): the one array
    /// while they fit one; past the device's layers per array, every array stacked down one
    /// texture, a sprite's height each (array `a` at rows `a * size`), made on first use. Native
    /// stages bind one texture a map, so without this the layers past the first array (a pack's
    /// connected-texture variants) read as having no map.
    fn native_pbr_maps(&mut self) -> Option<[wgpu::Texture; 2]> {
        let arrays = self.pbr_maps.as_ref()?;
        if arrays.len() == 1 {
            return arrays.first().cloned();
        }
        if let Some(stacked) = &self.native_pbr_maps {
            return Some(stacked.clone());
        }
        let first = &arrays[0];
        let (size, levels, layers) = (
            first[0].width(),
            first[0].mip_level_count(),
            first[0].depth_or_array_layers(),
        );
        let n = arrays.len() as u32;
        // The shader finds a layer's array as layer / layers: every array but the last full.
        if size * n > self.device.limits().max_texture_dimension_2d || layers != self.sprite_split {
            log::warn!(
                "Horizon: the LabPBR maps' {n} arrays of {size} px don't stack on this device; native shader packs see the first {layers} layers' maps"
            );
            return arrays.first().cloned();
        }
        // Made on this thread, outside the pack loader's containment: a device out of room
        // keeps the first array, as one too small does.
        let checks = GpuChecks::push(&self.device);
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("LabPBR maps, stacked"),
            });
        let stacked = [0, 1].map(|kind| {
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(["LabPBR normals, stacked", "LabPBR specular, stacked"][kind]),
                size: wgpu::Extent3d {
                    width: size,
                    height: size * n,
                    depth_or_array_layers: layers,
                },
                mip_level_count: levels,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: first[kind].format(),
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            for (array, pair) in arrays.iter().enumerate() {
                for level in 0..levels {
                    let side = (size >> level).max(1);
                    encoder.copy_texture_to_texture(
                        wgpu::TexelCopyTextureInfo {
                            texture: &pair[kind],
                            mip_level: level,
                            origin: wgpu::Origin3d::ZERO,
                            aspect: wgpu::TextureAspect::All,
                        },
                        wgpu::TexelCopyTextureInfo {
                            texture: &texture,
                            mip_level: level,
                            origin: wgpu::Origin3d {
                                x: 0,
                                y: array as u32 * side,
                                z: 0,
                            },
                            aspect: wgpu::TextureAspect::All,
                        },
                        wgpu::Extent3d {
                            width: side,
                            height: side,
                            depth_or_array_layers: pair[kind].depth_or_array_layers().min(layers),
                        },
                    );
                }
            }
            texture
        });
        self.queue.submit([encoder.finish()]);
        if let Some(e) = checks.pop() {
            log::warn!(
                "Horizon: the LabPBR maps' {n} arrays of {size} px didn't stack on this device ({e}); native shader packs see the first {layers} layers' maps"
            );
            return arrays.first().cloned();
        }
        log::info!(
            "Horizon: LabPBR maps stacked for native shader packs: {n} arrays of {layers} layers at {size} px"
        );
        self.native_pbr_maps = Some(stacked.clone());
        Some(stacked)
    }
    fn animate(&mut self, encoder: &mut wgpu::CommandEncoder, tick: u64, cull_inactive: bool) {
        let active = cull_inactive.then_some(&self.animated.active_layers[..]);
        self.animated.sprites.animate_modes(
            encoder,
            &mut self.uploads,
            tick,
            active,
            self.pass_times.own.as_mut(),
        );
        if let Some(arrays) = &self.pbr_maps
            && let Some(pair) = arrays.first()
        {
            let selected = self.animated.sprites.changed_frames().iter().copied();
            let size = pair[0].width();
            let levels = pair[0].mip_level_count();
            let changed = self.animated.materials.animate(
                selected,
                size,
                levels,
                |layer, kind, level, size, pixels| {
                    let array = layer / self.sprite_split;
                    let Some(pair) = arrays.get(array as usize) else {
                        return;
                    };
                    if let Some(stacked) = &self.native_pbr_maps {
                        self.uploads.texture(
                            encoder,
                            wgpu::TexelCopyTextureInfo {
                                texture: &stacked[kind],
                                mip_level: level,
                                origin: wgpu::Origin3d {
                                    x: 0,
                                    y: array * size,
                                    z: layer % self.sprite_split,
                                },
                                aspect: wgpu::TextureAspect::All,
                            },
                            size,
                            size,
                            pixels,
                        );
                    }
                    self.uploads.texture(
                        encoder,
                        wgpu::TexelCopyTextureInfo {
                            texture: &pair[kind],
                            mip_level: level,
                            origin: wgpu::Origin3d {
                                x: 0,
                                y: 0,
                                z: layer % self.sprite_split,
                            },
                            aspect: wgpu::TextureAspect::All,
                        },
                        size,
                        size,
                        pixels,
                    );
                },
            );
            if let Some(atlases) = &self.pack_atlases.materials {
                for (kind, layers) in changed.into_iter().enumerate() {
                    if layers.is_empty() {
                        continue;
                    }
                    let arrays: Vec<_> = arrays.iter().map(|pair| pair[kind].clone()).collect();
                    atlases[kind].copy(&self.device, encoder, &arrays, layers);
                }
            }
        }
        if let Some(atlas) = &self.pack_atlases.colour {
            atlas.copy(
                &self.device,
                encoder,
                &self.sprite_textures,
                self.animated.sprites.changed().iter().copied(),
            );
        }
    }
    #[horizon_mod_api_macros::replaceable]
    pub fn render(&mut self, frame: &Frame) -> Result<bool> {
        self.world_warp = frame.world_warp.filter(WorldWarp::is_valid);
        // A lost device cannot accept uploads either. Leave recovery to the
        // owner instead of submitting atlas patches to the invalid device.
        if self.device_lost() {
            // The staged particle quads were this frame's: a later frame must not draw them.
            self.particle_quads.clear();
            return Err("the graphics device was lost".into());
        }
        // Submit mutations independently of surface acquisition and discardable frame work.
        if !frame.hud.dynamic_commands.is_empty()
            && let Some(store) = &frame.hud.dynamic_store
        {
            let mut encoder = self.device.create_command_encoder(&Default::default());
            store.lock().unwrap().apply(
                &self.device,
                &mut self.uploads,
                &mut encoder,
                &frame.hud.dynamic_commands,
            );
            self.uploads.finish(&encoder);
            self.queue.submit([encoder.finish()]);
        }
        if let Some(pages) = self.hud.font_pages() {
            if pages.needs_upload() {
                pages.upload(&self.device, &self.queue);
            }
            self.prepare_world_text();
        }
        if !frame_export::Readbacks::draw_allowed(self.frame_export.as_ref()) {
            // A settling redraw only drains terrain transfers. Running the world
            // passes here would spend a TAA phase and mutate shader-pack history.
            self.particle_quads.clear();
            self.flush_frame_export_uploads();
            return Ok(false);
        }
        // A scene capture describes a world, unlike a screenshot of what was presented.
        if !frame.gui_only
            && let Some(request) = self.capture.take()
        {
            let result = self.write_capture(&request, frame);
            self.capture_result = Some(result.map_err(|e| e.to_string()));
        }
        let scaled = self.screenshot_size();
        self.refusal = None;
        let rendered = match scaled {
            Some(size) => self.draw_scaled_frame(frame, size),
            None => self.draw_frame(frame, None, self.output),
        };
        // As `render` answers the game below: a scaled screenshot's frame never reached the window.
        let refusal = self.refusal.take();
        self.not_drawn = NotDrawn::settle(self.not_drawn, refusal, &rendered, scaled.is_some());
        self.finish_prepared_frame();
        // The staged particle quads were this frame's.
        self.particle_quads.clear();
        // A frame that was not drawn still submits the section copies and
        // atlas patches (glyphs, skins, maps), which the caller already took.
        if self.device_lost() {
            return Err("the graphics device was lost".into());
        }
        let (presented, replay) =
            frame_targets::finish_frame(rendered, scaled.is_some(), &frame.hud.patches);
        if !replay.is_empty() {
            let section_copies = self.section_copies.take();
            let has_section_copies = section_copies.is_some();
            let mut encoder = section_copies.unwrap_or_else(|| {
                self.device
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                        label: Some("Horizon atlas patches"),
                    })
            });
            self.hud
                .upload_patches(&mut self.uploads, &mut encoder, replay);
            self.uploads.finish(&encoder);
            if has_section_copies {
                self.section_copy_bytes = 0;
                self.section_uploads.finish(&encoder);
            }
            self.queue.submit([encoder.finish()]);
        } else if let Some(copies) = self.take_section_copies() {
            self.queue.submit([copies]);
        }
        presented
    }
    /// Why the last frame was not drawn; `None` when it was (#19436).
    pub fn not_drawn(&self) -> Option<NotDrawn> {
        self.not_drawn
    }
    /// A frame's way out before it was drawn, named.
    fn refuse(&mut self, why: NotDrawn) -> Result<bool> {
        self.refusal = Some(why);
        Ok(false)
    }
    /// The largest side of a texture the active device can allocate.
    pub fn max_texture_side(&self) -> u32 {
        self.device.limits().max_texture_dimension_2d
    }
    /// Whether the device's loss callback has fired. A surface reconfigure
    /// alone cannot restore resources belonging to a lost device.
    pub fn device_lost(&self) -> bool {
        self.device_lost.load(std::sync::atomic::Ordering::Relaxed)
    }
    /// The frame size of the pending `scaled` screenshot when it is larger than the
    /// window: the window's times the Resolution Scale (when above 100%) and
    /// `screenshot_quality`, cut down to what one texture and one readback buffer hold,
    /// and halved for each time it ran out of video memory.
    fn screenshot_size(&self) -> Option<[u32; 2]> {
        let request = self.screenshot.as_ref()?;
        if !request.scaled || request.size.is_some() || self.suspended {
            return None;
        }
        let window = [self.config.width, self.config.height];
        let limits = self.device.limits();
        let factor = scaled_screenshot_factor(
            window,
            self.world_post.scale,
            self.screenshot_quality,
            limits.max_texture_dimension_2d,
            limits.max_buffer_size,
        ) / 2f32.powi(self.screenshot_halvings as i32);
        (factor > 1.0).then(|| window.map(|side| (side as f32 * factor) as u32))
    }
    /// Draws one frame at `size` into a texture of its own, for the pending screenshot:
    /// every pass sizes itself by `config`, which says `size` for this frame, the HUD
    /// keeps its layout at a larger scale, and the world is drawn at `size` (a Resolution
    /// Scale below 100% stays as low). The window keeps its last frame.
    fn draw_scaled_frame(&mut self, frame: &Frame, size: [u32; 2]) -> Result<bool> {
        let window = [self.config.width, self.config.height];
        let mut config = self.config.clone();
        [config.width, config.height] = size;
        config.usage |= wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC;
        // A frame the overlays draw on past 8 bits (the layered float frame), read
        // back through an 8-bit copy (`take_readback`). A 0.2 pack's float frame in SDR keeps
        // the swapchain's format here, which its picture finishes on (`Readback::finish`).
        if self.output.frame.overlay_format != config.format.remove_srgb_suffix() {
            config.format = self.output.frame.format;
            config.view_formats = vec![self.output.frame.format];
            config.usage |= wgpu::TextureUsages::TEXTURE_BINDING;
        }
        // The layered float frame keeps HDR: its world's light and HUD layer make the picture
        // (`Hdr::sdr_screenshot`), in HDR's own targets at `size`; it presents nothing, as the
        // swapchain is set aside. Other frames draw without HDR, into a target of their own.
        let output = self.output.scaled_screenshot();
        let layered = output.hdr_on();
        // Out of video memory (an invalid texture's view is a validation error):
        // tried again at half the size next frame; the window keeps its last one.
        let checks = GpuChecks::push(&self.device);
        let target = (!layered).then(|| Self::offscreen_target(&self.device, &config));
        let depth = Self::depth(&self.device, &config);
        if let Some(e) = checks.pop() {
            log::warn!(
                "Horizon renderer: no memory for a {}x{} screenshot ({e}); trying half the size",
                size[0],
                size[1]
            );
            self.screenshot_halvings += 1;
            return self.refuse(NotDrawn::ScreenshotNoMemory);
        }
        let scale = self.world_post.scale;
        self.world_post.scale = scale / scale.max(1.0);
        self.hud.zoom = size[0] as f32 / window[0] as f32;
        [self.config.width, self.config.height] = size;
        // Frame generation's present thread shows the window's frames, not this one: it stops,
        // and the window's next frame starts it again.
        self.frame_gen.stop();
        let surface = self.surface.take();
        let hdr = self.hdr.take_if(|_| !layered);
        let offscreen = std::mem::replace(&mut self.offscreen, target);
        let window_depth = self.depth.replace(depth);
        // The frame's own targets at `size` can run out of memory too.
        let drawn = frame_targets::in_screenshot(|| {
            self.draw_frame(frame, Some(GpuChecks::push(&self.device)), output)
        });
        self.depth = window_depth;
        self.offscreen = offscreen;
        match hdr {
            Some(hdr) => self.hdr = Some(hdr),
            // Not kept for the window, which makes its own at its size next frame.
            None => {
                if let Some(hdr) = &mut self.hdr {
                    hdr.release_targets();
                }
            }
        }
        self.surface = surface;
        [self.config.width, self.config.height] = window;
        self.hud.zoom = 1.0;
        self.world_post.scale = scale;
        drawn
    }
    /// Set up frame history and retire unused terrain pages before acquiring a surface.
    fn prepare_frame_layout(&mut self, frame: &Frame) {
        // A GUI-only interval interrupts world history even if the surface refuses its frame.
        if frame.gui_only && !self.gui_only {
            self.world_post.reset_temporal_sequence();
            self.reset_shader_pack_history();
            if let Some(guide) = &mut self.motion_guide {
                guide.forget();
            }
        }
        self.gui_only = frame.gui_only;
        // World frames alone follow the shader pack: the game loads the picked one
        // before it draws one. Title frames draw no terrain and keep the layout
        // through a pack dropped (Shader Options) or not loaded yet (`Renderer::new`),
        // so the next world's sections, which the level loading screen uploads, stay.
        if !frame.title && !frame.gui_only {
            self.follow_terrain_layout();
        }
        let released = self.arena.trim();
        self.graveyard.add(released);
        let left = self.compact_arena();
        if let Some(arena) = &mut self.translucent_arena {
            self.graveyard.add(arena.trim());
        }
        self.graveyard.add(self.sorted_indices.trim());
        arena::free_later(self.graveyard.advance());
        self.shrink_translucent(left);
        if let Some(flat) = &mut self.flat {
            let translucent = self.translucent_arena.as_ref();
            flat.trim(|key| match key.checked_sub(flat::TRANSLUCENT_KEYS) {
                Some(page) => translucent.is_some_and(|a| a.has_page(page)),
                None => self.arena.has_page(key),
            });
        }
        if let Some(vis) = &mut self.visbuf {
            vis.trim(|page| self.arena.has_page(page));
        }
        if let Some(mesh_terrain) = &mut self.mesh_terrain {
            mesh_terrain.store.trim(|page| self.arena.has_page(page));
        }
    }

    /// Decide whether the present thread owns this frame, and stop it before a direct draw.
    fn prepare_frame_generation(&mut self, frame: &Frame) -> bool {
        // Frame generation: its present thread acquires and presents, this frame draws
        // into frames of its own. Not over menus that blur the frame, a shader pack's own post
        // passes (an Iris-style pack's; a native pack draws inside the frame's passes, so the
        // offscreen frames carry it and it is allowed unless HORIZON_FRAMEGEN_NATIVE_PACK=0),
        // HDR output without the HUD's layer (or the float frame HDR was started with) or
        // the title screen.
        let fg = !frame.gui_only
            && self.frame_export.is_none()
            && self.frame_gen.on
            && self.frame_gen.supported
            && !(self.frame_gen.paused || self.frame_gen.refused || self.frame_gen.no_room)
            // Without HDR, the frame is the surface's format, except a native pack's float
            // frame, which draws through a readback stand-in.
            && (self.hdr.as_ref()).map_or(
                self.executor.is_some()
                    || self.output.frame.format == self.config.format.remove_srgb_suffix(),
                hdr::Hdr::layered,
            )
            && !frame.title
            && frame.menu_blur.is_none()
            && frame.hud.blur_regions(0..u32::MAX).next().is_none()
            && self.pack_post.as_ref().is_none_or(|p| p.1.is_none())
            && (self.executor.is_none() || frame_gen::native_pack_allowed())
            && (self.surface.is_none()
                || self.config.usage.contains(wgpu::TextureUsages::COPY_DST));
        // Why frame generation stayed off while the player asked for it, once per
        // condition change: a wrong-looking refusal is otherwise invisible.
        if !fg && self.frame_gen.on && self.frame_export.is_none() && !frame.title {
            let reason = if !self.frame_gen.supported {
                Some("this GPU/backend does not support frame generation compute")
            } else if self.frame_gen.paused || self.frame_gen.refused || self.frame_gen.no_room {
                None // Its own state; it said so when it changed.
            } else if self.hdr.as_ref().is_some_and(|h| !h.layered()) {
                Some("HDR output without the HUD's layer")
            } else if self.hdr.is_none()
                && self.executor.is_none()
                && self.output.frame.format != self.config.format.remove_srgb_suffix()
            {
                Some("the float frame HDR was started with")
            } else if frame.menu_blur.is_some()
                || frame.hud.blur_regions(0..u32::MAX).next().is_some()
            {
                None // Transient: the pause menu's blur, or a mod's region blur.
            } else if self.pack_post.as_ref().is_some_and(|p| p.1.is_some()) {
                Some("a shaders/ pack's own post passes")
            } else if self.executor.is_some() && !frame_gen::native_pack_allowed() {
                Some("HORIZON_FRAMEGEN_NATIVE_PACK=0")
            } else if !(self.surface.is_none()
                || self.config.usage.contains(wgpu::TextureUsages::COPY_DST))
            {
                Some("the surface cannot be copied to")
            } else {
                None
            };
            if let Some(reason) = reason
                && self.frame_gen.logged_refusal.as_deref() != Some(reason)
            {
                log::info!("Horizon renderer: frame generation off while enabled ({reason})");
                self.frame_gen.logged_refusal = Some(reason.to_owned());
            }
        }
        if fg {
            self.frame_gen.logged_refusal = None;
        } else {
            self.frame_gen.stop();
        }
        fg
    }

    fn present_frame(&mut self, present: PresentFrame<'_, '_>) -> Result<bool> {
        let PresentFrame {
            frame,
            overlay,
            target_texture,
            view_target,
            mut encoder,
            mut copies,
            surface_frame,
            reconfigure,
            fg_frames,
            fg_made,
            checks,
            backstop,
            started,
            mut laps,
            world,
        } = present;
        // A 0.2 pack in SDR: its picture finishes on 8 bits before the hand, the camera overlays
        // and the HUD draw over it (`overlay_format`). With frame generation the finish lands
        // on its real frame, whose format is the surface's.
        let finished = (self.output.frame.overlay_format != self.output.frame.format)
            .then(|| {
                let image = surface_frame.as_ref().map(|f| &f.texture);
                image
                    .or(fg_frames.as_ref().map(|f| &f.0))
                    .or(self.offscreen.as_ref())
            })
            .flatten()
            .and_then(|image| {
                let screenshot = self.screenshot.is_some();
                self.readback
                    .finish(&self.device, &mut encoder, image, screenshot)
            });
        let (target_texture, view_target, overlay_format) = match finished {
            Some(texture) => {
                let view = texture.create_view(&wgpu::TextureViewDescriptor {
                    format: Some(self.output.frame.overlay_format),
                    ..Default::default()
                });
                (texture, view, self.output.frame.overlay_format)
            }
            None => (target_texture, view_target, self.output.frame.format),
        };
        let readback =
            self.draw_overlay(&mut encoder, frame, &view_target, &target_texture, &overlay);
        if let Some(world) = &world {
            if world.culling
                && let Some(cull) = &mut self.cull
            {
                cull.end(&self.device, &mut encoder);
            }
            // GPU culling's counts once its world passes are done (phase 2's too).
            if let Some((serial, cpu)) = world.gpu_stats
                && let Some(gpu) = &mut self.gpu_culling
            {
                gpu.copy_stats(&mut encoder, serial, cpu);
            }
        }
        if let Some(timer) = &mut self.gpu_timer {
            timer.end(&self.device, &mut encoder, (&view_target, overlay_format));
        }
        laps.lap("r_passes");
        // The clipped picture for offscreen SDR presentation. Layered screenshots reconstruct
        // their SDR picture in take_readback without changing this or the HDR display targets.
        let sdr_texture = self
            .hdr
            .as_ref()
            .and_then(|h| h.hud())
            .cloned()
            .unwrap_or_else(|| target_texture.clone());
        // Under `HORIZON_FRAMEGEN_DEBUG=generated` a screenshot is the made frame.
        let shown_texture = match &fg_frames {
            Some((_, generated)) if fg_made && frame_gen::generated_only() => generated,
            _ => &sdr_texture,
        };
        let readback = readback.or_else(|| {
            self.screenshot
                .take_if(|request| !frame.gui_only || request.size.is_none())
                .and_then(|request| self.take_readback(request, &mut encoder, shown_texture))
        });
        let export = self.encode_export(&mut encoder, shown_texture);
        if let Some(image) = surface_frame
            .as_ref()
            .map(|f| &f.texture)
            .or(self.offscreen.as_ref())
        {
            self.readback.present(&self.device, &mut encoder, image);
        }
        // With frame generation on a window, its real frame.
        let shown = surface_frame.as_ref().map(|f| &f.texture);
        let shown = shown.or(fg_frames
            .as_ref()
            .filter(|_| self.surface.is_some())
            .map(|f| &f.0));
        match (&self.hdr, shown) {
            (Some(hdr), Some(texture)) => hdr.present_staged(
                &mut self.uploads,
                &mut encoder,
                texture,
                self.pass_times.own.as_mut(),
            ),
            // Offscreen nothing shows HDR: the target gets the frame as SDR shows it, for
            // splitscreen's compositor.
            (Some(_), None) => {
                if let Some(image) = &self.offscreen {
                    self.readback
                        .draw_onto(&self.device, &mut encoder, &sdr_texture, image);
                }
            }
            (None, _) => {}
        }
        // With HDR on, a full-frame screenshot gets an HDR10 copy beside it.
        let hdr_readback = readback
            .as_ref()
            .filter(|(request, _)| request.size.is_none())
            .zip(self.hdr.as_ref())
            .and_then(|(_, hdr)| {
                let texture = hdr.capture(&self.device, &self.queue, &mut encoder)?;
                let size = [self.config.width, self.config.height];
                Some(copy_frame(&self.device, &mut encoder, &texture, size))
            });
        if let Some(backstop) = backstop {
            let (memory, validation) = backstop.errors();
            if frame_targets::frame_lost(memory, validation) {
                self.discard_export(export);
                return self.abandon_frame(frame_targets::Abandoned {
                    encoder: None,
                    copies,
                    surface: surface_frame,
                    generated: fg_frames,
                    screenshot: readback.map(|(request, _)| request),
                    backstop: None,
                });
            }
        }
        // After everything the frame makes and its scopes' verdict: a frame given up drops its
        // encoder, and the belt's chunks would not come back from it.
        self.uploads.finish(&encoder);
        let first_frame = self.first_frame == FirstFrame::Submit;
        // Finished, submitted and presented on the submit thread when nothing after the
        // submission needs this one: screenshots' readbacks, the error scopes (one per
        // thread), the first frame's startup log, VSync's frame callback, a reconfigure.
        // Frame generation presents its own frames (`frame_gen.present` below).
        // A `screenshot-sequence` frame is submitted here, so it can wait for it to
        // finish.
        // Background screenshots read back on an earlier frame are collected on every frame:
        // below, a frame without a readback of its own goes to the submit thread and returns
        // before the collection after the submission, so a finished screenshot waited for the
        // next screenshot's frame (#19213).
        if self.screenshot_result.is_none() {
            self.screenshot_result = self.screenshot_readbacks.poll();
        }
        // What an external upscaler runs ahead of the encoder's rest.
        let mut head = self.world_post.take_head();
        let (encoder, surface_frame, after) = if export.is_none()
            && readback.is_none()
            && !self.cube.has_drawn()
            && frame.pack.frame_timing.is_none()
            && fg_frames.is_none()
            && hdr_readback.is_none()
            && checks.is_none()
            && !first_frame
            && !reconfigure
            && self.hdr_marker.is_none()
            && (surface_frame.is_none() || self.config.present_mode != wgpu::PresentMode::Fifo)
        {
            let offscreen = surface_frame.is_none();
            // Occlusion culling's results, GPU culling's statistics and a shader pack's centre
            // depth are read back as soon as the frame is submitted, as here.
            let culling = self.after_submit();
            let center = match &mut self.pack_post {
                Some((_, Some(post))) => post.submitted(),
                _ => None,
            };
            let after = (culling.is_some() || center.is_some()).then(|| {
                Box::new(move || {
                    if let Some(read) = culling {
                        read();
                    }
                    if let Some(read) = center {
                        read();
                    }
                }) as submit::AfterSubmit
            });
            let job = submit::Job {
                head: std::mem::take(&mut head),
                encoder,
                surface: surface_frame,
                after,
            };
            // The section copies are submitted ahead of the frame on the submit thread.
            match self
                .queue
                .submit_frame(job, copies.take(), Some(&self.device))
            {
                Ok(()) => {
                    self.deferred = Some(offscreen || self.unpaced());
                    self.handed_off = true;
                    self.handed_patches.clone_from(&frame.hud.patches);
                    // The frame's waits for the previous one on the submit thread.
                    self.last_wait += self.queue.take_waited();
                    self.last_encode = started.elapsed().saturating_sub(self.last_wait);
                    self.restore_drawn_world(world);
                    // no face was drawn in this frame (`has_drawn`): reads those drawn before
                    self.cube_submitted();
                    return Ok(true);
                }
                Err((back, first)) => {
                    copies = first;
                    head = back.head;
                    (back.encoder, back.surface, back.after)
                }
            }
        } else {
            (encoder, surface_frame, None)
        };
        // Finishing the commands can run out of memory too (#13624); a screenshot's frame has
        // its own scopes (`checks`) still open.
        let finishing = checks.is_none().then(|| GpuChecks::push(&self.device));
        let commands = crate::spans::time("encode", || encoder.finish());
        if let Some(finishing) = finishing {
            let (memory, validation) = finishing.errors();
            if frame_targets::frame_lost(memory, validation) {
                self.discard_export(export);
                // The belt's chunks closed on the dropped commands are freed, not recalled.
                // Readbacks taken for the submit thread start all the same, as there: one
                // never started would hold its slot for good.
                if let Some(read) = after {
                    read();
                }
                return self.abandon_frame(frame_targets::Abandoned {
                    encoder: None,
                    copies,
                    surface: surface_frame,
                    generated: fg_frames,
                    screenshot: readback.map(|(request, _)| request),
                    backstop: None,
                });
            }
        }
        if first_frame {
            startup_step(format_args!("submitting the first frame"));
            self.first_frame = FirstFrame::Drawn;
        }
        let submission = crate::spans::time("submit", || {
            self.queue
                .submit(copies.into_iter().chain(head).chain([commands]))
        });
        let export_result = export.transpose().and_then(|copy| match copy {
            Some(copy) => self
                .frame_export
                .as_ref()
                .unwrap()
                .submitted(copy, submission.clone()),
            None => Ok(()),
        });
        if let Some(read) = after.or_else(|| self.after_submit()) {
            read();
        }
        self.cube_submitted();
        if let Some(timer) = &mut self.gpu_timer {
            timer.submitted(&self.queue);
            timer.collect(&self.device, &mut self.gpu_times);
        }
        self.pack_timing_submitted();
        if let Some(timer) = &mut self.pass_times.own {
            timer.submitted(&self.queue);
        }
        if let Some((_, Some(post))) = &mut self.pack_post {
            let read = post.submitted();
            let copied_depth = read.is_some();
            if let Some(read) = read {
                read();
            }
            if self.frame_export.is_some() && copied_depth {
                post.await_export_center_depth();
            }
        }
        if checks.is_none() {
            self.given_up = 0;
        }
        let screenshot = checks.is_some();
        let failed = checks.and_then(GpuChecks::pop);
        // A pack's image or storage buffer of a size of its own, made in this frame without
        // scopes of its own, stays invalid where the frame's scopes failed (#13624).
        if screenshot && let Some((_, Some(post))) = &mut self.pack_post {
            post.screenshot_checked(failed.is_some());
        }
        let accepted = failed.is_none();
        if !accepted {
            self.refusal = Some(NotDrawn::ScreenshotNoMemory);
            // A scaled screenshot's encoder hit a GPU error and may have been rejected:
            // invalidate incremental caches and re-upload on the next frame.
            self.frame_lost = true;
            // Made or grown in this frame without scopes of its own, it may be invalid.
            self.prepared.block_draws = None;
            if let Some(vis) = &mut self.visbuf {
                vis.forget();
            }
            if let Some(mesh_terrain) = &mut self.mesh_terrain {
                mesh_terrain.forget_uploads();
            }
        }
        if let Some((request, buffer)) = readback {
            // Out of memory on the way: the PNG would be black; taken again at half the size.
            if let Some(e) = failed {
                log::warn!(
                    "Horizon renderer: a {}x{} screenshot failed ({e}); trying half the size",
                    self.config.width,
                    self.config.height
                );
                self.screenshot_halvings += 1;
                self.screenshot = Some(request);
            } else {
                self.screenshot_halvings = 0;
                let reader = screenshot_readback::Reader {
                    device: self.device.clone(),
                    config: self.config.clone(),
                    submission: submission.clone(),
                };
                if request.background {
                    if let Err(error) =
                        self.screenshot_readbacks
                            .start(reader, request, buffer, hdr_readback)
                    {
                        self.screenshot_result = Some(Err(error.to_string()));
                    }
                } else {
                    self.screenshot_result = Some(
                        reader
                            .read_screenshot(&request, &buffer, hdr_readback.as_ref())
                            .map_err(|e| e.to_string()),
                    );
                }
            }
        }
        if self.screenshot_result.is_none() {
            self.screenshot_result = self.screenshot_readbacks.poll();
        }
        // The frame's own waits for the submit thread (its queue writes and passes).
        self.last_wait += self.queue.take_waited();
        let present = Instant::now();
        if let Some(surface_frame) = surface_frame {
            // On Wayland this ties RedrawRequested to the compositor's frame
            // callbacks, one per refresh. Only VSync (Fifo) waits for the
            // display: with it off, vanilla's window draws uncapped.
            if self.config.present_mode == wgpu::PresentMode::Fifo {
                self.window.pre_present_notify();
            }
            if first_frame {
                startup_step(format_args!("presenting the first frame"));
                device::log_presenting(&self.info, self.config.present_mode);
            }
            self.queue.present(surface_frame);
            if self.hdr.is_some()
                && let Some(marker) = self.hdr_marker.take()
            {
                let _ = std::fs::remove_file(marker);
                log::info!("Horizon renderer: HDR output presented its first frame");
            }
            if reconfigure {
                self.configure_surface();
            }
        } else if let Some((real, generated)) = fg_frames {
            self.present_generated(real, generated, fg_made);
        }
        if self.surface.is_none() || self.unpaced() {
            // No swapchain paces these frames: keep two on the GPU at most.
            if let Some(submission) = submission {
                self.in_flight.push_back(submission);
            }
            if !self.paced_elsewhere {
                self.wait_in_flight();
            }
        }
        self.last_wait += present.elapsed();
        // Inside the present's time already.
        self.queue.take_waited();
        self.last_encode = started.elapsed().saturating_sub(self.last_wait);
        let _ = self.started;
        self.restore_drawn_world(world);
        export_result.map(|()| accepted)
    }

    fn restore_drawn_world(&mut self, world: Option<DrawnWorld>) {
        if let Some(world) = world {
            self.visible = world.visible;
            self.visible_lods = world.visible_lods;
            self.shadow_lods = world.shadow_lods;
            self.shadow_visible = world.shadow_visible;
        }
    }
}
impl Renderer {
    /// Draws `range` of the HUD batch, blurring at each [`HudBatch::blur_region`] in it what
    /// was drawn before it.
    ///
    /// [`HudBatch::blur_region`]: crate::hud::HudBatch::blur_region
    fn draw_hud_range(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        surfaces: &HudSurfaces<'_>,
        range: std::ops::Range<u32>,
        mut timing: Option<&mut pack_timing::PassTiming>,
    ) {
        let hud = surfaces.hud;
        let size = [self.config.width, self.config.height];
        let mut drawn = range.start;
        for (run, strength) in hud.blur_regions(range.clone()) {
            self.hud.draw_range(
                encoder,
                surfaces.hud_target,
                surfaces.coverage,
                self.depth.as_ref().expect(WINDOW_DEPTH),
                hud,
                size,
                drawn..run.start,
                timing.as_deref_mut(),
            );
            drawn = run.end;
            if !self.config.usage.contains(wgpu::TextureUsages::COPY_SRC) {
                continue;
            }
            let (vertices, zoom) = self.hud.prepared_vertices();
            let pixels_per_gui = hud.scale * zoom;
            let bounds = hud.vertices[run.start as usize..run.end as usize]
                .iter()
                .fold(
                    [f32::MAX, f32::MAX, f32::MIN, f32::MIN],
                    |[x0, y0, x1, y1], v| {
                        let [x, y] = v.pos.map(|p| p * pixels_per_gui);
                        [x0.min(x), y0.min(y), x1.max(x), y1.max(y)]
                    },
                );
            // An offscreen region cannot affect a pixel, so do not composite or allocate.
            if bounds[2] <= 0.0
                || bounds[3] <= 0.0
                || bounds[0] >= size[0] as f32
                || bounds[1] >= size[1] as f32
            {
                continue;
            }
            let format = self.output.frame.overlay_format;
            let device = &self.device;
            let half = blur_at_half_size(&self.info);
            let blur = self
                .region_blur
                .get_or_insert_with(|| crate::menu_blur::MenuBlur::new(device, format, half));
            // No room for the targets (#13624): the panel draws over a sharp frame.
            if !blur.ready(device, size) {
                continue;
            }
            let region = crate::menu_blur::Region {
                target: surfaces.view_target,
                size,
                bounds,
                strength,
                vertices,
                range: run,
                pixels_per_gui,
            };
            match self.hdr.as_ref().filter(|_| surfaces.layered) {
                // As the menu blur: the picture so far, the HUD over the world's light,
                // becomes the world, and the HUD starts again over it.
                Some(hdr) => {
                    let (_, source) = blur.source(device, size);
                    hdr.composite(encoder, &source, timing.as_deref_mut());
                    blur.copy_source(device, &self.queue, encoder, surfaces.view_target, size);
                    blur.region(device, &self.queue, encoder, &region, timing.as_deref_mut());
                    hdr.hud_backdrop(encoder, timing.as_deref_mut());
                    if let Some(view) = surfaces.coverage {
                        hud_coverage::clear(encoder, view);
                    }
                }
                None => {
                    blur.copy_region(device, encoder, surfaces.target_texture, &region);
                    blur.region(device, &self.queue, encoder, &region, timing.as_deref_mut());
                }
            }
        }
        self.hud.draw_range(
            encoder,
            surfaces.hud_target,
            surfaces.coverage,
            self.depth.as_ref().expect(WINDOW_DEPTH),
            hud,
            size,
            drawn..range.end,
            timing,
        );
    }
    /// What draws over the world, on the real frame and frame generation's made one:
    /// the hand, entity outlines, post effects, screen effects, the debug crosshair and
    /// the HUD. Returns the world icon's readback, taken on the real frame.
    fn draw_overlay(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        frame: &Frame,
        view_target: &wgpu::TextureView,
        target_texture: &wgpu::Texture,
        overlay: &Overlay,
    ) -> Option<(ScreenshotRequest, wgpu::Buffer)> {
        // Horizon's own pass timings (#5887) time the real frame's overlay only: a made frame's
        // would count the same passes twice.
        let mut timing = if overlay.real {
            self.pass_times.own.take()
        } else {
            None
        };
        // HDR output's layered frame takes the hand and the camera overlays as light, with the
        // world (`Hdr::layered`).
        let layered = self.hdr.as_ref().is_some_and(|h| h.layered());
        let world = !frame.title && !frame.gui_only;
        if let Some(hdr) = &self.hdr {
            hdr.begin_staged(&mut self.uploads, encoder, world);
        }
        if overlay.hand_quads > 0 {
            let attachments = [Some(wgpu::RenderPassColorAttachment {
                view: view_target,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })];
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("First-person hand"),
                timestamp_writes: timing.as_mut().and_then(|t| t.writes("Hand")),
                color_attachments: &attachments,
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: self.depth.as_ref().expect(WINDOW_DEPTH),
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: hand_depth_store(layered),
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            let own = self
                .feature_pipelines
                .overlay_hand
                .as_ref()
                .unwrap_or(&self.feature_pipelines.entity);
            let stage = (self.external.as_deref())
                .filter(|_| overlay.stage_hand)
                .and_then(|n| n.entity_layers());
            let stage = stage.and_then(|l| l.hand(self.output.frame.overlay_format));
            external::set_entity_pipeline(&mut pass, stage, own, false, self.entity_quads.group());
            pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.set_vertex_buffer(0, self.entity_buffer.slice(..));
            self.draw_hand_runs(&mut pass, overlay.hand_quads, overlay.first_hand_vertex);
        }
        // A native mod's turn after the hand, on the real frame only.
        if overlay.real && world && native_render::hand_drawn_hooked() {
            native_render::hand_drawn(&mut native_render::HandDrawn {
                device: &self.device,
                queue: &self.queue,
                encoder: &mut *encoder,
                color: target_texture,
                color_view: view_target,
                color_format: self.output.frame.overlay_format,
                size: [self.config.width, self.config.height],
                hand: if overlay.hand_drawn { frame.hand } else { &[] },
                view_proj: overlay.hand_view_proj,
                camera: frame.camera,
                atlas: self.hud.atlas_texture.as_ref(),
                quad_indices: &self.indices,
            });
        }
        // GameRenderer.render: LevelRenderer.blitEntityOutline after the level and the hand.
        if !frame.gui_only {
            self.entity_outline.draw(
                encoder,
                view_target,
                &self.entity_group,
                &self.indices,
                &self.entity_buffer,
                timing.as_mut(),
            );
        }
        // The world icon grabs here: after the level and the hand, before
        // the effects and the HUD draw over them (`tryTakeScreenshotIfNeeded`
        // runs right after `renderLevel`).
        let readback = self
            .screenshot
            .take_if(|request| !frame.gui_only && overlay.real && request.size.is_some())
            .and_then(|request| self.take_readback(request, encoder, target_texture));
        // GameRenderer.render: applyPostEffects, after the level and before the GUI.
        if world
            && !frame.post_effects.effects.is_empty()
            && target_texture
                .usage()
                .contains(wgpu::TextureUsages::COPY_SRC)
        {
            let device = &self.device;
            let post = self
                .post_effects
                .get_or_insert_with(|| crate::post_chain::PostEffects::new(device));
            // The chains a spectated mob applies compile in the background from the
            // first frame in a world, not in the frame that first needs one.
            post.preload(
                &self.device,
                &self.queue,
                frame.post_effects.root,
                crate::spectator_shaders::chains(),
                target_texture.format(),
            );
            // The world's depth: the window's, or 4x MSAA's resolved one where it drew at the
            // window's size (100% scale); a smaller one doesn't fit the frame.
            let window = [self.config.width, self.config.height];
            let depth = if overlay.world_depth {
                Some(self.depth.as_ref().expect(WINDOW_DEPTH))
            } else {
                (self.world_post.depth_at(window)).filter(|_| overlay.msaa_depth)
            };
            post.apply(
                &self.device,
                &self.queue,
                encoder,
                target_texture,
                view_target,
                window,
                depth,
                &frame.post_effects,
                timing.as_mut(),
            );
        }
        // The layered frame's light eases into the peak, before the camera overlays draw on it,
        // unless a 0.2 pack's own `[tonemap]` did.
        let pack_tonemap = self.executor.is_some_and(|c| c.tone_curve);
        if horizon_tone_curve(layered, world, pack_tonemap)
            && let Some(hdr) = &self.hdr
        {
            hdr.tonemap(encoder, timing.as_mut());
        }
        if !frame.screen.is_empty() {
            let attachments = [Some(wgpu::RenderPassColorAttachment {
                view: view_target,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })];
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Screen effects"),
                timestamp_writes: timing.as_mut().and_then(|t| t.writes("Screen effects")),
                color_attachments: &attachments,
                ..Default::default()
            });
            pass.set_bind_group(0, &self.entity_group, &[]);
            pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.set_vertex_buffer(0, self.screen.buffer.slice(..));
            for (i, quad) in frame.screen.iter().enumerate() {
                if quad.water
                    && let Some(water) = &self.core_water
                {
                    water.draw(&mut pass);
                    pass.set_bind_group(0, &self.entity_group, &[]);
                    pass.set_vertex_buffer(0, self.screen.buffer.slice(..));
                    continue;
                }
                let blend = match quad.blend {
                    crate::screen_effects::Blend::Alpha => 0,
                    crate::screen_effects::Blend::Vignette => 4,
                };
                pass.set_pipeline(&self.screen.pipelines[blend + (quad.sampling & 3) as usize]);
                pass.draw_indexed(0..6, (i * 4) as i32, 0..1);
            }
        }
        if let Some(hdr) = &self.hdr {
            hdr.hud_backdrop(encoder, timing.as_mut());
        }
        // What the HUD and menus draw on: the layered frame's HUD target, else the frame.
        let hud = self
            .hdr
            .as_ref()
            .and_then(|h| h.hud())
            .map(|t| t.create_view(&Default::default()));
        let hud_target = hud.as_ref().unwrap_or(view_target);
        let coverage = self.hdr.as_ref().and_then(|h| h.coverage_view());
        if let Some(view) = &coverage {
            hud_coverage::clear(encoder, view);
        }
        // GameRenderer.render3dHud: the debug crosshair after the hand and
        // the screen effects.
        if overlay.crosshair > 0 {
            let mut attachments: [Option<wgpu::RenderPassColorAttachment<'_>>; 2] = [
                Some(wgpu::RenderPassColorAttachment {
                    view: hud_target,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                }),
                None,
            ];
            let attachment_len = if let Some(view) = &coverage {
                attachments[1] = Some(hud_coverage::attachment(view));
                2
            } else {
                1
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("3d crosshair"),
                timestamp_writes: timing.as_mut().and_then(|t| t.writes("Crosshair")),
                color_attachments: &attachments[..attachment_len],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: self.depth.as_ref().expect(WINDOW_DEPTH),
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(match &coverage {
                Some(_) => self.lines.debug_crosshair.as_ref().unwrap(),
                None => self
                    .lines
                    .overlay_crosshair
                    .as_ref()
                    .unwrap_or(&self.lines.on_top),
            });
            pass.set_bind_group(0, &self.lines.crosshair_group, &[]);
            pass.set_vertex_buffer(0, self.lines.buffer.slice(..));
            let first = overlay.first_crosshair;
            pass.draw(0..4, first..first + overlay.crosshair);
        }
        let wants_blur = frame
            .menu_blur
            .filter(|_| self.config.usage.contains(wgpu::TextureUsages::COPY_SRC));
        // Without the room for its targets (#13624) the menu draws over the frame unblurred;
        // the next screen that blurs tries again.
        let mut menu_blur = wants_blur;
        if menu_blur.is_some() {
            let format = self.output.frame.overlay_format;
            let device = &self.device;
            let half = blur_at_half_size(&self.info);
            let size = [self.config.width, self.config.height];
            let blur = self
                .menu_blur
                .get_or_insert_with(|| crate::menu_blur::MenuBlur::new(device, format, half));
            if !blur.ready(device, size) {
                menu_blur = None;
            }
        }
        let blur_at = menu_blur.map_or(0, |_| frame.hud.blur_at);
        let surfaces = HudSurfaces {
            hud: frame.hud,
            hud_target,
            coverage: coverage.as_ref(),
            view_target,
            target_texture,
            layered,
        };
        if let Some(blur) = &mut self.region_blur {
            blur.begin_regions();
        }
        self.draw_hud_range(encoder, &surfaces, 0..blur_at, timing.as_mut());
        if let Some(radius) = menu_blur {
            let format = self.output.frame.overlay_format;
            let device = &self.device;
            let half = blur_at_half_size(&self.info);
            let blur = self
                .menu_blur
                .get_or_insert_with(|| crate::menu_blur::MenuBlur::new(device, format, half));
            let size = [self.config.width, self.config.height];
            match self.hdr.as_ref().filter(|_| layered) {
                // The blur keeps light above white: it blurs the picture so far, the HUD over
                // the world's light, which becomes the world the menu draws over.
                Some(hdr) => {
                    let (_, source) = blur.source(device, size);
                    hdr.composite(encoder, &source, timing.as_mut());
                    blur.blur(
                        device,
                        &self.queue,
                        encoder,
                        view_target,
                        size,
                        radius,
                        timing.as_mut(),
                    );
                    hdr.hud_backdrop(encoder, timing.as_mut());
                }
                None => blur.apply(
                    device,
                    &self.queue,
                    encoder,
                    target_texture,
                    view_target,
                    size,
                    radius,
                    timing.as_mut(),
                ),
            }
            if let Some(view) = &coverage {
                hud_coverage::clear(encoder, view);
            }
        } else if wants_blur.is_none()
            && let Some(blur) = &mut self.menu_blur
        {
            blur.release();
        }
        if frame.hud.blur_regions(0..u32::MAX).next().is_none()
            && let Some(blur) = &mut self.region_blur
        {
            blur.release();
        }
        let rest = blur_at..frame.hud.vertices.len() as u32;
        self.draw_hud_range(encoder, &surfaces, rest, timing.as_mut());
        if overlay.real {
            self.pass_times.own = timing;
        }
        readback
    }
}
/// Whether the blur is slow enough on this adapter to run at half size (`menu_blur`).
fn blur_at_half_size(info: &wgpu::AdapterInfo) -> bool {
    is_software(info.device_type)
        || (info.device_type == wgpu::DeviceType::IntegratedGpu
            && !(info.backend == wgpu::Backend::Metal && info.name.starts_with("Apple")))
}
/// Where [`Renderer::draw_hud_range`] draws, and what its region blurs read.
struct HudSurfaces<'a> {
    hud: &'a crate::hud::HudBatch,
    hud_target: &'a wgpu::TextureView,
    coverage: Option<&'a wgpu::TextureView>,
    view_target: &'a wgpu::TextureView,
    target_texture: &'a wgpu::Texture,
    layered: bool,
}
/// Window frames are drawn only once their depth is made (`remake_depth`).
const WINDOW_DEPTH: &str = "the window's depth is made before its frames";
/// Window frames given up in a row for want of video memory before the game ends (#13624):
/// about two seconds.
const GIVEN_UP_LIMIT: u32 = 120;
/// Out-of-memory and validation error scopes, popped together: the first error either caught.
struct GpuChecks {
    // Dropped (popped) in this order, the reverse of `push`'s: wgpu panics on any other.
    validation: wgpu::ErrorScopeGuard,
    memory: wgpu::ErrorScopeGuard,
}
impl GpuChecks {
    fn push(device: &wgpu::Device) -> Self {
        let memory = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        Self { memory, validation }
    }
    fn pop(self) -> Option<wgpu::Error> {
        let (memory, validation) = self.errors();
        memory.or(validation)
    }
    /// The out-of-memory scope's error and the validation scope's.
    fn errors(self) -> (Option<wgpu::Error>, Option<wgpu::Error>) {
        let validation = pollster::block_on(self.validation.pop());
        let memory = pollster::block_on(self.memory.pop());
        (memory, validation)
    }
}
/// How many times the window's size a scaled screenshot is: the Resolution Scale
/// `world_scale` when above 1, times `quality`, as far as a side fits in
/// `max_side` pixels and the readback in `max_buffer` bytes.
fn scaled_screenshot_factor(
    [width, height]: [u32; 2],
    world_scale: f32,
    quality: u32,
    max_side: u32,
    max_buffer: u64,
) -> f32 {
    let wanted = world_scale.max(1.0) * quality.max(1) as f32;
    let (w, h) = (f64::from(width.max(1)), f64::from(height.max(1)));
    let side = f64::from(max_side) / w.max(h);
    // padded_row(w * f) * h * f <= (4 * w * f + 256) * h * f <= max_buffer.
    let (a, b) = (4.0 * w * h, 256.0 * h);
    let buffer = ((b * b + 4.0 * a * max_buffer as f64).sqrt() - b) / (2.0 * a);
    wanted.min(side.min(buffer) as f32)
}
/// Bytes per row of a `width`-pixel frame read back at 4 bytes a pixel.
fn padded_row(width: u32) -> u32 {
    (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
}
/// Encodes the copy of `texture`'s `size` pixels into a mappable buffer.
pub(crate) fn copy_frame(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    texture: &wgpu::Texture,
    [width, height]: [u32; 2],
) -> wgpu::Buffer {
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Horizon screenshot"),
        size: u64::from(padded_row(width)) * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    copy_frame_into(encoder, texture, &buffer, [width, height]);
    buffer
}

fn copy_frame_into(
    encoder: &mut wgpu::CommandEncoder,
    texture: &wgpu::Texture,
    buffer: &wgpu::Buffer,
    [width, height]: [u32; 2],
) {
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_row(width)),
                rows_per_image: None,
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
}
/// `screenshots/2026-10-28_12.00.00.png` -> `screenshots/2026-10-28_12.00.00-hdr.png`.
fn hdr_screenshot_path(path: &std::path::Path) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!("{stem}-hdr.png"))
}
/// `Rgb10a2Unorm` pixels as 16-bit RGB, big-endian as PNG stores it: each 10-bit value
/// with its top bits repeated below, so 0 stays 0 and 1023 becomes 65535.
fn hdr10_to_rgb16(pixels: &[[u8; 4]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(pixels.len() * 6);
    for &px in pixels {
        let v = u32::from_le_bytes(px);
        for shift in [0, 10, 20] {
            let c = (v >> shift & 0x3ff) as u16;
            out.extend_from_slice(&(c << 6 | c >> 4).to_be_bytes());
        }
    }
    out
}
/// Centre-crop the frame to a square and average it down to `size`.
pub(crate) fn square_downscale(pixels: &[u8], width: u32, height: u32, size: [u32; 2]) -> Vec<u8> {
    let (side, cx, cy) = if width > height {
        (height, (width - height) / 2, 0)
    } else {
        (width, 0, (height - width) / 2)
    };
    let [tw, th] = size;
    let mut out = vec![0u8; (tw * th * 4) as usize];
    for ty in 0..th {
        let y0 = cy + ty * side / th;
        let y1 = cy + (ty + 1) * side / th;
        for tx in 0..tw {
            let x0 = cx + tx * side / tw;
            let x1 = cx + (tx + 1) * side / tw;
            let (mut r, mut g, mut b) = (0u32, 0u32, 0u32);
            for y in y0..y1 {
                for x in x0..x1 {
                    let p = ((y * width + x) * 4) as usize;
                    r += u32::from(pixels[p]);
                    g += u32::from(pixels[p + 1]);
                    b += u32::from(pixels[p + 2]);
                }
            }
            let count = (x1 - x0) * (y1 - y0);
            let o = ((ty * tw + tx) * 4) as usize;
            out[o..o + 4].copy_from_slice(&[
                (r / count) as u8,
                (g / count) as u8,
                (b / count) as u8,
                255,
            ]);
        }
    }
    out
}
mod view_frustum;
#[doc(hidden)]
pub use resident::{Resident, Visible as ResidentVisible};
pub use view_frustum::{AabbBatch, Frustum};

#[cfg(feature = "test-support")]
pub fn test_frustum(planes: [Vec4; 6]) -> JoinedFrusta {
    JoinedFrusta::new(Frustum::new(planes), [])
}
/// Vanilla's `Projection`: reversed depth (near maps to 1, far to 0, tests
/// are GREATER_THAN_OR_EQUAL), which keeps far faces a hair apart, like
/// fire_side's 0.01 pixel in front of its block, from z-fighting.
/// The section the camera is in.
fn camera_section(camera: DVec3, min_y: i32) -> SectionKey {
    (
        (camera.x.floor() as i32) >> 4,
        (camera.y.floor() as i32 - min_y) >> 4,
        (camera.z.floor() as i32) >> 4,
    )
}

/// The near plane of the world's projection, in blocks.
const NEAR_PLANE: f32 = 0.05;

/// The inputs shared by world and GUI-only frames after preparing their color target.
struct PresentFrame<'frame, 'data> {
    frame: &'frame Frame<'data>,
    overlay: Overlay,
    target_texture: wgpu::Texture,
    view_target: wgpu::TextureView,
    encoder: wgpu::CommandEncoder,
    copies: Option<wgpu::CommandBuffer>,
    surface_frame: Option<wgpu::SurfaceTexture>,
    reconfigure: bool,
    fg_frames: Option<(wgpu::Texture, wgpu::Texture)>,
    fg_made: bool,
    checks: Option<GpuChecks>,
    backstop: Option<GpuChecks>,
    started: Instant,
    laps: crate::spans::Laps,
    world: Option<DrawnWorld>,
}

struct DrawnWorld {
    visible: Vec<resident::Visible>,
    visible_lods: Vec<lod::Visible>,
    shadow_lods: Vec<lod::Visible>,
    shadow_visible: Vec<resident::Visible>,
    culling: bool,
    gpu_stats: Option<(u64, [usize; 3])>,
}

/// Counts and offsets `Renderer::draw_overlay` draws from this frame's buffers.
#[derive(Default)]
struct Overlay {
    /// Zero when a shader pack draws the hand.
    hand_quads: u32,
    /// The hand is lit by a Horizon pack's entity stage (`EntityBatch::stage_hand`).
    stage_hand: bool,
    first_hand_vertex: i32,
    crosshair: u32,
    first_crosshair: u32,
    /// The world drew into `depth` (post effects may read it), not a scaled target's.
    world_depth: bool,
    /// 4x MSAA drew the world, resolved into the scaled target at the window's size, without
    /// frame generation: post effects read that target's depth. A frame-generation pair keeps
    /// none, as its made frame has no depth of its own and an effect would flicker.
    msaa_depth: bool,
    /// The real frame, not frame generation's made one: the world icon grabs it.
    real: bool,
    /// The game drew the first-person hand, in its own pass or at the end of the world's
    /// (`hand_in_world`), not a shader pack.
    hand_drawn: bool,
    /// Camera-relative world to clip space for the hand: its own field of view and the bob.
    hand_view_proj: Mat4,
}

pub(crate) fn world_projection(fov_degrees: f32, aspect: f32, far: f32) -> Mat4 {
    Mat4::perspective_rh(fov_degrees.to_radians(), aspect, far, NEAR_PLANE)
}

/// Calls `draw(first, quads)` for each run of a mesh's solid quads that can
/// face `eye` (`view::projection_center`), the mesh at the camera-relative
/// `origin`; all of them when there is no eye.
fn facing_runs(sides: &Sides, eye: Option<Vec3>, origin: [f32; 3], draw: impl FnMut(u32, u32)) {
    facing_runs_from(sides, eye, None, origin, Quads::All, draw)
}
/// `facing_runs` for the eye and, with `low`, every eye straight below it down to that
/// camera-relative height (the water mirror's eye).
#[inline]
fn facing_runs_from(
    sides: &Sides,
    eye: Option<Vec3>,
    low: Option<f32>,
    origin: [f32; 3],
    part: Quads,
    draw: impl FnMut(u32, u32),
) {
    match eye {
        Some(eye) => {
            let eye = eye - Vec3::from(origin);
            let low = low.map_or(eye.y, |y| (y - origin[1]).min(eye.y));
            sides.visible_from(eye.to_array(), low, part, draw)
        }
        None => sides.every(part, draw),
    }
}

#[cfg(test)]
mod frame_policy_tests;
#[cfg(test)]
mod solid_parts_tests;

fn want_packed_layout(
    has_flat: bool,
    has_pack: bool,
    pack_terrain_flat: bool,
    packed_on: bool,
) -> bool {
    has_flat && (!has_pack || pack_terrain_flat) && packed_on
}

/// Whether [`Renderer::resize`] has to reconfigure the surface (or rebuild the offscreen
/// target) and its depth/shader buffers. Same-size resizes on an already-configured target
/// (e.g. restoring from minimize) return early; acquire still handles `Outdated`/`Lost`.
fn resize_needs_reconfigure(
    current: [u32; 2],
    next: [u32; 2],
    surface_unconfigured: bool,
    has_target: bool,
) -> bool {
    current != next || surface_unconfigured || !has_target
}

#[cfg(any(target_os = "android", test))]
fn drop_android_surfaces<T, U>(
    active: &mut Option<T>,
    spare: &mut Option<U>,
    finish: impl FnOnce(),
) {
    if active.is_some() || spare.is_some() {
        finish();
        *active = None;
        *spare = None;
    }
}

/// 1x1 transparent RGBA8 texel used when an optional texture exceeds the device limit.
const FALLBACK_TEXEL: &[u8] = &[0; 4];

fn texture_within_limit(label: &str, width: u32, height: u32, limit: u32) -> bool {
    if width > 0 && height > 0 && width <= limit && height <= limit {
        true
    } else {
        log::warn!(
            "Horizon: {label} texture {width}x{height} exceeds device limit {limit}px or is empty; using 1x1 fallback"
        );
        false
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod sprite_upload_tests;

#[cfg(test)]
mod shadow_face_tests;

#[cfg(test)]
mod shadow_caster_tests;

type PackBuildResult =
    std::result::Result<std::result::Result<pack_post::PackPost, pack_post::Refused>, String>;

/// A `shaders/` pack building on its own thread (`Renderer::load_shader_pack`): the dimension it
/// is for, the thread (a panic in it contained), and what the game named it with and when.
/// Retiring it (another pack, none, or another dimension) cancels the build and keeps its
/// `JoinHandle` in [`RetiredPackBuilds`] so teardown can wait for the thread to exit.
struct PackLoading {
    dimension: i32,
    /// Held to be dropped on retire: that cancels the build.
    _cancel: CancelOnDrop,
    thread: std::thread::JoinHandle<PackBuildResult>,
    label: String,
    started: std::time::Instant,
}

/// Retired classic shader pack build threads whose results are no longer needed, kept so
/// renderer teardown joins them before dropping GPU resources and reaped opportunistically
/// as they finish.
#[derive(Default)]
struct RetiredPackBuilds {
    handles: Vec<std::thread::JoinHandle<PackBuildResult>>,
}

impl RetiredPackBuilds {
    /// Cancels `loading`, discards its result, and tracks its thread until it exits.
    fn retire(&mut self, loading: PackLoading) {
        self.reap_finished();
        let PackLoading {
            _cancel, thread, ..
        } = loading;
        drop(_cancel);
        if thread.is_finished() {
            let _ = thread.join();
        } else {
            self.handles.push(thread);
        }
    }

    /// Joins and removes any retired threads that have already finished, discarding results
    /// and ignoring panics.
    fn reap_finished(&mut self) {
        let mut i = 0;
        while i < self.handles.len() {
            if self.handles[i].is_finished() {
                let _ = self.handles.swap_remove(i).join();
            } else {
                i += 1;
            }
        }
    }

    /// Blocks until every retired build thread has exited, discarding results and ignoring panics.
    fn join_all(&mut self) {
        for handle in self.handles.drain(..) {
            let _ = handle.join();
        }
    }
}

impl Drop for RetiredPackBuilds {
    fn drop(&mut self) {
        self.join_all();
    }
}

/// Sets its flag when dropped: `PackLoading`'s cancel, which `PackPost::new` checks per program.
struct CancelOnDrop(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

type BlockEntityBlock = ([i32; 3], u32);

#[derive(Clone, Copy)]
enum SectionVisibility {
    Inside,
    TestBlocks,
    CacheOnly,
}

fn select_block_entity_sections<'a>(
    sections: impl Iterator<Item = (&'a SectionKey, &'a Vec<BlockEntityBlock>)> + 'a,
    shown: impl Fn(&SectionKey) -> bool + 'a,
    min_y: i32,
    camera: DVec3,
    frustum: Option<JoinedFrusta>,
    section_marks: impl Fn(&SectionKey, &[BlockEntityBlock]) -> u8 + 'a,
    warm_cache: bool,
) -> impl Iterator<Item = (&'a [BlockEntityBlock], bool, SectionVisibility)> + 'a {
    sections.filter_map(move |(key, blocks)| {
        // Include the same one-block margin as the per-block test.
        let min = (DVec3::new(
            f64::from(key.0 * 16 - 1),
            f64::from(min_y + key.1 * 16 - 1),
            f64::from(key.2 * 16 - 1),
        ) - camera)
            .as_vec3();
        let max = min + Vec3::splat(18.0);
        let distance_squared = Vec3::ZERO.max(min).min(max).length_squared();
        let nearby = distance_squared <= 64.0 * 64.0;
        let mut flags = None;
        let mut flags = || *flags.get_or_insert_with(|| section_marks(key, blocks));
        if !(nearby || (distance_squared <= 256.0 * 256.0 && flags() & 2 != 0)) {
            return None;
        }
        let visibility = match &frustum {
            None => SectionVisibility::Inside,
            Some(v) if v.contains(min, max) => SectionVisibility::Inside,
            Some(v) if v.intersects(min, max) || flags() & 1 != 0 => SectionVisibility::TestBlocks,
            _ if warm_cache && nearby => SectionVisibility::CacheOnly,
            _ => return None,
        };
        shown(key).then_some((blocks.as_slice(), nearby, visibility))
    })
}

fn camera_section_blocks(
    (blocks, _, visibility): (&[BlockEntityBlock], bool, SectionVisibility),
) -> impl Iterator<Item = (&BlockEntityBlock, bool)> {
    let inside = matches!(visibility, SectionVisibility::Inside);
    blocks.iter().map(move |block| (block, inside))
}

/// A section on a frustum edge, or retained for an off-screen renderer,
/// still needs the individual model bounds tested.
pub fn block_entity_in_view(
    (pos, state): BlockEntityBlock,
    camera: DVec3,
    frustum: Option<&JoinedFrusta>,
    marks: &[u8],
) -> bool {
    marks
        .get(state as usize)
        .is_some_and(|flags| flags & 1 != 0)
        || frustum.is_none_or(|v| {
            let o = (DVec3::from_array(pos.map(f64::from)) - camera).as_vec3();
            v.intersects(o - Vec3::ONE, o + Vec3::splat(2.0))
        })
}

fn collect_block_entities<'a>(
    sections: impl Iterator<Item = (&'a [BlockEntityBlock], bool, SectionVisibility)>,
    camera: DVec3,
    frustum: Option<&JoinedFrusta>,
    marks: &[u8],
    live: impl Fn([i32; 3], u32) -> bool,
) -> (Vec<&'a BlockEntityBlock>, Vec<&'a BlockEntityBlock>) {
    let mut candidates = Vec::new();
    let mut visible = Vec::new();
    for (blocks, nearby, visibility) in sections {
        for block in blocks {
            if !live(block.0, block.1) {
                continue;
            }
            if nearby {
                candidates.push(block);
            }
            let draw = match visibility {
                SectionVisibility::Inside => true,
                SectionVisibility::CacheOnly => false,
                SectionVisibility::TestBlocks => {
                    block_entity_in_view(*block, camera, frustum, marks)
                }
            };
            if draw {
                visible.push(block);
            }
        }
    }
    (visible, candidates)
}

/// `Renderer::block_entity_marks`: the immutable marks table they were worked out for and each
/// section's (membership revision, marks). Keeping the allocation alive prevents address reuse.
#[derive(Default)]
struct BlockEntityMarks {
    table: Option<Arc<[u8]>>,
    sections: FxHashMap<SectionKey, (u64, u8)>,
}

/// The OR of `marks` over `blocks`, remembered while `key`'s membership revision is unchanged.
fn cached_section_mark(
    cache: &std::cell::RefCell<BlockEntityMarks>,
    revisions: &FxHashMap<SectionKey, u64>,
    section_count: usize,
    key: &SectionKey,
    blocks: &[([i32; 3], u32)],
    marks: Option<&Arc<[u8]>>,
) -> u8 {
    let Some(marks) = marks else {
        return 0;
    };
    if marks.is_empty() {
        return 0;
    }
    let worked = || {
        blocks.iter().fold(0u8, |all, (_, state)| {
            all | marks.get(*state as usize).copied().unwrap_or(0)
        })
    };
    let Some(&revision) = revisions.get(key) else {
        return worked();
    };
    let mut cache = cache.borrow_mut();
    if !cache
        .table
        .as_ref()
        .is_some_and(|table| Arc::ptr_eq(table, marks))
        || cache.sections.len() > 2 * section_count + 64
    {
        cache.table = Some(marks.clone());
        cache.sections.clear();
    }
    match cache.sections.get(key) {
        Some(&(kept, mark)) if kept == revision => mark,
        _ => {
            let mark = worked();
            cache.sections.insert(*key, (revision, mark));
            mark
        }
    }
}

#[cfg(test)]
mod block_entity_mark_tests;

#[cfg(test)]
mod pack_loading_tests;

#[cfg(test)]
mod shader_game_time_tests;
