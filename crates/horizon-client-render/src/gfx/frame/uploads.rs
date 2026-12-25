//! Finish sky, index, screen and dynamic uploads before opening the first render pass.

use super::*;

impl Renderer {
    pub(super) fn upload_sky(
        &mut self,
        frame: &Frame,
        encoder: &mut wgpu::CommandEncoder,
        projection: &Projection,
        walk: &Visibility,
        scene: &SceneInputs,
    ) -> SkyDraws {
        self.sky.custom.prepare(
            &mut self.uploads,
            encoder,
            projection.jittered,
            &self.sky.custom_draws,
            &projection.globals,
        );
        let celestial_vertices = frame.celestial.len().min(2048 * 4);
        // In vanilla frames (no shader pack, custom sky, core/sky, visbuffer,
        // world primitives, MSAA, or GL depth remapping), draw the sky after solid
        // terrain at reversed-Z `z = 0.0` with `CompareFunction::Equal` so
        // early-Z skips shading every sky pixel occluded by opaque terrain.
        // `!pack_post` already gates `pack_draws_sky`, `pack_draws_celestial`, and
        // non-default `pack_sky_visibility`; loosening `!pack_post` here must also
        // check all three so the sky and celestial bodies are never drawn twice or
        // when hidden by `shaders.properties`.
        let defer_sky = should_defer_sky(SkyDeferral {
            title: frame.title,
            msaa_on: walk.msaa_on,
            sky_visible: projection.sky_visible,
            skybox: frame.skybox,
            end_sky: frame.end_sky,
            custom_sky_drawing: self.sky.custom.is_drawing(),
            mod_celestial: self.sky.mod_celestial.is_some() && frame.skybox && !frame.end_sky,
            pack_post: projection.pack_post,
            external_pack: self.external.is_some(),
            executor_active: self.executor.is_some(),
            visbuf_active: self.visbuf.is_some(),
            world_primitives: scene.world_primitives,
            gl_backend: self.info.backend == wgpu::Backend::Gl,
            has_stars: frame.stars.is_some(),
            core_sky_draws_disc: self.sky.core.as_ref().is_some_and(|c| c.draws_disc()),
            core_sky_draws_stars: self.sky.core.as_ref().is_some_and(|c| c.draws_stars()),
            core_sky_draws_sunrise: frame.sky.sunrise_color[3] > 0.001
                && !frame.celestial_visibility.hide_sunrise
                && self.sky.core.as_ref().is_some_and(|c| c.draws_sunrise()),
        });
        let pack_tilt = self
            .external
            .as_ref()
            .map_or(0.0, |p| p.sun_path_rotation());
        if let Some((rotation, brightness)) = frame.stars {
            self.sky.stars.prepare(
                &mut self.uploads,
                encoder,
                projection.jittered * native_pack::sky_turn(pack_tilt, frame.end_sky) * rotation,
                brightness,
                &projection.globals,
                defer_sky,
            );
        }
        if frame.end_sky && !frame.title {
            self.sky.end_sky.prepare(&self.device, frame.end_sky_sprite);
        }
        if celestial_vertices > 0 {
            let bytes = native_pack::celestial_bytes(
                pack_tilt,
                frame,
                celestial_vertices,
                &mut self.sky.celestial_scratch,
            );
            self.uploads
                .buffer(encoder, &self.sky.celestial_buffer, 0, bytes);
        }
        if defer_sky && (celestial_vertices > 0 || frame.end_sky) {
            let sky_celestial_globals = Globals {
                view_proj: zero_z_row(projection.jittered),
                ..projection.globals
            };
            self.uploads.buffer(
                encoder,
                &self.sky.celestial_after_solid_globals,
                0,
                bytemuck::bytes_of(&sky_celestial_globals),
            );
        }
        SkyDraws {
            celestial_vertices,
            defer_sky,
            pack_tilt,
        }
    }

