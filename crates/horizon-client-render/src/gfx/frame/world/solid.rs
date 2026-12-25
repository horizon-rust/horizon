//! Select the solid pipelines and the spans each phase draws. Single, split, and
//! material depth-prepass paths need at most two ranges per phase.
use super::*;
use smallvec::{SmallVec, smallvec};

type SolidPass<'a, I> = (
    &'a wgpu::RenderPipeline,
    std::ops::Range<I>,
    std::ops::Range<I>,
);
type Layers<'a, I> = SmallVec<[SolidPass<'a, I>; 2]>;

/// The replay reads a second indirect buffer. Its ranges are still in full-list coordinates.
pub(super) enum SectionPhase<'a> {
    First,
    Replay { counts: &'a wgpu::Buffer, base: u32 },
}

impl Renderer {
    pub(super) fn flat_passes<'a>(
        &self,
        ctx: &Passes<'a>,
        flat: &'a flat::Flat,
    ) -> Layers<'a, usize> {
        let pack_flat = ctx.material.and_then(|m| m.flat);
        let pack_flat_msaa = ctx
            .material
            .filter(|_| ctx.msaa.is_some())
            .and_then(|m| m.msaa?.1.as_ref());
        // A material's depth pre-pass (`TerrainLayers::depth`): drawn over each solid draw
        // before the material's own pipeline, which then shades the nearest point alone.
        let solid_depth = ctx.material.and_then(|m| m.depth);
        let depth_msaa = solid_depth
            .and_then(|d| d.msaa)
            .filter(|_| ctx.msaa.is_some());
        let depth_flat = solid_depth.and_then(|d| match depth_msaa {
            Some((_, flat)) => flat.as_ref(),
            None => d.flat,
        });
        // Without a pack, on Metal, the opaque pass, then the cutout one
        // (terrain.wgsl's `opaque_quad`), each over phase 1's and phase 2's
        // calls with quads for it (phase 2's counted from its first).
        let [opaque, cutout, phase2_split] = flat.pass_calls;
        let phase2_split = phase2_split - flat.phase1_calls;
        let phase2_calls = flat.solid_calls - flat.phase1_calls;
        match pack_flat {
            Some(p) => match depth_flat {
                Some(depth) => smallvec![
                    (depth, 0..flat.phase1_calls, 0..phase2_calls),
                    (
                        pack_flat_msaa.unwrap_or(&p.0),
                        0..flat.phase1_calls,
                        0..phase2_calls,
                    ),
                ],
                None => smallvec![(
                    pack_flat_msaa.unwrap_or(&p.0),
                    0..flat.phase1_calls,
                    0..phase2_calls,
                )],
            },
            None if ctx.plan.draws.solid.split_solid => smallvec![
                (flat.solid_opaque.get(ctx.hdr), 0..opaque, 0..phase2_split),
                (
                    flat.solid_cutout.get(ctx.hdr),
                    cutout..flat.phase1_calls,
                    phase2_split..phase2_calls,
                ),
            ],
            None => smallvec![(
                flat.solid.antialiased(ctx.hdr, ctx.msaa.is_some()),
                0..flat.phase1_calls,
                0..phase2_calls,
            )],
        }
    }

    pub(super) fn section_passes<'a>(
        &'a self,
        ctx: &Passes<'a>,
        solid_pipeline: &'a wgpu::RenderPipeline,
    ) -> Layers<'a, u32> {
        let solid_depth = ctx.material.and_then(|m| m.depth);
        let depth_msaa = solid_depth
            .and_then(|d| d.msaa)
            .filter(|_| ctx.msaa.is_some());
        let depth_solid = solid_depth.map(|d| depth_msaa.map_or(d.solid, |(solid, _)| solid));
        // Without a native material, on Metal, the opaque pass, then the
        // cutout one (terrain.wgsl's `opaque_quad`), each over phase 1's
        // and phase 2's lists with quads for it. Lists laid out for a split
        // pack (`pack_split`) reach here when its flat tables found no room
        // (`Flat::prepare`): their groups go by part alone, so a fading section's
        // opaque quads sit in the first one, which the opaque pass would clip. Both
        // passes then go over all of phase 1 (a pack frame has no phase 2): the
        // two shaders keep complementary quads, so each still draws once.
        let (opaque, cutout) = metal_solid_bounds(
            ctx.plan.walk.pack_split,
            ctx.plan.draws.solid.opaque_end,
            ctx.plan.draws.solid.cutout_start,
            ctx.plan.draws.solid.phase1_draws,
        );
        match ctx.material {
            None if ctx.plan.draws.solid.split_solid => smallvec![
                (
                    self.solid_opaque.get(ctx.hdr),
                    0..opaque,
                    ctx.plan.draws.solid.phase1_draws..ctx.plan.draws.solid.phase2_cutout,
                ),
                (
                    self.solid_cutout.get(ctx.hdr),
                    cutout..ctx.plan.draws.solid.phase1_draws,
                    ctx.plan.draws.solid.phase2_cutout..ctx.plan.draws.solid.solid_draws,
                ),
            ],
            _ => match depth_solid {
                Some(depth) => smallvec![
                    (
                        depth,
                        0..ctx.plan.draws.solid.phase1_draws,
                        ctx.plan.draws.solid.phase1_draws..ctx.plan.draws.solid.solid_draws,
                    ),
                    (
                        solid_pipeline,
                        0..ctx.plan.draws.solid.phase1_draws,
                        ctx.plan.draws.solid.phase1_draws..ctx.plan.draws.solid.solid_draws,
                    ),
                ],
                None => smallvec![(
                    solid_pipeline,
                    0..ctx.plan.draws.solid.phase1_draws,
                    ctx.plan.draws.solid.phase1_draws..ctx.plan.draws.solid.solid_draws,
                )],
            },
        }
    }

    pub(super) fn draw_culled_phase(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        passes: &[SolidPass<'_, u32>],
        quads: Option<(&quad_cull::QuadCull, &flat::Flat)>,
        phase: SectionPhase<'_>,
        pulled: bool,
    ) {
        for (pipeline, first, second) in passes {
            pass.set_pipeline(pipeline);
            let (replay, indirect, base, draws) = match phase {
                SectionPhase::First => (false, &self.indirect, 0, first),
                SectionPhase::Replay { counts, base } => (true, counts, base, second),
            };
            if let Some((quads, flat)) = quads {
                quads.draw(pass, flat, replay, self.multi_draw_limit);
                pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
            } else {
                self.draw_sections_from(
                    pass,
                    indirect,
                    base,
                    draws.start,
                    draws.len() as u32,
                    pulled,
                );
            }
        }
    }

    pub(super) fn draw_gpu_phase(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        passes: &[SolidPass<'_, u32>],
        gpu: Option<&gpu_culling::GpuCulling>,
        phase: u64,
        draw_cpu: bool,
        pulled: bool,
    ) {
        let page_group = |page: u32| {
            pulled
                .then(|| self.flat.as_ref()?.page_group(page))
                .flatten()
        };
        for (pipeline, draws, _) in passes {
            pass.set_pipeline(pipeline);
            // GPU culling's draws first, all within the render distance.
            if let Some(gpu) = gpu {
                gpu.draw(
                    pass,
                    &self.arena,
                    page_group,
                    phase,
                    self.look_groups.as_ref(),
                );
                pass.set_vertex_buffer(1, self.instances.slice(..));
            }
            if draw_cpu {
                self.draw_sections_from(
                    pass,
                    &self.indirect,
                    0,
                    draws.start,
                    draws.len() as u32,
                    pulled,
                );
            }
        }
    }

    pub(super) fn draw_mesh_lods(
        &self,
        ctx: &Passes<'_>,
        pass: &mut pack_timing::CountedPass<'_>,
        timing: &mut Option<pack_timing::PassTiming>,
        solid_pipeline: &wgpu::RenderPipeline,
    ) {
        // Far-terrain LOD solid draws run once after the near-section mesh pass(es):
        // in two-phase Hi-Z frames this keeps LOD depth out of Phase 1's Hi-Z pyramid
        // (preventing false occlusion during near-section/LOD crossfades) while letting
        // early-Z reject LOD fragments behind all near terrain.
        let (lod_first, lod_cutout) = mesh_lod_solid_ranges(
            ctx.plan.draws.solid.split_solid,
            ctx.plan.draws.solid.opaque_end,
            ctx.plan.draws.solid.cutout_start,
            ctx.plan.draws.solid.solid_draws,
        );
        if !lod_first.is_empty() || !lod_cutout.is_empty() {
            pass.set_bind_group(0, &self.group, &[]);
            pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.set_vertex_buffer(1, self.instances.slice(..));
            pass.stage(timing.as_mut(), "lod solid terrain");
            if ctx.plan.draws.solid.split_solid {
                if !lod_first.is_empty() {
                    pass.set_pipeline(self.solid_opaque.get(ctx.hdr));
                    self.draw_solid_sections(
                        pass,
                        &self.indirect,
                        0,
                        lod_first.start,
                        lod_first.len() as u32,
                    );
                }
                if !lod_cutout.is_empty() {
                    pass.set_pipeline(self.solid_cutout.get(ctx.hdr));
                    self.draw_solid_sections(
                        pass,
                        &self.indirect,
                        0,
                        lod_cutout.start,
                        lod_cutout.len() as u32,
                    );
                }
            } else {
                pass.set_pipeline(solid_pipeline);
                self.draw_solid_sections(
                    pass,
                    &self.indirect,
                    0,
                    lod_first.start,
                    lod_first.len() as u32,
                );
            }
        }
        pass.set_bind_group(0, &self.group, &[]);
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
    }
}
