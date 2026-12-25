//! Group camera and distant terrain by phase, arena page and material.

use super::*;

impl Renderer {
    fn select_mesh_frame(&mut self, frame: &Frame, walk: &Visibility) -> bool {
        // Occlusion culling leaves the sections its last result did not see
        // to phase 2, after the others, with instance counts of 0. Whether
        // the frame has draws enough goes by the last one's.
        // A shader pack drawing terrain draws all of it: occlusion culling reads the depth of
        // Horizon's own terrain draw.
        let mesh_oom_backing_off = if self.mesh_oom_fallback_frames > 0 {
            self.mesh_oom_fallback_frames -= 1;
            true
        } else {
            false
        };
        surface_setup::mesh_shader::mesh_frame_allowed(
            &surface_setup::mesh_shader::MeshGateInputs {
                has_mesh_terrain: self
                    .mesh_terrain
                    .as_ref()
                    .is_some_and(|terrain| terrain.store.pages_fit_dispatch()),
                mesh_oom_backing_off,
                has_flat: self.flat.is_some(),
                visbuf_pages_fit: self.visbuf.is_none()
                    || self
                        .arena
                        .page_buffers()
                        .all(|(page, _)| page < visbuffer::MAX_PAGES),
                gpu_frame: walk.gpu_frame,
                world_warp: frame.world_warp.is_some(),
                msaa_on: walk.msaa_on,
                title: frame.title,
                pack_terrain: walk.pack_terrain,
                terrain_looks: self.terrain_encoding.looks.terrain,
                has_external: self.external.is_some(),
                external_caps: self.executor,
                has_mirror_plane: walk.mirror_plane.is_some(),
                has_shadow_view: walk.shadow_view.is_some(),
                has_lods: !self.lods.is_empty(),
                cull_non_hiz_active: self.cull_on && self.cull_non_hiz_override,
                counters_frame: self
                    .pass_times
                    .own
                    .as_ref()
                    .is_some_and(|t| t.counters_frame()),
            },
        )
    }

