//! Landing, reserving room, taking a surface image and recording GUI-only frames.

use super::*;

impl Renderer {
    fn prepare_acquisition(
        &mut self,
        frame: &Frame,
        screenshot: bool,
    ) -> std::result::Result<std::time::Duration, NotDrawn> {
        let landing = Instant::now();
        self.land_frame();
        // Waiting for the previous frame (offscreen: at most two on the GPU), not work.
        let landed = landing.elapsed();
        self.queue.take_waited();
        // The last frame, landed now, given up on the submit thread or not (#13624).
        if self.queue.copies_lost() {
            panic!(
                "Horizon renderer: video memory is full: the section copies could not be                  submitted, and their terrain cannot be drawn again (#13624)"
            );
        }
        let lost_there = self.queue.take_lost();
        if std::mem::take(&mut self.handed_off) && !lost_there {
            self.given_up = 0;
        }
        if lost_there {
            self.upload_handed_patches();
            self.frame_lost = true;
            self.frame_given_up();
        }
        if std::mem::take(&mut self.frame_lost) {
            self.upload_again();
        }
        if let Some(rt) = &mut self.ray_scene {
            rt.begin_frame();
        }
        self.prepare_frame_layout(frame);
        if self.suspended {
            return Err(NotDrawn::Suspended);
        }
        // A window frame without the room for a target it draws into is skipped before it takes
        // a swapchain image, and tried again on the next (#13624). A scaled screenshot's frame
        // is under its own scopes (`checks`), which take it again at half the size.
        frame_targets::begin_frame();
        if !self
            .hud
            .reserve_vertices(&self.device, frame.hud.vertices.len())
        {
            if screenshot {
                self.screenshot_halvings += 1;
                return Err(NotDrawn::ScreenshotNoMemory);
            }
            self.frame_given_up();
            return Err(NotDrawn::NoRoom);
        }
        if !screenshot {
            if self.depth.is_none() && !self.remake_depth() {
                // The over-pack depth is window-sized too: let go of it before trying again.
                if let Some(primitives) = &mut self.pack_primitives {
                    primitives.release();
                }
                self.frame_given_up();
                return Err(NotDrawn::NoRoom);
            }
            let size = [self.config.width, self.config.height];
            if let Some(hdr) = &mut self.hdr
                && !hdr.ready(&self.device, size)
            {
                self.frame_given_up();
                return Err(NotDrawn::NoRoom);
            }
            // Without HDR, the texture a float frame or a screenshot of a swapchain that can't
            // be copied from is drawn into, for the image the swapchain was configured to give.
            let image = match &self.offscreen {
                _ if self.surface.is_some() => Some(readback::Image {
                    size: wgpu::Extent3d {
                        width: self.config.width,
                        height: self.config.height,
                        depth_or_array_layers: 1,
                    },
                    format: self.config.format,
                    usage: self.config.usage,
                }),
                Some(offscreen) => Some(readback::Image {
                    size: offscreen.size(),
                    format: offscreen.format(),
                    usage: offscreen.usage(),
                }),
                None => None,
            };
            let (format, screenshot) = (self.output.frame.format, self.screenshot.is_some());
            if self.hdr.is_none()
                && let Some(image) = image
                && !self.readback.ready(&self.device, image, format, screenshot)
            {
                self.frame_given_up();
                return Err(NotDrawn::NoRoom);
            }
        }
        Ok(landed)
    }

