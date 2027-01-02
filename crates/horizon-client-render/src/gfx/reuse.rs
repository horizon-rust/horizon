//! Pipelines kept between the renderers built on one device. The start builds
//! three (the boot screen's, the title artwork's, the world's) and a resource
//! reload or a graphics option builds another; each compiled every shader
//! module and pipeline again, though most come out identical (the boot and
//! title renderers' entirely, the world's entity pipelines). On a driver that
//! compiles slowly (a cold shader cache, llvmpipe, a weak CPU) that was seconds
//! of the main thread before the title showed.
//!
//! An object is kept under its descriptor's `Debug` text: wgpu prints the
//! labels, sources, constants, formats and states, and a layout by what it
//! holds. A shader module it prints without its source, so a pipeline's key
//! holds its modules too and matches only the same ones.
use std::{
    collections::HashMap,
    hash::Hash,
    sync::{Mutex, PoisonError},
};

/// One map of kept objects with the generation each was last asked for in.
struct Kept<T, K = String> {
    map: Mutex<HashMap<K, (T, u32)>>,
}
impl<T, K> Default for Kept<T, K> {
    fn default() -> Self {
        Self {
            map: Mutex::new(HashMap::new()),
        }
    }
}
impl<T: Clone, K: Eq + Hash> Kept<T, K> {
    /// The object kept under `key`, else `make`'s, kept. The lock is not
    /// held while `make` compiles.
    fn get(&self, key: K, generation: u32, make: impl FnOnce() -> T) -> T {
        if let Some((object, used)) = self
            .map
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_mut(&key)
        {
            *used = generation;
            return object.clone();
        }
        let object = make();
        self.map
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, (object.clone(), generation));
        object
    }
    fn keep_only(&self, generation: u32) {
        self.map
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|_, (_, used)| *used == generation);
    }
    fn len(&self) -> usize {
        self.map
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }
}

/// A pipeline's descriptor as text, and its vertex and fragment stages' modules.
type PipelineKey = (String, [Option<wgpu::ShaderModule>; 2]);

/// The shader modules, layouts and pipelines of the device's renderers.
#[derive(Default)]
pub struct Reuse {
    generation: std::sync::atomic::AtomicU32,
    shaders: Kept<wgpu::ShaderModule>,
    bind_group_layouts: Kept<wgpu::BindGroupLayout>,
    pipeline_layouts: Kept<wgpu::PipelineLayout>,
    render: Kept<wgpu::RenderPipeline, PipelineKey>,
}

impl Reuse {
    /// A renderer starts building: what it asks for is kept, the rest is let
    /// go by [`Reuse::finish`].
    pub fn begin(&self) -> u32 {
        self.generation
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            .wrapping_add(1)
    }
    /// The renderer of `generation` is built: objects only older renderers
    /// used are dropped here (the renderers still alive hold their own).
    pub fn finish(&self, generation: u32) {
        self.shaders.keep_only(generation);
        self.bind_group_layouts.keep_only(generation);
        self.pipeline_layouts.keep_only(generation);
        self.render.keep_only(generation);
    }
    /// How many objects are kept.
    pub fn len(&self) -> usize {
        self.shaders.len()
            + self.bind_group_layouts.len()
            + self.pipeline_layouts.len()
            + self.render.len()
    }
    pub(super) fn current(&self) -> u32 {
        self.generation.load(std::sync::atomic::Ordering::Relaxed)
    }
    /// `device`'s `create_*` calls through this cache.
    pub fn on<'a>(&'a self, device: &'a wgpu::Device) -> On<'a> {
        On {
            reuse: self,
            device,
            generation: self.current(),
        }
    }
}

/// A device whose shader modules, layouts and render pipelines come from a
/// [`Reuse`] when one with the same descriptor is kept.
pub struct On<'a> {
    reuse: &'a Reuse,
    device: &'a wgpu::Device,
    generation: u32,
}
impl On<'_> {
    pub fn create_shader_module(
        &self,
        descriptor: wgpu::ShaderModuleDescriptor<'_>,
    ) -> wgpu::ShaderModule {
        let key = format!("{descriptor:?}");
        self.reuse.shaders.get(key, self.generation, || {
            self.device.create_shader_module(descriptor)
        })
    }
    pub fn create_bind_group_layout(
        &self,
        descriptor: &wgpu::BindGroupLayoutDescriptor<'_>,
    ) -> wgpu::BindGroupLayout {
        let key = format!("{descriptor:?}");
        self.reuse.bind_group_layouts.get(key, self.generation, || {
            self.device.create_bind_group_layout(descriptor)
        })
    }
    pub fn create_pipeline_layout(
        &self,
        descriptor: &wgpu::PipelineLayoutDescriptor<'_>,
    ) -> wgpu::PipelineLayout {
        let key = format!("{descriptor:?}");
        self.reuse.pipeline_layouts.get(key, self.generation, || {
            self.device.create_pipeline_layout(descriptor)
        })
    }
    pub fn create_render_pipeline(
        &self,
        descriptor: &wgpu::RenderPipelineDescriptor<'_>,
    ) -> wgpu::RenderPipeline {
        let fragment = descriptor.fragment.as_ref().map(|f| f.module.clone());
        let modules = [Some(descriptor.vertex.module.clone()), fragment];
        let key = (format!("{descriptor:?}"), modules);
        self.reuse.render.get(key, self.generation, || {
            self.device.create_render_pipeline(descriptor)
        })
    }
}

