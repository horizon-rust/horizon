//! World pass lifetime: start, solid depth, scene copy, entities, translucency and final layers.

use super::*;
mod chain;
mod entities;
mod finish;
mod sky;
mod solid;
mod translucent;

/// Shared attachments and bindings. Every live pass borrows its command encoder exclusively.
struct Passes<'a> {
    frame: &'a Frame<'a>,
    plan: &'a WorldPlan,
    world: &'a WorldOutput,
    group: &'a wgpu::BindGroup,
    world_view: &'a wgpu::TextureView,
    world_depth: &'a wgpu::TextureView,
    world_pixels: u64,
    keep_depth: bool,
    material: Option<external::TerrainLayers<'a>>,
    entity_stage: Option<external::EntityLayers<'a>>,
    surface: Option<&'a wgpu::TextureView>,
    albedo: Option<&'a wgpu::TextureView>,
    translucent_surface: Option<&'a wgpu::TextureView>,
    msaa: Option<&'a msaa::Passes>,
    hdr: bool,
    scene_depth: bool,
    quads_culled: bool,
    vis_frame: bool,
    cull: Option<&'a cull::Cull>,
    mod_celestial_vertices: u32,
}

impl Passes<'_> {
    fn has_additive(&self, after_terrain: bool) -> bool {
        self.plan.vertices.additive_quads > 0
            && !self.plan.targets.oit_on
            && entity_batch::has_additive_runs(self.frame.additive, after_terrain)
    }

    fn bind(&self, pass: &mut wgpu::RenderPass<'_>) {
        if let Some(material) = self.material {
            material.bind(pass);
        }
    }

    fn terrain_pass<'e>(
        &self,
        encoder: &'e mut wgpu::CommandEncoder,
        surface: &wgpu::TextureView,
        albedo: Option<&wgpu::TextureView>,
        clear_surface: bool,
        clear_albedo: bool,
        timing: Option<&mut pack_timing::PassTiming>,
        name: &'static str,
    ) -> pack_timing::CountedPass<'e> {
        let writes = timing.and_then(|t| t.writes(name));
        let mut pass = surface_pass(
            encoder,
            self.world_view,
            surface,
            albedo,
            self.world_depth,
            clear_surface,
            clear_albedo,
            writes,
        );
        pass.set_bind_group(0, self.group, &[]);
        self.bind(&mut pass);
        pack_timing::CountedPass::plain(pass)
    }

    /// The occlusion test's pipeline draws into the world's colour alone.
    fn plain_pass<'e>(
        &self,
        encoder: &'e mut wgpu::CommandEncoder,
    ) -> pack_timing::CountedPass<'e> {
        let mut pass = after_culling_pass(encoder, self.world_view, self.world_depth, true, None);
        pass.set_bind_group(0, self.group, &[]);
        self.bind(&mut pass);
        pack_timing::CountedPass::plain(pass)
    }

    fn resume<'e>(
        &self,
        encoder: &'e mut wgpu::CommandEncoder,
        timing: Option<&mut pack_timing::PassTiming>,
        name: &str,
    ) -> pack_timing::CountedPass<'e> {
        let mut pass = world_pass_after_culling(
            encoder,
            self.world_view,
            self.world_depth,
            self.keep_depth,
            timing,
            name,
            self.world_pixels,
        );
        pass.set_bind_group(0, self.group, &[]);
        self.bind(&mut pass);
        pass
    }

    fn after_culling<'e>(
        &self,
        encoder: &'e mut wgpu::CommandEncoder,
        timing: Option<&mut pack_timing::PassTiming>,
    ) -> pack_timing::CountedPass<'e> {
        let Some(surface) = self.surface else {
            return self.resume(encoder, timing, "World after culling");
        };
        let mut pass = self.terrain_pass(
            encoder,
            surface,
            self.albedo,
            false,
            false,
            timing,
            "World after culling",
        );
        pass.set_bind_group(0, self.group, &[]);
        self.bind(&mut pass);
        pass
    }
}

