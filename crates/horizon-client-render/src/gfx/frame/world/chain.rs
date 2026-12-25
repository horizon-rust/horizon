//! The live world pass. Open, drop and reopen it in a single scope: a pass borrows
//! its encoder, including across culling, surface changes and depth copies.
use super::solid::SectionPhase;
use super::*;

impl Renderer {
    pub(in crate::gfx::frame) fn record_world_passes(
        &mut self,
        frame: &Frame,
        work: &mut Recording,
        plan: &WorldPlan,
        world: &WorldOutput,
    ) {
        let encoder = &mut work.encoder;
        let size = work.size;
        // One of Horizon's own packs with a material stage, or an entity stage: terrain draws with
        // its layers, and the entities with its pipelines, which read the pack's frame at group 3.
        let native = self.external.as_deref().filter(|_| !frame.title);
        let material = native.and_then(|n| n.terrain_layers());
        let entity_stage = native.and_then(|n| n.entity_layers());
        // 4x MSAA's targets, at the size of the scaled world `msaa_on` asked `world_post` for:
        // its seed samples that colour, which the swapchain can't be. Without them (out of video
        // memory) the terrain draws single-sampled.
        self.msaa.fit(
            &self.device,
            plan.targets
                .scaled
                .as_ref()
                .map(|(_, depth)| depth)
                .filter(|_| plan.walk.msaa_on),
            material.is_some_and(|m| m.surface.is_some()),
        );
        let msaa = self.msaa.passes();
        let targets = Targets {
            window_depth: self.depth.as_ref(),
            group: &self.group,
            msaa,
            cull: self.cull.as_ref(),
            material,
            entity_stage,
        };
        let ctx = &Preparation {
            device: &self.device,
            uploads: &mut self.uploads,
            arena: &mut self.arena,
            flat: self.flat.as_ref(),
            mesh: self.mesh_terrain.as_ref(),
            visbuf: self.visbuf.as_mut(),
            quads: self.quad_cull.as_mut(),
            sky: self.sky.mod_celestial.as_mut(),
            draws: &self.draws,
            pages: &self.draw_pages,
            instances: &self.instances,
            globals: &self.globals,
            primitives: &self.world_primitives,
            timing: self.pass_times.own.as_mut(),
            hdr: self.hdr.is_some(),
            no_lods: self.lods.is_empty(),
            replaces_sky: self.executor.is_some_and(|pack| pack.replaces_sky),
        }
        .prepare(frame, plan, world, encoder, targets);
        let mut own_timing = self.pass_times.own.take();
        let timing = &mut own_timing;
        let after_visibility = if ctx.vis_frame
            && let Some(flat) = &self.flat
        {
            let (pass, stage) = self.begin_world_pass(encoder, ctx, timing);
            drop(pass);
            let vis = self.visbuf.as_mut().expect("a visibility buffer frame");
            VisibilityBuffer {
                vis,
                flat,
                mesh: self.mesh_terrain.as_ref(),
                arena: &self.arena,
                translucent: self.translucent_arena.as_ref(),
                cull: self.cull.as_ref(),
                device: &self.device,
            }
            .record(encoder, ctx, timing);
            Some(stage)
        } else {
            None
        };
        let Passes {
            plan,
            world,
            world_depth,
            scene_depth,
            material,
            entity_stage,
            surface,
            albedo,
            translucent_surface,
            quads_culled,
            ..
        } = *ctx;
        let oit = self.oit.as_ref().filter(|_| plan.targets.oit_on);
        let (mut pass, mut primitive_stage) = if let Some(stage) = after_visibility {
            let mut pass = ctx.resume(encoder, timing.as_mut(), "World after visibility buffer");
            pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
            (pass, stage)
        } else {
            // Without HDR output, the solid shaders without its lighting (`SolidPipeline`).
            let solid_pipeline =
                ctx.material
                    .map_or(self.solid.antialiased(ctx.hdr, ctx.msaa.is_some()), |m| {
                        let multisampled = m.msaa.filter(|_| ctx.msaa.is_some());
                        multisampled.map_or(m.solid, |(solid, _)| solid)
                    });
            let (mut pass, primitive_stage) = self.begin_world_pass(encoder, ctx, timing);
            if let Some(msaa) = ctx.msaa {
                drop(pass);
                msaa.seed(&self.device, encoder, ctx.world_view, ctx.world_depth);
                let mut multisampled = msaa.begin(encoder);
                multisampled.set_bind_group(0, &self.group, &[]);
                ctx.bind(&mut multisampled);
                pass = pack_timing::CountedPass::plain(multisampled);
            } else if let Some(surface) = ctx.surface {
                drop(pass);
                pass = ctx.terrain_pass(
                    encoder,
                    surface,
                    ctx.albedo,
                    true,
                    true,
                    timing.as_mut(),
                    "World, pack terrain",
                );
            }
            match self.flat.as_ref().filter(|_| {
                (ctx.plan.terrain.flat_frame || ctx.plan.draws.solid.mesh_frame)
                    && !ctx.world.pack_draws_terrain
            }) {
                _ if ctx.world.pack_draws_terrain => {
                    pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
                }
                Some(flat) if ctx.plan.draws.solid.mesh_frame => {
                    let mesh_terrain = self.mesh_terrain.as_ref().expect("a mesh shader frame");
                    let pack_mesh = ctx.material.and_then(|m| m.mesh);
                    pass.stage(timing.as_mut(), "solid terrain");
                    if let Some(pack_mesh) = pack_mesh {
                        ctx.bind(&mut pass);
                        mesh_terrain.draw_pack_solid(&mut pass, flat, pack_mesh);
                    } else {
                        mesh_terrain.draw_solid(&mut pass, flat, ctx.hdr);
                    }
                    if ctx.plan.terrain.mesh_occluding
                        && let Some(cull) = self.cull.as_ref()
                    {
                        drop(pass);
                        cull.build_hiz(encoder, timing.as_mut());
                        if let Some(hiz) = cull.hiz_read_group() {
                            mesh_terrain.run_phase2_hiz(encoder, flat, hiz, timing.as_mut());
                        }
                        pass = ctx.after_culling(encoder, timing.as_mut());
                        pass.stage(timing.as_mut(), "solid terrain phase 2");
                        if let Some(pack_mesh) = pack_mesh {
                            mesh_terrain.draw_pack_solid(&mut pass, flat, pack_mesh);
                        } else {
                            mesh_terrain.draw_solid(&mut pass, flat, ctx.hdr);
                        }
                    }
                    self.draw_mesh_lods(ctx, &mut pass, timing, solid_pipeline);
                }
                Some(flat) => {
                    let vertices = flat_vertices(&self.arena, self.translucent_arena.as_ref());
                    let passes = &self.flat_passes(ctx, flat);
                    let draw = |pass: &mut wgpu::RenderPass<'_>| {
                        for (pipeline, calls, _) in passes {
                            pass.set_pipeline(pipeline);
                            flat.draw(pass, &flat.calls[calls.clone()], vertices);
                        }
                    };
                    pass.stage(timing.as_mut(), "solid terrain");
                    match ctx.cull {
                        // As below: phase 1, the test, then phase 2's draws
                        // that the test saw, copied after it.
                        Some(cull) => {
                            draw(&mut pass);
                            if cull.early() {
                                if ctx.surface.is_some() {
                                    drop(pass);
                                    pass = ctx.plain_pass(encoder);
                                }
                                pass.split(timing.as_mut(), "occlusion boxes");
                                pass.stage(timing.as_mut(), "occlusion boxes");
                                cull.test(&mut pass);
                            }
                            drop(pass);
                            cull.test_pass(encoder, timing.as_mut());
                            flat.flatten_phase2(encoder, timing.as_mut());
                            pass = ctx.after_culling(encoder, timing.as_mut());
                            pass.stage(timing.as_mut(), "solid terrain phase 2");
                            for (pipeline, _, calls) in passes {
                                pass.set_pipeline(pipeline);
                                flat.draw_phase2(&mut pass, calls.clone(), vertices);
                            }
                        }
                        // Without culling, phase 1 is all the solid calls.
                        None => draw(&mut pass),
                    }
                    pass.set_bind_group(0, &self.group, &[]);
                    pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
                }
                None => {
                    let passes = &self.section_passes(ctx, solid_pipeline);
                    // The solid pipelines, a native material's too, read the page themselves.
                    let pulled = self.flat.is_some();
                    pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
                    pass.set_vertex_buffer(1, self.instances.slice(..));
                    pass.stage(timing.as_mut(), "solid terrain");
                    match ctx.cull {
                        Some(cull) => {
                            // Phase 1 and the boxes against its depth (in
                            // its pass, or one of their own on Metal), then
                            // what they found in sight, in a pass that loads
                            // both targets (it reads the test's results).
                            let quads = self
                                .quad_cull
                                .as_ref()
                                .filter(|_| quads_culled)
                                .zip(self.flat.as_ref());
                            self.draw_culled_phase(
                                &mut pass,
                                passes,
                                quads,
                                SectionPhase::First,
                                pulled,
                            );
                            if cull.early() {
                                if ctx.surface.is_some() {
                                    drop(pass);
                                    pass = ctx.plain_pass(encoder);
                                }
                                pass.split(timing.as_mut(), "occlusion boxes");
                                pass.stage(timing.as_mut(), "occlusion boxes");
                                cull.test(&mut pass);
                            }
                            drop(pass);
                            cull.test_pass(encoder, timing.as_mut());
                            if let Some((quads, _)) = quads {
                                // With no box to test, nothing built this frame's pyramid.
                                if !cull.tests() {
                                    cull.build_hiz(encoder, timing.as_mut());
                                }
                                if let Some(hiz) = cull.hiz_read_group() {
                                    quads.test(encoder, hiz, timing.as_mut());
                                }
                            }
                            pass = ctx.after_culling(encoder, timing.as_mut());
                            pass.set_index_buffer(
                                self.indices.slice(..),
                                wgpu::IndexFormat::Uint32,
                            );
                            pass.set_vertex_buffer(1, self.instances.slice(..));
                            pass.stage(timing.as_mut(), "solid terrain phase 2");
                            self.draw_culled_phase(
                                &mut pass,
                                passes,
                                quads,
                                SectionPhase::Replay {
                                    counts: &cull.phase2,
                                    base: ctx.plan.draws.solid.phase1_draws,
                                },
                                pulled,
                            );
                        }
                        // Without culling, phase 1 is all the solid draws; GPU culling's
                        // own test (`GpuCulling::occluding`) leaves the CPU's to phase 2.
                        None => {
                            let gpu = self
                                .gpu_culling
                                .as_ref()
                                .filter(|_| ctx.plan.walk.gpu_frame);
                            let occluding = gpu.is_some_and(|g| g.occluding());
                            self.draw_gpu_phase(&mut pass, passes, gpu, 0, !occluding, pulled);
                            // As cull.rs's arm: the boxes against phase 1's depth, then
                            // phase 2 and the CPU's draws in a pass that loads both targets.
                            if let Some(gpu) = gpu.filter(|_| occluding) {
                                if gpu.uses_hiz() {
                                    drop(pass);
                                    if let Some(cull) = self.cull.as_ref() {
                                        cull.build_hiz(encoder, timing.as_mut());
                                        if let Some(hiz) = cull.hiz_read_group() {
                                            gpu.test_hiz(encoder, hiz, timing.as_mut());
                                        }
                                    }
                                } else {
                                    if ctx.surface.is_some() {
                                        drop(pass);
                                        pass = ctx.plain_pass(encoder);
                                    }
                                    pass.split(timing.as_mut(), "occlusion boxes");
                                    pass.stage(timing.as_mut(), "occlusion boxes");
                                    gpu.test(&mut pass);
                                    drop(pass);
                                }
                                gpu.compact(encoder, timing.as_mut());
                                pass = ctx.after_culling(encoder, timing.as_mut());
                                pass.set_index_buffer(
                                    self.indices.slice(..),
                                    wgpu::IndexFormat::Uint32,
                                );
                                pass.stage(timing.as_mut(), "solid terrain phase 2");
                                self.draw_gpu_phase(&mut pass, passes, Some(gpu), 1, true, pulled);
                            }
                        }
                    }
                }
            }
            // `[displacement]`'s grid over the flat quads it took over, writing its depth.
            if let Some(n) = self
                .external
                .as_ref()
                .filter(|_| !ctx.frame.title && !ctx.world.pack_draws_terrain)
                && let Some(m) = ctx.material.filter(|m| m.displaced.is_some())
            {
                pass.stage(timing.as_mut(), "displacement");
                pass.set_bind_group(0, &self.group, &[]);
                n.draw_displaced(&mut pass, m);
            }
            if let Some(msaa) = ctx.msaa {
                drop(pass);
                msaa.resolve(encoder, ctx.world_view, ctx.world_depth, ctx.surface);
                pass = ctx.plain_pass(encoder);
            } else if ctx.surface.is_some() {
                drop(pass);
                pass = ctx.plain_pass(encoder);
            }
            (pass, primitive_stage)
        };
        self.draw_deferred_sky(ctx, &mut pass, timing);
        // RenderLevelStageEvent.AfterOpaqueBlocks: after solid and cutout terrain, before
        // entities.
        if plan.targets.pass_primitives && !world.pack_draws_terrain {
            // The opaque world's depth for the mods' pipelines that read it: the pass ends,
            // the depth is copied, and a pass that loads both targets carries on.
            if scene_depth {
                drop(pass);
                self.world_primitives.pipelines.copy_scene_depth(
                    &self.device,
                    encoder,
                    world_depth.texture(),
                );
                pass = ctx.resume(encoder, timing.as_mut(), "World after scene depth");
            }
            self.world_primitives
                .draw_through(&mut pass, &mut primitive_stage, 1);
            pass.set_bind_group(0, &self.group, &[]);
            ctx.bind(&mut pass);
            pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        }
        // `[entity] surface`: the stage's entities write the surface target too, over the
        // material stage's solid terrain or into a cleared one. The mods' prepared draws
        // are Horizon's own pipeline throughout, which writes the colour alone.
        let entity_surface = entity_stage.and_then(|e| e.surface);
        let entity_albedo = entity_stage.and_then(|e| e.albedo);
        let prepared = !self.prepared.draws.is_empty();
        if let Some(target) = entity_surface {
            drop(pass);
            pass = ctx.terrain_pass(
                encoder,
                target,
                entity_albedo,
                surface.is_none(),
                albedo.is_none(),
                timing.as_mut(),
                "World, entity surface",
            );
        }
        self.draw_static_entities(ctx, &mut pass, timing);
        if entity_surface.is_some() && prepared {
            drop(pass);
            pass = ctx.plain_pass(encoder);
        }
        self.draw_entity_batch(ctx, &mut pass, timing, prepared);
        if entity_surface.is_some() && !prepared {
            drop(pass);
            pass = ctx.plain_pass(encoder);
            pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        }
        let additive_targets = entity_batch::AdditiveTargets {
            entity_group: &self.entity_group,
            indices: &self.indices,
            entity_buffer: &self.entity_buffer,
            additive_pipeline: &self.feature_pipelines.additive,
            dragon_rays_pipeline: &self.feature_pipelines.dragon_rays,
            world_group: &self.group,
        };
        self.draw_opaque_features(ctx, &mut pass, timing, &additive_targets);
        // One of Horizon's own packs reads the world before translucent terrain
        // (`opaque_depth`, `opaque_color`): the pass ends, the targets are copied, and a
        // pass that loads both carries on.
        // A material pack's translucent terrain drawn per section (no flat draws) gets a
        // pass of its own too, copies or not. Drawn on in the solid world's pass, a pack
        // with `[displacement]` under HDR output lost the Vulkan device (an NVIDIA GPU
        // fault, cause not found); a pass of its own avoids it.
        let reads_opaque =
            material.is_some_and(|m| m.reads_opaque) || native.is_some_and(|p| p.reads_opaque());
        let per_section = material.is_some()
            && !world.pack_draws_water
            && oit.is_none()
            && !(plan.terrain.flat_frame && self.flat.is_some());
        if (reads_opaque || per_section || translucent_surface.is_some())
            && let Some(native) = &self.external
        {
            drop(pass);
            if reads_opaque {
                native.copy_opaque(external::OpaqueCopy {
                    device: &self.device,
                    encoder,
                    depth: world_depth.texture(),
                    color: plan.targets.scaled.as_ref().map(|(c, _)| c),
                });
            }
            // The translucent draws' pass writes the translucent surface, cleared whether
            // anything draws or not: a texel left from an earlier frame could match the
            // depth.
            pass = if let Some(target) = translucent_surface {
                ctx.terrain_pass(
                    encoder,
                    target,
                    None,
                    true,
                    false,
                    timing.as_mut(),
                    "World, translucent terrain",
                )
            } else {
                ctx.resume(encoder, timing.as_mut(), "World after copy")
            };
        }
        match self.flat.as_ref().filter(|_| plan.terrain.flat_frame) {
            // The pack draws translucent terrain after its deferred programs.
            _ if world.pack_draws_water => {}
            // LevelRenderer.executeOit in place of the classic blend; the
            // composite and what follows share one world pass (and when no
            // OIT geometry is visible, the current world pass stays open).
            flat if let Some(oit) = oit => {
                if let Some(layers) = ctx.oit_layers(flat) {
                    drop(pass);
                    pass = self.record_oit(encoder, ctx, flat, oit, layers, timing);
                }
                pass.set_bind_group(0, &self.group, &[]);
                pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
            }
            flat => self.draw_translucent_lists(ctx, &mut pass, flat, timing),
        }
        // What follows draws into the world's colour alone.
        if translucent_surface.is_some() {
            drop(pass);
            pass = ctx.resume(encoder, timing.as_mut(), "World after translucent");
            pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        }
        self.finish_world_layers(
            ctx,
            &mut pass,
            primitive_stage,
            &additive_targets,
            size,
            timing,
        );
        drop(pass);
        self.pass_times.own = own_timing;
    }
}
