// Atlas-resolved standalone model geometry, view-distance caches, and frustum culling
// for mod block entities.

/// High bit of a `ModelRef` slot distinguishing a block-state model from a standalone slot.
pub(super) const BLOCK_STATE_SLOT_BIT: u32 = 1 << 31;

pub(super) fn block_state_from_slot(slot: u32) -> Option<BlockStateId> {
    (slot & BLOCK_STATE_SLOT_BIT != 0).then_some(BlockStateId(slot & !BLOCK_STATE_SLOT_BIT))
}

struct CachedBlockStateModel {
    faces: Vec<horizon_client::models::catalog::BakedFace>,
    translucent: bool,
    bounds: [[f32; 3]; 2],
}

/// Atlas-resolved standalone geometry and lazily cached block-state models, indexed by resource
/// generation.
pub(super) struct StandaloneGeometry {
    generation: u64,
    slots: Vec<Option<Vec<super::minecarts::PreparedModelFace>>>,
    translucent: Vec<bool>,
    bounds: Vec<[[f32; 3]; 2]>,
    block_states: std::cell::RefCell<FxHashMap<BlockStateId, CachedBlockStateModel>>,
    fluid_looks: std::cell::RefCell<
        FxHashMap<mod_api::FluidKey, Option<super::native_fluid_render::ResolvedFluidLook>>,
    >,
    /// The mods' declared fluid looks as staged for this geometry's pack: taken when the
    /// geometry is built for the pack being published, so drawing never reads the global
    /// store a later reload is staging into.
    published_fluid_looks:
        std::collections::BTreeMap<String, horizon_mod_package::content::FluidLook>,
    /// Fluid box visuals resolved on first draw in this resource generation, indexed by fluid slot.
    fluid_box_visuals: std::cell::RefCell<
        Vec<Option<Result<super::native_fluid_render::FluidBoxVisual, mod_api::FluidBoxError>>>,
    >,
}

/// Metadata for a resolved model slot (standalone or block state) and its local culling box.
pub(super) struct InstanceSlot {
    pub translucent: bool,
    pub block_state: bool,
    pub bounds: [[f32; 3]; 2],
}

fn baked_face_bounds(faces: &[horizon_client::models::catalog::BakedFace]) -> [[f32; 3]; 2] {
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for face in faces {
        for pos in face.quad.positions {
            for axis in 0..3 {
                min[axis] = min[axis].min(pos[axis]);
                max[axis] = max[axis].max(pos[axis]);
            }
        }
    }
    if min[0].is_finite() {
        [min, max]
    } else {
        [[0.0; 3], [0.0; 3]]
    }
}

fn face_bounds(faces: &[super::minecarts::PreparedModelFace]) -> [[f32; 3]; 2] {
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for face in faces {
        for pos in face.positions() {
            for axis in 0..3 {
                min[axis] = min[axis].min(pos[axis]);
                max[axis] = max[axis].max(pos[axis]);
            }
        }
    }
    if min[0].is_finite() {
        [min, max]
    } else {
        [[0.0; 3], [0.0; 3]]
    }
}

impl StandaloneGeometry {
    pub(super) fn new(pack: &super::PackResources, gui: &super::UiResources) -> Self {
        let catalog = &pack.render.model_catalog;
        let mut slots = Vec::new();
        let mut translucent = Vec::new();
        let mut bounds = Vec::new();
        for slot in catalog.standalone_slots() {
            let index = slot as usize;
            if slots.len() <= index {
                slots.resize_with(index + 1, || None);
                translucent.resize(index + 1, false);
                bounds.resize(index + 1, [[0.0; 3], [0.0; 3]]);
            }

            let model = catalog.model_by_slot(slot).expect("standalone slot exists");
            let prepared: Vec<_> = model
                .faces
                .iter()
                .filter_map(|face| {
                    let sprite = pack
                        .layer_names
                        .get(&face.layer)
                        .and_then(|name| gui.atlas.sprites.get(name))?;
                    Some(super::minecarts::PreparedModelFace::new(
                        &face.quad, *sprite,
                    ))
                })
                .collect();
            translucent[index] = model.faces.iter().any(|face| face.translucent);
            bounds[index] = face_bounds(&prepared);
            slots[index] = Some(prepared);
        }
        Self {
            generation: pack.render.generation,
            slots,
            translucent,
            bounds,
            block_states: std::cell::RefCell::new(FxHashMap::default()),
            fluid_looks: std::cell::RefCell::new(FxHashMap::default()),
            published_fluid_looks: horizon_client::mod_content::fluid_looks_snapshot(),
            fluid_box_visuals: std::cell::RefCell::new(Vec::new()),
        }
    }

    /// Cached still-fluid box visual for `slot` in this resource generation, resolving on first
    /// draw so a resource reload resolves each look anew.
    pub(super) fn fluid_box_visual(
        &self,
        slot: u32,
        resolve: impl FnOnce() -> Result<
            super::native_fluid_render::FluidBoxVisual,
            mod_api::FluidBoxError,
        >,
    ) -> Result<super::native_fluid_render::FluidBoxVisual, mod_api::FluidBoxError> {
        let index = slot as usize;
        if let Some(Some(cached)) = self.fluid_box_visuals.borrow().get(index).copied() {
            return cached;
        }
        let resolved = resolve();
        let mut table = self.fluid_box_visuals.borrow_mut();
        if table.len() <= index {
            table.resize(index + 1, None);
        }
        table[index] = Some(resolved);
        resolved
    }

