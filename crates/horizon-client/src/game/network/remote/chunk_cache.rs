//! Bounded remote chunk cache storage (`ClientChunkCache.Storage`).
//!
//! Vanilla keeps remote columns in a fixed-size ring array indexed by
//! `(x mod view_range, z mod view_range)` where `view_range = 2 * storage_range + 1`
//! and `storage_range = view_distance.max(2) + 3`. Moving the view centre only updates
//! the acceptance window (`in_storage_range`) without dropping cached columns; un-forgotten
//! columns are evicted when a new column claims their ring slot or when the storage radius
//! changes.

use horizon_client::fast_hash::FxHashMap;

/// `ClientChunkCache.calculateStorageRange`: `max(2, view_distance) + 3`.
#[inline]
pub(super) fn storage_range(view_distance: i32) -> i32 {
    view_distance.max(2).saturating_add(3)
}

/// `ClientChunkCache.Storage.inRange`: whether column `x`, `z` is within `storage_range`
/// of the view centre. The radius and the centre are the server's to send, any `i32`:
/// distances are taken without overflow.
#[inline]
pub(in crate::game) fn in_storage_range(
    view_distance: i32,
    center: (i32, i32),
    x: i32,
    z: i32,
) -> bool {
    let range = storage_range(view_distance).unsigned_abs();
    x.abs_diff(center.0) <= range && z.abs_diff(center.1) <= range
}

#[inline]
fn slot_key(view_distance: i32, x: i32, z: i32) -> (i64, i64) {
    let view_range = i64::from(storage_range(view_distance)) * 2 + 1;
    (
        i64::from(x).rem_euclid(view_range),
        i64::from(z).rem_euclid(view_range),
    )
}

/// Ring-indexed slot tracker mirroring `ClientChunkCache.Storage`.
#[derive(Default)]
pub(in crate::game) struct RemoteChunkSlots {
    slots: FxHashMap<(i64, i64), (i32, i32)>,
}

impl RemoteChunkSlots {
    /// Claims the ring slot for `pos`, returning any distinct column previously in that slot.
    pub(in crate::game) fn insert(
        &mut self,
        view_distance: i32,
        pos: (i32, i32),
    ) -> Option<(i32, i32)> {
        let key = slot_key(view_distance, pos.0, pos.1);
        self.slots.insert(key, pos).filter(|&prev| prev != pos)
    }

    /// Records `pos` in its ring slot without evicting.
    pub(in crate::game) fn record(&mut self, view_distance: i32, pos: (i32, i32)) {
        let key = slot_key(view_distance, pos.0, pos.1);
        self.slots.insert(key, pos);
    }

    /// Removes `pos` from its ring slot if it still occupies it.
    pub(in crate::game) fn remove(&mut self, view_distance: i32, pos: (i32, i32)) {
        let key = slot_key(view_distance, pos.0, pos.1);
        if self.slots.get(&key) == Some(&pos) {
            self.slots.remove(&key);
        }
    }

    /// Re-indexes `columns` at `view_distance`.
    pub(in crate::game) fn rebuild<'a>(
        &mut self,
        view_distance: i32,
        columns: impl IntoIterator<Item = &'a (i32, i32)>,
    ) {
        self.slots.clear();
        for &pos in columns {
            self.record(view_distance, pos);
        }
    }

    pub(in crate::game) fn clear(&mut self) {
        self.slots.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::{RemoteChunkSlots, storage_range};

    #[test]
    fn slot_eviction_returns_previous_occupant_and_keeps_replacement() {
        let mut slots = RemoteChunkSlots::default();
        // view_distance 12 -> storage_range 15 -> view_range 31; (-6687, -2727) mod 31 == (9, 1).
        assert_eq!(storage_range(12), 15);
        assert_eq!(slots.insert(12, (9, 1)), None);
        assert_eq!(slots.insert(12, (9, 1)), None);
        assert_eq!(slots.insert(12, (-6687, -2727)), Some((9, 1)));
        // Removing the evicted column must not clear the replacement occupying that slot.
        slots.remove(12, (9, 1));
        assert_eq!(slots.insert(12, (-6687, -2727)), None);
        assert_eq!(slots.insert(12, (40, 32)), Some((-6687, -2727)));
    }

    #[test]
    fn negative_and_extreme_view_distances_do_not_overflow() {
        let mut slots = RemoteChunkSlots::default();
        assert_eq!(slots.insert(-5, (0, 0)), None);
        // view_distance -5 clamps to 2 -> storage_range 5 -> view_range 11.
        assert_eq!(slots.insert(-5, (-11, 22)), Some((0, 0)));
        assert_eq!(slots.insert(i32::MAX, (i32::MIN, i32::MAX)), None);
    }
}
