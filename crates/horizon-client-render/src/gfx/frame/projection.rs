//! Resolve the camera, temporal jitter, tone mapping and first-person uniforms together.

use super::*;

impl Renderer {
    pub(super) fn project_frame(
        &mut self,
        frame: &Frame,
        work: &mut Recording,
        output: &output::EffectiveOutput,
    ) -> Projection {
        let encoder = &mut work.encoder;
        let laps = &mut work.laps;
        self.update_lightmap(
            encoder,
            &frame.sky,
            frame.darkness.1,
            (self.gamma - frame.darkness.0).max(0.0),
            frame.night_vision,
            frame.block_flicker,
            frame.boss_darken,
        );
        let views = self.views(frame);
        let pose = frame.bob * frame.spin;
        let view_proj = views.primary().view_proj(pose);
        laps.lap("r_acquire");
        // TAA runs where the world post pass does, and where it resolves a native pack's world.
        let taa = taa_allowed(
            frame.title,
            self.pack_post.as_ref().is_some_and(|p| p.1.is_some()),
            self.executor,
        );
        let hdr_lighting = self.shader_pack_kind().is_none();
        if let Some(hdr) = &mut self.hdr {
            hdr.lighting = hdr_lighting && hdr.look;
        }
        let hdr_gain = no_pack_hdr_gain(
            self.hdr.as_ref().is_some_and(|h| h.layered()),
            self.shader_pack_kind().is_some(),
            !frame.title,
        );
        let hdr_settings = self
            .hdr
            .as_ref()
            .map_or([0.0; 4], |h| h.draw_params(!frame.title));
        self.world_post.baked_light(taa_light_key(
            !frame.title && self.executor.is_some(),
            output.display(),
            hdr_gain,
            hdr_settings,
        ));
        // A pack that resolves its own world may still ask for TAA's offset (`[frame] jitter`).
        let pack_jitter = !frame.title && self.executor.is_some_and(|c| c.jitter);
        let jitter = self.world_post.jitter(
            [self.config.width, self.config.height],
            taa,
            pack_jitter,
            view_proj,
            frame.camera,
            frame.world_warp,
        );
        let jittered = jitter * view_proj;
        if frame.title {
            self.sky.panorama.prepare(
                &self.device,
                &self.queue,
                self.config.width,
                self.config.height,
                frame.yaw,
                frame.pitch,
            );
        } else {
            self.sky.panorama.release();
        }
        let view = views.primary().view;
        // The hand's bob and view (`hand_globals`).
        let hand_view = frame.bob * view;
        let sun_angle = frame.sky.sun_angle.to_radians();
        // Celestial bodies rotate around the X axis; angle 0 = noon.
        let sun = Vec3::new(0.0, sun_angle.cos(), -sun_angle.sin());
        let (fog_color, fog) = fog_uniform(frame);
        let sky_visible = sky_open(frame);
        let globals = Globals {
            view_proj: jittered.to_cols_array_2d(),
            fog_color,
            fog,
            sky_color: [
                frame.sky.sky_color[0],
                frame.sky.sky_color[1],
                frame.sky.sky_color[2],
                1.0,
            ],
            misc: [
                1.0 - frame.sky.sky_light_factor,
                frame.game_time,
                views.primary().aspect,
                views.primary().tan_half_fov,
            ],
            // The sky turns with the view bob and the nausea spin, as the world,
            // the sun and the clouds do. `GameRenderer.renderLevel` puts both into
            // the projection the sky is drawn with; without them the sky stands
            // still while everything else sways.
            inverse_view: views
                .primary()
                .posed_view(pose)
                .inverse()
                .to_cols_array_2d(),
            sunrise: frame.sky.sunrise_color,
            sun: [sun.x, sun.y, sun.z, frame.sky.star_brightness],
            fog_ends: [
                frame.fog.map_or(frame.distance.min(512.0), |f| f.sky_end),
                frame.fog.map_or(2048.0, |f| f.cloud_end),
                if frame.dark_disc { 1.0 } else { 0.0 },
                frame.glint_alpha,
            ],
            end_portal_sprites: frame.end_portal_sprites,
            crumbling_sprite: frame.crumbling_sprite,
            time: [
                frame.shader_game_time,
                f32::from(frame.nether_lighting),
                frame.dynamic_lights.len().min(crate::dynamic_light::MAX) as f32,
                frame.glint_ticks,
            ],
            outline_params: outline_params(self.config.width, self.config.height),
            dynamic_lights: {
                let mut lights = [[0.0; 4]; crate::dynamic_light::MAX];
                for (to, from) in lights.iter_mut().zip(frame.dynamic_lights) {
                    *to = *from;
                }
                lights
            },
            colored_lights: {
                let mut lights = [[[0.0; 4]; 2]; crate::dynamic_light::MAX];
                for (to, from) in lights.iter_mut().zip(frame.colored_lights) {
                    *to = *from;
                }
                lights
            },
            colored_count: [
                frame.colored_lights.len().min(crate::dynamic_light::MAX) as u32,
                // PvP & HUD's hit colour: entity.wgsl's hurt texel, 0 for vanilla's.
                frame.look.hurt_texel,
                // PvP & HUD's glint colour: entity.wgsl's `tinted_glint`, 0 for vanilla's.
                frame.look.glint,
                0,
            ],
            emissive_layers: {
                let mut layers = [[0; 4]; crate::native_emissive::MAX];
                for (to, from) in layers.iter_mut().zip(frame.emissive_layers) {
                    *to = *from;
                }
                layers
            },
            emissive_count: [
                frame.emissive_layers.len().min(crate::native_emissive::MAX) as u32,
                0,
                0,
                0,
            ],
            sunrise_fan: if frame.sky.sunrise_color[3] > 0.001
                && !frame.celestial_visibility.hide_sunrise
                && !frame.title
                && frame.skybox
                && sky_visible
            {
                sunrise_fan::normals(frame.sky.sunrise_color[3], sun)
            } else {
                [[0.0; 4]; 2 * sunrise_fan::TRIANGLES]
            },
            filtering: filtering_uniform(
                self.texture_filtering,
                self.sprite_textures[0].width(),
                self.mipmaps,
            ),
            hdr_light: [
                // Not HDR's: the anisotropy terrain.wgsl filters distant tiles with.
                f32::from(self.max_anisotropy),
                0.0,
                // HDR output is on.
                if self.hdr.is_some() { 1.0 } else { 0.0 },
                f32::from(u8::from(hdr_gain)),
            ],
            hdr_settings,
            view_origin: [0.0; 4],
            world_view: [0.0; 4],
            world_warp: WorldWarp::uniform(frame.world_warp),
        };
        self.uploads
            .buffer(encoder, &self.globals, 0, bytemuck::bytes_of(&globals));
        let pack_post = !frame.title && self.pack_post.as_ref().is_some_and(|p| p.1.is_some());
        let pack_draws_hand = pack_post
            && self
                .pack_post
                .as_ref()
                .and_then(|p| p.1.as_ref())
                .is_some_and(|p| p.has_hand());
        // The sunrise fan as sixteen triangles. Its clip positions use the sky's
        // own view (no TAA jitter; the bob and the spin, as `fs_sky`'s `view_ray`),
        // and its apex weight interpolates the barycentric the shader used to
        // compute for every sky pixel.
        if frame.sky.sunrise_color[3] > 0.001
            && !frame.celestial_visibility.hide_sunrise
            && !frame.title
            && frame.skybox
            && sky_visible
        {
            let sky_view_proj = views.primary().view_proj(pose);
            let mut mesh = [[0.0f32; 5]; sunrise_fan::VERTICES];
            for (to, from) in mesh
                .iter_mut()
                .zip(sunrise_fan::mesh(frame.sky.sunrise_color[3], sun))
            {
                let clip = sky_view_proj * glam::Vec4::new(from[0], from[1], from[2], 1.0);
                *to = [clip.x, clip.y, clip.z, clip.w, from[3]];
            }
            self.uploads.buffer(
                encoder,
                &self.sky.sunrise_buffer,
                0,
                bytemuck::cast_slice(&mesh),
            );
        }
        laps.lap("r_targets");
        // GameRenderer.render3dHud: the hand's projection at hudFov, with the
        // bob in its pose rather than the projection (same product).
        let hand_projection = Mat4::from_cols_array(&crate::camera::hand_projection(
            frame.hand_fov_degrees,
            self.config.width as f32,
            self.config.height.max(1) as f32,
            frame.depth_far,
        ));
        let hand_view_proj = hand_projection * frame.bob * view;
        if frame.hand.len() >= 4 && !pack_draws_hand {
            let hand_globals = Globals {
                view_proj: hand_view_proj.to_cols_array_2d(),
                // The hand is drawn in the camera's space, not the world's: never bent.
                world_warp: WorldWarp::uniform(None),
                ..globals
            };
            self.uploads.buffer(
                encoder,
                &self.hand_globals,
                0,
                bytemuck::bytes_of(&hand_globals),
            );
        }
        // GameRenderer.render3dHud: DebugCrosshairRenderer draws with the
        // hand's projection but no bob, and FogMode.NONE (no fog colour).
        if !frame.debug_crosshair.is_empty() {
            let crosshair_globals = Globals {
                view_proj: (hand_projection * view).to_cols_array_2d(),
                fog_color: [0.0; 4],
                world_warp: WorldWarp::uniform(None),
                ..globals
            };
            self.uploads.buffer(
                encoder,
                &self.lines.crosshair_globals,
                0,
                bytemuck::bytes_of(&crosshair_globals),
            );
        }
        Projection {
            views,
            pose,
            view_proj,
            taa,
            hdr_gain,
            jitter,
            jittered,
            hand_view,
            fog_color,
            fog,
            sky_visible,
            globals,
            pack_post,
            pack_draws_hand,
            hand_projection,
            hand_view_proj,
        }
    }
}
