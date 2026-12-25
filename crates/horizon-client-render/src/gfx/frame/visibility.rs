//! Collect visible sections once for the camera, mirror, shadows and animated textures.

use super::*;

impl Renderer {
    pub(super) fn collect_visibility(
        &mut self,
        frame: &Frame,
        encoder: &mut wgpu::CommandEncoder,
        projection: &Projection,
        output: &output::EffectiveOutput,
    ) -> Visibility {
        // 4x MSAA, unless a classic shader pack runs (a failed or refused one leaves `None`):
        // it and native displacement keep their single-sample pipelines, as does a material
        // whose four-sample layers the driver refused. Nor where its targets ran out of video
        // memory at this size. Decided before culling is, which it switches off: a frame that
        // can't draw it keeps culling.
        let (pack_msaa, pack_surface) = (self.external.as_deref())
            .and_then(|n| n.terrain_layers())
            .map_or((true, false), |layers| {
                (
                    layers.msaa.is_some() && layers.displaced.is_none(),
                    layers.surface.is_some(),
                )
            });
        let msaa_on = self.msaa.wanted()
            && !frame.title
            && self.pack_post.as_ref().is_none_or(|p| p.1.is_none())
            && pack_msaa
            && !self.msaa.failed_at(
                self.world_post.pack_render_size(
                    [self.config.width, self.config.height],
                    self.executor.is_some_and(|c| c.engine_upscale),
                ),
                pack_surface,
            );
        // Frustum culling and camera-relative origins.
        let cull_proj = projection.views.cull().view_proj(projection.pose);
        let view = Frustum::new(frustum(cull_proj)).warped(frame.world_warp);
        let camera = frame.camera;
        let camera_section = camera_section(camera, self.layout.min_y());
        // The water mirror draws the same lists: they take in what its camera sees too
        // (above the screen's top, the far shore, the trees against the sky).
        let mirror_plane = frame
            .water_plane
            .filter(|_| !frame.title && self.wants_water_plane());
        let mirror = mirror_plane.map(|plane| {
            Frustum::new(frustum(view::mirror_view_projection(
                cull_proj,
                plane - frame.camera.y as f32,
            )))
        });
        // Solid quads facing away from the eye are left out: the bob moves
        // the eye off `camera`, so it is found from the projection. With the mirror, those
        // facing its eye are kept too: it sits straight below, at this camera-relative y.
        // Under a world warp the bend turns faces toward the camera that face away from its
        // flat eye, so every side is kept.
        let eye = view::projection_center(cull_proj)
            .filter(|_| self.sides_on && frame.world_warp.is_none());
        let mirror_low = mirror_plane
            .zip(eye)
            .map(|(plane, eye)| 2.0 * (plane - frame.camera.y as f32) - eye.y);
        let culling = !frame.title && frame.cave_culling;
        if culling {
            crate::spans::time("occlusion", || {
                self.start_occlusion(camera, frame.detail_distance)
            });
        }
        // A shader pack's shadow pass draws the sections in its camera's box, all of them (the
        // occlusion graph follows the eye, not the light), within shadowDistanceRenderMul; for
        // an Iris-format pack, only those whose shadow can fall into the camera's view.
        let state = external::FrameState { frame, output };
        if let Some(pipeline) = self.external.as_mut().filter(|_| !frame.title) {
            pipeline.begin_frame(&state);
        }
        let shadow_view = if frame.title {
            None
        } else {
            self.pack_post
                .as_ref()
                .and_then(|p| p.1.as_ref())
                .and_then(|p| external::ExternalPipeline::shadow_request(p, &state))
                .or_else(|| self.external.as_ref()?.shadow_request(&state))
        };
        let pack_terrain = !frame.title
            && self
                .pack_post
                .as_ref()
                .and_then(|p| p.1.as_ref())
                .is_some_and(|p| p.has_terrain());
        // A pack drawing solid and cutout terrain with programs of their own gets each part's
        // quads in draws of their own, as Metal's two solid passes do (`PackPost::split_terrain`),
        // on the frames it draws terrain itself: those whose draws are flat as its programs
        // read them (`pack_draws_terrain`; a frame with a pack's terrain is flat wherever flat
        // draws are on, unless they find no room). Elsewhere the game's own passes draw these
        // lists, laid out for them.
        let pack_split = pack_terrain
            && (self.flat.is_some() && self.flat_on) == self.pack_terrain_flat
            && self
                .pack_post
                .as_ref()
                .and_then(|p| p.1.as_ref())
                .is_some_and(|p| p.split_terrain());
        // Build split shadow draw groups whenever the pack splits shadow terrain, independent of
        // the preliminary flat-layout match: if `Flat::prepare` later falls back (`flat_frame ==
        // false`) while `pack_terrain_flat == false`, `matching_layout` still matches and the
        // shadow pass expects opaque and cutout groups to stay split.
        let pack_shadow_split = !frame.title
            && shadow_view.is_some()
            && self
                .pack_post
                .as_ref()
                .and_then(|p| p.1.as_ref())
                .is_some_and(|p| p.split_shadow_terrain());
        // `LevelRenderer.extractSectionDrawGroups`' fade-in time, for the instances.
        let fade_ms = self.chunk_fade_millis(frame.chunk_fade);
        // GPU culling's fading sections, decided at `fades.now`: before the gate, the record
        // check and `prepare`, which sends their flags, and no later than the instances' `now`,
        // so a section the pass draws whole is whole there too. Title frames draw no terrain
        // (a loading screen's fade-in time is 0): they leave them as they are.
        let fades = FadeInputs {
            now: Instant::now(),
            fade_ms,
            uploaded: &self.section_uploaded,
            retiring: &self.lod_transitions.retiring,
        };
        if !frame.title
            && let Some(gpu) = &mut self.gpu_culling
        {
            let (sections, rows) = (&mut self.sections, self.layout.sections());
            mark_fades(sections, &mut gpu.records, &mut gpu.fades, rows, fades);
        }
        // The near solid sections culled and drawn on the GPU (`gpu_culling`): never where a
        // shader pack's terrain, a shadow pass or the water mirror draws the CPU's lists, nor
        // under a native pack's `[displacement]`, whose grid takes its quads from the walk's
        // `visible`. Decided before the walk, so that a pass whose buffers no longer fit can
        // still switch GPU culling off.
        let radius = (frame.detail_distance / 16.0) as i32;
        let displaced = self.executor.is_some_and(|c| c.displacement);
        // A warped world is culled on the CPU, whose tests bend each box (`Frustum::warped`);
        // GPU culling's boxes stay flat.
        let mut gpu_frame = self.gpu_culling.is_some()
            && self.mesh_terrain.is_none()
            && frame.world_warp.is_none()
            && !msaa_on
            && !frame.title
            && !pack_terrain
            && shadow_view.is_none()
            && mirror_plane.is_none()
            && !displaced
            && !gpu_culling::looks_lose_base_vertex(
                &self.info,
                self.terrain_encoding.looks.terrain,
            );
        #[cfg(debug_assertions)]
        if gpu_frame {
            if self.gpu_checks.is_multiple_of(64) {
                self.check_gpu_records(fades);
            }
            self.gpu_checks = self.gpu_checks.wrapping_add(1);
        }
        self.frame_serial += 1;
        let serial = self.frame_serial;
        // GPU frames' statistics come back a frame or a few later (`GpuCulling::collect`).
        if let Some(gpu) = &mut self.gpu_culling
            && let Some((frame, stats)) = gpu.collect(&self.device)
        {
            self.show_stats(frame, stats);
        }
        // The walk reads the graph GPU culling is given (checked after it).
        #[cfg(debug_assertions)]
        let graph_given = self.occlusion.generation();
        if gpu_frame && let Some(gpu) = &mut self.gpu_culling {
            let input = gpu_culling::FrameInputs::new(
                camera,
                self.sections.min_y(),
                self.layout.sections() as i32,
                radius,
                &view,
            )
            .with_reach(self.occlusion.reach().filter(|_| culling))
            .with_eye(eye)
            .with_view_proj(projection.jittered)
            .with_occlude(self.cull_on);
            let prepared = crate::spans::time("gpu culling", || {
                gpu.prepare(
                    &self.device,
                    &self.queue,
                    &mut self.uploads,
                    encoder,
                    &input,
                    self.pass_times.own.as_mut(),
                )
            });
            // A frame whose planes leave the test's integers (the camera millions of blocks
            // above or below the level), or whose eye is not a number, is the CPU's.
            gpu_frame = prepared == gpu_culling::Prepared::Gpu;
            if prepared == gpu_culling::Prepared::OutOfMemory {
                log::warn!(
                    "Horizon renderer: GPU culling off until the next start: its buffers do not fit in video memory"
                );
                self.offer_gpu_culling(crate::graphics::GpuCullingOffer::OutOfMemory);
                let _ = self.set_gpu_culling(false);
            }
        }
        self.gpu_frame = gpu_frame;
        let reachable = &self.occlusion;
        let cutout = &self.lod_transitions.cutout;
        // Sections fading out (`leave_section`) are past the render distance:
        // drawn there until they have, or they popped out at once.
        self.lod_leaving_scratch.clear();
        self.lod_leaving_scratch.extend(
            self.lod_transitions
                .leaving
                .iter()
                .map(|&((x, _, z), _)| (x, z)),
        );
        let leaving = &self.lod_leaving_scratch;
        let mut visible = std::mem::take(&mut self.visible);
        visible.clear();
        self.section_view = (!frame.title).then_some((camera, radius, view));
        crate::spans::time("visibility", || {
            // The ordinary CPU walk can carry its candidates between frames. A mirror,
            // world warp, far terrain or a marked-only GPU walk needs its own tests.
            if !gpu_frame
                && !frame.title
                && mirror.is_none()
                && view.warp.is_none()
                && cutout.is_empty()
                && leaving.is_empty()
            {
                let generation = reachable.reach().filter(|_| culling).map(|g| g.generation);
                self.sections.walk_camera(
                    camera,
                    radius,
                    &view,
                    generation,
                    |k| !culling || reachable.contains(k),
                    &mut visible,
                );
                return;
            }
            // GPU culling draws the solid quads of the near whole sections it has records of:
            // within the render distance the walk lists only those with translucent quads,
            // without a record or fading (`SectionGpu::listed`).
            self.sections.walk(
                camera,
                radius,
                &Frusta(view, mirror),
                |k| !culling || reachable.contains(k),
                |x, z| {
                    (!cutout.is_empty() && cutout.contains(&(x, z)))
                        || (!leaving.is_empty() && leaving.contains(&(x, z)))
                },
                gpu_frame,
                &mut visible,
            )
        });
        #[cfg(debug_assertions)]
        assert!(
            !gpu_frame || self.occlusion.generation() == graph_given,
            "the walk reads the graph GPU culling was given"
        );
        let now = std::time::Instant::now();
        let mut visible_lods = std::mem::take(&mut self.visible_lods);
        visible_lods.clear();
        if frame.title {
            visible.clear();
        } else if !self.lod_transitions.tracker.waiting_for_batch(&self.lods) {
            self.lods.visible(camera, &view, now, &mut visible_lods);
            resident::sort_by_distance(&mut visible_lods, |v| v.distance, |v| v.key);
        }
        let (mut shadow_visible, shadow_lods) = self.collect_shadow_sections(
            frame,
            encoder,
            shadow_view.as_ref(),
            cull_proj,
            now,
            radius,
        );
        crate::spans::time("world view visibility", || {
            self.walk_world_views(encoder, frame, radius)
        });
        // A `shaders/` pack that draws the terrain, or its shadow, sees it as Iris does.
        let shaders_pack = !frame.title
            && self
                .pack_post
                .as_ref()
                .and_then(|p| p.1.as_ref())
                .is_some_and(|p| p.has_terrain() || p.has_shadow());
        if shaders_pack {
            let from = pack_terrain_camera(camera);
            let lists = self.world_views.sections.sections_mut();
            for v in visible
                .iter_mut()
                .chain(shadow_visible.iter_mut())
                .chain(lists)
            {
                v.origin = resident::origin(v.key, self.sections.min_y(), from)
                    .as_vec3()
                    .to_array();
            }
        }
        Visibility {
            msaa_on,
            view,
            camera_section,
            mirror_plane,
            mirror,
            eye,
            mirror_low,
            shadow_view,
            pack_terrain,
            pack_split,
            pack_shadow_split,
            fade_ms,
            radius,
            gpu_frame,
            serial,
            now,
            visible,
            visible_lods,
            shadow_visible,
            shadow_lods,
        }
    }