    pub(super) fn prepare_quad_indices(
        &mut self,
        frame: &Frame,
        encoder: &mut wgpu::CommandEncoder,
        batch: &EntityBatch,
        vertices: &EntityVertices,
        clouds: &CloudDraws,
    ) -> RecordedResult<()> {
        let max_quads = (batch.counts.world_quads
            + vertices.additive_quads
            + vertices.hand_quads
            + vertices.see_through_quads
            + vertices.shadow_only_quads)
            .max(clouds.data.quads)
            .max(if frame.lightning.bolts.is_empty() {
                0
            } else {
                lightning::QUADS
            })
            .max(batch.weather_quads)
            .max(frame.glowing.len() as u32 / 4)
            .max(vertices.outlined / 4);
        if max_quads > self.index_quads {
            let quads = max_quads.next_power_of_two();
            let Some(indices) = Self::grown_quad_indices(&self.device, &self.queue, quads) else {
                return Err(RecordFailure::NoRoom);
            };
            self.index_quads = quads;
            self.indices = indices;
        }
        if let Some(b) = &frame.border {
            if b.rebuilt || std::mem::take(&mut self.border.stale) {
                self.uploads.buffer(
                    encoder,
                    &self.border.vertices,
                    0,
                    bytemuck::cast_slice(&b.vertices),
                );
            }
            let t = &b.transforms;
            let uniform = BorderUniform {
                color: t.color,
                offset: [
                    t.model_offset[0],
                    t.model_offset[1],
                    t.model_offset[2],
                    t.texture_offset,
                ],
                warp: WorldWarp::uniform(frame.world_warp),
            };
            self.uploads.buffer(
                encoder,
                &self.border.uniform,
                0,
                bytemuck::bytes_of(&uniform),
            );
        }
        Ok(())
    }

    pub(super) fn upload_overlays(
        &mut self,
        frame: &Frame,
        work: &mut Recording,
        projection: &Projection,
        scene: &SceneInputs,
        batch: &EntityBatch,
        draws: &DrawList,
    ) -> RecordedResult<()> {
        let encoder = &mut work.encoder;
        work.laps.lap("r_materials");
        // Every upload before the frame's first pass: a pass ends wgpu-core's
        // command buffer, so copies between passes would need one more.
        if !frame.screen.is_empty() {
            let vertices = &mut self.screen.vertices;
            vertices.clear();
            vertices.extend(frame.screen.iter().flat_map(|q| q.vertices));
            if vertices.len() as u64 > self.screen.capacity {
                let capacity = (vertices.len() as u64).next_power_of_two();
                let size =
                    capacity * std::mem::size_of::<crate::screen_effects::ScreenVertex>() as u64;
                let usage = wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST;
                let made =
                    frame_targets::buffer(&self.device, "Screen effect vertices", size, usage);
                let Some(buffer) = made else {
                    return Err(RecordFailure::NoRoom);
                };
                self.screen.capacity = capacity;
                self.screen.buffer = buffer;
            }
            self.uploads.buffer(
                encoder,
                &self.screen.buffer,
                0,
                bytemuck::cast_slice(vertices),
            );
            // The underwater overlay through the pack's `core/position_tex_color`, under
            // `render3dHud`'s projection.
            if let Some(water) = &self.core_water
                && let Some(quad) = frame.screen.iter().find(|q| q.water)
            {
                water.write(
                    &self.queue,
                    quad,
                    scene.pack.globals,
                    projection.hand_projection,
                    (projection.fog_color, scene.pack.fog),
                );
            }
        }
        self.hud.prepare(
            &self.device,
            &mut self.uploads,
            encoder,
            frame.hud,
            [self.config.width, self.config.height],
        );
        self.entity_dynamic.prepare(
            entity_batch::EntityDynamicContext {
                device: &self.device,
                entity_bindings: &self.entity_bindings,
                globals: &self.globals,
                hand_globals: &self.hand_globals,
                lightmap_view: &self.lightmap_view,
                lightmap_sampler: &self.lightmap_sampler,
                hud: frame.hud,
            },
            &mut self.uploads,
            encoder,
            &self.entity_batch.combined,
            [
                (batch.counts.world_quads
                    - batch.counts.dynamic_opaque_quads
                    - batch.counts.dynamic_translucent_quads
                    - batch.counts.posed / 4) as usize,
                batch.counts.dynamic_opaque_quads as usize,
                batch.counts.dynamic_translucent_quads as usize,
            ],
            frame.hand,
        );
        if draws.solid.culling
            && let Some(cull) = &mut self.cull
        {
            cull.upload(
                &self.device,
                &mut self.uploads,
                encoder,
                &self.draws[draws.solid.phase1_draws as usize..draws.solid.solid_draws as usize],
                &self.instances,
                &self.globals,
            );
        }
        Ok(())
    }
}
