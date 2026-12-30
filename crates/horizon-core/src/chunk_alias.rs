//! Chunk aliases: a level whose chunk positions name other, stored chunks.
//!
//! A level may say that chunk (`cx`, `cz`) is the same chunk as a stored one, moved by a whole
//! number of chunks: a block at any alias of a position is the block stored at the stored one.
//! The level keeps each stored chunk once, and everything keyed by a position (chunks, blocks,
//! block entities, scheduled ticks, block events) reads and writes it from any alias. A level
//! whose X repeats is one alias; a torus is another. An alias moves every chunk near a position
//! with it, so code may map a place's centre and keep its neighbourhood: chunks that name the same
//! stored chunk have neighbours that do too. Vanilla levels have none, and every lookup then takes
//! the path it always did.

use crate::chunk_topology::LevelTopology;
use std::sync::Arc;

/// Which stored chunk each chunk position of a level names.
pub trait ChunkAlias: std::fmt::Debug + Send + Sync {
    /// A stable identifier for this alias implementation and its configuration.
    /// Stateless aliases may use the default; aliases with constructor data must override it.
    fn compatibility_key(&self) -> String {
        std::any::type_name::<Self>().to_owned()
    }
    /// The stored chunk that chunk (`cx`, `cz`) names: itself, when it is stored. Pure, stored
    /// chunks name themselves (`stored(stored(c)) == stored(c)`), and the neighbourhood moves
    /// along: `stored(c + d) == stored(stored(c) + d)` for every offset `d`. One chunk mapped
    /// elsewhere on its own, or two regions linked at a seam, is not an alias.
    fn stored(&self, cx: i32, cz: i32) -> [i32; 2];
    /// Each other position naming stored chunk (`cx`, `cz`) within `reach` chunks (Chebyshev)
    /// of a stored chunk: where the stored chunks meet their aliases. Code that keeps what is near
    /// a place at stored positions asks a stored chunk's nearness at these as well (streaming
    /// keeps a chunk across an aliased edge from the player).
    fn aliases_near(&self, cx: i32, cz: i32, reach: i32, out: &mut dyn FnMut([i32; 2]));
    /// Whether any copy of a stored chunk lies in an inclusive rectangle of chunk coordinates.
    /// Answer without walking the rectangle. Return `None` if a bounded test is unavailable.
    /// The client can still probe small boxes and reduce them by proven periods.
    fn intersects_chunk_box(&self, cx: i32, cz: i32, min: [i32; 2], max: [i32; 2]) -> Option<bool> {
        let _ = (cx, cz, min, max);
        None
    }
    /// The alias of stored chunk (`cx`, `cz`) nearest block point `near` (x, z): the copy meant
    /// when a thing kept at a stored position (a block tick, a piston, a lodestone) acts on
    /// entities, which stay wherever they walked. Itself, by default.
    fn nearest(&self, cx: i32, cz: i32, near: [f64; 2]) -> [i32; 2] {
        let _ = near;
        [cx, cz]
    }
}

/// A level's chunk alias and coordinate topology, or none: what storage keys by. Cheap to clone.
#[derive(Clone, Debug, Default)]
pub struct LevelAlias {
    alias: Option<Arc<dyn ChunkAlias>>,
    topology: LevelTopology,
}

impl LevelAlias {
    /// No alias or topology.
    pub const NONE: Self = Self {
        alias: None,
        topology: LevelTopology::NONE,
    };

    /// Install a chunk alias, preserving the existing no-topology behavior.
    pub fn new(alias: Option<Arc<dyn ChunkAlias>>) -> Self {
        Self::with_topology(alias, LevelTopology::NONE)
    }

    /// Install a chunk alias and a coordinate topology for the same level.
    ///
    /// A topology takes precedence over an alias because both describe the level's
    /// logical-to-stored coordinate mapping. This keeps old alias mixins working
    /// when no topology is registered, while a finite topology can provide its own
    /// seam-aware mapping.
    pub fn with_topology(alias: Option<Arc<dyn ChunkAlias>>, topology: LevelTopology) -> Self {
        #[cfg(debug_assertions)]
        if let Some(alias) = &alias {
            probe_idempotent(alias.as_ref());
        }
        #[cfg(debug_assertions)]
        topology.probe_idempotent();
        let alias = if topology.is_some() { None } else { alias };
        Self { alias, topology }
    }

    /// Whether the level has an alias or topology.
    #[inline(always)]
    pub fn is_some(&self) -> bool {
        self.alias.is_some() || self.topology.is_some()
    }