/// Whether `device`'s pipelines may be built side by side. GL compiles on the one context
/// wgpu locks, and panics after a second of waiting for it: there they are built in turn, as
/// on the web, which can't spawn threads.
pub(crate) fn side_by_side(device: &wgpu::Device) -> bool {
    !cfg!(target_arch = "wasm32") && device.adapter_info().backend != wgpu::Backend::Gl
}

/// A pipeline [`together!`] is building.
pub(crate) enum Job<'scope, T> {
    Done(T),
    Running(std::thread::ScopedJoinHandle<'scope, T>),
}
impl<'scope, T: Send + 'scope> Job<'scope, T> {
    /// `make`, on its own thread when `parallel` and the system gives one, else here and now.
    pub(crate) fn start<'env>(
        scope: &'scope std::thread::Scope<'scope, 'env>,
        parallel: bool,
        make: impl FnOnce() -> T + Copy + Send + 'scope,
    ) -> Self {
        if !parallel {
            return Self::Done(make());
        }
        std::thread::Builder::new()
            .name("horizon-worker-pipeline".into())
            // Drivers' shader compilers expect a main thread's stack.
            .stack_size(8 << 20)
            .spawn_scoped(scope, make)
            .map_or_else(|_| Self::Done(make()), Self::Running)
    }
    pub(crate) fn finish(self) -> T {
        match self {
            Self::Done(value) => value,
            Self::Running(thread) => thread
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
        }
    }
}

/// `let` bindings that don't read each other, each built on its own thread when `parallel`:
/// a driver compiles independent pipelines side by side, and the device takes calls from
/// any thread.
macro_rules! together {
    ($parallel:expr; $(let $name:ident = $make:expr;)+) => {
        let ($($name,)+) = std::thread::scope(|scope| {
            $(let $name = $crate::gfx::reuse::Job::start(scope, $parallel, || $make);)+
            ($($name.finish(),)+)
        });
    };
}
pub(crate) use together;

/// `make` of each of `items`, as [`together!`] builds its bindings.
pub(super) fn each<I: Copy + Send, T: Send, const N: usize>(
    parallel: bool,
    items: [I; N],
    make: impl Fn(I) -> T + Sync,
) -> [T; N] {
    let make = &make;
    std::thread::scope(|scope| {
        items
            .map(|item| Job::start(scope, parallel, move || make(item)))
            .map(Job::finish)
    })
}

#[cfg(test)]
mod tests {
    use super::Kept;

    /// A key asked for again gets the kept object without making one; what
    /// the latest generation did not ask for is let go when it finishes.
    #[test]
    fn kept_objects_are_shared_until_a_build_stops_asking() {
        let kept = Kept::<u32>::default();
        let made = std::cell::Cell::new(0);
        let make = |value| {
            made.set(made.get() + 1);
            value
        };
        assert_eq!(kept.get("a".into(), 1, || make(10)), 10);
        assert_eq!(kept.get("b".into(), 1, || make(20)), 20);
        kept.keep_only(1);
        assert_eq!(kept.len(), 2);
        // The next build asks for "a" only.
        assert_eq!(kept.get("a".into(), 2, || make(11)), 10);
        kept.keep_only(2);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept.get("b".into(), 3, || make(21)), 21);
        assert_eq!(made.get(), 3);
        // The build of 4 is refused: the next one gets nothing that it made.
        assert_eq!(kept.get("c".into(), 4, || make(30)), 30);
        kept.keep_only(3);
        assert_eq!(kept.get("c".into(), 5, || make(31)), 31);
        assert_eq!(kept.get("b".into(), 5, || make(22)), 21);
    }

    /// Terrain compiled again with another source (emissive overlays, `native_emissive::wanted`)
    /// has the same label and entry points: its pipelines are made with the new module.
    #[test]
    fn a_pipeline_is_kept_for_its_own_shader_only() {
        let _gpu = crate::gfx::test_gpu::lock();
        let Some((_, device, _)) = crate::gfx::test_gpu::optional_device() else {
            return;
        };
        let reuse = super::Reuse::default();
        let kept = reuse.on(&device);
        let pipeline = |red: &str| {
            let source = format!(
                "@vertex fn vs() -> @builtin(position) vec4<f32> {{ return vec4(0.0); }}
                @fragment fn fs() -> @location(0) vec4<f32> {{ return vec4({red}, 0.0, 0.0, 1.0); }}"
            );
            let module = kept.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("terrain"),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            });
            kept.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("solid"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: None,
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: None,
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::TextureFormat::Rgba8Unorm.into())],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let first = pipeline("0.25");
        assert_ne!(pipeline("0.75"), first);
        assert_eq!(pipeline("0.25"), first);
    }
}
