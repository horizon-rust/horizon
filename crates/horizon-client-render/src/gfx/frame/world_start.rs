//! Dispatch culling, bind the shadow and mirror inputs and select the sky and depth policies.

use super::*;

impl Renderer {
    pub(super) fn start_world(
        &mut self,
        frame: &Frame,
        work: &mut Recording,
        output: &output::EffectiveOutput,
        plan: &WorldPlan,
    ) -> WorldOutput {
        let encoder = &mut work.encoder;
        // The frame draws into whatever `target_texture` gave: the surface's image,
        // a readback stand-in in the frame's format (a 0.2 pack's float frame, with
        // frame generation too), or HDR's own frame. The view is in its format.
        let view_target = work
            .target_texture
            .create_view(&wgpu::TextureViewDescriptor {
                format: Some(work.target_texture.format().remove_srgb_suffix()),
                ..Default::default()
            });
        if let Some(timer) = &mut self.gpu_timer {
            timer.begin(encoder);
        }
        if plan.walk.gpu_frame
            && let Some(gpu) = &mut self.gpu_culling
        {
            gpu.dispatch(encoder, self.pass_times.own.as_mut());
        } else {
            self.show_stats(plan.walk.serial, plan.terrain.cpu);
        }
        self.set_up_pack_timing();
        work.laps.lap("r_uploads");
        self.ray_prepare(encoder, frame.camera, frame);
        // Phase 2 of occlusion culling draws over the depth, and a shader pack or TAA reads it.
        // Post effects (a resource pack's chains, `use_depth_buffer`) read the world's depth
        // after the world pass, as `GameRenderer.render` hands them the main target's.
        let post_reads_depth = !frame.title && !frame.post_effects.effects.is_empty();
        let keep_depth = plan.targets.pack_reads_world
            || post_reads_depth
            || (plan.projection.taa && self.world_post.taa)
            || plan.targets.oit_on
            || native_render::needs().world_depth
            || work.fg_frames.is_some();
        // The pack's program reads the vertices this frame's draws bind.
        let matching_layout = plan.terrain.flat_frame == self.pack_terrain_flat;
        let pack_draws_terrain = plan.walk.pack_terrain && matching_layout;
        // The shadow camera's lists, drawn by the pack's shadow programs.
        let pack_draws_shadow = plan.walk.shadow_view.is_some() && matching_layout;
        let pack_draws_celestial = plan.projection.pack_post
            && self
                .pack_post
                .as_ref()
                .and_then(|p| p.1.as_ref())
                .is_some_and(|p| p.has_celestial());
        let pack_draws_water = pack_draws_terrain
            && self
                .pack_post
                .as_ref()
                .and_then(|p| p.1.as_ref())
                .is_some_and(|p| p.has_water());
        let pack_draws_outline = plan.projection.pack_post
            && self
                .pack_post
                .as_ref()
                .and_then(|p| p.1.as_ref())
                .is_some_and(|p| p.has_lines());
        let pack_draws_weather = plan.projection.pack_post
            && self
                .pack_post
                .as_ref()
                .and_then(|p| p.1.as_ref())
                .is_some_and(|p| p.has_weather());
        let (world_view, world_depth) = match &plan.targets.scaled {
            Some((color, depth)) => (color, depth),
            None => (&view_target, self.depth.as_ref().expect(WINDOW_DEPTH)),
        };
        // GPU culling and mesh occlusion share `cull`'s Hi-Z pyramid.
        let gpu_occluding =
            plan.walk.gpu_frame && self.gpu_culling.as_ref().is_some_and(|g| g.occluding());
        if (plan.draws.solid.culling || gpu_occluding || plan.terrain.mesh_occluding)
            && let Some(cull) = &mut self.cull
        {
            cull.bind_depth(&self.device, world_depth);
        }
        // The hand draws at the end of the world pass, after a depth reset, when nothing runs
        // between them (a scaled world's post pass, HDR's world copy, a native mod's
        // `world_drawn`): one render pass fewer, ~10 µs of wgpu's encoding a frame.
        let hand_in_world = (frame.hand.len() / 4) > 0
            && !plan.projection.pack_draws_hand
            && plan.targets.scaled.is_none()
            && self.hdr.is_none()
            // Frame generation draws the hand over the real and the made frame after the world.
            && work.fg_frames.is_none()
            && !native_render::world_drawn_hooked();
        if plan.targets.oit_on
            && let Some(oit) = &mut self.oit
        {
            oit.prepare(
                &self.device,
                &mut self.uploads,
                encoder,
                &plan.projection.views.primary().projection,
                !self.fullbright && self.pack_lightmap.is_some(),
                [
                    plan.batch.counts.water_mask_quads > 0,
                    plan.clouds.draw_oit(),
                    plan.batch.weather_quads > 0,
                ],
            );
        }
        let pack_sky_clear = plan
            .scene
            .pack_draws_sky
            .then(|| self.pack_post.as_ref().and_then(|p| p.1.as_ref()))
            .flatten()
            .and_then(|p| p.sky_clear());
        let clear = if let Some([r, g, b, a]) = pack_sky_clear {
            wgpu::Color {
                r: f64::from(r),
                g: f64::from(g),
                b: f64::from(b),
                a: f64::from(a),
            }
        } else if frame.title || (frame.end_sky && !frame.underwater && sky_open(frame)) {
            wgpu::Color::BLACK
        } else {
            wgpu::Color {
                r: f64::from(plan.projection.fog_color[0]),
                g: f64::from(plan.projection.fog_color[1]),
                b: f64::from(plan.projection.fog_color[2]),
                a: 1.0,
            }
        };
        let clear = linear_blend::stored_clear(clear, self.output.frame.linear_light);
        work.laps.lap("r_world_pass");
        // One of Horizon's own packs: this frame's inputs; in a timed frame its sky draws in a
        // pass of its own, so that it has a time of its own.
        let mut native_sky_pass = false;
        if !frame.title
            && let Some(native) = &mut self.external
        {
            native_sky_pass = native.start_frame(external::FrameStart {
                device: &self.device,
                queue: &self.queue,
                frame,
                size: self
                    .world_post
                    .size()
                    .filter(|_| plan.targets.scaled.is_some())
                    .unwrap_or([self.config.width, self.config.height]),
                projection: plan.projection.views.primary().projection,
                output,
                lights: &self.light_blocks,
                light_revision: self.light_revision,
                min_y: self.layout.min_y(),
                sky_visible: plan.projection.sky_visible,
                scene: self.ray_scene.as_ref(),
                lightmap: &self.lightmap_pixels,
                jitter: self.world_post.jitter_clip(),
            });
        }
        // One of Horizon's own packs: its shadow passes, from the shadow camera's lists.
        if !frame.title
            && let Some(native) = &mut self.external
        {
            let lists = plan
                .walk
                .shadow_view
                .is_some()
                .then(|| external::ShadowLists {
                    group: &self.group,
                    sections: SectionLists {
                        draws: &self.draws,
                        pages: &self.draw_pages,
                        arena: &self.arena,
                        translucent_arena: self.translucent_arena.as_ref(),
                        sorted_indices: &self.sorted_indices,
                        indices: &self.indices,
                        flat: self.flat.as_ref(),
                        multi_draw: self.multi_draw,
                        looks: self.look_groups.as_ref(),
                    },
                    flat_frame: plan.terrain.flat_frame,
                    cache: frame.shadow_cache.then(|| external::ShadowScene {
                        revision: frame.shadow_scene_revision,
                        meshes: (self.sections.insertions(), self.sections.removals()),
                        camera: frame.camera.to_array().map(f64::to_bits),
                        ticks: frame.ticks,
                    }),
                    instances: &self.instances,
                    indirect: &self.indirect,
                    draws: [
                        plan.draws.shadow.shadow_first,
                        plan.draws.shadow.shadow_solid,
                        plan.draws.shadow.shadow_translucent,
                    ],
                    entity_group: &self.entity_group,
                    entity_vertices: &self.entity_buffer,
                    entity_quads: plan.batch.counts.entity_quads,
                    shadow_only_quads: plan.vertices.shadow_only_quads,
                    outline_base: plan.vertices.outline_base,
                    // Every retained block-entity section, in view or not: the light sees past the
                    // camera's frustum, and sections that aren't resident hold nothing to cast.
                    static_entities: external::StaticEntityLists {
                        group: &self.static_entities.group,
                        indices: &self.static_entities.indices,
                        sections: (self.static_entities.sections.values())
                            .filter(|gpu| gpu.vertices / 4 <= self.static_entities.index_quads)
                            .map(|gpu| external::StaticEntitySection {
                                vertices: &gpu.buffer,
                                origin: &gpu.origin_buffer,
                                quads: gpu.vertices / 4,
                            })
                            .collect(),
                    },
                });
            native.draw_shadow(external::ShadowDraws {
                device: &self.device,
                encoder,
                timing: self.pass_times.own.as_mut(),
                lists,
            });
            let scene = self.ray_scene.as_ref().and_then(|s| s.traced(frame.camera));
            native.before_world(&self.device, encoder, scene.as_ref());
        }
        if native_sky_pass && let Some(native) = &mut self.external {
            native.draw_sky_pass(external::SkyPass {
                device: &self.device,
                encoder,
                target: (world_view, self.output.frame.format),
                depth: world_depth,
                clear,
                globals: &self.group,
            });
        }
        work.laps.lap("r_pack_inputs");
        let reflection = self.draw_water_mirror(
            encoder,
            frame,
            &plan.projection.globals,
            plan.walk.mirror_plane,
            plan.targets.scaled.is_some(),
            plan.projection.view_proj,
            plan.projection.jitter,
            clear,
            plan.projection.sky_visible,
            plan.terrain.flat_frame,
            plan.draws.solid.solid_draws,
        );
        // Taken again: the call above needs all of `self`.
        let world_depth = match &plan.targets.scaled {
            Some((_, depth)) => depth,
            None => self.depth.as_ref().expect(WINDOW_DEPTH),
        };
        // One of Horizon's own packs: the mirror its material reads, and its copies of the world
        // before translucent terrain and its surface target, the size of this frame's targets.
        if let Some(native) = &mut self.external {
            native.prepare_world_targets(external::WorldTargets {
                device: &self.device,
                encoder,
                reflection,
                title: frame.title,
                depth: world_depth.texture(),
                color: plan.targets.scaled.as_ref().map(|(c, _)| c.texture()),
            });
            if !frame.title {
                native.bind_scene(&self.device, self.ray_scene.as_ref(), frame.camera);
            }
        }
        work.laps.lap("r_mirror");
        // A pack's solid terrain may draw with or without its depth pre-pass, whichever its
        // frames' GPU times favour (`prepass_tune`). Without timestamps it keeps the pre-pass.
        if let (Some(native), Some(timer)) = (&mut self.external, &mut self.gpu_timer) {
            for (mark, ms) in timer.marked.drain(..) {
                native.prepass_sample(mark, ms);
            }
            if !frame.title {
                let size = world_depth.texture().size();
                let key = prepass_tune::Key {
                    pixels: size.width as f32 * size.height as f32,
                    sections: self.sections.len() as f32,
                    msaa: plan.walk.msaa_on,
                };
                timer.mark(native.tune_prepass(key, Instant::now()));
            }
        }
        WorldOutput {
            view_target,
            keep_depth,
            pack_draws_terrain,
            pack_draws_shadow,
            pack_draws_celestial,
            pack_draws_water,
            pack_draws_outline,
            pack_draws_weather,
            gpu_occluding,
            hand_in_world,
            clear,
            native_sky_pass,
        }
    }
}