    /// Whether a legacy whole-chunk alias is installed.
    #[inline(always)]
    pub fn has_legacy_alias(&self) -> bool {
        self.alias.is_some()
    }

    /// Whether a custom topology is installed.
    #[inline(always)]
    pub fn has_topology(&self) -> bool {
        self.topology.is_some()
    }

    /// The level's coordinate topology.
    #[inline(always)]
    pub fn topology(&self) -> &LevelTopology {
        &self.topology
    }

    /// Whether two mappings are the same objects (not merely equivalent mappings).
    pub fn same(&self, other: &Self) -> bool {
        let aliases_same = match (&self.alias, &other.alias) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        };
        aliases_same && self.topology.same(&other.topology)
    }

    /// A stable identifier for the complete mapping, including legacy aliases.
    pub fn compatibility_key(&self) -> String {
        if self.topology.is_some() {
            format!("topology:{}", self.topology.compatibility_key())
        } else if let Some(alias) = &self.alias {
            format!("alias:{}", alias.compatibility_key())
        } else {
            String::new()
        }
    }

    /// The stored chunk (`cx`, `cz`) names.
    #[inline(always)]
    pub fn chunk(&self, cx: i32, cz: i32) -> (i32, i32) {
        if self.topology.is_some() {
            return self.topology.chunk(cx, cz);
        }
        match &self.alias {
            None => (cx, cz),
            Some(alias) => {
                let [x, z] = alias.stored(cx, cz);
                (x, z)
            }
        }
    }

    /// The stored chunk reached by moving `dx`, `dz` logical chunks from (`cx`, `cz`).
    #[inline(always)]
    pub fn neighbor(&self, cx: i32, cz: i32, dx: i32, dz: i32) -> (i32, i32) {
        self.stored_neighbor(cx, cz, dx, dz)
    }

    /// The stored chunk reached by moving a logical chunk step from (`cx`, `cz`).
    #[inline(always)]
    pub fn stored_neighbor(&self, cx: i32, cz: i32, dx: i32, dz: i32) -> (i32, i32) {
        if self.topology.is_some() {
            return self.topology.stored_neighbor(cx, cz, dx, dz);
        }
        self.chunk(cx.wrapping_add(dx), cz.wrapping_add(dz))
    }

    /// The stored chunk reached by moving a logical chunk step from a stored chunk.
    #[inline(always)]
    pub fn stored_neighbor_from_stored(&self, cx: i32, cz: i32, dx: i32, dz: i32) -> (i32, i32) {
        if self.topology.is_some() {
            return self.topology.stored_neighbor_from_stored(cx, cz, dx, dz);
        }
        self.chunk(cx.wrapping_add(dx), cz.wrapping_add(dz))
    }

    /// The logical chunk reached by moving a logical chunk step from (`cx`, `cz`).
    #[inline(always)]
    pub fn logical_neighbor(&self, cx: i32, cz: i32, dx: i32, dz: i32) -> (i32, i32) {
        self.topology.logical_neighbor(cx, cz, dx, dz)
    }

    /// The canonical logical chunk represented by a stored chunk.
    #[inline(always)]
    pub fn logical_chunk(&self, cx: i32, cz: i32) -> (i32, i32) {
        self.topology.logical_chunk(cx, cz)
    }

    /// The logical block represented by a stored block.
    #[inline(always)]
    pub fn logical_block3(&self, x: i32, y: i32, z: i32) -> (i32, i32, i32) {
        self.topology.logical_block(x, y, z)
    }

    /// Map an absolute logical entity coordinate to stored space.
    #[inline]
    pub fn entity(&self, pos: [f64; 3]) -> [f64; 3] {
        self.topology.entity(pos)
    }

    /// Map an absolute stored entity coordinate to logical space.
    #[inline]
    pub fn logical_entity(&self, pos: [f64; 3]) -> [f64; 3] {
        self.topology.logical_entity(pos)
    }

    /// Map a logical entity velocity into stored space.
    #[inline]
    pub fn velocity(&self, pos: [f64; 3], velocity: [f64; 3]) -> [f64; 3] {
        self.topology.stored_velocity(pos, velocity)
    }

    /// Map a stored entity velocity back to logical space.
    #[inline]
    pub fn logical_velocity(&self, pos: [f64; 3], velocity: [f64; 3]) -> [f64; 3] {
        self.topology.logical_velocity(pos, velocity)
    }

    /// [`ChunkAlias::aliases_near`]: none, without an alias or topology.
    #[inline]
    pub fn aliases_near(&self, cx: i32, cz: i32, reach: i32, mut out: impl FnMut((i32, i32))) {
        if self.topology.is_some() {
            self.topology.aliases_near(cx, cz, reach, out);
        } else if let Some(alias) = &self.alias {
            alias.aliases_near(cx, cz, reach, &mut |[x, z]| out((x, z)));
        }
    }

    /// Block (`x`, `y`, `z`) at its topology nearest the nearest of `near`.
    #[inline]
    pub fn nearest_block3(&self, x: i32, y: i32, z: i32, near: &[[f64; 2]]) -> (i32, i32, i32) {
        if self.topology.is_some() {
            return self.topology.nearest_block(x, y, z, near);
        }
        let (x, z) = self.nearest_block(x, z, near);
        (x, y, z)
    }

    /// Whether the stored chunk or any copy falls inside an inclusive chunk rectangle.
    /// Returns `None` when an installed topology cannot answer the image query.
    #[inline]
    pub fn intersects_chunk_box(
        &self,
        cx: i32,
        cz: i32,
        min: [i32; 2],
        max: [i32; 2],
    ) -> Option<bool> {
        if (min[0]..=max[0]).contains(&cx) && (min[1]..=max[1]).contains(&cz) {
            return Some(true);
        }
        if self.topology.is_some() {
            return None;
        }
        match &self.alias {
            Some(alias) => alias.intersects_chunk_box(cx, cz, min, max),
            None => Some(false),
        }
    }

    /// Block column (`x`, `z`) at its alias nearest the nearest of `near` (block points, such as
    /// the players): where something kept at a stored position acts on entities. Itself without
    /// an alias or points.
    pub fn nearest_block(&self, x: i32, z: i32, near: &[[f64; 2]]) -> (i32, i32) {
        if self.topology.is_some() {
            let (x, _, z) = self.topology.nearest_block(x, 0, z, near);
            return (x, z);
        }
        let Some(alias) = &self.alias else {
            return (x, z);
        };
        let (cx, cz) = (x >> 4, z >> 4);
        let [sx, sz] = alias.stored(cx, cz);
        let mut best: Option<(f64, i32, i32)> = None;
        // The chunk whose centre is nearest the point moved by the block's place in its chunk is
        // the one whose copy of the block is nearest the point.
        let local = |b: i32| f64::from(b & 15) + 0.5 - 8.0;
        let (ox, oz) = (local(x), local(z));
        for &point in near {
            let [ix, iz] = alias.nearest(sx, sz, [point[0] - ox, point[1] - oz]);
            let (bx, bz) = (x + ((ix - cx) << 4), z + ((iz - cz) << 4));
            let (dx, dz) = (
                f64::from(bx) + 0.5 - point[0],
                f64::from(bz) + 0.5 - point[1],
            );
            let d = dx * dx + dz * dz;
            if best.is_none_or(|(b, ..)| d < b) {
                best = Some((d, bx, bz));
            }
        }
        best.map_or((x, z), |(_, bx, bz)| (bx, bz))
    }

    /// The stored block (`x`, `y`, `z`) names.
    #[inline(always)]
    pub fn block3(&self, x: i32, y: i32, z: i32) -> (i32, i32, i32) {
        if self.topology.is_some() {
            return self.topology.block(x, y, z);
        }
        match &self.alias {
            None => (x, y, z),
            Some(alias) => {
                // The stored chunk's corner plus the offset in the chunk: no intermediate that
                // can overflow at the ends of the i32 range.
                let [sx, sz] = alias.stored(x >> 4, z >> 4);
                (
                    sx.wrapping_shl(4) | (x & 15),
                    y,
                    sz.wrapping_shl(4) | (z & 15),
                )
            }
        }
    }

    /// The stored block for a logical block in a requested logical image.
    #[inline]
    pub fn stored_block_for3(&self, x: i32, y: i32, z: i32, image: (i32, i32)) -> (i32, i32, i32) {
        if self.topology.is_some() {
            return self.topology.block_for(x, y, z, image);
        }
        self.block3(x, y, z)
    }

    /// The logical block represented by a stored block in a requested logical image.
    #[inline]
    pub fn logical_block_for3(&self, x: i32, y: i32, z: i32, image: (i32, i32)) -> (i32, i32, i32) {
        if self.topology.is_some() {
            return self.topology.logical_block_for(x, y, z, image);
        }
        self.logical_block3(x, y, z)
    }

    /// Map an absolute logical entity coordinate to a requested stored image.
    #[inline]
    pub fn stored_entity_for(&self, pos: [f64; 3], image: (i32, i32)) -> [f64; 3] {
        self.topology.stored_entity_for(pos, image)
    }

    /// The logical entity position represented by stored `pos` in an image.
    #[inline]
    pub fn logical_entity_for(&self, pos: [f64; 3], image: (i32, i32)) -> [f64; 3] {
        self.topology.logical_entity_for(pos, image)
    }

    /// Map a logical entity velocity into a requested stored image.
    #[inline]
    pub fn velocity_for(
        &self,
        pos: [f64; 3],
        velocity: [f64; 3],
        image: (i32, i32),
    ) -> [f64; 3] {
        self.topology.stored_velocity_for(
            pos,
            velocity,
            crate::position::ChunkPos::new(image.0, image.1),
        )
    }

    /// Map a stored entity velocity into a requested logical image.
    #[inline]
    pub fn logical_velocity_for(
        &self,
        pos: [f64; 3],
        velocity: [f64; 3],
        image: (i32, i32),
    ) -> [f64; 3] {
        self.topology.logical_velocity_for(
            pos,
            velocity,
            crate::position::ChunkPos::new(image.0, image.1),
        )
    }

    /// Transform a block state from logical to stored orientation for an image.
    #[inline]
    pub fn stored_state_for(&self, state: u32, image: (i32, i32)) -> u32 {
        self.topology.stored_state_for(state, image)
    }

    /// Transform a block state from stored to logical orientation for an image.
    #[inline]
    pub fn logical_state_for(&self, state: u32, image: (i32, i32)) -> u32 {
        self.topology.logical_state_for(state, image)
    }

    /// Transform entity rotation from logical to stored orientation for an image.
    #[inline]
    pub fn stored_rotation_for(&self, rotation: [f32; 2], image: (i32, i32)) -> [f32; 2] {
        self.topology.stored_rotation_for(rotation, image)
    }

    /// Transform entity rotation from stored to logical orientation for an image.
    #[inline]
    pub fn logical_rotation_for(&self, rotation: [f32; 2], image: (i32, i32)) -> [f32; 2] {
        self.topology.logical_rotation_for(rotation, image)
    }

    /// The stored block column (`x`, `z`) names, retaining the old alias API.
    #[inline(always)]
    pub fn block(&self, x: i32, z: i32) -> (i32, i32) {
        let (x, _, z) = self.block3(x, 0, z);
        (x, z)
    }
}

