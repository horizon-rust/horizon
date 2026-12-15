//! Towing: a declared general entity pulled behind another entity, and the block collision a
//! general entity moves with.

use crate::EntityRef;

/// What `Entity.move(MoverType.SELF, delta)` made of a general entity's move: the movement its
/// block collision allowed and what it touched.
#[derive(Clone, Copy, Debug, PartialEq, horizon_mod_api_macros::Wire)]
pub struct EntityMoved {
    /// The movement that was applied, after collision and the step up.
    pub delta: [f64; 3],
    /// Whether the entity ended on a block (a downward move that was stopped).
    pub on_ground: bool,
    /// Whether a horizontal axis was cut short (`Entity.horizontalCollision`).
    pub horizontal_collision: bool,
    /// Whether the vertical axis was cut short (`Entity.verticalCollision`).
    pub vertical_collision: bool,
}

/// How a general entity follows the entity it is hitched to (Nifty Carts'
/// `AbstractDrawnEntity.pulledTick`, Farm and Charm's `AbstractTowableEntity`). Build one with
/// [`TowSpec::new`] and set the public fields that differ.
#[derive(Clone, Copy, Debug, PartialEq, horizon_mod_api_macros::Wire)]
#[non_exhaustive]
pub struct TowSpec {
    /// How far the entity trails behind the puller's centre line, before half the puller's width
    /// (`AbstractDrawnEntity.getSpacing`).
    pub spacing: f64,
    /// The hitch: how far in front of the puller's yaw its attachment point is (the `r` of
    /// `getRelativeTargetVec`, 0.2 for a cart).
    pub hitch: f64,
    /// The dead band around the rest distance inside which the entity does not correct itself
    /// (`Math.abs(diff) < r`, 0.2 for a cart).
    pub slack: f64,
    /// The rest distance never goes below this (`Math.max(spacing + 0.5 * width, 1.0)`).
    pub minimum_rest: f64,
    /// The puller is let go when it is this much farther than the rest distance before the move
    /// (`diff > 2.0`).
    pub release_before: f64,
    /// The puller is let go when, after the move, it is this much farther than the rest distance
    /// (`length > relativeSpacing + 1.0`).
    pub release_after: f64,
    /// The highest step the entity climbs (`Entity.maxUpStep`).
    pub step_height: f64,
    /// Whether the entity tilts to the line to its puller (`shouldPitch`: a plow or a cart).
    pub follow_pitch: bool,
    /// Whether it falls while towed (`!isNoGravity`).
    pub gravity: bool,
}

impl TowSpec {
    /// A tow with Nifty Carts' numbers: hitch 0.2, slack 0.2, rest distance at least 1, let go
    /// 2 blocks beyond it before a move and 1 after, a 1.2-block step, gravity, no pitch.
    pub fn new(spacing: f64) -> Self {
        Self {
            spacing,
            hitch: 0.2,
            slack: 0.2,
            minimum_rest: 1.0,
            release_before: 2.0,
            release_after: 1.0,
            step_height: 1.2,
            follow_pitch: false,
            gravity: true,
        }
    }
}

/// Why the engine let a tow go.
#[derive(Clone, Copy, Debug, PartialEq, Eq, horizon_mod_api_macros::Wire)]
#[non_exhaustive]
pub enum TowEnd {
    /// The puller is gone: removed, unloaded or in another level.
    PullerGone,
    /// The puller was farther than `release_before` past the rest distance before the move.
    TooFar,
    /// After the move the puller was farther than `release_after` past the rest distance.
    LeftBehind,
    /// The move was stopped by a wall and the line to the puller is blocked
    /// (`AbstractDrawnEntity.shouldRemovePulling`).
    Blocked,
}

/// A tow as the last tick left it.
#[derive(Clone, Copy, Debug, PartialEq, horizon_mod_api_macros::Wire)]
pub struct TowState {
    /// The puller.
    pub puller: EntityRef,
    /// The distance from the entity to its attachment point on the puller, after the last move.
    pub distance: f64,
    /// What the last tick's move did (zero before the first tick).
    pub moved: EntityMoved,
    /// Why the engine stopped towing, once it did: the tow then stays listed (and still)
    /// until the mod calls `entity_untow`, so a poll cannot miss it.
    pub ended: Option<TowEnd>,
}
