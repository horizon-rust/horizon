//! Resolve the world, generate the optional in-between frame and hand off to overlays.

use super::*;

impl Renderer {
    fn record_scene_hand(&self, encoder: &mut wgpu::CommandEncoder, plan: &WorldPlan) -> bool {
        // `[entity] hand = "scene"`: draw the first-person hand into the world target with its
        // own projection and dedicated depth (leaving `scene_depth` intact), and mark its pixels
        // in `hand_mask`. Clear the mask on frames without a scene hand.
        let mut scene_hand_drawn = false;
        if let Some((color, _)) = &plan.targets.scaled
            && plan.targets.native_post
            && let Some(layers) = self.external.as_deref().and_then(|n| n.entity_layers())
            && let Some(hand) = layers.hand_scene
        {
            let size = color.texture().size();
            let fits = hand.mask.texture().size() == size && hand.depth.texture().size() == size;
            if plan.batch.scene_hand && fits {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("First-person hand (scene)"),
                    color_attachments: &[
                        Some(wgpu::RenderPassColorAttachment {
                            view: color,
                            resolve_target: None,
                            depth_slice: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Load,
                                store: wgpu::StoreOp::Store,
                            },
                        }),
                        Some(wgpu::RenderPassColorAttachment {
                            view: hand.mask,
                            resolve_target: None,
                            depth_slice: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                                store: wgpu::StoreOp::Store,
                            },
                        }),
                    ],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: hand.depth,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(0.0),
                            store: wgpu::StoreOp::Discard,
                        }),
                        stencil_ops: None,
                    }),
                    ..Default::default()
                });
                pass.set_pipeline(hand.pipeline);
                pass.set_bind_group(horizon_shader_api::stages::GROUP, layers.frame, &[]);
                if layers.materials
                    && let Some(quads) = self.entity_quads.group()
                {
                    pass.set_bind_group(native_entity::QUADS_GROUP, quads, &[]);
                }
                pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.set_vertex_buffer(0, self.entity_buffer.slice(..));
                self.draw_hand_runs(
                    &mut pass,
                    plan.vertices.hand_quads,
                    ((plan.batch.counts.world_quads + plan.vertices.additive_quads) * 4) as i32,
                );
                scene_hand_drawn = true;
            } else {
                encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("First-person hand mask clear"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: hand.mask,
                        resolve_target: None,
                        depth_slice: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
            }
        }
        scene_hand_drawn
    }

    fn record_motion(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        frame: &Frame,
        plan: &WorldPlan,
    ) -> Option<wgpu::TextureView> {
        // The `[motion]` pack's guide, at the world's size, before its post passes read it,
        // and the upscaler's per-pixel motion from it.
        let upscale_motion = self.world_post.upscaler_wants_motion();
        let motion_view = match (&plan.targets.scaled, &mut self.motion_guide) {
            (Some((_, depth)), Some(guide)) if plan.targets.native_post || upscale_motion => Some(
                guide.draw(
                    &self.device,
                    &self.queue,
                    encoder,
                    &motion_guide::GuideFrame {
                        depth,
                        size: self.world_post.size().unwrap_or([1, 1]),
                        jittered: plan.projection.jittered,
                        view_proj: plan.projection.view_proj,
                        camera: frame.camera,
                        sky_view_proj: plan
                            .projection
                            .views
                            .primary()
                            .view_proj(plan.projection.pose),
                    },
                ),
            ),
            _ => None,
        };
        if upscale_motion && let Some(guide) = &motion_view {
            (self.world_post).resolve_motion(&self.device, &self.queue, encoder, guide);
        }
        motion_view
    }

    pub(super) fn compose_world(
        &mut self,
        frame: &Frame,
        work: &mut Recording,
        plan: &WorldPlan,
        world: &WorldOutput,
    ) -> RecordedResult<Composition> {
        let scene_hand_drawn = self.record_scene_hand(&mut work.encoder, plan);
        let motion_view = self.record_motion(&mut work.encoder, frame, plan);
        let mut fg_made = false;
        let encoder = &mut work.encoder;
        if let Some((color, depth)) = &plan.targets.scaled
            && plan.projection.pack_post
            && let Some((dimension, Some(post))) = self.pack_post.take()
        {
            self.record_pack(frame, work, plan, world, color, depth, dimension, post)?;
        } else if let Some((color, depth)) = &plan.targets.scaled
            && plan.targets.native_post
            && work.fg_frames.is_none() // frame generation's branch runs the chain itself
            && self.external.is_some()
        {
            self.run_native_post(
                encoder,
                (color, depth),
                [work.target_texture.width(), work.target_texture.height()],
                frame.camera,
                motion_view.as_ref(),
            );
            // The engine's resolve of the pack's world goes here, between its chain and its
            // output (#16126), where no chain draws the picture: the player's TAA, whose
            // history the output reads straight, or FXAA onto a target of the world's size.
            // Where TAA upscales (`Capabilities::engine_upscale`), it sharpens the history
            // at the history's size, in the frame's encoding, before the decode and the
            // `[tonemap]`; elsewhere its upscaling is held (`hold_upscale`).
            let engine_resolve = self.executor.is_some_and(|c| c.engine_resolve);
            let taa_resolved = engine_resolve
                .then(|| {
                    (self.world_post).resolve_taa_staged(
                        &self.device,
                        &self.queue,
                        &mut self.uploads,
                        encoder,
                        self.pass_times.own.as_mut(),
                    )
                })
                .flatten();
            let resolved = taa_resolved.or_else(|| {
                let fxaa = (engine_resolve && self.world_post.antialias)
                    .then(|| self.world_post.resolved(&self.device))
                    .flatten()?;
                self.world_post.finish(
                    &self.device,
                    &self.queue,
                    &mut self.uploads,
                    encoder,
                    &fxaa,
                    self.pass_times.own.as_mut(),
                );
                Some(fxaa)
            });
            let native = self.external.as_mut().expect("checked above");
            native.run_output(external::WorldOutput {
                device: &self.device,
                encoder,
                screen: &world.view_target,
                resolved: resolved.as_ref(),
            });
        } else if let (Some((_, generated)), Some((color, depth))) =
            (&work.fg_frames, &plan.targets.scaled)
        {
            // Frame generation owns this frame; the branch above (the ordinary native
            // one) is skipped for it. A native pack's post chain runs here as without
            // frame generation, and its output is composed by draw_generated: onto the
            // readback stand-in at the frame's format, finished onto the real frame.
            if plan.targets.native_post {
                self.run_native_post(
                    encoder,
                    (color, depth),
                    [work.target_texture.width(), work.target_texture.height()],
                    frame.camera,
                    motion_view.as_ref(),
                );
            }
            let camera = frame_gen::Camera {
                jittered: plan.projection.jittered,
                view_proj: plan.projection.view_proj,
                depth: depth.clone(),
                render_size: self.world_post.size().unwrap_or(work.size),
                jitter: self.world_post.jitter_pixels(),
                reproject: self.frame_gen.camera_motion(
                    plan.projection.view_proj,
                    frame.camera,
                    frame.world_warp,
                ),
                near: NEAR_PLANE,
                far: frame.depth_far,
                fov_y: frame.fov_degrees.to_radians(),
                world_warp: WorldWarp::uniform(frame.world_warp),
            };
            let overlay = Overlay {
                hand_quads: plan.vertices.hand_quads * u32::from(!plan.projection.pack_draws_hand),
                stage_hand: false,
                first_hand_vertex: plan.vertices.made_hand_vertex,
                crosshair: plan.scene.crosshair,
                first_crosshair: plan.scene.debug_depth + plan.scene.debug_top,
                world_depth: false,
                msaa_depth: false,
                real: false,
                hand_drawn: !plan.projection.pack_draws_hand,
                hand_view_proj: plan.projection.hand_view_proj,
            };
            let onto = (&world.view_target, &work.target_texture, generated);
            fg_made = self.draw_generated(encoder, frame, &camera, &overlay, onto);
        } else if plan.targets.scaled.is_some() {
            self.world_post.finish(
                &self.device,
                &self.queue,
                &mut self.uploads,
                encoder,
                &world.view_target,
                self.pass_times.own.as_mut(),
            );
        }
        self.finish_world_views(frame, work, plan, world);
        let overlay = Overlay {
            hand_quads: plan.vertices.hand_quads
                * u32::from(
                    !plan.projection.pack_draws_hand && !world.hand_in_world && !scene_hand_drawn,
                ),
            stage_hand: plan.batch.stage_hand && !world.hand_in_world && !scene_hand_drawn,
            first_hand_vertex: match fg_made && frame_gen::generated_only() && self.hdr.is_some() {
                true => plan.vertices.made_hand_vertex,
                false => {
                    ((plan.batch.counts.world_quads + plan.vertices.additive_quads) * 4) as i32
                }
            },
            crosshair: plan.scene.crosshair,
            first_crosshair: plan.scene.debug_depth + plan.scene.debug_top,
            world_depth: plan.targets.scaled.is_none(),
            msaa_depth: !work.fg_frames.is_some() && self.msaa_samples() > 1,
            real: true,
            hand_drawn: !plan.projection.pack_draws_hand,
            hand_view_proj: plan.projection.hand_view_proj,
        };
        Ok(Composition { overlay, fg_made })
    }

    fn finish_world_views(
        &mut self,
        frame: &Frame,
        work: &mut Recording,
        plan: &WorldPlan,
        world: &WorldOutput,
    ) {
        let encoder = &mut work.encoder;
        if !frame.title {
            self.draw_world_views(
                encoder,
                frame,
                plan.projection.globals,
                plan.terrain.flat_frame,
                plan.batch.counts.entity_quads,
            );
            if native_render::world_drawn_hooked() {
                let (depth, depth_size) = match &plan.targets.scaled {
                    Some((_, depth)) => (depth, self.world_post.size().unwrap_or(work.size)),
                    None => (self.depth.as_ref().expect(WINDOW_DEPTH), work.size),
                };
                let look = pack_uniforms::world_look(
                    frame,
                    (self.pack_post.as_ref())
                        .and_then(|p| p.1.as_ref())
                        .map(|p| (p.sun_path_rotation(), frame.sky.moon_angle))
                        .or_else(|| {
                            (self.external.as_ref())
                                .map(|p| (p.sun_path_rotation(), p.moon_angle(frame)))
                        }),
                );
                native_render::world_drawn(&mut native_render::WorldDrawn {
                    device: &self.device,
                    queue: &self.queue,
                    encoder,
                    color: &work.target_texture,
                    color_view: &world.view_target,
                    color_format: self.output.frame.overlay_format,
                    size: work.size,
                    depth,
                    depth_size,
                    view_proj: plan.projection.view_proj,
                    jittered: plan.projection.jittered,
                    camera: frame.camera,
                    entities: frame.entities,
                    spans: frame.entity_spans,
                    motion: frame.entity_motion,
                    atlas: self.hud.atlas_texture.as_ref(),
                    quad_indices: &self.indices,
                    block_sprites: native_render::BlockSpriteArrays {
                        views: &self.sprite_views,
                        split: self.sprite_split,
                        size: self.sprite_textures[0].width(),
                        nearest: &self.sprite_nearest,
                        filtered: &self.sprite_sampler,
                    },
                    look,
                    shader_pack_active: self.shader_pack_kind().is_some(),
                });
            }
        }
    }
}
