//! Fill flat and indirect tables and prepare the mesh path against the chosen depth target.

use super::*;

impl Renderer {
    pub(super) fn upload_terrain(
        &mut self,
        frame: &Frame,
        encoder: &mut wgpu::CommandEncoder,
        projection: &Projection,
        walk: &Visibility,
        origins: &SectionOrigins,
        targets: &WorldTargets,
        draws: &mut DrawList,
    ) -> RecordedResult<TerrainBuffers> {
        let water = draws.solid.water;
        let tops = &self.water_tops_scratch;
        let above_water =
            |index: u32| water.is_none_or(|w| tops.get(index as usize).is_none_or(|&top| top >= w));
        // A `shaders/` pack's shadow pass draws its solid list with indirect multi-draws, as
        // frames without a pack draw theirs, not from the flat list (`pack_shadow_indirect`):
        // only its flat programs read the page as the flat list's calls have them do.
        let shadow_solid_draws = draws.shadow.shadow_first as usize
            ..(draws.shadow.shadow_first + draws.shadow.shadow_solid) as usize;
        let shadow_indirect = self.pack_terrain_flat
            && pack_shadow_indirect(
                pack_shadow_indirect_wanted(),
                self.multi_draw_limit,
                (self.flat.as_ref()).is_some_and(|f| f.min_sections != usize::MAX),
                (self.pack_post.as_ref())
                    .and_then(|p| p.1.as_ref())
                    .is_some_and(|p| p.shadow_solid_flat()),
                &self.draws,
                shadow_solid_draws.clone(),
            )
            // Their arguments need room in the indirect buffer before the flat list leaves them
            // out: where video memory has none for a larger one (#13624), the flat list keeps
            // them this frame rather than the frame being given up.
            && Self::grow_indirect(
                &self.device,
                &mut self.indirect,
                &mut self.indirect_capacity,
                shadow_solid_draws.end,
                frame_targets::Kind::ShadowDraws,
            );
        let flat_frame = match &mut self.flat {
            Some(flat)
                if self.flat_on
                    && !draws.solid.mesh_frame
                    // They copy the CPU's lists alone (GPU culling is never offered
                    // where vanilla frames draw flat).
                    && !walk.gpu_frame
                    && !self.draws.is_empty()
                    && (origins.listed >= flat.min_sections
                        || walk.pack_terrain
                        || walk.shadow_view.is_some()) =>
            {
                // The visibility buffer's phase 2 IDs need each call's page (`visbuffer`).
                flat.page_instances = self.visbuf.is_some()
                    && !walk.pack_terrain
                    && walk.shadow_view.is_none()
                    && self.executor.is_none_or(|c| !c.material);
                let sections = &self.sections;
                let lods = &self.lods;
                let (sorted, lists) = (&self.sorted_indices, &self.world_views.sections);
                let phase2 = self
                    .cull
                    .as_ref()
                    .filter(|_| draws.solid.culling)
                    .map(|c| &c.phase2);
                crate::spans::time("flatten", || {
                    flat.prepare(
                        &self.device,
                        encoder,
                        &mut self.uploads,
                        &self.draws,
                        &self.draw_pages,
                        draws.solid.phase1_draws as usize,
                        draws.solid.solid_draws as usize,
                        lists.marks([
                            draws.shadow.shadow_first,
                            draws.shadow.shadow_opaque_end,
                            draws.shadow.shadow_first + draws.shadow.shadow_solid,
                        ]),
                        [
                            draws.solid.opaque_end,
                            draws.solid.cutout_start,
                            draws.solid.phase2_cutout as usize,
                        ],
                        if shadow_indirect {
                            shadow_solid_draws.clone()
                        } else {
                            0..0
                        },
                        phase2,
                        walk.mirror
                            .is_some()
                            .then_some(&above_water as &dyn Fn(u32) -> bool),
                        self.translucent_arena.is_some(),
                        walk.visible
                            .iter()
                            .chain(&walk.shadow_visible)
                            .chain(lists.sections())
                            .filter_map(|v| {
                                let section = sections.get(v.slot);
                                let code = origins.fades.code(
                                    section,
                                    &v.key,
                                    &self.lod_transitions.retiring,
                                );
                                Some((
                                    section.flat_id?,
                                    section_instance(
                                        v.origin,
                                        code,
                                        origins.fades.visibility(section),
                                    ),
                                ))
                            })
                            .chain(walk.visible_lods.iter().filter_map(|v| {
                                let id = lods.listed(v).drawn().flat_id?;
                                Some((id, lod::instance(v.origin, v.fade)))
                            }))
                            .chain(walk.shadow_lods.iter().filter_map(|v| {
                                let id = lods.listed(v).drawn().flat_id?;
                                Some((id, lod::instance(v.origin, v.fade)))
                            })),
                        |page| sorted.buffer(page).clone(),
                        &self.indices,
                        walk.pack_terrain || walk.shadow_view.is_some(),
                        self.pass_times.own.as_mut(),
                    )
                })
            }
            _ => false,
        };
        if draws.solid.mesh_frame
            && !flat_frame
            && let Some(flat) = &mut self.flat
        {
            let sections = &self.sections;
            let written = flat.write_origins(
                &self.device,
                encoder,
                &mut self.uploads,
                walk.visible.iter().filter_map(|v| {
                    let section = sections.get(v.slot);
                    let code = origins
                        .fades
                        .code(section, &v.key, &self.lod_transitions.retiring);
                    Some((
                        section.flat_id?,
                        section_instance(v.origin, code, origins.fades.visibility(section)),
                    ))
                }),
            );
            // No room to grow the origins (#13624): the mesh draws would read past them.
            // Back off to the legacy solid path (matching the mesh-page OOM fallback below)
            // so persistent VRAM pressure doesn't hit the consecutive-abandon panic limit.
            if !written {
                self.mesh_oom_fallback_frames = 120;
                return Err(RecordFailure::NoRoom);
            }
        }
        // Each page's group binds the page for the solid draws, flat or not.
        if let Some(looks) = &mut self.look_groups {
            looks.refresh(&self.device, &self.arena, self.translucent_arena.as_ref());
        }
        if let Some(flat) = &mut self.flat {
            let arena = &self.arena;
            let translucent = self.translucent_arena.as_ref();
            flat.bind_pages(&self.device, |key| {
                let (arena, page) = match key.checked_sub(flat::TRANSLUCENT_KEYS) {
                    Some(page) => (translucent?, page),
                    None => (arena, key),
                };
                arena.has_page(page).then(|| arena.buffer(page))
            });
            flat.bind_looks(self.look_groups.as_ref());
        }
        self.drew_flat = flat_frame;
        if flat_frame {
            draws.section_draw_calls = self.flat.as_ref().map_or(0, |f| f.shadow_calls[0]);
        }
        // The draws the indirect buffer gives (`indirect_upload`).
        // The water mirror draws phase 2's sections whole from the indirect buffer (the camera's
        // phase 2 draws from `cull.phase2`, which `upload` took with instance counts of 0).
        if draws.solid.culling && walk.mirror.is_some() && !flat_frame {
            for d in
                &mut self.draws[draws.solid.phase1_draws as usize..draws.solid.solid_draws as usize]
            {
                d[1] = u32::from(above_water(d[4]));
            }
        }
        let shadow = shadow_indirect.then(|| shadow_solid_draws.clone());
        if let Some((offset, range)) =
            indirect_upload(&mut self.draws, flat_frame, shadow, self.multi_draw)
        {
            // A flat frame's shadow draws found their room before the flat list left them out.
            if !Self::grow_indirect(
                &self.device,
                &mut self.indirect,
                &mut self.indirect_capacity,
                range.end,
                frame_targets::Kind::Buffers,
            ) {
                return Err(RecordFailure::NoRoom);
            }
            self.uploads.buffer(
                encoder,
                &self.indirect,
                offset,
                bytemuck::cast_slice(&self.draws[range]),
            );
        }
        let mesh_occluding = draws.solid.mesh_frame
            && self.cull_on
            && walk.mirror.is_none()
            && self.mesh_terrain.as_ref().is_some_and(|m| m.uses_hiz())
            && self
                .cull
                .as_ref()
                .is_some_and(|c| c.hiz_read_layout().is_some());
        if draws.solid.mesh_frame
            && let (Some(mesh_terrain), Some(flat)) = (&mut self.mesh_terrain, &self.flat)
        {
            let eye_xyz = walk.eye.map_or([0.0; 3], |e| e.to_array());
            let low_y = walk.mirror_low.unwrap_or(eye_xyz[1]).min(eye_xyz[1]);
            let depth_size = match &targets.scaled {
                Some((_, depth)) => depth.texture().size(),
                None => self.depth.as_ref().expect(WINDOW_DEPTH).texture().size(),
            };
            let Some(mesh_calls) = mesh_terrain.prepare_gpu_cull_frame(
                &self.device,
                &mut self.uploads,
                encoder,
                flat,
                frame.camera,
                walk.view.planes().map(|p| p.to_array()),
                projection.jittered.to_cols_array_2d(),
                [eye_xyz[0], eye_xyz[1], eye_xyz[2], low_y],
                [depth_size.width as f32, depth_size.height as f32],
                walk.eye.is_none(),
                mesh_occluding,
                self.pass_times.own.as_mut(),
            ) else {
                // Out of GPU memory growing a mesh page's buffers: legacy solid draws were
                // already skipped for this frame, so abandon it instead of presenting with a
                // missing page, and back off to the legacy solid path so redraws continue
                // without hitting the consecutive-abandon panic threshold.
                self.mesh_oom_fallback_frames = 120;
                return Err(RecordFailure::NoRoom);
            };
            // When two-phase mesh Hi-Z is active, both the color and visbuffer ID paths issue a
            // second pair of indirect mesh commands per active page (opaque + cutout).
            let phase2_mesh_calls = if mesh_occluding { mesh_calls } else { 0 };
            let lod_solid_calls = if draws.solid.solid_draws == 0 {
                0
            } else if self.multi_draw && self.info.backend != wgpu::Backend::Metal {
                let (first, second) = mesh_lod_solid_ranges(
                    draws.solid.split_solid,
                    draws.solid.opaque_end,
                    draws.solid.cutout_start,
                    draws.solid.solid_draws,
                );
                let runs = |range: std::ops::Range<u32>| {
                    (range.start as usize..range.end as usize)
                        .filter(|&i| {
                            i == range.start as usize
                                || self.draw_pages[i] != self.draw_pages[i - 1]
                        })
                        .count()
                };
                runs(first) + runs(second)
            } else {
                draws.solid.solid_draws as usize
            };
            let translucent_calls = if flat_frame {
                self.flat
                    .as_ref()
                    .map_or(0, |f| f.translucent_calls().len())
            } else if self.multi_draw && self.info.backend != wgpu::Backend::Metal {
                (draws.solid.solid_draws as usize..draws.section_draws)
                    .filter(|&i| {
                        i == draws.solid.solid_draws as usize
                            || self.draw_pages[i] != self.draw_pages[i - 1]
                    })
                    .count()
            } else {
                draws.translucent_draws as usize
            };
            draws.section_draw_calls =
                mesh_calls + phase2_mesh_calls + lod_solid_calls + translucent_calls;
        }
        // The frame's statistics (`show_stats`): a CPU frame's at once; a GPU frame's when the
        // pass's counts come back, with the CPU's part of it: the sections the walk listed but
        // those whose solid quads the pass drew (it counts them), its draws and every call.
        let cpu = [
            origins.listed - draws.solid.gpu_solid,
            draws.section_draws,
            draws.section_draw_calls,
        ];
        Ok(TerrainBuffers {
            shadow_indirect,
            flat_frame,
            mesh_occluding,
            cpu,
        })
    }
}
