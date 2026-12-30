//! Coordinate topology for finite or otherwise non-planar chunk layouts.
//!
//! [`ChunkAlias`](crate::chunk_alias::ChunkAlias) identifies several logical chunk
//! positions with one stored chunk. A topology is different: it can translate a
//! block across a seam, including a rotation of the X, Y and Z axes. The game
//! keeps chunks in the coordinates returned by [`ChunkTopology::stored_chunk`]
//! and applies [`ChunkTopology::stored_block`] to block and biome reads.

use std::sync::Arc;

use crate::position::{BlockPos, ChunkPos};

fn map_entity(pos: [f64; 3], map: impl Fn(BlockPos) -> BlockPos) -> [f64; 3] {
    let block = BlockPos::new(
        pos[0].floor() as i32,
        pos[1].floor() as i32,
        pos[2].floor() as i32,
    );
    let mapped = map(block);
    [
        pos[0] + (f64::from(mapped.x) - f64::from(block.x)),
        pos[1] + (f64::from(mapped.y) - f64::from(block.y)),
        pos[2] + (f64::from(mapped.z) - f64::from(block.z)),
    ]
}

fn move_entity_to_image(pos: [f64; 3], image: ChunkPos) -> [f64; 3] {
    let x = pos[0].floor() as i32;
    let z = pos[2].floor() as i32;
    [
        pos[0] + f64::from(image.x.wrapping_sub(x >> 4).wrapping_shl(4)),
        pos[1],
        pos[2] + f64::from(image.z.wrapping_sub(z >> 4).wrapping_shl(4)),
    ]
}

