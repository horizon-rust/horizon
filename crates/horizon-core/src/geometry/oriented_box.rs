//! Oriented cuboids for movement. The axis order, stepping and grounding decisions
//! stay with the ordinary mover. Only the distance it can go on one axis differs.

use super::{Aabb, Axis, COLLISION_EPSILON, Direction, Vec3};

const BASIS: [Vec3; 3] = [
    Vec3::new(1.0, 0.0, 0.0),
    Vec3::new(0.0, 1.0, 0.0),
    Vec3::new(0.0, 0.0, 1.0),
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrientedBox {
    center: Vec3,
    half: Vec3,
    axes: [Vec3; 3],
    bounds: Aabb,
}

impl From<Aabb> for OrientedBox {
    fn from(bounds: Aabb) -> Self {
        Self {
            center: bounds.center(),
            half: bounds.size().scale(0.5),
            axes: BASIS,
            bounds,
        }
    }
}

impl OrientedBox {
    /// The three axes are the rotated unit basis, in X, Y, Z order.
    pub fn new(center: Vec3, half: Vec3, axes: [Vec3; 3]) -> Self {
        let mut result = Self {
            center,
            half,
            axes,
            bounds: Aabb::new_ordered(center, center),
        };
        let [x, y, z] = BASIS.map(|axis| result.radius(axis));
        let reach = Vec3::new(x, y, z);
        result.bounds = Aabb::new_ordered(center.subtract(reach), center.add_vector(reach));
        result
    }

    pub fn bounds(&self) -> Aabb {
        self.bounds
    }

    pub fn moved(&self, delta: Vec3) -> Self {
        Self {
            center: self.center.add_vector(delta),
            bounds: self.bounds.move_by(delta),
            ..*self
        }
    }

    /// The part guaranteed to remain occupied after a small position error.
    pub fn inset(&self, distance: f64) -> Option<Self> {
        let half = self.half.subtract(Vec3::new(distance, distance, distance));
        (half.x > 0.0 && half.y > 0.0 && half.z > 0.0)
            .then(|| Self::new(self.center, half, self.axes))
    }

    fn radius(&self, direction: Vec3) -> f64 {
        self.axes[0].dot(direction).abs() * self.half.x
            + self.axes[1].dot(direction).abs() * self.half.y
            + self.axes[2].dot(direction).abs() * self.half.z
    }

    /// Separating axis test. A separating plane can be normal to a face of
    /// either box or to an edge of each. Parallel edges add no direction.
    fn projections(&self, other: &Self, mut visit: impl FnMut(Vec3, f64, f64) -> bool) -> bool {
        let offset = self.center.subtract(other.center);
        let edges = self
            .axes
            .into_iter()
            .flat_map(|a| other.axes.map(|b| a.cross(b)));
        self.axes
            .into_iter()
            .chain(other.axes)
            .chain(edges)
            .all(|axis| {
                let squared = axis.length_squared();
                if squared < 1.0e-24 {
                    return true;
                }
                let n = axis.scale(1.0 / squared.sqrt());
                visit(n, offset.dot(n), self.radius(n) + other.radius(n))
            })
    }

    /// A single separating plane proves the entire path clear when each
    /// corner stays within `deviation` of the line between its two poses.
    /// Failure to find such a plane leaves the interval undecided.
    pub fn separated_along_chord(&self, end: &Self, obstacle: &Self, deviation: Vec3) -> bool {
        let offset = end.center.subtract(obstacle.center);
        !self.projections(obstacle, |n, gap, reach| {
            // Project the component-wise error box onto this fixed plane.
            // Use the same tolerance for a sliding contact as `collide`.
            let margin =
                n.x.abs() * deviation.x + n.y.abs() * deviation.y + n.z.abs() * deviation.z
                    - COLLISION_EPSILON;
            gap.abs() < reach + margin
                || gap.signum() * offset.dot(n) < end.radius(n) + obstacle.radius(n) + margin
        })
    }

    pub fn intersects(&self, bounds: Aabb) -> bool {
        self.bounds.intersects(bounds)
            && self.projections(&bounds.into(), |_, gap, reach| gap.abs() < reach)
    }

    /// Test a lookahead segment in the part's local frame. A ray touching
    /// only the outer face leaves the interior clear.
    pub fn crosses_segment(&self, from: Vec3, to: Vec3) -> bool {
        let origin = from.subtract(self.center);
        let delta = to.subtract(from);
        let (mut enter, mut exit) = (0.0_f64, 1.0_f64);
        for (axis, half) in self
            .axes
            .into_iter()
            .zip([self.half.x, self.half.y, self.half.z])
        {
            let at = axis.dot(origin);
            let speed = axis.dot(delta);
            if speed.abs() < 1.0e-12 {
                if at.abs() >= half {
                    return false;
                }
                continue;
            }
            let a = (-half - at) / speed;
            let b = (half - at) / speed;
            enter = enter.max(a.min(b));
            exit = exit.min(a.max(b));
            if enter >= exit {
                return false;
            }
        }
        true
    }

    /// How far a moving block must push this part along `direction` to
    /// separate them. For overlapping boxes this is the earliest exit from
    /// any projection, including the side faces of a slanted part.
    pub fn push_out(&self, block: Aabb, direction: Direction) -> Option<f64> {
        if !self.bounds.intersects(block) {
            return None;
        }
        let [x, y, z] = direction.normal().map(f64::from);
        let step = Vec3::new(x, y, z);
        let mut exit = f64::INFINITY;
        let inside = Self::from(block).projections(self, |n, gap, reach| {
            if gap.abs() >= reach - COLLISION_EPSILON {
                return false;
            }
            let speed = n.dot(step);
            if speed.abs() > 1.0e-12 {
                exit = exit.min((gap + reach * speed.signum()) / speed);
            }
            true
        });
        inside.then_some(exit)
    }

    /// Clip the translation of `moving` toward this box on one world axis.
    /// Each projection gives an open interval of overlapping distances. Only
    /// their intersection stops the mover. Starting inside permits escape, as
    /// for a voxel box, and sliding along a touching face remains free.
    pub fn collide(&self, axis: Axis, moving: &Self, amount: f64) -> f64 {
        if amount.abs() < COLLISION_EPSILON {
            return 0.0;
        }
        let sign = amount.signum();
        let delta = BASIS[axis as usize].scale(amount);
        if !self.bounds.intersects(moving.bounds.expand_towards(delta)) {
            return amount;
        }
        let mut enter = f64::NEG_INFINITY;
        let mut exit = amount.abs();
        let hits = self.projections(moving, |n, gap, reach| {
            let speed = n.component(axis) * sign;
            if speed.abs() < 1.0e-12 {
                return gap.abs() < reach - COLLISION_EPSILON;
            }
            let a = (gap - reach) / speed;
            let b = (gap + reach) / speed;
            enter = enter.max(a.min(b));
            exit = exit.min(a.max(b));
            exit > enter.max(0.0)
        });
        if hits && enter >= -COLLISION_EPSILON {
            if enter < COLLISION_EPSILON {
                0.0
            } else {
                enter * sign
            }
        } else {
            amount
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::FRAC_1_SQRT_2 as C;

    #[test]
    fn diagonal_beam_stops_at_its_face_and_leaves_the_corner_free() {
        let beam = OrientedBox::new(
            Vec3::ZERO,
            Vec3::new(2.0, 0.5, 0.25),
            [Vec3::new(C, 0.0, C), BASIS[1], Vec3::new(-C, 0.0, C)],
        );
        let body = Aabb::new(Vec3::new(-1.5, -0.5, 1.0), Vec3::new(-1.0, 0.5, 1.5));
        assert!(beam.bounds().intersects(body));
        assert!(!beam.intersects(body));
        // At contact z_min - x_max = sqrt(2) * beam half-width.
        let distance = 2.0 - 0.25 * 2.0_f64.sqrt();
        assert!((beam.collide(Axis::X, &body.into(), 8.0) - distance).abs() < 1.0e-10);
        assert!((beam.collide(Axis::Z, &body.into(), -8.0) + distance).abs() < 1.0e-10);
        assert_eq!(beam.collide(Axis::Y, &body.into(), -3.0), -3.0);
    }

    #[test]
    fn a_lookahead_ray_misses_the_empty_corner_of_a_beam() {
        let beam = OrientedBox::new(
            Vec3::new(0.5, 0.5, 1.8),
            Vec3::new(2.0, 0.5, 0.125),
            [Vec3::new(C, 0.0, C), BASIS[1], Vec3::new(-C, 0.0, C)],
        );
        let crosses = |z| beam.crosses_segment(Vec3::new(0.0, 0.51, z), Vec3::new(0.8, 0.51, z));
        assert!(!crosses(0.4));
        assert!(crosses(1.8));
    }

    #[test]
    fn a_body_already_on_a_slope_can_step_uphill() {
        let slope = OrientedBox::new(
            Vec3::ZERO,
            Vec3::new(3.0, C, 1.0),
            [Vec3::new(C, C, 0.0), Vec3::new(-C, C, 0.0), BASIS[2]],
        );
        let body = Aabb::new(Vec3::new(0.0, 1.5, 0.0), Vec3::new(0.5, 3.3, 0.5));
        let step = crate::geometry::try_resolve_step_movement_with_boxes(
            Vec3::new(0.1, -0.08, 0.0),
            body,
            0.6,
            true,
            &[slope],
            &mut Vec::<crate::geometry::VoxelShape>::new(),
            |_, _| Ok::<_, ()>(()),
        )
        .unwrap();
        assert!((step.x - 0.1).abs() < 1.0e-6 && (step.y - 0.1).abs() < 1.0e-6);
    }

    #[test]
    fn a_tilted_box_supports_a_body_at_the_local_height() {
        let slope = OrientedBox::new(
            Vec3::ZERO,
            Vec3::new(3.0, C, 1.0),
            [Vec3::new(C, C, 0.0), Vec3::new(-C, C, 0.0), BASIS[2]],
        );
        // Upper face y = x + 1. The right edge of the body is at x = 0.5.
        let body = Aabb::new(Vec3::new(0.0, 4.0, 0.0), Vec3::new(0.5, 5.0, 0.5));
        assert!((slope.collide(Axis::Y, &body.into(), -10.0) + 2.5).abs() < 1.0e-10);
        let landed = OrientedBox::from(body.move_by(Vec3::new(0.0, -2.5, 0.0)));
        assert_eq!(slope.collide(Axis::Y, &landed, -0.1), 0.0);
        assert_eq!(slope.collide(Axis::Z, &landed, 0.5), 0.5);
        assert_eq!(slope.collide(Axis::Y, &landed, 1.0), 1.0);
    }
}
