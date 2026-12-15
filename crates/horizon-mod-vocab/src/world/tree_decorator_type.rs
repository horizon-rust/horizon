//! Tree decorator types a native mod registers: a `TreeDecorator` of its own, named by a
//! `minecraft:tree` configured feature's `decorators` list as `{"type": "modid:catkin", ...}`.
//! The mod hands the game a config schema and a placer once at startup
//! ([`register_tree_decorator_type`](crate::Registrar::register_tree_decorator_type)); the
//! tree's trunk and foliage placers stay the game's own, and only the decorator step runs the
//! mod's code, after the tree's blocks are placed, as `TreeDecorator.place(Context)` does.
//!
//! The game reads each decorator's config itself, against the schema, while worldgen data
//! loads: no mod code runs to decode. The mod's code runs on the worldgen worker threads and for
//! sapling growth, so a type keeps no mutable state and sees only the [`TreeDecoratorContext`] it
//! is lent.
use crate::{
    BlockKey, BlockMetadata, BlockState, DatapackEntry, DatapackField, FeatureError,
    world::random::RandomSource,
};
use std::sync::Arc;

/// A mod's tree decorator type. Implemented once, kept by the game, and called from many worker
/// threads at once.
///
/// It must place deterministically (the same tree, config and draws give the same blocks on every
/// thread and every run) and must not panic: a panic is not caught and takes the game's crash
/// path, naming the mod and the type.
pub trait TreeDecoratorType: Send + Sync + 'static {
    /// `TreeDecorator.place(Context)`. `logs`, `leaves` and `roots` are the tree's placed
    /// positions, each sorted by Y as vanilla's `TreeDecorator.Context` gives them (`logs()`,
    /// `leaves()`, `roots()`). Read the decorator's own config with
    /// [`TreeDecoratorContext::config`]. An `Err` fails this tree, which the game reports as it
    /// does a vanilla decorator that fails.
    fn place(
        &self,
        context: &mut dyn TreeDecoratorContext,
        logs: &[[i32; 3]],
        leaves: &[[i32; 3]],
        roots: &[[i32; 3]],
    ) -> Result<(), FeatureError>;
}

/// What a [`TreeDecoratorType`] sees while it places: the tree's world, the decorator's decoded
/// config and the tree's decorator random.
///
/// A read or write the world refuses ends the tree: the remaining reads answer `None`, the writes
/// `false`, and the game reports the failure as it does a vanilla tree's.
pub trait TreeDecoratorContext {
    /// Immutable block metadata, safe to borrow on this worker; build states with
    /// [`BlockState::with`] and read their properties with [`BlockState::property`].
    fn metadata(&self) -> &dyn BlockMetadata;
    /// The decorator object's own fields (`{"type": "mymod:cocoon_tree", "chance": 0.2}` has
    /// `chance`), decoded by the game against the schema the type registered with: one value per
    /// schema field, defaults filled in.
    fn config(&self) -> &DatapackEntry;
    /// The tree's decorator random: the draws come in call order, as vanilla's
    /// `TreeDecorator.Context.random()` hands them out.
    fn random(&mut self) -> &mut dyn RandomSource;
    /// `Context.isAir`: whether the block at `pos` is air.
    fn is_air(&mut self, pos: [i32; 3]) -> bool;
    /// The state at `pos`, or `None` once a read or write failed.
    fn block(&mut self, pos: [i32; 3]) -> Option<BlockState>;
    /// `Context.setBlock`: writes `state` at `pos` through the tree's own setter, so the block
    /// is one of the tree's decorations. `false` once the tree failed, or when `state` is not one
    /// the game knows.
    fn set_block(&mut self, pos: [i32; 3], state: BlockState) -> bool;
    /// The block's default state. Resolve it once per placement rather than per block.
    fn state(&self, block: BlockKey) -> BlockState;
    /// The block's default state with each named property set to the given value; a property the
    /// block lacks, or a value it can't take, is left at its default.
    fn state_with(&self, block: BlockKey, properties: &[(&str, &str)]) -> BlockState;
}

/// A registered tree decorator type.
pub(crate) struct TreeDecoratorTypeInfo {
    pub(crate) id: Box<str>,
    /// The `[mod] id` of the mod that registered it, for a crash report to name.
    pub(crate) mod_id: &'static str,
    /// The schema every decorator of this type's config is decoded against.
    pub(crate) config: Arc<[DatapackField]>,
    pub(crate) decorator_type: Arc<dyn TreeDecoratorType>,
}

/// One registered tree decorator type, as the game's startup adapter reads it.
// hidden: the game's startup adapter reads the registered types; mods declare them through the registrar.
// no wire: native-only, read by the game's startup adapter in-process; a wasm mod can't register a
// tree decorator type
// exhaustive: built only here, by [`tree_decorator_type_declarations`]
#[doc(hidden)]
pub struct TreeDecoratorTypeDeclaration {
    /// The namespaced id (`mymod:catkin`).
    pub id: &'static str,
    /// The `[mod] id` of the mod that registered it.
    pub mod_id: &'static str,
    /// The config schema.
    pub config: Arc<[DatapackField]>,
    /// The mod's placer.
    pub decorator_type: Arc<dyn TreeDecoratorType>,
}

/// Registered tree decorator types for the hidden game integration boundary.
// hidden: the game's startup adapter reads the registered types; mods declare them through the registrar.
#[doc(hidden)]
pub fn tree_decorator_type_declarations() -> Vec<TreeDecoratorTypeDeclaration> {
    crate::parts::installed_tree_decorator_type_list()
        .iter()
        .map(|info| TreeDecoratorTypeDeclaration {
            id: &info.id,
            mod_id: info.mod_id,
            config: info.config.clone(),
            decorator_type: info.decorator_type.clone(),
        })
        .collect()
}
