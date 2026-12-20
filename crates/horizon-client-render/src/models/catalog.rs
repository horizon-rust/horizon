//! Bind prepared registry states to model choices; bake each transformed model
//! once and share its geometry across positions. Resource failure recovery and
//! resource-pack reloads remain separate work.
pub(super) mod baking_result;

use crate::{Result, sprites::Sprites};
use horizon_assets::{
    bake::{BlockModelTransform, ModelQuad, RenderType, bake_block_model},
    blockstate::{
        BlockStateDefinition, BlockStateFile, Variant, VariantSet,
        bind::{Properties, PropertySchema, PropertyValues, SelectedModels},
        choice::CompiledChoices,
    },
    model::Direction,
};
use horizon_core::interned_table::{Interned, InternedTable};
use horizon_core::{
    position::BlockPos,
    random::{LegacyRandom, position_seed},
};
use horizon_world::{
    chunk::BlockState,
    registry::{BlockRegistry, BlockStateId},
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    sync::OnceLock,
};

/// `prepareQuadShape`: the quad's bounds, whether it is partial (smaller than
/// the block face) and whether it is cubic (flush with the block boundary, or
/// flat on a full collision shape). A function of the quad's positions and the
/// block's `isCollisionShapeFullBlock` only, so it is baked per face, once for
/// each.
#[derive(Clone, Copy)]
pub struct QuadShape {
    /// The quad's bounds by face index (`mesher::lighting`'s `SizeInfo`
    /// order: down, up, north, south, west, east), and `1.0 - the bound`.
    pub bounds: [f32; 12],
    pub partial: bool,
    pub cubic: bool,
}
impl QuadShape {
    pub fn new(positions: &[[f32; 3]; 4], face: Direction, full: bool) -> Self {
        // `SizeInfo` indices into the face shape.
        const DOWN: usize = 0;
        const UP: usize = 1;
        const NORTH: usize = 2;
        const SOUTH: usize = 3;
        const WEST: usize = 4;
        const EAST: usize = 5;
        let (mut min, mut max) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
        for p in positions {
            for i in 0..3 {
                min[i] = min[i].min(p[i]);
                max[i] = max[i].max(p[i]);
            }
        }
        let mut bounds = [0f32; 12];
        for (index, value) in [
            (WEST, min[0]),
            (EAST, max[0]),
            (DOWN, min[1]),
            (UP, max[1]),
            (NORTH, min[2]),
            (SOUTH, max[2]),
        ] {
            bounds[index] = value;
            bounds[index + 6] = 1.0 - value;
        }
        let (lo, hi) = (1.0e-4f32, 0.9999f32);
        let partial =
            |a: usize, b: usize| min[a] >= lo || min[b] >= lo || max[a] <= hi || max[b] <= hi;
        let (partial, cubic) = match face {
            Direction::Down => (partial(0, 2), min[1] == max[1] && (min[1] < lo || full)),
            Direction::Up => (partial(0, 2), min[1] == max[1] && (max[1] > hi || full)),
            Direction::North => (partial(0, 1), min[2] == max[2] && (min[2] < lo || full)),
            Direction::South => (partial(0, 1), min[2] == max[2] && (max[2] > hi || full)),
            Direction::West => (partial(1, 2), min[0] == max[0] && (min[0] < lo || full)),
            Direction::East => (partial(1, 2), min[0] == max[0] && (max[0] > hi || full)),
        };
        QuadShape {
            bounds,
            partial,
            cubic,
        }
    }
}
pub struct BakedFace {
    pub quad: ModelQuad,
    pub layer: u32,
    /// The texels under the quad's UVs are all opaque (`SpriteContents.computeTransparency`):
    /// drawn in the solid layer without an alpha test.
    pub opaque: bool,
    /// Fractional alpha: drawn in the sorted translucent pass.
    pub translucent: bool,
    /// The Fusion connecting texture rule its sprite joins by ([`crate::fusion`]), plus one:
    /// two bytes, within the padding every face already has.
    pub fusion: Option<std::num::NonZeroU16>,
    /// `prepareQuadShape` of the quad, indexed by the block's `full` flag: the
    /// mesher would otherwise recompute it for every face of every block.
    pub shape: PackedShape,
    /// The quad's own UVs in `TerrainVertex` fixed point, which the mesh
    /// otherwise recomputes for every face of every block.
    pub uv_fixed: [[u16; 2]; 4],
}
impl BakedFace {
    pub fn new(
        quad: ModelQuad,
        layer: u32,
        opaque: bool,
        translucent: bool,
        fusion: Option<std::num::NonZeroU16>,
    ) -> Self {
        let shape = PackedShape::new([false, true].map(|full| QuadShape::new(&quad.positions, quad.facing, full)));
        let uv_fixed = crate::mesher::baked_uv(quad.uv);
        Self {
            quad,
            layer,
            opaque,
            translucent,
            fusion,
            shape,
            uv_fixed,
        }
    }
    /// The quad's [`QuadShape`] for a block that is `full` or not.
    #[inline]
    pub fn shape(&self, full: bool) -> QuadShape {
        self.shape.get(full)
    }
}
/// The two [`QuadShape`]s of a face (non-full and full block), which differ only in `cubic`:
/// the bounds' six values and the `1.0 - bound` mirrors are rebuilt on read, so a face holds 28
/// bytes where the pair took 104.
#[derive(Clone, Copy)]
pub struct PackedShape {
    bounds: [f32; 6],
    partial: bool,
    cubic: [bool; 2],
}
impl PackedShape {
    fn new(shapes: [QuadShape; 2]) -> Self {
        debug_assert_eq!(shapes[0].partial, shapes[1].partial);
        debug_assert_eq!(shapes[0].bounds, shapes[1].bounds);
        Self {
            bounds: std::array::from_fn(|i| shapes[0].bounds[i]),
            partial: shapes[0].partial,
            cubic: [shapes[0].cubic, shapes[1].cubic],
        }
    }
    #[inline]
    fn get(&self, full: bool) -> QuadShape {
        let mut bounds = [0f32; 12];
        for (i, value) in self.bounds.into_iter().enumerate() {
            bounds[i] = value;
            bounds[i + 6] = 1.0 - value;
        }
        QuadShape {
            bounds,
            partial: self.partial,
            cubic: self.cubic[usize::from(full)],
        }
    }
}
pub struct BakedModel {
    pub ambient_occlusion: bool,
    /// The model's particle slot also exists for models without block faces.
    pub particle: Option<u32>,
    pub faces: Vec<BakedFace>,
    pub cube: Option<[super::cube::CubeStyle; 6]>,
}
/// Compact 1-byte summary of a [`BakedModel`]'s face cull directions.
///
/// Bit layout:
/// - bits `0..6`: `cull_mask`, bit `d` set if any face has `quad.cull == Some(d)`
/// - bit `6`: `has_uncullable`, set if any face has `quad.cull.is_none()`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CullFlags(u8);
impl CullFlags {
    const CULL_MASK_BITS: u8 = 0b0011_1111;
    const HAS_UNCULLABLE_BIT: u8 = 1 << 6;

    /// Empty model flags (no culled faces and no uncullable faces).
    pub const EMPTY: Self = Self(0);

    /// Computes the cull flags for a slice of baked faces.
    pub fn from_faces(faces: &[BakedFace]) -> Self {
        let mut bits = 0u8;
        for face in faces {
            match face.quad.cull {
                Some(d) => bits |= 1u8 << (d as u8),
                None => bits |= Self::HAS_UNCULLABLE_BIT,
            }
        }
        Self(bits)
    }

    /// Bitmask of `face.quad.cull` directions present (`1 << (d as u8)`).
    #[inline]
    pub const fn cull_mask(self) -> u8 {
        self.0 & Self::CULL_MASK_BITS
    }

    /// Whether any face has `face.quad.cull.is_none()`.
    #[inline]
    pub const fn has_uncullable(self) -> bool {
        self.0 & Self::HAS_UNCULLABLE_BIT != 0
    }

