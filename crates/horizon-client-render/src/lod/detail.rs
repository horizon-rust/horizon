//! How finely far terrain is drawn, and how far full chunk generation reaches.
use super::*;

impl Lod {
    /// How finely far terrain is drawn (`graphics::FarDetail`): the next update
    /// replans when it changes, and tiles sampled from then on approximate
    /// wide cells when it is `Reduced` (`GeneratorWorker::lod_grid`).
    pub fn set_far_detail(&mut self, far_detail: FarDetail) {
        if self.far_detail != far_detail {
            let keys: Vec<_> = self
                .ready
                .keys()
                .chain(self.pending.iter())
                .copied()
                .collect();
            for key in keys {
                self.mark_stale(key);
            }
        }
        self.far_detail = far_detail;
        self.shared
            .approximate
            .store(far_detail == FarDetail::Reduced, Ordering::Relaxed);
    }
    /// Coarsest tile level generated in full rather than sampled. Read by
    /// `wants_detail` every update, so a change takes effect without a replan.
    /// Raising it re-asks detail for the tiles above it; lowering it clears
    /// their masks and remeshes them, so the picture drops back at once.
    pub fn set_detail_level(&mut self, detail_level: u8) {
        let detail_level = detail_level.clamp(2, 4);
        if detail_level == self.detail_level {
            return;
        }
        let dropping = detail_level < self.detail_level;
        self.detail_level = detail_level;
        if dropping {
            for key in self.active.iter().copied().collect::<Vec<_>>() {
                if key.level > detail_level {
                    self.detail_masks.insert(key, [0; 4]);
                    self.mark_mesh(key);
                }
            }
        }
    }
    /// Tile level from which a column becomes a surface heightmap. Remeshes
    /// the active tiles, which read it from `Shared` per job.
    pub fn set_heightmap_level(&mut self, heightmap_level: u8) {
        if self.shared.heightmap_level.load(Ordering::Relaxed) != heightmap_level {
            self.shared
                .heightmap_level
                .store(heightmap_level, Ordering::Relaxed);
            for key in self.active.iter().copied().collect::<Vec<_>>() {
                self.mark_mesh(key);
            }
        }
    }
    /// Steps a coarse tile takes across a finer one at the seam. Remeshes the
    /// active tiles, which read it from `Shared` per job.
    pub fn set_max_steps(&mut self, max_steps: i32) {
        if self.shared.max_steps.load(Ordering::Relaxed) != max_steps {
            self.shared.max_steps.store(max_steps, Ordering::Relaxed);
            for key in self.active.iter().copied().collect::<Vec<_>>() {
                self.mark_mesh(key);
            }
        }
    }
}
