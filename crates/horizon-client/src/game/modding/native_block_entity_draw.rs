// game-module-visibility: pub
//! Mod block entities drawn on the client: `native_block_entity_submit`
//! (vanilla's `BlockEntityRenderer.submit`) gets a [`BlockEntityDraw`], whose
//! pose stack (`PoseStack`) places what the helpers here add to the entity
//! batch, as vanilla's block entity renderers draw.
pub use mod_api::game::CubeFace;

use super::{Dim, Game};
use glam::{DVec3, Mat3, Mat4, Quat, Vec3};
use horizon_assets::{
    bake::{bake_flat_face, default_uv},
    item_model::DisplayContext,
    model::{Direction, Material},
};
use horizon_client::{
    block_entity_render::{TEXT_OVER_OUTLINE, diffuse, diffuse_lights, vertex_light},
    containers::{BlockEntity, ModRevision},
    fast_hash::FxHashMap,
    gfx::{self, Cull},
    hud::Rect,
    items::ItemStack,
    mesher::Vertex,
    mobs::model_layers,
    text::Text,
};
use horizon_world::registry::BlockStateId;
#[cfg(test)]
use mod_api::prelude::*;
use mod_api::{Identifier, LivingDrawError, ModelError, ModelPart, ModelRef};

include!("native_block_entity_draw/standalone.rs");

/// One mod block entity's frame, as `submit` gets it: the render state's
/// partial tick, game time and light, and the pose stack the helpers draw
/// under (`native_draw_quad`, `native_draw_cube`, `native_draw_block`).
// Native mods read and drive it; nothing in Horizon does.
pub struct BlockEntityDraw {
    /// The frame's partial tick, 0 to 1 (`BlockEntityRenderState`).
    partial: f32,
    /// The pose of the entity this draw belongs to, if any
    /// (`BlockEntityDrawContext::entity_transform`).
    entity_transform: Option<mod_api::EntityTransform>,
    /// The level's game time, for animations.
    game_time: i64,
    /// The client's animation clock, in ticks with the partial tick (`spin`):
    /// the ticks its level ran (`TextureManager.tick`'s count), never set back.
    animation: f64,
    /// The light the helpers draw with: the block's own
    /// (`LevelRenderer.getLightCoords`), 16 times sky light in bits 0..8 and
    /// 16 times block light in bits 8..16; set it to light a part otherwise.
    light: u32,
    /// The block drawn, for `native_draw_item`'s owner.
    block: [i32; 3],
    poses: Vec<Mat4>,
    lights: (Vec3, Vec3),
    vertices: Vec<Vertex>,
    kept: bool,
    /// Where each turning part starts in `vertices` (`spin`), and where the
    /// parts standing still start again (`still`, none).
    spins: Vec<(usize, Option<Spin>)>,
    /// World block entities record a prepared copy instead of CPU vertices.
    /// Shader packs, GUI scenes and mobs leave this clear, so the model stays
    /// in the vertex stream those paths and their spans already cover.
    prepared: bool,
    records: Vec<PreparedRecord>,
    /// What is drawn shows the enchanted armour glint (`native_draw_set_glint`).
    glint: bool,
    /// What is drawn is shaded by the way it faces, as an entity's faces are; clear, it is lit
    /// as text is (`native_draw_set_shade`).
    shade: bool,
    /// Quads keep their normals for the shader to light instead of baking
    /// their light into their colour: a nested draw's (`nested`) outer pose
    /// turns them after they are drawn, so baked colour would be lit for the
    /// unturned face.
    shader_lit: bool,
    /// What is drawn is full bright with no directional shading (`native_draw_unlit`).
    unlit: bool,
    /// In an entity layer's draw: the step from its first pose to vanilla's model frame of the
    /// entity (`native_draw_model_frame`). None in every other draw.
    model_frame: Option<Mat4>,
    /// True inside a first-person hand draw (`render_hand`), where `textured_quad` is refused.
    hand: bool,
    /// The pipeline slot `shade_hand` named for this hand's default geometry.
    hand_shade: Option<u32>,
}