    /// Combines the cull flags of two models (e.g. multipart parts).
    #[inline]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}
const _: () = {
    assert!((Direction::Down as u8) < 6);
    assert!((Direction::Up as u8) < 6);
    assert!((Direction::North as u8) < 6);
    assert!((Direction::South as u8) < 6);
    assert!((Direction::West as u8) < 6);
    assert!((Direction::East as u8) < 6);
};
type VariantKey = (String, [u8; 3], bool);
/// What a block state binds to: its definition's index and the models it selects.
#[derive(Clone, Debug)]
struct Bound(Option<(usize, SelectedModels)>);
impl Interned for Bound {
    type Key = Option<(usize, std::result::Result<usize, Vec<usize>>)>;
    fn key(&self) -> Self::Key {
        self.0.as_ref().map(|(definition, selected)| {
            (
                *definition,
                match selected {
                    SelectedModels::Variant(model) => Ok(*model),
                    SelectedModels::Multipart(models) => Err(models.clone()),
                },
            )
        })
    }
}
/// Empty by default: no state has a model (a dedicated server, which draws
/// nothing).
#[derive(Default)]
pub struct StateModels {
    /// Each definition's choices, a variant standing as its index in `baked`.
    choices: Vec<CompiledChoices<u32>>,
    /// All baked alternatives per definition, invalidated before mutable model access.
    bounds: OnceLock<Vec<Option<[[f32; 3]; 2]>>>,
    /// Precomputed cull flags per `baked` slot, invalidated before mutable model access.
    cull_flags: OnceLock<Vec<CullFlags>>,
    /// By state id: its definition in `choices` and the models it selects.
    /// A state's definition in `choices` and the models it selects, if it is bound: a row per
    /// distinct pair (a block's states mostly select alike), a `u32` per state.
    states: InternedTable<Bound>,
    single_models: Vec<Option<u32>>,
    /// Every transformed model once, with the variant it was baked from. A block state's model
    /// is baked on the first read ([`Self::slot_model`]); the standalone ones are baked at once.
    baked: Vec<(Variant, OnceLock<Box<BakedModel>>)>,
    /// What bakes the block states' models on demand, for the first `summaries.len()` slots.
    lazy: Option<LazyBake>,
    /// Standalone models by id: their index in `baked`.
    standalone: BTreeMap<String, u32>,
}
/// Set on a face's entry in [`BakedSummary::faces`] when its texels are all opaque.
const FACE_OPAQUE: u32 = 1 << 31;
/// Set on a face's entry in [`BakedSummary::faces`] when it is drawn in the translucent pass.
const FACE_TRANSLUCENT: u32 = 1 << 30;
/// What is left of a block state's baked model once its faces are dropped: enough to answer the
/// questions asked of every model at once (cull flags, render bounds, particle) and to bake the
/// same faces again on demand. The layers and transparency are the first bake's, which read the
/// sprites' pixels, long gone by then.
struct BakedSummary {
    ambient_occlusion: bool,
    particle: Option<u32>,
    cube: Option<[super::cube::CubeStyle; 6]>,
    cull: CullFlags,
    /// The envelope of the faces' positions, and whether all of them are finite.
    bounds: ([f32; 3], [f32; 3], bool),
    /// Each face's sprite layer, with [`FACE_OPAQUE`] and [`FACE_TRANSLUCENT`].
    faces: Box<[u32]>,
}
impl BakedSummary {
    fn new(model: &BakedModel) -> Self {
        let (lo, hi, valid) = face_bounds(&model.faces);
        Self {
            ambient_occlusion: model.ambient_occlusion,
            particle: model.particle,
            cube: model.cube,
            cull: CullFlags::from_faces(&model.faces),
            bounds: (lo.to_array(), hi.to_array(), valid),
            faces: model
                .faces
                .iter()
                .map(|face| {
                    face.layer
                        | if face.opaque { FACE_OPAQUE } else { 0 }
                        | if face.translucent { FACE_TRANSLUCENT } else { 0 }
                })
                .collect(),
        }
    }
}
/// The envelope of the faces' positions, and whether every position is finite.
fn face_bounds(faces: &[BakedFace]) -> (glam::Vec3, glam::Vec3, bool) {
    let mut lo = glam::Vec3::splat(f32::INFINITY);
    let mut hi = glam::Vec3::splat(f32::NEG_INFINITY);
    let mut valid = true;
    for face in faces {
        for p in face.quad.positions {
            let p = glam::Vec3::from_array(p);
            valid &= p.is_finite();
            lo = lo.min(p);
            hi = hi.max(p);
        }
    }
    (lo, hi, valid)
}
/// The model files the block states' variants were baked from, kept to bake a variant again
/// the first time something draws it: a pack's 130 thousand variants bake to a gigabyte of
/// faces, of which a world shows a few thousand.
struct LazyBake {
    library: horizon_assets::resolve::ModelLibrary,
    /// By slot.
    summaries: Vec<BakedSummary>,
}
impl LazyBake {
    /// The model of `variant` with the faces its summary recorded: the same quads in the same
    /// order the first bake made them.
    fn bake(&self, variant: &Variant, summary: &BakedSummary) -> BakedModel {
        let model = self
            .library
            .resolve(&variant.model)
            .or_else(|_| self.library.resolve(horizon_assets::resolve::MISSING_MODEL))
            .expect("a model that resolved once resolves again");
        let quads = bake_block_model(
            &model,
            BlockModelTransform::new(variant.rotations, variant.uv_lock),
        )
        .expect("a model that baked once bakes again");
        assert_eq!(quads.len(), summary.faces.len(), "{} bakes the same", variant.model);
        let faces = quads
            .into_iter()
            .zip(summary.faces.iter())
            .map(|(quad, packed)| {
                BakedFace::new(
                    quad,
                    packed & !(FACE_OPAQUE | FACE_TRANSLUCENT),
                    packed & FACE_OPAQUE != 0,
                    packed & FACE_TRANSLUCENT != 0,
                    None,
                )
            })
            .collect();
        BakedModel {
            ambient_occlusion: summary.ambient_occlusion,
            particle: summary.particle,
            faces,
            cube: summary.cube,
        }
    }
}
/// A cell holding `model`, for a slot baked at once.
fn filled(model: BakedModel) -> OnceLock<Box<BakedModel>> {
    let cell = OnceLock::new();
    let _ = cell.set(Box::new(model));
    cell
}
fn key(variant: &Variant) -> VariantKey {
    (variant.model.clone(), variant.rotations, variant.uv_lock)
}
/// Bakes model `name` of `library`, turned and UV-locked as a variant says.
fn bake_variant(
    sprites: &mut Sprites,
    library: &horizon_assets::resolve::ModelLibrary,
    name: &str,
    turns: [u8; 3],
    lock: bool,
) -> Result<BakedModel> {
    bake_resolved(sprites, &library.resolve(name)?, turns, lock)
}
/// Bakes a resolved `model`, turned and UV-locked as a variant says.
fn bake_resolved(
    sprites: &mut Sprites,
    model: &horizon_assets::resolve::ResolvedCuboidModel,
    turns: [u8; 3],
    lock: bool,
) -> Result<BakedModel> {
    let ahead = prebake_variant(model, turns, lock);
    finish_variant(sprites, model.ambient_occlusion, ahead)
}

/// A face's shape and fixed-point UVs, functions of its quad alone.
fn face_parts(quad: &ModelQuad) -> (PackedShape, [[u16; 2]; 4]) {
    let shape = PackedShape::new(
        [false, true].map(|full| QuadShape::new(&quad.positions, quad.facing, full)),
    );
    (shape, crate::mesher::baked_uv(quad.uv))
}

/// What baking a variant takes from its model and nothing from the sprites: the name of its
/// particle sprite, and its quads with what a face derives from them. Errors are kept as the
/// text they print, to move between threads.
struct Prebaked {
    particle: std::result::Result<Option<String>, String>,
    quads: std::result::Result<Vec<(ModelQuad, (PackedShape, [[u16; 2]; 4]))>, String>,
}

fn prebake_variant(
    model: &horizon_assets::resolve::ResolvedCuboidModel,
    turns: [u8; 3],
    lock: bool,
) -> Prebaked {
    Prebaked {
        particle: model
            .material("particle")
            .map(|material| material.map(|material| material.sprite.clone()))
            .map_err(|e| e.to_string()),
        quads: bake_block_model(model, BlockModelTransform::new(turns, lock))
            .map(|quads| {
                quads
                    .into_iter()
                    .map(|quad| {
                        let parts = face_parts(&quad);
                        (quad, parts)
                    })
                    .collect()
            })
            .map_err(|e| e.to_string()),
    }
}

/// The rest of [`bake_resolved`]: the sprites a prebaked variant names enter `sprites` in the
/// order its quads give them, the first its particle's.
fn finish_variant(
    sprites: &mut Sprites,
    ambient_occlusion: bool,
    ahead: Prebaked,
) -> Result<BakedModel> {
    let particle = ahead
        .particle?
        .map(|sprite| sprites.insert(&sprite))
        .transpose()?;
    let faces: Vec<BakedFace> = ahead
        .quads?
        .into_iter()
        .map(|(quad, (shape, uv_fixed))| {
            let layer = sprites.insert(&quad.material.sprite)?;
            let (translucent, opaque) = face_transparency(sprites, &quad, layer);
            Ok(BakedFace {
                quad,
                layer,
                opaque,
                translucent,
                fusion: None,
                shape,
                uv_fixed,
            })
        })
        .collect::<Result<_>>()?;
    let cube = super::cube::cube_styles(&faces);
    Ok(BakedModel {
        ambient_occlusion,
        particle,
        faces,
        cube,
    })
}

/// The textures `name`'s model names (the missing model's when it does not resolve, as its
/// bake will), for decoding them ahead of the bake.
fn texture_names(library: &horizon_assets::resolve::ModelLibrary, name: &str) -> Vec<String> {
    match library
        .resolve(name)
        .or_else(|_| library.resolve(horizon_assets::resolve::MISSING_MODEL))
    {
        Ok(model) => model
            .textures
            .values()
            .map(|material| material.sprite.clone())
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// Whether variants bake on every thread ahead of entering their sprites; `HORIZON_BAKE_SERIAL`
/// bakes them one after the other, as before.
fn bake_in_parallel() -> bool {
    horizon_threads::worker_count() > 1
        && !SERIAL_BAKE.load(std::sync::atomic::Ordering::Relaxed)
        && std::env::var_os("HORIZON_BAKE_SERIAL").is_none()
}

/// Bakes serially whatever the environment says: for a test that compares the two.
static SERIAL_BAKE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Variants prebaked at once (about), whose quads are held until their sprites are entered.
const PREBAKE_BATCH: usize = 2048;

type BakedSlots = Vec<(Variant, OnceLock<Box<BakedModel>>)>;

/// Bakes each of `variants` (sorted, so the runs of one model are together) in order: its
/// sprites enter `sprites` in that order, and a summary of its model is left behind. With
/// `parallel` the models resolve and bake their quads on every thread a batch at a time; the
/// sprites, their transparency and the summaries are the order's, so the result is the one a
/// serial bake makes.
fn bake_variants(
    sprites: &mut Sprites,
    library: &horizon_assets::resolve::ModelLibrary,
    variants: Vec<VariantKey>,
    parallel: bool,
    batch_size: usize,
) -> Result<(BakedSlots, Vec<BakedSummary>, BTreeMap<VariantKey, u32>)> {
    let mut baked = Vec::with_capacity(variants.len());
    let mut summaries = Vec::with_capacity(variants.len());
    let mut index = BTreeMap::new();
    // The runs of one model name, in batches of about `batch_size` variants.
    let mut runs: Vec<std::ops::Range<usize>> = Vec::new();
    for (i, (name, ..)) in variants.iter().enumerate() {
        match runs.last_mut() {
            Some(run) if variants[run.start].0 == *name => run.end = i + 1,
            _ => runs.push(i..i + 1),
        }
    }
    let mut batches: Vec<&[std::ops::Range<usize>]> = Vec::new();
    let mut from = 0;
    let mut size = 0;
    for (n, run) in runs.iter().enumerate() {
        size += run.len();
        if size >= batch_size {
            batches.push(&runs[from..=n]);
            from = n + 1;
            size = 0;
        }
    }
    if from < runs.len() {
        batches.push(&runs[from..]);
    }
    for batch in batches {
        let prebake = |run: &std::ops::Range<usize>| -> RunBaked {
            let name = &variants[run.start].0;
            // A model that reads but does not resolve (a cycle, a composite past its budget) is
            // the missing model for its variants only, as an item's is; the other blocks still bake.
            let (model, warning) = match library.resolve(name) {
                Ok(model) => (Ok(model), None),
                Err(e) => (
                    library
                        .resolve(horizon_assets::resolve::MISSING_MODEL)
                        .map_err(|e| e.to_string()),
                    Some(format!(
                        "Horizon: block model {name} not resolved ({e}); using the missing model"
                    )),
                ),
            };
            let ahead = match &model {
                Ok(model) => (
                    model.ambient_occlusion,
                    variants[run.clone()]
                        .iter()
                        .map(|(_, turns, lock)| prebake_variant(model, *turns, *lock))
                        .collect(),
                ),
                Err(_) => (false, Vec::new()),
            };
            RunBaked {
                warning,
                model: model.map(|_| ()),
                ambient_occlusion: ahead.0,
                variants: ahead.1,
            }
        };
        let done: Vec<RunBaked> = if parallel {
            crate::par::par_map(batch, prebake)
        } else {
            batch.iter().map(prebake).collect()
        };
        for (run, done) in batch.iter().zip(done) {
            let mut ahead = done.variants.into_iter();
            for (name, turns, lock) in &variants[run.clone()] {
                if let Some(warning) = &done.warning {
                    log::warn!("{warning}");
                }
                done.model.clone()?;
                let model = finish_variant(
                    sprites,
                    done.ambient_occlusion,
                    ahead.next().expect("a prebake per variant"),
                )?;
                summaries.push(BakedSummary::new(&model));
                index.insert((name.clone(), *turns, *lock), baked.len() as u32);
                baked.push((
                    Variant {
                        model: name.clone(),
                        rotations: *turns,
                        uv_lock: *lock,
                    },
                    OnceLock::new(),
                ));
            }
        }
    }
    Ok((baked, summaries, index))
}

/// One model's variants, prebaked.
struct RunBaked {
    warning: Option<String>,
    /// `Err` when not even the missing model resolves: the bake fails with it.
    model: std::result::Result<(), String>,
    ambient_occlusion: bool,
    variants: Vec<Prebaked>,
}

fn face_transparency(sprites: &Sprites, quad: &ModelQuad, layer: u32) -> (bool, bool) {
    // A model's `render_type` replaces the pass its sprite would pick.
    match quad.render_type {
        Some(RenderType::Translucent | RenderType::Tripwire) => (true, false),
        Some(RenderType::Solid) => (false, true),
        Some(RenderType::Cutout | RenderType::CutoutMipped) => (false, false),
        None | Some(RenderType::Unsupported) => (
            quad.material.force_translucent || sprites.translucent[layer as usize],
            sprites.region_opaque(layer, &quad.uv),
        ),
    }
}

/// `FaceBakery.bakeQuad`: use the same centered geometry and inverse face UV
/// transformation as a blockstate variant, not the draw-time pose.
fn bake_form(
    root: &crate::resource_source::ResourceSource,
    sprites: &mut Sprites,
    models: &crate::model_library::ParsedModels,
    form: &mod_api::StandaloneModelForm,
) -> Result<BakedModel> {
    use mod_api::StandaloneModelForm;
    match form {
        StandaloneModelForm::Rotated {
            model,
            turns,
            uvlock,
            ..
        } => {
            let library = models.block_library(root, vec![model.clone()])?;
            bake_variant(sprites, &library, model, *turns, *uvlock)
        }
        StandaloneModelForm::Combined { parts, .. } => {
            let library = models.block_library(root, parts.clone())?;
            let mut combined = BakedModel {
                ambient_occlusion: true,
                particle: None,
                faces: Vec::new(),
                cube: None,
            };
            for part in parts {
                let baked = bake_variant(sprites, &library, part, [0; 3], false)?;
                if combined.particle.is_none() {
                    combined.particle = baked.particle;
                }
                combined.ambient_occlusion &= baked.ambient_occlusion;
                combined.faces.extend(baked.faces);
            }
            combined.cube = super::cube::cube_styles(&combined.faces);
            Ok(combined)
        }
    }
}
/// The definitions a blockstate file holds, bottom first: the layers of a
/// file the pack overlay stacked (`packs::BLOCKSTATE_LAYERS`), else the
/// file itself.
fn definition_layers(text: &str) -> std::result::Result<Vec<String>, String> {
    if !text.contains(crate::packs::BLOCKSTATE_LAYERS) {
        return Ok(vec![text.to_owned()]);
    }
    let value: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    match value.get(crate::packs::BLOCKSTATE_LAYERS) {
        Some(Value::Array(layers)) => Ok(layers.iter().map(Value::to_string).collect()),
        _ => Ok(vec![text.to_owned()]),
    }
}
/// One layer of block `block`'s blockstate file, read and bound to its `possible` states:
/// vanilla's variants and multipart, or the picks of the definition type a mod registered.
fn bind_layer(
    text: &str,
    block: &str,
    schema: &PropertySchema,
    possible: &[Properties],
) -> std::result::Result<(BlockStateDefinition, Vec<Option<SelectedModels>>), String> {
    match BlockStateFile::from_json(text).map_err(|e| e.to_string())? {
        BlockStateFile::Vanilla(definition) => {
            let bound = definition
                .bind(schema, possible)
                .map_err(|e| e.to_string())?;
            Ok((definition, bound))
        }
        BlockStateFile::Typed { kind, config } => {
            crate::mod_block_state_models::instantiate(&kind, block, &config, possible)
                .map(BlockStateDefinition::from_picks)
        }
    }
}
/// Each state's model from definitions bound bottom first: the topmost one
/// that binds the state, as (its layer, its selection). A higher pack's
/// definition replaces only the states it binds (`putAll` in
/// `loadBlockStateDefinitionStack`).
fn topmost(layers: Vec<Vec<Option<SelectedModels>>>) -> Vec<Option<(usize, SelectedModels)>> {
    let mut picked: Vec<Option<(usize, SelectedModels)>> = Vec::new();
    for (layer, bound) in layers.into_iter().enumerate() {
        picked.resize(picked.len().max(bound.len()), None);
        for (slot, selected) in picked.iter_mut().zip(bound) {
            if let Some(selected) = selected {
                *slot = Some((layer, selected));
            }
        }
    }
    picked
}
/// A block's entry of `model-states.json`: its property schema and the list of
/// its states' properties. The lists of a million states are 120 MB of text and
/// ten times that as a [`Value`] tree, so the document keeps each as the bytes
/// it was read from and decodes one block's list at a time.
#[derive(serde::Deserialize)]
pub struct ModelBlock<'a> {
    #[serde(default)]
    schema: Value,
    #[serde(default, borrow)]
    states: Option<&'a serde_json::value::RawValue>,
}

/// What [`StateModels::from_facts`] reads of a block's entry in the model-state document.
pub trait ModelBlockFacts {
    /// The block's property schema.
    fn schema(&self) -> &Value;
    /// The properties of each of the block's states.
    fn states(&self) -> Result<Vec<Properties>>;
}

impl ModelBlockFacts for Value {
    fn schema(&self) -> &Value {
        &self["schema"]
    }
    fn states(&self) -> Result<Vec<Properties>> {
        Ok(serde_json::from_value(self["states"].clone())?)
    }
}

impl ModelBlockFacts for ModelBlock<'_> {
    fn schema(&self) -> &Value {
        &self.schema
    }
    fn states(&self) -> Result<Vec<Properties>> {
        let raw = self.states.map_or("null", |raw| raw.get());
        Ok(serde_json::from_str(raw)?)
    }
}

impl StateModels {
    pub fn load(
        root: &crate::resource_source::ResourceRoot,
        registry: &BlockRegistry,
        blocks: &[&str],
        sprites: &mut Sprites,
    ) -> Result<Self> {
        let bytes = fs::read(root.prepared().join("model-states.json"))?;
        let facts: BTreeMap<String, ModelBlock<'_>> = serde_json::from_slice(&bytes)?;
        Self::from_facts(root.source(), registry, blocks, sprites, &facts)
    }
    /// Bind and bake models using an already parsed model-state document.
    pub fn from_facts<F: ModelBlockFacts>(
        root: &crate::resource_source::ResourceSource,
        registry: &BlockRegistry,
        blocks: &[&str],
        sprites: &mut Sprites,
        facts: &BTreeMap<String, F>,
    ) -> Result<Self> {
        Self::from_facts_with_models(
            root,
            registry,
            blocks,
            sprites,
            facts,
            &crate::model_library::ParsedModels::default(),
        )
    }
    pub(crate) fn from_facts_with_models<F: ModelBlockFacts>(
        root: &crate::resource_source::ResourceSource,
        registry: &BlockRegistry,
        blocks: &[&str],
        sprites: &mut Sprites,
        facts: &BTreeMap<String, F>,
        models: &crate::model_library::ParsedModels,
    ) -> Result<Self> {
        let mut tag = horizon_threads::heap_tag("bake.bind");
        let mut choices = Vec::new();
        // Rows by state id, built block by block: row 0 is the unbound state.
        let mut rows = vec![Bound(None)];
        let mut row_of: std::collections::HashMap<<Bound as Interned>::Key, u32> =
            std::collections::HashMap::new();
        row_of.insert(None, 0);
        let mut states = vec![0u32; registry.len()];
        let mut variants = BTreeSet::new();
        let mut by_name: std::collections::HashMap<&str, Vec<BlockStateId>> =
            std::collections::HashMap::new();
        for i in 0..registry.len() {
            let id = BlockStateId(i as u32);
            if let Some(state) = registry.state(id) {
                by_name.entry(state.name.as_str()).or_default().push(id);
            }
        }
        for block in blocks.iter().copied().collect::<BTreeSet<_>>() {
            // Vanilla blocks come bare; content mods' blocks with their namespace.
            let (namespace, path) = block.split_once(':').unwrap_or(("minecraft", block));
            let name = format!("{namespace}:{path}");
            let facts = facts.get(&name).ok_or("missing block model state schema")?;
            let schema: PropertySchema = facts
                .schema()
                .as_object()
                .ok_or("invalid model schema")?
                .iter()
                .map(|(key, value)| {
                    let values = if let Some(range) = value.get("integer") {
                        PropertyValues::Integer {
                            minimum: i32::try_from(
                                range[0]
                                    .as_i64()
                                    .ok_or("invalid integer property minimum")?,
                            )?,
                            maximum: i32::try_from(
                                range[1]
                                    .as_i64()
                                    .ok_or("invalid integer property maximum")?,
                            )?,
                        }
                    } else {
                        PropertyValues::Named(
                            value["named"]
                                .as_array()
                                .ok_or("missing named property values")?
                                .iter()
                                .map(|v| {
                                    v.as_str()
                                        .map(str::to_owned)
                                        .ok_or("invalid named property value")
                                })
                                .collect::<std::result::Result<_, _>>()?,
                        )
                    };
                    Ok((key.clone(), values))
                })
                .collect::<Result<_>>()?;
            let possible: Vec<Properties> = facts.states()?;
            // Vanilla's BlockStateModelLoader: a definition that does not
            // read or bind is logged and left out; with none left the block
            // gets no model, and the other blocks still load. A file several
            // packs provide binds each pack's definition on its own, bottom
            // first (`loadBlockStateDefinitionStack`).
            let file = format!("assets/{namespace}/blockstates/{path}.json");
            let layers = match root
                .read_to_string(&file)
                .map_err(|e| e.to_string())
                .and_then(|text| definition_layers(&text))
            {
                Ok(layers) => layers,
                Err(e) => {
                    log::warn!("Horizon: blockstate definition {file} not loaded: {e}");
                    continue;
                }
            };
            let mut loaded = Vec::with_capacity(layers.len());
            for text in &layers {
                match bind_layer(text, &name, &schema, &possible) {
                    Ok(layer) => loaded.push(layer),
                    Err(e) => log::warn!("Horizon: blockstate definition {file} not loaded: {e}"),
                }
            }
            if loaded.is_empty() {
                continue;
            }
            let native_order: Vec<_> = by_name
                .get(name.as_str())
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .map(|&id| (id, &registry.state(id).expect("indexed state").properties))
                .collect();
            if native_order.len() != possible.len()
                || native_order
                    .iter()
                    .zip(&possible)
                    .any(|((_, a), b)| *a != b)
            {
                return Err(
                    "model state definitions disagree with the imported block registry".into(),
                );
            }
            let (definitions, bound): (Vec<_>, Vec<_>) = loaded.into_iter().unzip();
            let first = choices.len();
            for ((id, _), picked) in native_order.into_iter().zip(topmost(bound)) {
                if let Some((layer, selected)) = picked {
                    let bound = Bound(Some((first + layer, selected)));
                    states[id.0 as usize] = *row_of.entry(bound.key()).or_insert_with(|| {
                        rows.push(bound);
                        (rows.len() - 1) as u32
                    });
                }
            }
            for definition in definitions {
                for choice in definition
                    .variants
                    .iter()
                    .flatten()
                    .map(|(_, choice)| choice)
                    .chain(
                        definition
                            .multipart
                            .iter()
                            .flatten()
                            .map(|selector| &selector.variant),
                    )
                {
                    match choice {
                        VariantSet::Single(v) => {
                            variants.insert(key(v));
                        }
                        VariantSet::Weighted(v) => variants.extend(v.iter().map(|(v, _)| key(v))),
                    }
                }
                choices.push(CompiledChoices::new(&definition)?);
            }
        }
        drop(tag);
        tag = horizon_threads::heap_tag("bake.library");
        let variants: Vec<VariantKey> = variants.into_iter().collect();
        let names: Vec<String> = variants.iter().map(|(name, _, _)| name.clone()).collect();
        let library = match models.block_library(root, names.clone()) {
            Ok(library) => library,
            Err(e) => {
                log::warn!("Horizon: block models incomplete ({e}); using the missing model");
                models.block_library_or_missing(root, names)?
            }
        };
        drop(tag);
        tag = horizon_threads::heap_tag("bake.resolve");
        // Every texture the models name, decoded side by side before the bake adds them one
        // by one in its own order, as many as the renderer's arrays hold. A model that does not
        // resolve names the missing model's, as its bake will; one model at a time is held.
        let parallel = bake_in_parallel();
        let names_once: Vec<&str> = {
            let mut seen = BTreeSet::new();
            variants
                .iter()
                .map(|(name, ..)| name.as_str())
                .filter(|name| seen.insert(*name))
                .collect()
        };
        let named: BTreeSet<String> = if parallel {
            crate::par::par_map(&names_once, |name| texture_names(&library, name))
                .into_iter()
                .flatten()
                .collect()
        } else {
            names_once
                .iter()
                .flat_map(|name| texture_names(&library, name))
                .collect()
        };
        sprites.plan_within_capacity(named.iter().map(String::as_str));
        sprites.prefetch(named.iter().map(String::as_str));
        drop(named);
        drop(tag);
        tag = horizon_threads::heap_tag("bake.models");
        // Each variant bakes once to enter its sprites into `sprites` and to leave a summary
        // behind; its faces are baked again when something first draws it.
        let (baked, summaries, index) = bake_variants(sprites, &library, variants, parallel, PREBAKE_BATCH)?;
        drop(tag);
        let _tag = horizon_threads::heap_tag("bake.choices");
        // Every variant of every definition was baked above.
        let choices: Vec<_> = choices.iter().map(|c| c.map(|v| index[&key(v)])).collect();
        drop(row_of);
        let states = InternedTable::from_parts(rows, states);
        let single_models: Vec<Option<u32>> = states
            .iter()
            .map(|state| {
                let (choice, selected) = state.0.as_ref()?;
                choices[*choice].single_variant(selected).copied()
            })
            .collect();
        log::info!(
            "Horizon: bake stats: {} states bound, {} choice sets, {} baked models, {} faces, {} multipart entries, {} single",
            states.iter().filter(|state| state.0.is_some()).count(),
            choices.len(),
            baked.len(),
            summaries.iter().map(|m| m.faces.len()).sum::<usize>(),
            states
                .iter()
                .filter_map(|state| state.0.as_ref())
                .map(|(_, s)| match s {
                    SelectedModels::Multipart(v) => v.len(),
                    _ => 0,
                })
                .sum::<usize>(),
            single_models.iter().flatten().count(),
        );
        Ok(Self {
            choices,
            bounds: OnceLock::new(),
            cull_flags: OnceLock::new(),
            states,
            single_models,
            baked,
            lazy: Some(LazyBake { library, summaries }),
            standalone: BTreeMap::new(),
        })
    }
    /// Bakes `names`, models no blockstate needs to name (vanilla's
    /// standalone models, NeoForge's `ModelEvent.RegisterStandalone`), as
    /// they are, unturned, for [`Self::standalone`]. One a block state
    /// already bakes unturned is shared. A model that doesn't read (missing,
    /// or a parent missing) is logged and left out, as a missing blockstate
    /// is; the others still bake.
    pub(crate) fn bake_standalone(
        &mut self,
        root: &crate::resource_source::ResourceSource,
        sprites: &mut Sprites,
        models: &crate::model_library::ParsedModels,
        names: &[String],
    ) -> Result<()> {
        for name in names {
            if self.standalone.contains_key(name) {
                continue;
            }
            if let Some(i) = self
                .baked
                .iter()
                .position(|(v, _)| v.model == *name && v.rotations == [0; 3] && !v.uv_lock)
            {
                self.standalone.insert(name.clone(), i as u32);
                continue;
            }
            let model = models
                .block_library(root, vec![name.clone()])
                .and_then(|library| bake_variant(sprites, &library, name, [0; 3], false));
            match model {
                Ok(model) => {
                    self.standalone
                        .insert(name.clone(), self.baked.len() as u32);
                    let variant = Variant {
                        model: name.clone(),
                        rotations: [0; 3],
                        uv_lock: false,
                    };
                    self.cull_flags.take();
                    self.baked.push((variant, filled(model)));
                }
                Err(e) => log::warn!("Horizon: standalone model {name} not loaded: {e}"),
            }
        }
        Ok(())
    }
    /// Bake dependencies atomically into one standalone slot; never publish a partial form.
    pub(crate) fn bake_standalone_forms(
        &mut self,
        root: &crate::resource_source::ResourceSource,
        sprites: &mut Sprites,
        models: &crate::model_library::ParsedModels,
        forms: &[super::StandaloneFormRegistration],
    ) {
        for entry in forms {
            let id = entry.form.id();
            if self.standalone.contains_key(id) {
                continue;
            }
            let result = bake_form(root, sprites, models, &entry.form);
            match result {
                Ok(model) => {
                    self.standalone
                        .insert(id.to_owned(), self.baked.len() as u32);
                    self.cull_flags.take();
                    self.baked.push((
                        Variant {
                            model: id.to_owned(),
                            rotations: [0; 3],
                            uv_lock: false,
                        },
                        filled(model),
                    ));
                }
                Err(error) => log::warn!(
                    "Horizon: mod {} standalone form {id} not loaded: {error}",
                    entry.owner
                ),
            }
        }
    }
    /// Every baked model with the variant it was baked from, to change its faces.
    pub fn models_mut(&mut self) -> impl Iterator<Item = (&Variant, &mut BakedModel)> {
        self.bake_all();
        self.baked.iter_mut().map(|(variant, cell)| {
            (
                &*variant,
                &mut **cell.get_mut().expect("every model is baked"),
            )
        })
    }
    /// Bakes every model still to bake, so each can change, and forgets what the rest were
    /// derived from. The summaries of the cull flags and bounds go with it.
    pub(crate) fn bake_all(&mut self) {
        self.bounds.take();
        self.cull_flags.take();
        for slot in 0..self.baked.len() {
            self.slot_model(slot);
        }
        self.lazy = None;
    }
    /// The model in `slot`, baked from its summary on the first read.
    fn slot_model(&self, slot: usize) -> &BakedModel {
        let (variant, cell) = &self.baked[slot];
        cell.get_or_init(|| {
            let lazy = self.lazy.as_ref().expect("a slot not baked at once is lazy");
            Box::new(lazy.bake(variant, &lazy.summaries[slot]))
        })
    }
    /// The variant and model in `slot`.
    fn entry(&self, slot: usize) -> (&Variant, &BakedModel) {
        (&self.baked[slot].0, self.slot_model(slot))
    }
    /// The summary of `slot` while its model has not been baked, which no one changed.
    fn unbaked(&self, slot: usize) -> Option<&BakedSummary> {
        if self.baked[slot].1.get().is_some() {
            return None;
        }
        self.lazy.as_ref()?.summaries.get(slot)
    }
    /// Precomputed cull flags for every slot in this catalog's baked store,
    /// lazily built and invalidated before mutable access via [`Self::models_mut`].
    pub fn cull_flags(&self) -> &[CullFlags] {
        self.cull_flags
            .get_or_init(|| {
                (0..self.baked.len())
                    .map(|slot| match self.unbaked(slot) {
                        Some(summary) => summary.cull,
                        None => CullFlags::from_faces(&self.slot_model(slot).faces),
                    })
                    .collect()
            })
            .as_slice()
    }
    /// A model baked by [`Self::bake_standalone`], by id (`mymod:block/shaft_half`).
    pub fn standalone(&self, name: &str) -> Option<&BakedModel> {
        self.model_by_slot(self.standalone_slot(name)?)
    }
    /// Resolve a standalone name once, without copying its baked geometry.
    pub fn standalone_slot(&self, name: &str) -> Option<u32> {
        self.standalone.get(name).copied()
    }
    /// Slots of registered standalone models, including models shared with block states.
    pub fn standalone_slots(&self) -> impl Iterator<Item = u32> + '_ {
        self.standalone.values().copied()
    }
    /// Geometry in this catalog's existing baked store.
    pub fn model_by_slot(&self, slot: u32) -> Option<&BakedModel> {
        ((slot as usize) < self.baked.len()).then(|| self.slot_model(slot as usize))
    }
    pub fn collect(
        &self,
        state: BlockStateId,
        position: BlockPos,
    ) -> Result<Vec<(&Variant, &BakedModel)>> {
        // Blocks use their position seed; contained/displayed blocks can supply one.
        self.collect_seeded(state, position_seed(position))
    }
    /// `BlockStateModel.particleMaterial`: the particle sprite layer of the
    /// state's first variant (see `CompiledChoices::particle_variant`).
    pub fn particle(&self, state: BlockStateId) -> Option<u32> {
        let (choice, selected) = self.state(state)?;
        let model = self.choices[*choice].particle_variant(selected)?;
        match self.unbaked(*model as usize) {
            Some(summary) => summary.particle,
            None => self.slot_model(*model as usize).particle,
        }
    }
    /// Envelope of every weighted/multipart alternative in the state's definition.
    /// Includes transformed resource-pack faces outside the unit cube. Empty or
    /// non-finite geometry has no usable envelope and keeps the original draw path.
    pub fn render_bounds(&self, state: BlockStateId) -> Option<[[f32; 3]; 2]> {
        let (definition, _) = self.state(state)?;
        let bounds = self.bounds.get_or_init(|| {
            self.choices
                .iter()
                .map(|choices| {
                    let mut lo = glam::Vec3::splat(f32::INFINITY);
                    let mut hi = glam::Vec3::splat(f32::NEG_INFINITY);
                    let mut valid = true;
                    // `map` visits every choice, without consuming the render RNG.
                    choices.map(|&index| {
                        let (model_lo, model_hi, finite) = match self.unbaked(index as usize) {
                            Some(summary) => (
                                glam::Vec3::from_array(summary.bounds.0),
                                glam::Vec3::from_array(summary.bounds.1),
                                summary.bounds.2,
                            ),
                            None => face_bounds(&self.slot_model(index as usize).faces),
                        };
                        valid &= finite;
                        lo = lo.min(model_lo);
                        hi = hi.max(model_hi);
                    });
                    (valid && lo.is_finite() && hi.is_finite())
                        .then_some([lo.to_array(), hi.to_array()])
                })
                .collect()
        });
        bounds.get(*definition).copied().flatten()
    }