/// The simplest alias: X repeats every `.0` chunks, stored at `0..period`. A ring's inside, say.
/// The period must be positive.
#[derive(Debug)]
pub struct RepeatX(pub i32);

impl ChunkAlias for RepeatX {
    fn compatibility_key(&self) -> String {
        format!("{}:{}", std::any::type_name::<Self>(), self.0)
    }

    fn stored(&self, cx: i32, cz: i32) -> [i32; 2] {
        [cx.rem_euclid(self.0), cz]
    }
    fn aliases_near(&self, cx: i32, cz: i32, reach: i32, out: &mut dyn FnMut([i32; 2])) {
        // Every x = cx + k·period in [-reach, period + reach), however many periods that spans.
        let (period, low, high) = (self.0, -reach, self.0 + reach);
        let mut x = cx + (low - cx).div_euclid(period) * period;
        if x < low {
            x += period;
        }
        while x < high {
            if x != cx {
                out([x, cz]);
            }
            x += period;
        }
    }
    fn intersects_chunk_box(&self, cx: i32, cz: i32, min: [i32; 2], max: [i32; 2]) -> Option<bool> {
        // The first X in this residue class at or beyond the low edge.
        let low = i64::from(min[0]);
        let first = low + (i64::from(cx) - low).rem_euclid(i64::from(self.0));
        Some((min[1]..=max[1]).contains(&cz) && first <= i64::from(max[0]))
    }
    fn nearest(&self, cx: i32, cz: i32, near: [f64; 2]) -> [i32; 2] {
        let (period, middle) = (f64::from(self.0) * 16.0, f64::from(cx) * 16.0 + 8.0);
        [
            cx + ((near[0] - middle) / period).round() as i32 * self.0,
            cz,
        ]
    }
}

