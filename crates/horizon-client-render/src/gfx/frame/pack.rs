//! Replay the exact geometry and shadow ranges selected for the pack, then draw over its picture.

use super::*;

impl DrawList {
    fn pack_range(&self, list: &pack_post::TerrainList) -> (u32, u32) {
        use pack_post::TerrainList as L;
        match list {
            L::Solid => (0, self.solid.solid_draws),
            L::SolidOpaque => (0, self.solid.opaque_end as u32),
            L::SolidCutout => (
                self.solid.cutout_start as u32,
                self.solid.phase1_draws - self.solid.cutout_start as u32,
            ),
            L::Translucent => (self.solid.solid_draws, self.translucent_draws),
            L::ShadowSolid => (self.shadow.shadow_first, self.shadow.shadow_solid),
            L::ShadowSolidOpaque => (
                self.shadow.shadow_first,
                self.shadow.shadow_opaque_end - self.shadow.shadow_first,
            ),
            L::ShadowSolidCutout => (
                self.shadow.shadow_opaque_end,
                self.shadow.shadow_first + self.shadow.shadow_solid - self.shadow.shadow_opaque_end,
            ),
            L::ShadowTranslucent => (
                self.shadow.shadow_first + self.shadow.shadow_solid,
                self.shadow.shadow_translucent,
            ),
        }
    }
}

