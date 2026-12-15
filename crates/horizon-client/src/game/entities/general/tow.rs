//! PURPOSE: the pure half of a towed general entity: `Entity.move`'s block collision with its step
//! up, and `AbstractDrawnEntity.pulledTick`'s follow plan, over plain boxes so both are tested
//! without a world.
//! WHY: general entities have no physics of their own, and a vehicle pulled by a horse or a
//! player (Nifty Carts' carts and plows, Farm and Charm's supply cart) needs the vanilla move
//! (axis order, step up, ground flags) and the pulled tick's spring toward its hitch.
//! REFS: vanilla `Entity.move`, `Entity.collide`, `Entity.collideBoundingBox`,
//! `Shapes.collide`, `Direction.Axis.axisStepOrder`; Nifty Carts 20.1.5
//! `AbstractDrawnEntity.pulledTick`, `getRelativeTargetVec`, `getYaw`, `getPitch`.
//! LOGS: none. READS-BY: `modding/native_entity_tow.rs`, `tick.rs`. ENDS-WHEN: general rows get
//! their own physics upstream.

use mod_api::{EntityMoved, EntityRef, TowEnd, TowSpec};

/// A box as `[min_x, min_y, min_z, max_x, max_y, max_z]`.
pub type Aabb = [f64; 6];

/// Boxes touching without overlap count as touching, as `Shapes.collide`'s epsilon does.
const EPSILON: f64 = 1.0e-7;

/// The box of an entity of `width` by `height` standing at `pos` (feet at its middle).
pub fn box_at(pos: [f64; 3], width: f64, height: f64) -> Aabb {
    let half = width / 2.0;
    [
        pos[0] - half,
        pos[1],
        pos[2] - half,
        pos[0] + half,
        pos[1] + height,
        pos[2] + half,
    ]
}

/// `AABB.expandTowards`: the box grown along `by`, on the side it points to.
pub fn expand_towards(bb: Aabb, by: [f64; 3]) -> Aabb {
    let mut out = bb;
    for axis in 0..3 {
        if by[axis] < 0.0 {
            out[axis] += by[axis];
        } else {
            out[axis + 3] += by[axis];
        }
    }
    out
}

/// `AABB.move`.
pub fn shifted(bb: Aabb, by: [f64; 3]) -> Aabb {
    [
        bb[0] + by[0],
        bb[1] + by[1],
        bb[2] + by[2],
        bb[3] + by[0],
        bb[4] + by[1],
        bb[5] + by[2],
    ]
}

/// The box a move of `movement` with a step of `step` can reach, which is all the boxes
/// `move_over` has to be given: the move itself, the step up and the drop back down (which ends
/// no lower than the move did).
pub fn reach(bb: Aabb, movement: [f64; 3], step: f64) -> Aabb {
    let mut out = expand_towards(bb, movement);
    out[4] += step.max(0.0);
    out
}

/// How far `bb` can move along `axis` by `d` before one of `boxes` stops it (`Shapes.collide`
/// along one axis).
fn clip_axis(bb: Aabb, boxes: &[Aabb], axis: usize, mut d: f64) -> f64 {
    let (a, b) = match axis {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    };
    for o in boxes {
        if bb[a + 3] <= o[a] + EPSILON
            || bb[a] >= o[a + 3] - EPSILON
            || bb[b + 3] <= o[b] + EPSILON
            || bb[b] >= o[b + 3] - EPSILON
        {
            continue;
        }
        if d > 0.0 && bb[axis + 3] <= o[axis] + EPSILON {
            d = d.min(o[axis] - bb[axis + 3]);
        } else if d < 0.0 && bb[axis] >= o[axis + 3] - EPSILON {
            d = d.max(o[axis + 3] - bb[axis]);
        }
    }
    d
}

/// `Entity.collideBoundingBox` over `boxes`: Y first, then the longer of X and Z
/// (`Direction.Axis.axisStepOrder`), each cut short by the boxes in its way.
pub fn collide_boxes(bb: Aabb, boxes: &[Aabb], movement: [f64; 3]) -> [f64; 3] {
    let mut bb = bb;
    let mut out = [0.0; 3];
    let order = if movement[0].abs() < movement[2].abs() {
        [1, 2, 0]
    } else {
        [1, 0, 2]
    };
    for axis in order {
        let d = clip_axis(bb, boxes, axis, movement[axis]);
        out[axis] = d;
        let mut by = [0.0; 3];
        by[axis] = d;
        bb = shifted(bb, by);
    }
    out
}

