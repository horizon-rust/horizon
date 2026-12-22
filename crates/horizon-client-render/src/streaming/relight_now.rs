//! The light of a `Job::Light` taken into its chunk, and the light a save still owes.
use super::Streaming;
use crate::{
    chunk::Light,
    light::{
        LightChanges, LightScratch, apply_lighting, apply_relighting, light_chunk_with_scratch,
    },
    mesher::borrow,
    world::World,
};
use std::sync::Arc;

impl Streaming {
    /// Whether a light job for `key` is still to run, so the light it holds is out of date.
    pub fn owes_light(&self, world: &World, key: (i32, i32)) -> bool {
        world.dirty_light.contains(&key) || self.lighting.contains_key(&key)
    }

    /// Before a draining save: the light block edits still owe, worked out on this thread, as
    /// vanilla's `stopServer` runs its light engine dry before the last `saveAllChunks`. A
    /// column that can't be lit whole (a neighbour isn't resident) stays owed
    /// ([`Streaming::owes_light`]). `stop` is asked after each column lit; false when it said
    /// to go on in a later call.
    pub(super) fn settle_light(
        &mut self,
        world: &mut World,
        mut stop: impl FnMut() -> bool,
    ) -> bool {
        self.relight_edits(world);
        let mut owed: Vec<(i32, i32)> = world
            .dirty_light
            .iter()
            .chain(self.lighting.keys())
            .copied()
            .filter(|key| world.chunks.get(key).is_some_and(|c| c.lit))
            .collect();
        owed.sort_unstable();
        owed.dedup();
        let mut scratch = LightScratch::new();
        for key @ (x, z) in owed {
            let Some(region) = Self::region(world, x, z) else {
                // Saved, though nothing has changed in it yet.
                world.mark_dirty(key);
                continue;
            };
            let sections = light_chunk_with_scratch(
                &borrow(&region),
                &self.light_tables,
                self.sky_light,
                &mut scratch,
                horizon_simd::Isa::detect(),
            );
            world.dirty_light.remove(&key);
            self.lighting.remove(&key);
            self.light_snapshots.remove(&key);
            self.apply_lit(world, x, z, sections, self.light_edit_sequence);
            if stop() {
                return false;
            }
        }
        true
    }

    /// Takes a lit column's light into its chunk (`Done::Lit`), `snapshot` being
    /// the edit sequence the blocks it was lit from had reached.
    pub(super) fn apply_lit(
        &mut self,
        world: &mut World,
        x: i32,
        z: i32,
        sections: Vec<Light>,
        snapshot: u64,
    ) {
        let Some((first, mark_modified, changed)) = world.chunks.mutate_chunk((x, z), |chunk| {
            let chunk = Arc::make_mut(chunk);
            // Keep blocks edited since the snapshot; take only light.
            // A chunk relit (a neighbour loaded or changed) remeshes
            // only around the light that changed, as vanilla's light
            // updates dirty only their sections (#270).
            let first = self.lit.insert((x, z));
            let mut changed = LightChanges::default();
            if first {
                apply_lighting(chunk, sections);
            } else {
                apply_relighting(chunk, sections, &mut changed);
            }
            // Saved unlit (at the edge of what was loaded), or its light
            // changed: saved again.
            let mark_modified = (first && !chunk.light_loaded) || !changed.is_empty();
            chunk.lit = true;
            (first, mark_modified, changed)
        }) else {
            return;
        };
        if mark_modified {
            world.mark_dirty((x, z));
        }
        if first {
            for dz in -1..=1 {
                for dx in -1..=1 {
                    for sy in 0..world.layout().sections() as i32 {
                        world.dirty_sections.insert((x + dx, sy, z + dz));
                    }
                }
            }
        } else {
            Self::mark_light_changes(world, &changed);
        }
        self.replay_light_edits(world, x, z, snapshot);
    }
}
