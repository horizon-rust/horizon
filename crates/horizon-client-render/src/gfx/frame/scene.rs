//! Prepare shader inputs and choose the targets before laying out the vertex streams.

use super::*;

impl Renderer {
    pub(super) fn upload_scene_inputs(
        &mut self,
        frame: &Frame,
        encoder: &mut wgpu::CommandEncoder,
        projection: &Projection,
    ) -> RecordedResult<SceneInputs> {
        let debug_depth = frame.debug_lines.len() as u32;
        let debug_opaque = frame
            .debug_lines
            .iter()
            .filter(|l| debug_line_opaque(l))
            .count() as u32;
        let debug_top = frame.debug_lines_on_top.len() as u32;
        let crosshair = frame.debug_crosshair.len() as u32;
        if debug_depth + debug_top + crosshair > 0 {
            let needed = u64::from(debug_depth + debug_top + crosshair);
            if needed > self.lines.capacity {
                let capacity = needed.next_power_of_two();
                let usage = wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST;
                let made = frame_targets::buffer(&self.device, "Debug lines", 32 * capacity, usage);
                let Some(buffer) = made else {
                    return Err(RecordFailure::NoRoom);
                };
                self.lines.capacity = capacity;
                self.lines.buffer = buffer;
            }
            let lines = &mut self.lines.scratch;
            lines.clear();
            lines.extend(
                debug_lines_opaque_first(frame.debug_lines)
                    .chain(frame.debug_lines_on_top)
                    .chain(frame.debug_crosshair)
                    .copied(),
            );
            self.uploads
                .buffer(encoder, &self.lines.buffer, 0, bytemuck::cast_slice(lines));
        }
        self.weather.prepare(
            &self.device,
            encoder,
            &mut self.uploads,
            frame.weather,
            frame.weather_time,
        );
        let pack = self.pack_blocks(
            frame,
            projection.fog,
            projection.globals.fog_ends,
            &projection.globals,
        );
        // Draw native world primitives with the world’s jittered projection and pixel widths.
        let world_primitives = !frame.title && {
            let uploads = &mut self.uploads;
            self.world_primitives.set_core_blocks(
                &pack,
                projection.views.primary(),
                projection.pose,
                projection.jitter,
                projection.fog_color,
            );
            self.world_primitives
                .set_world_warp(WorldWarp::uniform(frame.world_warp));
            self.world_primitives.prepare(
                &self.device,
                &mut |buffer, offset, bytes| uploads.buffer(encoder, buffer, offset, bytes),
                &frame.world_primitives,
                projection.jittered,
                [self.config.width, self.config.height],
                &self.entity_atlas,
            )
        };
        self.write_core_text(
            &pack,
            frame.hud,
            projection.views.primary(),
            projection.pose,
            projection.jitter,
            projection.fog_color,
        );
        let outline_edges = frame.outline.len().min(MAX_OUTLINE_EDGES as usize);
        if outline_edges > 0 {
            // The same per-line colour and pixel width layout as the gizmo lines. A high
            // contrast outline is two strokes: the black one first, the bright one after it.
            outline_vertices_into(
                &frame.outline[..outline_edges],
                frame.camera,
                &mut self.lines.outline_edges_scratch,
            );
            let width = outline_width(self.config.width);
            let edges = &self.lines.outline_edges_scratch;
            let lines = &mut self.lines.outline_lines_scratch;
            lines.clear();
            let stroke = |color: u32, width: f32, lines: &mut Vec<[f32; 8]>| {
                for e in edges {
                    let mut line = [0.0; 8];
                    line[..6].copy_from_slice(e);
                    line[6] = f32::from_bits(color);
                    line[7] = width;
                    lines.push(line);
                }
            };
            // A custom outline (PvP & HUD) takes the bright stroke's colour, scales both widths.
            let (custom, scale) = frame.look.outline.map_or((None, 1.0), |o| (Some(o.0), o.1));
            if frame.outline_high_contrast {
                stroke(0xff00_0000, 7.0 * scale, lines);
                stroke(custom.unwrap_or(0xff57_ffe1), width * scale, lines);
            } else {
                stroke(custom.unwrap_or(0x6600_0000), width * scale, lines);
            }
            self.uploads
                .buffer(encoder, &self.lines.outline, 0, bytemuck::cast_slice(lines));
            if let Some(core) = &self.lines.core {
                let data = core_lines::uniforms(
                    pack.globals,
                    projection.views.primary(),
                    projection.pose,
                    projection.jitter,
                    projection.globals.outline_params[3],
                    projection.fog_color,
                    pack.fog,
                );
                self.uploads.buffer(encoder, core.uniform(), 0, &data);
            }
        }
        let pack_draws_sky = projection.pack_post
            && self
                .pack_post
                .as_ref()
                .and_then(|p| p.1.as_ref())
                .is_some_and(|p| p.has_sky());
        let pack_sky_visibility = self.pack_sky_visibility(projection.pack_post);
        let visible_stars = frame.stars.filter(|&(_, brightness)| {
            !frame.title
                && brightness > 0.0
                && !pack_draws_sky
                && !self.executor.is_some_and(|c| c.hides_stars)
                && pack_sky_visibility.stars
        });
        if let Some(core) = &self.sky.core
            && !frame.title
            && projection.sky_visible
            && (frame.skybox || frame.end_sky)
            && !pack_draws_sky
        {
            let view = projection.views.primary();
            let mut sky_projection = None;
            core.prepare(
                frame,
                pack_sky_visibility,
                visible_stars,
                view.view,
                |buffer, model, color| {
                    // Far enough for the disc's rim, 512 out: the sky draws without a depth test.
                    let sky_matrix = *sky_projection.get_or_insert_with(|| {
                        let fov = (2.0 * view.tan_half_fov.atan()).to_degrees();
                        projection.jitter
                            * world_projection(fov, view.aspect, 2048.0)
                            * projection.pose
                    });
                    let data = core_uniforms::uniforms(
                        pack.globals,
                        sky_matrix,
                        model,
                        color,
                        projection.fog_color,
                        pack.fog,
                    );
                    self.uploads.buffer(encoder, buffer, 0, &data);
                },
            );
        }
        Ok(SceneInputs {
            debug_depth,
            debug_opaque,
            debug_top,
            crosshair,
            pack,
            world_primitives,
            outline_edges,
            pack_draws_sky,
            pack_sky_visibility,
            visible_stars,
        })
    }