fn horizontal_sq(v: [f64; 3]) -> f64 {
    v[0] * v[0] + v[2] * v[2]
}

/// `Mth.equal`.
fn near(a: f64, b: f64) -> bool {
    (b - a).abs() < 1.0e-5
}

/// `Entity.collide` with `Entity.maxUpStep` `step` and `Entity.move`'s flags: the movement the
/// boxes allow, and whether it climbed a step, touched a wall or landed.
pub fn move_over(
    bb: Aabb,
    boxes: &[Aabb],
    movement: [f64; 3],
    step: f64,
    on_ground: bool,
) -> EntityMoved {
    let mut allowed = collide_boxes(bb, boxes, movement);
    let cut_x = movement[0] != allowed[0];
    let cut_y = movement[1] != allowed[1];
    let cut_z = movement[2] != allowed[2];
    let grounded = on_ground || (cut_y && movement[1] < 0.0);
    if step > 0.0 && grounded && (cut_x || cut_z) {
        let mut stepped = collide_boxes(bb, boxes, [movement[0], step, movement[2]]);
        let up = collide_boxes(
            expand_towards(bb, [movement[0], 0.0, movement[2]]),
            boxes,
            [0.0, step, 0.0],
        );
        if up[1] < step {
            let along = collide_boxes(shifted(bb, up), boxes, [movement[0], 0.0, movement[2]]);
            let along = [along[0] + up[0], along[1] + up[1], along[2] + up[2]];
            if horizontal_sq(along) > horizontal_sq(stepped) {
                stepped = along;
            }
        }
        if horizontal_sq(stepped) > horizontal_sq(allowed) {
            let down = collide_boxes(
                shifted(bb, stepped),
                boxes,
                [0.0, -stepped[1] + movement[1], 0.0],
            );
            allowed = [
                stepped[0] + down[0],
                stepped[1] + down[1],
                stepped[2] + down[2],
            ];
        }
    }
    let vertical = !near(movement[1], allowed[1]);
    EntityMoved {
        delta: allowed,
        on_ground: vertical && movement[1] < 0.0,
        horizontal_collision: !near(movement[0], allowed[0]) || !near(movement[2], allowed[2]),
        vertical_collision: vertical,
    }
}

/// `AbstractDrawnEntity.getYaw`: the yaw that faces `vec`, wrapped to -180..180.
pub fn yaw_of(vec: [f64; 3]) -> f32 {
    wrap_degrees((-vec[0].atan2(vec[2])).to_degrees()) as f32
}

/// `AbstractDrawnEntity.getPitch`.
pub fn pitch_of(vec: [f64; 3]) -> f32 {
    let flat = (vec[0] * vec[0] + vec[2] * vec[2]).sqrt();
    wrap_degrees((-vec[1].atan2(flat)).to_degrees()) as f32
}

/// `Mth.wrapDegrees`.
pub fn wrap_degrees(degrees: f64) -> f64 {
    let mut d = degrees % 360.0;
    if d >= 180.0 {
        d -= 360.0;
    }
    if d < -180.0 {
        d += 360.0;
    }
    d
}

/// What the tow reads of its puller.
#[derive(Clone, Copy, Debug)]
pub struct Puller {
    pub position: [f64; 3],
    /// Yaw in degrees.
    pub yaw: f64,
    pub width: f64,
    pub on_ground: bool,
}

/// The vector from the towed entity at `at` to its hitch on `puller` (`getRelativeTargetVec(1.0)`).
pub fn hitch_vector(at: [f64; 3], puller: &Puller, hitch: f64) -> [f64; 3] {
    let yaw = puller.yaw.to_radians();
    [
        puller.position[0] - at[0] - yaw.sin() * hitch,
        puller.position[1] - at[1],
        puller.position[2] - at[2] + yaw.cos() * hitch,
    ]
}