struct PreparedRecord {
    at: usize,
    slot: u32,
    generation: u64,
    pose: Mat4,
    tint: u32,
    light: u32,
}

/// Instance tint in the same bytes the CPU vertex colour uses.
pub(super) fn prepared_tint(rgb: u32) -> [f32; 4] {
    horizon_client::hud_layout::multiply(
        u32::MAX,
        horizon_client::mobs::render::abgr(rgb & 0xFF_FFFF),
    )
    .to_le_bytes()
    .map(|byte| byte as f32 / 255.0)
}

/// An Iris pack (`pack_ids`) or one of Horizon's own packs owns the CPU entity stream.
pub(super) fn prepared_route(
    iris_pack: bool,
    native_pack: bool,
    uploaded: Option<u64>,
    generation: u64,
) -> bool {
    !iris_pack && !native_pack && uploaded == Some(generation)
}

pub(super) fn prepared_instance(
    pose: Mat4,
    origin: DVec3,
    camera: DVec3,
    tint: u32,
    light: u32,
) -> horizon_client::gfx::PreparedModelInstance {
    horizon_client::gfx::PreparedModelInstance::new(
        pose,
        origin,
        camera,
        prepared_tint(tint),
        light,
    )
}

/// A part of a block entity's frame that turns by itself (`BlockEntityDraw::spin`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Spin {
    axis: Vec3,
    pivot: Vec3,
    degrees_per_tick: f32,
    phase: f32,
}

impl Spin {
    /// The turn at animation time `time` (ticks with the partial tick), about
    /// the pivot, in the block's coordinates. Counted in f64: a long session
    /// has more ticks than an f32 holds exactly.
    fn turn(&self, time: f64) -> Mat4 {
        let t = time;
        let degrees =
            (t * f64::from(self.degrees_per_tick) + f64::from(self.phase)).rem_euclid(360.0);
        Mat4::from_translation(self.pivot)
            * Mat4::from_quat(Quat::from_axis_angle(
                self.axis,
                (degrees as f32).to_radians(),
            ))
            * Mat4::from_translation(-self.pivot)
    }
}

/// `vertices`, drawn relative to the block, moved to the camera by `origin`
/// and each part of `spins` (starts relative to `vertices`) turned as it is
/// at animation time `time`, onto `out`.
pub(super) fn place_turning(
    vertices: &[Vertex],
    spins: &[(usize, Option<Spin>)],
    time: f64,
    origin: Vec3,
    out: &mut Vec<Vertex>,
) {
    let mut turn: Option<Mat4> = None;
    let mut next = spins.iter().peekable();
    for (i, v) in vertices.iter().enumerate() {
        while let Some((_, spin)) = next.next_if(|(start, _)| *start <= i) {
            turn = spin.map(|s| s.turn(time));
        }
        let mut v = *v;
        if let Some(m) = turn {
            v.pos = m.transform_point3(Vec3::from_array(v.pos)).to_array();
            // An unshaded face (`w` 0, `shade_from`) keeps its normal for a shader pack: it
            // turns too.
            if gfx::is_native_terrain(v.layer) {
                if let Some(n) = terrain_model_normal(&v) {
                    let n = m.transform_vector3(n);
                    v.glint_uv = [n.x, n.y];
                    v.normal = n.z.to_ne_bytes().map(|b| b as i8);
                }
            } else if v.normal[..3] != [0; 3] {
                let n = Vec3::new(
                    f32::from(v.normal[0]),
                    f32::from(v.normal[1]),
                    f32::from(v.normal[2]),
                );
                let n = m.transform_vector3(n);
                v.normal = [
                    n.x.round().clamp(-127.0, 127.0) as i8,
                    n.y.round().clamp(-127.0, 127.0) as i8,
                    n.z.round().clamp(-127.0, 127.0) as i8,
                    v.normal[3],
                ];
            }
        }
        v.pos = (Vec3::from_array(v.pos) + origin).to_array();
        out.push(v);
    }
}

