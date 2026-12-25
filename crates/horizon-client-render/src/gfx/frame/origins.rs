//! One instance stream for every terrain list, with one fade decision for the frame.

use super::*;

impl Renderer {
    pub(super) fn upload_origins(
        &mut self,
        frame: &Frame,
        work: &mut Recording,
        projection: &Projection,
        walk: &Visibility,
    ) -> RecordedResult<SectionOrigins> {
        let encoder = &mut work.encoder;
        let listed = walk.visible.len() + walk.visible_lods.len();
        let shadow_base = listed + walk.shadow_lods.len();
        let viewed = shadow_base + walk.shadow_visible.len();
        let instances = viewed + self.world_views.sections.sections().count();
        // A buffer a frame grows keeps the old one until the new one is made (#13624): without
        // the room for it, the frame is given up and nothing is recorded with what failed.
        if instances as u64 > self.instance_capacity {
            let capacity = (instances as u64).next_power_of_two();
            let usage = wgpu::BufferUsages::VERTEX
                | wgpu::BufferUsages::COPY_DST
                | wgpu::BufferUsages::STORAGE;
            let made = frame_targets::buffer(&self.device, "Section origins", capacity * 16, usage);
            let Some(buffer) = made else {
                return Err(RecordFailure::NoRoom);
            };
            self.instance_capacity = capacity;
            self.instances = buffer;
        }
        self.origins.clear();
        let sections = &self.sections;
        work.laps.lap("r_cameras");
        // `LevelRenderer.extractSectionDrawGroups`: each section's `getVisibility`. Once
        // nothing is fading (the usual frame), every section is whole without a lookup.
        let fading_in = self.sections_fading_in(walk.fade_ms, walk.now);
        let fading_over_lods = self.sections_fading_over_lods(walk.now);
        let fades = SectionFades {
            fading_in,
            fading_over_lods,
            now: walk.now,
            fade_ms: walk.fade_ms,
        };
        self.origins.reserve(
            walk.visible.len()
                + walk.visible_lods.len()
                + walk.shadow_lods.len()
                + walk.shadow_visible.len()
                + self.world_views.sections.sections().size_hint().0,
        );
        if !fading_in && !fading_over_lods {
            for v in &walk.visible {
                self.origins.push(section_instance(v.origin, 0, 1.0));
            }
            for v in &walk.visible_lods {
                self.origins.push(lod::instance(v.origin, v.fade));
            }
            for v in &walk.shadow_lods {
                self.origins.push(lod::instance(v.origin, v.fade));
            }
            for v in &walk.shadow_visible {
                self.origins.push(section_instance(v.origin, 0, 1.0));
            }
            for v in self.world_views.sections.sections() {
                self.origins.push(section_instance(v.origin, 0, 1.0));
            }
        } else {
            for (i, v) in walk.visible.iter().enumerate() {
                if let Some(next) = walk.visible.get(i + resident::PREFETCH_AHEAD) {
                    sections.prefetch(next.slot);
                }
                let section = sections.get(v.slot);
                let code = fades.code(section, &v.key, &self.lod_transitions.retiring);
                self.origins
                    .push(section_instance(v.origin, code, fades.visibility(section)));
            }
            for v in &walk.visible_lods {
                self.origins.push(lod::instance(v.origin, v.fade));
            }
            for v in &walk.shadow_lods {
                self.origins.push(lod::instance(v.origin, v.fade));
            }
            for v in &walk.shadow_visible {
                self.origins.push(section_instance(
                    v.origin,
                    0,
                    fades.visibility(sections.get(v.slot)),
                ));
            }
            for v in self.world_views.sections.sections() {
                let section = sections.get(v.slot);
                let code = fades.code(section, &v.key, &self.lod_transitions.retiring);
                self.origins
                    .push(section_instance(v.origin, code, fades.visibility(section)));
            }
        }
        if !self.origins.is_empty() {
            self.uploads.buffer(
                encoder,
                &self.instances,
                0,
                bytemuck::cast_slice(&self.origins),
            );
        }
        // `[displacement]`: the visible sections' solid quads, nearest first, for its grid to
        // take those it reaches.
        if let Some(n) = &mut self.external {
            let mut sections = walk
                .visible
                .iter()
                .filter(|_| !frame.title)
                .filter_map(|v| {
                    let s = self.sections.get(v.slot);
                    (s.solid > 0).then(|| external::Near {
                        buffer: self.arena.buffer(s.page),
                        looks: self.arena.looks(s.page),
                        base: s.solid_base(),
                        quads: s.solid,
                        origin: v.origin,
                    })
                });
            n.prepare_displacement(external::DisplacementPrepare {
                device: &self.device,
                queue: &self.queue,
                encoder,
                sections: &mut sections,
                view_proj: projection.view_proj,
            });
        }
        Ok(SectionOrigins {
            listed,
            shadow_base,
            viewed,
            fades,
        })
    }
}
