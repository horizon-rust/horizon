//! World columns and origin selection for the initial spawn search.
use horizon_client::{
    assets::Properties, collisions::SceneCollisions, world::World, world_spawn::SpawnLevel,
};
use horizon_core::{
    geometry::{Direction, ShapeOp, Vec3, VoxelShape},
    nbt::Tag,
    position::{BlockPos, ChunkPos},
};
use horizon_world::{
    block_collision::BlockCollisionRegistry, collision_context::CollisionContext,
    heightmap::HeightmapType, worldgen::terrain::TerrainBlockStates,
};

/// The loaded world as the spawn searches query it.
pub struct Columns<'a, 'r> {
    pub world: &'a World,
    pub properties: &'a Properties,
    pub binding: &'a BlockCollisionRegistry<'r>,
    pub has_ceiling: bool,
    /// `ChunkGenerator.getSpawnHeight` (64 for the vanilla generators).
    pub spawn_height: i32,
}
impl SpawnLevel for Columns<'_, '_> {
    fn min_y(&self) -> i32 {
        self.world.bottom_y()
    }
    fn height(&self, kind: HeightmapType, x: i32, z: i32) -> i32 {
        (self.world.bottom_y()..self.world.top_y())
            .rev()
            .find(|&y| kind.is_opaque(self.properties.heightmap_state(self.world.block(x, y, z))))
            .map_or(self.world.bottom_y(), |y| y + 1)
    }
    fn has_fluid(&self, x: i32, y: i32, z: i32) -> bool {
        use horizon_world::heightmap::HeightmapState;
        self.properties
            .heightmap_state(self.world.block(x, y, z))
            .has_fluid()
    }
    fn top_face_full(&self, x: i32, y: i32, z: i32) -> bool {
        let mut scene = SceneCollisions {
            world: self.world,
            binding: self.binding,
            subject: None,
        };
        let state = self.world.block(x, y, z);
        let Ok(shape) = self.binding.collision_shape_with_context(
            &mut scene,
            state,
            BlockPos::new(x, y, z),
            &CollisionContext::empty(false),
        ) else {
            return false;
        };
        shape.face_shape(Direction::Up).is_ok_and(|face| {
            VoxelShape::block()
                .join_is_not_empty(&face, ShapeOp::XOR)
                .is_ok_and(|differs| !differs)
        })
    }
    fn has_ceiling(&self) -> bool {
        self.has_ceiling
    }
    fn spawn_height(&self) -> i32 {
        self.spawn_height
    }
}

/// A preset can move the first chunk of the search, never the final player
/// position. The preset id and its edited stem come from the same saved world.
pub fn preset_spawn_chunk(
    settings: &Tag,
    seed: i64,
    border: &horizon_client::worldborder::WorldBorder,
) -> Option<ChunkPos> {
    let Tag::String(preset) = settings.get("horizon:world_preset")? else {
        return None;
    };
    let provider = mod_api::__private::preset_spawn_center(&preset.to_string().ok()?)?;
    let Tag::Compound(stem) = settings.get("dimensions")?.get("minecraft:overworld")? else {
        return None;
    };
    let [x, z] = provider.center(seed, stem)?;
    border
        .contains(f64::from(x) + 0.5, f64::from(z) + 0.5)
        .then(|| BlockPos::new(x, 0, z).chunk())
}

/// Vec3.atBottomCenterOf.
pub fn bottom_center(pos: [i32; 3]) -> Vec3 {
    Vec3::new(
        f64::from(pos[0]) + 0.5,
        f64::from(pos[1]),
        f64::from(pos[2]) + 0.5,
    )
}
