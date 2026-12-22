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
/// like a `GuiLayer`, plus the layer or element it inherits its visibility from. When
/// the parent is canceled in `gui_layer_pre` for a frame, this element skips pre, draw
/// and post that frame. A child placed before a mod layer or element parent still skips
/// when that parent is canceled; a child placed before a vanilla parent keeps drawing in
/// order, and vanilla cancel applies to children placed after it. Inheritance follows
/// cancel only: a parent that simply does not
/// draw this frame, such as vehicle health off a mount, leaves the element drawing.
/// Placement keeps its existing meaning and changes only where the element sits in the
/// layer order, never whether it draws.
#[derive(Clone, Debug, PartialEq, Eq)]
// exhaustive: a mod builds it with a literal, an id, a placement and a parent
#[derive(horizon_mod_api_macros::Wire)]
pub struct HudElement {
    /// `<namespace>:<path>` in a namespace other than vanilla's, like `mymod:badge`.
    pub id: String,
    /// Where it goes in the layer order.
    pub placement: GuiLayerPlacement,
    /// The layer or element id whose cancel hides this element: a vanilla layer, a
    /// registered `GuiLayer`, or another `HudElement`. An unknown parent, the element
    /// itself, or a parent cycle is logged and the element is left out.
    pub parent: String,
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
