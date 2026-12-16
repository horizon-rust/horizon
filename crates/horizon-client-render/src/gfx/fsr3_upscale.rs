//! Built-in MIT-licensed AMD FSR 3.1.4-style temporal upscaler (`fsr3_upscale.wgsl`).
//! Runs in pure `wgpu` compute + WGSL without external vendor DLLs, preserves unbounded
//! linear-light HDR highlights (`#12989`), and falls back cleanly to TAA on OpenGL or when
//! compute/VRAM limits are insufficient.

use bytemuck::{Pod, Zeroable};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct Fsr3Uniform {
    pub reproject: [[f32; 4]; 4],
    pub jitter_and_inv_render: [f32; 4],
    pub render_and_output_size: [f32; 4],
    pub params: [f32; 4],
}

struct PassLayouts {
    read: wgpu::BindGroupLayout,
    write: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
}

pub(super) struct Fsr3Resources {
    prepare: PassLayouts,
    luma_lock: PassLayouts,
    accumulate: PassLayouts,
    rcas: PassLayouts,
    uniform: wgpu::Buffer,
    sampler: wgpu::Sampler,
    dummy_motion: wgpu::TextureView,
    linear_light: bool,
}

pub(super) struct Fsr3Target {
    prepare_read: wgpu::BindGroup,
    prepare_write: wgpu::BindGroup,
    luma_lock_read: [wgpu::BindGroup; 2],
    luma_lock_write: wgpu::BindGroup,
    accumulate_read: [wgpu::BindGroup; 2],
    accumulate_write: [wgpu::BindGroup; 2],
    rcas_read: [wgpu::BindGroup; 2],
    rcas_write: wgpu::BindGroup,
    pub output_view: wgpu::TextureView,
    pub show: wgpu::BindGroup,
}

/// AMD FSR 3.1 recommended Halton jitter phase count for a render/output resolution pair:
/// `ceil(8 * (output_w / render_w)^2)` clamped to `8..=64`.
pub(super) fn halton_phase_count(render_size: [u32; 2], output_size: [u32; 2]) -> u32 {
    let rw = render_size[0].max(1) as f32;
    let ow = output_size[0].max(1) as f32;
    let ratio = (ow / rw).max(1.0);
    (8.0 * ratio * ratio).ceil().clamp(8.0, 64.0) as u32
}

fn uniform_entry() -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding: 0,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<Fsr3Uniform>() as u64),
        },
        count: None,
    }
}

fn sampler_entry() -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding: 1,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    }
}

fn tex_entry(binding: u32, sample_type: wgpu::TextureSampleType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn storage_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format: wgpu::TextureFormat::Rgba16Float,
            view_dimension: wgpu::TextureViewDimension::D2,
        },
        count: None,
    }
}

fn make_pass(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    label: &str,
    entry_point: &str,
    read_entries: &[wgpu::BindGroupLayoutEntry],
    write_entries: &[wgpu::BindGroupLayoutEntry],
) -> PassLayouts {
    let read = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(&format!("{label} read")),
        entries: read_entries,
    });
    let write = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(&format!("{label} write")),
        entries: write_entries,
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(&read), Some(&write)],
        immediate_size: 0,
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(label),
        layout: Some(&pipeline_layout),
        module: shader,
        entry_point: Some(entry_point),
        compilation_options: Default::default(),
        cache: None,
    });
    PassLayouts {
        read,
        write,
        pipeline,
    }
}

impl Fsr3Resources {
    /// Returns `true` when the active backend and device limits can run all 4 FSR 3.1.4 compute
    /// passes. OpenGL is excluded (`wgpu::Backend::Gl`) and falls back to TAA.
    pub(super) fn is_supported(backend: wgpu::Backend, limits: &wgpu::Limits) -> bool {
        backend != wgpu::Backend::Gl
            && limits.max_compute_workgroups_per_dimension > 0
            && limits.max_storage_textures_per_shader_stage >= 2
            && limits.max_sampled_textures_per_shader_stage >= 4
    }