/// The attachment views outlive setup. All other setup borrows end before the
/// first pass, leaving depth capture and the timer available between passes.
struct Targets<'a> {
    window_depth: Option<&'a wgpu::TextureView>,
    group: &'a wgpu::BindGroup,
    msaa: Option<&'a msaa::Passes>,
    cull: Option<&'a cull::Cull>,
    material: Option<external::TerrainLayers<'a>>,
    entity_stage: Option<external::EntityLayers<'a>>,
}

struct Preparation<'a> {
    device: &'a wgpu::Device,
    uploads: &'a mut upload::Uploads,
    arena: &'a mut arena::Arena,
    flat: Option<&'a flat::Flat>,
    mesh: Option<&'a surface_setup::mesh_shader::MeshTerrain>,
    visbuf: Option<&'a mut visbuffer::Visbuffer>,
    quads: Option<&'a mut quad_cull::QuadCull>,
    sky: Option<&'a mut mod_celestial::Layer>,
    draws: &'a [[u32; 5]],
    pages: &'a [(u32, Option<u32>)],
    instances: &'a wgpu::Buffer,
    globals: &'a wgpu::Buffer,
    primitives: &'a world_primitives::WorldPrimitives,
    timing: Option<&'a mut pack_timing::PassTiming>,
    hdr: bool,
    no_lods: bool,
    replaces_sky: bool,
}