    fn collect_shadow_sections(
        &mut self,
        frame: &Frame,
        encoder: &mut wgpu::CommandEncoder,
        shadow_view: Option<&external::ShadowView>,
        cull_proj: Mat4,
        now: Instant,
        radius: i32,
    ) -> (Vec<resident::Visible>, Vec<lod::Visible>) {
        let mut shadow_visible = std::mem::take(&mut self.shadow_visible);
        shadow_visible.clear();
        let mut shadow_lods = std::mem::take(&mut self.shadow_lods);
        shadow_lods.clear();
        if let Some(v) = shadow_view {
            // Shadow terrain is drawn bent as the view's is: its culls bend each box first too.
            let light = ShadowCull {
                light: shadow_box(v).warped(self.world_warp),
                casters: v
                    .view_casters
                    .then(|| shadow_casters(cull_proj, v.light).map(|f| f.warped(self.world_warp))),
                reach: v.distance,
            };
            let mut boxed = std::mem::take(&mut self.shadow_boxed_scratch);
            let mut seen = std::mem::take(&mut self.shadow_seen_scratch);
            crate::spans::time("shadow visibility", || {
                // Within the unculled distance every section, then those in the light's box.
                if let Some(d) = v.unculled {
                    let all = ShadowCull {
                        light: Frustum::new([glam::Vec4::W; 6]),
                        casters: None,
                        reach: v.distance,
                    };
                    let near = radius.min((d / 16.0).ceil() as i32);
                    self.sections.visible_unsorted(
                        frame.camera,
                        near,
                        &all,
                        |_| true,
                        |_, _| false,
                        &mut shadow_visible,
                    );
                }
                boxed.clear();
                self.sections.visible_unsorted(
                    frame.camera,
                    radius,
                    &light,
                    |_| true,
                    |_, _| false,
                    &mut boxed,
                );
                seen.clear();
                seen.extend(shadow_visible.iter().map(|s| s.key));
                shadow_visible.extend(boxed.drain(..).filter(|s| !seen.contains(&s.key)));
            });
            self.shadow_boxed_scratch = boxed;
            self.shadow_seen_scratch = seen;
            // Nearest the light first. The lists come unsorted: their order by distance from the
            // camera would be undone here.
            sort_shadow_sections(&mut shadow_visible, v.light);
            for v in &shadow_visible {
                self.sort_unseen(encoder, v.slot, v.key, frame.camera);
            }
            // Far tiles cast within the shadow camera's box (the pack's map distance).
            shadow_lods.extend(self.lods.places().filter_map(|(at, &key, tile)| {
                let caster = tile.shadow_caster(key, frame.camera, &light, now)?;
                Some(lod::Visible { at, ..caster })
            }));
            shadow_lods.sort_unstable_by_key(|v| v.key);
        }
        (shadow_visible, shadow_lods)
    }

