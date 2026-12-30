//! The level chunk alias and custom topology hooks.

use std::sync::Arc;

/// The level chunk alias hook remains available for legacy whole-chunk mappings.
/// A topology uses [`level_chunk_topology_for`] and the complete mapping helper below.
#[horizon_mod_api_macros::replaceable]
pub fn level_chunk_alias_for(
    dimension: &str,
    seed: i64,
) -> Option<Arc<dyn horizon_core::chunk_alias::ChunkAlias>> {
    let _ = (dimension, seed);
    None
}

/// The custom coordinate topology registered for `dimension`, if one exists.
///
/// This is separate from [`level_chunk_alias_for`] so existing native mixins keep
/// their original ABI. A topology maps complete block coordinates across seams.
#[horizon_mod_api_macros::replaceable]
pub fn level_chunk_topology_for(
    dimension: &str,
    seed: i64,
) -> Option<Arc<dyn horizon_core::chunk_topology::ChunkTopology>> {
    let _ = (dimension, seed);
    None
}

/// The complete level coordinate mapping, combining the legacy alias hook and
/// the registered public topology.
pub fn level_mapping_for(
    dimension: &str,
    seed: i64,
) -> horizon_core::chunk_alias::LevelAlias {
    let topology = level_chunk_topology_for(dimension, seed).or_else(|| {
        let id = mod_api::__private::dimension_topology(dimension)?;
        mod_api::__private::chunk_topology(&id)
    });
    horizon_core::chunk_alias::LevelAlias::with_topology(
        level_chunk_alias_for(dimension, seed),
        horizon_core::chunk_topology::LevelTopology::new(topology),
    )
}
