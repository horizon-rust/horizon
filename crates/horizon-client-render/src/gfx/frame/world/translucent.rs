//! Order-independent transparency, including its empty-frame fast path, and the classic fallback.

use super::*;

pub(super) struct Layers {
    terrain: bool,
    features: bool,
    weather: bool,
}

impl Passes<'_> {
    pub(super) fn oit_layers(&self, flat: Option<&flat::Flat>) -> Option<Layers> {
        let has_oit_terrain = flat.map_or(self.plan.draws.translucent_draws > 0, |f| {
            !f.translucent_calls().is_empty()
        });
        let has_oit_features = oit::FeatureCounts {
            text_quads: self.plan.batch.counts.text_quads
                + if self.plan.batch.oit_world_text {
                    self.plan.batch.counts.world_text_quads
                        + self.plan.batch.counts.world_text_offset_quads
                } else {
                    0
                },
            crumbling_quads: if self.plan.projection.hdr_gain {
                0
            } else {
                self.plan.batch.counts.translucent_crumbling_quads
            },
            swirl_quads: self.plan.batch.counts.swirl_quads,
            shadow_quads: self.plan.batch.counts.shadow_quads,
            particle_quads: self.plan.batch.counts.translucent_particle_quads,
            item_quads: self.plan.batch.counts.translucent_item_quads,
            entity_quads: self.plan.batch.counts.oit_entity_quads,
            additive_quads: self.plan.vertices.additive_quads,
            lightning_bolts: !self.frame.lightning.bolts.is_empty(),
            world_border: self
                .frame
                .border
                .as_ref()
                .is_some_and(|b| !self.frame.title && !b.sides.is_empty()),
        }
        .any();
        let has_oit_weather = self.plan.batch.weather_quads > 0;
        (has_oit_terrain || has_oit_features || has_oit_weather || self.plan.clouds.draw_oit())
            .then_some(Layers {
                terrain: has_oit_terrain,
                features: has_oit_features,
                weather: has_oit_weather,
            })
    }
}

impl Renderer {
    pub(super) fn record_oit<'e>(
        &self,
        encoder: &'e mut wgpu::CommandEncoder,
        ctx: &Passes<'_>,
        flat: Option<&flat::Flat>,
        oit: &oit::Oit,
        layers: Layers,
        timing: &mut Option<pack_timing::PassTiming>,
    ) -> pack_timing::CountedPass<'e> {
        // LevelRenderer.executeOitWaterMask and CloudRenderer.renderOit.
        let mask = |pass: &mut wgpu::RenderPass<'_>| {
            self.draw_oit_water_mask(pass, &ctx.plan.batch.counts);
        };
        let clouds = |pass: &mut wgpu::RenderPass<'_>, pipeline: &wgpu::RenderPipeline| {
            self.draw_oit_clouds(
                pass,
                pipeline,
                ctx.plan.clouds.data.quads,
                ctx.plan.clouds.ranges(),
            );
        };
        // "Features, World Border, Weather": what follows the opaque
        // world in the classic pass, one stage at a time.
        let features = |pass: &mut wgpu::RenderPass<'_>, stage: oit::Stage| {
            self.draw_oit_features(
                pass,
                stage,
                oit,
                ctx.frame,
                &ctx.plan.batch.counts,
                ctx.plan.vertices.additive_quads,
                ctx.plan.batch.oit_world_text,
                ctx.plan.projection.hdr_gain,
            );
        };
        let weather = |pass: &mut wgpu::RenderPass<'_>, stage: oit::Stage| {
            pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
            self.weather.draw_with(
                pass,
                &oit.features().weather[stage as usize],
                &self.entity_group,
            );
        };
        let extras = oit::Extras {
            water_mask: (ctx.plan.batch.counts.water_mask_quads > 0).then_some(&mask as _),
            clouds: ctx.plan.clouds.draw_oit().then_some(&clouds as _),
            features: layers.features.then_some(&features as _),
            weather: layers.weather.then_some(&weather as _),
        };
        oit.run_stages(
            encoder,
            ctx.world_view,
            ctx.world_depth,
            layers.terrain,
            ctx.plan.draws.any_opaque_translucent
                || layers.features
                || layers.weather
                || (ctx.plan.clouds.draw_oit() && ctx.plan.clouds.data.alpha > 0.99),
            &|pass, stage| {
                pass.set_bind_group(0, &self.group, &[]);
                // Flat section draws take the flat pipelines.
                if let Some((flat, pipeline)) = flat.zip(oit.flat(stage)) {
                    pass.set_pipeline(pipeline);
                    flat.draw(
                        pass,
                        flat.translucent_calls(),
                        flat_vertices(&self.arena, self.translucent_arena.as_ref()),
                    );
                    return;
                }
                pass.set_pipeline(oit.terrain(stage));
                pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.set_vertex_buffer(1, self.instances.slice(..));
                self.draw_sections_from(
                    pass,
                    &self.indirect,
                    0,
                    ctx.plan.draws.solid.solid_draws,
                    ctx.plan.draws.translucent_draws,
                    self.translucent_pulled(),
                );
            },
            &extras,
            timing.as_mut(),
        );
        let mut pass = world_pass_after_culling(
            encoder,
            ctx.world_view,
            ctx.world_depth,
            true,
            timing.as_mut(),
            "OIT composite",
            ctx.world_pixels,
        );
        pass.stage(timing.as_mut(), "OIT composite");
        oit.draw_composite(&mut pass);
        pass.split(timing.as_mut(), "after OIT");
        pass
    }

    pub(super) fn draw_translucent_lists(
        &self,
        ctx: &Passes<'_>,
        pass: &mut pack_timing::CountedPass<'_>,
        flat: Option<&flat::Flat>,
        timing: &mut Option<pack_timing::PassTiming>,
    ) {
        let pack_flat = ctx.material.and_then(|m| m.flat);
        let translucent_pipeline = ctx.material.map_or(&self.translucent, |m| m.translucent);
        match flat {
            Some(flat) => {
                pass.split(timing.as_mut(), "translucent terrain");
                pass.stage(timing.as_mut(), "translucent terrain");
                pass.set_pipeline(pack_flat.map_or(&flat.translucent, |p| &p.1));
                flat.draw(
                    pass,
                    flat.translucent_calls(),
                    flat_vertices(&self.arena, self.translucent_arena.as_ref()),
                );
                pass.set_bind_group(0, &self.group, &[]);
                pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.split(timing.as_mut(), "after translucent");
            }
            None => {
                pass.split(timing.as_mut(), "translucent terrain");
                pass.stage(timing.as_mut(), "translucent terrain");
                pass.set_pipeline(translucent_pipeline);
                pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.set_vertex_buffer(1, self.instances.slice(..));
                self.draw_sections_from(
                    pass,
                    &self.indirect,
                    0,
                    ctx.plan.draws.solid.solid_draws,
                    ctx.plan.draws.translucent_draws,
                    // A shader pack's own translucent pipeline takes the vertex buffer.
                    ctx.material.is_none() && self.translucent_pulled(),
                );
                pass.split(timing.as_mut(), "after translucent");
            }
        }
    }
}