    pub(super) fn animate_visible_layers(
        &mut self,
        frame: &Frame,
        encoder: &mut wgpu::CommandEncoder,
        walk: &Visibility,
    ) {
        if self.animated_textures {
            let cull_inactive = !frame.title && !walk.gpu_frame;
            let has_modes = self.animated.sprites.has_modes();
            // On GPU-culled and title frames (`!cull_inactive`), an unculled pass
            // updates every animated layer for `frame.ticks`, so repeated renders
            // of the same tick skip both the visibility walk and `animate`.
            // On CPU-culled frames (`cull_inactive`), we still gather visible
            // layers and skip `animate` only when every visible animated layer was
            // already processed on this tick; a previously culled sprite entering
            // view mid-tick still animates immediately instead of staying stale.
            if has_modes || !self.animated.tick.all_done_for(frame.ticks) {
                if cull_inactive {
                    self.animated.active_layers.fill(0);
                    let lists = self.world_views.sections.sections();
                    for v in walk.visible.iter().chain(&walk.shadow_visible).chain(lists) {
                        let s = self.sections.get(v.slot);
                        for &layer in &*s.animated_layers {
                            let layer = layer as usize;
                            self.animated.active_layers[layer / u64::BITS as usize] |=
                                1_u64 << (layer % u64::BITS as usize);
                        }
                    }
                    for v in walk.visible_lods.iter().chain(walk.shadow_lods.iter()) {
                        let tile = self.lods.listed(v);
                        // The mesh coming in too, while a stand-in is drawn in its place.
                        let (drawn, mesh) = (tile.drawn(), &*tile.mesh);
                        let next = (!std::ptr::eq(drawn, mesh)).then_some(mesh);
                        for s in std::iter::once(drawn).chain(next) {
                            for &layer in &*s.animated_layers {
                                let layer = layer as usize;
                                self.animated.active_layers[layer / u64::BITS as usize] |=
                                    1_u64 << (layer % u64::BITS as usize);
                            }
                        }
                    }
                    // Visibility is collected before terrain draw commands are recorded,
                    // so upload the current mask here and keep animation updates ahead
                    // of every draw in this command buffer.
                    if has_modes
                        || self
                            .animated
                            .tick
                            .needs_culled_pass(frame.ticks, &self.animated.active_layers)
                    {
                        self.animate(encoder, frame.ticks, true);
                    }
                } else {
                    // A GPU frame's walk leaves out the sections GPU culling draws:
                    // every layer animates.
                    self.animate(encoder, frame.ticks, false);
                    if !has_modes {
                        self.animated.tick.mark_all(frame.ticks);
                    }
                }
            }
        }
    }
}
