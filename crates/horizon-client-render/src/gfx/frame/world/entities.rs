//! Static and posed entities, features, outlines and debug runs inside the active world pass.

use super::*;

impl Renderer {
    pub(super) fn draw_static_entities(
        &self,
        ctx: &Passes<'_>,
        pass: &mut pack_timing::CountedPass<'_>,
        timing: &mut Option<pack_timing::PassTiming>,
    ) {
        if ctx.plan.static_entity_quads > 0 {
            pass.stage(timing.as_mut(), "static block entities");
            for (blended, pipeline) in [
                (false, &self.static_entities.pipeline),
                (true, &self.static_entities.text_pipeline),
            ] {
                let mut set = false;
                for section in ctx.frame.visible_static_block_entity_sections {
                    let Some(gpu) = self.static_entities.sections.get(section) else {
                        continue;
                    };
                    let quads = gpu.vertices / 4;
                    if quads == 0 || gpu.blended != blended {
                        continue;
                    }
                    if !set {
                        set = true;
                        external::set_entity_pipeline(
                            pass,
                            ctx.entity_stage.map(|stage| stage.for_retained(blended)),
                            pipeline,
                            true,
                            self.entity_quads.group(),
                        );
                        pass.set_bind_group(0, &self.entity_group, &[]);
                        pass.set_bind_group(1, &self.static_entities.group, &[]);
                        pass.set_index_buffer(
                            self.static_entities.indices.slice(..),
                            wgpu::IndexFormat::Uint32,
                        );
                    }
                    pass.set_vertex_buffer(0, gpu.buffer.slice(..));
                    pass.set_vertex_buffer(1, gpu.origin_buffer.slice(..));
                    pass.draw_indexed(0..quads * 6, 0, 0..1);
                }
            }
            pass.set_bind_group(0, &self.group, &[]);
        }
    }

    pub(super) fn draw_entity_batch(
        &self,
        ctx: &Passes<'_>,
        pass: &mut pack_timing::CountedPass<'_>,
        timing: &mut Option<pack_timing::PassTiming>,
        prepared: bool,
    ) {
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        if ctx.plan.batch.counts.entity_quads > 0 || prepared {
            pass.stage(timing.as_mut(), "entities");
            external::set_entity_pipeline(
                pass,
                ctx.entity_stage
                    .filter(|e| !prepared || e.surface.is_none()),
                &self.feature_pipelines.entity,
                false,
                self.entity_quads.group(),
            );
            pass.set_bind_group(0, &self.entity_group, &[]);
            pass.set_vertex_buffer(0, self.entity_buffer.slice(..));
            if self.prepared.draws.is_empty() {
                if let Some(models) = self.core_models.as_ref()
                    && ctx.entity_stage.is_none()
                    && !ctx.plan.pack_entities
                    && !ctx.plan.pack_skin
                    && !ctx.frame.title
                {
                    models.draw(pass, &self.feature_pipelines.entity, &self.entity_group);
                } else {
                    pass.draw_indexed(0..ctx.plan.batch.counts.entity_quads * 6, 0, 0..1);
                }
            } else {
                let core_models = (ctx.entity_stage.is_none()
                    && !ctx.plan.pack_entities
                    && !ctx.plan.pack_skin
                    && !ctx.frame.title)
                    .then_some(self.core_models.as_ref())
                    .flatten();
                prepared_model::draw_ordered(
                    pass,
                    &prepared_model::EntityRangePass {
                        pipeline: &self.feature_pipelines.entity,
                        group: &self.entity_group,
                        core_models,
                        vertices: &self.entity_buffer,
                        indices: &self.indices,
                        blocks: self.prepared.block_draws.as_ref(),
                        clipped: false,
                    },
                    self.prepared.models.as_ref(),
                    &self.prepared.instance_buffer,
                    &self.prepared.draws,
                    &self.prepared.ranges,
                );
            }
            pass.set_bind_group(0, &self.group, &[]);
            pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        }
    }

    pub(super) fn draw_opaque_features(
        &self,
        ctx: &Passes<'_>,
        pass: &mut pack_timing::CountedPass<'_>,
        timing: &mut Option<pack_timing::PassTiming>,
        additive_targets: &entity_batch::AdditiveTargets<'_>,
    ) {
        if ctx.entity_stage.is_some() {
            // The entity stage binds the frame's own group; a material stage that traces
            // draws translucent terrain with the scene's.
            ctx.bind(pass);
        }
        self.draw_features(
            pass,
            timing.as_mut(),
            ctx.frame,
            &ctx.plan.batch.counts,
            ctx.plan.targets.oit_on,
            ctx.entity_stage,
            &|pass| ctx.bind(pass),
        );
        if ctx.has_additive(false) {
            pass.stage(timing.as_mut(), "additive entities");
            additive_targets.draw(
                pass,
                ctx.frame.additive,
                false,
                ctx.plan.batch.counts.world_quads,
                false,
            );
        }
        if ctx.plan.scene.outline_edges > 0
            && !ctx.frame.outline_after_terrain
            && !ctx.world.pack_draws_outline
        {
            pass.stage(timing.as_mut(), "block outline");
            self.draw_outline(
                pass,
                ctx.plan.scene.outline_edges as u32,
                ctx.frame.outline_high_contrast,
            );
        }
        // DrawableGizmoPrimitives' opaque group writes depth, the translucent one does not.
        if ctx.plan.scene.debug_opaque > 0 {
            pass.stage(timing.as_mut(), "debug lines");
            pass.set_pipeline(&self.lines.opaque);
            pass.set_vertex_buffer(0, self.lines.buffer.slice(..));
            pass.draw(0..4, 0..ctx.plan.scene.debug_opaque);
        }
        if ctx.plan.scene.debug_depth > ctx.plan.scene.debug_opaque {
            pass.stage(timing.as_mut(), "debug lines");
            pass.set_pipeline(&self.lines.translucent);
            pass.set_vertex_buffer(0, self.lines.buffer.slice(..));
            pass.draw(
                0..4,
                ctx.plan.scene.debug_opaque..ctx.plan.scene.debug_depth,
            );
        }
        if ctx.plan.scene.debug_top > 0 {
            pass.stage(timing.as_mut(), "debug lines");
            pass.set_pipeline(&self.lines.on_top);
            pass.set_vertex_buffer(0, self.lines.buffer.slice(..));
            pass.draw(
                0..4,
                ctx.plan.scene.debug_depth..ctx.plan.scene.debug_depth + ctx.plan.scene.debug_top,
            );
        }
    }
}