/// The rest distance to the hitch: `Math.max(spacing + 0.5 * width, 1.0)`.
pub fn rest_distance(spec: &TowSpec, puller_width: f64) -> f64 {
    (spec.spacing + 0.5 * puller_width).max(spec.minimum_rest)
}

fn length(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

/// What one pulled tick decided.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Plan {
    /// Let the puller go before moving.
    Release(TowEnd),
    /// Face `yaw`/`pitch` and move by `movement` (the fall and the spring, before collision).
    Move {
        yaw: f32,
        pitch: Option<f32>,
        movement: [f64; 3],
    },
}

/// `AbstractDrawnEntity.pulledTick` up to the move: the heading to the hitch, the fall, and the
/// correction toward the rest distance (none inside the slack).
pub fn plan(at: [f64; 3], puller: &Puller, spec: &TowSpec, fall: f64) -> Plan {
    let mut target = hitch_vector(at, puller, spec.hitch);
    let yaw = yaw_of(target);
    let pitch = spec.follow_pitch.then(|| pitch_of(target));
    if puller.on_ground {
        target[1] = 0.0;
    }
    let len = length(target);
    let rest = rest_distance(spec, puller.width);
    let diff = len - rest;
    if diff > spec.release_before {
        return Plan::Release(TowEnd::TooFar);
    }
    let mut movement = [0.0, fall, 0.0];
    if diff.abs() >= spec.slack && len > 0.0 {
        // `target - target.normalize() * (rest + slack * signum(diff))`
        let k = rest + spec.slack * diff.signum();
        for axis in 0..3 {
            movement[axis] += target[axis] - target[axis] / len * k;
        }
    }
    Plan::Move {
        yaw,
        pitch,
        movement,
    }
}

/// Whether the puller, after the move, is farther than the tow allows
/// (`length > relativeSpacing + 1.0`), and the distance measured.
pub fn left_behind(at: [f64; 3], puller: &Puller, spec: &TowSpec) -> (bool, f64) {
    let len = length(hitch_vector(at, puller, spec.hitch));
    (
        len > rest_distance(spec, puller.width) + spec.release_after,
        len,
    )
}

/// The delta movement's `y` of this tick: `Entity.tick` takes 0.08 off it each tick, with no drag,
/// and a landing or a ceiling (`Block.updateEntityAfterFallOn`) set it back to 0.
pub fn next_fall(fall: f64, gravity: bool) -> f64 {
    if gravity { fall - 0.08 } else { fall }
}

/// A tow a mod asked for, and what its last tick came to.
#[derive(Clone, Copy, Debug)]
pub struct TowEntry {
    pub puller: EntityRef,
    pub spec: TowSpec,
    /// The delta movement's `y` the next tick starts from.
    pub fall: f64,
    pub moved: EntityMoved,
    pub distance: f64,
    pub ended: Option<TowEnd>,
}

#[cfg(test)]
mod tests {
    use super::*;

    const FLOOR: Aabb = [-10.0, -1.0, -10.0, 10.0, 0.0, 10.0];

    fn cart(x: f64, y: f64, z: f64) -> Aabb {
        box_at([x, y, z], 1.3, 1.4)
    }

    /// A box falling onto a floor stops on it and counts as landed; one in the air does not.
    #[test]
    fn a_fall_stops_on_the_floor_and_lands() {
        let moved = move_over(cart(0.0, 0.3, 0.0), &[FLOOR], [0.0, -1.0, 0.0], 0.0, false);
        assert!((moved.delta[1] + 0.3).abs() < 1e-9);
        assert!(moved.on_ground && moved.vertical_collision && !moved.horizontal_collision);
        let air = move_over(cart(0.0, 5.0, 0.0), &[FLOOR], [0.0, -0.5, 0.0], 0.0, false);
        assert_eq!(air.delta, [0.0, -0.5, 0.0]);
        assert!(!air.on_ground && !air.vertical_collision);
    }

