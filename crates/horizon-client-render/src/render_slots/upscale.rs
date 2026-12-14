//! Native-only renderer slot for external temporal upscalers (DLSS, XeSS, custom shaders).
//! Keeps `horizon-client-render` free of `unsafe` code and vendor SDK dependencies.

use std::sync::OnceLock;

/// Per-frame inputs and output target handed to an external upscaler mod ([`native_upscale`]).
///
/// The color encoding matches [`NativeUpscale::linear_light`]: when `true`, `color` and
/// `output` are linear-light HDR (`1.0` is paper white, highlights above `1.0` are preserved,
/// pre-exposure is [`NativeUpscale::exposure`]); when `false`, they are sRGB/gamma-encoded SDR.
#[non_exhaustive]
pub struct NativeUpscale<'a> {
    pub device: &'a wgpu::Device,
    pub queue: &'a wgpu::Queue,
    pub encoder: &'a mut wgpu::CommandEncoder,
    /// The jittered low-resolution world colour texture (`render_size`, `color_format`).
    pub color: &'a wgpu::Texture,
    pub color_view: &'a wgpu::TextureView,
    /// The world's depth texture (`render_size`, `Depth32Float`, reversed-Z: `1.0` near, `0.0` far).
    pub depth: &'a wgpu::Texture,
    pub depth_view: &'a wgpu::TextureView,
    /// Optional per-pixel object motion vectors (`Rgba16Float`, `previous_uv - current_uv`
    /// unjittered), `None` when not produced for this frame.
    pub object_motion: Option<&'a wgpu::TextureView>,
    /// Dedicated output texture (`output_size`, `Rgba16Float`,
    /// `RENDER_ATTACHMENT | TEXTURE_BINDING | STORAGE_BINDING | COPY_SRC | COPY_DST`).
    /// Never aliases Horizon's internal TAA history buffers.
    pub output: &'a wgpu::Texture,
    pub output_view: &'a wgpu::TextureView,
    /// Format of `color`.
    pub color_format: wgpu::TextureFormat,
    /// `true` when `color` and `output` are linear-light HDR (`1.0` = paper white, highlights > 1
    /// preserved); `false` for gamma-encoded SDR.
    pub linear_light: bool,
    pub render_size: [u32; 2],
    pub output_size: [u32; 2],
    /// Sub-pixel jitter applied to this frame's projection, in clip space.
    pub jitter_clip: [f32; 2],
    /// The same sub-pixel jitter in rendered pixels (Y down).
    pub jitter_pixels: [f32; 2],
    /// Unjittered current clip space to previous clip space reprojection matrix.
    pub reproject: [[f32; 4]; 4],
    /// `true` when temporal history is invalid (camera cut, resize, or handoff).
    pub reset: bool,
    /// Monotonic jitter frame index.
    pub index: u32,
    /// Pre-exposure scale (`1.0` baseline).
    pub exposure: f32,
    handled: bool,
}

impl<'a> NativeUpscale<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        device: &'a wgpu::Device,
        queue: &'a wgpu::Queue,
        encoder: &'a mut wgpu::CommandEncoder,
        color: &'a wgpu::Texture,
        color_view: &'a wgpu::TextureView,
        depth: &'a wgpu::Texture,
        depth_view: &'a wgpu::TextureView,
        object_motion: Option<&'a wgpu::TextureView>,
        output: &'a wgpu::Texture,
        output_view: &'a wgpu::TextureView,
        color_format: wgpu::TextureFormat,
        linear_light: bool,
        render_size: [u32; 2],
        output_size: [u32; 2],
        jitter_clip: [f32; 2],
        jitter_pixels: [f32; 2],
        reproject: [[f32; 4]; 4],
        reset: bool,
        index: u32,
        exposure: f32,
    ) -> Self {
        Self {
            device,
            queue,
            encoder,
            color,
            color_view,
            depth,
            depth_view,
            object_motion,
            output,
            output_view,
            color_format,
            linear_light,
            render_size,
            output_size,
            jitter_clip,
            jitter_pixels,
            reproject,
            reset,
            index,
            exposure,
            handled: false,
        }
    }

    /// Claim this frame as upscaled into [`Self::output`]. If not called, Horizon falls back to
    /// its built-in upscaler for this frame.
    pub fn mark_handled(&mut self) {
        self.handled = true;
    }

    /// Whether the mod claimed this frame via [`Self::mark_handled`].
    pub fn is_handled(&self) -> bool {
        self.handled
    }
}

/// The native provider's installed upscaler callback type.
pub type Draw = for<'a> fn(&mut NativeUpscale<'a>);

static SELECT: OnceLock<fn() -> Option<Draw>> = OnceLock::new();

/// Install the native upscaler selector before constructing the renderer.
pub fn install(select: fn() -> Option<Draw>) {
    let _ = SELECT.set(select);
}

/// Returns the active external upscaler callback if a native mod hooked it.
pub(crate) fn listener() -> Option<Draw> {
    SELECT.get().and_then(|select| select())
}

/// Whether an external upscaler is currently hooked.
pub fn is_installed() -> bool {
    listener().is_some()
}
