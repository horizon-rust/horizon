//! The `register_hud_elements` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

// catalog-order: append
pub trait Hooks {
    /// The HUD elements a mod adds with a parent (Fabric's `HudElementRegistry` attach): push a
    /// `HudElement` per element, its id `<mod id>:<path>`, its `GuiLayerPlacement` and its
    /// parent, the layer or element id it is visible under. Asked once at start, on the
    /// client. One rule for vanilla layers, mod layers and elements, wherever placed: an
    /// element is visible in a frame only when every ancestor was drawn as a layer that frame
    /// and was not canceled in `gui_layer_pre`. A parent that simply does not draw that frame
    /// (vehicle health off a mount, crosshair in third person, selected item name for a
    /// spectator, chat while the chat screen is open, anything while the HUD is hidden) hides
    /// the element, exactly as a cancel does. `gui_layer_pre` always fires at the layer's own
    /// place in the order, never early. An element placed before an ancestor is asked (pre,
    /// draw, post) only after that ancestor resolves visible, and its drawing lands at its own
    /// place in the order; when an ancestor is hidden or absent the element is not asked at all
    /// that frame. Canceling the element itself leaves the parent and siblings untouched;
    /// grandchildren inherit through the chain. An unknown, self or cycle parent is refused and
    /// logged and the element is left out. Registration order does not matter, and placement
    /// changes only where the element sits, never whether it draws.
    #[notes = r#"## HUD elements

`Hooks::register_hud_elements` is the client registration-phase counterpart of Fabric's
`HudElementRegistry` attach. It receives a `RegistrationContext`, once at client startup, and
collects a `HudElement` per element:
an id `<mod id>:<path>`, a `GuiLayerPlacement` and a `parent`, the layer or element id it
is visible under. One rule for vanilla layers, mod layers and elements, wherever the
element is placed: an element is visible in a frame only when every ancestor was drawn
as a layer that frame and was not canceled in `gui_layer_pre`. A parent that simply does
not draw that frame (vehicle health off a mount, crosshair in third person, selected
item name for a spectator, chat while the chat screen is open, anything while the HUD is
hidden) hides the element, exactly as a cancel does. `gui_layer_pre` always fires at the
layer's own place in the order, never early. An element placed before an ancestor is
asked (pre, draw, post) only after that ancestor resolves visible, and its drawing lands
at its own place in the order; when an ancestor is hidden or absent the element is not
asked at all that frame. Canceling the element itself leaves the parent and siblings
untouched, and grandchildren inherit through the chain. `GuiLayerPlacement` changes only
where the element sits, never whether it draws. A parent names a vanilla layer (the ids
`Hooks::gui_layer_pre` lists), a registered `GuiLayer`, or another `HudElement`. An id
in vanilla's namespace, not of that form, registered already, or with a parent that is
unknown, the element itself or a cycle is refused and logged and the element is left
out. Registration order between layers and elements does not matter, since resolution
happens after all are collected. Existing `gui_layer_pre` handlers need no knowledge of
children. Camera overlays are not GUI layers and cannot be parents."#]
    #[hook(
        side = "client",
        contract = "collect",
        out = "elements",
        context = "registration",
        fabric = "HudElementRegistry"
    )]
    fn register_hud_elements();
}