impl Renderer {
    fn replay_pack_terrain(
        &self,
        plan: &WorldPlan,
        world: &WorldOutput,
        flat: Option<&flat::Flat>,
        rp: &mut wgpu::RenderPass<'_>,
        list: pack_post::TerrainList,
        page: &dyn Fn(&mut wgpu::RenderPass<'_>, u32),
        geometry: Option<(u32, &wgpu::BindGroupLayout)>,
        geometry_indices: &mut pack_post::GeometryIndicesCache,
    ) {
        use pack_post::TerrainList as L;
        let shadow = matches!(
            list,
            L::ShadowSolid | L::ShadowSolidOpaque | L::ShadowSolidCutout | L::ShadowTranslucent
        );
        if !(if shadow {
            world.pack_draws_shadow
        } else {
            world.pack_draws_terrain
        }) {
            return;
        }
        let lists = SectionLists {
            draws: &self.draws,
            pages: &self.draw_pages,
            arena: &self.arena,
            translucent_arena: self.translucent_arena.as_ref(),
            sorted_indices: &self.sorted_indices,
            indices: &self.indices,
            flat,
            multi_draw: self.multi_draw,
            looks: None,
        };
        match flat {
            // The shadow camera's solid draws, which the flat list left out: drawn
            // with indirect multi-draws, each page's run binding the page as the
            // flat calls do (`pack_shadow_indirect`).
            Some(_)
                if plan.terrain.shadow_indirect
                    && matches!(
                        list,
                        L::ShadowSolid | L::ShadowSolidOpaque | L::ShadowSolidCutout
                    )
                    && geometry.is_none() =>
            {
                let indirect = &self.indirect;
                let (first, count) = plan.draws.pack_range(&list);
                lists.draw_paged(rp, indirect, 0, first, count, true, page);
            }
            Some(flat) => {
                let [shadow, shadow_cutout, shadow_translucent] = flat.shadow_calls;
                let calls = match list {
                    L::Solid => &flat.calls[..flat.solid_calls],
                    L::SolidOpaque => &flat.calls[..flat.pass_calls[0]],
                    L::SolidCutout => &flat.calls[flat.pass_calls[1]..flat.phase1_calls],
                    L::Translucent => flat.translucent_calls(),
                    L::ShadowSolid => &flat.calls[shadow..shadow_translucent],
                    L::ShadowSolidOpaque => &flat.calls[shadow..shadow_cutout],
                    L::ShadowSolidCutout => &flat.calls[shadow_cutout..shadow_translucent],
                    L::ShadowTranslucent => flat.shadow_translucent_calls(),
                };
                match geometry {
                    Some((instances, layout)) => {
                        let indices =
                            geometry_indices.get_or_create(&self.device, &flat.indices, layout);
                        rp.set_bind_group(5, indices, &[]);
                        let vertices = flat_vertices(&self.arena, self.translucent_arena.as_ref());
                        flat.draw_geometry(rp, calls, vertices, page, instances);
                    }
                    None => flat.draw_with(
                        rp,
                        calls,
                        flat_vertices(&self.arena, self.translucent_arena.as_ref()),
                        page,
                    ),
                }
            }
            // A geometry stage reads flat draws' indices; without them it draws nothing.
            None if geometry.is_some() => {}
            None => {
                rp.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
                rp.set_vertex_buffer(1, self.instances.slice(..));
                let (first, count) = plan.draws.pack_range(&list);
                let arena = match list {
                    L::Solid
                    | L::SolidOpaque
                    | L::SolidCutout
                    | L::ShadowSolid
                    | L::ShadowSolidOpaque
                    | L::ShadowSolidCutout => &self.arena,
                    L::Translucent | L::ShadowTranslucent => {
                        self.translucent_arena.as_ref().unwrap_or(&self.arena)
                    }
                };
                lists.draw_paged(rp, &self.indirect, 0, first, count, false, &|pass, p| {
                    if arena.attributes() {
                        pass.set_vertex_buffer(
                            2,
                            arena.sources(p).expect("attribute page").slice(..),
                        );
                    } else {
                        page(pass, p);
                    }
                });
            }
        }
    }

    pub(super) fn record_pack(
        &mut self,
        frame: &Frame,
        work: &mut Recording,
        plan: &WorldPlan,
        world: &WorldOutput,
        color: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        dimension: i32,
        mut post: pack_post::PackPost,
    ) -> RecordedResult<()> {
        let encoder = &mut work.encoder;
        // A far tile joining or leaving the shadow casters changes the
        // shadow map without any cache-key input moving: hash this
        // frame's casters (sorted by key above) into the key.
        {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            for v in &plan.walk.shadow_lods {
                v.key.x.hash(&mut hasher);
                v.key.z.hash(&mut hasher);
                v.key.level.hash(&mut hasher);
                v.fade.hash(&mut hasher);
                v.old.hash(&mut hasher);
            }
            post.set_shadow_lods_hash(hasher.finish());
        }
        let size = self.world_post.size().unwrap_or([1, 1]);
        let weather = match &self.hud.atlas_texture {
            Some(atlas) if world.pack_draws_weather => self
                .pack_weather
                .get_or_insert_with(|| pack_weather::PackWeather::new(&self.device))
                .prepare(
                    &self.device,
                    encoder,
                    &mut self.uploads,
                    atlas,
                    frame.weather,
                    frame.weather_time,
                    &self.indices,
                ),
            _ => None,
        };
        post.set_weather(weather);
        let routed_in_pack = plan.targets.primitives_after_pack && post.colortex0_blendable();
        if routed_in_pack {
            let uploads = &mut self.uploads;
            self.world_primitives.prepare_pack_pass(
                &self.device,
                &mut |buffer, offset, bytes| uploads.buffer(encoder, buffer, offset, bytes),
                post.colortex0_format(),
                plan.projection.jittered,
                size,
                &self.entity_atlas,
            );
        }
        let flat = self.flat.as_ref().filter(|_| plan.terrain.flat_frame);
        self.pack_pages.clear();
        if self.pack_terrain_storage && (world.pack_draws_terrain || world.pack_draws_shadow) {
            self.pack_pages.extend(
                self.arena
                    .page_buffers()
                    .map(|(p, b)| (p, b.clone(), self.arena.sources(p).cloned())),
            );
        }
        let pages = &self.pack_pages;
        let mut terrain =
            |rp: &mut wgpu::RenderPass<'_>,
             list: pack_post::TerrainList,
             page: &dyn Fn(&mut wgpu::RenderPass<'_>, u32),
             geometry: Option<(u32, &wgpu::BindGroupLayout)>,
             geometry_indices: &mut pack_post::GeometryIndicesCache| {
                self.replay_pack_terrain(
                    plan,
                    world,
                    flat,
                    rp,
                    list,
                    page,
                    geometry,
                    geometry_indices,
                );
            };
        // Both strokes of a high contrast outline, the black one first.
        post.set_lines(world.pack_draws_outline.then(|| pack_post::Lines {
            edges: self.lines.outline.clone(),
            count: plan.scene.outline_edges as u32
                * if frame.outline_high_contrast { 2 } else { 1 },
        }));
        let pack_clouds = self
            .clouds
            .vertices
            .clone()
            .filter(|_| plan.clouds.pack_draws_clouds);
        post.set_clouds(pack_clouds.map(|vertices| pack_post::Clouds {
            vertices,
            group: self.clouds.group.clone(),
            indices: self.indices.clone(),
            quads: plan.clouds.data.quads,
        }));
        let drawn = post.run_with_mod_geometry(
            (&self.device, &self.queue, encoder),
            (color, depth, &world.view_target),
            (frame, &frame.pack),
            (size, [self.config.width, self.config.height]),
            (pages, &mut terrain),
            pack_post::ModFrame {
                primitives: routed_in_pack.then_some(&self.world_primitives),
                uniforms: frame.world_primitives.pack_uniforms,
            },
        );
        // Keep the capacity, not the buffers: a page the arena frees must not stay alive
        // here until the next shader-pack frame (or forever once the pack is off).
        self.pack_pages.clear();
        self.pack_post = Some((dimension, Some(post)));
        // No room for what the pack draws into (#13624): it kept nothing that failed, and
        // makes it on the next frame.
        if !drawn {
            return Err(RecordFailure::NoRoom);
        }
        // See-through text, then native mods' primitives, over the pack's picture as after the
        // world: the primitives depth tested against the pack's depth, before the hand
        // (RenderLevelStageEvent.AfterLevel), the text behind a hand the pack drew.
        let pack_depth = (self.pack_post.as_ref())
            .and_then(|p| p.1.as_ref())
            .and_then(|p| p.depth_texture());
        if (plan.targets.primitives_after_pack || plan.vertices.see_through_after_pack)
            && let Some(pack_depth) = pack_depth
        {
            let depth = (self.pack_primitives)
                .get_or_insert_with(|| pack_primitives::PackPrimitives::new(&self.device))
                .depth(
                    &self.device,
                    encoder,
                    pack_depth,
                    [work.target_texture.width(), work.target_texture.height()],
                );
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("See-through text and mod primitives over the shader pack"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &world.view_target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            if plan.vertices.see_through_after_pack {
                let (width, height) = (
                    work.target_texture.width() as f32,
                    work.target_texture.height() as f32,
                );
                let depth = pack_primitives::SEE_THROUGH_DEPTH;
                pass.set_viewport(0.0, 0.0, width, height, depth, depth);
                pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.set_vertex_buffer(0, self.entity_buffer.slice(..));
                self.draw_world_text(
                    &mut pass,
                    core_text::Mode::SeeThrough,
                    &self.feature_pipelines.see_through_over_pack,
                    plan.batch.counts.world_quads
                        + plan.vertices.additive_quads
                        + plan.vertices.hand_quads,
                    plan.vertices.see_through_quads,
                    plan.batch.counts.posed,
                );
                pass.set_viewport(0.0, 0.0, width, height, 0.0, 1.0);
            }
            if plan.targets.primitives_after_pack {
                // When stages 0..=3 were already routed through the pack's colortex0 + depthtex0
                // targets, only AfterLevel (the final stage) draws here over the finished picture.
                let first_stage = if routed_in_pack {
                    world_primitives::STAGES - 1
                } else {
                    0
                };
                let mut next = first_stage;
                for stage in first_stage..world_primitives::STAGES {
                    self.world_primitives
                        .draw_through(&mut pass, &mut next, stage);
                }
            }
        }
        Ok(())
    }
}