    /// A wall cuts the horizontal axis short and reports it; a move along it does not.
    #[test]
    fn a_wall_cuts_the_move_short() {
        let wall: Aabb = [2.0, 0.0, -5.0, 3.0, 3.0, 5.0];
        let bb = cart(0.0, 0.0, 0.0);
        let moved = move_over(bb, &[FLOOR, wall], [1.5, 0.0, 0.0], 0.0, true);
        assert!(
            (moved.delta[0] - (2.0 - 0.65)).abs() < 1e-9,
            "{:?}",
            moved.delta
        );
        assert!(moved.horizontal_collision && !moved.vertical_collision);
        let along = move_over(bb, &[FLOOR, wall], [0.0, 0.0, 1.5], 0.0, true);
        assert_eq!(along.delta, [0.0, 0.0, 1.5]);
        assert!(!along.horizontal_collision);
    }

    /// The axis order is Y first, then the longer of X and Z: a diagonal move into an inside
    /// corner stops each axis against its own wall.
    #[test]
    fn the_longer_horizontal_axis_goes_first() {
        let east: Aabb = [1.0, 0.0, -5.0, 2.0, 3.0, 5.0];
        let south: Aabb = [-5.0, 0.0, 1.0, 5.0, 3.0, 2.0];
        let bb = box_at([0.0, 0.0, 0.0], 0.2, 1.0);
        let moved = move_over(bb, &[FLOOR, east, south], [2.0, 0.0, 2.0], 0.0, true);
        assert!((moved.delta[0] - 0.9).abs() < 1e-9 && (moved.delta[2] - 0.9).abs() < 1e-9);
        assert_eq!(collide_boxes(bb, &[east], [0.5, 0.0, 0.0])[0], 0.5);
    }

    /// A step the box can climb is climbed when it stood on the ground; a wall taller than
    /// the step is not, and neither is a step in the air.
    #[test]
    fn a_step_is_climbed_only_from_the_ground_and_only_up_to_its_height() {
        let low: Aabb = [1.0, 0.0, -5.0, 6.0, 1.0, 5.0];
        let high: Aabb = [1.0, 0.0, -5.0, 6.0, 2.0, 5.0];
        let bb = cart(0.0, 0.0, 0.0);
        let up = move_over(bb, &[FLOOR, low], [1.0, 0.0, 0.0], 1.2, true);
        assert!((up.delta[0] - 1.0).abs() < 1e-9, "{:?}", up.delta);
        assert!((up.delta[1] - 1.0).abs() < 1e-9, "{:?}", up.delta);
        assert!(!up.horizontal_collision);
        let wall = move_over(bb, &[FLOOR, high], [1.0, 0.0, 0.0], 1.2, true);
        assert!(wall.delta[1].abs() < 1e-9 && wall.delta[0] < 1.0);
        assert!(wall.horizontal_collision);
        let air = move_over(
            cart(0.0, 3.0, 0.0),
            &[FLOOR, low],
            [1.0, 0.0, 0.0],
            1.2,
            false,
        );
        assert_eq!(air.delta, [1.0, 0.0, 0.0]);
        let none = move_over(bb, &[FLOOR, low], [1.0, 0.0, 0.0], 0.0, true);
        assert!(none.delta[0] < 1.0 && none.delta[1].abs() < 1e-9);
    }

    /// `getYaw` and `getPitch`: facing +z is yaw 0, +x is -90, -x is 90; looking up is a
    /// negative pitch.
    #[test]
    fn headings_follow_the_vanilla_conventions() {
        assert!(yaw_of([0.0, 0.0, 1.0]).abs() < 1e-4);
        assert!((yaw_of([1.0, 0.0, 0.0]) + 90.0).abs() < 1e-4);
        assert!((yaw_of([-1.0, 0.0, 0.0]) - 90.0).abs() < 1e-4);
        assert!((pitch_of([0.0, 1.0, 1.0]) + 45.0).abs() < 1e-4);
        assert!((wrap_degrees(270.0) + 90.0).abs() < 1e-9);
        assert!((wrap_degrees(-190.0) - 170.0).abs() < 1e-9);
    }

    fn puller(x: f64, z: f64, yaw: f64) -> Puller {
        Puller {
            position: [x, 0.0, z],
            yaw,
            width: 1.3964844,
            on_ground: true,
        }
    }