impl Preparation<'_> {
    fn prepare<'a>(
        mut self,
        frame: &'a Frame<'a>,
        plan: &'a WorldPlan,
        world: &'a WorldOutput,
        encoder: &mut wgpu::CommandEncoder,
        targets: Targets<'a>,
    ) -> Passes<'a> {
        let (world_view, world_depth) = match &plan.targets.scaled {
            Some((color, depth)) => (color, depth),
            None => (
                &world.view_target,
                targets.window_depth.expect(WINDOW_DEPTH),
            ),
        };
        let cull = targets
            .cull
            .filter(|_| plan.draws.solid.culling && plan.draws.solid.solid_draws > 0);
        let Targets {
            material,
            entity_stage,
            msaa,
            ..
        } = targets;
        let hdr = self.hdr;
        // A material stage's translucent pass reads a copy of the depth the solid terrain
        // left: it is stored across the pass that ends before the copy.
        // So does a mod pipeline that reads the scene depth: its copy is taken where
        // `AfterOpaqueBlocks` draws.
        let scene_depth = plan.scene.world_primitives
            && !world.pack_draws_terrain
            && self.primitives.pipelines.wants_scene_depth();
        let keep_depth = world.keep_depth || material.is_some() || plan.walk.msaa_on || scene_depth;
        // A pack's solid terrain that calls `set_surface` also writes the surface target, in
        // passes of its own between the sky and everything else.
        let surface = material
            .and_then(|m| m.surface)
            .filter(|_| !world.pack_draws_terrain);
        // `[material] surface_albedo`: the target the solid draws write beside the surface.
        let albedo = material
            .and_then(|m| m.albedo)
            .filter(|_| !world.pack_draws_terrain);
        // `[material] translucent_surface`: the target the translucent draws write beside the
        // world's colour, in passes of their own around them. A pack's material never meets
        // OIT: `improved_transparency_runs` is off while an executor (any native pack) runs.
        let translucent_surface = material
            .and_then(|m| m.translucent_surface)
            .filter(|_| !world.pack_draws_terrain);
        let vis_frame = self.fit_visibility(frame, plan, world, world_depth, material.is_some());
        let mod_celestial_vertices = self.prepare_celestial(encoder, frame, plan, world);
        let quads_culled = self.prepare_quads(
            encoder,
            plan,
            world,
            world_depth,
            material.is_some(),
            targets.cull,
        );
        let world_pixels = pixel_count(world_depth);
        Passes {
            frame,
            plan,
            world,
            group: targets.group,
            world_view,
            world_depth,
            world_pixels,
            keep_depth,
            material,
            entity_stage,
            surface,
            albedo,
            translucent_surface,
            msaa,
            hdr,
            scene_depth,
            quads_culled,
            vis_frame,
            cull,
            mod_celestial_vertices,
        }
    }

    fn fit_visibility(
        &mut self,
        frame: &Frame,
        plan: &WorldPlan,
        world: &WorldOutput,
        world_depth: &wgpu::TextureView,
        material: bool,
    ) -> bool {
        // Solid terrain through the visibility buffer (`visbuffer`): flat frames without a
        // pack drawing terrain, a material stage, a surface target or a shadow pass.
        let mut vis_frame = (plan.terrain.flat_frame || plan.draws.solid.mesh_frame)
            && mesh_vis_frame_allowed(plan.draws.solid.mesh_frame, self.no_lods)
            && !plan.walk.msaa_on
            && !frame.title
            && !plan.walk.pack_terrain
            && !world.pack_draws_terrain
            && !material
            && plan.walk.shadow_view.is_none()
            && self
                .arena
                .page_buffers()
                .all(|(page, _)| page < visbuffer::MAX_PAGES)
            && self.visbuf.is_some();
        if vis_frame && let (Some(vis), Some(flat)) = (self.visbuf.as_deref_mut(), self.flat) {
            let depth = world_depth.texture();
            // Without the room for its IDs (#13624) solid terrain draws as without it.
            vis_frame = if plan.draws.solid.mesh_frame
                && let Some(mesh_terrain) = self.mesh
            {
                vis.fit_pages(
                    self.device,
                    [depth.width(), depth.height()],
                    mesh_terrain.active_pages(),
                )
            } else {
                vis.fit(self.device, [depth.width(), depth.height()], flat)
            };
        }
        vis_frame
    }

    fn prepare_celestial(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        frame: &Frame,
        plan: &WorldPlan,
        world: &WorldOutput,
    ) -> u32 {
        // Gather geometry only at the main sky pass's admission point. The pack ownership is
        // known now, and the upload must be encoded before opening the pass that reads it.
        if let Some(layer) = self.sky.as_deref_mut()
            && !frame.title
            && plan.projection.sky_visible
            && frame.skybox
            && !frame.end_sky
            && plan.scene.pack_sky_visibility.sky
            && !plan.scene.pack_draws_sky
            && !world.pack_draws_celestial
            && !world.native_sky_pass
            && !self.replaces_sky
        {
            layer.prepare(
                self.device,
                self.uploads,
                encoder,
                plan.projection.jittered,
                frame.sky.star_angle,
            )
        } else {
            0
        }
    }

    fn prepare_quads(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        plan: &WorldPlan,
        world: &WorldOutput,
        world_depth: &wgpu::TextureView,
        material: bool,
        cull: Option<&cull::Cull>,
    ) -> bool {
        // Per-quad culling of the solid draws, where the frame's test reads a depth pyramid
        // and the solid pass is the usual one.
        let listed: u64 = self.draws[..plan.draws.solid.solid_draws as usize]
            .iter()
            .map(|d| u64::from(d[0] / 6))
            .sum();
        let mut quads_culled = false;
        if let Some(quads) = self.quads.as_deref_mut()
            && quads.gate.listed(listed)
            && plan.draws.solid.culling
            && !plan.terrain.flat_frame
            && !plan.draws.solid.mesh_frame
            && plan.walk.mirror.is_none()
            && !plan.draws.solid.split_solid
            && !world.pack_draws_terrain
            && !material
            && self.visbuf.is_none()
            && plan.draws.solid.solid_draws > 0
            && let Some(cull) = cull
            && let Some(hiz) = cull.hiz_read_group()
        {
            let depth = world_depth.texture();
            quads_culled = quads.prepare(
                self.device,
                self.uploads,
                encoder,
                self.arena,
                quad_cull::Lists {
                    draws: &self.draws[..plan.draws.solid.solid_draws as usize],
                    pages: &self.pages[..plan.draws.solid.solid_draws as usize],
                    phase1: plan.draws.solid.phase1_draws as usize,
                    sections: plan.walk.visible.len(),
                    section_draws: &cull.phase2,
                    origins: self.instances,
                    globals: self.globals,
                    size: [depth.width(), depth.height()],
                    hiz,
                },
                self.timing.as_deref_mut(),
            );
        }
        if let Some(quads) = self.quads.as_deref_mut() {
            quads.end_frame(quads_culled);
        }
        quads_culled
    }
}