/// A level's logical chunk topology.
///
/// The methods are pure because the same topology is called by the game thread,
/// streaming workers and world generation workers at the same time. Implementors
/// must be deterministic for the same coordinates and may not depend on mutable
/// per-call state.
///
/// `stored_chunk` maps a logical chunk key to the chunk that owns its data.
/// A returned stored key is canonical and must be idempotent:
/// `stored_chunk(stored_chunk(pos)) == stored_chunk(pos)`. `stored_block`
/// performs the corresponding block mapping and may rotate or reflect all three
/// axes when a logical position crosses a seam. The default block mapping
/// preserves the block's local X/Z offset in the stored chunk.
///
/// A topology does not change the chunk file format: the returned chunk key is
/// still the key used by storage, saves, tickets and generation.
pub trait ChunkTopology: std::fmt::Debug + Send + Sync + 'static {
    /// The stored chunk that owns logical chunk `pos`.
    fn stored_chunk(&self, pos: ChunkPos) -> ChunkPos;

    /// A stable identifier for the exact mapping implementation and its configuration.
    ///
    /// This value is persisted with worlds that use this topology. It must include every
    /// constructor value that can change coordinate interpretation and change whenever saved
    /// coordinates would be interpreted differently.
    fn compatibility_key(&self) -> String;

    /// The logical chunk represented by stored chunk `pos`.
    ///
    /// This is the inverse used by world generation. When several logical
    /// images name one stored chunk, return the canonical image whose terrain
    /// should be generated there.
    fn logical_chunk(&self, pos: ChunkPos) -> ChunkPos {
        pos
    }

    /// The stored chunk reached by moving a logical chunk step from `logical`.
    ///
    /// The input is in the logical frame, just like [`Self::stored_chunk`].
    /// A topology with a seam rotation can override this when the logical
    /// neighbourhood is not represented by simply mapping the logical neighbour.
    fn stored_neighbor(&self, logical: ChunkPos, dx: i32, dz: i32) -> ChunkPos {
        self.stored_chunk(self.logical_neighbor(logical, dx, dz))
    }

    /// The logical chunk reached by moving a logical chunk step from `logical`.
    fn logical_neighbor(&self, logical: ChunkPos, dx: i32, dz: i32) -> ChunkPos {
        ChunkPos::new(logical.x.wrapping_add(dx), logical.z.wrapping_add(dz))
    }

    /// The stored block corresponding to logical block `pos`.
    ///
    /// Override this for a seam that rotates or reflects the local axes. The
    /// default maps the logical chunk through [`Self::stored_chunk`] and keeps
    /// the local block offset and Y coordinate.
    fn stored_block(&self, pos: BlockPos) -> BlockPos {
        let chunk = self.stored_chunk(pos.chunk());
        BlockPos::new(
            chunk.x.wrapping_shl(4) | (pos.x & 15),
            pos.y,
            chunk.z.wrapping_shl(4) | (pos.z & 15),
        )
    }

    /// The stored block corresponding to logical block `pos` in logical chunk `image`.
    /// The default ignores `image` because `pos` already carries its owning logical chunk.
    fn stored_block_for(&self, pos: BlockPos, _image: ChunkPos) -> BlockPos {
        self.stored_block(pos)
    }

    /// The logical block represented by stored block `pos`.
    ///
    /// A topology that rotates or reflects a seam must override both block
    /// methods so world generation can put stored data back in logical space.
    fn logical_block(&self, pos: BlockPos) -> BlockPos {
        let chunk = self.logical_chunk(pos.chunk());
        BlockPos::new(
            chunk.x.wrapping_shl(4) | (pos.x & 15),
            pos.y,
            chunk.z.wrapping_shl(4) | (pos.z & 15),
        )
    }

    /// Map an absolute entity coordinate across the seam.
    ///
    /// The default preserves the fractional offset from the containing block;
    /// topologies that rotate or reflect axes should override this together with
    /// the block mapping.
    fn stored_entity(&self, pos: [f64; 3]) -> [f64; 3] {
        map_entity(pos, |block| self.stored_block(block))
    }

    /// Map a stored absolute entity coordinate back to logical space.
    fn logical_entity(&self, pos: [f64; 3]) -> [f64; 3] {
        map_entity(pos, |block| self.logical_block(block))
    }

    /// Map a logical entity velocity at `pos` into stored space.
    ///
    /// The position is in logical coordinates and the velocity is a displacement per tick in that
    /// frame. Translation does not affect velocity; a topology with a rotated or reflected seam
    /// should apply the local linear part of its position mapping. Rigid mappings preserve speed.
    fn stored_velocity(&self, _pos: [f64; 3], velocity: [f64; 3]) -> [f64; 3] {
        velocity
    }

    /// Map a stored entity velocity at `pos` back into logical space.
    fn logical_velocity(&self, _pos: [f64; 3], velocity: [f64; 3]) -> [f64; 3] {
        velocity
    }

    /// Map a logical entity velocity into a requested stored image.
    fn stored_velocity_for(
        &self,
        pos: [f64; 3],
        velocity: [f64; 3],
        _image: ChunkPos,
    ) -> [f64; 3] {
        self.stored_velocity(pos, velocity)
    }

    /// Map a stored entity velocity into a requested logical image.
    fn logical_velocity_for(
        &self,
        pos: [f64; 3],
        velocity: [f64; 3],
        _image: ChunkPos,
    ) -> [f64; 3] {
        self.logical_velocity(pos, velocity)
    }

    /// The logical block represented by stored block `pos` in logical chunk `image`.
    /// The default applies [`Self::logical_block`] first, then places its local X/Z
    /// coordinates in `image`; transformed Y and other axes are preserved.
    fn logical_block_for(&self, pos: BlockPos, image: ChunkPos) -> BlockPos {
        let logical = self.logical_block(pos);
        BlockPos::new(
            image.x.wrapping_shl(4) | (logical.x & 15),
            logical.y,
            image.z.wrapping_shl(4) | (logical.z & 15),
        )
    }

    /// Map an absolute logical entity coordinate into the requested stored image.
    fn stored_entity_for(&self, pos: [f64; 3], _image: ChunkPos) -> [f64; 3] {
        self.stored_entity(pos)
    }

    /// Map an absolute stored entity coordinate into the requested logical image.
    /// The default preserves the continuous inverse supplied by [`Self::logical_entity`]
    /// and then moves its X/Z into `image`.
    fn logical_entity_for(&self, pos: [f64; 3], image: ChunkPos) -> [f64; 3] {
        move_entity_to_image(self.logical_entity(pos), image)
    }

    /// Transform a block state from logical to stored orientation.
    fn stored_state(&self, state: u32) -> u32 {
        state
    }

    /// Transform a block state from stored to logical orientation.
    fn logical_state(&self, state: u32) -> u32 {
        state
    }

    fn stored_state_for(&self, state: u32, _image: ChunkPos) -> u32 {
        self.stored_state(state)
    }

    fn logical_state_for(&self, state: u32, _image: ChunkPos) -> u32 {
        self.logical_state(state)
    }

    /// Transform entity yaw and pitch from logical to stored orientation.
    fn stored_rotation(&self, rotation: [f32; 2]) -> [f32; 2] {
        rotation
    }

    /// Transform entity yaw and pitch from stored to logical orientation.
    fn logical_rotation(&self, rotation: [f32; 2]) -> [f32; 2] {
        rotation
    }

    fn stored_rotation_for(&self, rotation: [f32; 2], _image: ChunkPos) -> [f32; 2] {
        self.stored_rotation(rotation)
    }

    fn logical_rotation_for(&self, rotation: [f32; 2], _image: ChunkPos) -> [f32; 2] {
        self.logical_rotation(rotation)
    }

    /// Other logical chunk positions that name `stored` within `reach` chunks.
    /// This is used to keep seam images near a player. Topologies without
    /// duplicate images can leave the default empty.
    fn aliases_near(&self, stored: ChunkPos, reach: i32, out: &mut dyn FnMut(ChunkPos)) {
        let _ = (stored, reach, out);
    }

    /// The logical block position nearest `near` to a stored block. The default
    /// keeps the stored position.
    fn nearest_block(&self, stored: BlockPos, near: &[[f64; 2]]) -> BlockPos {
        let _ = near;
        stored
    }
}

