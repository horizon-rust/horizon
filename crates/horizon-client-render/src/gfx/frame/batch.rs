//! Assign the hand, particles and cloud layers to their passes before vertex upload.

use super::*;

impl Renderer {
    pub(super) fn batch_entities(
        &mut self,
        frame: &Frame,
        work: &mut Recording,
        projection: &Projection,
        source: &EntitySource<'_>,
        targets: &WorldTargets,
    ) -> EntityBatch {
        let fg = work.fg_frames.is_some();
        let entities = source.vertices(frame, &self.pack_entity_rest);
        // The particle quads the game handed over as records (`stage_particle_quads`) go where
        // their vertices would have been. `expands_particles` kept them vertices where a pack or a
        // native pack's entity runs read the stream; a frame where one started since leaves them
        // out rather than put them anywhere else.
        let particles_placed = !self.particle_quads.is_empty()
            && !source.pack_entities
            && self.entity_batch.kinds.is_empty();
        // Their vertices are written on the GPU after the upload (`ParticleExpand`), or by the
        // batch: without the pass, and while the ray scene's entity layer uploads the batch
        // again (`ray_prepare`). The records buffer is grown first: where its allocation
        // fails the batch writes the vertices, so the upload never skips a room no dispatch
        // fills.
        let particle_count = self.particle_quads.len();
        let particles_on_gpu = particles_placed
            && self.particle_expand.is_some()
            && !self.traces_entities()
            && self
                .particle_expand
                .as_mut()
                .is_some_and(|expand| expand.ensure_records(&self.device, particle_count));
        let particle_room = particles_placed.then_some(entity_batch::ParticleRoom {
            quads: &self.particle_quads,
            expand: !particles_on_gpu,
        });
        let [
            entity_quads,
            text_quads,
            crumbling_quads,
            translucent_crumbling_quads,
            water_mask_quads,
            swirl_quads,
            shadow_quads,
            translucent_particle_quads,
            translucent_item_quads,
            oit_entity_quads,
            fluid_quads,
            world_text_quads,
            world_text_offset_quads,
            native_solid_quads,
            native_cutout_quads,
            native_cutout_mipped_quads,
            native_translucent_quads,
            dynamic_opaque_quads,
            dynamic_translucent_quads,
        ] = self.entity_batch.update_with_particles(
            entities,
            frame.additive,
            frame.hand,
            frame.see_through,
            targets.oit_on,
            particle_room,
        );
        let oit_world_text = targets.oit_on
            && self
                .core_text
                .as_ref()
                .is_some_and(core_text::CoreText::routes_normal);
        // A Horizon pack's entity stage lights the first-person hand where Horizon draws it, over
        // the finished frame (`draw_overlay`), with the stage's colour-only pipeline built in the
        // overlays' format. Only where that frame holds vanilla's gamma (no linear blend) and is
        // the real one alone (no HDR output, no frame generation): else the hand stays Horizon's.
        let stage_hand = frame.hand.len() >= 4
            && !projection.pack_draws_hand
            && !fg
            && self.hdr.is_none()
            && !self.output.frame.linear_light
            && (self.external.as_deref())
                .filter(|_| !frame.title)
                .and_then(|n| n.entity_layers())
                .and_then(|l| l.hand(self.output.frame.overlay_format))
                .is_some();
        let scene_hand = frame.hand.len() >= 4
            && !projection.pack_draws_hand
            && scene_hand_allowed(projection.taa, self.world_post.taa, fg)
            && targets.scaled.is_some()
            && (self.external.as_deref())
                .filter(|_| !frame.title)
                .and_then(|n| n.entity_layers())
                .is_some_and(|l| l.hand_scene.is_some());
        if stage_hand || scene_hand {
            self.entity_batch.stage_hand(&self.hand_materials);
        }
        self.entity_batch.append_shadow_only(frame.shadow_only);
        // The posed models' vertices come first: the ordinary entities' draw takes them in.
        let posed = if source.pack_skin {
            0
        } else {
            source.skin.map_or(0, |s| s.vertices)
        };
        let entity_quads = entity_quads + posed / 4;
        let weather_quads = frame.weather.len() as u32 / 4;
        let world_quads = entity_quads
            + text_quads
            + crumbling_quads
            + translucent_crumbling_quads
            + water_mask_quads
            + swirl_quads
            + shadow_quads
            + translucent_particle_quads
            + translucent_item_quads
            + oit_entity_quads
            + fluid_quads
            + world_text_quads
            + world_text_offset_quads
            + native_solid_quads
            + native_cutout_quads
            + native_cutout_mipped_quads
            + native_translucent_quads
            + dynamic_opaque_quads
            + dynamic_translucent_quads;
        work.laps.lap("r_draw_lists");
        // Where the tail of materials the classic and the improved passes
        // both draw ends: the shadows, particles and items count back from it.
        let base_quads = world_quads
            - oit_entity_quads
            - fluid_quads
            - world_text_quads
            - world_text_offset_quads
            - native_solid_quads
            - native_cutout_quads
            - native_cutout_mipped_quads
            - native_translucent_quads
            - dynamic_opaque_quads
            - dynamic_translucent_quads;
        let counts = QuadCounts {
            entity_quads,
            text_quads,
            crumbling_quads,
            translucent_crumbling_quads,
            water_mask_quads,
            swirl_quads,
            shadow_quads,
            translucent_particle_quads,
            translucent_item_quads,
            oit_entity_quads,
            fluid_quads,
            world_text_quads,
            world_text_offset_quads,
            native_solid_quads,
            native_cutout_quads,
            native_cutout_mipped_quads,
            native_translucent_quads,
            dynamic_opaque_quads,
            dynamic_translucent_quads,
            posed,
            world_quads,
            base_quads,
        };
        EntityBatch {
            particles_placed,
            particles_on_gpu,
            oit_world_text,
            stage_hand,
            scene_hand,
            weather_quads,
            counts,
        }
    }

    pub(super) fn collect_clouds(
        &mut self,
        frame: &Frame,
        encoder: &mut wgpu::CommandEncoder,
        projection: &Projection,
        walk: &Visibility,
        targets: &WorldTargets,
    ) -> RecordedResult<CloudDraws> {
        let pack_draws_clouds = projection.pack_post
            && self
                .pack_post
                .as_ref()
                .and_then(|p| p.1.as_ref())
                .is_some_and(|p| p.has_clouds());
        // A native mod replacing the clouds (`world_clouds`) draws them itself in the classic
        // pass below, so the vanilla mesh is not prepared or uploaded for it. Under the OIT
        // composite the hook is not called and the vanilla clouds stay, and a shader pack's
        // cloud program still draws the vanilla mesh.
        let mod_clouds =
            native_render::world_clouds_hooked() && !targets.oit_on && !pack_draws_clouds;
        let data = self
            .prepare_clouds(encoder, frame, &walk.view, mod_clouds, pack_draws_clouds)
            .ok_or(RecordFailure::NoRoom)?;
        Ok(CloudDraws {
            data,
            pack_draws_clouds,
            mod_clouds,
        })
    }
}
