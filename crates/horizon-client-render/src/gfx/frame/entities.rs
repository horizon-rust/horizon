//! Fill entity buffers, expand particles and upload ordinary, prepared and static models.

use super::*;

impl Renderer {
    pub(super) fn upload_entity_vertices(
        &mut self,
        frame: &Frame,
        work: &mut Recording,
        projection: &Projection,
        scene: &SceneInputs,
        source: &EntitySource<'_>,
        targets: &WorldTargets,
        batch: &EntityBatch,
    ) -> RecordedResult<EntityVertices> {
        let fg = work.fg_frames.is_some();
        let encoder = &mut work.encoder;
        self.lightning.prepare(
            &self.device,
            &mut self.uploads,
            encoder,
            &frame.lightning,
            frame.camera,
        );
        // Frame generation's made frame draws its own hand, halfway, after the others.
        let made_hand_vertex =
            (batch.counts.posed as usize + self.entity_batch.combined.len()) as i32;
        if fg {
            self.frame_gen.halfway_hand(
                frame.hand,
                projection.hand_view,
                &mut self.entity_batch.combined,
            );
            self.frame_gen.track_entities(
                &self.device,
                &self.entity_atlas,
                frame.entities,
                frame.entity_motion,
                frame.camera,
            );
        }
        if !frame.title && self.draws_motion_guide() {
            let atlas = &self.entity_atlas;
            let device = &self.device;
            (self
                .motion_guide
                .get_or_insert_with(|| motion_guide::MotionGuide::new(device, atlas)))
            .track(
                frame.entities,
                frame.entity_motion,
                frame.camera,
                self.world_post.has_camera_cut(),
            );
        }
        let hand_quads = (frame.hand.len() / 4) as u32;
        let additive_quads = (frame.additive.len() / 4) as u32 - self.entity_batch.moved_additive;
        let see_through_quads = (frame.see_through.len() / 4) as u32;
        let see_through_after_pack = see_through_quads > 0 && targets.pack_redraws_world;
        let shadow_only_quads = (frame.shadow_only.len() / 4) as u32;
        // Glowing entities' silhouettes posed on the GPU go last, past every
        // material (the outline pass draws them from there).
        let outline_base = batch.counts.posed + self.entity_batch.combined.len() as u32;
        let outlined = source.skin.map_or(0, |s| s.outline_vertices);
        let entity_vertices = u64::from(outline_base) + u64::from(outlined);
        if entity_vertices > self.entity_capacity {
            let capacity = entity_vertices.next_power_of_two();
            let size = capacity * std::mem::size_of::<Vertex>() as u64;
            let usage = self.entity_usage();
            let made = frame_targets::buffer(&self.device, "Entity vertices", size, usage);
            let Some(buffer) = made else {
                return Err(RecordFailure::NoRoom);
            };
            self.entity_capacity = capacity;
            self.entity_buffer = buffer;
        }
        // The pass binds the whole entity buffer and its records as storage. Past the device's
        // limits that is a validation error, so the batch writes the room this frame instead.
        let particles_on_gpu = if batch.particles_on_gpu
            && !particle_expand::binds(
                &self.device.limits(),
                self.entity_buffer.size(),
                self.particle_quads.len(),
            ) {
            self.entity_batch.expand_particle_room(&self.particle_quads);
            false
        } else {
            batch.particles_on_gpu
        };
        let all_entities = &self.entity_batch.combined;
        if !all_entities.is_empty() {
            // The particles' room is left out: the GPU writes it (below).
            let rooms = match particles_on_gpu {
                true => self.entity_batch.particle_room,
                false => [(0, 0); 2],
            };
            let vertex = std::mem::size_of::<Vertex>() as u64;
            let mut from = 0;
            for (first, vertices) in
                rooms.map(|(first, vertices)| (first as usize, vertices as usize))
            {
                if vertices == 0 {
                    continue;
                }
                if first > from {
                    self.uploads.buffer(
                        encoder,
                        &self.entity_buffer,
                        (u64::from(batch.counts.posed) + from as u64) * vertex,
                        bytemuck::cast_slice(&all_entities[from..first]),
                    );
                }
                from = from.max(first + vertices);
            }
            if all_entities.len() > from {
                self.uploads.buffer(
                    encoder,
                    &self.entity_buffer,
                    (u64::from(batch.counts.posed) + from as u64) * vertex,
                    bytemuck::cast_slice(&all_entities[from..]),
                );
            }
        }
        if particles_on_gpu && let Some(expand) = &mut self.particle_expand {
            let rooms = self
                .entity_batch
                .particle_room
                .map(|(first, _)| batch.counts.posed + first);
            expand.dispatch(
                &self.device,
                &mut self.uploads,
                encoder,
                &self.particle_quads,
                rooms,
                &self.entity_buffer,
            );
        }
        if source.pack_entities {
            // The pack replaced `frame.entities`. A staged cut indexes the original stream,
            // and the game does not stage one while that pack is loaded.
            self.prepared.draws.clear();
        }
        if let Some(models) = self.core_models.as_mut()
            && !source.pack_entities
            && !source.pack_skin
            && !frame.title
        {
            let lights = [
                glam::Vec3::new(0.2, 1.0, -0.7).normalize(),
                glam::Vec3::new(-0.2, if frame.nether_lighting { -1.0 } else { 1.0 }, 0.7)
                    .normalize(),
            ];
            let primary = projection.views.primary();
            let uniforms = core_models::Uniforms::new(
                scene.pack.globals,
                projection.jitter * primary.projection * projection.pose,
                primary.view,
                projection.fog_color,
                scene.pack.fog,
                lights,
                self.output.frame.linear_light,
            );
            models.prepare(
                &self.queue,
                encoder,
                &uniforms,
                source.skin,
                batch.counts.posed,
                &self.entity_batch.combined
                    [..((batch.counts.entity_quads * 4 - batch.counts.posed) as usize)],
            );
        }
        Ok(EntityVertices {
            made_hand_vertex,
            hand_quads,
            additive_quads,
            see_through_quads,
            see_through_after_pack,
            shadow_only_quads,
            outline_base,
            outlined,
        })
    }

