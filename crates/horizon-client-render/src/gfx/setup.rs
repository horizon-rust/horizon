//! Build a renderer in dependency order. Only the completed renderer keeps the new
//! sprite-array count. On failure the previous renderer remains usable.

use super::*;

mod display;
mod entities;
mod overlays;
mod program;
mod terrain;
mod textures;

struct DisplayPlan {
    config: wgpu::SurfaceConfiguration,
    present_modes: Vec<wgpu::PresentMode>,
    offscreen: Option<wgpu::Texture>,
    frame_gen_supported: bool,
    hdr_driver: Option<String>,
    output_caps: output::OutputCapabilities,
    frame: FrameConfiguration,
    max_side: u32,
    suspended: bool,
}

/// Shared borrowed inputs. The error-scope and array-count guards stay with `Renderer::new`.
struct Setup<'a> {
    device: &'a wgpu::Device,
    adapter: &'a wgpu::Adapter,
    info: &'a wgpu::AdapterInfo,
    queue: &'a wgpu::Queue,
    kept: &'a reuse::On<'a>,
    frame: &'a FrameConfiguration,
    parallel: bool,
    hdr: bool,
    msaa: bool,
    split: u32,
}

type BufferedSolids = (
    SolidPipeline,
    SolidPipeline,
    SolidPipeline,
    wgpu::RenderPipeline,
    SolidPipeline,
);

