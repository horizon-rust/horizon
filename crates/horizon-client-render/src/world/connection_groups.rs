//! Position-owned render data. Chunk COW gives the mesher one stable view of the centre
//! column and its neighbours. Region transfers bring the data with the blocks, saves don't.
use super::{Chunk, World};
use horizon_protocol::connection_groups::{Groups, MAX_COLUMN, MAX_RESIDENT};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

/// One connection's budget, shared by every level it views. Only the game thread admits
/// tables. An old mesh job can release the last copy of a table from a worker thread.
#[derive(Default)]
pub struct GroupBudget(Arc<AtomicUsize>);

struct Charge {
    resident: Arc<AtomicUsize>,
    count: usize,
}
impl Drop for Charge {
    fn drop(&mut self) {
        self.resident.fetch_sub(self.count, Ordering::Relaxed);
    }
}

#[derive(Clone, Default)]
pub(crate) struct ColumnGroups {
    data: Groups,
    /// A client snapshot is replaced whole, never edited by a prediction. A prediction
    /// hides a mismatched entry until the server confirms the replacement or rolls it back.
    charge: Option<Arc<Charge>>,
}

fn cell(x: i32, y: i32, z: i32) -> i32 {
    (y << 8) | ((z & 15) << 4) | (x & 15)
}

impl Chunk {
    /// A group's author supplied it for exactly this state, not for a predicted block,
    /// a ghost drawn in its place or an unknown state mapped to air.
    pub fn connection_group(&self, x: i32, y: i32, z: i32) -> Option<u64> {
        let groups = self.groups.as_ref()?;
        self.section_index(y)?;
        let &(state, group) = groups.data.get(&cell(x, y, z))?;
        (self.get(x & 15, y, z & 15) == state).then_some(group)
    }

    /// Nonempty sparse snapshot, in wire order.
    pub fn connection_groups(&self) -> Option<&Groups> {
        self.groups.as_ref().map(|g| &g.data)
    }

    pub(crate) fn clear_group(&mut self, x: i32, y: i32, z: i32) {
        if let Some(groups) = &mut self.groups
            && groups.charge.is_none()
            && groups.data.contains_key(&cell(x, y, z))
        {
            Arc::make_mut(groups).data.remove(&cell(x, y, z));
            if groups.data.is_empty() {
                self.groups = None;
            }
        }
    }

    pub(crate) fn replace_section_groups(&mut self, s: usize, values: &[u32; 4096]) {
        let sy = (self.min_y() >> 4) + s as i32;
        if let Some(groups) = &mut self.groups
            && groups.charge.is_none()
        {
            Arc::make_mut(groups)
                .data
                .retain(|&p, (state, _)| p >> 12 != sy || values[(p & 4095) as usize] == *state);
            if groups.data.is_empty() {
                self.groups = None;
            }
        }
    }
}

impl World {
    pub fn connection_group(&self, [x, y, z]: [i32; 3]) -> Option<u64> {
        let (x, z) = self.stored_column(x, z);
        self.chunks
            .get_chunk(x >> 4, z >> 4)?
            .connection_group(x, y, z)
    }

    /// The server journal's storage operation. No lighting, save, mesh or network work.
    pub fn store_connection_group(&mut self, [x, y, z]: [i32; 3], value: Option<u64>) -> bool {
        let (x, z) = self.stored_column(x, z);
        self.chunks
            .mutate_chunk((x >> 4, z >> 4), |chunk| {
                if chunk.section_index(y).is_none() || chunk.connection_group(x, y, z) == value {
                    return false;
                }
                if let Some(value) = value {
                    let key = cell(x, y, z);
                    if let Some(groups) = chunk.connection_groups()
                        && groups.len() >= MAX_COLUMN
                        && !groups.contains_key(&key)
                    {
                        return false;
                    }
                    let state = chunk.get(x & 15, y, z & 15);
                    let groups = Arc::make_mut(chunk).groups.get_or_insert_with(Arc::default);
                    Arc::make_mut(groups).data.insert(key, (state, value));
                } else {
                    Arc::make_mut(chunk).clear_group(x, y, z);
                }
                true
            })
            .unwrap_or(false)
    }

    /// Publish once the outermost transaction commits. The hub sends the final column
    /// snapshot after that tick's block packets, including an empty table for the last clear.
    pub fn publish_connection_group(&mut self, [x, y, z]: [i32; 3]) {
        let (x, z) = self.stored_column(x, z);
        self.mark_drawn_dirty(x, y, z);
        if self.block_log.is_some() {
            self.connection_group_log.insert((x >> 4, z >> 4));
        }
    }

    /// A removed or replaced column can change adjacent meshes even when its blocks
    /// are identical. Mark before removing it, while its section layout is still available.
    pub(crate) fn dirty_group_neighbours(&mut self, key: (i32, i32), groups: &Groups) {
        for &p in groups.keys() {
            self.mark_drawn_dirty(
                (key.0 << 4) | (p & 15),
                p >> 8,
                (key.1 << 4) | (p >> 4 & 15),
            );
        }
    }

