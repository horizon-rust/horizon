//! The `advancements_all_loaded` hook: declarations the mod API generator reads (see `hooks/mod.rs`).
// catalog-order: append-1

pub trait Hooks {
    /// The advancement tree is installed and readable (Fabric's
    /// `AdvancementEvents.ALL_LOADED`); `reload` is false on a world's first
    /// open and true after `/reload` rebuilt the tree, and `ids` names every
    /// advancement in the tree, in tree order. The place to read the tree or
    /// rebuild caches derived from it.
    ///
    /// Fires on the server after `tags_updated`'s `ServerDataLoad`. On a
    /// first open the tree normally loads on a background thread; when a mod
    /// listens for this notice, that load is joined before the notice fires,
    /// so the tree is readable inside it. With no listener the first open
    /// keeps its asynchronous load untouched. A listener cannot cancel or
    /// change anything.
    ///
    /// Runs in the normal World phase, so `host.advancement(id)` reads the
    /// tree inside the callback. On a first open it fires after the world
    /// has finished loading.
    #[hook(side = "server", contract = "listen", fabric = "AdvancementEvents.ALL_LOADED")]
    fn advancements_all_loaded();
}