/// The normal a `terrain_model` vertex is lit by, which it keeps as floats in fields other
/// vertices use otherwise (`draw_model`). `None` for an unshaded one, a fluid, and any other
/// vertex.
pub(super) fn terrain_model_normal(v: &Vertex) -> Option<Vec3> {
    if !gfx::is_native_terrain(v.layer) || v.layer & 0xFFFF == gfx::FLUID_OVERLAY {
        return None;
    }
    let z = f32::from_ne_bytes(v.normal.map(|b| b as u8));
    let normal = Vec3::new(v.glint_uv[0], v.glint_uv[1], z);
    (normal != Vec3::ZERO).then_some(normal)
}

/// `v` moved by `pose`: its position, and its normal turned by `normals`
/// (the pose's inverse transpose, so a nonuniform scale keeps it across the
/// face) and made unit again when it has one.
fn posed_vertex(mut v: Vertex, pose: Mat4, normals: Mat3) -> Vertex {
    v.pos = pose.transform_point3(Vec3::from_array(v.pos)).to_array();
    if v.normal[..3] != [0; 3] {
        let n = Vec3::new(
            f32::from(v.normal[0]),
            f32::from(v.normal[1]),
            f32::from(v.normal[2]),
        );
        let n = (normals * n).normalize_or_zero() * 127.0;
        v.normal = [
            n.x.round().clamp(-127.0, 127.0) as i8,
            n.y.round().clamp(-127.0, 127.0) as i8,
            n.z.round().clamp(-127.0, 127.0) as i8,
            v.normal[3],
        ];
    }
    v
}

