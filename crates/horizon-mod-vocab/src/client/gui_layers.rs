//! HUD layers a native mod adds among vanilla's (NeoForge's `RegisterGuiLayersEvent`).

/// A HUD layer a native mod registers once at start: its id and where it goes.
#[derive(Clone, Debug, PartialEq, Eq)]
// exhaustive: a mod builds it with a literal, an id and a placement
#[derive(horizon_mod_api_macros::Wire)]
pub struct GuiLayer {
    /// `<namespace>:<path>` in a namespace other than vanilla's, like `mymod:compass`.
    pub id: String,
    /// Where it goes in the layer order.
    pub placement: GuiLayerPlacement,
}

/// A HUD element a native mod registers once at start (Fabric's `HudElement`): a layer
/// like a `GuiLayer`, plus the layer or element it is visible under. One rule for vanilla
/// layers, mod layers and elements, wherever the element is placed: an element is visible
/// in a frame only when every ancestor was drawn as a layer that frame and was not canceled
/// in `gui_layer_pre`. A parent that simply does not draw that frame (vehicle health off a
/// mount, crosshair in third person, selected item name for a spectator, chat while the
/// chat screen is open, anything while the HUD is hidden) hides the element, exactly as a
/// cancel does. `gui_layer_pre` always fires at the layer's own place in the order, never
/// early. An element placed before an ancestor is asked (pre, draw, post) only after that
/// ancestor resolves visible, and its drawing lands at its own place in the order; when an
/// ancestor is hidden or absent the element is not asked at all that frame. Canceling the
/// element itself leaves the parent and siblings untouched. Placement changes only where
/// the element sits, never whether it draws.
#[derive(Clone, Debug, PartialEq, Eq)]
// exhaustive: a mod builds it with a literal, an id, a placement and a parent
#[derive(horizon_mod_api_macros::Wire)]
pub struct HudElement {
    /// `<namespace>:<path>` in a namespace other than vanilla's, like `mymod:badge`.
    pub id: String,
    /// Where it goes in the layer order.
    pub placement: GuiLayerPlacement,
    /// The layer or element id this element is visible under: a vanilla layer, a
    /// registered `GuiLayer`, or another `HudElement`. An unknown, self or cycle parent is
    /// refused and logged and the element is left out.
    pub parent: String,
}

impl Default for HudElement {
    /// A default element has no id and no parent, so it is refused at registration
    /// until both are filled in.
    fn default() -> Self {
        Self {
            id: String::new(),
            placement: GuiLayerPlacement::AboveAll,
            parent: String::new(),
        }
    }
}

/// Where a mod's HUD layer goes, the four orderings of `RegisterGuiLayersEvent`.
#[derive(Clone, Debug, PartialEq, Eq)]
// exhaustive: NeoForge's four orderings, matched without a wildcard
#[derive(horizon_mod_api_macros::Wire)]
pub enum GuiLayerPlacement {
    /// Below every other layer, the crosshair included (`registerBelowAll`).
    BelowAll,
    /// Right below the layer with this id (`registerBelow`): a vanilla layer, like
    /// `minecraft:hotbar`, or one pushed before this one.
    Below(String),
    /// Right above the layer with this id (`registerAbove`), with the same rule.
    Above(String),
    /// Above every other layer, the tab list included (`registerAboveAll`).
    AboveAll,
}
