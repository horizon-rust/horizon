//! World preparation and the values returned to presentation.
use super::*;

impl Renderer {
    pub(super) fn record_world(
        &mut self,
        frame: &Frame,
        work: &mut Recording,
        output: &output::EffectiveOutput,
    ) -> RecordedResult<Recorded> {
        let plan = self.prepare_world(frame, work, output)?;
        let world = self.start_world(frame, work, output, &plan);
        self.record_world_passes(frame, work, &plan, &world);
        let Composition { overlay, fg_made } = self.compose_world(frame, work, &plan, &world)?;
        Ok(Recorded {
            overlay,
            view_target: world.view_target,
            fg_made,
            world: Some(DrawnWorld {
                visible: plan.walk.visible,
                visible_lods: plan.walk.visible_lods,
                shadow_lods: plan.walk.shadow_lods,
                shadow_visible: plan.walk.shadow_visible,
                culling: plan.draws.solid.culling,
                gpu_stats: plan
                    .walk
                    .gpu_frame
                    .then_some((plan.walk.serial, plan.terrain.cpu)),
            }),
        })
    }

    fn prepare_world(
        &mut self,
        frame: &Frame,
        work: &mut Recording,
        output: &output::EffectiveOutput,
    ) -> RecordedResult<WorldPlan> {
        let projection = self.project_frame(frame, work, output);
        let walk = self.collect_visibility(frame, &mut work.encoder, &projection, output);
        self.animate_visible_layers(frame, &mut work.encoder, &walk);
        let origins = self.upload_origins(frame, work, &projection, &walk)?;
        let mut draws = self.list_terrain(frame, work, &projection, &walk, &origins);

        let scene = self.upload_scene_inputs(frame, &mut work.encoder, &projection)?;
        let source = self.route_entities(frame, &mut work.encoder);
        let targets = self.choose_world_targets(frame, work, &projection, &walk, &scene);
        let batch = self.batch_entities(frame, work, &projection, &source, &targets);
        let clouds = self.collect_clouds(frame, &mut work.encoder, &projection, &walk, &targets)?;
        let vertices = self.upload_entity_vertices(
            frame,
            work,
            &projection,
            &scene,
            &source,
            &targets,
            &batch,
        )?;
        let static_entity_quads = self.upload_models(
            frame,
            &mut work.encoder,
            &source,
            &targets,
            &batch,
            &vertices,
        )?;
        let sky = self.upload_sky(frame, &mut work.encoder, &projection, &walk, &scene);
        self.prepare_quad_indices(frame, &mut work.encoder, &batch, &vertices, &clouds)?;
        self.upload_overlays(frame, work, &projection, &scene, &batch, &draws)?;
        let terrain = self.upload_terrain(
            frame,
            &mut work.encoder,
            &projection,
            &walk,
            &origins,
            &targets,
            &mut draws,
        )?;
        Ok(WorldPlan {
            projection,
            walk,
            draws,
            scene,
            targets,
            batch,
            clouds,
            vertices,
            static_entity_quads,
            pack_skin: source.pack_skin,
            pack_entities: source.pack_entities,
            sky,
            terrain,
        })
    }
}
