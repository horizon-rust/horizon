//! Weak world lookups shared by the two asynchronous culling workers.
use horizon_client::{chunk::Chunk, world::World};
use std::sync::{Arc, Weak};

pub(super) type ChunkKey = (i32, i32);
const MAX_SNAPSHOT_CHUNKS: i64 = 4_096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ChunkBounds {
    min_x: i32,
    max_x: i32,
    min_z: i32,
    max_z: i32,
}

impl ChunkBounds {
    pub(super) fn new(min_x: i32, max_x: i32, min_z: i32, max_z: i32) -> Option<Self> {
        let width = i64::from(max_x) - i64::from(min_x) + 1;
        let depth = i64::from(max_z) - i64::from(min_z) + 1;
        if width <= 0 || depth <= 0 || width.checked_mul(depth)? > MAX_SNAPSHOT_CHUNKS {
            return None;
        }
        Some(Self {
            min_x,
            max_x,
            min_z,
            max_z,
        })
    }
}

pub(super) struct OcclusionSnapshot {
    chunks: Vec<(ChunkKey, Weak<Chunk>)>,
    opaque_states: Arc<[bool]>,
}

/// Strong references are confined to worker-local slots during a job.
#[derive(Default)]
pub(super) struct ChunkSlot {
    key: Option<ChunkKey>,
    value: Option<Arc<Chunk>>,
}

impl OcclusionSnapshot {
    pub(super) fn new(world: &World, bounds: ChunkBounds, opaque_states: &Arc<[bool]>) -> Self {
        let mut snapshot = Self {
            chunks: Vec::new(),
            opaque_states: Arc::clone(opaque_states),
        };
        snapshot.collect_chunks(world, bounds);
        snapshot
    }

    pub(super) fn refresh(
        self: &mut Arc<Self>,
        world: &World,
        bounds: ChunkBounds,
        opaque_states: &Arc<[bool]>,
    ) {
        if let Some(snapshot) = Arc::get_mut(self) {
            snapshot.chunks.clear();
            snapshot.opaque_states = Arc::clone(opaque_states);
            snapshot.collect_chunks(world, bounds);
        } else {
            // Never copy the outgoing weak list just to discard it.
            *self = Arc::new(Self::new(world, bounds, opaque_states));
        }
    }

    fn collect_chunks(&mut self, world: &World, bounds: ChunkBounds) {
        // Iterate in tuple order so lookup needs no separate sort.
        for x in bounds.min_x..=bounds.max_x {
            for z in bounds.min_z..=bounds.max_z {
                if let Some(chunk) = world.chunks.get(&(x, z)) {
                    self.chunks.push(((x, z), Arc::downgrade(chunk)));
                }
            }
        }
    }

    pub(super) fn chunks_match(&self, world: &World) -> bool {
        self.chunks.iter().all(|(key, expected)| {
            world
                .chunks
                .get(key)
                .is_some_and(|current| std::ptr::eq(expected.as_ptr(), Arc::as_ptr(current)))
        })
    }

    pub(super) fn chunk(&self, key: ChunkKey) -> Option<&Weak<Chunk>> {
        self.chunks
            .binary_search_by_key(&key, |(key, _)| *key)
            .ok()
            .map(|index| &self.chunks[index].1)
    }

    pub(super) fn opaque(&self, pos: [i32; 3], slot: &mut ChunkSlot) -> bool {
        let key = (pos[0] >> 4, pos[2] >> 4);
        if slot.key != Some(key) {
            slot.key = Some(key);
            slot.value = self.chunk(key).and_then(Weak::upgrade);
        }
        let Some(chunk) = &slot.value else {
            return false;
        };
        let state = chunk.block(pos[0] & 15, pos[1], pos[2] & 15);
        self.opaque_states
            .get(state.0 as usize)
            .copied()
            .unwrap_or(false)
    }
}

#[cfg(test)]
pub(super) fn wall(hole: Option<[i32; 3]>) -> (Arc<OcclusionSnapshot>, World) {
    use horizon_client::chunk::ColumnLayout;

    let mut world = World::new(horizon_world::registry::BlockStateId(0), 0);
    for z in [-1, 0] {
        let mut chunk = Chunk::with_layout(0, z, ColumnLayout::VANILLA);
        for y in -1..=0 {
            if hole != Some([4, y, z]) {
                chunk.set(4, y, z & 15, 1);
            }
        }
        world.chunks.insert((0, z), Arc::new(chunk));
    }
    let bounds = ChunkBounds::new(0, 0, -1, 0).unwrap();
    let snapshot = OcclusionSnapshot::new(&world, bounds, &Arc::from([false, true]));
    (Arc::new(snapshot), world)
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_client::chunk::ColumnLayout;

    #[test]
    fn replacing_a_live_chunk_reopens_a_hole_without_changing_an_in_flight_snapshot() {
        let (mut snapshot, mut world) = wall(None);
        let in_flight = Arc::clone(&snapshot);
        let old = Arc::clone(world.chunks.get(&(0, -1)).unwrap());
        let empty = Chunk::with_layout(0, -1, ColumnLayout::VANILLA);
        world.chunks.insert((0, -1), Arc::new(empty));
        assert!(!snapshot.chunks_match(&world));
        let bounds = ChunkBounds::new(0, 0, -1, 0).unwrap();
        snapshot.refresh(&world, bounds, &Arc::from([false, true]));
        let pos = [4, 0, -1];
        assert!(!snapshot.opaque(pos, &mut ChunkSlot::default()));
        assert!(in_flight.opaque(pos, &mut ChunkSlot::default()));
        drop(old);
        assert!(!in_flight.opaque(pos, &mut ChunkSlot::default()));
    }
}
