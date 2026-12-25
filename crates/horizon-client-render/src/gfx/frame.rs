//! Frame lifecycle and the typed handoffs between visibility, upload, rendering and presentation.

use super::*;
use std::ops::ControlFlow;

mod acquire;
mod batch;
mod buffers;
mod compose;
mod entities;
mod lists;
mod origins;
mod pack;
mod plan;
mod projection;
mod scene;
mod solid;
mod uploads;
mod visibility;
mod world;
mod world_start;

/// Acquired resources. Submit them once, or give them back together on a failed growth.
struct Recording {
    encoder: wgpu::CommandEncoder,
    copies: Option<wgpu::CommandBuffer>,
    surface_frame: Option<wgpu::SurfaceTexture>,
    reconfigure: bool,
    fg_frames: Option<(wgpu::Texture, wgpu::Texture)>,
    backstop: Option<GpuChecks>,
    target_texture: wgpu::Texture,
    started: Instant,
    laps: crate::spans::Laps,
    size: [u32; 2],
}

struct Recorded {
    overlay: Overlay,
    view_target: wgpu::TextureView,
    fg_made: bool,
    world: Option<DrawnWorld>,
}

/// A refused buffer growth kept the old buffer. Earlier uploads can still be submitted.
/// A malformed instance range, by contrast, is an error for the caller.
enum RecordFailure {
    NoRoom,
    Invalid(Box<dyn std::error::Error>),
}

type RecordedResult<T> = std::result::Result<T, RecordFailure>;

/// Shared for culling, shader uniforms and post-processing. Jitter never changes the cull projection.
struct Projection {
    views: ViewSet,
    pose: Mat4,
    view_proj: Mat4,
    taa: bool,
    hdr_gain: bool,
    jitter: Mat4,
    jittered: Mat4,
    hand_view: Mat4,
    fog_color: [f32; 4],
    fog: [f32; 4],
    sky_visible: bool,
    globals: Globals,
    pack_post: bool,
    pack_draws_hand: bool,
    hand_projection: Mat4,
    hand_view_proj: Mat4,
}

/// The camera and shadow lists stay owned by the frame until presentation returns their capacity.
struct Visibility {
    msaa_on: bool,
    view: Frustum,
    camera_section: (i32, i32, i32),
    mirror_plane: Option<f32>,
    mirror: Option<Frustum>,
    eye: Option<Vec3>,
    mirror_low: Option<f32>,
    shadow_view: Option<external::ShadowView>,
    pack_terrain: bool,
    pack_split: bool,
    pack_shadow_split: bool,
    fade_ms: u64,
    radius: i32,
    gpu_frame: bool,
    serial: u64,
    now: Instant,
    visible: Vec<resident::Visible>,
    visible_lods: Vec<lod::Visible>,
    shadow_visible: Vec<resident::Visible>,
    shadow_lods: Vec<lod::Visible>,
}

struct SectionFades {
    fading_in: bool,
    fading_over_lods: bool,
    now: Instant,
    fade_ms: u64,
}

impl SectionFades {
    fn code(
        &self,
        section: &SectionGpu,
        key: &SectionKey,
        retiring: &crate::fast_hash::FxHashSet<SectionKey>,
    ) -> u32 {
        if self.fading_over_lods {
            section.fade(retiring.contains(key))
        } else {
            0
        }
    }

    fn visibility(&self, section: &SectionGpu) -> f32 {
        if !self.fading_in {
            return 1.0;
        }
        section_visibility(section.uploaded.as_ref(), self.fade_ms, self.now)
    }
}

/// Offsets into the instance stream: camera, shadow LODs, shadow sections, then world views.
struct SectionOrigins {
    listed: usize,
    shadow_base: usize,
    viewed: usize,
    fades: SectionFades,
}

/// Opaque and cutout boundaries in the indirect buffer, including the occlusion replay.
struct SolidDraws {
    mesh_frame: bool,
    split_solid: bool,
    gpu_solid: usize,
    phase1_draws: u32,
    cutout_start: usize,
    opaque_end: usize,
    culling: bool,
    water: Option<f32>,
    solid_draws: u32,
    phase2_cutout: u32,
}

/// Camera and shadow draw ranges. Secondary views append their draws after these.
struct DrawList {
    solid: SolidDraws,
    shadow: ShadowRanges,
    any_opaque_translucent: bool,
    translucent_draws: u32,
    section_draws: usize,
    section_draw_calls: usize,
}

/// World primitives and vanilla shader inputs, prepared before the target size is chosen.
struct SceneInputs {
    debug_depth: u32,
    debug_opaque: u32,
    debug_top: u32,
    crosshair: u32,
    pack: core_text::PackBlocks,
    world_primitives: bool,
    outline_edges: usize,
    pack_draws_sky: bool,
    pack_sky_visibility: horizon_shaders::SkyVisibility,
    visible_stars: Option<(Mat4, f32)>,
}

/// A shader pack may own poses and replace part of the ordinary entity stream.
struct EntitySource<'a> {
    skin: Option<&'a entity_skin::SkinFrame>,
    pack_skin: bool,
    pack_entities: bool,
}