    /// How the fluid `id` looks in this geometry's published generation, when a mod
    /// declares it there.
    pub(super) fn published_fluid_look(
        &self,
        id: &str,
    ) -> Option<horizon_mod_package::content::FluidLook> {
        self.published_fluid_looks.get(id).cloned()
    }

    pub(super) fn with_fluid_look<R>(
        &self,
        key: mod_api::FluidKey,
        resolve: impl FnOnce() -> Option<super::native_fluid_render::ResolvedFluidLook>,
        read: impl FnOnce(Option<&super::native_fluid_render::ResolvedFluidLook>) -> R,
    ) -> R {
        let mut cache = self.fluid_looks.borrow_mut();
        let entry = cache.entry(key).or_insert_with(resolve);
        read(entry.as_ref())
    }

    pub(super) fn instance_slot(&self, slot: u32) -> Option<InstanceSlot> {
        if let Some(state) = block_state_from_slot(slot) {
            let cache = self.block_states.borrow();
            let cached = cache.get(&state)?;
            return Some(InstanceSlot {
                translucent: cached.translucent,
                block_state: true,
                bounds: cached.bounds,
            });
        }
        let index = slot as usize;
        self.slots.get(index)?.is_some().then_some(InstanceSlot {
            translucent: self.translucent[index],
            block_state: false,
            bounds: self.bounds[index],
        })
    }

    pub(super) fn with_block_state_faces<R>(
        &self,
        state: BlockStateId,
        f: impl FnOnce(&[horizon_client::models::catalog::BakedFace]) -> R,
    ) -> Option<R> {
        let cache = self.block_states.borrow();
        let cached = cache.get(&state)?;
        Some(f(&cached.faces))
    }

    pub(super) fn faces(&self, slot: u32) -> Option<&[super::minecarts::PreparedModelFace]> {
        self.slots.get(slot as usize)?.as_deref()
    }

    pub(super) fn generation(&self) -> u64 {
        self.generation
    }

    /// Vertices and per-slot index ranges for the generation's GPU buffer.
    pub(super) fn prepared_upload(
        &self,
    ) -> (
        Vec<horizon_client::gfx::PreparedModelVertex>,
        Vec<Option<(u32, u32)>>,
    ) {
        let mut vertices = Vec::new();
        let mut ranges = Vec::new();
        for slot in &self.slots {
            let Some(faces) = slot else {
                ranges.push(None);
                continue;
            };
            let index_start = vertices.len() as u32 / 4 * 6;
            for face in faces {
                for corner in 0..4 {
                    vertices.push(face.gpu_vertex(corner));
                }
            }
            let index_count = vertices.len() as u32 / 4 * 6 - index_start;
            ranges.push((index_count > 0).then_some((index_start, index_count)));
        }
        (vertices, ranges)
    }
}

/// `BlockEntityRenderer.getViewDistance`'s default, in blocks.
const VIEW_DISTANCE: f64 = 64.0;

/// Each mod block entity's view distance (`BlockEntityRenderer.getViewDistance`), by block
/// state, as the parts answered `native_block_entity_view_distance` once for each mod block;
/// states with none keep [`VIEW_DISTANCE`]. `furthest` is how far block entities are gathered.
pub(super) struct ViewDistances {
    by_state: FxHashMap<u32, f64>,
    furthest: f64,
}

impl ViewDistances {
    /// The distances of the block states `states` (id, block): `ask` is asked once for each
    /// mod block, never for vanilla's, and an answer that isn't finite and above 0 keeps
    /// [`VIEW_DISTANCE`].
    fn of_states<'a>(
        states: impl Iterator<Item = (u32, &'a str)>,
        mut ask: impl FnMut(&str) -> f64,
    ) -> Self {
        let mut by_block: FxHashMap<&str, f64> = FxHashMap::default();
        let mut by_state = FxHashMap::default();
        for (state, block) in states {
            if block.starts_with("minecraft:") {
                continue;
            }
            let distance = *by_block.entry(block).or_insert_with(|| {
                let distance = ask(block);
                if distance.is_finite() && distance > 0.0 {
                    distance
                } else {
                    VIEW_DISTANCE
                }
            });
            if distance != VIEW_DISTANCE {
                by_state.insert(state, distance);
            }
        }
        let furthest = by_state.values().copied().fold(VIEW_DISTANCE, f64::max);
        Self { by_state, furthest }
    }
    /// How far the block entity of `state` draws.
    fn of(&self, state: u32) -> f64 {
        self.by_state.get(&state).copied().unwrap_or(VIEW_DISTANCE)
    }
}
/// A mod block entity's bounds until its mod says otherwise: the block with
/// the block of margin Horizon culls vanilla's block entities with.
const DEFAULT_BOUNDS: [f32; 6] = [-1.0, -1.0, -1.0, 2.0, 2.0, 2.0];

/// Whether `bounds` (min then max, in blocks from `origin`, the block's corner
/// relative to the camera) meet the frustum; an infinite bound always does
/// (NeoForge's `INFINITE_EXTENT_AABB`), as does a frame without a frustum.
fn in_frustum(frustum: Option<&impl Cull>, origin: Vec3, bounds: [f32; 6]) -> bool {
    if bounds.iter().any(|b| !b.is_finite()) {
        return true;
    }
    let min = origin + Vec3::new(bounds[0], bounds[1], bounds[2]);
    let max = origin + Vec3::new(bounds[3], bounds[4], bounds[5]);
    frustum.is_none_or(|f| f.intersects(min, max))
}