/// A level's installed topology, or none. Cheap to clone and safe to share with
/// generation and streaming workers.
#[derive(Clone, Debug, Default)]
pub struct LevelTopology(Option<Arc<dyn ChunkTopology>>);

impl LevelTopology {
    /// No custom topology.
    pub const NONE: Self = Self(None);

    /// Install `topology` for a level.
    pub fn new(topology: Option<Arc<dyn ChunkTopology>>) -> Self {
        Self(topology)
    }

    /// Whether a custom topology is installed.
    #[inline(always)]
    pub fn is_some(&self) -> bool {
        self.0.is_some()
    }

    /// Whether both values point to the same topology object.
    pub fn same(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    /// A stable identifier for the installed mapping, or an empty string when none is installed.
    pub fn compatibility_key(&self) -> String {
        self.0
            .as_ref()
            .map_or_else(String::new, |topology| topology.compatibility_key())
    }

    #[cfg(debug_assertions)]
    pub(crate) fn probe_idempotent(&self) {
        let Some(topology) = &self.0 else {
            return;
        };
        const AT: [i32; 9] = [i32::MIN, -1_000_003, -4097, -65, -1, 0, 63, 4099, i32::MAX];
        for x in AT {
            for z in AT {
                let stored = topology.stored_chunk(ChunkPos::new(x, z));
                assert_eq!(
                    topology.stored_chunk(stored),
                    stored,
                    "a chunk topology must map a stored chunk to itself: ({x}, {z}) is stored at ({}, {}), which it maps on again",
                    stored.x,
                    stored.z,
                );
            }
        }
    }

    /// The stored chunk for a logical chunk.
    #[inline(always)]
    pub fn chunk(&self, cx: i32, cz: i32) -> (i32, i32) {
        match &self.0 {
            Some(topology) => {
                let pos = topology.stored_chunk(ChunkPos::new(cx, cz));
                (pos.x, pos.z)
            }
            None => (cx, cz),
        }
    }

    /// The canonical logical chunk represented by a stored chunk.
    #[inline(always)]
    pub fn logical_chunk(&self, cx: i32, cz: i32) -> (i32, i32) {
        match &self.0 {
            Some(topology) => {
                let pos = topology.logical_chunk(ChunkPos::new(cx, cz));
                (pos.x, pos.z)
            }
            None => (cx, cz),
        }
    }

    /// The stored chunk reached by moving a logical chunk step from `logical`.
    #[inline(always)]
    pub fn stored_neighbor(&self, cx: i32, cz: i32, dx: i32, dz: i32) -> (i32, i32) {
        match &self.0 {
            Some(topology) => {
                let pos = topology.stored_neighbor(ChunkPos::new(cx, cz), dx, dz);
                (pos.x, pos.z)
            }
            None => (cx.wrapping_add(dx), cz.wrapping_add(dz)),
        }
    }

    /// The stored chunk reached by moving a logical chunk step from `stored`.
    #[inline(always)]
    pub fn stored_neighbor_from_stored(&self, cx: i32, cz: i32, dx: i32, dz: i32) -> (i32, i32) {
        let logical = self.logical_chunk(cx, cz);
        self.stored_neighbor(logical.0, logical.1, dx, dz)
    }

    /// The logical chunk reached by moving a logical chunk step from `logical`.
    #[inline(always)]
    pub fn logical_neighbor(&self, cx: i32, cz: i32, dx: i32, dz: i32) -> (i32, i32) {
        match &self.0 {
            Some(topology) => {
                let pos = topology.logical_neighbor(ChunkPos::new(cx, cz), dx, dz);
                (pos.x, pos.z)
            }
            None => (cx.wrapping_add(dx), cz.wrapping_add(dz)),
        }
    }

    /// The stored block for a logical block.
    #[inline(always)]
    pub fn block(&self, x: i32, y: i32, z: i32) -> (i32, i32, i32) {
        match &self.0 {
            Some(topology) => {
                let pos = topology.stored_block(BlockPos::new(x, y, z));
                (pos.x, pos.y, pos.z)
            }
            None => (x, y, z),
        }
    }

    #[inline]
    pub fn block_for(&self, x: i32, y: i32, z: i32, image: (i32, i32)) -> (i32, i32, i32) {
        match &self.0 {
            Some(topology) => {
                let pos = topology
                    .stored_block_for(BlockPos::new(x, y, z), ChunkPos::new(image.0, image.1));
                (pos.x, pos.y, pos.z)
            }
            None => (x, y, z),
        }
    }

    /// The logical block represented by a stored block.
    #[inline(always)]
    pub fn logical_block(&self, x: i32, y: i32, z: i32) -> (i32, i32, i32) {
        match &self.0 {
            Some(topology) => {
                let pos = topology.logical_block(BlockPos::new(x, y, z));
                (pos.x, pos.y, pos.z)
            }
            None => (x, y, z),
        }
    }

    /// The logical block represented by stored block `pos` for the requested image.
    #[inline]
    pub fn logical_block_for(&self, x: i32, y: i32, z: i32, image: (i32, i32)) -> (i32, i32, i32) {
        match &self.0 {
            Some(topology) => {
                let pos = topology
                    .logical_block_for(BlockPos::new(x, y, z), ChunkPos::new(image.0, image.1));
                (pos.x, pos.y, pos.z)
            }
            None => (x, y, z),
        }
    }

    #[inline]
    pub fn logical_entity_for(&self, pos: [f64; 3], image: (i32, i32)) -> [f64; 3] {
        self.0.as_ref().map_or(pos, |topology| {
            topology.logical_entity_for(pos, ChunkPos::new(image.0, image.1))
        })
    }

    #[inline]
    pub fn stored_entity_for(&self, pos: [f64; 3], image: (i32, i32)) -> [f64; 3] {
        self.0.as_ref().map_or(pos, |topology| {
            topology.stored_entity_for(pos, ChunkPos::new(image.0, image.1))
        })
    }

    #[inline]
    pub fn stored_velocity_for(
        &self,
        pos: [f64; 3],
        velocity: [f64; 3],
        image: (i32, i32),
    ) -> [f64; 3] {
        self.0.as_ref().map_or(velocity, |topology| {
            topology.stored_velocity_for(pos, velocity, ChunkPos::new(image.0, image.1))
        })
    }

    #[inline]
    pub fn logical_velocity_for(
        &self,
        pos: [f64; 3],
        velocity: [f64; 3],
        image: (i32, i32),
    ) -> [f64; 3] {
        self.0.as_ref().map_or(velocity, |topology| {
            topology.logical_velocity_for(pos, velocity, ChunkPos::new(image.0, image.1))
        })
    }

    #[inline]
    pub fn stored_state(&self, state: u32) -> u32 {
        self.0
            .as_ref()
            .map_or(state, |topology| topology.stored_state(state))
    }

    #[inline]
    pub fn logical_state(&self, state: u32) -> u32 {
        self.0
            .as_ref()
            .map_or(state, |topology| topology.logical_state(state))
    }

    #[inline]
    pub fn stored_rotation(&self, rotation: [f32; 2]) -> [f32; 2] {
        self.0
            .as_ref()
            .map_or(rotation, |topology| topology.stored_rotation(rotation))
    }

    #[inline]
    pub fn logical_rotation(&self, rotation: [f32; 2]) -> [f32; 2] {
        self.0
            .as_ref()
            .map_or(rotation, |topology| topology.logical_rotation(rotation))
    }

    #[inline]
    pub fn stored_state_for(&self, state: u32, image: (i32, i32)) -> u32 {
        self.0.as_ref().map_or(state, |topology| {
            topology.stored_state_for(state, ChunkPos::new(image.0, image.1))
        })
    }

    #[inline]
    pub fn logical_state_for(&self, state: u32, image: (i32, i32)) -> u32 {
        self.0.as_ref().map_or(state, |topology| {
            topology.logical_state_for(state, ChunkPos::new(image.0, image.1))
        })
    }

    #[inline]
    pub fn stored_rotation_for(&self, rotation: [f32; 2], image: (i32, i32)) -> [f32; 2] {
        self.0.as_ref().map_or(rotation, |topology| {
            topology.stored_rotation_for(rotation, ChunkPos::new(image.0, image.1))
        })
    }

    #[inline]
    pub fn logical_rotation_for(&self, rotation: [f32; 2], image: (i32, i32)) -> [f32; 2] {
        self.0.as_ref().map_or(rotation, |topology| {
            topology.logical_rotation_for(rotation, ChunkPos::new(image.0, image.1))
        })
    }

    /// Map an absolute entity coordinate across the seam.
    #[inline]
    pub fn entity(&self, pos: [f64; 3]) -> [f64; 3] {
        self.0
            .as_ref()
            .map_or(pos, |topology| topology.stored_entity(pos))
    }

    /// Map a stored absolute entity coordinate back to logical space.
    #[inline]
    pub fn logical_entity(&self, pos: [f64; 3]) -> [f64; 3] {
        self.0
            .as_ref()
            .map_or(pos, |topology| topology.logical_entity(pos))
    }

    /// Map a logical entity velocity into stored space.
    #[inline]
    pub fn stored_velocity(&self, pos: [f64; 3], velocity: [f64; 3]) -> [f64; 3] {
        self.0
            .as_ref()
            .map_or(velocity, |topology| topology.stored_velocity(pos, velocity))
    }

    /// Map a stored entity velocity back to logical space.
    #[inline]
    pub fn logical_velocity(&self, pos: [f64; 3], velocity: [f64; 3]) -> [f64; 3] {
        self.0
            .as_ref()
            .map_or(velocity, |topology| topology.logical_velocity(pos, velocity))
    }

    /// Other logical chunk positions naming a stored chunk near it.
    #[inline]
    pub fn aliases_near(&self, cx: i32, cz: i32, reach: i32, mut out: impl FnMut((i32, i32))) {
        if let Some(topology) = &self.0 {
            topology.aliases_near(ChunkPos::new(cx, cz), reach, &mut |pos| out((pos.x, pos.z)));
        }
    }

    /// The logical block position nearest `near` to a stored block.
    pub fn nearest_block(&self, x: i32, y: i32, z: i32, near: &[[f64; 2]]) -> (i32, i32, i32) {
        match &self.0 {
            Some(topology) => {
                let pos = topology.nearest_block(BlockPos::new(x, y, z), near);
                (pos.x, pos.y, pos.z)
            }
            None => (x, y, z),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct Identity;

    impl ChunkTopology for Identity {
        fn stored_chunk(&self, pos: ChunkPos) -> ChunkPos {
            pos
        }

        fn compatibility_key(&self) -> String {
            "test:identity".into()
        }
    }

    #[derive(Debug)]
    struct FlipY;

    impl ChunkTopology for FlipY {
        fn stored_chunk(&self, pos: ChunkPos) -> ChunkPos {
            pos
        }

        fn compatibility_key(&self) -> String {
            "test:flip-y".into()
        }

        fn stored_block(&self, pos: BlockPos) -> BlockPos {
            BlockPos::new(pos.x, pos.y.wrapping_neg().wrapping_sub(1), pos.z)
        }

        fn logical_block(&self, pos: BlockPos) -> BlockPos {
            self.stored_block(pos)
        }

        fn stored_entity(&self, pos: [f64; 3]) -> [f64; 3] {
            [pos[0], -pos[1], pos[2]]
        }

        fn logical_entity(&self, pos: [f64; 3]) -> [f64; 3] {
            self.stored_entity(pos)
        }
    }

    #[derive(Debug)]
    struct FlipXZ;

    impl ChunkTopology for FlipXZ {
        fn stored_chunk(&self, pos: ChunkPos) -> ChunkPos {
            pos
        }

        fn compatibility_key(&self) -> String {
            "test:flip-xz".into()
        }

        fn stored_block(&self, pos: BlockPos) -> BlockPos {
            BlockPos::new(
                pos.x.wrapping_neg().wrapping_sub(1),
                pos.y,
                pos.z.wrapping_neg().wrapping_sub(1),
            )
        }

        fn logical_block(&self, pos: BlockPos) -> BlockPos {
            self.stored_block(pos)
        }

        fn stored_entity(&self, pos: [f64; 3]) -> [f64; 3] {
            [-pos[0], pos[1], -pos[2]]
        }

        fn logical_entity(&self, pos: [f64; 3]) -> [f64; 3] {
            self.stored_entity(pos)
        }

        fn stored_velocity(&self, _pos: [f64; 3], velocity: [f64; 3]) -> [f64; 3] {
            [-velocity[0], velocity[1], -velocity[2]]
        }

        fn logical_velocity(&self, _pos: [f64; 3], velocity: [f64; 3]) -> [f64; 3] {
            self.stored_velocity([0.0; 3], velocity)
        }

        fn stored_rotation(&self, rotation: [f32; 2]) -> [f32; 2] {
            [rotation[0] + 180.0, rotation[1]]
        }

        fn logical_rotation(&self, rotation: [f32; 2]) -> [f32; 2] {
            [rotation[0] - 180.0, rotation[1]]
        }
    }

    #[derive(Debug)]
    struct QuarterTurn;

    impl ChunkTopology for QuarterTurn {
        fn stored_chunk(&self, pos: ChunkPos) -> ChunkPos {
            pos
        }

        fn compatibility_key(&self) -> String {
            "test:quarter-turn".into()
        }

        fn stored_block(&self, pos: BlockPos) -> BlockPos {
            BlockPos::new(pos.z & 15, pos.y, 15 - (pos.x & 15))
        }

        fn logical_block(&self, pos: BlockPos) -> BlockPos {
            BlockPos::new(15 - (pos.z & 15), pos.y, pos.x & 15)
        }

        fn stored_entity(&self, pos: [f64; 3]) -> [f64; 3] {
            [pos[2], pos[1], 16.0 - pos[0]]
        }

        fn logical_entity(&self, pos: [f64; 3]) -> [f64; 3] {
            [16.0 - pos[2], pos[1], pos[0]]
        }

        fn stored_velocity(&self, _pos: [f64; 3], velocity: [f64; 3]) -> [f64; 3] {
            [velocity[2], velocity[1], -velocity[0]]
        }

        fn logical_velocity(&self, _pos: [f64; 3], velocity: [f64; 3]) -> [f64; 3] {
            [-velocity[2], velocity[1], velocity[0]]
        }

        fn stored_rotation(&self, rotation: [f32; 2]) -> [f32; 2] {
            [rotation[0] + 90.0, rotation[1]]
        }

        fn logical_rotation(&self, rotation: [f32; 2]) -> [f32; 2] {
            [rotation[0] - 90.0, rotation[1]]
        }
    }

    #[derive(Debug)]
    struct RepeatX;

    impl ChunkTopology for RepeatX {
        fn stored_chunk(&self, pos: ChunkPos) -> ChunkPos {
            ChunkPos::new(pos.x.rem_euclid(4), pos.z)
        }

        fn compatibility_key(&self) -> String {
            "test:repeat-x:4".into()
        }
    }

    #[test]
    fn identity_topology_keeps_the_coordinate_frames() {
        let topology = LevelTopology::new(Some(Arc::new(Identity)));
        assert_eq!(topology.chunk(-5, 2), (-5, 2));
        assert_eq!(topology.logical_chunk(-5, 2), (-5, 2));
        assert_eq!(topology.stored_neighbor(3, 2, 1, -1), (4, 1));
        assert_eq!(topology.block(1, 2, -1), (1, 2, -1));
        assert_eq!(topology.entity([1.25, 2.5, -0.75]), [1.25, 2.5, -0.75]);
        assert_eq!(topology.compatibility_key(), "test:identity");
    }

    #[test]
    fn reflected_y_maps_blocks_and_entity_fractions() {
        let topology = LevelTopology::new(Some(Arc::new(FlipY)));
        assert_eq!(topology.block(1, 2, -1), (1, -3, -1));
        assert_eq!(topology.entity([1.25, 2.5, -0.75]), [1.25, -2.5, -0.75]);
        assert_eq!(
            topology.logical_entity([1.25, -2.5, -0.75]),
            [1.25, 2.5, -0.75]
        );
    }

    #[test]
    fn identity_entity_mapping_keeps_boundary_coordinates_in_their_chunk() {
        let topology = LevelTopology::new(Some(Arc::new(Identity)));
        let x = f64::from_bits(16.0_f64.to_bits() - 1);
        assert_eq!(topology.entity([x, 0.25, 0.25]), [x, 0.25, 0.25]);
    }

    #[test]
    fn reflected_y_maps_blocks_and_entity_images_with_non_half_offsets() {
        let topology = LevelTopology::new(Some(Arc::new(FlipY)));
        assert_eq!(topology.block(1, 2, -1), (1, -3, -1));
        assert_eq!(topology.entity([1.25, 2.25, -0.75]), [1.25, -2.25, -0.75]);
        assert_eq!(
            topology.logical_entity([1.25, -2.25, -0.75]),
            [1.25, 2.25, -0.75]
        );
        assert_eq!(topology.logical_block_for(1, -3, 1, (0, 0)), (1, 2, 1));
        assert_eq!(
            topology.logical_entity_for([1.25, -2.25, 1.25], (0, 0)),
            [1.25, 2.25, 1.25]
        );
    }

    #[test]
    fn xz_reflection_transforms_blocks_entities_and_rotation() {
        let topology = LevelTopology::new(Some(Arc::new(FlipXZ)));
        assert_eq!(topology.block(1, 2, -2), (-2, 2, 1));
        assert_eq!(topology.entity([1.25, 2.5, -2.25]), [-1.25, 2.5, 2.25]);
        assert_eq!(
            topology.stored_velocity([1.25, 2.5, -2.25], [1.0, 2.0, -3.0]),
            [-1.0, 2.0, 3.0]
        );
        assert_eq!(
            topology.logical_velocity([-1.25, 2.5, 2.25], [-1.0, 2.0, 3.0]),
            [1.0, 2.0, -3.0]
        );
        assert_eq!(topology.stored_rotation([10.0, 20.0]), [190.0, 20.0]);
        assert_eq!(topology.logical_rotation([190.0, 20.0]), [10.0, 20.0]);
    }

    #[test]
    fn seam_rotation_transforms_blocks_entities_and_rotation() {
        let topology = LevelTopology::new(Some(Arc::new(QuarterTurn)));
        assert_eq!(topology.block(1, 2, 3), (3, 2, 14));
        assert_eq!(topology.entity([1.25, 2.25, 3.5]), [3.5, 2.25, 14.75]);
        assert_eq!(
            topology.stored_velocity([1.25, 2.25, 3.5], [1.0, 2.0, 3.0]),
            [3.0, 2.0, -1.0]
        );
        assert_eq!(
            topology.logical_velocity([3.5, 2.25, 14.75], [3.0, 2.0, -1.0]),
            [1.0, 2.0, 3.0]
        );
        assert_eq!(topology.stored_rotation([10.0, 20.0]), [100.0, 20.0]);
        assert_eq!(topology.logical_rotation([100.0, 20.0]), [10.0, 20.0]);
    }

    #[test]
    fn repeated_chunks_keep_local_blocks_and_entity_fractions() {
        let topology = LevelTopology::new(Some(Arc::new(RepeatX)));
        assert_eq!(topology.chunk(5, -2), (1, -2));
        assert_eq!(topology.stored_neighbor(3, 0, 1, 0), (0, 0));
        assert_eq!(topology.block(65, 2, -1), (1, 2, -1));
        assert_eq!(topology.entity([65.25, 2.5, -0.75]), [1.25, 2.5, -0.75]);
    }

    #[test]
    fn stored_chunk_keys_are_idempotent_and_topology_wins_over_alias() {
        let topology = LevelTopology::new(Some(Arc::new(RepeatX)));
        let stored = topology.chunk(5, 3);
        assert_eq!(topology.chunk(stored.0, stored.1), stored);
        let alias = crate::chunk_alias::LevelAlias::with_topology(
            Some(Arc::new(crate::chunk_alias::RepeatX(3))),
            topology,
        );
        assert!(!alias.has_legacy_alias());
        assert!(alias.has_topology());
        assert_eq!(alias.chunk(5, 3), (1, 3));
        assert_eq!(alias.intersects_chunk_box(1, 3, [0, 0], [0, 5]), None);
    }
}