    pub(super) fn route_entities<'a>(
        &mut self,
        frame: &Frame<'a>,
        encoder: &mut wgpu::CommandEncoder,
    ) -> EntitySource<'a> {
        let skin = frame.skin.filter(|skin| match &mut self.entity_skin {
            Some(skinner) => skinner.register(&self.device, &mut self.uploads, encoder, skin),
            None => false,
        });
        let pack_skin = !frame.title
            && skin.is_some()
            && self
                .pack_post
                .as_ref()
                .and_then(|(_, post)| post.as_ref())
                .is_some_and(|post| post.skins_entities());
        // While a shader pack draws entities, the runs of `entity_spans` its programs draw are
        // left out of Horizon's own entity draw.
        let mut pack_entities = false;
        if !frame.title
            && let Some((_, Some(post))) = &mut self.pack_post
            && post.has_entities()
        {
            pack_entities = true;
            post.prepare_entities(
                &self.device,
                &self.queue,
                frame.entities,
                frame.entity_spans,
                frame.crumbling_sprite,
                frame.end_portal_sprites[1],
                &mut self.pack_entity_rest,
                skin.filter(|_| pack_skin),
                (frame.entity_motion, frame.entity_motion_posed),
            );
        }
        EntitySource {
            skin,
            pack_skin,
            pack_entities,
        }
    }

    pub(super) fn choose_world_targets(
        &mut self,
        frame: &Frame,
        work: &Recording,
        projection: &Projection,
        walk: &Visibility,
        scene: &SceneInputs,
    ) -> WorldTargets {
        // The world's targets: the screen, or the scaled target of `post`.
        // One of Horizon's own packs reads the same world target.
        let native_post = !frame.title && self.executor.is_some();
        let pack_reads_world = projection.pack_post || native_post;
        // Before the frame chooses how it draws translucent things: the world's size decides
        // whether improved transparency has the room for its targets.
        let world_window = [self.config.width, self.config.height];
        let world_always = pack_reads_world || work.fg_frames.is_some() || walk.msaa_on;
        // Release occlusion culling's retained depth view and Hi-Z pyramid before
        // `world_post.prepare` drops and replaces a scaled target so the old
        // depth texture's memory is freed before allocating the replacement.
        if self
            .world_post
            .will_replace_target(world_window, world_always, projection.pack_post)
            && let Some(cull) = &mut self.cull
        {
            cull.forget_depth();
        }
        let scaled = self.world_post.prepare(
            &self.device,
            world_window,
            world_always,
            projection.pack_post,
        );
        // A Java shader pack rebuilds the picture from its own buffers, over whatever the world
        // pass drew: see-through text and mods' primitives (every stage in order) draw over its
        // output instead. A pack that draws no geometry and reads no depth keeps the world pass's
        // picture, and leaves its own depth unwritten: they stay in the world pass then.
        let pack_writes_depth = (self.pack_post.as_ref())
            .and_then(|p| p.1.as_ref())
            .is_some_and(|p| p.writes_depth());
        let pack_redraws_world = projection.pack_post && pack_writes_depth && scaled.is_some();
        let primitives_after_pack = scene.world_primitives && pack_redraws_world;
        let pass_primitives = scene.world_primitives && !primitives_after_pack;
        // The over-pack pass's converted depth outlives frames that draw nothing there, so a name
        // or a mod drawing on some frames only doesn't make it again each time; without a pack
        // writing depth, nothing is kept.
        if let Some(primitives) = &mut self.pack_primitives {
            let pack_depth = projection.pack_post
                && pack_writes_depth
                && (self.pack_post.as_ref())
                    .and_then(|p| p.1.as_ref())
                    .is_some_and(|p| p.depth_texture().is_some());
            if pack_depth {
                primitives.keep_for([work.target_texture.width(), work.target_texture.height()]);
            } else {
                primitives.release();
            }
        }
        // GameRenderer.useImprovedTransparency. A shader pack keeps its own
        // path. Without the room for its targets (#13624) this frame draws translucent things
        // the ordinary way.
        let mut oit_on = !frame.title && self.improved_transparency_runs();
        if oit_on {
            let size = self
                .world_post
                .size()
                .filter(|_| scaled.is_some())
                .unwrap_or([self.config.width, self.config.height]);
            let (device, layout, sprites) =
                (&self.device, &self.terrain_layout, self.terrain_sprites);
            let clouds = [0, 1].map(|i| self.clouds.pipeline.get_bind_group_layout(i));
            let format = self.output.frame.format;
            let flat = self
                .flat
                .as_ref()
                .map(|f| f.translucent.get_bind_group_layout(1));
            let features = [
                self.feature_pipelines.entity.get_bind_group_layout(0),
                self.weather.pipeline().get_bind_group_layout(1),
                self.border.pipeline.get_bind_group_layout(0),
            ];
            oit_on = self
                .oit
                .get_or_insert_with(|| {
                    oit::Oit::new(
                        device,
                        layout,
                        flat.as_ref(),
                        [&features[0], &features[1], &features[2]],
                        [&clouds[0], &clouds[1]],
                        sprites,
                        format,
                    )
                })
                .fit(&self.device, size);
        }
        // Off for want of room (#13624): its targets are let go until the size changes.
        if !oit_on
            && let Some(oit) = &mut self.oit
            && oit.no_room
        {
            oit.let_go();
        }
        self.cracks_transparent = oit_on && !projection.hdr_gain;
        WorldTargets {
            native_post,
            pack_reads_world,
            scaled,
            pack_redraws_world,
            primitives_after_pack,
            pass_primitives,
            oit_on,
        }
    }
}