thread_local! {
    /// Whether a block entity is being drawn inside another frame now
    /// (`native_draw_block_entity`).
    static NESTED_BLOCK_ENTITY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The one block entity drawn inside another frame: while it lives, another
/// such draw is refused, so a block entity that draws itself ends.
struct NestedBlockEntity;

impl NestedBlockEntity {
    fn enter() -> Option<Self> {
        (!NESTED_BLOCK_ENTITY.replace(true)).then(|| Self)
    }
}

impl Drop for NestedBlockEntity {
    fn drop(&mut self) {
        NESTED_BLOCK_ENTITY.set(false);
    }
}

#[allow(dead_code)]
impl BlockEntityDraw {
    /// A frame drawn from `pose` (relative to the camera), lit by `light` and
    /// `lights`, adding to `vertices`; `block` is where `native_draw_item`'s
    /// owner stands. A mob's frame (`native_render_living_pre`) is made this way.
    pub(super) fn posed(
        partial: f32,
        game_time: i64,
        light: u32,
        block: [i32; 3],
        pose: Mat4,
        lights: (Vec3, Vec3),
        vertices: Vec<Vertex>,
    ) -> Self {
        Self {
            partial,
            entity_transform: None,
            game_time,
            animation: 0.0,
            light,
            block,
            poses: vec![pose],
            lights,
            vertices,
            kept: false,
            spins: Vec::new(),
            prepared: false,
            records: Vec::new(),
            glint: false,
            shade: true,
            shader_lit: false,
            unlit: false,
            model_frame: None,
            hand: false,
            hand_shade: None,
        }
    }

    /// The pipeline slot `shade_hand` named for this hand's default geometry, if any.
    pub(super) fn hand_shade(&self) -> Option<u32> {
        self.hand_shade
    }

    /// Marks this draw as a first-person hand draw (`render_hand`).
    pub(super) fn for_hand(mut self) -> Self {
        self.hand = true;
        self
    }

    #[cfg(test)]
    pub(super) fn vertices_len(&self) -> usize {
        self.vertices.len()
    }

    #[cfg(test)]
    pub(super) fn test_dynamic_textured_quad(
        &mut self,
        kind: horizon_client::hud::dynamic_textures::DynamicRenderTypeKind,
        handle: u32,
        corners: [[f32; 3]; 4],
        uv: [[f32; 2]; 4],
        tint: u32,
    ) -> bool {
        self.dynamic_textured_quad(kind, handle, corners, uv, tint)
    }

    #[cfg(test)]
    pub(super) fn test_set_unlit(&mut self, on: bool) {
        self.unlit = on;
    }

    /// This frame on the client's animation clock (`Game::animation_time`),
    /// which turns its `spin` parts and `animation_time` reads.
    pub(super) fn animated(mut self, time: f64) -> Self {
        self.animation = time;
        self
    }
    /// Quads keep their normals for the shader when another pose turns this draw afterwards.
    pub(super) fn lit_after(mut self, posed_later: bool) -> Self {
        self.shader_lit |= posed_later;
        self
    }
    /// The pose of the entity this draw belongs to, for
    /// `BlockEntityDrawContext::entity_transform`.
    pub(super) fn with_entity_transform(
        mut self,
        entity_transform: Option<mod_api::EntityTransform>,
    ) -> Self {
        self.entity_transform = entity_transform;
        self
    }
    /// An entity layer's frame: `step` takes its first pose to vanilla's model frame of the
    /// entity, for `native_draw_model_frame`.
    pub(super) fn with_model_frame(mut self, step: Option<Mat4>) -> Self {
        self.model_frame = step;
        self
    }
    /// Multiplies the current pose by the step to the entity's model frame (`with_model_frame`):
    /// true. False, with the pose unchanged, when this draw has none.
    fn model_frame(&mut self) -> bool {
        match self.model_frame {
            Some(step) => {
                self.apply(step);
                true
            }
            None => false,
        }
    }
    /// The frame's time on the animation clock (`native_draw_animation_time`).
    pub(super) fn animation(&self) -> f64 {
        self.animation
    }

    fn spinning(&self) -> bool {
        self.spins.last().is_some_and(|(_, spin)| spin.is_some())
    }

    /// Record a prepared copy at the current vertex, unless this draw is CPU-only, spinning,
    /// glinting, unlit or unshaded. Prepared copies are shaded by their normals.
    fn defer_model(&mut self, slot: u32, generation: u64, tint: u32) -> bool {
        if !self.prepared || self.spinning() || self.glint || self.unlit || !self.shade {
            return false;
        }
        self.records.push(PreparedRecord {
            at: self.vertices.len(),
            slot,
            generation,
            pose: self.pose(),
            tint,
            light: self.light,
        });
        true
    }

    fn bake_recorded(&mut self, slots: &[Option<Vec<super::minecarts::PreparedModelFace>>]) {
        while let Some(record) = self.records.pop() {
            let Some(faces) = slots.get(record.slot as usize).and_then(Option::as_deref) else {
                continue;
            };
            let mut extra = Vec::new();
            super::minecarts::emit_model_faces(
                faces.iter().copied().map(|face| (face, record.light)),
                record.pose,
                true,
                |index| (index >= 0).then_some(record.tint & 0xFF_FFFF),
                &mut extra,
            );
            super::minecarts::scale_tint_alpha(&mut extra, faces, record.tint);
            let count = extra.len();
            for (at, _) in &mut self.spins {
                if *at >= record.at {
                    *at += count;
                }
            }
            self.vertices.splice(record.at..record.at, extra);
        }
    }

    fn push_instances(
        &mut self,
        origin: DVec3,
        camera: DVec3,
        out: &mut Vec<horizon_client::gfx::PreparedModelDraw>,
    ) {
        out.extend(
            self.records
                .drain(..)
                .map(|record| horizon_client::gfx::PreparedModelDraw {
                    cpu_vertices: record.at as u32,
                    generation: record.generation,
                    slot: record.slot,
                    instance: {
                        let mut instance = prepared_instance(
                            record.pose,
                            origin,
                            camera,
                            record.tint,
                            record.light,
                        );
                        instance.tint[3] = (record.tint >> 24) as f32 / 255.0;
                        instance
                    },
                }),
        );
    }
    /// The vertices drawn, with those it was made with first.
    pub(super) fn into_vertices(mut self) -> Vec<Vertex> {
        super::draw_boundary::truncate(&mut self.vertices, super::draw_boundary::MAX_DRAW_VERTICES);
        self.vertices
    }
    /// The vertices drawn and where its turning parts start in them (`spin`).
    pub(super) fn into_turning(mut self) -> (Vec<Vertex>, Vec<(usize, Option<Spin>)>) {
        super::draw_boundary::truncate(&mut self.vertices, super::draw_boundary::MAX_DRAW_VERTICES);
        self.spins.retain(|(at, _)| *at <= self.vertices.len());
        (self.vertices, self.spins)
    }
    /// `PoseStack.pushPose`: `pop` comes back to the pose as it is now.
    pub(super) fn push(&mut self) {
        let pose = self.pose();
        self.poses.push(pose);
    }
    /// `PoseStack.popPose`; the block's own pose is never popped.
    pub(super) fn pop(&mut self) {
        if self.poses.len() > 1 {
            self.poses.pop();
        }
    }
    /// Moves what is drawn next by `by`, in blocks.
    fn translate(&mut self, by: [f32; 3]) {
        self.apply(Mat4::from_translation(Vec3::from_array(by)));
    }
    /// Turns what is drawn next by `degrees` about `axis` (counterclockwise
    /// seen from the axis' positive end, as `Axis.rotationDegrees`) through
    /// `pivot`, in blocks from the pose's origin: `[0.5; 3]` is the block's centre.
    fn rotate_about(&mut self, axis: [f32; 3], degrees: f32, pivot: [f32; 3]) {
        let axis = Vec3::from_array(axis).normalize_or(Vec3::Y);
        let pivot = Vec3::from_array(pivot);
        self.apply(
            Mat4::from_translation(pivot)
                * Mat4::from_quat(Quat::from_axis_angle(axis, degrees.to_radians()))
                * Mat4::from_translation(-pivot),
        );
    }
    /// Scales what is drawn next by `by` about the pose's origin.
    fn scale(&mut self, by: [f32; 3]) {
        self.apply(Mat4::from_scale(Vec3::from_array(by)));
    }
    /// Keeps what this call drew: the block is drawn the same again, with neither
    /// `native_block_entity_submit` nor `native_block_entity_render_bounding_box` called, until its
    /// dimension, state, block entity (what the server sent), light, font glyph cache, or resource
    /// packs/renderer atlas change, the world is left, or it goes undrawn for `KEPT_FOR` (100) game
    /// ticks (or game time jumps backwards) and is swept. Call it only when what you drew reads
    /// none of `partial`, `game_time`, the blocks around it or anything else of yours, and moves
    /// nothing by itself but through `spin`: an idle machine, or a shaft turning at a steady speed,
    /// not one whose speed changes from frame to frame. Kept geometry stands still: an enchanted
    /// item's glint, and an item drawn with `native_draw_item` whose model reads the time (a clock,
    /// a compass), stop where they were.
    fn keep(&mut self) {
        self.kept = true;
    }
    /// What is drawn next turns by itself: `degrees_per_tick` degrees each
    /// tick of this client's animation clock (`animation`; a shaft at `rpm`
    /// turns `rpm * 0.3`, as Create's do), about `axis` through `pivot`, both
    /// in blocks from the block's corner whatever the pose, counterclockwise
    /// seen from the axis' positive end. The angle is `animation *
    /// degrees_per_tick + phase`. The clock is the client's own
    /// (`Game::animation_time`), not the game time, which a server's time
    /// updates set back: so a part turns smoothly. Draw the part at rest; the
    /// game turns it each frame. With `keep` it goes on turning with no call
    /// of `native_block_entity_submit` until what it was drawn with changes.
    /// With a new speed, pass `old_angle - animation * new_speed` as the
    /// phase, or it jumps. Quads drawn while it is active are lit where they
    /// turn to (`quad`). Until `still` or the next `spin`. A block entity's
    /// frame only: a mob's (`native_render_living_pre`) draws it at rest. API
    /// @API:spinning_geometry@.
    pub fn spin(&mut self, axis: [f32; 3], pivot: [f32; 3], degrees_per_tick: f32, phase: f32) {
        let spin = Spin {
            axis: Vec3::from_array(axis).normalize_or(Vec3::Y),
            pivot: Vec3::from_array(pivot),
            degrees_per_tick: if degrees_per_tick.is_finite() {
                degrees_per_tick
            } else {
                0.0
            },
            phase: if phase.is_finite() { phase } else { 0.0 },
        };
        self.spins.push((self.vertices.len(), Some(spin)));
    }
    /// What is drawn next stands still again, after `spin`.
    /// API @API:spinning_geometry@.
    pub fn still(&mut self) {
        self.spins.push((self.vertices.len(), None));
    }
    pub(super) fn apply(&mut self, m: Mat4) {
        if let Some(pose) = self.poses.last_mut() {
            *pose *= m;
        }
    }
    pub(super) fn pose(&self) -> Mat4 {
        self.poses.last().copied().unwrap_or(Mat4::IDENTITY)
    }
    /// A frame for a block entity drawn inside this one
    /// (`native_draw_block_entity`): this frame's clocks, light and block, at
    /// the block's corner with no pose, CPU vertices only.
    fn nested(&self) -> Self {
        let mut inner = Self::posed(
            self.partial,
            self.game_time,
            self.light,
            self.block,
            Mat4::IDENTITY,
            self.lights,
            Vec::new(),
        )
        .animated(self.animation);
        // The outer frame's glint is this frame's starting glint, as a direct
        // draw's would be: the helpers that glint (quad, cube, block, model)
        // mark their own vertices, so text, item and fluid overlays keep
        // theirs. Its quads keep their normals (`shader_lit`): this frame's
        // pose turns them afterwards.
        inner.glint = self.glint;
        inner.shader_lit = true;
        inner
    }
    /// Adds `vertices`, drawn at the block's corner with no pose, under the
    /// current pose: positions moved, normals turned with them, and a quad
    /// that is not finite under the pose left out. How many were added.
    fn append_posed(&mut self, vertices: &[Vertex]) -> usize {
        let pose = self.pose();
        // Normals take the inverse transpose, so a nonuniform scale keeps
        // them across their faces; a singular pose has none and falls back
        // to the pose itself, as rotations and uniform scales are unchanged
        // by either.
        let linear = Mat3::from_mat4(pose);
        let inverse_transpose = linear.inverse().transpose();
        let normals = if inverse_transpose.is_finite() {
            inverse_transpose
        } else {
            linear
        };
        let room = super::draw_boundary::MAX_DRAW_VERTICES.saturating_sub(self.vertices.len());
        // whole quads only
        let take = vertices.len().min(room) / 4 * 4;
        let start = self.vertices.len();
        for quad in vertices[..take].as_chunks::<4>().0 {
            let posed: [Vertex; 4] = std::array::from_fn(|i| posed_vertex(quad[i], pose, normals));
            if posed.iter().all(|v| v.pos.iter().all(|c| c.is_finite())) {
                self.vertices.extend(posed);
            }
        }
        self.vertices.len() - start
    }
    /// Adds a mob's `vertices`, drawn around its feet, under the current pose
    /// (`native_draw_living`). Refused, with nothing added, when they don't all fit or that pose
    /// takes some of them out of all numbers.
    pub(super) fn append_living(&mut self, vertices: &[Vertex]) -> Result<(), LivingDrawError> {
        let room = super::draw_boundary::MAX_DRAW_VERTICES.saturating_sub(self.vertices.len());
        if vertices.len() > room {
            return Err(LivingDrawError::CapacityExceeded);
        }
        let start = self.vertices.len();
        if self.append_posed(vertices) < vertices.len() {
            self.vertices.truncate(start);
            return Err(LivingDrawError::BadPose);
        }
        self.shade_from(start);
        self.unlit_from(start);
        Ok(())
    }
    pub(super) fn vertices_mut(&mut self) -> &mut Vec<Vertex> {
        &mut self.vertices
    }
    /// The light the helpers draw with (`native_draw_light`).
    pub(super) fn light(&self) -> u32 {
        self.light
    }
    /// The vertices from `start` on show the enchanted armour glint when it is on
    /// (`native_draw_set_glint`): `ARMOR_GLINT` at their own texture coordinates, as
    /// `armorCutoutNoCullGlint` draws over a model on its atlas.
    pub(super) fn glint_from(&mut self, start: usize) {
        self.model_overlay_from(start, false);
    }
    /// Only the faces just submitted get this draw's overlay. Both effects share the low
    /// 16 bits, so a glinting model needs the hurt variant of the armour glint.
    pub(super) fn model_overlay_from(&mut self, start: usize, hurt: bool) {
        let overlay = match (hurt, self.glint) {
            (false, false) => return,
            (true, false) => horizon_client::overlay::living(0.0, true),
            (false, true) => horizon_client::mobs::render::ARMOR_GLINT,
            (true, true) => horizon_client::overlay::HURT_ARMOR_GLINT,
        };
        for v in self.vertices.iter_mut().skip(start) {
            v.layer = (v.layer & !0xFFFF) | overlay;
            if self.glint {
                v.glint_uv = v.uv;
            }
        }
    }
    /// The vertices from `start` on are lit as text is when shading is off
    /// (`native_draw_set_shade`): a normal the entity shader shades by (`normal.w` of magnitude
    /// 64 or more) no longer shades, and a face culled from behind stays culled (`w` 1). The
    /// normal itself stays, for a shader pack's lighting.
    fn shade_from(&mut self, start: usize) {
        if self.shade || self.unlit {
            return;
        }
        for v in self.vertices.iter_mut().skip(start) {
            v.normal[3] = match v.normal[3] {
                // -126 shades and culls (`entityCutoutCull`); -127 and 127 shade both sides.
                -126..=-64 => 1,
                64..=127 | -128..=-127 => 0,
                w => w,
            };
        }
    }
    /// The vertices from `start` on are full bright with no directional shading when unlit is on
    /// (`native_draw_unlit`), as vanilla's `eyes` render type draws (`EMISSIVE`,
    /// `NO_CARDINAL_LIGHTING`): full light, and a normal the shader shades by is dropped, so the
    /// colour is the tint alone. A face's back-culling mark stays: a baked one (a small `w`) as
    /// it is, and a shaded culled face (`SHADED_CULL_W`: the decorated pot, the bat) becomes the
    /// baked `CULL_BACK`, which culls without shading.
    fn unlit_from(&mut self, start: usize) {
        if !self.unlit {
            return;
        }
        for v in self.vertices.iter_mut().skip(start) {
            v.light = horizon_client::mobs::render::FULL_BRIGHT;
            if v.normal[3] == horizon_client::mesher::SHADED_CULL_W {
                v.normal = horizon_client::mesher::CULL_BACK;
            } else if v.normal[3].unsigned_abs() >= 64 {
                v.normal = [0; 4];
            }
        }
    }
    /// A quad of `corners` (blocks, under the pose) with unit UVs, shaded as
    /// vanilla's block entity models are (`Lighting`'s two lights), or by none when unlit.
    pub(super) fn quad(
        &mut self,
        corners: [[f32; 3]; 4],
        uv: [[f32; 2]; 4],
        sprite: Rect,
        tint: u32,
    ) {
        let pose = self.pose();
        let at = corners.map(|c| pose.transform_point3(Vec3::from_array(c)));
        if !super::draw_boundary::quad_allowed(
            at.map(|p| p.to_array()),
            uv,
            self.vertices.len(),
            super::draw_boundary::MAX_DRAW_VERTICES,
        ) {
            return;
        }
        let normal = (at[1] - at[0]).cross(at[2] - at[0]).normalize_or_zero();
        let normal = if normal == Vec3::ZERO {
            (at[2] - at[1]).cross(at[3] - at[1]).normalize_or(Vec3::Y)
        } else {
            normal
        };
        // A turning part is lit where it turns to (`place_turning` turns the
        // normal, the shader lights it, as `draw_block`'s faces are lit), and
        // so is a nested draw's (`shader_lit`): the outer pose turns its
        // normals afterwards. A part standing still keeps its light in its
        // colour.
        let light = if self.unlit {
            horizon_client::mobs::render::FULL_BRIGHT
        } else {
            self.light
        };
        let (color, normal) = if self.unlit {
            (shaded(tint, 1.0), [0; 4])
        } else if self.spinning() || self.shader_lit {
            let n = (normal * 127.0).round();
            (
                shaded(tint, 1.0),
                [
                    n.x as i8,
                    n.y as i8,
                    n.z as i8,
                    if self.shade { 127 } else { 0 },
                ],
            )
        } else if !self.shade {
            (shaded(tint, 1.0), [0; 4])
        } else {
            (shaded(tint, diffuse(normal, self.lights)), [0; 4])
        };
        for (p, uv) in at.into_iter().zip(uv) {
            self.vertices.push(Vertex {
                pos: p.to_array(),
                uv: [
                    sprite.u0 + (sprite.u1 - sprite.u0) * uv[0],
                    sprite.v0 + (sprite.v1 - sprite.v0) * uv[1],
                ],
                layer: 0,
                color,
                light,
                normal,
                glint_uv: [0.0, 0.0],
            });
        }
    }

    /// Draws a unit-UV quad sampling a live standalone dynamic GPU texture `handle` under `kind`.
    fn dynamic_textured_quad(
        &mut self,
        kind: horizon_client::hud::dynamic_textures::DynamicRenderTypeKind,
        handle: u32,
        corners: [[f32; 3]; 4],
        uv: [[f32; 2]; 4],
        tint: u32,
    ) -> bool {
        if self.hand {
            return false;
        }
        if corners.iter().any(|c| c.iter().any(|v| !v.is_finite()))
            || uv.iter().any(|u| u.iter().any(|v| !v.is_finite()))
        {
            return false;
        }
        let pose = self.pose();
        let at = corners.map(|c| pose.transform_point3(Vec3::from_array(c)));
        if !super::draw_boundary::quad_allowed(
            at.map(|p| p.to_array()),
            uv,
            self.vertices.len(),
            super::draw_boundary::MAX_DRAW_VERTICES,
        ) {
            return false;
        }
        let normal = (at[1] - at[0]).cross(at[2] - at[0]).normalize_or_zero();
        let normal = if normal == Vec3::ZERO {
            (at[2] - at[1]).cross(at[3] - at[1]).normalize_or(Vec3::Y)
        } else {
            normal
        };
        let light = if self.unlit {
            horizon_client::mobs::render::FULL_BRIGHT
        } else {
            self.light
        };
        let (color, mut normal_bytes) = if self.unlit {
            (shaded(tint, 1.0), [0; 4])
        } else if self.spinning() || self.shader_lit {
            let n = (normal * 127.0).round();
            (shaded(tint, 1.0), [n.x as i8, n.y as i8, n.z as i8, 127])
        } else {
            (shaded(tint, diffuse(normal, self.lights)), [0; 4])
        };
        let layer = match kind {
            horizon_client::hud::dynamic_textures::DynamicRenderTypeKind::EntitySolid
            | horizon_client::hud::dynamic_textures::DynamicRenderTypeKind::EntityCutout => {
                normal_bytes = horizon_client::mesher::cull_back(normal_bytes);
                horizon_client::gfx::DYNAMIC_OPAQUE_OVERLAY
            }
            horizon_client::hud::dynamic_textures::DynamicRenderTypeKind::EntityTranslucent => {
                horizon_client::gfx::DYNAMIC_TRANSLUCENT_OVERLAY
            }
        };
        let glint_uv = horizon_client::gfx::encode_dynamic_texture_handle(handle);
        for (p, uv) in at.into_iter().zip(uv) {
            self.vertices.push(Vertex {
                pos: p.to_array(),
                uv,
                layer,
                color,
                light,
                normal: normal_bytes,
                glint_uv,
            });
        }
        true
    }
}

/// 0xRRGGBB `tint` times `brightness`, as an opaque vertex colour.
fn shaded(tint: u32, brightness: f32) -> u32 {
    let c = |shift: u32| (((tint >> shift) & 255) as f32 * brightness) as u32;
    0xFF00_0000 | c(0) << 16 | c(8) << 8 | c(16)
}

include!("native_block_entity_draw/kept.rs");
include!("native_block_entity_draw/native_ops.rs");

#[cfg(test)]
#[path = "native_block_entity_draw/tests.rs"]
mod tests;