impl EntitySource<'_> {
    fn vertices<'a>(&self, frame: &'a Frame, rest: &'a [Vertex]) -> &'a [Vertex] {
        if self.pack_entities {
            rest
        } else {
            frame.entities
        }
    }
}

/// Allocation and fallback decisions shared by world passes and composition.
struct WorldTargets {
    native_post: bool,
    pack_reads_world: bool,
    scaled: Option<(wgpu::TextureView, wgpu::TextureView)>,
    pack_redraws_world: bool,
    primitives_after_pack: bool,
    pass_primitives: bool,
    oit_on: bool,
}

/// Counts in the staged vertex stream, before the made hand and outline are appended.
struct EntityBatch {
    particles_placed: bool,
    particles_on_gpu: bool,
    oit_world_text: bool,
    stage_hand: bool,
    scene_hand: bool,
    weather_quads: u32,
    counts: QuadCounts,
}

struct CloudDraws {
    data: PreparedClouds,
    pack_draws_clouds: bool,
    mod_clouds: bool,
}

impl CloudDraws {
    fn ranges(&self) -> &[std::ops::Range<u32>] {
        &self.data.ranges[..self.data.range_count]
    }

    fn in_view(&self) -> bool {
        !self.ranges().is_empty()
    }

    // OIT clouds are gated on a positive `cloud_alpha` on the CPU so the
    // depth-bounds fragment shader needs no `discard` and keeps Early-Z.
    // Faint positive alpha still runs every stage (its transmittance and
    // colour contribution below 0.01 is preserved, as before).
    fn draw_oit(&self) -> bool {
        self.in_view() && self.data.alpha > 0.0
    }
}

/// Ranges after appending the generated hand and GPU-posed outlines.
struct EntityVertices {
    made_hand_vertex: i32,
    hand_quads: u32,
    additive_quads: u32,
    see_through_quads: u32,
    see_through_after_pack: bool,
    shadow_only_quads: u32,
    outline_base: u32,
    outlined: u32,
}

struct SkyDraws {
    celestial_vertices: usize,
    defer_sky: bool,
    pack_tilt: f32,
}

/// Flat and mesh fallback decisions with the CPU share of the frame statistics.
struct TerrainBuffers {
    shadow_indirect: bool,
    flat_frame: bool,
    mesh_occluding: bool,
    cpu: [usize; 3],
}

/// The final target and pass decisions that depend on the layout actually uploaded.
struct WorldOutput {
    view_target: wgpu::TextureView,
    keep_depth: bool,
    pack_draws_terrain: bool,
    pack_draws_shadow: bool,
    pack_draws_celestial: bool,
    pack_draws_water: bool,
    pack_draws_outline: bool,
    pack_draws_weather: bool,
    gpu_occluding: bool,
    hand_in_world: bool,
    clear: wgpu::Color,
    native_sky_pass: bool,
}

struct Composition {
    overlay: Overlay,
    fg_made: bool,
}

/// Immutable decisions and draw ranges shared by the world and post passes.
struct WorldPlan {
    projection: Projection,
    walk: Visibility,
    draws: DrawList,
    scene: SceneInputs,
    targets: WorldTargets,
    batch: EntityBatch,
    clouds: CloudDraws,
    vertices: EntityVertices,
    static_entity_quads: u32,
    pack_skin: bool,
    pack_entities: bool,
    sky: SkyDraws,
    terrain: TerrainBuffers,
}

impl Renderer {
    /// `checks`: the error scopes of a scaled screenshot's frame, checked before its PNG is written.
    /// `output`: what this frame is drawn for, the window's output or a screenshot's.
    pub(super) fn draw_frame(
        &mut self,
        frame: &Frame,
        checks: Option<GpuChecks>,
        output: output::EffectiveOutput,
    ) -> Result<bool> {
        debug_assert_eq!(output.encoding, self.hdr.as_ref().map(|hdr| hdr.output));
        let mut work = match self.acquire_frame(frame, checks.is_some())? {
            ControlFlow::Continue(work) => work,
            ControlFlow::Break(reason) => return self.refuse(reason),
        };
        let recorded = if frame.gui_only {
            self.record_gui(frame, &mut work)
        } else {
            match self.record_world(frame, &mut work, &output) {
                Ok(recorded) => recorded,
                Err(RecordFailure::NoRoom) => {
                    return self.abandon_frame(frame_targets::Abandoned::grown(
                        work.encoder,
                        work.copies,
                        work.surface_frame,
                        work.fg_frames,
                        work.backstop,
                    ));
                }
                Err(RecordFailure::Invalid(error)) => return Err(error),
            }
        };
        self.present_frame(PresentFrame {
            frame,
            overlay: recorded.overlay,
            target_texture: work.target_texture,
            view_target: recorded.view_target,
            encoder: work.encoder,
            copies: work.copies,
            surface_frame: work.surface_frame,
            reconfigure: work.reconfigure,
            fg_frames: work.fg_frames,
            fg_made: recorded.fg_made,
            checks,
            backstop: work.backstop,
            started: work.started,
            laps: work.laps,
            world: recorded.world,
        })
    }
}
