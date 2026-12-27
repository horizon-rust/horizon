//! Custom finite or seam-aware chunk coordinate topologies.

use std::sync::Arc;

/// The engine-owned topology contract implemented by a native mod.
///
/// The same object is called by game and worldgen worker threads and must be
/// deterministic and safe to share. See [`horizon_core::chunk_topology::ChunkTopology`]
/// for the coordinate contract.
pub use horizon_core::chunk_topology::ChunkTopology;

/// A registered API topology, before the game installs its level mapping.
pub(crate) struct ChunkTopologyInfo {
    pub(crate) id: Box<str>,
    pub(crate) topology: Arc<dyn ChunkTopology>,
}

/// The topology with `id`, if a native mod registered one.
// hidden: the game-side level opener resolves topology registrations; mods register them through the registrar.
#[doc(hidden)]
pub fn chunk_topology(id: &str) -> Option<Arc<dyn ChunkTopology>> {
    crate::parts::installed_chunk_topology_list()
        .iter()
        .find(|info| *info.id == *id)
        .map(|info| info.topology.clone())
}

/// The installed topology declarations, for the game-side level opener.
// hidden: the game-side level opener consumes native topology registrations; mods declare them through the registrar.
#[doc(hidden)]
pub fn chunk_topology_declarations() -> Vec<(String, Arc<dyn ChunkTopology>)> {
    crate::parts::installed_chunk_topology_list()
        .iter()
        .map(|info| (info.id.to_string(), info.topology.clone()))
        .collect()
}