    pub fn collect_seeded(
        &self,
        state: BlockStateId,
        seed: i64,
    ) -> Result<Vec<(&Variant, &BakedModel)>> {
        let mut models = Vec::new();
        self.each_seeded(state, seed, |(variant, model)| {
            models.push((variant, model))
        })?;
        Ok(models)
    }
    /// The models a block draws at `position`, into `out` (cleared first):
    /// `collect` for the mesher, which reuses one list for every block.
    pub fn models_at<'a>(
        &'a self,
        state: BlockStateId,
        position: BlockPos,
        out: &mut Vec<&'a BakedModel>,
    ) -> Result<()> {
        out.clear();
        if let Some(Some(model)) = self.single_models.get(state.0 as usize) {
            out.push(self.slot_model(*model as usize));
            return Ok(());
        }
        self.each_seeded(state, position_seed(position), |(_, model)| out.push(model))
    }
    /// The baked-model slots a block draws at `position`, written into a
    /// caller-owned list reused across calls, so a per-frame caller (falling
    /// blocks) caches by slot list instead of allocating a model list per
    /// block. The slots are [`Self::collect_seeded`]'s models in the same
    /// order, duplicates included.
    pub fn model_slots_at(
        &self,
        state: BlockStateId,
        position: BlockPos,
        out: &mut Vec<u32>,
    ) -> Result<()> {
        out.clear();
        if let Some(Some(model)) = self.single_models.get(state.0 as usize) {
            out.push(*model);
            return Ok(());
        }
        self.each_slot_seeded(state, position_seed(position), |model| out.push(model))
    }
    /// Like [`Self::models_at`], writing baked-model slot indices into a stack-backed
    /// `SmallVec` so single-variant and small multipart blocks avoid heap allocation
    /// and can inspect [`Self::cull_flags`] before reading [`BakedModel`] geometry.
    pub fn model_slots_at_small<A: smallvec::Array<Item = u32>>(
        &self,
        state: BlockStateId,
        position: BlockPos,
        out: &mut smallvec::SmallVec<A>,
    ) -> Result<()> {
        out.clear();
        if let Some(Some(model)) = self.single_models.get(state.0 as usize) {
            out.push(*model);
            return Ok(());
        }
        self.each_slot_seeded(state, position_seed(position), |model| out.push(model))
    }
    fn each_slot_seeded(
        &self,
        state: BlockStateId,
        seed: i64,
        mut f: impl FnMut(u32),
    ) -> Result<()> {
        let (choice, selected) = self.state(state).ok_or("unbound gallery block state")?;
        let mut random = LegacyRandom::new(seed);
        self.choices[*choice].for_each(selected, &mut random, |&model| {
            f(model);
        })?;
        Ok(())
    }
    fn each_seeded<'a>(
        &'a self,
        state: BlockStateId,
        seed: i64,
        mut f: impl FnMut((&'a Variant, &'a BakedModel)),
    ) -> Result<()> {
        self.each_slot_seeded(state, seed, |model| f(self.entry(model as usize)))
    }
    fn state(&self, state: BlockStateId) -> Option<&(usize, SelectedModels)> {
        self.states.get(state.0 as usize)?.0.as_ref()
    }
}