    pub(super) fn group_solid_draws(
        &mut self,
        frame: &Frame,
        walk: &Visibility,
        origins: &SectionOrigins,
        translucent: &mut Vec<u32>,
    ) -> SolidDraws {
        // Solid sections front to back, then translucent ones back to front,
        // as one list of indirect draws over the section arena.
        self.draws.clear();
        self.draw_pages.clear();
        let mesh_frame = self.select_mesh_frame(frame, walk);
        // Where quads are culled one by one, every frame culls: they hide far more than
        // whole sections do.
        let quads_wanted = self.quad_cull.as_ref().is_some_and(|q| q.gate.on())
            && !self.drew_flat
            && self.visbuf.is_none()
            && walk.mirror_plane.is_none()
            && (self.external.as_deref())
                .filter(|_| !frame.title)
                .and_then(|n| n.terrain_layers())
                .is_none();
        let mut cull = self
            .cull
            .as_mut()
            .filter(|c| {
                // Its test boxes are drawn flat: a warped world would hide what it draws bent.
                self.cull_on
                    && frame.world_warp.is_none()
                    && !walk.msaa_on
                    && !frame.title
                    && !walk.pack_terrain
                    && self.multi_draw
                    // Occlusion is found from the camera, not the mirror's eye: the water
                    // mirror draws phase 2's sections whole, untested (`Flat::mirror_calls`,
                    // and the instance counts `indirect_upload` is given).
                    // It tests the CPU's lists, which leave out GPU culling's and mesh frames' sections.
                    && !walk.gpu_frame
                    && !mesh_frame
                    && walk.visible.len() >= c.min_sections
            })
            .and_then(|cull| {
                let always = quads_wanted && cull.hiz_read_layout().is_some();
                cull.begin(&self.device, always).then_some(cull)
            });
        self.phase2_draws.clear();
        self.phase2_pages.clear();
        self.solid_runs.clear();
        self.phase2_runs.clear();
        // On Apple's tiled GPUs, phase 1 goes the opaque quads of every list,
        // then the cutout ones (`Part`), each solid pass drawing its own:
        // `[..opaque_draws]`, then the rest; phase 2 likewise. A fading list's
        // quads all draw in the cutout pass. A split shader pack's two programs get the
        // same two groups on any GPU, each quad by its part alone, fading or not, and a
        // distant tile's quads in both (`solid_parts`).
        let split_solid = tiled_solid_gpu(&self.info) && !walk.msaa_on;
        let parts_split = split_solid || walk.pack_split;
        // The pack's two lists end at phase 1 (`TerrainList::SolidOpaque`): its terrain is
        // never occlusion culled.
        debug_assert!(
            !(walk.pack_split && cull.is_some()),
            "a pack's terrain has no phase 2"
        );
        let parts = |fading: bool| solid_parts(parts_split, walk.pack_split, fading, false);
        let (mut opaque_draws, mut phase2_opaque) = (0, 0);
        debug_assert!(
            !(split_solid && walk.gpu_frame),
            "GPU culling is never offered on Metal"
        );
        // In a GPU frame the GPU draws the solid quads of the whole sections within the
        // render distance that have records (`SectionGpu::gpu_draws_solid`), and the walk
        // listed those among them with translucent quads. Here stay those fading in or out
        // (`gpu_fading`), those without a record and those past the distance (far terrain's
        // cutout, and columns leaving).
        let from = resident::camera_column(frame.camera);
        // Listed sections whose solid quads the pass draws: it counts them among the
        // sections it kept.
        let mut gpu_solid = 0;
        // The sections of `visible` with translucent quads, by their place in it: the sorting
        // loop below visits only these, not every visible section a second time.
        translucent.clear();
        if mesh_frame {
            translucent.extend(0..walk.visible.len() as u32);
        } else {
            for (i, v) in walk.visible.iter().enumerate() {
                if let Some(next) = walk.visible.get(i + resident::PREFETCH_AHEAD) {
                    self.sections.prefetch(next.slot);
                }
                let s = self.sections.get(v.slot);
                if s.translucent > 0 {
                    translucent.push(i as u32);
                }
                if walk.gpu_frame
                    && s.gpu_draws_solid(crate::streaming::in_view_distance(
                        from,
                        walk.radius,
                        v.key.0,
                        v.key.2,
                    ))
                {
                    gpu_solid += 1;
                    continue;
                }
                let first_phase = cull.as_ref().is_none_or(|c| c.first(v.slot));
                let (draws, pages) = if first_phase {
                    (&mut self.draws, &mut self.draw_pages)
                } else {
                    (&mut self.phase2_draws, &mut self.phase2_pages)
                };
                let instances = u32::from(first_phase);
                let mut indices = 0;
                if !parts_split {
                    let start = draws.len();
                    facing_runs_from(
                        &s.sides,
                        walk.eye,
                        walk.mirror_low,
                        v.origin,
                        Quads::All,
                        |first, quads| {
                            indices += quads * 6;
                            let base = s.solid_base() + first * 4;
                            draws.push([quads * 6, instances, 0, base, i as u32]);
                            pages.push((s.page, None));
                        },
                    );
                    let len = draws.len() - start;
                    if first_phase {
                        opaque_draws += len;
                        self.solid_runs
                            .push_in(0, v.distance, s.page, start, len, [0; 3]);
                        if let Some(c) = &mut cull {
                            c.drawn(
                                i,
                                v.slot,
                                indices,
                                cull::section_box(self.sections.bounds(v.slot)),
                            );
                        }
                    } else if let Some(c) = &mut cull
                        && let Some(test) = c.deferred(
                            i,
                            v.slot,
                            len,
                            indices,
                            cull::section_box(self.sections.bounds(v.slot)),
                        )
                    {
                        phase2_opaque += len;
                        self.phase2_runs
                            .push_in(0, v.distance, s.page, start, len, [test, 0, 0]);
                    }
                    continue;
                }
                let parts = parts(
                    origins
                        .fades
                        .code(s, &v.key, &self.lod_transitions.retiring)
                        != 0,
                );
                // Each part's (group, first draw, draws).
                let mut runs = [(0, 0, 0); 2];
                for (run, &(group, part)) in runs.iter_mut().zip(parts) {
                    let start = draws.len();
                    facing_runs_from(
                        &s.sides,
                        walk.eye,
                        walk.mirror_low,
                        v.origin,
                        part,
                        |first, quads| {
                            indices += quads * 6;
                            let base = s.solid_base() + first * 4;
                            draws.push([quads * 6, instances, 0, base, i as u32]);
                            pages.push((s.page, None));
                        },
                    );
                    *run = (group, start, draws.len() - start);
                }
                let runs = &runs[..parts.len()];
                if first_phase {
                    for &(group, start, len) in runs {
                        if group == 0 {
                            opaque_draws += len;
                        }
                        self.solid_runs
                            .push_in(group, v.distance, s.page, start, len, [0; 3]);
                    }
                    if let Some(c) = &mut cull {
                        c.drawn(
                            i,
                            v.slot,
                            indices,
                            cull::section_box(self.sections.bounds(v.slot)),
                        );
                    }
                } else if let Some(c) = &mut cull {
                    // One test sees the section's draws in both passes.
                    let total: usize = runs.iter().map(|r| r.2).sum();
                    if let Some(test) = c.deferred(
                        i,
                        v.slot,
                        total,
                        indices,
                        cull::section_box(self.sections.bounds(v.slot)),
                    ) {
                        for &(group, start, len) in runs {
                            if group == 0 {
                                phase2_opaque += len;
                            }
                            let tag = [test, u32::from(group), 0];
                            self.phase2_runs
                                .push_in(group, v.distance, s.page, start, len, tag);
                        }
                    }
                }
            }
        }
        // Distant terrain tiles are occlusion tested as sections are, with their meshes'
        // bounds, but for those fading or with a stand-in (`lod::Tile::cull_bounds`).
        for (i, v) in walk.visible_lods.iter().enumerate() {
            let tile = self.lods.listed(v);
            let s = tile.drawn();
            let index = walk.visible.len() + i;
            let tested = cull.as_ref().and(tile.cull_bounds(v.fade));
            let slot = cull::TILE | tile.cull_slot;
            let first_phase = tested.is_none() || cull.as_ref().is_some_and(|c| c.first(slot));
            let (draws, pages) = if first_phase {
                (&mut self.draws, &mut self.draw_pages)
            } else {
                (&mut self.phase2_draws, &mut self.phase2_pages)
            };
            let instances = u32::from(first_phase);
            let mut indices = 0;
            let parts = solid_parts(parts_split, walk.pack_split, v.fade != 0, true);
            let mut runs = [(0, 0, 0); 2];
            for (run, &(group, part)) in runs.iter_mut().zip(parts) {
                let start = draws.len();
                facing_runs_from(
                    &s.sides,
                    walk.eye,
                    walk.mirror_low,
                    v.origin,
                    part,
                    |first, quads| {
                        indices += quads * 6;
                        let base = s.solid_base() + first * 4;
                        draws.push([quads * 6, instances, 0, base, index as u32]);
                        pages.push((s.page, None));
                    },
                );
                *run = (group, start, draws.len() - start);
            }
            let runs = &runs[..parts.len()];
            let (Some(bounds), Some(c)) = (tested, &mut cull) else {
                for &(group, start, len) in runs {
                    if group == 0 {
                        opaque_draws += len;
                    }
                    self.solid_runs
                        .push_in(group, v.distance, s.page, start, len, [0; 3]);
                }
                continue;
            };
            if first_phase {
                for &(group, start, len) in runs {
                    if group == 0 {
                        opaque_draws += len;
                    }
                    self.solid_runs
                        .push_in(group, v.distance, s.page, start, len, [0; 3]);
                }
                c.drawn(index, slot, indices, bounds);
            } else {
                let total: usize = runs.iter().map(|r| r.2).sum();
                if let Some(test) = c.deferred(index, slot, total, indices, bounds) {
                    for &(group, start, len) in runs {
                        if group == 0 {
                            phase2_opaque += len;
                        }
                        let tag = [test, u32::from(group), 0];
                        self.phase2_runs
                            .push_in(group, v.distance, s.page, start, len, tag);
                    }
                }
            }
        }
        // Phase 2's draws are tested where grouping left them.
        let runs = self
            .phase2_runs
            .regroup(&mut self.phase2_draws, &mut self.phase2_pages, 0);
        if let Some(c) = &mut cull {
            for r in runs {
                c.place(r.tag[0], r.tag[1], r.start, r.len);
            }
        }
        self.solid_runs
            .regroup(&mut self.draws, &mut self.draw_pages, 0);
        let phase1_draws = self.draws.len() as u32;
        // Draws `[..opaque_end]` hold opaque quads, `[cutout_start..phase1_draws]` cutout ones.
        let (opaque_end, cutout_start) = if parts_split {
            (opaque_draws, opaque_draws)
        } else {
            (phase1_draws as usize, 0)
        };
        self.draws.extend_from_slice(&self.phase2_draws);
        self.draw_pages.extend_from_slice(&self.phase2_pages);
        let culling = cull.is_some();
        // The water mirror cuts away what lies below the water plane, so a section wholly under
        // it has nothing to show there: by a draw's first instance, its place in `visible`
        // (distant terrain tiles, after the sections, are kept). Wholly by its mesh's top, which
        // a model reaching out of its cell puts above the section; one without bounds is kept.
        let water = walk.mirror_plane.map(|p| p - frame.camera.y as f32);
        // Each visible section's top, camera-relative, read now: the sections change below.
        // Only occlusion culling's draws ask, so only then (none: every section is kept).
        let tops = &mut self.water_tops_scratch;
        tops.clear();
        if water.is_some() && culling {
            tops.extend(walk.visible.iter().map(|v| {
                let top = self
                    .sections
                    .bounds(v.slot)
                    .map_or(f32::INFINITY, |b| b[1].y);
                v.origin[1] + top
            }));
        }
        let solid_draws = self.draws.len() as u32;
        // Phase 2's draws `[phase1_draws..phase2_cutout]` hold opaque quads, the rest
        // cutout ones (without the split, all of them go through one pipeline).
        let phase2_cutout = phase1_draws + phase2_opaque as u32;
        SolidDraws {
            mesh_frame,
            split_solid,
            gpu_solid,
            phase1_draws,
            cutout_start,
            opaque_end,
            culling,
            water,
            solid_draws,
            phase2_cutout,
        }
    }
}
