//! The `block_state_property_add` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// A mod block needs a custom state property. `block_id` is the block
    /// identifier, `property_name` is the property name, `default_value` is
    /// the default value. Fires on the server when a mod block is registered
    /// and needs custom properties (powered, active, progress).
    #[hook(
        side = "server",
        contract = "listen",
        scope = "block",
        key = "block_id",
        neoforge = "none (vanilla Block has no property add event; NeoForge adds no extension)"
    )]
    fn block_state_property_add(
        block_id: &str,
        property_name: &str,
        default_value: &str,
    );
}
