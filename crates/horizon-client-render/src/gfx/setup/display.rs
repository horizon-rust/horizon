//! Select or reuse a device and derive the effective surface, offscreen and HDR configuration.

use super::*;

pub(super) async fn acquire_device(
    target: &mut RendererWindow<'_>,
    previous: Option<&Renderer>,
    options: &RendererOptions<'_>,
    layers: u32,
) -> Result<Opened> {
    let RendererOptions {
        offscreen,
        api,
        request,
        settings,
        ..
    } = *options;
    Ok(match previous {
        // Reload resources on the same device; replacing live Vulkan
        // devices can invalidate the driver's swapchain state on the same
        // window.
        Some(renderer) => {
            describe_adapter(&renderer.adapter);
            check_layers(&renderer.adapter, layers)?;
            Opened {
                surface: if offscreen {
                    None
                } else {
                    let spare = renderer
                        .spare_surface
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .take();
                    Some(match spare {
                        Some(surface) => surface,
                        None => renderer.instance.create_surface(target.current.clone())?,
                    })
                },
                instance: renderer.instance.clone(),
                adapter: renderer.adapter.clone(),
                device: renderer.device.clone(),
                queue: renderer.queue.clone(),
                device_lost: renderer.device_lost.clone(),
                configured: None,
            }
        }
        None => {
            let _step = crate::spans::startup::step("renderer.open_device");
            open_device(
                target,
                offscreen,
                api,
                request.needs(layers, settings.ray_tracing, settings.terrain_pipeline),
            )
            .await?
        }
    })
}

impl DisplayPlan {
    pub(super) fn resolve(
        opened: &mut Opened,
        window: &Window,
        previous: Option<&Renderer>,
        options: &RendererOptions<'_>,
        info: &wgpu::AdapterInfo,
    ) -> Result<Self> {
        let RendererOptions {
            request,
            display,
            settings,
            ..
        } = *options;
        let Opened {
            surface,
            configured,
            device,
            device_lost,
            adapter,
            ..
        } = opened;
        let size = window.inner_size();
        let max_side = device.limits().max_texture_dimension_2d;
        let configured = match (surface.as_ref(), configured.take()) {
            (Some(_), Some(configured)) => Some(configured),
            (Some(surface), None) => Some(set_up_surface(
                surface,
                adapter,
                device,
                device_lost,
                surface.get_capabilities(adapter),
                size,
                previous.map(|renderer| renderer.config.present_mode),
                window_on_wayland(window),
                previous.is_none(),
            )?),
            (None, _) => None,
        };
        let (config, present_modes, hdr_output) = if let Some((config, caps)) = configured {
            let hdr_output = hdr::output(&caps);
            if previous.is_none() {
                log::info!(
                    "Horizon renderer: HDR output {}",
                    hdr_output.map_or("not offered by this display", hdr::Output::name)
                );
            }
            (config, caps.present_modes, hdr_output)
        } else {
            let bgra_ok = adapter
                .get_texture_format_features(wgpu::TextureFormat::Bgra8Unorm)
                .allowed_usages
                .contains(wgpu::TextureUsages::RENDER_ATTACHMENT);
            let format = if bgra_ok {
                wgpu::TextureFormat::Bgra8Unorm
            } else {
                wgpu::TextureFormat::Rgba8Unorm
            };
            let view_formats = if adapter
                .get_downlevel_capabilities()
                .flags
                .contains(wgpu::DownlevelFlags::VIEW_FORMATS)
            {
                vec![format]
            } else {
                Vec::new()
            };
            let config = wgpu::SurfaceConfiguration {
                // Bound by the splitscreen compositor where it draws the frame on a window
                // whose surface takes no copies (`gfx/compositor.rs`).
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC
                    | wgpu::TextureUsages::COPY_DST,
                format,
                width: size.width.clamp(1, max_side),
                height: size.height.clamp(1, max_side),
                present_mode: wgpu::PresentMode::Immediate,
                desired_maximum_frame_latency: 2,
                alpha_mode: wgpu::CompositeAlphaMode::Opaque,
                view_formats,
                color_space: wgpu::SurfaceColorSpace::default(),
            };
            let hdr_output = hdr::offscreen_output();
            // Only where one is named: splitscreen's views draw offscreen too.
            if let Some(output) = hdr_output
                && previous.is_none()
            {
                log::info!(
                    "Horizon renderer: HDR output {} offscreen (HORIZON_HDR_OUTPUT)",
                    output.name()
                );
            }
            (config, Vec::new(), hdr_output)
        };
        let offscreen = surface
            .is_none()
            .then(|| Renderer::offscreen_target(device, &config));
        let float_ok = draws_frame(adapter.get_texture_format_features(LINEAR_FRAME));
        if request.linear_pack && !float_ok {
            log::warn!(
                "Horizon renderer: the device can't draw a float frame; the shader API 0.2 pack runs on the 8-bit one"
            );
        }
        let frame_gen_supported = frame_gen::FrameGen::supported(adapter, device);
        let coverage_ok = hud_coverage::supported(
            device.limits().max_color_attachments,
            adapter.get_downlevel_capabilities().flags,
            adapter.get_texture_format_features(hud_coverage::FORMAT),
        );
        let hdr_driver = surface.is_some().then(|| output::window_driver(info));
        let output_caps = output::OutputCapabilities {
            hdr: hdr_output,
            float_frame: float_ok,
            hud_layer: coverage_ok,
            held: output::held(settings, hdr_driver.as_deref()),
        };
        output_caps.log_missing_hdr_frame(previous.is_none());
        let frame = output::resolve_frame(settings, request, output_caps, display, config.format);
        Ok(Self {
            config,
            present_modes,
            offscreen,
            frame_gen_supported,
            hdr_driver,
            output_caps,
            frame,
            max_side,
            suspended: !drawable_size(size.width, size.height, max_side),
        })
    }
}
