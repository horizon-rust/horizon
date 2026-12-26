//! The `block_state_property_update` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// A mod block's custom state property has changed. `block_id` is the
    /// block identifier, `property_name` is the property name, `old_value` is
    /// the previous value, `new_value` is the new value. Fires on the server
    /// when a custom property changes (powered state, active state, progress).
    #[hook(
        side = "server",
        contract = "listen",
        scope = "block",
        key = "block_id",
        neoforge = "none (vanilla Block has no property update event; NeoForge adds no extension)"
    )]
    fn block_state_property_update(
        block_id: &str,
        property_name: &str,
        old_value: &str,
        new_value: &str,
    );
}
