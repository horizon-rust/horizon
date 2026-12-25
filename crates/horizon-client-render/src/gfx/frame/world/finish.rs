//! Finish mod stages, world features, clouds, weather, the border, and the in-world hand.

use super::*;

impl Renderer {
    pub(super) fn finish_world_layers(
        &self,
        ctx: &Passes<'_>,
        pass: &mut pack_timing::CountedPass<'_>,
        mut primitive_stage: usize,
        additive_targets: &entity_batch::AdditiveTargets<'_>,
        size: [u32; 2],
        timing: &mut Option<pack_timing::PassTiming>,
    ) {
        // RenderLevelStageEvent.AfterTranslucentBlocks: after translucent terrain, here or
        // OIT's.
        if ctx.plan.targets.pass_primitives
            && !ctx.world.pack_draws_water
            && !ctx.world.pack_draws_terrain
        {
            self.world_primitives
                .draw_through(pass, &mut primitive_stage, 2);
            pass.set_bind_group(0, &self.group, &[]);
            ctx.bind(pass);
            pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        }
        self.draw_features_after_terrain(
            pass,
            timing.as_mut(),
            ctx.frame,
            &ctx.plan.batch.counts,
            ctx.plan.targets.oit_on,
            ctx.entity_stage,
            &|pass| ctx.bind(pass),
            ctx.has_additive(true).then_some(additive_targets),
            ctx.plan.batch.oit_world_text,
            ctx.plan.scene.outline_edges,
            ctx.world.pack_draws_outline,
            ctx.plan.projection.hdr_gain,
        );
        if ctx.plan.clouds.mod_clouds && !ctx.plan.clouds.pack_draws_clouds {
            // A native mod's clouds: it draws into the open world pass where the vanilla
            // clouds would, on the pass's own colour and reversed-depth attachments.
            if let Some(input) = ctx.frame.clouds.as_ref() {
                pass.stage(timing.as_mut(), "clouds");
                // The pass attachments' size: smaller than the window when the world
                // draws at a lower resolution.
                let pass_size = match &ctx.plan.targets.scaled {
                    Some(_) => self.world_post.size().unwrap_or(size),
                    None => size,
                };
                let look = pack_uniforms::world_look(
                    ctx.frame,
                    (self.pack_post.as_ref())
                        .and_then(|p| p.1.as_ref())
                        .map(|p| (p.sun_path_rotation(), ctx.frame.sky.moon_angle))
                        .or_else(|| {
                            (self.external.as_ref())
                                .map(|p| (p.sun_path_rotation(), p.moon_angle(ctx.frame)))
                        }),
                );
                native_render::world_clouds(&mut native_render::WorldClouds {
                    device: &self.device,
                    queue: &self.queue,
                    pass,
                    color_format: self.output.frame.format,
                    linear_light: self.output.frame.linear_light,
                    size: pass_size,
                    view_proj: ctx.plan.projection.view_proj,
                    jittered: ctx.plan.projection.jittered,
                    camera: ctx.frame.camera,
                    look,
                    height: input.height,
                    time: input.time,
                    partial_tick: input.partial_tick,
                    color: input.color,
                });
                pass.set_bind_group(0, &self.group, &[]);
                ctx.bind(pass);
                pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
                // A mod can leave its own viewport or scissor set: put the pass's full
                // ones back for the draws after it.
                pass.set_viewport(0.0, 0.0, pass_size[0] as f32, pass_size[1] as f32, 0.0, 1.0);
                pass.set_scissor_rect(0, 0, pass_size[0], pass_size[1]);
            }
        } else if ctx.plan.clouds.in_view()
            && !ctx.plan.clouds.pack_draws_clouds
            && !ctx.plan.targets.oit_on
        {
            pass.stage(timing.as_mut(), "clouds");
            pass.set_pipeline(&self.clouds.pipeline);
            pass.set_bind_group(0, &self.entity_group, &[]);
            pass.set_bind_group(1, &self.clouds.group, &[]);
            // The classic pass blends in submission order over a
            // depth-writing target, so it keeps the mesh's original
            // quad order (the sector ranges would reorder overlapping
            // faces). Sector culling applies under OIT, where every
            // stage blends commutatively; here off-screen sectors are
            // clipped by the rasterizer instead.
            pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.set_vertex_buffer(0, self.clouds.instances.slice(..));
            pass.draw_indexed(0..6, 0, 0..ctx.plan.clouds.data.quads);
        }
        // LevelRenderer.executeClassicTransparency: weather after translucent
        // terrain and clouds, so the water behind the rain is drawn first.
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        if !ctx.world.pack_draws_weather && !ctx.plan.targets.oit_on {
            pass.stage(timing.as_mut(), "weather");
            let native = self.external.as_ref().filter(|_| !ctx.frame.title);
            if !native.is_some_and(|n| n.draw_weather(pass, &self.weather, &self.entity_group)) {
                if ctx.frame.dynamic_lights.is_empty()
                    && ctx.frame.colored_lights.is_empty()
                    && ctx.frame.world_warp.is_none()
                {
                    self.weather.draw_streaks(pass, &self.entity_group);
                } else {
                    self.weather.draw(pass, &self.entity_group);
                }
            }
            pass.set_bind_group(0, &self.group, &[]);
        }
        // RenderLevelStageEvent.AfterWeather: after the rain and snow this pass drew.
        if ctx.plan.targets.pass_primitives
            && !ctx.world.pack_draws_weather
            && !ctx.plan.targets.oit_on
        {
            self.world_primitives
                .draw_through(pass, &mut primitive_stage, 3);
            pass.set_bind_group(0, &self.group, &[]);
            ctx.bind(pass);
            pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        }
        // LevelRenderer: the world border after translucent terrain and weather.
        if let Some(b) = ctx
            .frame
            .border
            .as_ref()
            .filter(|_| !ctx.frame.title && !ctx.plan.targets.oit_on)
        {
            pass.stage(timing.as_mut(), "world border");
            pass.set_pipeline(&self.border.pipeline);
            pass.set_bind_group(0, &self.border.group, &[]);
            pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.set_vertex_buffer(0, self.border.vertices.slice(..));
            for &side in &b.sides {
                let first = side as u32 * 6;
                pass.draw_indexed(first..first + 6, 0, 0..1);
            }
            pass.set_bind_group(0, &self.group, &[]);
        }
        // LevelRenderer.executeSeeThrough, after the rest of the world.
        if ctx.plan.vertices.see_through_quads > 0 && !ctx.plan.vertices.see_through_after_pack {
            pass.stage(timing.as_mut(), "see-through");
            pass.set_vertex_buffer(0, self.entity_buffer.slice(..));
            self.draw_world_text(
                pass,
                core_text::Mode::SeeThrough,
                &self.feature_pipelines.see_through,
                ctx.plan.batch.counts.world_quads
                    + ctx.plan.vertices.additive_quads
                    + ctx.plan.vertices.hand_quads,
                ctx.plan.vertices.see_through_quads,
                ctx.plan.batch.counts.posed,
            );
        }
        // Native mods' primitives: after the entities and the rest of the world, into its
        // targets (its resolution, reversed depth and TAA), before the hand
        // (RenderLevelStageEvent.AfterLevel), with any stage not drawn yet.
        if ctx.plan.targets.pass_primitives {
            pass.stage(timing.as_mut(), "mod primitives");
            self.world_primitives.draw_through(
                pass,
                &mut primitive_stage,
                world_primitives::STAGES - 1,
            );
        }
        if ctx.world.hand_in_world {
            pass.stage(timing.as_mut(), "hand");
            pass.set_pipeline(&self.depth_reset);
            pass.set_bind_group(0, &self.group, &[]);
            pass.draw(0..3, 0..1);
            self.draw_hand(
                pass,
                ctx.plan.vertices.hand_quads,
                ctx.plan.batch.counts.world_quads + ctx.plan.vertices.additive_quads,
            );
        }
    }
}
