//! One program on the GPU.
use crate::{Error, Groups, Memory, Program, Step, gpu::Buffer, gpu::Gpu};
use ash::vk;
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering::Relaxed},
    },
};

/// A run may take this long; a real one takes milliseconds.
const PATIENCE: u64 = 5_000_000_000;

/// What one run is given and gives back, in host memory.
pub struct Frame {
    inputs: HashMap<&'static str, Buffer>,
    outputs: HashMap<&'static str, Buffer>,
}
impl Frame {
    /// The words of an input or an output. Not to be touched between a run's start and its end.
    pub fn words(&self, name: &str) -> &[AtomicU32] {
        (self.inputs.get(name))
            .or_else(|| self.outputs.get(name))
            .map_or(&[], Buffer::words)
    }
}
struct Shader {
    name: &'static str,
    pipeline: vk::Pipeline,
}
/// The memory of a kit, which it only has while it is awake.
struct Awake {
    buffers: HashMap<&'static str, Buffer>,
    frames: Vec<Arc<Frame>>,
}

/// A program, ready to run.
pub struct Kit {
    gpu: Arc<Gpu>,
    program: Program,
    fingerprint: u64,
    proven: bool,
    /// Whether the driver's folder says how this program did.
    settled: bool,
    queue: usize,
    shaders: Vec<Shader>,
    set_layout: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    sets: vk::DescriptorPool,
    set: vk::DescriptorSet,
    pool: vk::CommandPool,
    /// Every step up to the counted copies; then those.
    commands: [vk::CommandBuffer; 2],
    fence: vk::Fence,
    awake: Option<Awake>,
}