/// A debug build's check of [`ChunkAlias::stored`]'s contract at a spread of chunks: a stored
/// chunk names itself (`stored(stored(c)) == stored(c)`). An alias that breaks it would move writes
/// to a chunk that maps on again, so it fails here, at level open, not as lost blocks later.
#[cfg(debug_assertions)]
fn probe_idempotent(alias: &dyn ChunkAlias) {
    const AT: [i32; 9] = [i32::MIN, -1_000_003, -4097, -65, -1, 0, 63, 4099, i32::MAX];
    for x in AT {
        for z in AT {
            let [sx, sz] = alias.stored(x, z);
            assert_eq!(
                alias.stored(sx, sz),
                [sx, sz],
                "a chunk alias must map a stored chunk to itself: ({x}, {z}) is stored at \
                 ({sx}, {sz}), which it maps on again"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An alias that maps a stored chunk on again breaks the contract, and a debug build refuses
    /// it at level open.
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "must map a stored chunk to itself")]
    fn an_alias_that_maps_a_stored_chunk_on_is_refused() {
        #[derive(Debug)]
        struct Shift;
        impl ChunkAlias for Shift {
            fn compatibility_key(&self) -> String {
                "test:shift".to_owned()
            }
            fn stored(&self, cx: i32, cz: i32) -> [i32; 2] {
                [cx.wrapping_add(1), cz]
            }
            fn aliases_near(&self, _: i32, _: i32, _: i32, _: &mut dyn FnMut([i32; 2])) {}
        }
        LevelAlias::new(Some(std::sync::Arc::new(Shift)));
    }

    /// A block at the ends of the i32 range maps without overflowing, flooring as below zero.
    #[test]
    fn a_block_at_the_ends_of_the_range_maps_to_its_stored_chunk() {
        let alias = LevelAlias::new(Some(std::sync::Arc::new(RepeatX(4))));
        assert_eq!(alias.block(i32::MIN, 0), (0, 0));
        assert_eq!(alias.block(i32::MAX, -1), (63, -1));
        assert_eq!(alias.block(-1, 5), (63, 5));
    }

    #[test]
    fn no_alias_is_identity_and_blocks_move_by_their_chunks_offset() {
        let none = LevelAlias::default();
        assert_eq!(none.chunk(-9, 4), (-9, 4));
        assert_eq!(none.block(-130, 7), (-130, 7));
        let ring = LevelAlias::new(Some(Arc::new(RepeatX(4))));
        assert_eq!(ring.chunk(5, -2), (1, -2));
        assert_eq!(ring.chunk(-1, 0), (3, 0));
        // Block -1 is in chunk -1, stored as chunk 3: block 63, same Z.
        assert_eq!(ring.block(-1, -20), (63, -20));
        assert_eq!(ring.block(64 + 17, 3), (17, 3));
        assert_eq!(ring.block(17, 3), (17, 3));
        let mut near = Vec::new();
        ring.aliases_near(0, 5, 2, |at| near.push(at));
        ring.aliases_near(2, 5, 2, |at| near.push(at));
        assert_eq!(near, [(4, 5), (-2, 5)]);
        // A reach past a whole period reaches more than one alias each way.
        near.clear();
        ring.aliases_near(0, 5, 5, |at| near.push(at));
        assert_eq!(near, [(-4, 5), (4, 5), (8, 5)]);
    }

    /// A stored block is meant at its alias nearest the nearest player; without an alias, or with
    /// no player, where it is.
    #[test]
    fn a_stored_block_is_meant_at_its_alias_nearest_the_nearest_player() {
        // X repeats every 64 chunks (1024 blocks).
        let ring = LevelAlias::new(Some(Arc::new(RepeatX(64))));
        assert_eq!(ring.nearest_block(100, 7, &[[1124.5, 0.0]]), (1124, 7));
        assert_eq!(ring.nearest_block(100, 7, &[[-1000.0, 0.0]]), (-924, 7));
        assert_eq!(ring.nearest_block(1000, 7, &[[10.0, 0.0]]), (-24, 7));
        // The nearest of two players: the one 300 blocks off, not the one 600 off.
        assert_eq!(
            ring.nearest_block(100, 7, &[[-500.0, 0.0], [400.0, 0.0]]),
            (100, 7)
        );
        assert_eq!(ring.nearest_block(100, 7, &[]), (100, 7));
        // By the block, not its chunk's centre: block 64 is nearer 35 than block 0 is.
        let small = LevelAlias::new(Some(Arc::new(RepeatX(4))));
        assert_eq!(small.nearest_block(0, 0, &[[35.0, 0.5]]), (64, 0));
        assert_eq!(
            LevelAlias::NONE.nearest_block(100, 7, &[[1124.5, 0.0]]),
            (100, 7)
        );
    }
}