struct TerrainProgram<'a> {
    setup: &'a Setup<'a>,
    shader: wgpu::ShaderModule,
    layout: wgpu::PipelineLayout,
    bindings: wgpu::BindGroupLayout,
    terrain_buffers: [Option<wgpu::VertexBufferLayout<'static>>; 2],
    sprite_constants: [(&'static str, f64); 2],
    plain_constants: [(&'static str, f64); 3],
    sprite_arrays: u32,
}

struct PreparedBindings {
    bindings: WorldBindings,
    prepared_atlas: Option<wgpu::Texture>,
    forcefield_mips: (Vec<u8>, u32),
}

/// Pipeline candidates; either the flat or the buffered terrain family survives selection.
struct TerrainCandidates {
    flat: Option<flat::Flat>,
    cull: Option<cull::Cull>,
    buffered: Option<BufferedSolids>,
    translucent: wgpu::RenderPipeline,
    translucent_flipped: wgpu::RenderPipeline,
}
struct ScenePipelines {
    fluid_pipeline: wgpu::RenderPipeline,
    terrain_model_pipelines: [wgpu::RenderPipeline; 4],
    buffered: Option<BufferedSolids>,
    translucent_flipped: wgpu::RenderPipeline,
    translucent: wgpu::RenderPipeline,
    sky: wgpu::RenderPipeline,
    sky_base: wgpu::RenderPipeline,
    sky_base_after_solid: wgpu::RenderPipeline,
    sunrise_pipeline: wgpu::RenderPipeline,
    sunrise_after_solid: wgpu::RenderPipeline,
    dark_disc: wgpu::RenderPipeline,
    dark_disc_after_solid: wgpu::RenderPipeline,
    depth_reset: wgpu::RenderPipeline,
    lines: wgpu::RenderPipeline,
    lines_secondary: wgpu::RenderPipeline,
    debug_lines_opaque: wgpu::RenderPipeline,
    debug_lines: wgpu::RenderPipeline,
    debug_lines_on_top: wgpu::RenderPipeline,
    debug_crosshair: Option<wgpu::RenderPipeline>,
    overlay_crosshair: Option<wgpu::RenderPipeline>,
    emission_stats: hdr_stats::EmissionStats,
    entity_skin: Option<entity_skin::EntitySkin>,
    particle_expand: Option<particle_expand::ParticleExpand>,
    world_post: world_post::Post,
    stars: stars::Stars,
    custom_sky: custom_sky::CustomSky,
    panorama: panorama::Panorama,
    world_primitives: world_primitives::WorldPrimitives,
    flat_wanted: bool,
    compute: bool,
}

struct WorldBindings {
    globals: wgpu::Buffer,
    hand_globals: wgpu::Buffer,
    celestial_after_solid_globals: wgpu::Buffer,
    crosshair_globals: wgpu::Buffer,
    mirror_globals: wgpu::Buffer,
    sprite_textures: Vec<wgpu::Texture>,
    mip_levels: u32,
    pbr_maps: Option<Vec<[wgpu::Texture; 2]>>,
    sprite_unused: wgpu::TextureView,
    sprite_views: Vec<wgpu::TextureView>,
    sprite_sampler: wgpu::Sampler,
    sprite_nearest: wgpu::Sampler,
    lightmap: wgpu::Texture,
    lightmap_view: wgpu::TextureView,
    lightmap_sampler: wgpu::Sampler,
    group: wgpu::BindGroup,
    fluid_sampler: wgpu::Sampler,
    fluid_group: wgpu::BindGroup,
    terrain_model_sampler: wgpu::Sampler,
    terrain_model_group: wgpu::BindGroup,
    crosshair_group: wgpu::BindGroup,
    mirror_group: wgpu::BindGroup,
    index_quads: u32,
    indices: wgpu::Buffer,
    instance_capacity: u64,
    instances: wgpu::Buffer,
    prepared_instance_buffer: wgpu::Buffer,
    prepared_instance_capacity: u64,
    outline: wgpu::Buffer,
    debug_line_buffer: wgpu::Buffer,
    animated: TerrainAnimations,
}

struct EntityAtlas {
    atlas: wgpu::Texture,
    atlas_view: wgpu::TextureView,
    glint_view: wgpu::TextureView,
    glint_armor_view: wgpu::TextureView,
    glint_sampler: wgpu::Sampler,
}

struct EntityLayouts {
    entity_bindings: wgpu::BindGroupLayout,
    entity_group: wgpu::BindGroup,
    static_entity_group: wgpu::BindGroup,
    static_entity_transform: wgpu::Buffer,
    hand_group: wgpu::BindGroup,
    celestial_after_solid_group: wgpu::BindGroup,
    cloud_bindings: wgpu::BindGroupLayout,
    cloud_uniform: wgpu::Buffer,
    cloud_group: wgpu::BindGroup,
    cloud_instances: wgpu::Buffer,
    entity_shader: wgpu::ShaderModule,
    static_entity_shader: wgpu::ShaderModule,
    entity_layout: wgpu::PipelineLayout,
    static_entity_layout: wgpu::PipelineLayout,
    cloud_layout: wgpu::PipelineLayout,
}

struct EntityPasses {
    hud: HudRenderer,
    weather: weather::Weather,
    cloud_pipeline: wgpu::RenderPipeline,
    static_entity_pipeline: wgpu::RenderPipeline,
    static_text_pipeline: wgpu::RenderPipeline,
    celestial: celestial::Celestial,
    celestial_after_solid: celestial::Celestial,
    entity_outline: entity_outline::EntityOutline,
    feature_pipelines: FeaturePipelines,
}

struct OverlayBuffers {
    border_uniform: wgpu::Buffer,
    border_vertices: wgpu::Buffer,
    screen_capacity: u64,
    screen_buffer: wgpu::Buffer,
    celestial_buffer: wgpu::Buffer,
    sunrise_buffer: wgpu::Buffer,
    entity_capacity: u64,
    entity_buffer: wgpu::Buffer,
    static_entity_index_quads: u32,
    static_entity_indices: wgpu::Buffer,
    border_layout: wgpu::PipelineLayout,
    border_shader: wgpu::ShaderModule,
    screen_shader: wgpu::ShaderModule,
    border_group: wgpu::BindGroup,
}

struct TargetPipelines {
    border_pipeline: wgpu::RenderPipeline,
    screen_pipelines: [wgpu::RenderPipeline; 8],
    flat: Option<flat::Flat>,
    cull: Option<cull::Cull>,
    arena: arena::Arena,
    cull_non_hiz_override: bool,
    indirect_execution: bool,
}

struct TerrainBackend {
    solid: SolidPipeline,
    solid_opaque: SolidPipeline,
    solid_cutout: SolidPipeline,
    solid_mirror: wgpu::RenderPipeline,
    quad_cull: Option<quad_cull::QuadCull>,
    translucent: wgpu::RenderPipeline,
    flat: Option<flat::Flat>,
    cull: Option<cull::Cull>,
    visbuf: Option<visbuffer::Visbuffer>,
    packed_on: bool,
    terrain_encoding: terrain_layout::TerrainLayout,
    multi_draw: bool,
    multi_draw_limit: u32,
    translucent_batching: bool,
    sorted_indices: arena::Arena,
    translucent_arena: Option<arena::Arena>,
    indirect: wgpu::Buffer,
    mesh_terrain: Option<surface_setup::mesh_shader::MeshTerrain>,
    gpu_culling_offer: crate::graphics::GpuCullingOffer,
    flipped: SolidPipeline,
    translucent_flipped: wgpu::RenderPipeline,
}

fn entry(
    binding: u32,
    visibility: wgpu::ShaderStages,
    ty: wgpu::BindingType,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty,
        count: None,
    }
}

impl Setup<'_> {
    fn vertex_buffer(&self, label: &'static str, size: u64) -> wgpu::Buffer {
        self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }
}

impl Renderer {
    pub async fn new<'a>(
        window: impl Into<RendererWindow<'a>>,
        previous: Option<&Self>,
        textures: RendererTextures<'_>,
        options: RendererOptions<'_>,
    ) -> Result<Self> {
        let RendererTextures {
            sprite_minimum_size,
            layers,
            sprite_mips,
            hud_atlas,
            glint,
            glint_armor,
            forcefield,
            ..
        } = textures;
        let RendererOptions {
            settings, display, ..
        } = options;
        shader_loop_proofs();
        let mut target = window.into();
        let mut opened = display::acquire_device(&mut target, previous, &options, layers).await?;
        let Opened {
            ref surface,
            ref adapter,
            ref device,
            ref device_lost,
            ..
        } = opened;
        // An error below drops `surface`, on which this device may have work.
        let mut on_error = gpu_wait::FinishOnDrop(surface.is_some().then(|| device.clone()));
        let window = target.current;
        // A device that is already lost, one `previous` handed over included, makes every
        // resource built below invalid, so building them is work nobody can use (#15464).
        // Report the loss, which the game answers with a renderer on a new device.
        if device_lost.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("the graphics device was lost".into());
        }
        // The shared atlas is laid out for this device's texture limit from
        // now on, noted before the adapter wait below wakes a load beside
        // this renderer, so that load reads it.
        crate::hud::note_atlas_limit(device.limits().max_texture_dimension_2d);
        // The next resource load plans its block textures for this adapter's arrays.
        note_adapter_sprite_arrays(&adapter.limits());
        // Computed once: the sprite arrays, the shaders' constants and the
        // shader pack atlas all cut the sprites by it.
        let (bound_arrays, split) = check_layers(adapter, layers)?;
        // The shaders built below read the count; a replacement that fails puts the
        // kept renderer's back.
        let mut bound = BoundArrays::set(&BOUND_SPRITE_ARRAYS, bound_arrays);
        let info = adapter.get_info();
        surface_setup::log_sprite_split(&info, split, layers);
        let DisplayPlan {
            config,
            present_modes,
            offscreen,
            frame_gen_supported,
            hdr_driver,
            output_caps,
            frame,
            max_side,
            suspended,
        } = DisplayPlan::resolve(&mut opened, &window, previous, &options, &info)?;
        let Opened {
            instance,
            surface,
            adapter,
            device,
            queue,
            device_lost,
            ..
        } = opened;
        if previous.is_none() {
            startup_step(format_args!("creating the pipelines"));
        }
        // A renderer on the same device takes the previous one's shader
        // modules, layouts and pipelines where they come out the same.
        let reuse = previous.map_or_else(Default::default, |r| r.reuse.clone());
        let generation = reuse.begin();
        let kept = reuse.on(&device);
        let msaa = msaa::Msaa::new(
            &kept,
            &device,
            &adapter,
            frame.format,
            frame.linear_light,
            settings.msaa4x,
        );
        let parallel = reuse::side_by_side(&device);
        let pipelines_step = crate::spans::startup::step("renderer.pipelines_textures");
        let shown_panorama = previous.map(|renderer| &renderer.sky.panorama);
        let terrain_step = crate::spans::startup::step("renderer.terrain_pipelines");
        let gpu_timer = timing::GpuTimer::new(&device, &queue);
        let setup = Setup {
            device: &device,
            adapter: &adapter,
            info: &info,
            queue: &queue,
            kept: &kept,
            frame: &frame,
            parallel,
            split,
            hdr: output_caps.hdr.is_some(),
            msaa: msaa.built(),
        };
        let terrain = TerrainProgram::new(&setup, layers);
        let scene = terrain.scene_pipelines(&textures.panorama_faces, shown_panorama);
        drop(terrain_step);
        let PreparedBindings {
            bindings,
            prepared_atlas,
            forcefield_mips,
        } = setup.world_bindings(&terrain, &scene, textures, bound_arrays)?;
        let atlas = setup.entity_atlas(prepared_atlas, hud_atlas, glint, glint_armor)?;
        let entity_step = crate::spans::startup::step("renderer.entity_pipelines");
        let layouts = setup.entity_layouts(&bindings, &atlas);
        let mut entities = setup.entity_passes(&layouts, &atlas)?;
        entities.hud.atlas_texture = Some(atlas.atlas);
        let mod_celestial = mod_celestial::Layer::listened(
            &layouts.entity_layout,
            (frame.format, frame.linear_light),
        );
        drop(entity_step);
        let overlays = setup.overlay_buffers(&bindings, &scene, forcefield.1, forcefield_mips)?;
        let targets = setup.build_targets(&layouts, &terrain, &overlays, scene.flat_wanted);
        let candidates = TerrainCandidates {
            flat: targets.flat,
            cull: targets.cull,
            buffered: scene.buffered,
            translucent: scene.translucent,
            translucent_flipped: scene.translucent_flipped,
        };
        let backend =
            setup.select_terrain(&terrain, candidates, targets.indirect_execution, &options);
        let depth = Self::depth(&device, &config);
        let uploads = upload::Uploads::new(&device);
        let section_uploads = upload::Uploads::with_chunk(&device, SECTION_UPLOAD_CHUNK);
        drop(pipelines_step);
        reuse.finish(generation);
        if previous.is_some() {
            log::info!(
                "Horizon renderer: rebuilt on the same device ({} shader modules, layouts and pipelines kept)",
                reuse.len()
            );
        }
        if previous.is_none() {
            if cfg!(windows) && info.backend == wgpu::Backend::Vulkan && !backend.packed_on {
                startup_step(format_args!(
                    "using wide terrain vertices on Windows Vulkan (#28198, HORIZON_PACKED_QUADS=1 to opt in to compact quads)"
                ));
            }
            startup_step(format_args!(
                "pipelines ready (multi-draw {}, occlusion culling {}, GPU culling {}, GPU timer {})",
                on_off(backend.multi_draw),
                on_off(backend.cull.is_some()),
                if backend.gpu_culling_offer == crate::graphics::GpuCullingOffer::Offered {
                    "available"
                } else {
                    "unavailable"
                },
                on_off(gpu_timer.is_some()),
            ));
        }
        let mut world_primitives = scene.world_primitives;
        world_primitives.reserve(
            &device,
            &mut |buffer, offset, bytes| queue.write_buffer(buffer, offset, bytes),
            world_primitives::DEFAULT_CAPACITY,
            world_primitives::DEFAULT_CAPACITY,
        );
        let views = world_views::Kept::new(
            backend.flipped,
            backend.translucent_flipped,
            setup.entity_factory(&layouts),
        );
        // Release setup's borrows before the device and queue move into the renderer.
        let TerrainProgram {
            bindings: terrain_layout,
            sprite_constants,
            ..
        } = terrain;
        bound.kept = true;
        let submit_thread = submit::wanted_for(info.backend);
        on_error.0 = None;
        Ok(Self {
            world_warp: None,
            msaa,
            display: None,
            reading: display,
            display_fresh: false,
            instance,
            adapter,
            surface: surface.map(Arc::new),
            spare_surface: std::sync::Mutex::new(None),
            offscreen,
            frame_export: None,
            in_flight: std::collections::VecDeque::new(),
            paced_elsewhere: false,
            first_frame: if previous.is_none() {
                FirstFrame::Acquire
            } else {
                FirstFrame::Drawn
            },
            gpu_timer,
            gpu_times: Vec::new(),
            lightmap_pixels: [0; 16 * 16 * 4],
            section_view: None,
            last_wait: std::time::Duration::ZERO,
            last_encode: std::time::Duration::ZERO,
            window,
            ray_scene: rt::scene::RayScene::forced(&device, settings.ray_tracing),
            looks_layout: None,
            device,
            reuse,
            queue: submit::Queue::new(queue, submit_thread),
            deferred: None,
            device_lost,
            config,
            solid: backend.solid,
            solid_opaque: backend.solid_opaque,
            solid_cutout: backend.solid_cutout,
            translucent: backend.translucent,
            flat_on: backend.flat.is_some(),
            terrain_encoding: backend.terrain_encoding,
            pack_laid_out: false,
            look_groups: None,
            world_held: false,
            packed_on: backend.packed_on,
            cull_on: backend.cull.is_some(),
            sides_on: true,
            gpu_culling: None,
            quad_cull: backend.quad_cull,
            gpu_culling_offer: backend.gpu_culling_offer,
            gpu_frame: false,
            drew_flat: false,
            #[cfg(debug_assertions)]
            gpu_checks: 0,
            cull: backend.cull,
            cull_non_hiz_override: targets.cull_non_hiz_override,
            flat: backend.flat,
            visbuf: backend.visbuf,
            mesh_terrain: backend.mesh_terrain,
            mesh_oom_fallback_frames: 0,
            sky: SkyResources {
                mirror: scene.sky,
                base: scene.sky_base,
                base_after_solid: scene.sky_base_after_solid,
                sunrise_pipeline: scene.sunrise_pipeline,
                sunrise_after_solid: scene.sunrise_after_solid,
                sunrise_buffer: overlays.sunrise_buffer,
                dark_disc: scene.dark_disc,
                dark_disc_after_solid: scene.dark_disc_after_solid,
                celestial: entities.celestial,
                celestial_after_solid: entities.celestial_after_solid,
                celestial_after_solid_globals: bindings.celestial_after_solid_globals,
                celestial_after_solid_group: layouts.celestial_after_solid_group,
                celestial_buffer: overlays.celestial_buffer,
                celestial_scratch: Vec::new(),
                mod_celestial,
                end_sky: end_sky::EndSky::default(),
                stars: scene.stars,
                custom: scene.custom_sky,
                custom_draws: Vec::new(),
                panorama: scene.panorama,
                core: None,
            },
            depth_reset: scene.depth_reset,
            lines: LineResources {
                outline_pipeline: scene.lines,
                secondary: scene.lines_secondary,
                core: None,
                opaque: scene.debug_lines_opaque,
                translucent: scene.debug_lines,
                on_top: scene.debug_lines_on_top,
                debug_crosshair: scene.debug_crosshair,
                overlay_crosshair: scene.overlay_crosshair,
                buffer: bindings.debug_line_buffer,
                capacity: 4096,
                crosshair_group: bindings.crosshair_group,
                crosshair_globals: bindings.crosshair_globals,
                outline: bindings.outline,
                outline_edges_scratch: Vec::new(),
                outline_lines_scratch: Vec::new(),
                scratch: Vec::new(),
            },
            core_text: None,
            core_models: None,
            core_water: None,
            pack_lightmap: None,
            light_palettes: None,
            lightmap_from_cpu: false,
            feature_pipelines: entities.feature_pipelines,
            mirror: MirrorResources {
                solid: backend.solid_mirror,
                globals: bindings.mirror_globals,
                group: bindings.mirror_group,
                target: None,
                no_room: None,
            },
            world_views: views,
            world_view_side: max_side,
            cube: Default::default(),
            static_entities: StaticEntities {
                pipeline: entities.static_entity_pipeline,
                text_pipeline: entities.static_text_pipeline,
                group: layouts.static_entity_group,
                transform: layouts.static_entity_transform,
                camera: None,
                catalog_revision: 0,
                frame_stats: Default::default(),
                sections: HashMap::default(),
                pool: StaticEntityBufferPool::default(),
                indices: overlays.static_entity_indices,
                index_quads: overlays.static_entity_index_quads,
            },
            weather: entities.weather,
            clouds: CloudResources {
                pipeline: entities.cloud_pipeline,
                mesh: Default::default(),
                instances: layouts.cloud_instances,
                vertices: None,
                rebuild: Default::default(),
                uniform: layouts.cloud_uniform,
                group: layouts.cloud_group,
                bindings: layouts.cloud_bindings,
            },
            lightning: lightning::Renderer::new(),
            world_primitives,
            pack_primitives: None,
            fluid_pipeline: scene.fluid_pipeline,
            terrain_model_pipelines: scene.terrain_model_pipelines,
            entity_outline: entities.entity_outline,
            border: BorderResources {
                pipeline: targets.border_pipeline,
                group: overlays.border_group,
                uniform: overlays.border_uniform,
                vertices: overlays.border_vertices,
                stale: false,
            },
            screen: ScreenResources {
                pipelines: targets.screen_pipelines,
                capacity: overlays.screen_capacity,
                buffer: overlays.screen_buffer,
                vertices: Vec::new(),
            },
            entity_group: layouts.entity_group,
            entity_bindings: layouts.entity_bindings,
            entity_dynamic: entity_batch::EntityDynamicTextures::new(
                atlas.glint_view,
                atlas.glint_sampler,
                atlas.glint_armor_view,
            ),
            prepared: PreparedDraws {
                models: None,
                draws: Vec::new(),
                cuts: Vec::new(),
                ranges: Vec::new(),
                instance_buffer: bindings.prepared_instance_buffer,
                instance_capacity: bindings.prepared_instance_capacity,
                block_instances: Default::default(),
                block_draws: None,
            },
            hand_group: layouts.hand_group,
            hand_globals: bindings.hand_globals,
            entity_buffer: overlays.entity_buffer,
            entity_capacity: overlays.entity_capacity,
            entity_batch: EntityBatch::default(),
            entity_skin: scene.entity_skin,
            particle_quads: ParticleQuads::default(),
            particle_expand: scene.particle_expand,
            entity_quads: Default::default(),
            hand_materials: Vec::new(),
            group: bindings.group,
            fluid_group: bindings.fluid_group,
            fluid_sampler: bindings.fluid_sampler,
            terrain_model_group: bindings.terrain_model_group,
            terrain_model_sampler: bindings.terrain_model_sampler,
            globals: bindings.globals,
            pbr_maps: bindings.pbr_maps,
            native_pbr_maps: None,
            lightmap: bindings.lightmap,
            sprite_textures: bindings.sprite_textures,
            sprite_unused: bindings.sprite_unused,
            sprite_arrays: bound_arrays,
            sprite_views: bindings.sprite_views,
            sprite_views_generation: 0,
            mip_levels: bindings.mip_levels,
            mipmaps: bindings.mip_levels - 1,
            terrain_layout,
            terrain_sprites: sprite_constants.map(|(_, v)| v),
            sprite_split: split,
            sprite_sampler: bindings.sprite_sampler,
            sprite_nearest: bindings.sprite_nearest,
            texture_filtering: 0,
            max_anisotropy: 1,
            lightmap_view: bindings.lightmap_view,
            lightmap_sampler: bindings.lightmap_sampler,
            animated: bindings.animated,
            uploads,
            section_uploads,
            section_copies: None,
            section_copy_bytes: 0,
            shrink_gate: ShrinkGate::default(),
            lightmap_uploaded: false,
            lightmap_key: None,
            frame_lost: false,
            given_up: 0,
            handed_off: false,
            handed_patches: Vec::new(),
            sprite_minimum_size,
            sprite_native: sprite_mips.iter().map(|s| s.native_size).collect(),
            mipmap_option: 4,
            indices: bindings.indices,
            index_quads: bindings.index_quads,
            instances: bindings.instances,
            instance_capacity: bindings.instance_capacity,
            depth: Some(depth),
            sections: resident::Resident::default(),
            lods: lod::Tiles::default(),
            lod_cull_free: Vec::new(),
            lod_cull_next: 0,
            lod_transitions: LodTransitions::default(),
            detail_columns: Default::default(),
            detail_revision: 0,
            upload_retries: UploadRetries::default(),
            arena: targets.arena,
            translucent_arena: backend.translucent_arena,
            translucent_batching: backend.translucent_batching,
            sections_dropped: false,
            sorted_indices: backend.sorted_indices,
            graveyard: Default::default(),
            translucent_sorter: translucency::Sorter::default(),
            translucency_cursor: 0,
            indirect: backend.indirect,
            indirect_capacity: 1024,
            multi_draw: backend.multi_draw,
            multi_draw_limit: backend.multi_draw_limit,
            visible: Vec::new(),
            visible_lods: Vec::new(),
            shadow_lods: Vec::new(),
            shadow_visible: Vec::new(),
            translucent_draws: Vec::new(),
            origins: Vec::new(),
            draws: Vec::new(),
            draw_pages: Vec::new(),
            shared_quads: None,
            phase2_draws: Vec::new(),
            phase2_pages: Vec::new(),
            water_tops_scratch: Vec::new(),
            solid_runs: page_runs::PageRuns::default(),
            phase2_runs: page_runs::PageRuns::default(),
            shadow_runs: page_runs::PageRuns::default(),
            external: None,
            block_entities: Default::default(),
            block_entity_section_revisions: Default::default(),
            block_entity_membership_revisions: Default::default(),
            block_entity_marks: Default::default(),
            section_uploaded: Default::default(),
            newest_upload: None,
            block_entity_revision: next_block_entity_revision(),
            light_blocks: Default::default(),
            light_revision: 0,
            occlusion: occlusion::Occlusion::new(crate::chunk::MIN_Y, crate::chunk::HEIGHT / 16),
            deferred_sections: Default::default(),
            layout: crate::chunk::ColumnLayout::VANILLA,
            world_post: scene.world_post,
            frame_gen: frame_gen::FrameGen::new(frame_gen_supported),
            entity_atlas: atlas.atlas_view,
            hdr: None,
            hdr_lighting_setting: true,
            ray_tracing_mode: settings.ray_tracing,
            emission_stats: scene.emission_stats,
            output_caps,
            output_rejected: None,
            auto_off_since: None,
            // Nothing is presented as HDR yet: `update_output` applies the settings.
            output: output::resolve_output(settings, output_caps, display, frame, false),
            frame_kept_logged: false,
            hdr_marker: None,
            hdr_driver,
            pack_post: None,
            pack_loading: None,
            retired_pack_builds: RetiredPackBuilds::default(),
            native_pack_loader: native_pack_async::NativePackLoader::default(),
            pack_metadata: None,
            executor: None,
            pack_loads: 0,
            motion_guide: None,
            pass_times: PassTimers::default(),
            pack_entity_rest: Vec::new(),
            pack_weather: None,
            pack_atlases: Default::default(),
            shared_material_maps: [None, None],
            pack_terrain_flat: false,
            pack_terrain_storage: false,
            separate_ao: false,
            pack_pages: Vec::new(),
            lod_leaving_scratch: crate::fast_hash::FxHashSet::default(),
            shadow_boxed_scratch: Vec::new(),
            shadow_seen_scratch: crate::fast_hash::FxHashSet::default(),
            shadow_translucent_scratch: Vec::new(),
            translucent_scratch: Vec::new(),
            pack_lava_layers: Vec::new(),
            hud: entities.hud,
            menu_blur: None,
            region_blur: None,
            post_effects: None,
            readback: readback::Readback::default(),
            info,
            suspended,
            not_drawn: None,
            refusal: None,
            acquire_validation_failures: 0,
            surface_unconfigured: false,
            configure_failed: false,
            drawn_sections: 0,
            section_draws: 0,
            section_draw_calls: 0,
            frame_serial: 0,
            stats_frame: 0,
            gui_only: false,
            uploaded_bytes: 0,
            started: Instant::now(),
            screenshot: None,
            screenshot_result: None,
            screenshot_readbacks: screenshot_readback::Readbacks::default(),
            screenshot_quality: 1,
            screenshot_halvings: 0,
            gamma: 0.5,
            improved_transparency: false,
            cracks_transparent: false,
            oit: None,
            fullbright: false,
            animated_textures: true,
            present_modes,
            capture_copies: std::env::var_os("HORIZON_RENDER_CAPTURE")
                .is_some()
                .then(capture::Copies::default),
            capture: None,
            capture_result: None,
        })
    }
}
