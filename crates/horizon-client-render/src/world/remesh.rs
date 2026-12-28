//! Client-only geometry changes. Mark the same sections streaming consumes for block edits,
//! without writing a block, asking for light or taking a mesh away from a worker.
use super::{SectionMask, World};

impl World {
    /// `LevelExtractor.setSectionDirty` or `LevelExtractor.setSectionDirtyWithNeighbors`,
    /// restricted to a loaded centre and loaded neighbours. Coordinates are absolute sections.
    pub fn remesh_section(&mut self, section: [i32; 3], with_neighbors: bool) -> u64 {
        let [x, y, z] = section;
        // Reject sections with no representable blocks before resolving any chunk aliases.
        const FIRST: i32 = i32::MIN >> 4;
        const LAST: i32 = i32::MAX >> 4;
        if !(FIRST..=LAST).contains(&x) || !(FIRST..=LAST).contains(&z) {
            return 0;
        }
        if !with_neighbors {
            return self.remesh_range(section, section);
        }
        if !self.shape.has_section(y) || !self.chunks.contains_key(&(x, z)) {
            return 0;
        }
        self.remesh_range(
            section.map(|c| (c - 1).max(FIRST)),
            section.map(|c| (c + 1).min(LAST)),
        )
    }

    /// Remesh exactly the loaded sections intersecting this inclusive block box. Check for
    /// inversion before flooring to sections. Even two blocks in the same section can be reversed.
    pub fn remesh_sections(&mut self, min: [i32; 3], max: [i32; 3]) -> u64 {
        if min.into_iter().zip(max).any(|(lo, hi)| lo > hi) {
            return 0;
        }
        self.remesh_range(min.map(|c| c >> 4), max.map(|c| c >> 4))
    }