    /// The hitch sits `hitch` in front of the puller along its yaw, and the rest distance
    /// is the spacing plus half the puller's width, never under the minimum.
    #[test]
    fn the_hitch_and_the_rest_distance() {
        let p = puller(0.0, 5.0, 0.0);
        let v = hitch_vector([0.0, 0.0, 0.0], &p, 0.2);
        assert!((v[2] - 5.2).abs() < 1e-9 && v[0].abs() < 1e-9);
        let spec = TowSpec::new(1.6);
        assert!((rest_distance(&spec, 1.4) - 2.3).abs() < 1e-9);
        assert_eq!(rest_distance(&TowSpec::new(0.1), 0.6), 1.0);
    }

    /// A tow at its rest distance (inside the slack) only falls; one too close is pushed
    /// away and one too far is drawn in, along the line to the hitch, to the rest distance
    /// plus or minus the slack.
    #[test]
    fn the_spring_draws_in_and_pushes_out_beyond_the_slack() {
        let spec = TowSpec::new(1.6);
        let rest = rest_distance(&spec, 1.3964844);
        let near_rest = puller(0.0, rest - 0.2 + 0.05, 0.0);
        let Plan::Move { movement, .. } = plan([0.0; 3], &near_rest, &spec, -0.0784) else {
            panic!("released");
        };
        assert_eq!(movement, [0.0, -0.0784, 0.0]);
        let far = puller(0.0, rest + 1.0, 0.0);
        let Plan::Move {
            movement,
            yaw,
            pitch,
        } = plan([0.0; 3], &far, &spec, 0.0)
        else {
            panic!("released");
        };
        assert!(yaw.abs() < 1e-4 && pitch.is_none());
        // length 1 + rest + 0.2 along z, drawn to rest + 0.2 from the hitch: moves 1.0
        assert!((movement[2] - 1.0).abs() < 1e-9, "{movement:?}");
        let close = puller(0.0, 0.2, 0.0);
        let Plan::Move { movement, .. } = plan([0.0; 3], &close, &spec, 0.0) else {
            panic!("released");
        };
        assert!(movement[2] < 0.0, "{movement:?}");
    }

    /// A puller farther than `release_before` past the rest distance is let go; the same
    /// number after the move is `left_behind`.
    #[test]
    fn a_puller_that_is_too_far_is_let_go() {
        let spec = TowSpec::new(1.6);
        let rest = rest_distance(&spec, 1.3964844);
        let far = puller(0.0, rest + 2.5, 0.0);
        assert_eq!(
            plan([0.0; 3], &far, &spec, 0.0),
            Plan::Release(TowEnd::TooFar)
        );
        let (gone, len) = left_behind([0.0; 3], &puller(0.0, rest + 1.5, 0.0), &spec);
        assert!(gone && len > rest + 1.0);
        assert!(!left_behind([0.0; 3], &puller(0.0, rest, 0.0), &spec).0);
    }

    /// A pitching entity follows the vertical line to its hitch when the puller is in the
    /// air; on the ground the vertical part of the pull is ignored but the pitch still follows.
    #[test]
    fn a_pitching_entity_tilts_to_its_hitch() {
        let mut spec = TowSpec::new(1.6);
        spec.follow_pitch = true;
        let mut up = puller(0.0, 3.0, 0.0);
        up.position[1] = 3.0;
        let Plan::Move {
            pitch, movement, ..
        } = plan([0.0; 3], &up, &spec, 0.0)
        else {
            panic!("released");
        };
        let expected = -(3.0f64).atan2(3.2).to_degrees();
        assert!(
            (f64::from(pitch.unwrap()) - expected).abs() < 1e-3,
            "{pitch:?}"
        );
        assert!(
            movement[1].abs() < 1e-9,
            "the vertical pull is dropped on the ground"
        );
    }

    /// Gravity takes 0.08 off the fall each tick, a no-gravity tow does not fall.
    #[test]
    fn the_fall_speed_follows_gravity() {
        assert!((next_fall(0.0, true) + 0.08).abs() < 1e-12);
        assert!((next_fall(-0.08, true) + 0.16).abs() < 1e-12);
        assert_eq!(next_fall(0.0, false), 0.0);
    }
}
