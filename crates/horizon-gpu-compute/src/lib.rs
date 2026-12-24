//! Compute shaders beside the renderer: whole jobs of the game (terrain, light, meshes) that a GPU does
//! as the CPU would, bit for bit. They run on a Vulkan device of their own and its compute-only queues, so
//! the game's rendering keeps its queue, and any graphics API can draw meanwhile.
//!
//! [`spirv::Module`] finishes a shader for the game's data, [`Program`] says what is run over which
//! buffers, and [`Kit`] runs it. A GPU that can't do the arithmetic exactly is refused ([`Gpu::get`]); one
//! that nobody has seen do a program yet has to prove it first ([`Kit::proven`]).
#[cfg(any(target_os = "linux", windows))]
mod gpu;
#[cfg(any(target_os = "linux", windows))]
mod kit;
mod program;
pub mod spirv;
#[cfg(not(any(target_os = "linux", windows)))]
mod unsupported;

#[cfg(any(target_os = "linux", windows))]
pub use gpu::Gpu;
#[cfg(any(target_os = "linux", windows))]
pub use kit::{Frame, Kit};
pub use program::{Groups, Memory, Program, Step};
#[cfg(not(any(target_os = "linux", windows)))]
pub use unsupported::{Frame, Gpu, Kit};

pub type Error = Box<dyn std::error::Error + Send + Sync>;
