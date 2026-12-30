//! GPU renderer: terrain, sky, block outline and HUD. Camera-relative section origins keep world coordinates precise.
use crate::{
    Result,
    block_entity_render::{
        Rest, SkullCandidates, StaticCacheFrameStats, StaticSectionRevision, StaticSectionSnapshot,
        StillSkullFrame,
    },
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
pub(crate) fn entity_shader() -> String {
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
    let terrain = match WITHOUT_EMISSIVE.load(std::sync::atomic::Ordering::Relaxed) {
        true => without_emissive(&terrain),
        false => terrain,
    };
    world_warp::with_warp(&(wgsl_prefix::HDR_LIGHT.to_owned() + &terrain))
}

/// Whether the renderer's terrain shaders look for no emissive overlays (terrain.wgsl's
/// `EMISSIVE_LAYERS`): on OpenGL, until there are some (`native_emissive::wanted`).
static WITHOUT_EMISSIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn without_emissive(terrain: &str) -> String {
    terrain.replacen(
        "override EMISSIVE_LAYERS: bool = true;",
        "override EMISSIVE_LAYERS: bool = false;",
        1,
    )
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

/// The depth bias entities and the first-person hand draw with.
const ENTITY_BIAS: wgpu::DepthBiasState = wgpu::DepthBiasState {
    constant: 128,
    slope_scale: 0.0,
    clamp: 0.0,
};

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
mod hand_pipelines;
mod prepared_model;
mod still_skulls;
pub use block_instances::{BannerDraws, BlockInstances};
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
thread_local! {
    static ABANDON_HUD_ANIMATION_TICK: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
    static ABANDONED_HUD_ANIMATION_TICK: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// Give up the real frame at this texture tick just after its HUD animation commands were recorded.
#[cfg(feature = "test-support")]
pub fn abandon_hud_animation_frame_at(tick: u64) {
    ABANDON_HUD_ANIMATION_TICK.with(|armed| assert!(armed.replace(Some(tick)).is_none()));
    ABANDONED_HUD_ANIMATION_TICK.with(|done| assert!(done.get().is_none()));
}

/// The controlled abandonment that actually ran, not merely the requested tick.
#[cfg(feature = "test-support")]
pub fn take_abandoned_hud_animation_tick() -> Option<u64> {
    ABANDONED_HUD_ANIMATION_TICK.with(|done| done.take())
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

/// How far a view's merged quads stand out of their edges (terrain.wgsl's `merged_position`), in
/// blocks per block of distance from its eye: an eighth of its pixel.
fn merged_spread(tan_half_fov: f32, height: u32) -> f32 {
    tan_half_fov / (4.0 * height.max(1) as f32)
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

/// Whether Translucent Batching is on: where
/// indirect multi-draws take its batches. OpenGL needs the native list command too,
/// otherwise the backend loops over the entries on the CPU.
/// Frames drawn flat (Metal, Intel Gen11/Gen12's Vulkan driver) take it too: their
/// translucent calls then come one per page of its arena rather than about one per section.
fn translucent_batchable(info: &wgpu::AdapterInfo, multi_draw: bool, gl_multi_draw: bool) -> bool {
    multi_draw && (info.backend != wgpu::Backend::Gl || gl_multi_draw)
}

/// The parts of a mesh's solid quads that its draws hold, each with its group: group 0's draws
/// come first (`[..opaque_end]`), then group 1's (`[cutout_start..]`). Without `split`, one
/// group of every quad. The two solid passes (`splits_solid`) put a fading mesh's quads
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

/// Whether the adapter is one of Apple's tiled GPUs, where a discard costs
/// hidden-surface removal. Metal is just the API on a Mac — Intel and AMD
/// Macs use it too, with no tiled-memory discard penalty. Metal reports no PCI
/// vendor, so the name is what tells Apple's GPUs apart.
fn tiled_solid_gpu(info: &wgpu::AdapterInfo) -> bool {
    info.backend == wgpu::Backend::Metal && info.name.starts_with("Apple")
}

/// Whether solid terrain draws in two passes, opaque quads through a shader that never
/// discards and then the cutout ones: on Apple's tiled GPUs, and on Intel's integrated GPUs
/// under Vulkan. There the pixels, not the second pass's draws, are the dear part: on a UHD
/// Graphics 620 a fixed scene took 15 to 25% less GPU time.
fn splits_solid(info: &wgpu::AdapterInfo) -> bool {
    let intel_integrated = info.backend == wgpu::Backend::Vulkan
        && info.vendor == 0x8086
        && info.device_type == wgpu::DeviceType::IntegratedGpu;
    tiled_solid_gpu(info) || intel_integrated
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
/// are on (`flat_draws`), for a `shaders/` pack's terrain or water programs (`terrain`) or a shadow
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
/// `vkCmdDrawIndexedIndirect` a draw. Keep the shadow and quad culling paths off on Metal
/// and OpenGL, even where GL offers native lists for translucent batching.
fn native_multi_draw_limit(adapter: &wgpu::Adapter, multi_draw: bool) -> u32 {
    match adapter.get_info().backend {
        _ if !multi_draw => 0,
        wgpu::Backend::Dx12 => u32::MAX,
        #[cfg(not(target_vendor = "apple"))]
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
mod frame_acquire;
mod frame_export;
mod frame_gen;
mod frame_start;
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
#[cfg(test)]
mod screen_blend_tests;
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
use crate::section_map::SectionMap;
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
pub(crate) use pack_atlas::stitch::stitch_rectangles;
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
mod tune;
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
mod upload_cache;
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
mod world_passes;
mod world_post;
pub mod world_primitives;
mod world_views;
pub mod world_warp;

mod draw_frame;
mod frame_data;
mod present;
mod renderer_shaders;
mod section_gpu;
mod sprite_textures;
mod surface_lifecycle;

use frame_data::*;
use present::*;
use section_gpu::*;
use sprite_textures::*;
use surface_lifecycle::*;

pub(crate) use frame_data::fog_uniform;
pub use frame_data::{
    BorderDraw, CelestialVisibility, Frame, ScreenshotRequest, SolidPipeline, shader_game_time,
};
pub(crate) use present::{copy_frame, square_downscale};
pub(crate) use section_gpu::collect_animated_layers;
pub use section_gpu::{SectionColumns, SectionKey, SectionLists, block_entity_in_view};
pub(in crate::gfx) use sprite_textures::terrain_group;
pub use sprite_textures::{Gpu, PreparedTextures, expect_adapter};
pub(crate) use sprite_textures::{
    MORE_SPRITE_ARRAYS, SPRITE_ARRAYS, adapter_sprite_arrays, array_layers, await_adapter,
    bound_sprite_arrays, sprite_arrays_for, sprite_split,
};
pub use world_warp::WorldWarp;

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
    /// The view's camera-relative eye, zero but in a mod's world view; w its `merged_spread`.
    view_origin: [f32; 4],
    /// A mod's world view's own (`world_views::ViewCamera`), zero outside one: x -1 when it is
    /// mirrored, else 1; y the clip-space depth its entities come forward; z 1 with a clip plane.
    world_view: [f32; 4],
    /// The world warp (`world_warp::WorldWarp::uniform`): `[0].x` 1 with one, `[1]` its
    /// parameters; zero draws the world flat.
    world_warp: world_warp::WarpUniform,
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
    /// Its terrain looks for no emissive overlays (`WITHOUT_EMISSIVE`).
    without_emissive: bool,
    /// A frame brought the first overlays: it is to be made again to draw them.
    emissive_rebuild: bool,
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
    /// How long the last frame was held back before its input was read (`hold_next_frame`):
    /// waiting for the GPU or the display too, but before the frame began.
    pub held: std::time::Duration,
    pacer: crate::low_latency::Pacer,
    /// The part of the waits since `hold_next_frame` that starting later shortens: the GPU
    /// finishing a frame, or the display handing back an image. Not what acquiring and
    /// presenting themselves cost, which would hold frames back further and further.
    blocked: std::time::Duration,
    /// Keep one frame queued on the GPU, not two (`hold_next_frame`).
    queue_one: bool,
    /// When the frame being drawn read its input.
    pub input_read: Option<Instant>,
    pub latency_probe: Option<crate::low_latency::Probe>,
    /// CPU time of the last `render`, waits excluded.
    pub last_encode: std::time::Duration,
    /// What this renderer's display last reported (`DisplayWatch`), its own: another
    /// renderer's watch never changes it.
    reading: output::DisplayReading,
    /// The watch was just made: the settings' Auto values take what it reported.
    display_fresh: bool,
    /// Also present for a hidden winit window, absent for a windowless target.
    window: Option<Arc<Window>>,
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
    /// Whether the last world frame had a pack to lay sections out for.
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
    gpu_baseline: bool,
    /// Whether the last frame drew its terrain flat (`flat_frame`).
    drew_flat: bool,
    /// GPU frames since GPU culling was switched on: the first and every 64th after it
    /// check its records (`check_gpu_records`).
    #[cfg(debug_assertions)]
    gpu_checks: u32,
    sky: wgpu::RenderPipeline,
    /// The main sky without the sunrise fan, which `sunrise_pipeline` draws as
    /// geometry over it. The mirror keeps `sky`: its per-pixel fan is cheap at
    /// the reflection's size and needs no second projection.
    sky_base: wgpu::RenderPipeline,
    /// Depth-tested (`CompareFunction::Equal` at reversed-Z `z = 0.0`) variants
    /// drawn after solid terrain so occluded sky pixels are skipped by early-Z.
    sky_base_after_solid: wgpu::RenderPipeline,
    sunrise_pipeline: wgpu::RenderPipeline,
    sunrise_after_solid: wgpu::RenderPipeline,
    sunrise_buffer: wgpu::Buffer,
    dark_disc: wgpu::RenderPipeline,
    dark_disc_after_solid: wgpu::RenderPipeline,
    /// Clears the world pass's depth to the far plane so the first-person hand draws in the
    /// same pass (`hand_in_world`), where a pass of its own would cost more
    /// (`HAND_DEPTH_CLEARS_IN_A_PASS`).
    depth_reset: wgpu::RenderPipeline,
    lines: wgpu::RenderPipeline,
    lines_secondary: wgpu::RenderPipeline,
    /// A resource pack's `core/rendertype_lines`, which draws the block outline in their place.
    core_lines: Option<core_lines::CoreLines>,
    core_text: Option<core_text::CoreText>,
    core_models: Option<core_models::World>,
    /// The packs' `core/sky` and `core/stars`, drawn in place of the native sky and stars.
    core_sky: Option<core_sky::CoreSky>,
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
    /// Gizmo lines: opaque ones (`RenderTypes.lines`, which writes depth),
    /// translucent ones (`RenderTypes.linesTranslucentNoDepthWrite`) and the
    /// always-on-top ones.
    debug_lines_opaque: wgpu::RenderPipeline,
    debug_lines: wgpu::RenderPipeline,
    debug_lines_on_top: wgpu::RenderPipeline,
    debug_crosshair: Option<wgpu::RenderPipeline>,
    /// The debug crosshair and the first-person hand in `overlay_format`, where it isn't the
    /// frame's.
    overlay_crosshair: Option<wgpu::RenderPipeline>,
    overlay_hand: Option<wgpu::RenderPipeline>,
    debug_line_buffer: wgpu::Buffer,
    debug_line_capacity: u64,
    /// The terrain resources with the debug crosshair's projection
    /// (`crosshair_globals`).
    crosshair_group: wgpu::BindGroup,
    crosshair_globals: wgpu::Buffer,
    /// The water mirror: its solid terrain pipeline, its camera's globals and their group,
    /// and its targets once drawn.
    solid_mirror: wgpu::RenderPipeline,
    mirror_globals: wgpu::Buffer,
    mirror_group: wgpu::BindGroup,
    mirror: Option<MirrorTarget>,
    /// The size the mirror's targets had no room at (#13624): not tried again there.
    mirror_no_room: Option<[u32; 2]>,
    /// Native mods' world views' targets and pipelines, and the largest side the device gives one.
    world_views: world_views::Kept,
    world_view_side: u32,
    /// A panorama capture in progress (`cube_capture`).
    cube: cube_capture::Job,
    entity_pipeline: wgpu::RenderPipeline,
    static_entity_pipeline: wgpu::RenderPipeline,
    /// The same, blending: for the sections holding sign text.
    static_text_pipeline: wgpu::RenderPipeline,
    static_entity_group: wgpu::BindGroup,
    static_entity_transform: wgpu::Buffer,
    static_entity_camera: Option<DVec3>,
    static_entity_catalog_revision: u64,
    static_entity_frame_stats: StaticCacheFrameStats,
    weather: weather::Weather,
    crumbling_pipeline: wgpu::RenderPipeline,
    shadow_blob_pipeline: wgpu::RenderPipeline,
    translucent_item_pipeline: wgpu::RenderPipeline,
    /// `RenderPipelines.WATER_MASK`: depth writes only, no colour.
    water_mask_pipeline: wgpu::RenderPipeline,
    cloud_pipeline: wgpu::RenderPipeline,
    cloud_mesh: crate::clouds::Mesh,
    cloud_instances: wgpu::Buffer,
    /// The clouds' entity vertices, while a shader pack draws them.
    cloud_vertices: Option<wgpu::Buffer>,
    cloud_rebuild: crate::clouds::Rebuild,
    cloud_uniform: wgpu::Buffer,
    cloud_group: wgpu::BindGroup,
    additive_pipeline: wgpu::RenderPipeline,
    dragon_rays_pipeline: wgpu::RenderPipeline,
    /// `RenderPipelines.ENERGY_SWIRL`: additive, unlit, the sprite repeated within itself.
    energy_swirl_pipeline: wgpu::RenderPipeline,
    lightning_pipeline: wgpu::RenderPipeline,
    lightning: lightning::Renderer,
    see_through_pipeline: wgpu::RenderPipeline,
    /// `see_through_pipeline` over a Java shader pack's picture: the hand's depth hides it.
    see_through_over_pack_pipeline: wgpu::RenderPipeline,
    /// Native mods' world primitives (`Frame::world_primitives`).
    world_primitives: world_primitives::WorldPrimitives,
    /// The mod pipelines shading parts of the first-person hand.
    hand_pipelines: hand_pipelines::HandPipelines,
    /// What draws them over a Java shader pack's picture, made with the first such frame.
    pack_primitives: Option<pack_primitives::PackPrimitives>,
    text_polygon_offset_pipeline: wgpu::RenderPipeline,
    world_text_pipeline: wgpu::RenderPipeline,
    fluid_pipeline: wgpu::RenderPipeline,
    terrain_model_pipelines: [wgpu::RenderPipeline; 4],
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
    custom_sky: custom_sky::CustomSky,
    custom_sky_draws: Vec<crate::custom_sky::Draw>,
    /// The glowing entities' outline (`LevelRenderer.entityOutlineTarget`).
    entity_outline: entity_outline::EntityOutline,
    panorama: panorama::Panorama,
    /// `RenderPipelines.WORLD_BORDER` and its buffers.
    border_pipeline: wgpu::RenderPipeline,
    border_group: wgpu::BindGroup,
    border_uniform: wgpu::Buffer,
    border_vertices: wgpu::Buffer,
    /// Screen effects: a pipeline for each `screen_effects::Blend` and
    /// sampling (index `blend * 4 + sampling`).
    screen_pipelines: [wgpu::RenderPipeline; 12],
    screen_buffer: wgpu::Buffer,
    screen_capacity: u64,
    entity_group: wgpu::BindGroup,
    /// The layout of `entity_group`, for the native shadow pass.
    entity_bindings: wgpu::BindGroupLayout,
    entity_dynamic: entity_batch::EntityDynamicTextures,
    /// Generation-owned prepared model geometry. World block entities instance it
    /// when the draw is not kept, spinning, or claimed by a shader pack.
    prepared_models: Option<PreparedModels>,
    prepared_draws: Vec<PreparedModelDraw>,
    /// The blocks staged for this frame (`stage_block_instances`), and what draws them.
    block_instances: BlockInstances,
    block_draws: std::sync::OnceLock<block_instances::BlockDraws>,
    /// Ordinary-stream cuts for `prepared_draws`, filled once per frame.
    prepared_cuts: Vec<u32>,
    prepared_ranges: Vec<prepared_model::OrderedSpan>,
    prepared_instance_buffer: wgpu::Buffer,
    prepared_instance_capacity: u64,
    /// The entity resources with the hand's projection (`hand_globals`).
    hand_group: wgpu::BindGroup,
    hand_globals: wgpu::Buffer,
    entity_buffer: wgpu::Buffer,
    entity_capacity: u64,
    static_entity_sections: HashMap<[i32; 3], GpuStaticEntitySection>,
    /// What draws `Frame::still_skulls`, made when a frame first has some.
    skull_draws: Option<still_skulls::SkullDraws>,
    static_entity_pool: StaticEntityBufferPool,
    static_entity_indices: wgpu::Buffer,
    static_entity_index_quads: u32,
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
    animations: animate::SpriteAnimator,
    /// Per block-sprite layer: whether any texel (including animated frames) has
    /// alpha > 252 (`> 0.99`, OIT's `OIT_FULLY_OPAQUE_ALPHA` threshold).
    sprite_has_opaque_alpha: Vec<bool>,
    material_animations: material_animate::MaterialAnimations,
    active_animated_layers: Vec<u64>,
    animated_tick: AnimatedTickCache,
    last_hud_animated_tick: Option<u64>,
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
    /// The world border's vertices go up on the next frame that draws it, rebuilt or not.
    border_stale: bool,
    sprite_minimum_size: u32,
    /// Each sprite layer's own side, before the arrays scaled it up (`mipmap::Settings::native_size`).
    sprite_native: Vec<u32>,
    /// The Mipmap Levels option (`set_mipmap_levels`), which sets a shader pack atlas's padding.
    mipmap_option: u32,
    indices: wgpu::Buffer,
    index_quads: u32,
    instances: wgpu::Buffer,
    instance_capacity: u64,
    outline: wgpu::Buffer,
    /// `None` while it has no room at the window's size (`remake_depth`): window frames are
    /// skipped until it does.
    depth: Option<wgpu::TextureView>,
    sections: resident::Resident<SectionGpu>,
    lods: lod::Tiles,
    /// Far tiles' occlusion culling slots (`lod::Tile::cull_slot`): those
    /// free, and the next never used.
    lod_cull_free: Vec<u32>,
    lod_cull_next: u32,
    /// The chunk columns the resident tiles leave out (`Lod::take_cutout`):
    /// their sections are drawn even past the render distance, so terrain
    /// leaving it never opens a hole before the tiles fill it in.
    lod_cutout: crate::fast_hash::FxHashSet<(i32, i32)>,
    /// Removed sections of `lod_cutout` columns, released once tiles cover them.
    lod_retiring: crate::fast_hash::FxHashSet<SectionKey>,
    /// Removed sections fading out over far terrain (`leave_section`).
    lod_leaving: Vec<(SectionKey, std::time::Instant)>,
    /// Finished tile meshes `upload_lods` has yet to upload.
    lod_pending: Option<lod::Pending>,
    /// Tracks dying, stand-in, and unshown far tiles so calm frames
    /// (`upload_lods`) avoid scanning `lods`.
    lod_tracker: lod::LodTracker,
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
    /// Translucent Batching: translucent quads in an arena of their own, where the device
    /// can batch them.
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
    /// Without this downlevel flag wgpu accepts anisotropic samplers but uses 1x.
    pub anisotropic_filtering: bool,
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
    section_uploaded: SectionMap<std::time::Instant>,
    /// When `section_uploaded` last gained a section: once the fade time has passed since,
    /// every section is whole and frames skip the per-section lookups.
    newest_upload: Option<std::time::Instant>,
    /// When a section last began to fade in over far terrain (`SectionGpu::fading`), for the
    /// same shortcut.
    newest_lod_fade: Option<std::time::Instant>,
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
    /// Time the shader pack's passes on the GPU (F3, or a capture made with `--gpu`).
    pass_timing: bool,
    /// Times the parts of passes too (`set_pass_detail`).
    pass_detail: bool,
    /// Least time between timed frames (`set_pass_timing_gap`).
    pass_timing_gap: std::time::Duration,
    /// Whether the timers keep every timed frame for `take_timed_frames`.
    keep_timed_frames: bool,
    /// Times Horizon's own passes on the GPU, as `pass_timing` does (`own_pass_times`).
    own_timing: Option<pack_timing::PassTiming>,
    /// The entity vertices Horizon draws itself while a shader pack draws the others.
    pack_entity_rest: Vec<Vertex>,
    /// Set 1 of the cloud pipeline, for a shader pack's `gbuffers_clouds`.
    cloud_bindings: wgpu::BindGroupLayout,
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
    /// Camera-relative selection outline vertices, retained between frames.
    outline_edges_scratch: Vec<[f32; 6]>,
    /// Selection outline line vertices, retained between frames.
    outline_lines_scratch: Vec<[f32; 8]>,
    /// Debug line vertices, retained between frames.
    debug_lines_scratch: Vec<[f32; 8]>,
    /// Screen effect vertices, retained between frames.
    screen_vertices_scratch: Vec<crate::screen_effects::ScreenVertex>,
    /// LOD leaving chunk columns, retained between frames.
    lod_leaving_scratch: crate::fast_hash::FxHashSet<(i32, i32)>,
    /// Shadow visible boxed sections, retained between frames.
    shadow_boxed_scratch: Vec<resident::Visible>,
    /// Shadow visible seen section keys, retained between frames.
    shadow_seen_scratch: crate::fast_hash::FxHashSet<SectionKey>,
    /// Shadow translucent section draws, retained between frames.
    shadow_translucent_scratch: Vec<(u64, [u32; 5], (u32, Option<u32>))>,
    /// The frame's visible sections with translucent quads (`draw_frame`),
    /// then the ids already listed for flat tile origins.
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
    surface_retry: SurfaceRetry,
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
/// `Options.maxAnisotropyValue` for a `maxAnisotropyBit`: `1 << bit`, at most wgpu's 16.
pub fn sampler_anisotropy(bit: i32) -> u16 {
    1u16 << bit.clamp(0, 4)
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
    pub async fn new<'a>(
        window: impl Into<RendererWindow<'a>>,
        offscreen: bool,
        sprite_pixels: &[u8],
        sprite_size: u32,
        sprite_minimum_size: u32,
        layers: u32,
        sprite_mips: &[crate::mipmap::Settings],
        animations: &[SpriteAnimation],
        hud_atlas: (&[u8], u32, u32),
        glint: (&[u8], u32, u32),
        glint_armor: (&[u8], u32, u32),
        forcefield: (&[u8], u32),
        panorama_faces: Arc<panorama::Faces>,
        prepared: Option<PreparedTextures>,
        previous: Option<&Self>,
        api: GraphicsApi,
        (shader_pack, pack_starts_wide): (bool, bool),
        // The settings and the pack's `request` pick the frame (`output::resolve_frame`),
        // with what this window's display reported to the renderer before (`display`).
        settings: &crate::graphics::Graphics,
        request: output::FrameRequest,
        display: output::DisplayReading,
    ) -> Result<Self> {
        shader_loop_proofs();
        let mut target = window.into();
        let offscreen = offscreen || target.native().is_none();
        let Opened {
            instance,
            surface,
            adapter,
            device,
            queue,
            device_lost,
            configured,
        } = match previous {
            // Reload resources on the same device; replacing live Vulkan
            // devices can invalidate the driver's swapchain state on the same
            // window.
            Some(renderer) => {
                describe_adapter(&renderer.adapter);
                check_layers(&renderer.adapter, layers)?;
                Opened {
                    surface: if let Some(window) = target.native().filter(|_| !offscreen) {
                        let spare = renderer
                            .spare_surface
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .take();
                        Some(match spare {
                            Some(surface) => surface,
                            None => renderer.instance.create_surface(window.clone())?,
                        })
                    } else {
                        None
                    },
                    instance: renderer.instance.clone(),
                    adapter: renderer.adapter.clone(),
                    device: renderer.device.clone(),
                    queue: renderer.queue.clone(),
                    device_lost: renderer.device_lost.clone(),
                    configured: None,
                }
            }
            None => {
                let _step = crate::spans::startup::step("renderer.open_device");
                open_device(
                    &mut target,
                    offscreen,
                    api,
                    request.needs(layers, settings.ray_tracing, settings.terrain_pipeline),
                )
                .await?
            }
        };
        // An error below drops `surface`, on which this device may have work.
        let mut on_error = gpu_wait::FinishOnDrop(surface.is_some().then(|| device.clone()));
        // A device that is already lost, one `previous` handed over included, makes every
        // resource built below invalid, so building them is work nobody can use (#15464).
        // Report the loss, which the game answers with a renderer on a new device.
        if device_lost.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("the graphics device was lost".into());
        }
        // Background sessions should leave Metal's shader compiler at its normal concurrency.
        let _compiling = target
            .native()
            .map(|_| horizon_hdr::CompileOnAllCores::new(&device));
        // The shared atlas is laid out for this device's texture limit from
        // now on, noted before the adapter wait below wakes a load beside
        // this renderer, so that load reads it.
        let limits = device.limits();
        let max_side = limits.max_texture_dimension_2d;
        crate::hud::note_atlas_limit(max_side);
        // The next resource load plans its block textures for this adapter's arrays.
        note_adapter_sprite_arrays(&adapter.limits());
        // Computed once: the sprite arrays, the shaders' constants and the
        // shader pack atlas all cut the sprites by it.
        let (bound_arrays, split) = check_layers(&adapter, layers)?;
        // The shaders built below read the count; a replacement that fails puts the
        // kept renderer's back.
        let mut bound = BoundArrays::set(&BOUND_SPRITE_ARRAYS, bound_arrays);
        let info = adapter.get_info();
        surface_setup::log_sprite_split(&info, split, layers);
        let (window, size) = target.into_parts();
        // No resize event can rescue an invalid windowless extent.
        if window.is_none() && !drawable_size(size.width, size.height, max_side) {
            return Err(format!(
                "invalid windowless target {}x{} (each dimension must be 1..={max_side})",
                size.width, size.height
            )
            .into());
        }
        let configured = match (&surface, configured) {
            (Some(_), Some(configured)) => Some(configured),
            (Some(surface), None) => Some(set_up_surface(
                surface,
                &adapter,
                &device,
                &device_lost,
                surface.get_capabilities(&adapter),
                size,
                previous.map(|renderer| renderer.config.present_mode),
                window.as_deref().is_some_and(window_on_wayland),
                previous.is_none(),
            )?),
            (None, _) => None,
        };
        let downlevel = adapter.get_downlevel_capabilities().flags;
        let (config, present_modes, hdr_output) = if let Some((config, caps)) = configured {
            let hdr_output = hdr::output(&caps);
            if previous.is_none() {
                log::info!(
                    "Horizon renderer: HDR output {}",
                    hdr_output.map_or("not offered by this display", hdr::Output::name)
                );
            }
            (config, caps.present_modes, hdr_output)
        } else {
            let bgra_ok = adapter
                .get_texture_format_features(wgpu::TextureFormat::Bgra8Unorm)
                .allowed_usages
                .contains(wgpu::TextureUsages::RENDER_ATTACHMENT);
            let format = if bgra_ok {
                wgpu::TextureFormat::Bgra8Unorm
            } else {
                wgpu::TextureFormat::Rgba8Unorm
            };
            let view_formats = if downlevel.contains(wgpu::DownlevelFlags::VIEW_FORMATS) {
                vec![format]
            } else {
                Vec::new()
            };
            let config = wgpu::SurfaceConfiguration {
                // Bound by the splitscreen compositor where it draws the frame on a window
                // whose surface takes no copies (`gfx/compositor.rs`).
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC
                    | wgpu::TextureUsages::COPY_DST,
                format,
                width: size.width.clamp(1, max_side),
                height: size.height.clamp(1, max_side),
                present_mode: wgpu::PresentMode::Immediate,
                desired_maximum_frame_latency: 2,
                alpha_mode: wgpu::CompositeAlphaMode::Opaque,
                view_formats,
                color_space: wgpu::SurfaceColorSpace::default(),
            };
            let hdr_output = hdr::offscreen_output();
            // Only where one is named: splitscreen's views draw offscreen too.
            if let Some(output) = hdr_output
                && previous.is_none()
            {
                log::info!(
                    "Horizon renderer: HDR output {} offscreen (HORIZON_HDR_OUTPUT)",
                    output.name()
                );
            }
            (config, Vec::new(), hdr_output)
        };
        let offscreen = surface
            .is_none()
            .then(|| Self::offscreen_target(&device, &config));
        let float_ok = draws_frame(adapter.get_texture_format_features(LINEAR_FRAME));
        if request.linear_pack && !float_ok {
            log::warn!(
                "Horizon renderer: the device can't draw a float frame; the shader API 0.2 pack runs on the 8-bit one"
            );
        }
        let frame_gen_supported = frame_gen::FrameGen::supported(&adapter, &device);
        let coverage_ok = hud_coverage::supported(
            limits.max_color_attachments,
            downlevel,
            adapter.get_texture_format_features(hud_coverage::FORMAT),
        );
        let hdr_driver = surface.is_some().then(|| output::window_driver(&info));
        let output_caps = output::OutputCapabilities {
            hdr: hdr_output,
            float_frame: float_ok,
            hud_layer: coverage_ok,
            held: output::held(settings, hdr_driver.as_deref()),
        };
        output_caps.log_missing_hdr_frame(previous.is_none());
        let frame = output::resolve_frame(settings, request, output_caps, display, config.format);
        let (frame_format, hud_coverage, overlay_format) =
            (frame.format, frame.hud_layer, frame.overlay_format);
        let linear_light = frame.linear_light;
        if previous.is_none() {
            startup_step(format_args!("creating the pipelines"));
        }
        // A renderer on the same device takes the previous one's shader
        // modules, layouts and pipelines where they come out the same.
        let reuse = previous.map_or_else(Default::default, |r| r.reuse.clone());
        let generation = reuse.begin();
        let kept = reuse.on(&device);
        let msaa = msaa::Msaa::new(
            &kept,
            &device,
            &adapter,
            frame_format,
            linear_light,
            settings.msaa4x,
        );
        let parallel = reuse::side_by_side(&device);
        let pipelines_step = crate::spans::startup::step("renderer.pipelines_textures");
        let shown_panorama = previous.map(|renderer| &renderer.panorama);
        let terrain_step = crate::spans::startup::step("renderer.terrain_pipelines");
        let gpu_timer = timing::GpuTimer::new(
            &device,
            &queue,
            downlevel.contains(wgpu::DownlevelFlags::NONBLOCKING_QUERY_RESOLVE),
        );
        let without_emissive =
            info.backend == wgpu::Backend::Gl && !crate::native_emissive::wanted();
        WITHOUT_EMISSIVE.store(without_emissive, std::sync::atomic::Ordering::Relaxed);
        let shader = kept.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Horizon terrain"),
            source: wgpu::ShaderSource::Wgsl(terrain_shader().into()),
        });
        let entry = |binding, visibility, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty,
            count: None,
        };
        let vf = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let sprite_arrays = layers.div_ceil(split).max(1);
        if sprite_arrays > 1 {
            log::info!("Horizon: {layers} block textures in {sprite_arrays} arrays");
        }
        let sprite_constants = [
            ("SPRITE_ARRAYS", f64::from(sprite_arrays)),
            ("SPRITE_SPLIT", f64::from(split)),
        ];
        let terrain_entries = if surface_setup::mesh_shader::on(&device) {
            surface_setup::mesh_shader::terrain_entries()
        } else {
            native_material::terrain_entries()
        };
        let bindings = kept.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Horizon terrain bindings"),
            entries: &terrain_entries,
        });
        let layout = kept.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Horizon terrain layout"),
            bind_group_layouts: &[Some(&bindings)],
            ..Default::default()
        });
        let instance_attributes = wgpu::vertex_attr_array![5=>Float32x4];
        let terrain_buffers = [
            Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<TerrainVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &TERRAIN_ATTRIBUTES,
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: 16,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &instance_attributes,
            }),
        ];
        let alpha_blend = wgpu::BlendState::ALPHA_BLENDING;
        let debug_line_attributes =
            wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x3,2=>Unorm8x4,3=>Float32];
        let debug_line_buffers = [Some(wgpu::VertexBufferLayout {
            array_stride: 32,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &debug_line_attributes,
        })];
        // The solid terrain's fragment constants without HDR output's lighting, for the
        // frames HDR is off (`SolidPipeline`).
        let plain_constants = [
            sprite_constants[0],
            sprite_constants[1],
            ("HDR_LIGHTING", 0.0),
        ];
        // `hud`: the debug crosshair, drawn with the HUD in the overlays' format, with its
        // coverage or without.
        let pipeline_with = |constants: &[(&str, f64)],
                             layout: &wgpu::PipelineLayout,
                             label: &str,
                             vertex: &str,
                             fragment: &str,
                             buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
                             topology: wgpu::PrimitiveTopology,
                             cull: Option<wgpu::Face>,
                             depth_write: bool,
                             depth_test: bool,
                             blend: Option<wgpu::BlendState>,
                             hud: Option<bool>,
                             samples: u32| {
            let mut constants = constants.to_vec();
            // The debug crosshair draws with the HUD, in gamma.
            constants.extend(linear_blend::frame_constants(
                frame_format,
                linear_light && hud.is_none(),
            ));
            let desc = wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vertex),
                    compilation_options: Default::default(),
                    buffers,
                },
                primitive: wgpu::PrimitiveState {
                    topology,
                    cull_mode: cull,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: Some(depth_write),
                    depth_compare: Some(if depth_test {
                        wgpu::CompareFunction::GreaterEqual
                    } else {
                        wgpu::CompareFunction::Always
                    }),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: msaa::state(samples),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fragment),
                    compilation_options: wgpu::PipelineCompilationOptions {
                        constants: &constants,
                        ..Default::default()
                    },
                    targets: &[Some(wgpu::ColorTargetState {
                        format: if hud.is_some() {
                            overlay_format
                        } else {
                            frame_format
                        },
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            };
            if hud == Some(true) {
                hud_coverage::pipeline(
                    &device,
                    &desc,
                    wgpu::ShaderSource::Wgsl(terrain_shader().into()),
                )
                .expect("the debug crosshair's coverage")
            } else {
                kept.create_render_pipeline(&desc)
            }
        };
        let pipeline_in = |layout: &wgpu::PipelineLayout,
                           label: &str,
                           vertex: &str,
                           fragment: &str,
                           buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
                           topology: wgpu::PrimitiveTopology,
                           cull: Option<wgpu::Face>,
                           depth_write: bool,
                           depth_test: bool,
                           blend: Option<wgpu::BlendState>| {
            pipeline_with(
                &sprite_constants,
                layout,
                label,
                vertex,
                fragment,
                buffers,
                topology,
                cull,
                depth_write,
                depth_test,
                blend,
                None,
                1,
            )
        };
        // A solid terrain pipeline (`cull` faces culled, depth written, no blend) without HDR
        // output's lighting, and with it where the display offers HDR output.
        let solid_in = |layout: &wgpu::PipelineLayout,
                        label: &str,
                        vertex: &str,
                        fragment: &str,
                        buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
                        cull: wgpu::Face| {
            let build = |constants: &[(&str, f64)], fragment: &str, samples| {
                pipeline_with(
                    constants,
                    layout,
                    label,
                    vertex,
                    fragment,
                    buffers,
                    wgpu::PrimitiveTopology::TriangleList,
                    Some(cull),
                    true,
                    true,
                    None,
                    None,
                    samples,
                )
            };
            let pair = |fragment, samples| SolidPipeline {
                plain: build(&plain_constants, fragment, samples),
                hdr: hdr_output
                    .is_some()
                    .then(|| build(&sprite_constants, fragment, samples)),
                msaa: None,
            };
            // 4x MSAA draws the solid quads in one pass: the cutout pass's pipelines get none.
            let multisampled =
                msaa.built() && fragment == "fs_solid" && !vertex.ends_with("_cutout");
            SolidPipeline {
                msaa: multisampled.then(|| Box::new(pair("fs_solid_msaa", msaa::SAMPLES))),
                ..pair(fragment, 1)
            }
        };
        let pipeline = |label: &str,
                        vertex: &str,
                        fragment: &str,
                        buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
                        topology: wgpu::PrimitiveTopology,
                        cull: Option<wgpu::Face>,
                        depth_write: bool,
                        depth_test: bool,
                        blend: Option<wgpu::BlendState>| {
            pipeline_in(
                &layout,
                label,
                vertex,
                fragment,
                buffers,
                topology,
                cull,
                depth_write,
                depth_test,
                blend,
            )
        };
        let tri = wgpu::PrimitiveTopology::TriangleList;
        // The water mirror's camera sees the world from the other side of the plane, and a
        // mirrored world view's picture is flipped (`world_views::Flipped`): each turns the
        // winding round, so their terrain culls the front.
        let front = |label, fragment, blend| {
            pipeline(
                label,
                "vs_terrain",
                fragment,
                &terrain_buffers,
                tri,
                Some(wgpu::Face::Front),
                true,
                true,
                blend,
            )
        };
        let alpha = Some(alpha_blend);
        // Depth-equal (`z == 0.0` in reversed-Z) sky pipelines for drawing after
        // solid terrain: only pixels left untouched at the cleared far plane run
        // the sky fragment shaders.
        let sky_depth_equal = |label: &str,
                               vertex: &str,
                               fragment: &str,
                               buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
                               blend: Option<wgpu::BlendState>| {
            let mut constants = sprite_constants.to_vec();
            constants.extend(linear_blend::frame_constants(frame_format, linear_light));
            kept.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vertex),
                    compilation_options: Default::default(),
                    buffers,
                },
                primitive: wgpu::PrimitiveState {
                    topology: tri,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Equal),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fragment),
                    compilation_options: wgpu::PipelineCompilationOptions {
                        constants: &constants,
                        ..Default::default()
                    },
                    targets: &[Some(wgpu::ColorTargetState {
                        format: frame_format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let sunrise_attributes = wgpu::vertex_attr_array![0=>Float32x4, 1=>Float32];
        let sunrise_buffers = [Some(wgpu::VertexBufferLayout {
            array_stride: 20,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &sunrise_attributes,
        })];
        let sunrise_blend = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::SrcAlpha,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            // The sky's HDR alpha is the destination's; the fan only tints it.
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        };
        // The debug crosshair with the HUD: with its coverage on the layered frame, and in the
        // overlays' format where that isn't the frame's.
        let crosshair = |coverage| {
            pipeline_with(
                &sprite_constants,
                &layout,
                "3d crosshair",
                "vs_debug_line",
                "fs_debug_line",
                &debug_line_buffers,
                wgpu::PrimitiveTopology::TriangleStrip,
                None,
                false,
                false,
                Some(alpha_blend),
                Some(coverage),
                1,
            )
        };
        // Flat draws bring per-section pipelines of their own (below): these are for
        // the backends without them, or when the flat ones can't be made.
        let buffered_solids = || {
            together! { parallel;
            let solid = solid_in(
                &layout,
                "Terrain solid",
                "vs_terrain",
                "fs_solid",
                &terrain_buffers,
                wgpu::Face::Back,
            );
            // `solid` in two passes (terrain.wgsl's `opaque_quad`, `mesher::Part`), for the
            // world pass without a shader pack: no cutout first, through a shader that never
            // discards, then the rest.
            let solid_opaque = solid_in(
                &layout,
                "Terrain solid opaque",
                "vs_terrain_opaque",
                "fs_opaque",
                &terrain_buffers,
                wgpu::Face::Back,
            );
            let solid_cutout = solid_in(
                &layout,
                "Terrain solid cutout",
                "vs_terrain_cutout",
                "fs_solid",
                &terrain_buffers,
                wgpu::Face::Back,
            );
            let solid_mirror = front("Terrain solid (mirrored)", "fs_solid_mirror", None);
            let flipped = solid_in(
                &layout,
                "Terrain solid (flipped)",
                "vs_terrain",
                "fs_solid",
                &terrain_buffers,
                wgpu::Face::Front,
            );
            }
            (solid, solid_opaque, solid_cutout, solid_mirror, flipped)
        };
        let flat_wanted = flat::wanted(&adapter, &device);
        let compute = animate::SpriteAnimator::compute(&adapter, &device);
        together! { parallel;
        let fluid_pipeline = fluid::pipeline(
            &device,
            Some(&layout),
            &shader,
            (frame_format, linear_light),
            &sprite_constants,
        );
        let terrain_model_pipelines = terrain_model::pipelines(
            &device,
            Some(&layout),
            &shader,
            (frame_format, linear_light),
            &sprite_constants,
        );
        let buffered = (!flat_wanted).then(buffered_solids);
        let translucent_flipped = front("Terrain translucent (flipped)", "fs_translucent", alpha);
        let translucent = pipeline(
            "Terrain translucent",
            "vs_terrain",
            "fs_translucent",
            &terrain_buffers,
            tri,
            Some(wgpu::Face::Back),
            true,
            true,
            Some(alpha_blend),
        );
        // Only the water mirror draws it: the colour over the clear's, the clear's alpha kept
        // (`native_post::MIRROR_SKY_BLEND`).
        let sky = pipeline(
            "Sky",
            "vs_sky",
            "fs_sky",
            &[],
            tri,
            None,
            false,
            false,
            Some(native_post::MIRROR_SKY_BLEND),
        );
        let sky_base = pipeline(
            "Sky base",
            "vs_sky",
            "fs_sky_base",
            &[],
            tri,
            None,
            false,
            false,
            None,
        );
        let sky_base_after_solid =
            sky_depth_equal("Sky base (after solid)", "vs_sky", "fs_sky_base", &[], None);
        let sunrise_pipeline = pipeline(
            "Sunrise fan",
            "vs_sunrise",
            "fs_sunrise",
            &sunrise_buffers,
            tri,
            None,
            false,
            false,
            Some(sunrise_blend),
        );
        let sunrise_after_solid = sky_depth_equal(
            "Sunrise fan (after solid)",
            "vs_sunrise_depth",
            "fs_sunrise",
            &sunrise_buffers,
            Some(sunrise_blend),
        );
        let dark_disc = pipeline(
            "Dark disc",
            "vs_sky",
            "fs_dark_disc",
            &[],
            tri,
            None,
            false,
            false,
            Some(alpha_blend),
        );
        let dark_disc_after_solid = sky_depth_equal(
            "Dark disc (after solid)",
            "vs_sky",
            "fs_dark_disc",
            &[],
            Some(alpha_blend),
        );
        let depth_reset = kept.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Hand depth reset"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_sky"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_depth_reset"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &sprite_constants,
                    ..Default::default()
                },
                targets: &[Some(wgpu::ColorTargetState {
                    format: frame_format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::empty(),
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let lines = pipeline(
            "Block outline",
            "vs_line",
            "fs_line",
            &debug_line_buffers,
            wgpu::PrimitiveTopology::TriangleStrip,
            None,
            true,
            true,
            Some(alpha_blend),
        );
        // RenderTypes.secondaryBlockOutline: the black stroke under a high contrast outline.
        let lines_secondary = pipeline(
            "Block outline secondary",
            "vs_line",
            "fs_line",
            &debug_line_buffers,
            wgpu::PrimitiveTopology::TriangleStrip,
            None,
            false,
            true,
            Some(alpha_blend),
        );
        // RenderPipelines.LINES: DepthStencilState.DEFAULT, so an opaque hitbox or
        // chunk border keeps the water and clouds drawn after it behind it.
        let debug_lines_opaque = pipeline(
            "Debug lines opaque",
            "vs_debug_line",
            "fs_debug_line",
            &debug_line_buffers,
            wgpu::PrimitiveTopology::TriangleStrip,
            None,
            true,
            true,
            Some(alpha_blend),
        );
        let debug_lines = pipeline(
            "Debug lines",
            "vs_debug_line",
            "fs_debug_line",
            &debug_line_buffers,
            wgpu::PrimitiveTopology::TriangleStrip,
            None,
            false,
            true,
            Some(alpha_blend),
        );
        let debug_lines_on_top = pipeline(
            "Debug lines on top",
            "vs_debug_line",
            "fs_debug_line",
            &debug_line_buffers,
            wgpu::PrimitiveTopology::TriangleStrip,
            None,
            false,
            false,
            Some(alpha_blend),
        );
        let debug_crosshair = hud_coverage.then(|| crosshair(true));
        let overlay_crosshair =
            (overlay_format != frame_format || linear_light).then(|| crosshair(false));
        let emission_stats = hdr_stats::EmissionStats::new(&device, split, sprite_arrays);
        let entity_skin = entity_skin::EntitySkin::new(&device, compute);
        let particle_expand = particle_expand::ParticleExpand::new(&device, compute);
        let world_post = world_post::Post::new(&device, frame_format);
        let stars = stars::Stars::new(&device, (frame_format, linear_light));
        let custom_sky = custom_sky::CustomSky::new(&device, (frame_format, linear_light));
        let panorama = panorama::Panorama::new(
            &device,
            frame_format,
            panorama_faces.clone(),
            shown_panorama,
        );
        let world_primitives =
            world_primitives::WorldPrimitives::new(&device, (frame_format, linear_light));
        }
        drop(terrain_step);
        let make_globals = |label| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: std::mem::size_of::<Globals>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let globals = make_globals("Horizon globals");
        let hand_globals = make_globals("First-person hand globals");
        let celestial_after_solid_globals = make_globals("Sky celestial globals");
        let crosshair_globals = make_globals("Debug crosshair globals");
        let mirror_globals = make_globals("Water mirror globals");
        let mut prepared = match prepared {
            Some(prepared) => prepared.resplit(layers, split),
            None => PreparedTextures::with_split(
                sprite_pixels,
                sprite_size,
                layers,
                sprite_mips,
                forcefield,
                split,
            ),
        };
        let gl = info.backend == wgpu::Backend::Gl;
        let SpriteTextures {
            sprites: sprite_textures,
            levels: mip_levels,
            pbr: pbr_maps,
        } = prepared.sprite_textures(&device, &queue, gl, sprite_size, layers);
        let mut sprite_has_opaque_alpha = prepared.sprite_has_opaque_alpha;
        for anim in animations {
            if let Some(slot) = sprite_has_opaque_alpha.get_mut(anim.layer as usize)
                && !*slot
                && anim.has_opaque_alpha()
            {
                *slot = true;
            }
        }
        let material_animations = material_animate::MaterialAnimations::new(animations);
        let animations = animate::SpriteAnimator::new(
            &device,
            animations,
            sprite_size,
            sprite_mips,
            &sprite_textures,
            split,
            compute,
        );
        // Animated layers upload their own mip chains (whose alpha can
        // exceed the raw frames' above); fold in what those chains hold.
        for (layer, slot) in sprite_has_opaque_alpha.iter_mut().enumerate() {
            if !*slot && animations.layer_has_opaque_alpha(layer as u32) {
                *slot = true;
            }
        }
        let active_layer_words = animations.active_layer_words();
        let sprite_unused = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("Block sprites (unused)"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: array_layers(1, gl),
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                ..Default::default()
            });
        let sprite_views = sprite_views(&sprite_textures, &sprite_unused, None, bound_arrays);
        let sprite_sampler = device.create_sampler(&sprite_sampler_descriptor(1));
        let sprite_nearest = device.create_sampler(&SPRITE_NEAREST);
        let lightmap = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Lightmap"),
            size: wgpu::Extent3d {
                width: 16,
                height: 16,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                // A pack's core/lightmap draws the texture in place (`Lightmap.render`).
                | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let lightmap_view = lightmap.create_view(&Default::default());
        let lightmap_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("Lightmap"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let group = terrain_group(
            &device,
            "Horizon terrain resources",
            &bindings,
            &globals,
            &sprite_views,
            &sprite_sampler,
            &lightmap_view,
            &lightmap_sampler,
            &emission_stats.view,
        );
        let fluid_sampler = device.create_sampler(&fluid::SAMPLER);
        let fluid_group = terrain_group(
            &device,
            "Still fluid resources",
            &bindings,
            &globals,
            &sprite_views,
            &fluid_sampler,
            &lightmap_view,
            &lightmap_sampler,
            &emission_stats.view,
        );
        let terrain_model_sampler = device.create_sampler(&terrain_model::MOVING_BLOCK_SAMPLER);
        let terrain_model_group = terrain_group(
            &device,
            "Native terrain model resources",
            &bindings,
            &globals,
            &sprite_views,
            &terrain_model_sampler,
            &lightmap_view,
            &lightmap_sampler,
            &emission_stats.view,
        );
        let crosshair_group = terrain_group(
            &device,
            "Debug crosshair resources",
            &bindings,
            &crosshair_globals,
            &sprite_views,
            &sprite_sampler,
            &lightmap_view,
            &lightmap_sampler,
            &emission_stats.view,
        );
        let mirror_group = terrain_group(
            &device,
            "Water mirror resources",
            &bindings,
            &mirror_globals,
            &sprite_views,
            &sprite_sampler,
            &lightmap_view,
            &lightmap_sampler,
            &emission_stats.view,
        );
        let index_quads = 1 << 16;
        let indices = Self::quad_indices(&device, index_quads)
            .ok_or("the graphics device did not take the terrain's index buffer")?;
        let instance_capacity = 4096;
        let instances = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Section origins"),
            size: instance_capacity * 16,
            usage: wgpu::BufferUsages::VERTEX
                | wgpu::BufferUsages::COPY_DST
                | wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let prepared_instance_capacity = 64;
        let vertex_buffer = |label, size| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let prepared_instance_buffer = vertex_buffer(
            "Prepared model instances",
            prepared_instance_capacity * std::mem::size_of::<PreparedModelInstance>() as u64,
        );
        let outline = vertex_buffer("Outline", 32 * 2 * MAX_OUTLINE_EDGES);
        let debug_line_buffer = vertex_buffer("Debug lines", 32 * 4096);
        let (atlas_pixels, atlas_width, atlas_height) = hud_atlas;
        if atlas_width.max(atlas_height) > max_side {
            return Err(format!(
                "the shared atlas is {atlas_width}x{atlas_height}; this GPU allows {max_side}x{max_side}"
            )
            .into());
        }
        let mut atlas_usage = wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            // COPY_SRC: a shader pack's weather copies the rain and snow sprites out.
            | wgpu::TextureUsages::COPY_SRC;
        if animate::SpriteAnimator::compute(&adapter, &device) {
            // STORAGE_BINDING: animated HUD/item/entity sprites update on the GPU (hud/animate.wgsl).
            atlas_usage |= wgpu::TextureUsages::STORAGE_BINDING;
        }
        let atlas = prepared.atlas.unwrap_or_else(|| {
            upload::create_texture_with_data(
                &device,
                &queue,
                &wgpu::TextureDescriptor {
                    label: Some("Shared atlas"),
                    size: wgpu::Extent3d {
                        width: atlas_width,
                        height: atlas_height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: atlas_usage,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                },
                atlas_pixels,
            )
        });
        let atlas_view = atlas.create_view(&Default::default());
        // vanilla's `GlintSampler`: enchanted_glint_item as its own texture,
        // repeated per pixel (`clamp: false`), linear without mipmaps
        // (`blur: true`).
        let (glint_pixels, glint_width, glint_height) =
            if texture_within_limit("Enchanted glint", glint.1, glint.2, max_side) {
                glint
            } else {
                (FALLBACK_TEXEL, 1, 1)
            };
        let glint_texture = device.create_texture_with_data(
            &queue,
            &wgpu::TextureDescriptor {
                label: Some("Enchanted glint"),
                size: wgpu::Extent3d {
                    width: glint_width,
                    height: glint_height,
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
            glint_pixels,
        );
        let glint_view = glint_texture.create_view(&Default::default());
        let glint_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("Glint"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        // ARMOR_ENTITY_GLINT_TEXTURING's sampler is vanilla's GlintSampler: the
        // same repeat and linear filtering as the item glint.
        let (glint_armor_pixels, glint_armor_width, glint_armor_height) = if texture_within_limit(
            "Enchanted armor glint",
            glint_armor.1,
            glint_armor.2,
            max_side,
        ) {
            glint_armor
        } else {
            (FALLBACK_TEXEL, 1, 1)
        };
        let glint_armor_texture = device.create_texture_with_data(
            &queue,
            &wgpu::TextureDescriptor {
                label: Some("Enchanted armor glint"),
                size: wgpu::Extent3d {
                    width: glint_armor_width,
                    height: glint_armor_height,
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
            glint_armor_pixels,
        );
        let glint_armor_view = glint_armor_texture.create_view(&Default::default());
        let entity_step = crate::spans::startup::step("renderer.entity_pipelines");
        let entity_shader = kept.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Horizon entities"),
            source: wgpu::ShaderSource::Wgsl(entity_shader().into()),
        });
        let static_entity_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Horizon static block entities"),
            source: wgpu::ShaderSource::Wgsl(static_entity_shader().into()),
        });
        let entity_bindings = kept.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Entity bindings"),
            entries: &entity_binding_entries(),
        });
        let static_entity_bindings =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("Static block-entity transform"),
                entries: &[entry(
                    0,
                    wgpu::ShaderStages::VERTEX,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                )],
            });
        let atlas_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("Atlas"),
            ..Default::default()
        });
        let entity_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Entity resources"),
            layout: &entity_bindings,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: globals.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&atlas_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&atlas_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&lightmap_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(&lightmap_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&glint_view),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::Sampler(&glint_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::TextureView(&glint_armor_view),
                },
            ],
        });
        let static_entity_transform =
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Static block-entity camera position"),
                contents: bytemuck::bytes_of(&StaticEntityUniform {
                    camera_block: [0; 4],
                    camera_fraction: [0.0; 4],
                }),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            });
        let static_entity_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Static block-entity transform"),
            layout: &static_entity_bindings,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: static_entity_transform.as_entire_binding(),
            }],
        });
        let hand_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("First-person hand resources"),
            layout: &entity_bindings,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: hand_globals.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&atlas_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&atlas_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&lightmap_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(&lightmap_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&glint_view),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::Sampler(&glint_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::TextureView(&glint_armor_view),
                },
            ],
        });
        let celestial_after_solid_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Sky celestial resources"),
            layout: &entity_bindings,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: celestial_after_solid_globals.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&atlas_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&atlas_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&lightmap_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(&lightmap_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&glint_view),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::Sampler(&glint_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::TextureView(&glint_armor_view),
                },
            ],
        });
        let entity_layout = kept.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Entity layout"),
            bind_group_layouts: &[Some(&entity_bindings)],
            ..Default::default()
        });
        let static_entity_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Static block-entity layout"),
            bind_group_layouts: &[Some(&entity_bindings), Some(&static_entity_bindings)],
            ..Default::default()
        });
        let cloud_bindings = kept.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Cloud bindings"),
            entries: &[entry(
                0,
                wgpu::ShaderStages::VERTEX,
                wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
            )],
        });
        let cloud_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Cloud transforms and colors"),
            size: std::mem::size_of::<crate::clouds::Uniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let cloud_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Cloud resources"),
            layout: &cloud_bindings,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: cloud_uniform.as_entire_binding(),
            }],
        });
        let cloud_layout = kept.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Cloud layout"),
            bind_group_layouts: &[Some(&entity_bindings), Some(&cloud_bindings)],
            ..Default::default()
        });
        let cloud_instances = vertex_buffer("Cloud quads", 4);
        let entity_vertex = [Some(wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Vertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &ENTITY_ATTRIBUTES,
        })];
        let static_entity_origin_attributes = wgpu::vertex_attr_array![7=>Sint32x3];
        let static_entity_vertex = [
            Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &ENTITY_ATTRIBUTES,
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<[i32; 3]>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &static_entity_origin_attributes,
            }),
        ];
        let entity_pipeline_with = entity_pipeline_factory(
            &kept,
            &entity_layout,
            &cloud_layout,
            &entity_shader,
            &entity_vertex,
            frame_format,
            linear_light,
        );
        let entity_pipeline = |label, cull_mode, depth_write, compare, bias, blend, clouds| {
            entity_pipeline_with(EntityPipelineOptions {
                label,
                cull_mode,
                depth_write,
                compare,
                bias,
                blend,
                clouds,
                vertex: "vs_entity",
                fragment: "fs_entity",
                write_mask: wgpu::ColorWrites::ALL,
            })
        };
        // RenderPipelines.ENTITY_SOLID: a surface of an entity that is coplanar with
        // terrain wins the tie in vanilla (the boat's floor over the trapdoor on the
        // ground it is stopped by, #5950). Terrain and entities are separate draw
        // paths here, so their fp32 depths of the same plane differ by a few dozen
        // ulps and the tie came out either way, as a jagged strip of the trapdoor
        // through the hull's floor. The same constant as the shadows' covers that
        // spread; a model's feet sit 0.001 above the ground, far beyond it.
        let entity_bias = ENTITY_BIAS;
        // RenderPipelines.ENERGY_SWIRL: BlendFunction.ADDITIVE (one, one), no culling; no depth
        // writes either: vanilla sorts the quads far to near, so every face passes the test.
        let one_one = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let static_entities = |blend, fragment| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("Static block entities"),
                layout: Some(&static_entity_layout),
                vertex: wgpu::VertexState {
                    module: &static_entity_shader,
                    entry_point: Some("vs_static_entity"),
                    compilation_options: Default::default(),
                    buffers: &static_entity_vertex,
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &static_entity_shader,
                    entry_point: Some(fragment),
                    compilation_options: wgpu::PipelineCompilationOptions {
                        constants: &linear_blend::frame_constants(frame_format, linear_light),
                        ..Default::default()
                    },
                    targets: &[Some(wgpu::ColorTargetState {
                        format: frame_format,
                        // fs_entity's discard handles binary cutout alpha. Any
                        // sprite with fractional alpha stays on the blended
                        // dynamic entity path; a section with sign text blends,
                        // as a pack's font may have partly clear pixels.
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        // Attribute 7: 6 is the entity vertex buffer's glint UV.
        let lightning_attributes = wgpu::vertex_attr_array![7=>Float32x3];
        let lightning_vertex = [
            entity_vertex[0].clone(),
            Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<[f32; 3]>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &lightning_attributes,
            }),
        ];
        // BlendFunction.LIGHTNING: src alpha, one; no depth writes.
        let additive_descriptor = wgpu::RenderPipelineDescriptor {
            label: Some("Additive entities"),
            layout: Some(&entity_layout),
            vertex: wgpu::VertexState {
                module: &entity_shader,
                entry_point: Some("vs_entity"),
                compilation_options: Default::default(),
                buffers: &entity_vertex,
            },
            primitive: wgpu::PrimitiveState {
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                stencil: Default::default(),
                // The entities' bias: the dragon's eyes lie on its head, which `entity_bias`
                // lifts, and lost every tie to it.
                bias: entity_bias,
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &entity_shader,
                entry_point: Some("fs_celestial"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &linear_blend::frame_constants(frame_format, linear_light),
                    ..Default::default()
                },
                targets: &[Some(wgpu::ColorTargetState {
                    format: frame_format,
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::SrcAlpha,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::SrcAlpha,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add,
                        },
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        };
        let previous_clouds = previous.map(|renderer| &renderer.cloud_rebuild);
        together! { parallel;
        let cloud_rebuild = if crate::clouds::gpu::wanted(&info) {
            crate::clouds::Rebuild::new(&adapter, &device, previous_clouds)
        } else {
            crate::clouds::Rebuild::default()
        };
        let hud = HudRenderer::new(
            &device,
            overlay_format,
            &atlas_view,
            &glint_view,
            &glint_armor_view,
            &glint_sampler,
            hud_coverage,
        )
        .map_err(|error| error.to_string());
        let weather = weather::Weather::new(
            &device,
            (frame_format, linear_light),
            &entity_bindings,
            &entity_shader,
        );
        // RenderPipelines.WATER_MASK: the boat's water patch writes depth only.
        let water_mask_pipeline = entity_pipeline_with(EntityPipelineOptions {
            label: "Water mask",
            cull_mode: None,
            depth_write: true,
            compare: wgpu::CompareFunction::GreaterEqual,
            bias: Default::default(),
            blend: alpha_blend,
            clouds: false,
            vertex: "vs_entity",
            fragment: "fs_water_mask",
            write_mask: wgpu::ColorWrites::empty(),
        });
        let crumbling_pipeline = entity_pipeline(
            "Breaking cracks",
            Some(wgpu::Face::Back),
            false,
            wgpu::CompareFunction::GreaterEqual,
            wgpu::DepthBiasState {
                constant: 10,
                slope_scale: 1.0,
                clamp: 0.0,
            },
            CRUMBLING_BLEND,
            false,
        );
        // RenderPipelines.ENTITY_SHADOW: translucent, back-face culled, depth
        // test without writes. The quads lie exactly on the block tops like
        // vanilla's, facing +Y so looking up from below culls them, but
        // terrain and shadows are separate draw paths, so their fp32 depth
        // interpolations disagree by a few dozen ulps of the fragment depth
        // and the shadow's rim z-fights with the block top (speckle that
        // re-rolls as the camera drifts a subpixel). A constant bias of 128
        // ulps covers that spread at any resolution while staying far below
        // the 0.001 a model's feet sit higher, so shadows never bleed onto
        // the feet.
        let shadow_blob_pipeline = entity_pipeline_with(EntityPipelineOptions {
            label: "Entity shadows",
            cull_mode: Some(wgpu::Face::Back),
            depth_write: false,
            compare: wgpu::CompareFunction::GreaterEqual,
            bias: wgpu::DepthBiasState {
                constant: 128,
                slope_scale: 0.015,
                clamp: 0.0,
            },
            blend: alpha_blend,
            clouds: false,
            vertex: "vs_entity",
            fragment: "fs_entity_shadow",
            write_mask: wgpu::ColorWrites::ALL,
        });
        // RenderPipelines.ITEM_TRANSLUCENT: blended, depth tested and, like
        // every vanilla pipeline that does not turn it off, depth writing.
        // `LevelRenderer.executeClassicTransparency` draws the translucent
        // features before the translucent terrain, so without the writes
        // ice or water behind a dropped slime block or glass item would blend
        // over it and the item would all but vanish (#7031, #7033).
        let translucent_item_pipeline = entity_pipeline(
            "Translucent items",
            None,
            true,
            wgpu::CompareFunction::GreaterEqual,
            Default::default(),
            alpha_blend,
            false,
        );
        let cloud_pipeline = entity_pipeline(
            "Clouds",
            Some(wgpu::Face::Back),
            true,
            wgpu::CompareFunction::GreaterEqual,
            Default::default(),
            alpha_blend,
            true,
        );
        // RenderPipelines.TEXT_SEE_THROUGH: translucent, no depth test or
        // writes, culled like every world text pipeline (TEXT_SNIPPET keeps
        // RenderPipeline.Builder's default): a name tag or text display hides
        // its back.
        let see_through_pipeline = entity_pipeline_with(EntityPipelineOptions {
            label: "See-through text",
            cull_mode: Some(wgpu::Face::Back),
            depth_write: false,
            compare: wgpu::CompareFunction::Always,
            bias: Default::default(),
            blend: alpha_blend,
            clouds: false,
            vertex: "vs_entity",
            fragment: "fs_entity_unmarked",
            write_mask: wgpu::ColorWrites::ALL,
        });
        // The same over a Java shader pack's picture, which may already hold the hand: drawn at
        // one depth (`pack_primitives::SEE_THROUGH_DEPTH`) that only the hand is in front of.
        let see_through_over_pack_pipeline = entity_pipeline_with(EntityPipelineOptions {
            label: "See-through text over the shader pack",
            cull_mode: Some(wgpu::Face::Back),
            depth_write: false,
            compare: wgpu::CompareFunction::GreaterEqual,
            bias: Default::default(),
            blend: alpha_blend,
            clouds: false,
            vertex: "vs_entity",
            fragment: "fs_entity_unmarked",
            write_mask: wgpu::ColorWrites::ALL,
        });
        // RenderPipelines.TEXT_POLYGON_OFFSET: a text display's text and
        // background win against the surface they lie on (bias 1, 10), from
        // the front only.
        let text_polygon_offset_pipeline = entity_pipeline_with(EntityPipelineOptions {
            label: "Polygon offset text",
            cull_mode: Some(wgpu::Face::Back),
            depth_write: true,
            compare: wgpu::CompareFunction::GreaterEqual,
            bias: wgpu::DepthBiasState {
                constant: 10,
                slope_scale: 1.0,
                clamp: 0.0,
            },
            blend: alpha_blend,
            clouds: false,
            vertex: "vs_entity",
            fragment: "fs_world_text",
            write_mask: wgpu::ColorWrites::ALL,
        });
        let world_text_pipeline = world_text::pipeline(
            &device,
            Some(&entity_layout),
            &entity_shader,
            (frame_format, linear_light),
        );
        let entity_pipeline = entity_pipeline(
            "Entities",
            None,
            true,
            wgpu::CompareFunction::GreaterEqual,
            entity_bias,
            alpha_blend,
            false,
        );
        // The hand as `entity_pipeline` draws it, in the overlays' format.
        let overlay_hand = (overlay_format != frame_format || linear_light).then(|| {
            entity_pipeline_factory(
                &kept,
                &entity_layout,
                &cloud_layout,
                &entity_shader,
                &entity_vertex,
                overlay_format,
                false,
            )(EntityPipelineOptions {
                label: "First-person hand",
                cull_mode: None,
                depth_write: true,
                compare: wgpu::CompareFunction::GreaterEqual,
                bias: entity_bias,
                blend: alpha_blend,
                clouds: false,
                vertex: "vs_entity",
                fragment: "fs_entity",
                write_mask: wgpu::ColorWrites::ALL,
            })
        });
        let static_entity_pipeline = static_entities(None, "fs_entity_unmarked");
        let static_text_pipeline = static_entities(Some(alpha_blend), "fs_entity");
        let energy_swirl_pipeline = entity_pipeline_with(EntityPipelineOptions {
            label: "Energy swirls",
            cull_mode: None,
            depth_write: false,
            compare: wgpu::CompareFunction::GreaterEqual,
            bias: Default::default(),
            blend: wgpu::BlendState {
                color: one_one,
                alpha: one_one,
            },
            clouds: false,
            vertex: "vs_entity",
            fragment: "fs_energy_swirl",
            write_mask: wgpu::ColorWrites::ALL,
        });
        let additive_pipeline = kept.create_render_pipeline(&additive_descriptor);
        // `RenderPipelines.DRAGON_RAYS` uses DepthStencilState.DEFAULT:
        // unlike eyes, a ray hides the faces and rays behind it.
        let dragon_rays_pipeline = kept.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Dragon death rays"),
            primitive: wgpu::PrimitiveState {
                cull_mode: Some(wgpu::Face::Back),
                ..additive_descriptor.primitive
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                depth_write_enabled: Some(true),
                ..additive_descriptor.depth_stencil.clone().unwrap()
            }),
            ..additive_descriptor.clone()
        });
        let lightning_pipeline = kept.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Lightning"),
            vertex: wgpu::VertexState {
                entry_point: Some("vs_lightning"),
                buffers: &lightning_vertex,
                ..additive_descriptor.vertex.clone()
            },
            ..additive_descriptor.clone()
        });
        let celestial = celestial::Celestial::new(
            &kept,
            &entity_layout,
            &entity_shader,
            &entity_vertex,
            (frame_format, linear_light),
            wgpu::CompareFunction::Always,
        );
        let celestial_after_solid = celestial::Celestial::new(
            &kept,
            &entity_layout,
            &entity_shader,
            &entity_vertex,
            (frame_format, linear_light),
            wgpu::CompareFunction::Equal,
        );
        let entity_outline = entity_outline::EntityOutline::new(
            &device,
            (&entity_shader, &entity_layout, &entity_vertex),
            overlay_format,
        );
        }
        let mut hud = hud?;
        hud.atlas_texture = Some(atlas.clone());
        let mod_celestial =
            mod_celestial::Layer::listened(&entity_layout, (frame_format, linear_light));
        drop(entity_step);
        // WorldBorderRenderer: misc/forcefield.png as a MipmappedTexture
        // (repeat, linear minification with mipmaps, nearest magnification).
        let (forcefield_mips, forcefield_levels) = prepared.forcefield;
        let (forcefield_size, forcefield_levels, forcefield_data): (u32, u32, &[u8]) =
            if texture_within_limit("Forcefield", forcefield.1, forcefield.1, max_side) {
                (forcefield.1, forcefield_levels, &forcefield_mips)
            } else {
                (1, 1, FALLBACK_TEXEL)
            };
        let forcefield_texture = device.create_texture_with_data(
            &queue,
            &wgpu::TextureDescriptor {
                label: Some("Forcefield"),
                size: wgpu::Extent3d {
                    width: forcefield_size,
                    height: forcefield_size,
                    depth_or_array_layers: 1,
                },
                mip_level_count: forcefield_levels,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            forcefield_data,
        );
        let forcefield_view = forcefield_texture.create_view(&Default::default());
        let forcefield_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("Forcefield"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            min_filter: wgpu::FilterMode::Linear,
            mag_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let border_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("World border"),
            size: std::mem::size_of::<BorderUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let border_vertices = vertex_buffer(
            "World border vertices",
            16 * std::mem::size_of::<crate::border_render::BorderVertex>() as u64,
        );
        let border_bindings = kept.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("World border bindings"),
            entries: &[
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
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
            ],
        });
        let border_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("World border resources"),
            layout: &border_bindings,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: globals.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&forcefield_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&forcefield_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: border_uniform.as_entire_binding(),
                },
            ],
        });
        let border_layout = kept.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("World border layout"),
            bind_group_layouts: &[Some(&border_bindings)],
            ..Default::default()
        });
        let border_shader = kept.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Horizon world border"),
            source: wgpu::ShaderSource::Wgsl(border_shader().into()),
        });
        let border_attributes = wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x2];
        let screen_shader = kept.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Horizon screen effects"),
            source: wgpu::ShaderSource::Wgsl(include_str!("screen.wgsl").into()),
        });
        let screen_attributes =
            wgpu::vertex_attr_array![0=>Float32x4,1=>Float32x2,2=>Float32x4,3=>Float32x4];
        let screen_vertex = [Some(wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<crate::screen_effects::ScreenVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &screen_attributes,
        })];
        let screen_capacity = 64;
        let screen_buffer = vertex_buffer(
            "Screen effect vertices",
            screen_capacity * std::mem::size_of::<crate::screen_effects::ScreenVertex>() as u64,
        );
        let celestial_buffer = vertex_buffer(
            "Celestial vertices",
            2048 * 4 * std::mem::size_of::<Vertex>() as u64,
        );
        let sunrise_buffer = vertex_buffer(
            "Sunrise fan vertices",
            (sunrise_fan::VERTICES * 5 * std::mem::size_of::<f32>()) as u64,
        );
        let entity_capacity = 1 << 14;
        let entity_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Entity vertices"),
            size: entity_capacity * std::mem::size_of::<Vertex>() as u64,
            usage: entity_skin::EntitySkin::usage(
                entity_skin.is_some() || particle_expand.is_some(),
            ),
            mapped_at_creation: false,
        });
        let static_entity_index_quads = 1 << 14;
        let static_entity_indices = Self::quad_indices(&device, static_entity_index_quads)
            .ok_or("the graphics device did not take the block entities' index buffer")?;
        let indirect_execution = downlevel.contains(wgpu::DownlevelFlags::INDIRECT_EXECUTION);
        // Where solid terrain draws in two passes (`splits_solid`), meshes put all
        // their opaque quads first, so each pass draws its part in a run or two.
        crate::mesher::group_parts(splits_solid(&info));
        // Section draws can read the same page even without flat-list compute support.
        let mut arena = arena::Arena::new(
            &device,
            std::mem::size_of::<TerrainVertex>() as u64,
            1 << 20,
            flat_wanted || TerrainInput::can_pull(&adapter, &device),
        );
        if info.device_type == wgpu::DeviceType::IntegratedGpu
            || info.device_type == wgpu::DeviceType::Cpu
            || info.backend == wgpu::Backend::Gl
        {
            arena.set_compact_min_free(arena::COMPACT_MIN_FREE_LOW_VRAM);
        }
        // Sections as one index list per frame where multi-draw is emulated.
        // HORIZON_GPU_CULL=0 turns occlusion culling off, `all` culls every
        // frame however few its draws and little it hides, `shader` tests in
        // the fragment shader (`InShader`), `early` forces early-depth box
        // rasterization (`Early`), `compute` forces Hi-Z compute (`Compute`).
        let cull_env = std::env::var("HORIZON_GPU_CULL");
        let cull_non_hiz_override = matches!(cull_env.as_deref(), Ok("shader" | "early"));
        let page_vertices = arena.page_vertices();
        together! { parallel;
        // RenderPipelines.WORLD_BORDER: BlendFunction.OVERLAY, no culling,
        // depth writes with a polygon offset of 3 towards the camera.
        let border_pipeline = kept.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("World border"),
            layout: Some(&border_layout),
            vertex: wgpu::VertexState {
                module: &border_shader,
                entry_point: Some("vs_border"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<crate::border_render::BorderVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &border_attributes,
                })],
            },
            primitive: wgpu::PrimitiveState {
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                stencil: Default::default(),
                bias: wgpu::DepthBiasState {
                    constant: 3,
                    slope_scale: 3.0,
                    clamp: 0.0,
                },
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &border_shader,
                entry_point: Some("fs_border"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &linear_blend::frame_constants(frame_format, linear_light),
                    ..Default::default()
                },
                targets: &[Some(wgpu::ColorTargetState {
                    format: frame_format,
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::SrcAlpha,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::One,
                            dst_factor: wgpu::BlendFactor::Zero,
                            operation: wgpu::BlendOperation::Add,
                        },
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        // One per blend and `.png.mcmeta` sampling (screen_effects::SAMPLE_*):
        // the shader is specialised, so a pixel pays for none of the others.
        let screen_pipelines = reuse::each(parallel, std::array::from_fn(|i| i), |i: usize| {
            let blur = i as u32 & crate::screen_effects::SAMPLE_BLUR != 0;
            let blend = crate::screen_effects::Blend::ALL[i / 4];
            let entry = match (blend == crate::screen_effects::Blend::Vignette, blur) {
                (false, false) => "fs_screen",
                (false, true) => "fs_screen_blur",
                (true, false) => "fs_vignette",
                (true, true) => "fs_vignette_blur",
            };
            let clamp = i as u32 & crate::screen_effects::SAMPLE_CLAMP != 0;
            let constants = [("CLAMP", f64::from(u8::from(clamp)))];
            let compilation_options = wgpu::PipelineCompilationOptions {
                constants: &constants,
                ..Default::default()
            };
            kept.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("Screen effects"),
                layout: Some(&entity_layout),
                vertex: wgpu::VertexState {
                    module: &screen_shader,
                    entry_point: Some("vs_screen"),
                    compilation_options: compilation_options.clone(),
                    buffers: &screen_vertex,
                },
                primitive: wgpu::PrimitiveState {
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &screen_shader,
                    entry_point: Some(entry),
                    compilation_options,
                    targets: &[Some(wgpu::ColorTargetState {
                        format: overlay_format,
                        blend: Some(blend.state()),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        });
        let flat = if flat_wanted {
            let buffers = [Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<TerrainVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &TERRAIN_ATTRIBUTES,
            })];
            // Metal's per-section path drops cutout leaves (the canopy above trunks vanishes),
            // and cave culling can drop the listed count below MIN_SECTIONS on a normal view:
            // so Metal draws vanilla terrain flat at any count.
            let min_sections = if flat::is_broken_intel_vulkan(&info)
                || flat::is_adreno_dx12(&info)
                || info.backend == wgpu::Backend::Metal
                || std::env::var("HORIZON_FLAT_DRAWS").as_deref() == Ok("1")
            {
                0
            } else if flat::for_vanilla(&info) {
                flat::MIN_SECTIONS
            } else {
                // Only a shader pack's terrain and shadow pass draw flat here.
                usize::MAX
            };
            flat::Flat::new(
                &device,
                &bindings,
                page_vertices,
                min_sections,
                indirect_execution,
                |layout, label, vertex, fragment, blend, cull, pulled| {
                    let buffers: &[Option<wgpu::VertexBufferLayout<'_>>] =
                        if pulled { &[] } else { &buffers };
                    pipeline_in(
                        layout, label, vertex, fragment, buffers, tri, cull, true, true, blend,
                    )
                },
                |layout, label, vertex, fragment, cull| {
                    solid_in(layout, label, vertex, fragment, &[], cull)
                },
            )
            .map(|mut flat| {
                flat.direct = flat::draws_direct(&info, indirect_execution);
                flat
            })
        } else {
            None
        };
        let cull = cull::Cull::supported(&adapter, &device)
            .filter(|_| occlusion_culling_requested(&info, cull_env.as_deref().ok()))
            .map(|depth_test| match cull_env.as_deref() {
                Ok("shader") => cull::DepthTest::InShader,
                Ok("compute") if cull::compute_hiz_supported(&adapter, &device) => {
                    cull::DepthTest::Compute
                }
                Ok("early")
                    if device
                        .features()
                        .contains(wgpu::Features::SHADER_EARLY_DEPTH_TEST) =>
                {
                    cull::DepthTest::Early
                }
                _ => depth_test,
            })
            .and_then(|depth_test| {
                let mut cull = cull::Cull::pick(&adapter, &device, frame_format, depth_test)?;
                cull.always = cull_env.as_deref() == Ok("all");
                if !cull.always && tiled_solid_gpu(&info) {
                    cull.min_sections = cull::TILED_MIN_SECTIONS;
                }
                Some(cull)
            });
        }
        let (mut flat, mut cull) = (flat, cull);
        // With flat draws' page groups the per-section solid draws read their vertices from
        // the page too (`Flat::page_group`), in either layout of the solid quads
        // (`mesher::packed`): only the origins stay a vertex buffer, at slot 1.
        // Quad culling's passes are made with the renderer, not by the first frame that culls:
        // compiling them then would be a hitch.
        let quad_hiz = cull.as_ref().and_then(cull::Cull::hiz_read_layout).zip(
            quad_cull::wanted(&info, &device)
                // Measured needs the GPU's times; without them nothing changes.
                .filter(|policy| policy.mode == quad_cull::Mode::Always || gpu_timer.is_some()),
        );
        let (solid, solid_opaque, solid_cutout, solid_mirror, flipped, quad_cull) = match &flat {
            Some(f) => {
                let pulled_layout = kept.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("Horizon terrain layout (pulled)"),
                    bind_group_layouts: &[Some(&bindings), Some(&f.draw_layout)],
                    ..Default::default()
                });
                let origins = [None, terrain_buffers[1].clone()];
                let section = |label: &str, vertex: &str, fragment: &str, cull| {
                    solid_in(&pulled_layout, label, vertex, fragment, &origins, cull)
                };
                let (back, front) = (wgpu::Face::Back, wgpu::Face::Front);
                together! { parallel;
                    let solid = section("Terrain solid", "vs_section", "fs_solid", back);
                    let solid_opaque = section(
                        "Terrain solid opaque",
                        "vs_section_opaque",
                        "fs_opaque",
                        back,
                    );
                    let solid_cutout = section(
                        "Terrain solid cutout",
                        "vs_section_cutout",
                        "fs_solid",
                        back,
                    );
                    let solid_mirror = pipeline_in(
                        &pulled_layout,
                        "Terrain solid (mirrored)",
                        "vs_section",
                        "fs_solid_mirror",
                        &origins,
                        tri,
                        Some(front),
                        true,
                        true,
                        None,
                    );
                    let flipped =
                        section("Terrain solid (flipped)", "vs_section", "fs_solid", front);
                    let quad_cull = quad_hiz.and_then(|(hiz, policy)| {
                        quad_cull::QuadCull::new(&device, &terrain_shader(), hiz, policy)
                    });
                }
                (
                    solid,
                    solid_opaque,
                    solid_cutout,
                    solid_mirror,
                    flipped,
                    quad_cull,
                )
            }
            None => {
                let (solid, solid_opaque, solid_cutout, solid_mirror, flipped) =
                    buffered.unwrap_or_else(buffered_solids);
                (
                    solid,
                    solid_opaque,
                    solid_cutout,
                    solid_mirror,
                    flipped,
                    None,
                )
            }
        };
        // The solid quads in the compact layout where every pass reads it; the first world
        // frames settle it for the picked pack (`follow_packed_layout`).
        let packed_on = packed_wanted(
            info.backend,
            cfg!(windows),
            std::env::var("HORIZON_PACKED_QUADS").ok().as_deref(),
        );
        let packed_quads = flat.is_some() && !pack_starts_wide && packed_on;
        packed::pack_quads(packed_quads);
        // The visibility buffer's ids name 24-byte records.
        let narrow_quads = packed_quads && !visbuffer::wanted(&device);
        narrow::narrow_quads(narrow_quads);
        let far_narrow_quads = narrow_quads;
        crate::lod::packed::far_narrow_quads(far_narrow_quads);
        let visbuf = flat
            .as_ref()
            .filter(|_| visbuffer::wanted(&device))
            .map(|f| {
                log::info!(
                    "Horizon: solid terrain through a visibility buffer (HORIZON_VISBUFFER)"
                );
                visbuffer::Visbuffer::new(
                    &device,
                    &bindings,
                    f,
                    (frame_format, linear_light),
                    &sprite_constants,
                )
            });
        let multi_draw = device
            .features()
            .contains(wgpu::Features::INDIRECT_FIRST_INSTANCE)
            && indirect_execution;
        let multi_draw_limit = native_multi_draw_limit(&adapter, multi_draw);
        // Where flat page groups exist, translucent draws read their vertices or records
        // from the arena page, as the solid ones do (`vs_section`; also #18478, a GL driver
        // that read their vertex buffers wrong).
        let (translucent, translucent_flipped) = match &flat {
            Some(f) => {
                let layout = kept.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("Horizon terrain layout (pulled)"),
                    bind_group_layouts: &[Some(&bindings), Some(&f.draw_layout)],
                    ..Default::default()
                });
                let pulled = |label, cull| {
                    pipeline_in(
                        &layout,
                        label,
                        "vs_section",
                        "fs_translucent",
                        &[None, terrain_buffers[1].clone()],
                        tri,
                        Some(cull),
                        true,
                        true,
                        Some(alpha_blend),
                    )
                };
                (
                    pulled("Terrain translucent (pulled)", wgpu::Face::Back),
                    pulled("Terrain translucent flipped (pulled)", wgpu::Face::Front),
                )
            }
            None => (translucent, translucent_flipped),
        };
        #[cfg(not(target_vendor = "apple"))]
        let gl_multi_draw =
            info.backend == wgpu::Backend::Gl && horizon_hdr::gl_multi_draw(&adapter);
        #[cfg(target_vendor = "apple")]
        let gl_multi_draw = false;
        let batchable = translucent_batchable(&info, multi_draw, gl_multi_draw);
        crate::graphics::offer_flat_pipeline(flat.is_some());
        let translucent_batching = batchable;
        // A new renderer runs no shader pack: the game loads the picked one on its
        // first world frame (`shader_pack`: the picked pack draws flat, a `shaders/`
        // pack or one of Horizon's own with `[shadow]`), and the frames before it, the
        // level loading screen's among them, keep the layout the sections upload in
        // (`draw_frame`). It starts as that pack's (`pack_starts_wide`: a `shaders/` pack
        // taken to draw terrain), so the pack loading keeps it.
        let (sorted_indices, translucent_arena) = arena::Arena::translucent_arenas(
            &device,
            std::mem::size_of::<TerrainVertex>() as u64,
            flat.is_some(),
            translucent_split(translucent_batching, flat.is_some(), shader_pack, false),
            // Nor sections with looks (`terrain_looks`).
            false,
        );
        if let (Some(flat), Some(arena)) = (&mut flat, &translucent_arena) {
            flat.set_translucent_page_vertices(arena.page_vertices());
        }
        // Without indirect draws (OpenGL before 4.0 without indirect execution, or
        // before 4.2 + GL_ARB_shader_draw_parameters without indirect first instance)
        // even creating an indirect buffer fails; one draw per section reads
        // `draws` on the CPU instead.
        let indirect = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Section draws"),
            size: 1024 * 20,
            usage: if multi_draw {
                wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST
            } else {
                wgpu::BufferUsages::COPY_DST
            },
            mapped_at_creation: false,
        });
        let mesh_mode = surface_setup::mesh_shader::switch_with(settings.terrain_pipeline);
        let (mesh_terrain, auto_backend) = match flat.as_ref() {
            Some(f) => surface_setup::mesh_shader::MeshTerrain::new_autotuned(
                &device,
                &queue,
                &info,
                &bindings,
                &f.draw_layout,
                Some(solid_opaque.get(false)),
                multi_draw,
                cull.as_mut(),
                (frame_format, linear_light),
                &sprite_constants,
                hdr_output.is_some(),
                mesh_mode,
            ),
            None => (None, None),
        };
        // `TerrainPipelineMode::Flat` draws every frame flat, unless `HORIZON_FLAT_DRAWS=0`.
        // The autotuner never does: flat costs more than it saves below `flat::MIN_SECTIONS`.
        if let Some(f) = &mut flat
            && settings.terrain_pipeline == crate::graphics::TerrainPipelineMode::Flat
            && std::env::var("HORIZON_FLAT_DRAWS").as_deref() != Ok("0")
        {
            f.min_sections = 0;
        }
        // Publish the effective backend Auto will actually route to after applying renderer constraints.
        if mesh_mode == surface_setup::mesh_shader::Switch::Auto {
            let effective_pick = if mesh_terrain.is_some() {
                crate::graphics::MeshPipelineAutoPick::Mesh
            } else if flat.as_ref().is_some_and(|f| f.min_sections == 0) {
                crate::graphics::MeshPipelineAutoPick::Flat
            } else {
                crate::graphics::MeshPipelineAutoPick::Mdi
            };
            crate::graphics::set_mesh_pipeline_auto_pick(effective_pick);
        } else if let Some(backend) = auto_backend {
            crate::graphics::set_mesh_pipeline_auto_pick(backend.auto_pick());
        }
        // Compute GPU Culling offer after Flat threshold selection so Flat
        // does not publish GPU Culling as available and conflict with flat_frame.
        let gpu_culling_offer = gpu_culling::offer(
            &info,
            gpu_culling::supported(
                &info,
                device.features(),
                downlevel,
                &limits,
                multi_draw,
                flat.as_ref().map(|f| f.min_sections),
            ),
            flat.is_some(),
        );
        // Not again after the device was lost in one of its frames, until Horizon restarts.
        let gpu_culling_offer = if crate::graphics::gpu_culling_lost() {
            crate::graphics::GpuCullingOffer::DeviceLost
        } else {
            gpu_culling_offer
        };
        crate::graphics::offer_gpu_culling(gpu_culling_offer);
        crate::mesher::meshlet::pack_meshlets(mesh_terrain.is_some());
        let depth = Self::depth(&device, &config);
        let uploads = upload::Uploads::new(&device);
        let section_uploads =
            upload::Uploads::with_chunk(&device, SECTION_UPLOAD_CHUNK).with_spares();
        drop(pipelines_step);
        reuse.finish(generation);
        if previous.is_some() {
            log::info!(
                "Horizon renderer: rebuilt on the same device ({} shader modules, layouts and pipelines kept)",
                reuse.len()
            );
        }
        if previous.is_none() {
            if cfg!(windows) && info.backend == wgpu::Backend::Vulkan && !packed_on {
                startup_step(format_args!(
                    "using wide terrain vertices on Windows Vulkan (#28198, HORIZON_PACKED_QUADS=1 to opt in to compact quads)"
                ));
            }
            startup_step(format_args!(
                "pipelines ready (multi-draw {}, occlusion culling {}, GPU culling {}, GPU timer {})",
                on_off(multi_draw),
                on_off(cull.is_some()),
                if gpu_culling_offer == crate::graphics::GpuCullingOffer::Offered {
                    "available"
                } else {
                    "unavailable"
                },
                on_off(gpu_timer.is_some()),
            ));
        }
        let mut world_primitives = world_primitives;
        world_primitives.reserve(
            &device,
            &mut |buffer, offset, bytes| queue.write_buffer(buffer, offset, bytes),
            world_primitives::DEFAULT_CAPACITY,
            world_primitives::DEFAULT_CAPACITY,
        );
        let views = world_views::Kept::new(flipped, translucent_flipped, entity_pipeline_with);
        bound.kept = true;
        let submit_thread = submit::wanted_for(info.backend);
        let latency_probe = crate::low_latency::Probe::from_env(&device);
        on_error.0 = None;
        Ok(Self {
            world_warp: None,
            msaa,
            display: None,
            reading: display,
            display_fresh: false,
            instance,
            adapter,
            surface: surface.map(Arc::new),
            spare_surface: std::sync::Mutex::new(None),
            offscreen,
            frame_export: None,
            in_flight: std::collections::VecDeque::new(),
            paced_elsewhere: false,
            first_frame: if previous.is_none() {
                FirstFrame::Acquire
            } else {
                FirstFrame::Drawn
            },
            gpu_timer,
            without_emissive,
            emissive_rebuild: false,
            gpu_times: Vec::new(),
            lightmap_pixels: [0; 16 * 16 * 4],
            section_view: None,
            last_wait: std::time::Duration::ZERO,
            held: std::time::Duration::ZERO,
            pacer: Default::default(),
            blocked: std::time::Duration::ZERO,
            queue_one: false,
            input_read: None,
            latency_probe,
            last_encode: std::time::Duration::ZERO,
            window,
            ray_scene: rt::scene::RayScene::forced(&device, settings.ray_tracing),
            looks_layout: None,
            device,
            reuse,
            queue: submit::Queue::new(queue, submit_thread),
            deferred: None,
            device_lost,
            config,
            solid,
            solid_opaque,
            solid_cutout,
            translucent,
            flat_on: flat.is_some(),
            terrain_encoding: terrain_layout::TerrainLayout::initial(
                packed_quads,
                narrow_quads,
                far_narrow_quads,
            ),
            pack_laid_out: false,
            look_groups: None,
            world_held: false,
            packed_on,
            cull_on: cull.is_some(),
            sides_on: true,
            gpu_culling: None,
            quad_cull,
            gpu_culling_offer,
            gpu_frame: false,
            gpu_baseline: false,
            drew_flat: false,
            #[cfg(debug_assertions)]
            gpu_checks: 0,
            cull,
            cull_non_hiz_override,
            flat,
            visbuf,
            mesh_terrain,
            mesh_oom_fallback_frames: 0,
            sky,
            sky_base,
            sky_base_after_solid,
            sunrise_pipeline,
            sunrise_after_solid,
            sunrise_buffer,
            dark_disc,
            dark_disc_after_solid,
            depth_reset,
            lines,
            lines_secondary,
            core_lines: None,
            core_text: None,
            core_models: None,
            core_sky: None,
            core_water: None,
            pack_lightmap: None,
            light_palettes: None,
            lightmap_from_cpu: false,
            debug_lines_opaque,
            debug_lines,
            debug_lines_on_top,
            debug_crosshair,
            overlay_crosshair,
            overlay_hand,
            debug_line_buffer,
            debug_line_capacity: 4096,
            crosshair_group,
            crosshair_globals,
            solid_mirror,
            mirror_globals,
            mirror_group,
            mirror: None,
            mirror_no_room: None,
            world_views: views,
            world_view_side: max_side,
            cube: Default::default(),
            entity_pipeline,
            static_entity_pipeline,
            static_text_pipeline,
            weather,
            crumbling_pipeline,
            shadow_blob_pipeline,
            translucent_item_pipeline,
            water_mask_pipeline,
            cloud_pipeline,
            cloud_mesh: Default::default(),
            cloud_instances,
            cloud_vertices: None,
            cloud_rebuild,
            cloud_uniform,
            cloud_group,
            additive_pipeline,
            dragon_rays_pipeline,
            energy_swirl_pipeline,
            lightning_pipeline,
            lightning: lightning::Renderer::new(),
            see_through_pipeline,
            see_through_over_pack_pipeline,
            world_primitives,
            pack_primitives: None,
            text_polygon_offset_pipeline,
            world_text_pipeline,
            fluid_pipeline,
            terrain_model_pipelines,
            celestial,
            celestial_after_solid,
            celestial_after_solid_globals,
            celestial_after_solid_group,
            celestial_buffer,
            celestial_scratch: Vec::new(),
            mod_celestial,
            end_sky: end_sky::EndSky::default(),
            stars,
            custom_sky,
            custom_sky_draws: Vec::new(),
            entity_outline,
            hand_pipelines: Default::default(),
            panorama,
            border_pipeline,
            border_group,
            border_uniform,
            border_vertices,
            screen_pipelines,
            screen_buffer,
            screen_capacity,
            entity_group,
            entity_bindings,
            entity_dynamic: entity_batch::EntityDynamicTextures::new(
                glint_view,
                glint_sampler,
                glint_armor_view,
            ),
            prepared_models: None,
            prepared_draws: Vec::new(),
            block_instances: Default::default(),
            block_draws: std::sync::OnceLock::new(),
            prepared_cuts: Vec::new(),
            prepared_ranges: Vec::new(),
            prepared_instance_buffer,
            prepared_instance_capacity,
            static_entity_group,
            static_entity_transform,
            static_entity_camera: None,
            static_entity_catalog_revision: 0,
            static_entity_frame_stats: Default::default(),
            hand_group,
            hand_globals,
            entity_buffer,
            entity_capacity,
            static_entity_sections: HashMap::default(),
            skull_draws: None,
            static_entity_pool: StaticEntityBufferPool::default(),
            static_entity_indices,
            static_entity_index_quads,
            entity_batch: EntityBatch::default(),
            entity_skin,
            particle_quads: ParticleQuads::default(),
            particle_expand,
            entity_quads: Default::default(),
            hand_materials: Vec::new(),
            group,
            fluid_group,
            fluid_sampler,
            terrain_model_group,
            terrain_model_sampler,
            globals,
            pbr_maps,
            native_pbr_maps: None,
            lightmap,
            sprite_textures,
            sprite_unused,
            sprite_arrays: bound_arrays,
            sprite_views,
            sprite_views_generation: 0,
            mip_levels,
            mipmaps: mip_levels - 1,
            terrain_layout: bindings,
            terrain_sprites: sprite_constants.map(|(_, v)| v),
            sprite_split: split,
            sprite_sampler,
            sprite_nearest,
            texture_filtering: 0,
            max_anisotropy: 1,
            lightmap_view,
            lightmap_sampler,
            animations,
            sprite_has_opaque_alpha,
            material_animations,
            active_animated_layers: vec![0; active_layer_words],
            animated_tick: AnimatedTickCache::new(active_layer_words),
            last_hud_animated_tick: None,
            uploads,
            section_uploads,
            section_copies: None,
            section_copy_bytes: 0,
            shrink_gate: ShrinkGate::default(),
            lightmap_uploaded: false,
            lightmap_key: None,
            frame_lost: false,
            given_up: 0,
            handed_off: false,
            handed_patches: Vec::new(),
            border_stale: false,
            sprite_minimum_size,
            sprite_native: sprite_mips.iter().map(|s| s.native_size).collect(),
            mipmap_option: 4,
            indices,
            index_quads,
            instances,
            instance_capacity,
            outline,
            depth: Some(depth),
            sections: resident::Resident::default(),
            lods: lod::Tiles::default(),
            lod_cull_free: Vec::new(),
            lod_cull_next: 0,
            lod_cutout: Default::default(),
            lod_retiring: Default::default(),
            lod_leaving: Vec::new(),
            lod_pending: None,
            lod_tracker: lod::LodTracker::default(),
            detail_columns: Default::default(),
            detail_revision: 0,
            upload_retries: UploadRetries::default(),
            arena,
            translucent_arena,
            translucent_batching,
            sections_dropped: false,
            sorted_indices,
            graveyard: Default::default(),
            translucent_sorter: translucency::Sorter::default(),
            translucency_cursor: 0,
            indirect,
            indirect_capacity: 1024,
            multi_draw,
            anisotropic_filtering: downlevel.contains(wgpu::DownlevelFlags::ANISOTROPIC_FILTERING),
            multi_draw_limit,
            visible: Vec::new(),
            visible_lods: Vec::new(),
            shadow_lods: Vec::new(),
            shadow_visible: Vec::new(),
            translucent_draws: Vec::new(),
            origins: Vec::new(),
            draws: Vec::new(),
            draw_pages: Vec::new(),
            shared_quads: None,
            phase2_draws: Vec::new(),
            phase2_pages: Vec::new(),
            water_tops_scratch: Vec::new(),
            solid_runs: page_runs::PageRuns::default(),
            phase2_runs: page_runs::PageRuns::default(),
            shadow_runs: page_runs::PageRuns::default(),
            external: None,
            block_entities: Default::default(),
            block_entity_section_revisions: Default::default(),
            block_entity_membership_revisions: Default::default(),
            block_entity_marks: Default::default(),
            section_uploaded: Default::default(),
            newest_upload: None,
            newest_lod_fade: None,
            block_entity_revision: next_block_entity_revision(),
            light_blocks: Default::default(),
            light_revision: 0,
            occlusion: occlusion::Occlusion::new(crate::chunk::MIN_Y, crate::chunk::HEIGHT / 16),
            deferred_sections: Default::default(),
            layout: crate::chunk::ColumnLayout::VANILLA,
            world_post,
            frame_gen: frame_gen::FrameGen::new(frame_gen_supported),
            entity_atlas: atlas_view.clone(),
            hdr: None,
            hdr_lighting_setting: true,
            ray_tracing_mode: settings.ray_tracing,
            emission_stats,
            output_caps,
            output_rejected: None,
            auto_off_since: None,
            // Nothing is presented as HDR yet: `update_output` applies the settings.
            output: output::resolve_output(settings, output_caps, display, frame, false),
            frame_kept_logged: false,
            hdr_marker: None,
            hdr_driver,
            pack_post: None,
            pack_loading: None,
            retired_pack_builds: RetiredPackBuilds::default(),
            native_pack_loader: native_pack_async::NativePackLoader::default(),
            pack_metadata: None,
            executor: None,
            pack_loads: 0,
            motion_guide: None,
            pass_timing: false,
            pass_detail: false,
            pass_timing_gap: std::time::Duration::ZERO,
            keep_timed_frames: false,
            own_timing: None,
            pack_entity_rest: Vec::new(),
            cloud_bindings,
            pack_weather: None,
            pack_atlases: Default::default(),
            shared_material_maps: [None, None],
            pack_terrain_flat: false,
            pack_terrain_storage: false,
            separate_ao: false,
            pack_pages: Vec::new(),
            outline_edges_scratch: Vec::new(),
            outline_lines_scratch: Vec::new(),
            debug_lines_scratch: Vec::new(),
            screen_vertices_scratch: Vec::new(),
            lod_leaving_scratch: crate::fast_hash::FxHashSet::default(),
            shadow_boxed_scratch: Vec::new(),
            shadow_seen_scratch: crate::fast_hash::FxHashSet::default(),
            shadow_translucent_scratch: Vec::new(),
            translucent_scratch: Vec::new(),
            pack_lava_layers: Vec::new(),
            hud,
            menu_blur: None,
            region_blur: None,
            post_effects: None,
            readback: readback::Readback::default(),
            info,
            suspended: !drawable_size(size.width, size.height, max_side),
            not_drawn: None,
            refusal: None,
            acquire_validation_failures: 0,
            surface_unconfigured: false,
            configure_failed: false,
            surface_retry: SurfaceRetry::Idle,
            drawn_sections: 0,
            section_draws: 0,
            section_draw_calls: 0,
            frame_serial: 0,
            stats_frame: 0,
            gui_only: false,
            uploaded_bytes: 0,
            started: Instant::now(),
            screenshot: None,
            screenshot_result: None,
            screenshot_readbacks: screenshot_readback::Readbacks::default(),
            screenshot_quality: 1,
            screenshot_halvings: 0,
            gamma: 0.5,
            improved_transparency: false,
            cracks_transparent: false,
            oit: None,
            fullbright: false,
            animated_textures: true,
            present_modes,
            capture_copies: std::env::var_os("HORIZON_RENDER_CAPTURE")
                .is_some()
                .then(capture::Copies::default),
            capture: None,
            capture_result: None,
        })
    }

    /// LevelRenderer.submitBlockOutline: the buffer holds `edges` per stroke, the black
    /// secondary stroke first when high contrast is on.
    #[horizon_mod_api_macros::replaceable]
    fn draw_outline(&self, pass: &mut wgpu::RenderPass<'_>, edges: u32, high_contrast: bool) {
        pass.set_vertex_buffer(0, self.outline.slice(..));
        // Both strokes are LINES: a pack's rendertype_lines draws them.
        if let Some(lines) = &self.core_lines {
            if high_contrast {
                lines.draw(pass, true, 0..edges);
            }
            let first = if high_contrast { edges } else { 0 };
            lines.draw(pass, false, first..first + edges);
            pass.set_bind_group(0, &self.group, &[]);
            return;
        }
        if high_contrast {
            pass.set_pipeline(&self.lines_secondary);
            pass.draw(0..4, 0..edges);
        }
        pass.set_pipeline(&self.lines);
        let first = if high_contrast { edges } else { 0 };
        pass.draw(0..4, first..first + edges);
    }
    /// Hand the window surface over to the renderer that replaces this one on
    /// the same device (it takes `spare_surface`).
    #[horizon_mod_api_macros::replaceable]
    pub fn release_surface(&mut self) {
        self.finish_surface_work();
        // Room for the new one: what this one let go of, once the GPU is done with it.
        self.graveyard = Default::default();
        let _ = gpu_wait::wait(&self.device, None, None);
        *self
            .spare_surface
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            self.surface.take().and_then(|s| Arc::try_unwrap(s).ok());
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

    #[horizon_mod_api_macros::replaceable]
    pub fn render(&mut self, frame: &Frame) -> Result<bool> {
        if self.without_emissive
            && !frame.emissive_layers.is_empty()
            && !crate::native_emissive::wanted()
        {
            crate::native_emissive::want();
            self.emissive_rebuild = true;
        }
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
    /// `checks`: the error scopes of a scaled screenshot's frame, checked before its PNG is written.
    /// `output`: what this frame is drawn for, the window's output or a screenshot's.
    fn draw_frame(
        &mut self,
        frame: &Frame,
        checks: Option<GpuChecks>,
        output: output::EffectiveOutput,
    ) -> Result<bool> {
        self.draw_frame_inner(frame, checks, output)
    }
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

#[cfg(test)]
mod tests;

#[cfg(test)]
mod sprite_upload_tests;

#[cfg(test)]
mod shadow_face_tests;

#[cfg(test)]
mod shadow_caster_tests;

#[cfg(test)]
mod block_entity_mark_tests;

#[cfg(test)]
mod pack_loading_tests;

#[cfg(test)]
mod shader_game_time_tests;