/// The sky retains the world colour while solids write IDs and depth. Resolve
/// into it after both ID phases, without retaining a borrow of the ID target.
struct VisibilityBuffer<'a> {
    vis: &'a mut visbuffer::Visbuffer,
    flat: &'a flat::Flat,
    mesh: Option<&'a surface_setup::mesh_shader::MeshTerrain>,
    arena: &'a arena::Arena,
    translucent: Option<&'a arena::Arena>,
    cull: Option<&'a cull::Cull>,
    device: &'a wgpu::Device,
}

impl VisibilityBuffer<'_> {
    fn record(
        self,
        encoder: &mut wgpu::CommandEncoder,
        ctx: &Passes<'_>,
        timing: &mut Option<pack_timing::PassTiming>,
    ) {
        let Self {
            vis,
            flat,
            mesh,
            arena,
            translucent,
            cull: all_culls,
            device,
        } = self;
        let Passes {
            world_view,
            world_depth,
            group,
            plan,
            cull,
            ..
        } = *ctx;
        let mut ids = vis.id_pass(encoder, world_depth, true, timing.as_mut());
        ids.set_bind_group(0, group, &[]);
        let mesh_pages = if plan.draws.solid.mesh_frame {
            let mesh_terrain = mesh.expect("a mesh shader frame");
            mesh_terrain.draw_vis_ids(&mut ids, flat);
            Some(mesh_terrain.active_pages())
        } else {
            let vertices = flat_vertices(arena, translucent);
            vis.draw_ids(&mut ids, flat, vertices);
            None
        };
        drop(ids);
        if plan.draws.solid.mesh_frame && plan.terrain.mesh_occluding {
            if let Some(cull) = all_culls {
                cull.build_hiz(encoder, timing.as_mut());
                if let Some(hiz) = cull.hiz_read_group() {
                    let mesh_terrain = mesh.expect("a mesh shader frame");
                    mesh_terrain.run_phase2_hiz(encoder, flat, hiz, timing.as_mut());

                    let mut ids = vis.id_pass(encoder, world_depth, false, timing.as_mut());
                    ids.set_bind_group(0, group, &[]);
                    mesh_terrain.draw_vis_ids(&mut ids, flat);
                }
            }
        } else if let Some(cull) = cull {
            if cull.early() {
                // The test's pipeline draws into the world's colour.
                let mut test = ctx.plain_pass(encoder);
                cull.test(&mut test);
            }
            cull.test_pass(encoder, timing.as_mut());
            let vertices = flat_vertices(arena, translucent);
            flat.flatten_phase2(encoder, timing.as_mut());
            let mut ids = vis.id_pass(encoder, world_depth, false, timing.as_mut());
            ids.set_bind_group(0, group, &[]);
            vis.draw_ids_phase2(&mut ids, flat, vertices);
        }

        if let Some(pages) = mesh_pages {
            vis.resolve_pages(
                device,
                encoder,
                world_view,
                group,
                flat,
                arena,
                pages,
                timing.as_mut(),
            );
        } else {
            vis.resolve(
                device,
                encoder,
                world_view,
                group,
                flat,
                arena,
                timing.as_mut(),
            );
        }
    }
}