impl Kit {
    /// Compiles the program, which can take seconds the first time. It has no memory yet: see
    /// [`Self::wake`].
    pub fn open(gpu: &Arc<Gpu>, program: Program) -> Result<Self, Error> {
        let most = gpu.limits.max_per_stage_descriptor_storage_buffers;
        if program.bind.len() as u32 > most {
            return Err(format!("a shader of this device sees {most} buffers at most").into());
        }
        let fingerprint = program.fingerprint();
        let proven = gpu.proven(fingerprint)?;
        // From here on `Drop` cleans up whatever was made; destroying null handles is allowed.
        let mut kit = Self {
            gpu: gpu.clone(),
            program,
            fingerprint,
            proven,
            settled: proven,
            queue: gpu.queue(),
            shaders: Vec::new(),
            set_layout: vk::DescriptorSetLayout::null(),
            layout: vk::PipelineLayout::null(),
            sets: vk::DescriptorPool::null(),
            set: vk::DescriptorSet::null(),
            pool: vk::CommandPool::null(),
            commands: [vk::CommandBuffer::null(); 2],
            fence: vk::Fence::null(),
            awake: None,
        };
        kit.make()?;
        gpu.save_pipelines();
        Ok(kit)
    }
    fn make(&mut self) -> Result<(), Error> {
        let device = &self.gpu.device;
        let count = self.program.bind.len() as u32;
        // SAFETY: plain Vulkan calls on live handles and arguments. The shaders are this repository's, and
        // only ask for what `Gpu::able` checked.
        unsafe {
            self.fence = device.create_fence(&vk::FenceCreateInfo::default(), None)?;
            self.pool = device.create_command_pool(
                &vk::CommandPoolCreateInfo::default()
                    .queue_family_index(self.gpu.family)
                    .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
                None,
            )?;
            let commands = device.allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(self.pool)
                    .command_buffer_count(2),
            )?;
            self.commands = [commands[0], commands[1]];
            let bindings: Vec<_> = (0..count)
                .map(|i| {
                    vk::DescriptorSetLayoutBinding::default()
                        .binding(i)
                        .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                        .descriptor_count(1)
                        .stage_flags(vk::ShaderStageFlags::COMPUTE)
                })
                .collect();
            self.set_layout = device.create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),
                None,
            )?;
            let push = [vk::PushConstantRange::default()
                .stage_flags(vk::ShaderStageFlags::COMPUTE)
                .size(128)];
            self.layout = device.create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default()
                    .set_layouts(&[self.set_layout])
                    .push_constant_ranges(&push),
                None,
            )?;
            let sizes = [vk::DescriptorPoolSize {
                ty: vk::DescriptorType::STORAGE_BUFFER,
                descriptor_count: count,
            }];
            self.sets = device.create_descriptor_pool(
                &vk::DescriptorPoolCreateInfo::default()
                    .max_sets(1)
                    .pool_sizes(&sizes),
                None,
            )?;
            self.set = device.allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default()
                    .descriptor_pool(self.sets)
                    .set_layouts(&[self.set_layout]),
            )?[0];
            for (name, words) in &self.program.shaders {
                let info = vk::ShaderModuleCreateInfo::default().code(words);
                let module = device.create_shader_module(&info, None)?;
                let stage = vk::PipelineShaderStageCreateInfo::default()
                    .stage(vk::ShaderStageFlags::COMPUTE)
                    .module(module)
                    .name(c"main");
                let info = [vk::ComputePipelineCreateInfo::default()
                    .stage(stage)
                    .layout(self.layout)];
                let made = device.create_compute_pipelines(self.gpu.pipelines, &info, None);
                device.destroy_shader_module(module, None);
                self.shaders.push(Shader {
                    name,
                    pipeline: made.map_err(|(_, why)| why)?[0],
                });
            }
        }
        Ok(())
    }

    /// Whether this program has given the CPU's results on this device and driver before. Until it has,
    /// whoever uses it compares them, and says so with [`Self::prove`].
    pub fn proven(&self) -> bool {
        self.proven
    }
    pub fn prove(&mut self) {
        (self.proven, self.settled) = (true, true);
        self.gpu.prove(self.fingerprint);
    }
    /// Says that a result was not the CPU's: the program is refused from now on.
    pub fn refuse(&mut self) {
        self.settled = true;
        self.gpu.refuse(self.fingerprint);
    }

    /// Takes the memory the program needs, unless it has it. The frames are the program's inputs and
    /// outputs.
    pub fn wake(&mut self) -> Result<Vec<Arc<Frame>>, Error> {
        if let Some(awake) = &self.awake {
            return Ok(awake.frames.clone());
        }
        let gpu = &self.gpu;
        let mut buffers = HashMap::new();
        for (name, memory) in &self.program.buffers {
            let size = match memory {
                Memory::Gpu(size) | Memory::Input(size) => *size,
                Memory::Table(bytes) => (bytes.len() as u64).next_multiple_of(4).max(16),
                Memory::Output(_) => continue,
            };
            buffers.insert(*name, gpu.buffer(size, false)?);
        }
        let mut frames = Vec::new();
        for _ in 0..self.program.frames {
            let mut frame = Frame {
                inputs: HashMap::new(),
                outputs: HashMap::new(),
            };
            for (name, memory) in &self.program.buffers {
                match memory {
                    Memory::Input(size) => frame.inputs.insert(name, gpu.buffer(*size, true)?),
                    Memory::Output(size) => frame.outputs.insert(name, gpu.buffer(*size, true)?),
                    _ => continue,
                };
            }
            frames.push(Arc::new(frame));
        }
        for (i, name) in self.program.bind.iter().enumerate() {
            let buffer = find(&buffers, name)?;
            let info = [vk::DescriptorBufferInfo {
                buffer: buffer.handle,
                offset: 0,
                range: vk::WHOLE_SIZE,
            }];
            let write = [vk::WriteDescriptorSet::default()
                .dst_set(self.set)
                .dst_binding(i as u32)
                .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                .buffer_info(&info)];
            // SAFETY: the set is in no command buffer that still runs, and the buffer is live.
            unsafe { gpu.device.update_descriptor_sets(&write, &[]) };
        }
        self.fill(&buffers)?;
        self.awake = Some(Awake {
            buffers,
            frames: frames.clone(),
        });
        Ok(frames)
    }
    /// Gives the memory back until the next [`Self::wake`]; a frame's when its last user is done with it.
    pub fn sleep(&mut self) {
        self.awake = None;
    }
    /// Writes the tables.
    fn fill(&self, buffers: &HashMap<&'static str, Buffer>) -> Result<(), Error> {
        let tables: Vec<_> = (self.program.buffers.iter())
            .filter_map(|(name, memory)| match memory {
                Memory::Table(bytes) if !bytes.is_empty() => Some((*name, bytes)),
                _ => None,
            })
            .collect();
        let words = |bytes: &[u8]| bytes.len().div_ceil(4);
        let size = tables.iter().map(|(_, b)| words(b)).sum::<usize>().max(4);
        let staging = self.gpu.buffer(size as u64 * 4, true)?;
        let (device, at) = (&self.gpu.device, self.commands[0]);
        // SAFETY: the staging buffer holds every table one after the other, and is waited for.
        unsafe {
            device.begin_command_buffer(at, &vk::CommandBufferBeginInfo::default())?;
            let mut place = 0;
            for (name, bytes) in tables {
                for (to, from) in staging.words()[place..].iter().zip(bytes.chunks(4)) {
                    let mut word = [0; 4];
                    word[..from.len()].copy_from_slice(from);
                    to.store(u32::from_ne_bytes(word), Relaxed);
                }
                let region = vk::BufferCopy {
                    src_offset: place as u64 * 4,
                    dst_offset: 0,
                    size: words(bytes) as u64 * 4,
                };
                let to = find(buffers, name)?.handle;
                device.cmd_copy_buffer(at, staging.handle, to, &[region]);
                place += words(bytes);
            }
            self.gpu.barrier(at);
            device.end_command_buffer(at)?;
        }
        self.submit(at)
    }
    fn submit(&self, commands: vk::CommandBuffer) -> Result<(), Error> {
        let device = &self.gpu.device;
        // SAFETY: the command buffer is recorded and not in use, and is waited for; a device that doesn't
        // finish in time is waited for once more, since what it uses may be freed next.
        unsafe {
            device.reset_fences(&[self.fence])?;
            self.gpu.submit(self.queue, commands, self.fence)?;
            let done = device.wait_for_fences(&[self.fence], true, PATIENCE);
            if done == Err(vk::Result::TIMEOUT) {
                let _ = device.device_wait_idle();
            }
            Ok(done?)
        }
    }

    fn record(&self, awake: &Awake, frame: &Frame, used: &[(&str, u64)]) -> Result<(), Error> {
        let (gpu, at) = (&self.gpu, self.commands[0]);
        let buffer = |name: &str| {
            (awake.buffers.get(name))
                .or_else(|| frame.outputs.get(name))
                .ok_or_else(|| format!("no buffer {name}"))
        };
        let compute = vk::PipelineBindPoint::COMPUTE;
        // SAFETY: the handles live as long as the command buffer is used.
        unsafe {
            let device = &gpu.device;
            device.begin_command_buffer(at, &vk::CommandBufferBeginInfo::default())?;
            for (name, bytes) in used {
                let from = frame.inputs.get(name).ok_or("not an input")?;
                if *bytes > from.size {
                    return Err(format!("{name} is too long: {bytes} bytes").into());
                }
                if *bytes > 0 {
                    let region = vk::BufferCopy::default().size(*bytes);
                    device.cmd_copy_buffer(at, from.handle, buffer(name)?.handle, &[region]);
                }
            }
            let sets = [self.set];
            device.cmd_bind_descriptor_sets(at, compute, self.layout, 0, &sets, &[]);
            for step in &self.program.steps {
                gpu.barrier(at);
                match step {
                    Step::Fill(name, value) => {
                        let to = buffer(name)?.handle;
                        device.cmd_fill_buffer(at, to, 0, vk::WHOLE_SIZE, *value);
                    }
                    Step::Copy(from, to) => {
                        let (from, to) = (buffer(from)?, buffer(to)?);
                        let region = vk::BufferCopy::default().size(from.size.min(to.size));
                        device.cmd_copy_buffer(at, from.handle, to.handle, &[region]);
                    }
                    Step::CopyCounted { .. } => {}
                    Step::Run {
                        shader,
                        push,
                        groups,
                    } => {
                        let found = self.shaders.iter().find(|s| s.name == *shader);
                        let pipeline = found.ok_or("no such shader")?.pipeline;
                        device.cmd_bind_pipeline(at, compute, pipeline);
                        let mut bytes = [0u8; 128];
                        for (to, word) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(push) {
                            *to = word.to_ne_bytes();
                        }
                        let stage = vk::ShaderStageFlags::COMPUTE;
                        device.cmd_push_constants(at, self.layout, stage, 0, &bytes);
                        match *groups {
                            Groups::Direct([x, y, z]) => device.cmd_dispatch(at, x, y, z),
                            Groups::Indirect(name, word) => {
                                let from = buffer(name)?.handle;
                                device.cmd_dispatch_indirect(at, from, u64::from(word) * 4);
                            }
                        }
                    }
                }
            }
            gpu.barrier(at);
            device.end_command_buffer(at)?;
        }
        Ok(())
    }

    /// Every step once over the first `used` bytes of `frame`'s inputs. Its outputs then hold the results;
    /// the bytes of the counted ones come back in the steps' order.
    pub fn run(&mut self, frame: &Frame, used: &[(&str, u64)]) -> Result<Vec<u64>, Error> {
        let done = self.steps(frame, used);
        // An error counts as a failed try.
        self.settled |= done.is_err();
        done
    }
    fn steps(&self, frame: &Frame, used: &[(&str, u64)]) -> Result<Vec<u64>, Error> {
        let awake = self.awake.as_ref().ok_or("asleep")?;
        self.record(awake, frame, used)?;
        self.submit(self.commands[0])?;
        let (mut sizes, mut copies) = (Vec::new(), Vec::new());
        for step in &self.program.steps {
            let Step::CopyCounted {
                from,
                to,
                counts,
                word,
                unit,
            } = step
            else {
                continue;
            };
            let from = find(&awake.buffers, from)?;
            let to = find(&frame.outputs, to)?;
            let count = (frame.words(counts).get(*word)).ok_or("a count's place")?;
            let bytes = u64::from(count.load(Relaxed)) * unit;
            let bytes = bytes.min(from.size).min(to.size);
            sizes.push(bytes);
            if bytes > 0 {
                copies.push((from.handle, to.handle, bytes));
            }
        }
        if !copies.is_empty() {
            let (gpu, at) = (&self.gpu, self.commands[1]);
            // SAFETY: the pool lets a command buffer be recorded again, and it isn't in use.
            unsafe {
                gpu.device
                    .begin_command_buffer(at, &vk::CommandBufferBeginInfo::default())?;
                for (from, to, bytes) in copies {
                    let region = vk::BufferCopy::default().size(bytes);
                    gpu.device.cmd_copy_buffer(at, from, to, &[region]);
                }
                gpu.barrier(at);
                gpu.device.end_command_buffer(at)?;
            }
            self.submit(at)?;
        }
        Ok(sizes)
    }
}
fn find<'a>(buffers: &'a HashMap<&'static str, Buffer>, name: &str) -> Result<&'a Buffer, Error> {
    (buffers.get(name)).ok_or_else(|| format!("no buffer {name}").into())
}
impl Drop for Kit {
    fn drop(&mut self) {
        if !self.settled {
            self.gpu.forget(self.fingerprint);
        }
        let device = &self.gpu.device;
        // SAFETY: every run was waited for, so nothing is in use, and nothing is used after.
        unsafe {
            for shader in &self.shaders {
                device.destroy_pipeline(shader.pipeline, None);
            }
            device.destroy_pipeline_layout(self.layout, None);
            device.destroy_descriptor_set_layout(self.set_layout, None);
            device.destroy_descriptor_pool(self.sets, None);
            device.destroy_command_pool(self.pool, None);
            device.destroy_fence(self.fence, None);
        }
    }
}