    /// Count new dirty bits. A job already dispatched has spent its bit, so the
    /// next update will compile it again even if the old result arrives in the meantime.
    fn remesh_range(&mut self, [x0, y0, z0]: [i32; 3], [x1, y1, z1]: [i32; 3]) -> u64 {
        // Clip to the actual dimension, then index from the (possibly wider) stored column.
        let lo = y0.max(self.shape.min_section());
        let hi = y1.min((self.shape.max_y() >> 4) - 1);
        if lo > hi {
            return 0;
        }
        let base = self.bottom_y() >> 4;
        let mask = SectionMask::below((hi - base + 1) as usize).from((lo - base) as usize);
        let mut added = 0;
        let mut mark = |key| {
            let dirty = self.dirty_sections.columns.entry(key).or_default();
            added += (mask & !*dirty).len() as u64;
            *dirty |= mask;
        };

        // At most 2^28 columns per axis for a block box, three for a section request. Probe
        // small boxes directly. For larger ones walk only the resident mesh origins.
        let area = (u64::from(x0.abs_diff(x1)) + 1) * (u64::from(z0.abs_diff(z1)) + 1);
        if area <= self.chunks.len() as u64 || area <= 9 {
            for z in z0..=z1 {
                for x in x0..=x1 {
                    if let Some(chunk) = self.chunks.get_chunk(x, z) {
                        mark((chunk.x, chunk.z));
                    }
                }
            }
        } else {
            // On a repeating axis a copy lies in the interval exactly when the copy
            // nearest its middle does. All copies share one mesh at the stored origin.
            let middle = |a, b| 8.0 * (f64::from(a) + f64::from(b) + 1.0);
            let near = [middle(x0, x1), middle(z0, z1)];
            for &(x, z) in self.chunks.keys() {
                let [cx, cz] = self.chunks.alias().nearest_chunk(x, z, near);
                if (x0..=x1).contains(&cx) && (z0..=z1).contains(&cz) {
                    mark((x, z));
                }
            }
        }
        added
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunk::{Chunk, LevelShape};
    use horizon_world::registry::BlockStateId;
    use std::sync::Arc;

    fn loaded(shape: LevelShape, columns: &[(i32, i32)]) -> World {
        let mut world = World::new(BlockStateId(0), 0);
        world.shape = shape;
        for &(x, z) in columns {
            let chunk = Chunk::with_layout(x, z, world.layout());
            world.chunks.insert((x, z), Arc::new(chunk));
        }
        world
    }

    #[test]
    fn remesh_neighbors_include_corners_and_keep_other_pending_work() {
        let columns: Vec<_> = (-1..=1)
            .flat_map(|z| (-2..=0).map(move |x| (x, z)))
            .collect();
        let mut world = loaded(LevelShape::OVERWORLD, &columns);
        world.dirty_sections.insert((0, 20, 0));
        world.immediate_sections.insert((0, 20, 0));
        world.dirty_light.insert((0, 0));
        assert_eq!(world.remesh_section([-3, -1, 0], true), 0);
        assert_eq!(world.remesh_section([-1, -5, 0], true), 0);
        assert_eq!(world.remesh_section([-1, -1, 0], false), 1);
        assert!(world.dirty_sections.contains(&(-1, 3, 0)));
        assert_eq!(world.dirty_sections.len(), 2);
        assert_eq!(world.remesh_section([-1, -1, 0], true), 26);
        assert_eq!(world.remesh_section([-1, -1, 0], true), 0);
        for (x, z) in columns {
            for sy in 2..=4 {
                assert!(world.dirty_sections.contains(&(x, sy, z)));
            }
        }
        assert_eq!(world.dirty_sections.len(), 28);
        assert!(world.dirty_sections.contains(&(0, 20, 0)));
        assert_eq!(world.immediate_sections.len(), 1);
        assert!(world.immediate_sections.contains(&(0, 20, 0)));
        assert_eq!(world.dirty_light.len(), 1);
        assert!(world.dirty_light.contains(&(0, 0)));
        assert!(world.light_edits.is_empty());
    }

    #[test]
    fn remesh_boxes_floor_negative_blocks_and_include_the_last_block_on_each_axis() {
        let mut world = loaded(
            LevelShape::OVERWORLD,
            &[(-2, -1), (-1, -1), (-1, 0), (0, 0), (1, 1)],
        );
        assert_eq!(world.remesh_sections([1, 1, 1], [0, 1, 1]), 0);
        assert_eq!(world.remesh_sections([-17, -1, -1], [-16, 0, 0]), 6);
        for (x, z) in [(-2, -1), (-1, -1), (-1, 0)] {
            assert_eq!(
                world.dirty_sections.column(x, z),
                [3, 4].into_iter().collect()
            );
        }
        assert_eq!(world.remesh_sections([15; 3], [16; 3]), 4);
        assert_eq!(world.remesh_sections([16; 3], [16; 3]), 0);
        assert!(world.dirty_sections.contains(&(0, 4, 0)));
        assert!(world.dirty_sections.contains(&(1, 5, 1)));
        assert_eq!(world.dirty_sections.len(), 10);
        assert_eq!(world.chunks.len(), 5);
    }

    #[test]
    fn remesh_skips_storage_padding_and_missing_neighbors() {
        let mut world = loaded(LevelShape::NETHER, &[(0, 0), (1, 1)]);
        assert_eq!(world.remesh_section([0, 0, 0], true), 4);
        assert_eq!(
            world.dirty_sections.column(1, 1),
            [4, 5].into_iter().collect()
        );
        assert_eq!(world.remesh_sections([0, -64, 0], [15, -1, 15]), 0);
        assert_eq!(world.remesh_sections([0, 255, 0], [15, 319, 15]), 1);
        assert!(world.dirty_sections.contains(&(0, 19, 0)));
        assert_eq!(world.chunks.len(), 2);
    }

    #[test]
    fn remesh_across_a_repeating_edge_rebuilds_each_stored_mesh_once() {
        let mut world = World::new(BlockStateId(0), 0);
        world.set_alias(crate::chunk_map::tests::repeat_x(4));
        for x in 0..4 {
            world.chunks.insert((x, 0), Arc::new(Chunk::empty(x, 0)));
        }
        assert_eq!(world.remesh_section([i32::MAX, 4, 0], true), 0);
        assert_eq!(world.remesh_section([0, 4, 0], true), 9);
        assert!(world.dirty_sections.contains(&(3, 8, 0)));
        assert_eq!(world.remesh_section([-1, 4, 0], false), 0);
        // A box wider than the resident set along Z uses the resident-column scan.
        assert_eq!(world.remesh_sections([-32, 64, -80], [-17, 64, 80]), 1);
        assert!(world.dirty_sections.contains(&(2, 8, 0)));
        assert_eq!(
            world.remesh_sections([i32::MIN, 64, 0], [i32::MAX, 64, 0]),
            0
        );
        assert_eq!(world.dirty_sections.len(), 10);
    }

    #[test]
    fn remesh_at_the_block_limit_does_not_wrap_the_next_copy() {
        let mut world = World::new(BlockStateId(0), 0);
        world.set_alias(crate::chunk_map::tests::repeat_x(1 << 27));
        let last = i32::MAX >> 4;
        for x in [0, last] {
            world.chunks.insert((x, 0), Arc::new(Chunk::empty(x, 0)));
        }
        assert_eq!(world.remesh_section([last, 0, 0], true), 3);
        assert_eq!(
            world.remesh_sections([i32::MAX, 0, -80], [i32::MAX, 0, 80]),
            0
        );
        assert!(world.dirty_sections.column(0, 0).is_empty());
        assert_eq!(
            world.remesh_sections([i32::MIN, 0, -80], [i32::MIN, 0, 80]),
            1
        );
        assert!(world.dirty_sections.contains(&(0, 4, 0)));
    }

    #[test]
    fn remesh_extremes_touch_only_loaded_columns_across_the_full_build_height() {
        let shape = LevelShape::new(-2032, 4064, 4064, true, false).unwrap();
        let mut world = loaded(shape, &[(0, 0), (-1, -1), (500_000, -300_000)]);
        for end in [i32::MIN, i32::MAX] {
            assert_eq!(world.remesh_section([end, 0, end], true), 0);
            assert_eq!(world.remesh_section([0, end, 0], false), 0);
            assert_eq!(world.remesh_sections([end; 3], [end; 3]), 0);
        }
        assert_eq!(world.remesh_sections([i32::MIN; 3], [i32::MAX; 3]), 3 * 254);
        assert_eq!(world.dirty_sections.len(), 3 * 254);
        assert!(world.dirty_sections.contains(&(500_000, 253, -300_000)));
        assert!(world.dirty_sections.contains(&(-1, 0, -1)));
        assert_eq!(world.chunks.len(), 3);
    }
}