    pub(super) fn acquire_frame(
        &mut self,
        frame: &Frame,
        screenshot: bool,
    ) -> Result<ControlFlow<NotDrawn, Recording>> {
        // Its steps as spans (HORIZON_SPIKES): each lap names the step that just ended.
        let mut laps = crate::spans::laps();
        let landed = match self.prepare_acquisition(frame, screenshot) {
            Ok(landed) => landed,
            Err(reason) => return Ok(ControlFlow::Break(reason)),
        };
        let started = Instant::now();
        if self.first_frame == FirstFrame::Acquire {
            // Once: a minimized window acquires nothing for a while.
            startup_step(format_args!("acquiring the first frame"));
            self.first_frame = FirstFrame::Submit;
        }
        if self.surface_unconfigured
            && let Some(surface) = &self.surface
        {
            // Acquiring from it would panic: configure it again, or skip the
            // frame. A lost device never configures it.
            if self.device_lost.load(std::sync::atomic::Ordering::Relaxed) {
                return Err("the graphics device was lost".into());
            }
            self.frame_gen.stop_to_configure();
            if Self::configure(
                &self.device,
                surface,
                &self.surface_config(),
                self.hdr.as_ref(),
                window_on_wayland(&self.window),
                &self.device_lost,
            )
            .is_err()
            {
                return Ok(ControlFlow::Break(NotDrawn::Unconfigured));
            }
            self.surface_unconfigured = false;
        }
        laps.lap("r_prepare");
        let fg = self.prepare_frame_generation(frame);
        // Waits for the submit thread since the last frame's present (this frame's uploads).
        let queued = self.queue.take_waited();
        let acquire = Instant::now();
        // Its frames and world target are made here, before the frame is drawn: without the room
        // for them (#13624) frame generation is off until the surface is configured again.
        let fg_frames = if fg {
            let config = self.surface_config();
            // The world target takes the frame's format: a pack's output pass draws
            // its composed picture onto it directly, and the engine's resolve does
            // the same without a pack.
            let format = self.output.frame.format;
            let (device, frame_gen) = (&self.device, &mut self.frame_gen);
            let made = frame_targets::made(device, frame_targets::Kind::FrameGeneration, || {
                let frames = frame_gen.frames(
                    device,
                    &self.queue,
                    self.surface.as_ref(),
                    self.offscreen.as_ref(),
                    &self.window,
                    &config,
                );
                if frames.is_some() {
                    frame_gen.world(device, &config, format, self.hdr.is_some());
                }
                frames
            });
            if made.is_none() {
                self.frame_gen.out_of_room();
            }
            made.flatten()
        } else {
            None
        };
        // The present thread failed: this frame acquires as without frame generation.
        let fg = fg_frames.is_some();
        let acquired = if fg {
            None
        } else {
            self.surface.as_ref().map(|s| s.get_current_texture())
        };
        self.last_wait = landed + queued + acquire.elapsed();
        // Inside the acquire's time already.
        self.queue.take_waited();
        let (surface_frame, reconfigure) = match acquired {
            None => (None, false),
            Some(wgpu::CurrentSurfaceTexture::Success(f)) => (Some(f), false),
            Some(wgpu::CurrentSurfaceTexture::Suboptimal(f)) => (Some(f), true),
            Some(wgpu::CurrentSurfaceTexture::Timeout) => {
                return Ok(ControlFlow::Break(NotDrawn::AcquireTimeout));
            }
            Some(wgpu::CurrentSurfaceTexture::Occluded) => {
                return Ok(ControlFlow::Break(NotDrawn::Occluded));
            }
            Some(wgpu::CurrentSurfaceTexture::Outdated) => {
                self.configure_surface();
                return Ok(ControlFlow::Break(NotDrawn::Outdated));
            }
            Some(wgpu::CurrentSurfaceTexture::Lost) => {
                self.recreate_surface()?;
                return Ok(ControlFlow::Break(NotDrawn::Lost));
            }
            Some(wgpu::CurrentSurfaceTexture::Validation) => {
                // Acquire caught a validation error: the swapchain cannot be
                // used as configured (wgpu reports a configuration raced with
                // a submission this way). Give it a fresh configuration like
                // an Outdated one, and once that has not helped, reattach the
                // window like a Lost one — a fullscreen loading screen then
                // skips frames instead of failing every one of them.
                if self.acquire_validation_failures == 0 {
                    self.configure_surface();
                } else {
                    self.recreate_surface()?;
                }
                self.acquire_validation_failures =
                    self.acquire_validation_failures.saturating_add(1);
                return Ok(ControlFlow::Break(NotDrawn::Validation));
            }
        };
        if surface_frame.is_some() {
            self.acquire_validation_failures = 0;
            self.frame_gen.paused = false;
        }
        // A window frame's own scopes, read before its commands are finished (`frame_lost`):
        // where something no fallback of its own covers runs out of memory (#13624), the frame
        // is given up rather than submitted with what failed. Native error scopes resolve at
        // once.
        let backstop = (!screenshot).then(|| GpuChecks::push(&self.device));
        let size = [self.config.width, self.config.height];
        let target_texture = match (&surface_frame, &mut self.hdr) {
            (_, Some(hdr)) => hdr.frame(&self.device, size),
            _ if let Some((real, _)) = &fg_frames => self
                .readback
                .target(&self.device, real, self.output.frame.format, false)
                .unwrap_or_else(|| real.clone()),
            // A screenshot of a swapchain without COPY_SRC (OpenGL), and a float frame
            // with HDR off, draw into a texture of their own, then onto the swapchain or
            // the offscreen target.
            (f, None) => {
                let image = match f {
                    Some(f) => f.texture.clone(),
                    None => self.offscreen.clone().ok_or("no offscreen target")?,
                };
                self.readback
                    .target(
                        &self.device,
                        &image,
                        self.output.frame.format,
                        self.screenshot.is_some(),
                    )
                    .unwrap_or(image)
            }
        };
        // The section copies staged since the last frame, in a command buffer of their own
        // submitted before the frame's: a frame given up (`abandon_frame`) still submits them.
        let copies = self.take_section_copies();
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Horizon frame"),
            });
        // Horizon's own passes are timed like a shader pack's, from the frame's first pass.
        if self.pass_times.own.is_some() != self.pass_times.enabled {
            self.pass_times.own = self
                .pass_times
                .enabled
                .then(|| pack_timing::PassTiming::new(&self.device, &self.queue))
                .flatten();
        }
        if let Some(t) = &mut self.pass_times.own {
            t.gap = self.pass_times.gap;
            t.keep_frames(self.pass_times.keep_frames);
            t.set_detail(self.pass_times.detail);
            t.begin(&self.device, &self.queue);
        }
        if self.animated_textures && !self.hud.sprite_animations.is_empty() {
            let same_tick = self.animated.last_hud_tick == Some(frame.ticks)
                && self
                    .hud
                    .sprite_animations
                    .iter()
                    .all(|(_, a, prev)| a.mode().is_none() && prev.0 != usize::MAX);
            if !same_tick {
                self.hud.animate(
                    &mut self.uploads,
                    &mut encoder,
                    frame.ticks,
                    &self.animated.sprites,
                );
                if let (Some(item), Some(source)) = (&self.hud.pack_item, &self.hud.atlas_texture) {
                    item.animate(&mut encoder, source);
                }
                self.animated.last_hud_tick = Some(frame.ticks);
            }
        }
        Ok(ControlFlow::Continue(Recording {
            encoder,
            copies,
            surface_frame,
            reconfigure,
            fg_frames,
            backstop,
            target_texture,
            started,
            laps,
            size,
        }))
    }

    pub(super) fn record_gui(&mut self, frame: &Frame, work: &mut Recording) -> Recorded {
        let encoder = &mut work.encoder;
        let size = work.size;
        self.frame_serial += 1;
        self.show_stats(self.frame_serial, [0; 3]);
        self.hud
            .prepare(&self.device, &mut self.uploads, encoder, frame.hud, size);
        if let Some(timer) = &mut self.gpu_timer {
            timer.begin(encoder);
        }
        let view_target = work
            .target_texture
            .create_view(&wgpu::TextureViewDescriptor {
                format: Some(self.output.frame.format),
                ..Default::default()
            });
        // Clear the actual frame, including the world-light target under the layered
        // HDR HUD. No previous world pixels can show through.
        let color_attachments = [Some(wgpu::RenderPassColorAttachment {
            view: &view_target,
            resolve_target: None,
            depth_slice: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                store: wgpu::StoreOp::Store,
            },
        })];
        drop(
            encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("GUI background"),
                timestamp_writes: self
                    .pass_times
                    .own
                    .as_mut()
                    .and_then(|t| t.writes("GUI background")),
                color_attachments: &color_attachments,
                ..Default::default()
            }),
        );
        Recorded {
            overlay: Overlay {
                real: true,
                ..Default::default()
            },
            view_target,
            fg_made: false,
            world: None,
        }
    }
}
