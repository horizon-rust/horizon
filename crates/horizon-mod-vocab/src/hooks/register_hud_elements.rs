//! The `register_hud_elements` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

// catalog-order: append
pub trait Hooks {
    /// The HUD elements a mod adds with a parent (Fabric's `HudElementRegistry` attach): push a
    /// `HudElement` per element, its id `<mod id>:<path>`, its `GuiLayerPlacement` and its
    /// parent, the layer or element id whose cancel hides it. Asked once at start, on the
    /// client. `gui_layer_draw` draws each element between `gui_layer_pre` and
    /// `gui_layer_post` like a layer; canceling the parent in `gui_layer_pre` hides the element
    /// that frame, while canceling the element leaves the parent untouched. A child placed
    /// before a mod layer or element parent still skips when that parent is canceled; a child
    /// placed before a vanilla parent keeps drawing in order, and vanilla cancel applies to
    /// children placed after it. Inheritance follows cancel only, not a parent that simply
    /// does not draw this frame. An unknown
    /// parent, the element itself or a parent cycle is logged and the element is left out.
    /// Registration order between layers and elements does not matter: resolution happens
    /// after all are collected.
    #[notes = r#"## HUD elements

`Hooks::register_hud_elements` is the client registration-phase counterpart of Fabric's
`HudElementRegistry` attach. It receives a `RegistrationContext`, once at client startup, and
collects a `HudElement` per element: an id `<mod id>:<path>`, a `GuiLayerPlacement` and a
`parent`, the id of a layer or element whose cancel hides it. `GuiLayerPlacement` keeps its
existing meaning: it changes only where the element sits in the layer order, never whether it
draws. A parent names a vanilla layer (the ids `Hooks::gui_layer_pre` lists), a registered
`GuiLayer`, or another `HudElement`. An id in vanilla's namespace, not of that form, registered
already, or with a parent that is unknown, the element itself or a cycle is logged and left
out.

Each frame the HUD shows, every element is drawn in the layer order. Cancel the parent in
`Hooks::gui_layer_pre` and the element skips pre, draw and post that frame; cancel the element
and the parent is untouched. A child placed before a mod layer or element parent still skips
when that parent is canceled; a child placed before a vanilla parent keeps drawing in order,
and vanilla cancel applies to children placed after it. Grandchildren inherit through the
chain, while sibling subtrees are independent.
Inheritance follows cancel only: a parent that simply does not draw this frame, such as
vehicle health off a mount, leaves the element drawing. Existing `gui_layer_pre` handlers need
no knowledge of children. Camera overlays are not GUI layers and cannot be parents.
Registration order between layers and elements does not matter, since resolution happens after
all are collected."#]
    #[hook(
        side = "client",
        contract = "collect",
        out = "elements",
        context = "registration",
        fabric = "HudElementRegistry"
    )]
    fn register_hud_elements();
}