    /// One negotiated snapshot. No queue for missing columns. A replacement that cannot
    /// fit discards the old table as well: stale joins are worse than absent ones.
    pub fn receive_connection_groups(&mut self, budget: &GroupBudget, data: &[u8]) {
        let Some((key, groups)) = horizon_protocol::connection_groups::decode(data) else {
            return;
        };
        let Some(chunk) = self.chunks.get(&key) else {
            return;
        };
        if !crate::streaming::chunk_pos_is_valid(key.0, key.1)
            || groups.keys().any(|&p| !self.shape.contains_y(p >> 8))
            || chunk.connection_groups() == Some(&groups)
        {
            return;
        }
        if let Some(old) = &chunk.groups {
            let old = Arc::clone(old);
            self.dirty_group_neighbours(key, &old.data);
            self.chunks
                .mutate_chunk(key, |c| Arc::make_mut(c).groups = None);
        }
        let count = groups.len();
        if groups.is_empty()
            || budget
                .0
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                    (n + count <= MAX_RESIDENT).then_some(n + count)
                })
                .is_err()
        {
            return;
        }
        self.dirty_group_neighbours(key, &groups);
        let charge = Charge {
            resident: Arc::clone(&budget.0),
            count,
        };
        let table = ColumnGroups {
            data: groups,
            charge: Some(Arc::new(charge)),
        };
        self.chunks
            .mutate_chunk(key, |c| Arc::make_mut(c).groups = Some(Arc::new(table)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_protocol::{buf::Reader, connection_groups::packet, packets::play::Clientbound};
    use horizon_world::registry::BlockStateId;

    fn data(groups: &Groups) -> Vec<u8> {
        let body = packet((0, 0), groups);
        let mut r = Reader::new(&body);
        let Clientbound::CustomPayload(p) =
            Clientbound::decode(r.varint().unwrap(), r.rest()).unwrap()
        else {
            unreachable!()
        };
        p.data
    }

    #[test]
    fn connection_groups_charge_worker_snapshots_and_release_on_forget() {
        let mut level = World::new(BlockStateId(0), 0);
        let pos = [15, -1, 5];
        let send = |n| data(&[(cell(15, -1, 5), (1, n))].into());
        let budget = GroupBudget::default();
        // Other viewed worlds have left room for one more cell, across all their views.
        budget.0.store(MAX_RESIDENT - 1, Ordering::Relaxed);
        level.receive_connection_groups(&budget, &send(4));
        for x in [0, 1] {
            let mut chunk = Chunk::empty(x, 0);
            chunk.set(15, -1, 5, 1);
            level.chunks.insert((x, 0), Arc::new(chunk));
        }
        assert_eq!(level.connection_group(pos), None, "no queued orphan");
        level.receive_connection_groups(&budget, &send(5));
        assert_eq!(level.connection_group(pos), Some(5));
        let sy = level.layout().section_index(-1).unwrap() as i32;
        assert!(level.dirty_sections.contains(&(1, sy + 1, 0)));
        let snapshot = Arc::clone(&level.chunks[&(0, 0)]);
        level.dirty_sections.clear();
        level.receive_connection_groups(&budget, &send(5));
        assert!(level.dirty_sections.is_empty(), "identical snapshot");
        level.receive_connection_groups(&budget, &send(6));
        assert_eq!(
            level.connection_group(pos),
            None,
            "no room; drop stale data"
        );
        assert!(level.dirty_sections.contains(&(1, sy, 0)));
        assert_eq!(snapshot.connection_group(15, -1, 5), Some(5));
        drop(snapshot);
        level.receive_connection_groups(&budget, &send(7));
        assert_eq!(level.connection_group(pos), Some(7));
        level.receive_connection_groups(&budget, &send(8));
        assert_eq!(
            level.connection_group(pos),
            Some(8),
            "reuse the retired lease"
        );
        level.set(15, -1, 5, BlockStateId(2)).unwrap();
        assert_eq!(
            level.connection_group(pos),
            None,
            "prediction hides old state"
        );
        level.set(15, -1, 5, BlockStateId(1)).unwrap();
        assert_eq!(level.connection_group(pos), Some(8), "prediction reverted");
        level.chunks.remove(&(0, 0));
        assert_eq!(budget.0.load(Ordering::Relaxed), MAX_RESIDENT - 1);
    }

    #[test]
    fn connection_groups_reject_new_entries_but_allow_changes_at_the_column_limit() {
        let mut level = World::new(BlockStateId(0), 0);
        level.chunks.insert((0, 0), Arc::new(Chunk::empty(0, 0)));
        for i in 0..MAX_COLUMN as i32 {
            let pos = [i & 15, i >> 8, i >> 4 & 15];
            assert!(level.store_connection_group(pos, Some(i as u64)));
        }
        assert!(!level.store_connection_group([0, 16, 0], Some(0)));
        assert!(level.store_connection_group([0, 0, 0], Some(u64::MAX)));
        assert_eq!(level.connection_group([0, 0, 0]), Some(u64::MAX));
        assert!(level.store_connection_group([0, 0, 0], None));
        assert!(level.store_connection_group([0, 16, 0], Some(0)));
    }
}
