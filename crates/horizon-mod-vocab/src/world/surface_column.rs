//! Surface column hooks a native mod registers: code the surface stage runs once for every
//! column of a chunk whose biome the mod named, as a mixin into `SurfaceSystem.buildSurface`
//! does in a Java mod (Nature's Spirit builds its sugi and stratified desert pillars this way).
//! The mod hands the game the biomes it cares about and the world noises it reads once at startup
//! ([`register_surface_column_hook`](crate::Registrar::register_surface_column_hook)); the game
//! looks the noises up by id when a world opens, as `RandomState.getOrCreateNoise` does, so a
//! hook reads the same noise values a surface rule of that world would.
//!
//! The hook runs on the worldgen worker threads, many chunks at once, so it keeps no mutable state
//! and sees only the [`SurfaceColumnContext`] it is lent.
use crate::{BlockMetadata, BlockState};
use std::sync::Arc;

/// A mod's surface column hook. Implemented once, kept by the game, and called from many worker
/// threads at once.
///
/// It must write deterministically (the same world seed and column give the same blocks on every
/// thread and every run) and must not panic: a panic is not caught and takes the game's crash
/// path, naming the mod.
pub trait SurfaceColumnHook: Send + Sync + 'static {
    /// Called once for each column of a chunk's surface stage whose biome is one the hook was
    /// registered for, right before the stage's own eroded-badlands step and its surface rules
    /// (the point a Java mixin at the first `matchesKey` of `SurfaceSystem.buildSurface` sees).
    /// Earlier columns of the chunk are finished, later ones are not started.
    fn column(&self, context: &mut dyn SurfaceColumnContext);
}

/// What a [`SurfaceColumnHook`] sees for one column: where it is, its biome, the world's named
/// noises and the column's blocks.
pub trait SurfaceColumnContext {
    /// Immutable block metadata, safe to borrow on this worker; read blocks' names and
    /// properties through it.
    fn metadata(&self) -> &dyn BlockMetadata;
    /// The column's world X.
    fn x(&self) -> i32;
    /// The column's world Z.
    fn z(&self) -> i32;
    /// The first free Y above the column's `WORLD_SURFACE_WG` heightmap (`getHeight + 1`, the
    /// `h` of `SurfaceSystem.buildSurface`), read before the hook ran.
    fn surface_y(&self) -> i32;
    /// The lowest block Y of the chunk being built.
    fn min_y(&self) -> i32;
    /// The id of the column's biome (`natures_spirit:sugi_forest`), read at the column's
    /// surface (`x`, `surface_y`, `z`) as the stage reads it.
    fn biome(&self) -> &str;
    /// The level's default block (`NoiseGeneratorSettings.defaultBlock`: stone in the overworld),
    /// the state a Java mixin gets as `SurfaceSystem.defaultState`.
    fn default_block(&self) -> BlockState;
    /// The value of the `index`th noise the hook was registered with (`NormalNoise.getValue`) of
    /// this world at (`x`, `y`, `z`). An index past the list answers `0.0`.
    fn noise(&self, index: usize, x: f64, y: f64, z: f64) -> f64;
    /// Whether `state` is one of the air blocks.
    fn is_air(&self, state: BlockState) -> bool;
    /// The column's block at `y` (`BlockColumn.getBlock`): air outside the chunk's height, so a
    /// walk down past [`min_y`](Self::min_y) ends there. `None` once a read or write failed.
    fn block(&mut self, y: i32) -> Option<BlockState>;
    /// Write `state` at `y` of the column (`BlockColumn.setBlock`), keeping the chunk's
    /// heightmaps current as the stage's own writes do; a `y` outside the chunk's height is
    /// ignored. `false` where the state is not one the game knows, or once a read failed.
    fn set_block(&mut self, y: i32, state: BlockState) -> bool;
}

/// A registered surface column hook.
pub(crate) struct SurfaceColumnHookInfo {
    /// The `[mod] id` of the mod that registered it, for a crash report to name.
    pub(crate) mod_id: &'static str,
    /// The biomes the hook runs in, namespaced ids.
    pub(crate) biomes: Box<[Box<str>]>,
    /// The world noises the hook reads, by namespaced id, in the order [`SurfaceColumnContext::noise`] indexes.
    pub(crate) noises: Box<[Box<str>]>,
    pub(crate) hook: Arc<dyn SurfaceColumnHook>,
}

/// One registered surface column hook, as the game's startup adapter reads it.
// hidden: the game's startup adapter reads the registered hooks; mods declare them through the registrar.
// no wire: native-only, read by the game's startup adapter in-process; a wasm mod can't register a
// surface column hook
// exhaustive: built only here, by [`surface_column_hook_declarations`]
#[doc(hidden)]
pub struct SurfaceColumnHookDeclaration {
    /// The `[mod] id` of the mod that registered it.
    pub mod_id: &'static str,
    /// The biomes the hook runs in.
    pub biomes: &'static [Box<str>],
    /// The world noises the hook reads.
    pub noises: &'static [Box<str>],
    /// The mod's hook.
    pub hook: Arc<dyn SurfaceColumnHook>,
}

/// Registered surface column hooks for the hidden game integration boundary.
// hidden: the game's startup adapter reads the registered hooks; mods declare them through the registrar.
#[doc(hidden)]
pub fn surface_column_hook_declarations() -> Vec<SurfaceColumnHookDeclaration> {
    crate::parts::installed_surface_column_hook_list()
        .iter()
        .map(|info| SurfaceColumnHookDeclaration {
            mod_id: info.mod_id,
            biomes: &info.biomes,
            noises: &info.noises,
            hook: info.hook.clone(),
        })
        .collect()
}