    pub(super) fn upload_models(
        &mut self,
        frame: &Frame,
        encoder: &mut wgpu::CommandEncoder,
        source: &EntitySource<'_>,
        targets: &WorldTargets,
        batch: &EntityBatch,
        vertices: &EntityVertices,
    ) -> RecordedResult<u32> {
        if self.prepared.block_draws.is_none() && !self.prepared.block_instances.is_empty() {
            self.prepared.block_draws =
                frame_targets::made(&self.device, frame_targets::Kind::Buffers, || {
                    block_instances::BlockDraws::new(
                        &self.device,
                        &self.reuse,
                        &self.entity_bindings,
                        self.output.frame.format,
                        self.output.frame.linear_light,
                    )
                });
        }
        let uploaded = match &mut self.prepared.block_draws {
            Some(draws) => draws.upload(
                &self.device,
                &mut self.uploads,
                encoder,
                &mut self.prepared.block_instances,
            ),
            None => self.prepared.block_instances.is_empty(),
        };
        if !uploaded {
            return Err(RecordFailure::NoRoom);
        }
        let prepared_count = self.prepared.draws.len() as u64;
        let stride = std::mem::size_of::<PreparedModelInstance>() as u64;
        let slots = prepared_model::instance_slot_capacity(
            prepared_count,
            stride,
            self.device.limits().max_buffer_size,
        )
        .map_err(RecordFailure::Invalid)?;
        if slots > self.prepared.instance_capacity {
            let usage = wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST;
            let made = frame_targets::buffer(
                &self.device,
                "Prepared model instances",
                slots * stride,
                usage,
            );
            let Some(buffer) = made else {
                return Err(RecordFailure::NoRoom);
            };
            self.prepared.instance_buffer = buffer;
            self.prepared.instance_capacity = slots;
        }
        if prepared_count > 0 {
            self.uploads.write_buffer(
                encoder,
                &self.prepared.instance_buffer,
                0,
                prepared_count * stride,
                |mut view| {
                    for (i, draw) in self.prepared.draws.iter().enumerate() {
                        let offset = i * size_of::<PreparedModelInstance>();
                        let bytes = bytemuck::bytes_of(&draw.instance);
                        view.slice(offset..offset + bytes.len())
                            .copy_from_slice(bytes);
                    }
                },
            );
        }
        self.prepared.ranges.clear();
        if prepared_count > 0 {
            entity_batch::ordinary_vertices_at_cuts(
                source.vertices(frame, &self.pack_entity_rest),
                self.prepared.draws.iter().map(|draw| draw.cpu_vertices),
                targets.oit_on,
                &mut self.prepared.cuts,
            );
            // A copy drawn after the particles comes after their opaque quads' room too.
            if batch.particles_placed {
                self.particle_quads.shift_cuts(
                    self.prepared.draws.iter().map(|draw| draw.cpu_vertices),
                    &mut self.prepared.cuts,
                );
            }
            prepared_model::fill_instance_ranges(
                batch.counts.entity_quads * 4,
                &self.prepared.draws,
                &self.prepared.cuts,
                batch.counts.posed,
                &mut self.prepared.ranges,
            );
        }
        if let (Some(skinner), Some(skin)) = (&mut self.entity_skin, source.skin) {
            if source.pack_skin {
                let target = self
                    .pack_post
                    .as_ref()
                    .and_then(|(_, post)| post.as_ref())
                    .and_then(|post| post.skin_target())
                    .expect("GPU pack entity target");
                skinner.dispatch_pack(
                    &self.device,
                    &mut self.uploads,
                    encoder,
                    skin,
                    target,
                    &self.entity_buffer,
                    vertices.outline_base,
                );
            } else {
                skinner.dispatch(
                    &self.device,
                    &mut self.uploads,
                    encoder,
                    skin,
                    &self.entity_buffer,
                    0,
                    vertices.outline_base,
                );
            }
        }
        let reads_materials = (self.external.as_deref())
            .filter(|_| !frame.title)
            .and_then(|n| n.entity_layers())
            .is_some_and(|e| e.materials);
        if reads_materials {
            // `dispatch` left the skin's ids for this frame where it ran: a frame without one
            // poses nothing (`posed` 0).
            let skin_ids = self.entity_skin.as_ref().map_or(&[][..], |s| &s.quad_ids);
            self.entity_quads.write(
                &self.device,
                &mut self.uploads,
                encoder,
                (skin_ids, batch.counts.posed / 4),
                &self.entity_batch.quad_ids,
            );
        }
        let static_entity_quads = self
            .upload_static_block_entities(encoder, frame)
            .ok_or(RecordFailure::NoRoom)?;
        self.entity_outline.prepare(
            &self.device,
            &mut self.uploads,
            encoder,
            frame.glowing,
            (vertices.outline_base, vertices.outlined / 4),
            [self.config.width, self.config.height],
        );
        Ok(static_entity_quads)
    }
}