    pub(super) fn new(
        device: &wgpu::Device,
        backend: wgpu::Backend,
        linear_light: bool,
    ) -> Option<Self> {
        if !Self::is_supported(backend, &device.limits()) {
            return None;
        }
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let memory = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Horizon FSR 3.1.4"),
            source: wgpu::ShaderSource::Wgsl(include_str!("fsr3_upscale.wgsl").into()),
        });

        let filterable = wgpu::TextureSampleType::Float { filterable: true };
        let non_filterable = wgpu::TextureSampleType::Float { filterable: false };

        let prepare = make_pass(
            device,
            &shader,
            "FSR 3.1.4 prepare",
            "cs_prepare",
            &[
                uniform_entry(),
                tex_entry(2, non_filterable),
                tex_entry(3, wgpu::TextureSampleType::Depth),
                tex_entry(4, non_filterable),
            ],
            &[storage_entry(0), storage_entry(1)],
        );

        let luma_lock = make_pass(
            device,
            &shader,
            "FSR 3.1.4 luma lock",
            "cs_luma_lock",
            &[
                uniform_entry(),
                sampler_entry(),
                tex_entry(6, filterable),
                tex_entry(7, non_filterable),
                tex_entry(8, non_filterable),
            ],
            &[storage_entry(2)],
        );

        let accumulate = make_pass(
            device,
            &shader,
            "FSR 3.1.4 accumulate",
            "cs_accumulate",
            &[
                uniform_entry(),
                sampler_entry(),
                tex_entry(5, filterable),
                tex_entry(7, non_filterable),
                tex_entry(8, non_filterable),
                tex_entry(9, non_filterable),
            ],
            &[storage_entry(3), storage_entry(4)],
        );

        let rcas = make_pass(
            device,
            &shader,
            "FSR 3.1.4 RCAS",
            "cs_rcas",
            &[uniform_entry(), tex_entry(10, non_filterable)],
            &[storage_entry(5)],
        );

        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("FSR 3.1.4 uniform"),
            size: std::mem::size_of::<Fsr3Uniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("FSR 3.1.4 linear"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let dummy_motion = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("FSR 3.1.4 dummy object motion"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());

        let error = pollster::block_on(memory.pop()).or(pollster::block_on(validation.pop()));
        if let Some(err) = error {
            log::warn!(
                "Horizon renderer: FSR 3.1.4 pipelines unsupported on this GPU ({err}); falling back to TAA"
            );
            return None;
        }

        Some(Self {
            prepare,
            luma_lock,
            accumulate,
            rcas,
            uniform,
            sampler,
            dummy_motion,
            linear_light,
        })
    }

    pub(super) fn build_target(
        &self,
        device: &wgpu::Device,
        color: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        render_size: [u32; 2],
        output_size: [u32; 2],
        bind_show: impl Fn(&wgpu::TextureView) -> wgpu::BindGroup,
    ) -> Option<Fsr3Target> {
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let memory = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);

        let make_storage = |label, size: [u32; 2]| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: size[0].max(1),
                        height: size[1].max(1),
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba16Float,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::STORAGE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };

        let prepared = make_storage("FSR3 prepared", render_size);
        let dilated_motion = make_storage("FSR3 dilated motion", render_size);
        let lock_status = make_storage("FSR3 lock status", render_size);
        let history = [
            make_storage("FSR3 history 0", output_size),
            make_storage("FSR3 history 1", output_size),
        ];
        let luma_history = [
            make_storage("FSR3 luma 0", output_size),
            make_storage("FSR3 luma 1", output_size),
        ];
        let rcas_view = make_storage("FSR3 RCAS output", output_size);

        let prepare_read = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("FSR3 prepare read"),
            layout: &self.prepare.read,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(color),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(depth),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&self.dummy_motion),
                },
            ],
        });
        let prepare_write = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("FSR3 prepare write"),
            layout: &self.prepare.write,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&prepared),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&dilated_motion),
                },
            ],
        });

        let luma_lock_read = [0, 1].map(|i| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("FSR3 luma lock read"),
                layout: &self.luma_lock.read,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 6,
                        resource: wgpu::BindingResource::TextureView(&luma_history[1 - i]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 7,
                        resource: wgpu::BindingResource::TextureView(&prepared),
                    },
                    wgpu::BindGroupEntry {
                        binding: 8,
                        resource: wgpu::BindingResource::TextureView(&dilated_motion),
                    },
                ],
            })
        });
        let luma_lock_write = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("FSR3 luma lock write"),
            layout: &self.luma_lock.write,
            entries: &[wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(&lock_status),
            }],
        });

        let accumulate_read = [0, 1].map(|i| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("FSR3 accumulate read"),
                layout: &self.accumulate.read,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: wgpu::BindingResource::TextureView(&history[1 - i]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 7,
                        resource: wgpu::BindingResource::TextureView(&prepared),
                    },
                    wgpu::BindGroupEntry {
                        binding: 8,
                        resource: wgpu::BindingResource::TextureView(&dilated_motion),
                    },
                    wgpu::BindGroupEntry {
                        binding: 9,
                        resource: wgpu::BindingResource::TextureView(&lock_status),
                    },
                ],
            })
        });
        let accumulate_write = [0, 1].map(|i| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("FSR3 accumulate write"),
                layout: &self.accumulate.write,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(&history[i]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(&luma_history[i]),
                    },
                ],
            })
        });

        let rcas_read = [0, 1].map(|i| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("FSR3 RCAS read"),
                layout: &self.rcas.read,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 10,
                        resource: wgpu::BindingResource::TextureView(&history[i]),
                    },
                ],
            })
        });
        let rcas_write = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("FSR3 RCAS write"),
            layout: &self.rcas.write,
            entries: &[wgpu::BindGroupEntry {
                binding: 5,
                resource: wgpu::BindingResource::TextureView(&rcas_view),
            }],
        });

        let show = bind_show(&rcas_view);

        let error = pollster::block_on(memory.pop()).or(pollster::block_on(validation.pop()));
        if let Some(err) = error {
            log::warn!(
                "Horizon renderer: out of video memory for FSR 3.1.4 at {output_size:?} ({err}); falling back to TAA"
            );
            return None;
        }

        Some(Fsr3Target {
            prepare_read,
            prepare_write,
            luma_lock_read,
            luma_lock_write,
            accumulate_read,
            accumulate_write,
            rcas_read,
            rcas_write,
            output_view: rcas_view,
            show,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn resolve<'t>(
        &self,
        uploads: &mut super::upload::Uploads,
        encoder: &mut wgpu::CommandEncoder,
        target: &'t Fsr3Target,
        render_size: [u32; 2],
        output_size: [u32; 2],
        jitter_pixels: [f32; 2],
        reproject: [[f32; 4]; 4],
        reset: bool,
        index: u32,
        sharpness: f32,
        timing: Option<&mut super::pack_timing::PassTiming>,
    ) -> &'t wgpu::BindGroup {
        let i = (index % 2) as usize;
        let rw = render_size[0].max(1) as f32;
        let rh = render_size[1].max(1) as f32;
        let ow = output_size[0].max(1) as f32;
        let oh = output_size[1].max(1) as f32;

        let uniform = Fsr3Uniform {
            reproject,
            jitter_and_inv_render: [jitter_pixels[0], jitter_pixels[1], 1.0 / rw, 1.0 / rh],
            render_and_output_size: [rw, rh, ow, oh],
            params: [
                sharpness.clamp(0.0, 1.0),
                if reset { 1.0 } else { 0.0 },
                if self.linear_light { 1.0 } else { 0.0 },
                0.0,
            ],
        };
        uploads.buffer(encoder, &self.uniform, 0, bytemuck::bytes_of(&uniform));

        let groups = |size: [u32; 2]| (size[0].max(1).div_ceil(8), size[1].max(1).div_ceil(8));
        let (rx, ry) = groups(render_size);
        let (ox, oy) = groups(output_size);

        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("Horizon FSR 3.1.4"),
            timestamp_writes: timing.and_then(|t| t.compute_writes("FSR 3.1.4")),
        });

        pass.set_pipeline(&self.prepare.pipeline);
        pass.set_bind_group(0, &target.prepare_read, &[]);
        pass.set_bind_group(1, &target.prepare_write, &[]);
        pass.dispatch_workgroups(rx, ry, 1);

        pass.set_pipeline(&self.luma_lock.pipeline);
        pass.set_bind_group(0, &target.luma_lock_read[i], &[]);
        pass.set_bind_group(1, &target.luma_lock_write, &[]);
        pass.dispatch_workgroups(rx, ry, 1);

        pass.set_pipeline(&self.accumulate.pipeline);
        pass.set_bind_group(0, &target.accumulate_read[i], &[]);
        pass.set_bind_group(1, &target.accumulate_write[i], &[]);
        pass.dispatch_workgroups(ox, oy, 1);

        pass.set_pipeline(&self.rcas.pipeline);
        pass.set_bind_group(0, &target.rcas_read[i], &[]);
        pass.set_bind_group(1, &target.rcas_write, &[]);
        pass.dispatch_workgroups(ox, oy, 1);

        drop(pass);
        &target.show
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wgsl_validates_and_translates_all_entry_points() {
        assert_eq!(std::mem::size_of::<Fsr3Uniform>(), 112);
        let src = include_str!("fsr3_upscale.wgsl");
        let module = naga::front::wgsl::parse_str(src).expect("parse fsr3_upscale.wgsl");
        let info = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .expect("validate fsr3_upscale.wgsl");

        let entry_names: Vec<&str> = module
            .entry_points
            .iter()
            .map(|e| e.name.as_str())
            .collect();
        assert_eq!(
            entry_names,
            vec!["cs_prepare", "cs_luma_lock", "cs_accumulate", "cs_rcas"]
        );

        for entry in &module.entry_points {
            let mut hlsl = String::new();
            naga::back::hlsl::Writer::new(
                &mut hlsl,
                &naga::back::hlsl::Options::default(),
                &naga::back::hlsl::PipelineOptions {
                    entry_point: Some((entry.stage, entry.name.clone())),
                },
            )
            .write(&module, &info, None)
            .unwrap_or_else(|e| panic!("HLSL translation failed for {}: {e}", entry.name));
            assert!(!hlsl.is_empty());
        }
    }

    #[test]
    fn capability_gate_disables_gl_and_low_limits() {
        let ok_limits = wgpu::Limits::default();
        assert!(!Fsr3Resources::is_supported(wgpu::Backend::Gl, &ok_limits));
        assert!(Fsr3Resources::is_supported(
            wgpu::Backend::Vulkan,
            &ok_limits
        ));
        assert!(Fsr3Resources::is_supported(wgpu::Backend::Dx12, &ok_limits));
        assert!(Fsr3Resources::is_supported(
            wgpu::Backend::Metal,
            &ok_limits
        ));

        let low_storage = wgpu::Limits {
            max_storage_textures_per_shader_stage: 1,
            ..Default::default()
        };
        assert!(!Fsr3Resources::is_supported(
            wgpu::Backend::Vulkan,
            &low_storage
        ));

        let no_compute = wgpu::Limits {
            max_compute_workgroups_per_dimension: 0,
            ..Default::default()
        };
        assert!(!Fsr3Resources::is_supported(
            wgpu::Backend::Vulkan,
            &no_compute
        ));
    }

    #[test]
    fn halton_phase_count_scales_with_upscale_ratio() {
        assert_eq!(halton_phase_count([1920, 1080], [1920, 1080]), 8);
        assert_eq!(halton_phase_count([1280, 720], [1920, 1080]), 18);
        assert_eq!(halton_phase_count([1129, 635], [1920, 1080]), 24);
        assert_eq!(halton_phase_count([960, 540], [1920, 1080]), 32);
        assert_eq!(halton_phase_count([640, 360], [1920, 1080]), 64);
    }

    #[test]
    fn fsr3_passes_encode_and_submit_without_validation_errors() {
        let _gpu = crate::gfx::test_gpu::lock();
        let instance = crate::gfx::test_gpu::instance();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            return;
        };
        let backend = adapter.get_info().backend;
        let Ok((device, queue)) = pollster::block_on(adapter.request_device(&Default::default()))
        else {
            return;
        };
        if !Fsr3Resources::is_supported(backend, &device.limits()) {
            return;
        }
        let fsr3 = Fsr3Resources::new(&device, backend, true)
            .expect("FSR 3.1.4 initializes on supported adapter");

        let render_size = [32_u32, 18];
        let output_size = [64_u32, 36];
        let color = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("test color"),
                size: wgpu::Extent3d {
                    width: render_size[0],
                    height: render_size[1],
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let depth = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("test depth"),
                size: wgpu::Extent3d {
                    width: render_size[0],
                    height: render_size[1],
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Depth32Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let sampler = device.create_sampler(&Default::default());
        let show_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                tex_entry(0, wgpu::TextureSampleType::Float { filterable: true }),
                sampler_entry(),
            ],
        });
        let target = fsr3
            .build_target(&device, &color, &depth, render_size, output_size, |v| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout: &show_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(v),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&sampler),
                        },
                    ],
                })
            })
            .expect("FSR 3.1.4 target builds cleanly");

        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut uploads = crate::gfx::upload::Uploads::new(&device);
        let mut encoder = device.create_command_encoder(&Default::default());
        let _ = fsr3.resolve(
            &mut uploads,
            &mut encoder,
            &target,
            render_size,
            output_size,
            [0.25, -0.25],
            glam::Mat4::IDENTITY.to_cols_array_2d(),
            true,
            0,
            0.85,
            None,
        );
        // Exercise ping-pong slot 1 and the non-reset history accumulation path.
        let _ = fsr3.resolve(
            &mut uploads,
            &mut encoder,
            &target,
            render_size,
            output_size,
            [-0.25, 0.25],
            glam::Mat4::IDENTITY.to_cols_array_2d(),
            false,
            1,
            0.85,
            None,
        );
        uploads.finish(&encoder);
        queue.submit([encoder.finish()]);
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        assert!(pollster::block_on(validation.pop()).is_none());
    }
}
