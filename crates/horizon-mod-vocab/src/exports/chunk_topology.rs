pub use world::chunk_topology::ChunkTopology;
mod __private {
    /// Topologies registered by native mods, for the game-side level opener.
    pub use crate::world::chunk_topology::{chunk_topology, chunk_topology_declarations};
}
