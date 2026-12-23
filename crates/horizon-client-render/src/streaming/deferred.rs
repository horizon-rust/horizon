//! Which sections may be meshed as their visibility alone, their geometry left
//! until cave culling reaches them (`gfx::deferred`).
use super::Streaming;
use crate::{fast_hash::FxHashMap, section_mask::SectionMask, world::World};

/// Columns this near the centre (in chunks) are always meshed in full. Eight
/// chunks is what the fastest flight takes a few seconds to cross, far longer
/// than a graph search and a mesh job, and holds about 2,000 of the 33,000
/// sections a render distance of 32 meshes.
pub const NEAR_CHUNKS: i32 = 8;

#[derive(Default)]
pub(super) struct Deferral {
    pub(super) on: bool,
    pub(super) center: (i32, i32),
    /// Sections that were given a full mesh job or woken: never deferred again,
    /// as the renderer may hold their geometry.
    pub(super) built: FxHashMap<(i32, i32), SectionMask>,
}

impl Deferral {
    /// Whether the job for section `sy` of column (x, z) may answer with its
    /// visibility alone; one that may not is remembered as built.
    pub(super) fn job(&mut self, x: i32, sy: i32, z: i32) -> bool {
        let far = (x - self.center.0).pow(2) + (z - self.center.1).pow(2) > NEAR_CHUNKS.pow(2);
        if self.on
            && far
            && !self
                .built
                .get(&(x, z))
                .is_some_and(|m| m.contains(sy as usize))
        {
            return true;
        }
        self.keep(x, sy, z);
        false
    }
    pub(super) fn keep(&mut self, x: i32, sy: i32, z: i32) {
        self.built.entry((x, z)).or_default().insert(sy as usize);
    }
}

impl Streaming {
    /// Whether far sections' geometry may wait for cave culling, from now on.
    pub fn defer_hidden(&mut self, on: bool) {
        self.deferral.on = on;
        self.deferral.center = self.center;
    }
    /// Cave culling reached a section whose geometry waited: mesh it.
    pub fn wake_deferred(&mut self, world: &mut World, (x, sy, z): (i32, i32, i32)) {
        self.deferral.keep(x, sy, z);
        world.dirty_sections.insert((x, sy, z));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_far_sections_never_meshed_wait_and_only_while_on() {
        let mut deferral = Deferral::default();
        assert!(!deferral.job(20, 0, 0), "off");
        deferral.on = true;
        assert!(!deferral.job(20, 0, 0), "built while off");
        assert!(!deferral.job(8, 0, 0), "eight chunks out is near");
        assert!(deferral.job(9, 0, 0));
        assert!(deferral.job(9, 0, 0), "still waiting");
        deferral.keep(9, 0, 0);
        assert!(!deferral.job(9, 0, 0), "woken");
    }
}
