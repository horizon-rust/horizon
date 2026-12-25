//! Sort nearby translucency when needed, then append shadow and secondary-camera draws.

use super::*;

impl Renderer {
    pub(super) fn list_terrain(
        &mut self,
        frame: &Frame,
        work: &mut Recording,
        projection: &Projection,
        walk: &Visibility,
        origins: &SectionOrigins,
    ) -> DrawList {
        let mut translucent = std::mem::take(&mut self.translucent_scratch);
        let solid = self.group_solid_draws(frame, walk, origins, &mut translucent);
        let fg = work.fg_frames.is_some();
        let encoder = &mut work.encoder;
        let laps = &mut work.laps;
        laps.lap("r_section_groups");
        // LevelRenderer: nearby sections each frame, plus a rotating eighth
        // (at least 15) of the visible list. Cached views avoid needless sorts.
        // Under OIT, every stage blends commutatively (Max / Add), so when OIT
        // targets are already fitted and no flat/shadow/mirror consumer reads
        // `sorted_indices`, skip CPU quad sorting and draw with sequential
        // `self.indices` grouped by arena page for single-call multi-draw batching.
        // The size the world target will have this frame, not merely the one
        // it has now: when `prepare` is about to create a scaled target, the
        // current OIT targets do not match it yet, so the unsorted fast path
        // must wait (its fallback would otherwise emit sequential draws).
        let oit_expected_size = self.world_post.incoming_size(
            [self.config.width, self.config.height],
            fg || walk.msaa_on,
            false,
        );
        let oit_unsorted = !frame.title
            && self.improved_transparency_runs()
            && !projection.pack_post
            && self.executor.is_none()
            && walk.mirror.is_none()
            && walk.shadow_view.is_none()
            && !(self.flat.is_some() && self.flat_on && !solid.mesh_frame && !walk.gpu_frame)
            && !self.world_post.will_replace_target(
                [self.config.width, self.config.height],
                fg || walk.msaa_on,
                false,
            )
            && self
                .oit
                .as_ref()
                .is_some_and(|o| o.ready_for(oit_expected_size));
        self.translucent_draws.clear();
        // Under OIT every section is unsorted and draws by page: none needs the shared range.
        let shared_quads = self.shared_quads.filter(|_| !oit_unsorted);
        let mut any_opaque_translucent = false;
        let mut oit_first_page: Option<(u32, Option<u32>)> = None;
        let mut oit_multi_page = false;
        let count = walk.visible.len() + walk.visible_lods.len();
        let budget = (count / 8).max(15).min(count);
        self.translucency_cursor %= count.max(1);
        for (at, &i) in translucent.iter().enumerate().rev() {
            if let Some(next) = at.checked_sub(resident::PREFETCH_AHEAD) {
                self.sections
                    .prefetch(walk.visible[translucent[next] as usize].slot);
            }
            let (i, v) = (i as usize, &walk.visible[i as usize]);
            let s = self.sections.get_mut(v.slot);
            if s.translucent == 0 {
                continue;
            }
            any_opaque_translucent |= s.has_opaque_translucent;
            let (page, first) = (s.translucent_at.0, s.translucent_base());
            if (s.sorted_indices.is_none() || oit_unsorted) && s.translucent <= self.index_quads {
                if oit_unsorted && s.sorted_indices.is_some() {
                    // The cached order goes stale while sorting is skipped:
                    // forget it so the first classic frame after OIT resorts
                    // instead of reusing the pre-OIT order.
                    s.sort.forget();
                }
                let (index_page, index_start) = unsorted_indices(s.translucent, shared_quads);
                let pages = (page, Some(index_page));
                if let Some(first_pages) = oit_first_page {
                    oit_multi_page |= pages != first_pages;
                } else {
                    oit_first_page = Some(pages);
                }
                self.translucent_draws.push((
                    v.distance,
                    i,
                    [s.translucent * 6, 1, index_start, first, i as u32],
                    pages,
                ));
                continue;
            }
            if let Some((index_page, index_start)) = s.sorted_indices {
                let nearby = (v.key.0 - walk.camera_section.0).abs() <= 2
                    && (v.key.1 - walk.camera_section.1).abs() <= 2
                    && (v.key.2 - walk.camera_section.2).abs() <= 2;
                let scheduled = (i + count - self.translucency_cursor) % count < budget;
                let origin = [
                    v.key.0 * 16,
                    self.layout.min_y() + v.key.1 * 16,
                    v.key.2 * 16,
                ];
                if (!s.sort.is_sorted() || nearby || scheduled)
                    && let Some(indices) = s.sort.update(
                        frame.camera.to_array(),
                        origin,
                        &mut self.translucent_sorter,
                    )
                {
                    self.uploads.buffer(
                        encoder,
                        self.sorted_indices.buffer(index_page),
                        index_start * 4,
                        bytemuck::cast_slice(indices),
                    );
                }
                let pages = (page, Some(index_page));
                if let Some(first_pages) = oit_first_page {
                    oit_multi_page |= pages != first_pages;
                } else {
                    oit_first_page = Some(pages);
                }
                self.translucent_draws.push((
                    v.distance,
                    i,
                    [s.translucent * 6, 1, index_start as u32, first, i as u32],
                    pages,
                ));
            }
        }
        self.translucent_scratch = translucent;
        // Sections went back to front (`visible` is sorted by distance, then
        // key): tiles' water only needs sorting in when there is some.
        let section_translucent = self.translucent_draws.len();
        for (i, v) in walk.visible_lods.iter().enumerate() {
            let instance = walk.visible.len() + i;
            let s = self.lods.listed_mut(v).drawn_mut();
            if s.translucent == 0 {
                continue;
            }
            any_opaque_translucent |= s.has_opaque_translucent;
            let (page, first) = (s.translucent_at.0, s.translucent_base());
            if (s.sorted_indices.is_none() || oit_unsorted) && s.translucent <= self.index_quads {
                if oit_unsorted && s.sorted_indices.is_some() {
                    // As for sections above: the cached order goes stale
                    // while sorting is skipped under OIT.
                    s.sort.forget();
                }
                let (index_page, index_start) = unsorted_indices(s.translucent, shared_quads);
                let pages = (page, Some(index_page));
                if let Some(first_pages) = oit_first_page {
                    oit_multi_page |= pages != first_pages;
                } else {
                    oit_first_page = Some(pages);
                }
                self.translucent_draws.push((
                    v.distance,
                    instance,
                    [s.translucent * 6, 1, index_start, first, instance as u32],
                    pages,
                ));
                continue;
            }
            if let Some((index_page, index_start)) = s.sorted_indices {
                let scheduled = (instance + count - self.translucency_cursor) % count < budget;
                if (!s.sort.is_sorted() || scheduled)
                    && let Some(indices) = s.sort.update_lod(
                        frame.camera.to_array(),
                        v.key.origin(),
                        &mut self.translucent_sorter,
                    )
                {
                    self.uploads.buffer(
                        encoder,
                        self.sorted_indices.buffer(index_page),
                        index_start * 4,
                        bytemuck::cast_slice(indices),
                    );
                }
                let pages = (page, Some(index_page));
                if let Some(first_pages) = oit_first_page {
                    oit_multi_page |= pages != first_pages;
                } else {
                    oit_first_page = Some(pages);
                }
                self.translucent_draws.push((
                    v.distance,
                    instance,
                    [
                        s.translucent * 6,
                        1,
                        index_start as u32,
                        first,
                        instance as u32,
                    ],
                    pages,
                ));
            }
        }
        if oit_unsorted {
            // Only sort when sections span multiple arena pages; single-page
            // frames already issue in one multi-draw call with zero CPU sort cost.
            if oit_multi_page {
                self.translucent_draws
                    .sort_unstable_by_key(|&(distance, instance, _, pages)| {
                        (pages, distance, instance)
                    });
            }
        } else if self.translucent_draws.len() > section_translucent {
            // Distant water goes after the near chunks', and replaced tiles' after all: each is a
            // hair behind the one before, so depth leaves it only where that one has none. Back to
            // front together, a far tile's water under a near chunk's (one fading in, or brought
            // into view by a longer render distance) blended twice and looked opaque. The cost: far
            // water just behind near water shows no surface of its own there.
            // Sections are back to front already.
            let tiles = &mut self.translucent_draws[section_translucent..];
            lod::water_order(tiles, |instance| {
                walk.visible_lods[instance - walk.visible.len()].old
            });
        }
        for &(_, _, draw, pages) in &self.translucent_draws {
            self.draws.push(draw);
            self.draw_pages.push(pages);
        }
        self.translucency_cursor += budget;
        let translucent_draws = self.draws.len() as u32 - solid.solid_draws;
        let section_draws = self.draws.len();
        let shadow = self.list_shadow_draws(
            walk.shadow_view.as_ref(),
            &walk.shadow_visible,
            &walk.shadow_lods,
            origins.shadow_base,
            origins.listed,
            walk.pack_shadow_split,
        );
        // Each world view's draws after them (`view_sections`).
        let (lists, draws) = (&mut self.world_views.sections, &mut self.draws);
        lists.push_draws(
            &self.sections,
            draws,
            &mut self.draw_pages,
            self.index_quads,
            origins.viewed as u32,
        );
        laps.lap("r_nearby");
        // Metal replays a multi-draw as one draw call per entry.
        let mut section_draw_calls = if self.multi_draw && self.info.backend != wgpu::Backend::Metal
        {
            (0..section_draws)
                .filter(|&i| {
                    i == 0
                        || i == solid.phase1_draws as usize
                        || i == solid.solid_draws as usize
                        || self.draw_pages[i] != self.draw_pages[i - 1]
                })
                .count()
        } else {
            section_draws
        };
        // GPU culling's draw calls, one per page; its draws come back with its statistics
        // (`GpuCulling::copy_stats`).
        if walk.gpu_frame
            && let Some(gpu) = &self.gpu_culling
        {
            section_draw_calls += gpu.draw_calls();
        }
        DrawList {
            solid,
            shadow,
            any_opaque_translucent,
            translucent_draws,
            section_draws,
            section_draw_calls,
        }
    }
}
