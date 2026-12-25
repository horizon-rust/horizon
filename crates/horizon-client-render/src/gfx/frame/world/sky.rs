//! The initial clear and sky, and the reversed-Z sky deferred until after solid terrain.

use super::*;

impl Renderer {
    pub(super) fn begin_world_pass<'e>(
        &self,
        encoder: &'e mut wgpu::CommandEncoder,
        ctx: &Passes<'_>,
        timing: &mut Option<pack_timing::PassTiming>,
    ) -> (pack_timing::CountedPass<'e>, usize) {
        let attachments = [Some(wgpu::RenderPassColorAttachment {
            view: ctx.world_view,
            resolve_target: None,
            depth_slice: None,
            ops: wgpu::Operations {
                load: if ctx.world.native_sky_pass {
                    wgpu::LoadOp::Load
                } else {
                    wgpu::LoadOp::Clear(ctx.world.clear)
                },
                store: wgpu::StoreOp::Store,
            },
        })];
        let first_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Horizon world"),
            timestamp_writes: timing.as_mut().and_then(|t| t.writes("World")),
            color_attachments: &attachments,
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: ctx.world_depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    // The visibility buffer's passes, and those after an occlusion test,
                    // draw on after it.
                    store: if ctx.cull.is_some()
                        || ctx.world.gpu_occluding
                        || ctx.plan.terrain.mesh_occluding
                        || ctx.keep_depth
                        || ctx.vis_frame
                    {
                        wgpu::StoreOp::Store
                    } else {
                        wgpu::StoreOp::Discard
                    },
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        let mut pass = pack_timing::counted(
            timing.as_mut(),
            first_pass,
            ctx.world_pixels,
            "before translucent",
        );
        pass.set_bind_group(0, &self.group, &[]);
        ctx.bind(&mut pass);
        if !ctx.plan.sky.defer_sky
            && (ctx.frame.title
                || (ctx.plan.projection.sky_visible && (ctx.frame.skybox || ctx.frame.end_sky)))
        {
            pass.stage(timing.as_mut(), "sky");
            let native_sky = !ctx.frame.title
                && ctx.frame.skybox
                && !ctx.plan.scene.pack_draws_sky
                && !ctx.world.native_sky_pass
                && (self.external.as_ref()).is_some_and(|n| n.draw_sky(&mut pass));
            if native_sky {
                // The sky binds the frame's own group; a material stage that traces draws
                // with the scene's.
                ctx.bind(&mut pass);
            }
            if !ctx.frame.title
                && ctx.frame.skybox
                && !ctx.plan.scene.pack_draws_sky
                && !ctx.world.native_sky_pass
                && !native_sky
            {
                self.draw_visible_sky_disc(
                    &mut pass,
                    ctx.frame,
                    ctx.plan.scene.pack_sky_visibility,
                );
                // OptiFine custom sky layers, over the disc and sunrise and under the
                // sun, moon and stars.
                if self.sky.custom.is_drawing() {
                    self.sky.custom.draw(&mut pass);
                    pass.set_bind_group(0, &self.group, &[]);
                }
                if ctx.mod_celestial_vertices > 0
                    && let Some(layer) = &self.sky.mod_celestial
                {
                    layer.draw(&mut pass, &self.entity_group, ctx.mod_celestial_vertices);
                    pass.set_bind_group(0, &self.group, &[]);
                }
            }
            if ctx.frame.title {
                self.sky.panorama.draw(&mut pass);
                pass.set_bind_group(0, &self.group, &[]);
            } else if ctx.plan.sky.celestial_vertices > 0 || ctx.frame.end_sky {
                pass.set_pipeline(&self.sky.celestial.added);
                pass.set_bind_group(0, &self.entity_group, &[]);
                pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
                if ctx.frame.end_sky {
                    self.sky.end_sky.draw(&mut pass);
                    // The End's custom sky layers go over its sky box.
                    if self.sky.custom.is_drawing()
                        && !ctx.plan.scene.pack_draws_sky
                        && self.executor.is_none()
                    {
                        self.sky.custom.draw(&mut pass);
                        pass.set_pipeline(&self.sky.celestial.added);
                        pass.set_bind_group(0, &self.entity_group, &[]);
                    }
                }
                if ctx.plan.sky.celestial_vertices > 0 && !ctx.world.pack_draws_celestial {
                    // The Overworld's bodies are the sun's quad and the moon's
                    // (`Game::celestial_geometry`): a pack sky drawing its own skips
                    // one, and a pack's `sun`/`moon` switch skips it too.
                    let own = |hides: fn(&external::Capabilities) -> bool| {
                        !ctx.frame.end_sky && self.executor.as_ref().is_some_and(hides)
                    };
                    // A resource pack's core/sky isn't vanilla's sky times the sky's
                    // lift, which the sun's disc pass assumes: today's add there.
                    let lifted = ctx.plan.projection.hdr_gain
                        && self.hdr.as_ref().is_some_and(|h| h.lighting)
                        && !self.sky.core.as_ref().is_some_and(|c| c.draws_disc());
                    let quads = &ctx.frame.celestial[..ctx.plan.sky.celestial_vertices];
                    let bodies = pack_visibility::visible_bodies(
                        quads,
                        ctx.frame.end_sky,
                        (own(|c| c.hides_sun), own(|c| c.hides_moon)),
                        ctx.plan.scene.pack_sky_visibility,
                        ctx.frame,
                    );
                    pass.set_vertex_buffer(0, self.sky.celestial_buffer.slice(..));
                    self.sky.celestial.draw_bodies(&mut pass, lifted, bodies);
                }
                pass.set_bind_group(0, &self.group, &[]);
            }
            if let Some((rotation, brightness)) = ctx.plan.scene.visible_stars {
                let core = self.sky.core.as_ref().filter(|c| c.draws_stars());
                if self.sky.stars.draw_stage(
                    &self.device,
                    &mut pass,
                    core,
                    || {
                        if core.is_some() {
                            rotation
                        } else {
                            native_pack::sky_turn(ctx.plan.sky.pack_tilt, ctx.frame.end_sky)
                                * rotation
                        }
                    },
                    ctx.frame.sky.star_angle,
                    brightness,
                ) {
                    pass.set_bind_group(0, &self.group, &[]);
                }
            }
            if !ctx.frame.title && ctx.frame.dark_disc && !ctx.plan.scene.pack_draws_sky {
                self.draw_visible_void(&mut pass, ctx.plan.scene.pack_sky_visibility);
            }
        }
        // The next stage of the mods' primitives to draw (`RenderLevelStage`): a stage this
        // route does not draw its part of the world at goes with the next one it reaches.
        let mut primitive_stage = 0;
        // RenderLevelStageEvent.AfterSky: behind every terrain, once this pass drew the sky.
        if ctx.plan.targets.pass_primitives
            && !ctx.plan.scene.pack_draws_sky
            && !ctx.world.pack_draws_terrain
        {
            self.world_primitives
                .draw_through(&mut pass, &mut primitive_stage, 0);
            pass.set_bind_group(0, &self.group, &[]);
            ctx.bind(&mut pass);
            pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        }
        (pass, primitive_stage)
    }

    pub(super) fn draw_deferred_sky(
        &self,
        ctx: &Passes<'_>,
        pass: &mut pack_timing::CountedPass<'_>,
        timing: &mut Option<pack_timing::PassTiming>,
    ) {
        if ctx.plan.sky.defer_sky {
            pass.stage(timing.as_mut(), "sky");
            pass.set_bind_group(0, &self.group, &[]);
            if ctx.frame.skybox {
                pass.set_pipeline(&self.sky.base_after_solid);
                pass.draw(0..3, 0..1);
                if ctx.frame.sky.sunrise_color[3] > 0.001
                    && !ctx.frame.celestial_visibility.hide_sunrise
                {
                    pass.set_pipeline(&self.sky.sunrise_after_solid);
                    pass.set_vertex_buffer(0, self.sky.sunrise_buffer.slice(..));
                    pass.draw(0..sunrise_fan::VERTICES as u32, 0..1);
                }
            }
            if ctx.plan.sky.celestial_vertices > 0 || ctx.frame.end_sky {
                pass.set_pipeline(&self.sky.celestial_after_solid.added);
                pass.set_bind_group(0, &self.sky.celestial_after_solid_group, &[]);
                pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
                if ctx.frame.end_sky {
                    self.sky.end_sky.draw(pass);
                }
                if ctx.plan.sky.celestial_vertices > 0 {
                    let lifted = ctx.plan.projection.hdr_gain
                        && self.hdr.as_ref().is_some_and(|h| h.lighting);
                    let quads = &ctx.frame.celestial[..ctx.plan.sky.celestial_vertices];
                    let bodies = celestial::bodies(
                        quads,
                        !ctx.frame.end_sky && ctx.frame.celestial_visibility.hide_sun,
                        !ctx.frame.end_sky && ctx.frame.celestial_visibility.hide_moon,
                    );
                    pass.set_vertex_buffer(0, self.sky.celestial_buffer.slice(..));
                    self.sky
                        .celestial_after_solid
                        .draw_bodies(pass, lifted, bodies);
                }
                pass.set_bind_group(0, &self.group, &[]);
            }
            // The deferred route never runs with a pack's core stars (`should_defer_sky`).
            if let Some((rotation, brightness)) = ctx.frame.stars
                && self.sky.stars.draw_stage(
                    &self.device,
                    pass,
                    None,
                    || native_pack::sky_turn(ctx.plan.sky.pack_tilt, ctx.frame.end_sky) * rotation,
                    ctx.frame.sky.star_angle,
                    brightness,
                )
            {
                pass.set_bind_group(0, &self.group, &[]);
            }
            if ctx.frame.dark_disc {
                pass.set_pipeline(&self.sky.dark_disc_after_solid);
                pass.draw(0..3, 0..1);
            }
        }
    }
}