pub fn descriptor(name: &str, overrides: &[(&str, &str)]) -> BlockState {
    BlockState {
        name: format!("minecraft:{name}"),
        properties: overrides
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model_library::ParsedModels;

    /// A face keeps one packed shape: it answers the same bounds, partial and cubic flags as the
    /// pair of shapes it replaced, for a full and a non-full block, whatever the quad.
    #[test]
    fn a_packed_shape_answers_what_the_pair_of_shapes_did() {
        let quads: [[[f32; 3]; 4]; 4] = [
            [[0., 1., 0.], [1., 1., 0.], [1., 1., 1.], [0., 1., 1.]],
            [[0.25, 0.5, 0.25], [0.75, 0.5, 0.25], [0.75, 0.5, 0.75], [0.25, 0.5, 0.75]],
            [[0., 0., 0.4], [1., 0., 0.4], [1., 0.625, 0.4], [0., 0.625, 0.4]],
            [[0.0625, 0., 0.], [0.0625, 1., 0.], [0.0625, 1., 1.], [0.0625, 0., 1.]],
        ];
        for facing in [
            Direction::Down,
            Direction::Up,
            Direction::North,
            Direction::South,
            Direction::West,
            Direction::East,
        ] {
            for positions in &quads {
                let pair = [false, true].map(|full| QuadShape::new(positions, facing, full));
                let packed = PackedShape::new(pair);
                for (full, expected) in [(false, pair[0]), (true, pair[1])] {
                    let got = packed.get(full);
                    assert_eq!(got.bounds, expected.bounds);
                    assert_eq!(got.partial, expected.partial);
                    assert_eq!(got.cubic, expected.cubic);
                }
            }
        }
        assert!(std::mem::size_of::<PackedShape>() <= 28);
    }

    /// #7013: a pack's blockstate file that defines only some states (here
    /// a fence gate's `powered=true` ones) keeps vanilla's model for the
    /// rest, as vanilla binds each pack's definition and lets a higher one
    /// replace only what it binds.
    #[test]
    fn a_partial_pack_blockstate_keeps_vanilla_for_the_other_states() {
        let schema: PropertySchema = BTreeMap::from([(
            "powered".to_owned(),
            PropertyValues::Named(BTreeSet::from(["false".to_owned(), "true".to_owned()])),
        )]);
        let states: Vec<Properties> = ["false", "true"]
            .iter()
            .map(|p| BTreeMap::from([("powered".to_owned(), (*p).to_owned())]))
            .collect();
        let stacked = serde_json::json!({ crate::packs::BLOCKSTATE_LAYERS: [
            {"variants":{"":{"model":"minecraft:block/oak_fence_gate"}}},
            {"variants":{"powered=true":{"model":"minecraft:block/stone"}}}
        ]})
        .to_string();
        let layers = definition_layers(&stacked).unwrap();
        assert_eq!(layers.len(), 2);
        let bound = layers
            .iter()
            .map(|text| {
                BlockStateDefinition::from_json(text)
                    .unwrap()
                    .bind(&schema, &states)
                    .unwrap()
            })
            .collect();
        let picked = topmost(bound);
        assert_eq!(picked[0], Some((0, SelectedModels::Variant(0))));
        assert_eq!(picked[1], Some((1, SelectedModels::Variant(0))));
        // A file that isn't stacked is one definition.
        let plain = r#"{"variants":{"":{"model":"minecraft:block/stone"}}}"#;
        assert_eq!(definition_layers(plain).unwrap(), vec![plain.to_owned()]);
    }

    struct Fixture(std::path::PathBuf);
    impl Fixture {
        fn write(&self, name: &str, json: &str) {
            let (namespace, path) = name.split_once(':').unwrap();
            let path = self
                .0
                .join(format!("assets/{namespace}/models/{path}.json"));
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, json).unwrap();
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn archive_models_bind_prepared_states_and_load_world_texture_features_in_place() -> Result<()>
    {
        use crate::resource_source::{ResourceRoot, ResourceSource};
        use std::io::Write;
        use {horizon_core::nbt::Tag, horizon_world::DATA_VERSION};
        let fixture = Fixture(
            std::env::temp_dir().join(format!("horizon-world-archive-{}", std::process::id())),
        );
        let prepared = fixture.0.join("prepared");
        fs::create_dir_all(&prepared)?;
        fs::write(
            prepared.join("model-states.json"),
            br#"{"demo:stone":{"schema":{},"states":[{}]}}"#,
        )?;
        let state = BlockState {
            name: "demo:stone".into(),
            properties: Default::default(),
        };
        let registry = BlockRegistry::from_nbt(&Tag::compound([
            ("DataVersion", Tag::Int(DATA_VERSION)),
            ("states", Tag::List(vec![state.to_nbt()])),
            ("defaults", Tag::compound([("demo:stone", Tag::Int(0))])),
        ]))?;
        let mut png = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png, 16, 16);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()?
                .write_image_data(&[10, 20, 30, 255].repeat(256))?;
        }
        let jar = fixture.0.join("world.jar");
        let mut writer = zip::ZipWriter::new(fs::File::create(&jar)?);
        for (name, bytes) in [
            ("model-states.json", b"this is not the prepared schema".as_slice()),
            ("assets/demo/blockstates/stone.json", br#"{"variants":{"":{"model":"demo:block/child"}}}"#),
            ("assets/demo/models/block/child.json", br#"{"loader":"fusion:model","type":"fusion:connecting","parent":"demo:block/base"}"#),
            ("assets/demo/models/block/base.json", br##"{"textures":{"all":"demo:block/stone","particle":"#all"},"elements":[{"from":[0,0,0],"to":[16,16,16],"faces":{"north":{"texture":"#all"}}}]}"##),
            ("assets/demo/textures/block/stone.png.mcmeta", br#"{"fusion":{"type":"connecting","layout":"simple"}}"#),
            ("assets/demo/optifine/ctm/stone.properties", b"matchBlocks=demo:stone\nmethod=fixed\ntiles=./tile\n"),
        ] {
            writer.start_file(name, zip::write::SimpleFileOptions::default())?;
            writer.write_all(bytes)?;
        }
        for (name, color) in [
            ("assets/demo/textures/block/stone.png", [10, 20, 30, 255]),
            ("assets/demo/textures/block/stone_e.png", [30, 40, 50, 255]),
            ("assets/demo/optifine/ctm/tile.png", [50, 60, 70, 255]),
            ("assets/demo/optifine/ctm/tile_e.png", [70, 80, 90, 255]),
            (
                "assets/demo/textures/emissive/glow.png",
                [90, 100, 110, 255],
            ),
        ] {
            let mut bytes = Vec::new();
            {
                let mut encoder = png::Encoder::new(&mut bytes, 16, 16);
                encoder.set_color(png::ColorType::Rgba);
                encoder.set_depth(png::BitDepth::Eight);
                encoder
                    .write_header()?
                    .write_image_data(&color.repeat(256))?;
            }
            writer.start_file(name, zip::write::SimpleFileOptions::default())?;
            writer.write_all(&bytes)?;
        }
        writer.finish()?;
        let root = ResourceRoot::new(
            prepared.clone(),
            fixture.0.join("cache"),
            ResourceSource::archive(&jar)?,
        );
        let mut sprites = Sprites::with_disk_cache(&root);
        let mut catalog = StateModels::load(&root, &registry, &["demo:stone"], &mut sprites)?;
        let base = sprites.layers["demo:block/stone"];
        let picked = catalog.collect(BlockStateId(0), BlockPos::new(0, 0, 0))?;
        assert_eq!(picked.len(), 1);
        assert_eq!(
            picked[0].1.faces.len(),
            1,
            "parent geometry loaded from the jar"
        );
        assert_eq!(picked[0].1.faces[0].layer, base);
        assert_eq!(picked[0].1.particle, Some(base));
        assert!(
            sprites
                .try_insert_limited("demo:block/stone", png.len() as u64 - 1)
                .is_err(),
            "the byte limit also applies to cached layers"
        );
        assert_eq!(
            sprites.try_insert_limited("demo:block/stone", png.len() as u64)?,
            base
        );
        let _fusion = crate::fusion::FusionTextures::load(
            root.source(),
            &registry,
            &mut sprites,
            &mut catalog,
        );
        let first = &catalog.collect(BlockStateId(0), BlockPos::new(0, 0, 0))?[0];
        assert!(first.1.faces[0].fusion.is_some());
        let connected = crate::connected::ConnectedTextures::load(
            root.source(),
            horizon_optifine::ctm::load(root.source()),
            &registry,
            &mut sprites,
            |_| false,
            |_, _| Some(base),
        );
        assert!(!connected.is_empty());
        crate::native_emissive::load(root.source(), &mut sprites);
        assert!(sprites.layers.contains_key("demo:emissive/glow"));
        let pairs = crate::native_emissive::load_optifine(root.source(), &mut sprites);
        assert!(pairs.contains(&("demo:block/stone".into(), "demo:block/stone_e".into())));
        assert!(pairs.contains(&(
            "assets/demo/optifine/ctm/tile.png".into(),
            "assets/demo/optifine/ctm/tile_e.png".into()
        )));
        sprites.save_disk_cache();
        sprites.finish();
        let offset = base as usize * (sprites.size * sprites.size * 4) as usize;
        assert_eq!(sprites.pixels[offset..offset + 4], [10, 20, 30, 255]);
        assert!(!prepared.join("assets").exists());
        assert!(!fixture.0.join("assets").exists());
        assert_eq!(
            fs::read_dir(&prepared)?.count(),
            1,
            "asset reads did not touch prepared tables"
        );
        Ok(())
    }

    #[test]
    fn a_model_that_does_not_resolve_is_the_missing_model_for_its_block_only() -> Result<()> {
        use crate::resource_source::ResourceSource;
        use {horizon_core::nbt::Tag, horizon_world::DATA_VERSION};
        let fixture = Fixture(
            std::env::temp_dir().join(format!("horizon-unresolved-{}", std::process::id())),
        );
        fixture.write(
            "demo:block/good",
            r##"{"textures":{"all":"demo:block/good"},"elements":[{"from":[0,0,0],"to":[16,16,16],"faces":{"up":{"texture":"#all"}}}]}"##,
        );
        // Each alias copies the 64 KiB sprite: past what one resolve may copy.
        let mut textures = vec![format!(r#""all":"demo:block/{}""#, "a".repeat(64 << 10))];
        textures.extend((0..32).map(|i| format!(r##""a{i}":"#all""##)));
        fixture.write(
            "demo:block/huge",
            &format!(r#"{{"textures":{{{}}}}}"#, textures.join(",")),
        );
        let mut names = Vec::new();
        let mut states = Vec::new();
        for block in ["good", "huge"] {
            let path = fixture
                .0
                .join(format!("assets/demo/blockstates/{block}.json"));
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(
                path,
                format!(r#"{{"variants":{{"":{{"model":"demo:block/{block}"}}}}}}"#),
            )?;
            names.push(format!("demo:{block}"));
            states.push(
                BlockState {
                    name: format!("demo:{block}"),
                    properties: Default::default(),
                }
                .to_nbt(),
            );
        }
        let registry = BlockRegistry::from_nbt(&Tag::compound([
            ("DataVersion", Tag::Int(DATA_VERSION)),
            ("states", Tag::List(states)),
            (
                "defaults",
                Tag::compound([("demo:good", Tag::Int(0)), ("demo:huge", Tag::Int(1))]),
            ),
        ]))?;
        let facts: BTreeMap<String, Value> = serde_json::from_str(
            r#"{"demo:good":{"schema":{},"states":[{}]},"demo:huge":{"schema":{},"states":[{}]}}"#,
        )?;
        let source = ResourceSource::directory(fixture.0.clone());
        let mut sprites = Sprites::new(source.clone());
        let blocks: Vec<&str> = names.iter().map(String::as_str).collect();
        let catalog = StateModels::from_facts(&source, &registry, &blocks, &mut sprites, &facts)?;
        let faces = |state| -> Result<usize> {
            let picked = catalog.collect(BlockStateId(state), BlockPos::new(0, 0, 0))?;
            Ok(picked[0].1.faces.len())
        };
        assert_eq!(faces(0)?, 1, "the good block keeps its own model");
        assert_eq!(faces(1)?, 6, "the other one is the missing cube");
        Ok(())
    }

    /// What a bake leaves of a variant, to compare two bakes by.
    fn summary_key(
        s: &BakedSummary,
    ) -> (bool, Option<u32>, CullFlags, ([f32; 3], [f32; 3], bool), Vec<u32>, bool) {
        (
            s.ambient_occlusion,
            s.particle,
            s.cull,
            s.bounds,
            s.faces.to_vec(),
            s.cube.is_some(),
        )
    }

    /// Baking the variants' quads ahead on every thread, a batch at a time, enters the same
    /// sprites in the same order and leaves the same summaries as baking them one by one, a
    /// model that does not resolve (the missing model) and a batch end inside a run included.
    #[test]
    fn baking_variants_ahead_is_the_serial_bake() -> Result<()> {
        use crate::resource_source::ResourceSource;
        let fixture = Fixture(
            std::env::temp_dir().join(format!("horizon-prebake-{}", std::process::id())),
        );
        for i in 0..9 {
            fixture.write(
                &format!("demo:block/m{i}"),
                &format!(
                    r##"{{"textures":{{"all":"demo:block/t{i}","side":"demo:block/s{}","particle":"#side"}},"elements":[{{"from":[0,0,0],"to":[16,{},16],"faces":{{"up":{{"texture":"#all","cullface":"up"}},"north":{{"texture":"#side","tintindex":0}},"down":{{"texture":"#all","cullface":"down"}}}}}}]}}"##,
                    i % 3,
                    4 + i
                ),
            );
        }
        // Each alias copies the 64 KiB sprite: past what one resolve may copy.
        let mut textures = vec![format!(r#""all":"demo:block/{}""#, "a".repeat(64 << 10))];
        textures.extend((0..32).map(|i| format!(r##""a{i}":"#all""##)));
        fixture.write(
            "demo:block/huge",
            &format!(r#"{{"textures":{{{}}}}}"#, textures.join(",")),
        );
        let mut variants = BTreeSet::new();
        for name in (0..9)
            .map(|i| format!("demo:block/m{i}"))
            .chain(["demo:block/huge".to_owned()])
        {
            for turns in [[0, 0, 0], [0, 90, 0], [90, 0, 0], [180, 0, 0]] {
                for lock in [false, true] {
                    variants.insert((name.clone(), turns, lock));
                }
            }
        }
        let variants: Vec<VariantKey> = variants.into_iter().collect();
        let source = ResourceSource::directory(fixture.0.clone());
        let names: Vec<String> = variants.iter().map(|(n, ..)| n.clone()).collect();
        let library = ParsedModels::default().block_library_or_missing(&source, names)?;
        let mut bakes = Vec::new();
        for (parallel, batch) in [(false, 1 << 20), (true, 1 << 20), (true, 1), (true, 5), (true, 11)] {
            let mut sprites = Sprites::new(source.clone());
            let (baked, summaries, index) =
                bake_variants(&mut sprites, &library, variants.clone(), parallel, batch)?;
            let layers: Vec<u32> = (0..9)
                .flat_map(|i| [format!("demo:block/t{i}"), format!("demo:block/s{}", i % 3)])
                .map(|name| sprites.insert(&name))
                .collect::<Result<_>>()?;
            bakes.push((
                sprites.count(),
                layers,
                baked.iter().map(|(v, _)| key(v)).collect::<Vec<_>>(),
                summaries.iter().map(summary_key).collect::<Vec<_>>(),
                index,
            ));
        }
        assert!(bakes[0].3.iter().any(|s| s.4.len() == 6), "the missing cube is among them");
        assert!(bakes[0].3.len() == variants.len());
        for other in &bakes[1..] {
            assert_eq!(other.0, bakes[0].0, "the same sprites");
            assert_eq!(other.1, bakes[0].1, "the same layers");
            assert_eq!(other.2, bakes[0].2, "the same variants");
            assert_eq!(other.3, bakes[0].3, "the same summaries");
            assert_eq!(other.4, bakes[0].4, "the same index");
        }
        Ok(())
    }

    /// The whole pack's block models, baked serially and ahead on every thread: the same
    /// sprites, summaries and slots, and what each took. Needs `HORIZON_TEST_RESOURCES`.
    #[test]
    #[ignore = "daily: HORIZON_TEST_RESOURCES"]
    fn the_packs_variants_bake_the_same_ahead_and_in_turn() -> Result<()> {
        use crate::resource_source::{ResourceRoot, ResourceSource};
        let prepared = std::path::PathBuf::from(
            std::env::var_os("HORIZON_TEST_RESOURCES").ok_or("HORIZON_TEST_RESOURCES")?,
        );
        let assets = crate::assets::Assets::load(&prepared)?;
        let cache = std::env::temp_dir().join(format!("horizon-prebake-pack-{}", std::process::id()));
        let root = ResourceRoot::new(
            prepared.clone(),
            cache.clone(),
            ResourceSource::directory(prepared.clone()),
        );
        let parsed = ParsedModels::load(root.source());
        let mut results = Vec::new();
        for serial in [true, false, true, false] {
            SERIAL_BAKE.store(serial, std::sync::atomic::Ordering::Relaxed);
            let mut sprites = Sprites::new(root.source().clone());
            let started = std::time::Instant::now();
            let prepared_models = super::super::prepare_with_models(&root, assets.registry, &mut sprites, &parsed)?;
            let took = started.elapsed();
            let catalog = prepared_models.catalog;
            let lazy = catalog.lazy.as_ref().expect("lazy bake");
            let summaries: Vec<_> = lazy.summaries.iter().map(summary_key).collect();
            eprintln!(
                "PROBE bake {}: {:?}, {} variants, {} sprites",
                if serial { "serial" } else { "ahead" },
                took,
                summaries.len(),
                sprites.count()
            );
            results.push((
                sprites.count(),
                catalog.baked.iter().map(|(v, _)| key(v)).collect::<Vec<_>>(),
                summaries,
                catalog.single_models.clone(),
            ));
        }
        for other in &results[1..] {
            assert_eq!(other.0, results[0].0, "the same sprites");
            assert_eq!(other.1, results[0].1, "the same slots");
            assert!(other.2 == results[0].2, "the same summaries");
            assert!(other.3 == results[0].3, "the same single models");
        }
        let _ = fs::remove_dir_all(cache);
        Ok(())
    }

    #[test]
    fn standalone_models_bake_once_and_skip_what_does_not_read() -> Result<()> {
        let fixture = Fixture(
            std::env::temp_dir().join(format!("horizon-standalone-{}", std::process::id())),
        );
        // A half shaft: one element, two faces; a child with its parent's elements.
        fixture.write(
            "lanef:block/shaft_half",
            r##"{"textures":{"side":"lanef:block/shaft"},"elements":[{"from":[6,6,0],"to":[10,10,8],"faces":{"north":{"texture":"#side"},"up":{"texture":"#side"}}}]}"##,
        );
        fixture.write(
            "lanef:block/cog",
            r#"{"parent":"lanef:block/shaft_half","textures":{"side":"lanef:block/cog"}}"#,
        );
        fixture.write("lanef:block/orphan", r#"{"parent":"lanef:block/absent"}"#);
        let mut models = StateModels::default();
        let mut sprites = Sprites::new(crate::resource_source::ResourceSource::directory(
            fixture.0.clone(),
        ));
        let names: Vec<String> = [
            "lanef:block/shaft_half",
            "lanef:block/cog",
            "lanef:block/orphan",
            "lanef:block/absent",
            "lanef:block/shaft_half",
        ]
        .map(str::to_owned)
        .into();
        let parsed = ParsedModels::load(&crate::resource_source::ResourceSource::directory(
            fixture.0.clone(),
        ));
        models.bake_standalone(
            &horizon_assets::resource_source::ResourceSource::directory(fixture.0.to_path_buf()),
            &mut sprites,
            &parsed,
            &names,
        )?;
        let shaft = models.standalone("lanef:block/shaft_half").expect("baked");
        assert_eq!(shaft.faces.len(), 2);
        let cog = models.standalone("lanef:block/cog").expect("baked");
        assert_eq!(cog.faces.len(), 2);
        assert_ne!(cog.faces[0].layer, shaft.faces[0].layer, "its own texture");
        assert!(models.standalone("lanef:block/orphan").is_none());
        assert!(models.standalone("lanef:block/absent").is_none());
        assert!(models.standalone("lanef:block/unnamed").is_none());
        // Named twice, baked once.
        assert_eq!(models.baked.len(), 2);
        // Without a parsed library, the files are read directly.
        let mut direct = StateModels::default();
        direct.bake_standalone(
            &horizon_assets::resource_source::ResourceSource::directory(fixture.0.to_path_buf()),
            &mut sprites,
            &ParsedModels::default(),
            &names,
        )?;
        assert_eq!(
            direct.standalone("lanef:block/cog").map(|m| m.faces.len()),
            Some(2)
        );
        Ok(())
    }

    /// A block state's model is baked from its summary the first time something reads it, and
    /// is the model that baking it at once makes; what every model answers before that (cull
    /// flags, render bounds, particle) is what it answers after.
    #[test]
    fn a_model_baked_on_demand_is_the_one_baked_at_once() -> Result<()> {
        use crate::resource_source::ResourceSource;
        use {horizon_core::nbt::Tag, horizon_world::DATA_VERSION};
        let fixture =
            Fixture(std::env::temp_dir().join(format!("horizon-lazy-bake-{}", std::process::id())));
        fixture.write(
            "demo:block/panel",
            r##"{"textures":{"all":"demo:block/panel","side":"demo:block/side","particle":"#side"},"elements":[{"from":[1,2,3],"to":[15,9,12],"faces":{"up":{"texture":"#all","cullface":"up"},"north":{"texture":"#side","uv":[0,0,8,4]},"east":{"texture":"#all","tintindex":0}}},{"from":[0,0,0],"to":[16,1,16],"faces":{"down":{"texture":"#side","cullface":"down"}}}]}"##,
        );
        let path = fixture.0.join("assets/demo/blockstates/panel.json");
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(
            path,
            r#"{"variants":{"":[{"model":"demo:block/panel","weight":1},{"model":"demo:block/panel","y":90,"uvlock":true,"weight":2},{"model":"demo:block/panel","x":180,"weight":1}]}}"#,
        )?;
        let registry = BlockRegistry::from_nbt(&Tag::compound([
            ("DataVersion", Tag::Int(DATA_VERSION)),
            (
                "states",
                Tag::List(vec![
                    BlockState {
                        name: "demo:panel".to_owned(),
                        properties: Default::default(),
                    }
                    .to_nbt(),
                ]),
            ),
            ("defaults", Tag::compound([("demo:panel", Tag::Int(0))])),
        ]))?;
        let facts: BTreeMap<String, Value> =
            serde_json::from_str(r#"{"demo:panel":{"schema":{},"states":[{}]}}"#)?;
        let source = ResourceSource::directory(fixture.0.clone());
        let mut sprites = Sprites::new(source.clone());
        let mut catalog =
            StateModels::from_facts(&source, &registry, &["demo:panel"], &mut sprites, &facts)?;
        let state = BlockStateId(0);
        assert_eq!(catalog.baked.len(), 3);
        assert!(catalog.baked.iter().all(|(_, cell)| cell.get().is_none()));
        let bounds = catalog.render_bounds(state);
        let flags = catalog.cull_flags().to_vec();
        let particle = catalog.particle(state);
        assert!(bounds.is_some() && particle.is_some());
        assert!(
            catalog.baked.iter().all(|(_, cell)| cell.get().is_none()),
            "those answers bake nothing"
        );
        let library = ParsedModels::default()
            .block_library(&source, vec!["demo:block/panel".to_owned()])?;
        for slot in 0..catalog.baked.len() {
            let variant = &catalog.baked[slot].0;
            let (turns, lock) = (variant.rotations, variant.uv_lock);
            let once = bake_resolved(
                &mut sprites,
                &library.resolve("demo:block/panel")?,
                turns,
                lock,
            )?;
            let lazy = catalog.slot_model(slot);
            assert_eq!(flags[slot], CullFlags::from_faces(&once.faces));
            assert_eq!(lazy.ambient_occlusion, once.ambient_occlusion);
            assert_eq!(lazy.particle, once.particle);
            assert_eq!(lazy.cube, once.cube);
            assert_eq!(lazy.faces.len(), once.faces.len());
            assert!(!once.faces.is_empty());
            for (a, b) in lazy.faces.iter().zip(&once.faces) {
                assert_eq!(a.quad.positions, b.quad.positions);
                assert_eq!(a.quad.uv, b.quad.uv);
                assert_eq!(a.quad.facing, b.quad.facing);
                assert_eq!(a.quad.cull, b.quad.cull);
                assert_eq!(a.quad.tint_index, b.quad.tint_index);
                assert_eq!(a.quad.material.sprite, b.quad.material.sprite);
                assert_eq!(
                    (a.layer, a.opaque, a.translucent, a.fusion),
                    (b.layer, b.opaque, b.translucent, b.fusion)
                );
                assert_eq!(a.uv_fixed, b.uv_fixed);
                assert_eq!(a.shape(true).bounds, b.shape(true).bounds);
            }
        }
        // Read from the faces, the answers are the same.
        catalog.bounds.take();
        catalog.cull_flags.take();
        assert_eq!(catalog.render_bounds(state), bounds);
        assert_eq!(catalog.cull_flags(), flags.as_slice());
        // Every model is baked once something changes them.
        assert_eq!(catalog.models_mut().count(), 3);
        assert!(catalog.lazy.is_none());
        assert_eq!(catalog.render_bounds(state), bounds);
        Ok(())
    }

    #[test]
    fn a_standalone_model_a_state_bakes_unturned_is_shared() -> Result<()> {
        let mut models = StateModels::default();
        let variant = |rotations| Variant {
            model: "lanef:block/shared".into(),
            rotations,
            uv_lock: false,
        };
        let empty = || BakedModel {
            ambient_occlusion: true,
            particle: None,
            faces: Vec::new(),
            cube: None,
        };
        models.baked.push((variant([0, 90, 0]), filled(empty())));
        models.baked.push((variant([0; 3]), filled(empty())));
        let names = vec!["lanef:block/shared".to_owned()];
        let root = std::env::temp_dir().join("horizon-standalone-none");
        models.bake_standalone(
            &horizon_assets::resource_source::ResourceSource::directory(root.to_path_buf()),
            &mut Sprites::default(),
            &ParsedModels::default(),
            &names,
        )?;
        assert_eq!(models.baked.len(), 2);
        assert_eq!(models.standalone.get("lanef:block/shared"), Some(&1));
        Ok(())
    }

    #[test]
    fn cull_flags_tracks_culled_uncullable_and_rotations() {
        assert_eq!(std::mem::size_of::<CullFlags>(), 1);
        let bake = |json: &str, turns: [u8; 3]| {
            let model = horizon_assets::model::CuboidModel::from_json(json).unwrap();
            let library = horizon_assets::resolve::ModelLibrary::new(BTreeMap::from([(
                "horizon:test".to_owned(),
                model,
            )]))
            .unwrap();
            bake_resolved(
                &mut Sprites::default(),
                &library.resolve("horizon:test").unwrap(),
                turns,
                false,
            )
            .unwrap()
        };

        // All six faces culled, none uncullable.
        let all_culled = serde_json::json!({
            "textures": {"all": "horizon:block/test"},
            "elements": [{
                "from": [0, 0, 0], "to": [16, 16, 16],
                "faces": {
                    "down": {"texture": "#all", "cullface": "down"},
                    "up": {"texture": "#all", "cullface": "up"},
                    "north": {"texture": "#all", "cullface": "north"},
                    "south": {"texture": "#all", "cullface": "south"},
                    "west": {"texture": "#all", "cullface": "west"},
                    "east": {"texture": "#all", "cullface": "east"}
                }
            }]
        })
        .to_string();
        let baked = bake(&all_culled, [0, 0, 0]);
        let flags = CullFlags::from_faces(&baked.faces);
        assert_eq!(flags.cull_mask(), 0b0011_1111);
        assert!(!flags.has_uncullable());

        // Subset of culled faces under rotations: flags track rotated cull directions.
        let subset_culled = serde_json::json!({
            "textures": {"all": "horizon:block/test"},
            "elements": [{
                "from": [0, 0, 0], "to": [16, 16, 16],
                "faces": {
                    "down": {"texture": "#all", "cullface": "down"},
                    "north": {"texture": "#all", "cullface": "north"},
                    "east": {"texture": "#all", "cullface": "east"}
                }
            }]
        })
        .to_string();
        let unrotated = bake(&subset_culled, [0, 0, 0]);
        let unrotated_flags = CullFlags::from_faces(&unrotated.faces);
        assert_eq!(
            unrotated_flags.cull_mask(),
            (1u8 << Direction::Down as u8)
                | (1u8 << Direction::North as u8)
                | (1u8 << Direction::East as u8)
        );
        assert!(!unrotated_flags.has_uncullable());
        for turns in [[0, 90, 0], [90, 0, 0], [90, 180, 0]] {
            let rotated = bake(&subset_culled, turns);
            let rotated_flags = CullFlags::from_faces(&rotated.faces);
            assert!(!rotated_flags.has_uncullable(), "turns={turns:?}");
            let expected_mask = rotated.faces.iter().fold(0u8, |mask, f| {
                mask | f.quad.cull.map_or(0, |d| 1u8 << (d as u8))
            });
            assert_eq!(rotated_flags.cull_mask(), expected_mask, "turns={turns:?}");
        }

        // Uncullable only.
        let uncullable_only = serde_json::json!({
            "textures": {"all": "horizon:block/test"},
            "elements": [{
                "from": [2, 2, 2], "to": [14, 14, 14],
                "faces": {"up": {"texture": "#all"}, "north": {"texture": "#all"}}
            }]
        })
        .to_string();
        let baked = bake(&uncullable_only, [0, 0, 0]);
        let uncullable_flags = CullFlags::from_faces(&baked.faces);
        assert_eq!(uncullable_flags.cull_mask(), 0);
        assert!(uncullable_flags.has_uncullable());

        // Mixed culled and uncullable faces.
        let mixed = serde_json::json!({
            "textures": {"all": "horizon:block/test"},
            "elements": [{
                "from": [0, 0, 0], "to": [16, 8, 16],
                "faces": {
                    "down": {"texture": "#all", "cullface": "down"},
                    "up": {"texture": "#all"}
                }
            }]
        })
        .to_string();
        let baked = bake(&mixed, [0, 0, 0]);
        let mixed_flags = CullFlags::from_faces(&baked.faces);
        assert_eq!(mixed_flags.cull_mask(), 1u8 << Direction::Down as u8);
        assert!(mixed_flags.has_uncullable());

        // Union combines cull masks and uncullable bit.
        let union = unrotated_flags.union(uncullable_flags);
        assert_eq!(union.cull_mask(), unrotated_flags.cull_mask());
        assert!(union.has_uncullable());

        // Empty model (no faces).
        let empty = serde_json::json!({
            "textures": {"all": "horizon:block/test"},
            "elements": []
        })
        .to_string();
        let baked = bake(&empty, [0, 0, 0]);
        assert_eq!(CullFlags::from_faces(&baked.faces), CullFlags::EMPTY);
    }

    #[test]
    fn combined_standalone_model_refreshes_cull_flags() {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, value: Value| {
            let path = dir.path().join(format!("assets/merge/models/{name}.json"));
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, value.to_string()).unwrap();
        };
        write(
            "culled",
            serde_json::json!({
                "textures": {"all": "merge:block/a"},
                "elements": [{
                    "from": [0, 0, 0], "to": [16, 16, 16],
                    "faces": {
                        "north": {"texture": "#all", "cullface": "north"},
                        "west": {"texture": "#all", "cullface": "west"}
                    }
                }]
            }),
        );
        write(
            "uncullable",
            serde_json::json!({
                "textures": {"all": "merge:block/a"},
                "elements": [{
                    "from": [2, 2, 2], "to": [14, 14, 14],
                    "faces": {
                        "up": {"texture": "#all"},
                        "south": {"texture": "#all", "cullface": "south"}
                    }
                }]
            }),
        );
        let source = crate::resource_source::ResourceSource::directory(dir.path().to_path_buf());
        let parsed = ParsedModels::load(&source);
        let mut catalog = StateModels::default();
        // Warm cache before standalone baking to verify bake_standalone_forms invalidates it.
        assert!(catalog.cull_flags().is_empty());
        catalog.bake_standalone_forms(
            &source,
            &mut Sprites::default(),
            &parsed,
            &[crate::models::StandaloneFormRegistration {
                owner: "test",
                form: mod_api::StandaloneModelForm::Combined {
                    id: "merge:combined".into(),
                    parts: vec!["merge:culled".into(), "merge:uncullable".into()],
                },
            }],
        );
        let slot = catalog.standalone_slot("merge:combined").expect("baked");
        let flags = catalog.cull_flags()[slot as usize];
        assert_eq!(
            flags.cull_mask(),
            (1u8 << Direction::North as u8)
                | (1u8 << Direction::West as u8)
                | (1u8 << Direction::South as u8)
        );
        assert!(flags.has_uncullable());
    }

    #[test]
    fn model_slots_at_small_matches_models_at_inline_and_spilled() {
        let model_for = |name: &str, cull: Option<&str>| {
            let mut face = serde_json::json!({"texture": "#all"});
            if let Some(c) = cull {
                face["cullface"] = Value::String(c.to_owned());
            }
            let json = serde_json::json!({
                "textures": {"all": "horizon:block/test"},
                "elements": [{"from": [0, 0, 0], "to": [16, 16, 16], "faces": {"up": face}}]
            })
            .to_string();
            let model = horizon_assets::model::CuboidModel::from_json(&json).unwrap();
            let library = horizon_assets::resolve::ModelLibrary::new(BTreeMap::from([(
                name.to_owned(),
                model,
            )]))
            .unwrap();
            let baked = bake_resolved(
                &mut Sprites::default(),
                &library.resolve(name).unwrap(),
                [0; 3],
                false,
            )
            .unwrap();
            (
                Variant {
                    model: name.to_owned(),
                    rotations: [0; 3],
                    uv_lock: false,
                },
                baked,
            )
        };
        let baked = vec![
            model_for("horizon:a", Some("up")),
            model_for("horizon:b", Some("north")),
            model_for("horizon:c", None),
        ];
        let map_index = |v: &Variant| match v.model.as_str() {
            "horizon:a" => 0u32,
            "horizon:b" => 1u32,
            _ => 2u32,
        };
        let single_def =
            BlockStateDefinition::from_json(r#"{"variants":{"":{"model":"horizon:a"}}}"#).unwrap();
        let weighted_def = BlockStateDefinition::from_json(
            r#"{"variants":{"":[{"model":"horizon:a","weight":1},{"model":"horizon:b","weight":3}]}}"#,
        )
        .unwrap();
        let multi_def = BlockStateDefinition::from_json(
            r#"{"multipart":[{"apply":{"model":"horizon:a"}},{"apply":{"model":"horizon:b"}},{"apply":{"model":"horizon:c"}}]}"#,
        )
        .unwrap();
        let catalog = StateModels {
            choices: vec![
                CompiledChoices::new(&single_def).unwrap().map(map_index),
                CompiledChoices::new(&weighted_def).unwrap().map(map_index),
                CompiledChoices::new(&multi_def).unwrap().map(map_index),
            ],
            bounds: OnceLock::new(),
            cull_flags: OnceLock::new(),
            states: vec![
                Bound(Some((0, SelectedModels::Variant(0)))),
                Bound(Some((1, SelectedModels::Variant(0)))),
                Bound(Some((2, SelectedModels::Multipart(vec![0, 1, 2])))),
            ]
            .into(),
            single_models: vec![Some(0), None, None],
            baked: baked
                .into_iter()
                .map(|(variant, model)| (variant, filled(model)))
                .collect(),
            lazy: None,
            standalone: BTreeMap::new(),
        };

        let first_flags = catalog.cull_flags();
        let second_flags = catalog.cull_flags();
        assert!(std::ptr::eq(first_flags.as_ptr(), second_flags.as_ptr()));
        assert_eq!(first_flags[0].cull_mask(), 1u8 << Direction::Up as u8);
        assert!(!first_flags[0].has_uncullable());
        assert_eq!(first_flags[1].cull_mask(), 1u8 << Direction::North as u8);
        assert!(!first_flags[1].has_uncullable());
        assert_eq!(first_flags[2].cull_mask(), 0);
        assert!(first_flags[2].has_uncullable());

        let mut vec_buf = Vec::new();
        let mut slots_buf = Vec::new();
        let mut inline_buf: smallvec::SmallVec<[u32; 8]> = smallvec::SmallVec::new();
        let mut spill_buf: smallvec::SmallVec<[u32; 2]> = smallvec::SmallVec::new();

        for i in 0..32 {
            let pos = BlockPos::new(i * 7 - 5, i % 16, -i * 11);
            for state_id in [0u32, 1, 2] {
                let id = BlockStateId(state_id);
                catalog.models_at(id, pos, &mut vec_buf).unwrap();
                catalog
                    .model_slots_at_small(id, pos, &mut inline_buf)
                    .unwrap();
                catalog
                    .model_slots_at_small(id, pos, &mut spill_buf)
                    .unwrap();

                assert!(
                    !inline_buf.spilled(),
                    "8-slot buffer must stay on the stack"
                );
                if state_id == 2 {
                    assert!(
                        spill_buf.spilled(),
                        "2-slot buffer must spill for 3-part multipart"
                    );
                }
                let expected: Vec<*const BakedModel> =
                    vec_buf.iter().map(|&m| m as *const BakedModel).collect();
                let got_inline: Vec<*const BakedModel> = inline_buf
                    .iter()
                    .map(|&slot| catalog.model_by_slot(slot).unwrap() as *const BakedModel)
                    .collect();
                let got_spill: Vec<*const BakedModel> = spill_buf
                    .iter()
                    .map(|&slot| catalog.model_by_slot(slot).unwrap() as *const BakedModel)
                    .collect();
                assert_eq!(got_inline, expected);
                assert_eq!(got_spill, expected);
                // The caller-owned slot list the falling-block cache keys by
                // agrees with both, single-model and multipart alike.
                catalog.model_slots_at(id, pos, &mut slots_buf).unwrap();
                assert_eq!(slots_buf.as_slice(), &inline_buf[..]);
            }
        }
    }

    #[test]
    fn models_mut_invalidates_cull_flags_for_face_cull_edits() {
        let json = serde_json::json!({
            "textures": {"all": "horizon:block/test"},
            "elements": [{
                "from": [0, 0, 0], "to": [16, 16, 16],
                "faces": {"north": {"texture": "#all", "cullface": "north"}}
            }]
        })
        .to_string();
        let model = horizon_assets::model::CuboidModel::from_json(&json).unwrap();
        let library = horizon_assets::resolve::ModelLibrary::new(BTreeMap::from([(
            "horizon:panel".to_owned(),
            model,
        )]))
        .unwrap();
        let baked = bake_resolved(
            &mut Sprites::default(),
            &library.resolve("horizon:panel").unwrap(),
            [0; 3],
            false,
        )
        .unwrap();
        let mut catalog = StateModels {
            baked: vec![(
                Variant {
                    model: "horizon:panel".to_owned(),
                    rotations: [0; 3],
                    uv_lock: false,
                },
                filled(baked),
            )],
            ..StateModels::default()
        };

        // Warm cache: single north-culled face.
        let initial = catalog.cull_flags();
        assert_eq!(initial[0].cull_mask(), 1u8 << Direction::North as u8);
        assert!(!initial[0].has_uncullable());
        assert!(std::ptr::eq(
            initial.as_ptr(),
            catalog.cull_flags().as_ptr()
        ));

        // Mutate the yielded `&mut BakedModel` even after the iterator itself has been dropped.
        let (_, model) = catalog.models_mut().next().unwrap();
        model.faces[0].quad.cull = None;
        let uncullable = catalog.cull_flags()[0];
        assert_eq!(uncullable.cull_mask(), 0);
        assert!(uncullable.has_uncullable());

        // Change cull direction from uncullable to south-culled.
        for (_, model) in catalog.models_mut() {
            model.faces[0].quad.cull = Some(Direction::South);
        }
        let south_culled = catalog.cull_flags()[0];
        assert_eq!(south_culled.cull_mask(), 1u8 << Direction::South as u8);
        assert!(!south_culled.has_uncullable());

        // Removing all faces resets flags to empty.
        for (_, model) in catalog.models_mut() {
            model.faces.clear();
        }
        assert_eq!(catalog.cull_flags()[0], CullFlags::EMPTY);
    }
}

#[cfg(test)]
#[path = "catalog/bounds_tests.rs"]
mod bounds_tests;

#[cfg(test)]
#[path = "catalog/standalone_tests.rs"]
mod standalone_tests;
