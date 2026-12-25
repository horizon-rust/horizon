//! Settle the terrain path, including layout, multi-draw, mesh shaders and GPU culling.

use super::*;

impl Setup<'_> {
    pub(super) fn select_terrain(
        &self,
        terrain: &TerrainProgram<'_>,
        candidates: TerrainCandidates,
        indirect_execution: bool,
        options: &RendererOptions<'_>,
    ) -> TerrainBackend {
        let TerrainCandidates {
            flat,
            cull,
            buffered,
            translucent,
            translucent_flipped,
        } = candidates;
        let Setup {
            device,
            adapter,
            info,
            queue,
            kept,
            parallel,
            frame,
            ..
        } = *self;
        let alpha_blend = wgpu::BlendState::ALPHA_BLENDING;
        let RendererOptions {
            settings,
            pack_starts_wide,
            translucent_batching,
            shader_pack,
            ..
        } = *options;
        let (mut flat, mut cull) = (flat, cull);
        // With flat draws' page groups the per-section solid draws read their vertices from
        // the page too (`Flat::page_group`), in either layout of the solid quads
        // (`mesher::packed`): only the origins stay a vertex buffer, at slot 1.
        // Quad culling's passes are made with the renderer, not by the first frame that culls:
        // compiling them then would be a hitch.
        let quad_hiz = cull
            .as_ref()
            .and_then(cull::Cull::hiz_read_layout)
            .filter(|_| quad_cull::wanted(info, device));
        let (solid, solid_opaque, solid_cutout, solid_mirror, flipped, quad_cull) = match &flat {
            Some(f) => {
                let pulled_layout = kept.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("Horizon terrain layout (pulled)"),
                    bind_group_layouts: &[Some(&terrain.bindings), Some(&f.draw_layout)],
                    ..Default::default()
                });
                let origins = [None, terrain.terrain_buffers[1].clone()];
                let section = |label: &str, vertex: &str, fragment: &str, cull| {
                    terrain.solid_in(&pulled_layout, label, vertex, fragment, &origins, cull)
                };
                let (back, front) = (wgpu::Face::Back, wgpu::Face::Front);
                together! { parallel;
                    let solid = section("Terrain solid", "vs_section", "fs_solid", back);
                    let solid_opaque = section(
                        "Terrain solid opaque",
                        "vs_section_opaque",
                        "fs_opaque",
                        back,
                    );
                    let solid_cutout = section(
                        "Terrain solid cutout",
                        "vs_section_cutout",
                        "fs_solid",
                        back,
                    );
                    let solid_mirror = terrain.pipeline_in(
                        &pulled_layout,
                        "Terrain solid (mirrored)",
                        "vs_section",
                        "fs_solid_mirror",
                        &origins,
                        wgpu::PrimitiveTopology::TriangleList,
                        Some(front),
                        true,
                        true,
                        None,
                    );
                    let flipped =
                        section("Terrain solid (flipped)", "vs_section", "fs_solid", front);
                    let quad_cull = quad_hiz.and_then(|hiz| {
                        quad_cull::QuadCull::new(device, &terrain_shader(), hiz)
                    });
                }
                (
                    solid,
                    solid_opaque,
                    solid_cutout,
                    solid_mirror,
                    flipped,
                    quad_cull,
                )
            }
            None => {
                let (solid, solid_opaque, solid_cutout, solid_mirror, flipped) =
                    buffered.unwrap_or_else(|| terrain.buffered_solids());
                (
                    solid,
                    solid_opaque,
                    solid_cutout,
                    solid_mirror,
                    flipped,
                    None,
                )
            }
        };
        // The solid quads in the compact layout where every pass reads it; the first world
        // frames settle it for the picked pack (`follow_terrain_layout`).
        let packed_on = packed_wanted(
            info.backend,
            cfg!(windows),
            std::env::var("HORIZON_PACKED_QUADS").ok().as_deref(),
        );
        let visbuf = flat
            .as_ref()
            .filter(|_| visbuffer::wanted(device))
            .map(|f| {
                log::info!(
                    "Horizon: solid terrain through a visibility buffer (HORIZON_VISBUFFER)"
                );
                visbuffer::Visbuffer::new(
                    device,
                    &terrain.bindings,
                    f,
                    (frame.format, frame.linear_light),
                    &terrain.sprite_constants,
                )
            });
        let terrain_encoding = terrain_layout::TerrainLayout::select(
            flat.is_some() && !pack_starts_wide && packed_on,
            visbuf.is_some(),
            Default::default(),
            false,
        );
        terrain_encoding.publish();
        let multi_draw = device
            .features()
            .contains(wgpu::Features::INDIRECT_FIRST_INSTANCE)
            && indirect_execution;
        let multi_draw_limit = native_multi_draw_limit(adapter, multi_draw);
        // Where flat page groups exist, translucent draws read their vertices or records
        // from the arena page, as the solid ones do (`vs_section`; also #18478, a GL driver
        // that read their vertex buffers wrong).
        let (translucent, translucent_flipped) = match &flat {
            Some(f) => {
                let layout = kept.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("Horizon terrain layout (pulled)"),
                    bind_group_layouts: &[Some(&terrain.bindings), Some(&f.draw_layout)],
                    ..Default::default()
                });
                let pulled = |label, cull| {
                    terrain.pipeline_in(
                        &layout,
                        label,
                        "vs_section",
                        "fs_translucent",
                        &[None, terrain.terrain_buffers[1].clone()],
                        wgpu::PrimitiveTopology::TriangleList,
                        Some(cull),
                        true,
                        true,
                        Some(alpha_blend),
                    )
                };
                (
                    pulled("Terrain translucent (pulled)", wgpu::Face::Back),
                    pulled("Terrain translucent flipped (pulled)", wgpu::Face::Front),
                )
            }
            None => (translucent, translucent_flipped),
        };
        let batchable = translucent_batchable(info, multi_draw);
        crate::graphics::offer_translucent_batching(batchable);
        crate::graphics::offer_flat_pipeline(flat.is_some());
        let translucent_batching = batchable && translucent_batching;
        // A new renderer runs no shader pack: the game loads the picked one on its
        // first world frame (`shader_pack`: the picked pack draws flat, a `shaders/`
        // pack or one of Horizon's own with `[shadow]`), and the frames before it, the
        // level loading screen's among them, keep the layout the sections upload in
        // (`draw_frame`). It starts as that pack's (`pack_starts_wide`: a `shaders/` pack
        // taken to draw terrain), so the pack loading keeps it.
        let (sorted_indices, translucent_arena) = arena::Arena::translucent_arenas(
            device,
            std::mem::size_of::<TerrainVertex>() as u64,
            flat.is_some(),
            translucent_split(translucent_batching, flat.is_some(), shader_pack, false),
            // Nor sections with looks (`terrain_looks`).
            false,
        );
        if let (Some(flat), Some(arena)) = (&mut flat, &translucent_arena) {
            flat.set_translucent_page_vertices(arena.page_vertices());
        }
        // Without indirect draws (OpenGL before 4.0 without indirect execution, or
        // before 4.2 + GL_ARB_shader_draw_parameters without indirect first instance)
        // even creating an indirect buffer fails; one draw per section reads
        // `draws` on the CPU instead.
        let indirect = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Section draws"),
            size: 1024 * 20,
            usage: if multi_draw {
                wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST
            } else {
                wgpu::BufferUsages::COPY_DST
            },
            mapped_at_creation: false,
        });
        let mesh_mode = surface_setup::mesh_shader::switch_with(settings.terrain_pipeline);
        let (mesh_terrain, auto_backend) = match flat.as_ref() {
            Some(f) => surface_setup::mesh_shader::MeshTerrain::new_autotuned(
                device,
                queue,
                info,
                &terrain.bindings,
                &f.draw_layout,
                Some(solid_opaque.get(false)),
                multi_draw,
                cull.as_mut(),
                (frame.format, frame.linear_light),
                &terrain.sprite_constants,
                self.hdr,
                mesh_mode,
            ),
            None => (None, None),
        };
        // `TerrainPipelineMode::Flat` draws every frame flat, unless `HORIZON_FLAT_DRAWS=0`.
        // The autotuner never does: flat costs more than it saves below `flat::MIN_SECTIONS`.
        if let Some(f) = &mut flat
            && settings.terrain_pipeline == crate::graphics::TerrainPipelineMode::Flat
            && std::env::var("HORIZON_FLAT_DRAWS").as_deref() != Ok("0")
        {
            f.min_sections = 0;
        }
        // Publish the effective backend Auto will actually route to after applying renderer constraints.
        if mesh_mode == surface_setup::mesh_shader::Switch::Auto {
            let effective_pick = if mesh_terrain.is_some() {
                crate::graphics::MeshPipelineAutoPick::Mesh
            } else if flat.as_ref().is_some_and(|f| f.min_sections == 0) {
                crate::graphics::MeshPipelineAutoPick::Flat
            } else {
                crate::graphics::MeshPipelineAutoPick::Mdi
            };
            crate::graphics::set_mesh_pipeline_auto_pick(effective_pick);
        } else if let Some(backend) = auto_backend {
            crate::graphics::set_mesh_pipeline_auto_pick(backend.auto_pick());
        }
        // Compute GPU Culling offer after Flat threshold selection so Flat
        // does not publish GPU Culling as available and conflict with flat_frame.
        let gpu_culling_offer = gpu_culling::offer(
            info,
            gpu_culling::supported(
                info,
                device.features(),
                adapter.get_downlevel_capabilities().flags,
                &device.limits(),
                multi_draw,
                flat.as_ref().map(|f| f.min_sections),
            ),
            flat.is_some(),
        );
        // Not again after the device was lost in one of its frames, until Horizon restarts.
        let gpu_culling_offer = if crate::graphics::gpu_culling_lost() {
            crate::graphics::GpuCullingOffer::DeviceLost
        } else {
            gpu_culling_offer
        };
        crate::graphics::offer_gpu_culling(gpu_culling_offer);
        crate::mesher::meshlet::pack_meshlets(mesh_terrain.is_some());
        TerrainBackend {
            solid,
            solid_opaque,
            solid_cutout,
            solid_mirror,
            quad_cull,
            translucent,
            flat,
            cull,
            visbuf,
            packed_on,
            terrain_encoding,
            multi_draw,
            multi_draw_limit,
            translucent_batching,
            sorted_indices,
            translucent_arena,
            indirect,
            mesh_terrain,
            gpu_culling_offer,
            flipped,
            translucent_flipped,
        }
    }
}
