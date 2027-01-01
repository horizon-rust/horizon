//! Continuous rotation of a single compound about its entity's feet.
//! A clear turn must be proved for the entire interval, including the space
//! outside both endpoint boxes. A failed check never publishes a partial pose.

use super::*;
use horizon_world::block_collision_scan::{BlockCollisionScan, scan_cells};
use mod_api::ColliderBox;
use std::f64::consts::{FRAC_PI_4, PI, TAU};

/// Follow the shorter yaw arc, keeping the requested sign on a half turn.
/// Reduce even an unbounded stored yaw using the same radians as the renderer.
fn angles(rotation: [f32; 2]) -> [f64; 2] {
    rotation.map(|v| {
        let angle = f64::from(v).to_radians();
        angle.sin().atan2(angle.cos())
    })
}

struct Turn<'a> {
    part: &'a ColliderBox,
    pivot: Vec3,
    from: [f64; 2],
    delta: [f64; 2],
    deviation: Vec3,
}

impl Turn<'_> {
    fn pose(&self, t: f64) -> OrientedBox {
        let angles = std::array::from_fn(|i| self.from[i] + t * self.delta[i]);
        CompoundCollider::pose(self.pivot, angles)(self.part)
    }

    /// Linear interpolation of each corner differs from its true arc by
    /// at most max|x''| * dt² / 8 in each coordinate. For Ry(yaw) Rx(pitch),
    /// differentiating twice gives a norm bound R * (|yaw'| + |pitch'|)².
    /// Y depends on pitch alone, so a yaw turn can slide along a flat floor.
    fn margin(&self, dt: f64) -> Vec3 {
        self.deviation.scale(dt * dt)
    }

    fn clear(
        &self,
        obstacle: &OrientedBox,
        [lo, hi]: [f64; 2],
        [start, end]: [&OrientedBox; 2],
        depth: u8,
        remaining: &mut usize,
    ) -> bool {
        if *remaining == 0 {
            return false;
        }
        *remaining -= 1;
        if start.separated_along_chord(end, obstacle, self.margin(hi - lo)) {
            return true;
        }
        if depth == 0 {
            return false;
        }
        let t = lo.midpoint(hi);
        let middle = self.pose(t);
        self.clear(obstacle, [lo, t], [start, &middle], depth - 1, remaining)
            && self.clear(obstacle, [t, hi], [&middle, end], depth - 1, remaining)
    }
}

impl<W> EntityCollisions<'_, W>
where
    W: BlockCollisionWorld<Error = io::Error> + EntityMovementWorld<Error = io::Error>,
{
    /// Check the blocks, collidable entities and border used for a compound
    /// move. Split large arcs to keep the broad phase close to the moving box.
    pub fn can_rotate_compound(
        &mut self,
        collider: &CompoundCollider,
        pivot: Vec3,
        before: [f32; 2],
        after: [f32; 2],
    ) -> Result<bool> {
        let from = angles(before);
        let to = angles(after);
        let mut yaw = to[0] - from[0];
        if (yaw.abs() - PI).abs() < 1.0e-12 {
            yaw = PI.copysign(f64::from(after[0]) - f64::from(before[0]));
        } else if yaw.abs() > PI {
            yaw -= TAU.copysign(yaw);
        }
        let pitch = to[1] - from[1];
        let angle = yaw.abs() + pitch.abs();
        if !pivot.is_finite() || !angle.is_finite() {
            return Ok(false);
        }
        if angle < 1.0e-12 {
            return Ok(true);
        }
        let steps = (angle / FRAC_PI_4).ceil() as u32;
        let mut cells_left = 1_000_000_usize;
        let mut checks_left = 65_536;
        for part in collider.boxes() {
            let length = |[x, y, z]: [f64; 3]| Vec3::new(x, y, z).length();
            let radius = length(part.center) + 0.5 * length(part.size);
            let horizontal = angle * angle;
            let turn = Turn {
                part,
                pivot,
                from,
                delta: [yaw, pitch],
                deviation: Vec3::new(horizontal, pitch * pitch, horizontal).scale(radius / 8.0),
            };
            let mut start = turn.pose(0.0);
            for step in 0..steps {
                let lo = f64::from(step) / f64::from(steps);
                let hi = f64::from(step + 1) / f64::from(steps);
                let end = turn.pose(hi);
                let area = start
                    .bounds()
                    .union_bounds(end.bounds())
                    .inflate(turn.margin(hi - lo));
                let cells = scan_cells(area).ok_or("invalid rotation bounds")?;
                let Some(left) = cells_left.checked_sub(cells) else {
                    return Ok(false);
                };
                cells_left = left;

                let mut clear = |other: &OrientedBox| {
                    turn.clear(other, [lo, hi], [&start, &end], 20, &mut checks_left)
                };
                for other in self.oriented_collisions(area) {
                    if !clear(&other) {
                        return Ok(false);
                    }
                }
                // Clip the infinite border walls to the finite swept bounds.
                let mut clear_shape = |shape: &VoxelShape| {
                    shape.boxes().iter().all(|b| {
                        !b.intersects(area) || clear(&OrientedBox::from(b.intersect(area)))
                    })
                };
                let id = EntityIdentity(0);
                for shape in self.entity_collisions(id, area)? {
                    if !clear_shape(&shape) {
                        return Ok(false);
                    }
                }
                // The movement border uses distance from the entity, so the
                // extent must include the pivot even for a tiny offset part.
                let reach = area.union_bounds(Aabb::new(pivot, pivot));
                if let Some(border) = self.movement_border(id, reach)?
                    && !clear_shape(&border)
                {
                    return Ok(false);
                }
                if !self.scan_finds_nothing(area) {
                    let context = CollisionContext::position(start.bounds().min_position().y);
                    for hit in BlockCollisionScan::new(self, context, area, false, cells)? {
                        if !clear_shape(&hit?.shape) {
                            return Ok(false);
                        }
                    }
                }
                start = end;
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tip(radius: f64) -> ColliderBox {
        ColliderBox::new([0.0, 0.0, radius], [0.0001; 3])
    }

    fn post(x: f64, y: f64, z: f64) -> EntityObstacle {
        Aabb::of_size(Vec3::new(x, y, z), Vec3::new(0.0001, 0.0001, 0.0001)).into()
    }

    fn turn(
        parts: &[ColliderBox],
        obstacles: &[EntityObstacle],
        from: [f32; 2],
        to: [f32; 2],
    ) -> bool {
        let mut scene = EntityCollisions {
            blocks: EmptyCollisions,
            entities: obstacles,
            border: None,
        };
        let body = CompoundCollider::new(parts).unwrap();
        scene
            .can_rotate_compound(&body, Vec3::ZERO, from, to)
            .unwrap()
    }

    #[test]
    fn a_thin_offset_tip_cannot_skip_a_post_between_clear_poses() {
        let arms = [tip(-5.0), tip(5.0)];
        let sweep = |post| turn(&arms, &[post], [0.0; 2], [-90.0, 0.0]);
        // A 3-4-5 triangle puts this post on the arc, away from the midpoint.
        assert!(!sweep(post(3.0, 0.0, 4.0)));
        assert!(sweep(post(3.0006, 0.0, 4.0008)));
        assert!(sweep(post(0.0, 0.0, 0.0)));
        assert!(!turn(&arms, &[post(3.0, 0.0, 4.0)], [-90.0, 0.0], [0.0; 2]));
    }

    #[test]
    fn a_centered_blade_sweeps_its_ends_even_when_the_center_stays_fixed() {
        let blade = ColliderBox::new([0.0; 3], [0.01, 0.2, 10.0]).rotated([0.0, 1.0, 0.0, 1.0]);
        let sweep = |z| turn(&[blade], &[post(2.94, 0.0, z)], [0.0; 2], [90.0, 0.0]);
        assert!(!sweep(3.92));
        assert!(sweep(-3.92));
    }

    #[test]
    fn yaw_wraps_through_zero_and_whole_turns_do_not_sweep() {
        let parts = [tip(5.0)];
        let faces =
            |yaw: f32, to: f32, z| turn(&parts, &[post(0.0, 0.0, z)], [yaw, 0.0], [to, 0.0]);
        assert!(!faces(359.9, 0.2, 5.0));
        assert!(!faces(0.2, 359.9, 5.0));
        assert!(faces(359.9, 0.2, -5.0));
        assert!(faces(0.0, 360.0, -5.0));
        assert!(faces(360.0, 0.0, -5.0));
        assert!(!turn(
            &parts,
            &[post(-5.0, 0.0, 0.0)],
            [0.0; 2],
            [180.0, 0.0]
        ));
        assert!(turn(
            &parts,
            &[post(-5.0, 0.0, 0.0)],
            [0.0; 2],
            [-180.0, 0.0]
        ));
    }

    #[test]
    fn simultaneous_pitch_and_yaw_check_the_actual_oriented_parts() {
        let rotor = [tip(5.0)];
        // At 45 degrees down and 45 degrees east the tip passes through
        // (2.5, -5/sqrt(2), 2.5). Place an angled bar there, then lift it.
        let bar = CompoundCollider::new(&[
            ColliderBox::new([0.0; 3], [1.0, 0.0001, 0.0001]).rotated([0.0, 1.0, 0.0, 1.0])
        ])
        .unwrap();
        let sweep = |y| {
            let obstacle = bar.at(Vec3::new(2.5, y, 2.5), [45.0, 0.0]);
            turn(&rotor, &[obstacle], [0.0; 2], [-90.0, 90.0])
        };
        assert!(!sweep(-3.53553));
        assert!(sweep(-3.52));
    }

    #[test]
    fn sliding_on_a_floor_is_clear_but_a_tilt_into_it_is_not() {
        let arm = ColliderBox::new([0.0, 0.5, 3.0], [3.0, 1.0, 0.5]).rotated([0.0, 1.0, 0.0, 1.0]);
        let floor = Aabb::new(Vec3::new(-5.0, -1.0, -5.0), Vec3::new(5.0, 0.0, 5.0));
        let sweep = |pitch| turn(&[arm], &[floor.into()], [0.0; 2], [120.0, pitch]);
        assert!(sweep(0.0));
        assert!(sweep(-10.0));
        assert!(!sweep(0.1));
    }

    #[test]
    fn a_small_turn_can_cross_the_border_far_from_its_pivot() {
        let border = BorderGeometry::new([0.0; 2], 8.0, 100).unwrap();
        let mut scene = EntityCollisions::with_border(EmptyCollisions, &border, [0.0; 2]);
        let mut sweep = |radius| {
            let body = CompoundCollider::new(&[tip(radius)]).unwrap();
            scene
                .can_rotate_compound(&body, Vec3::ZERO, [89.0, 0.0], [91.0, 0.0])
                .unwrap()
        };
        assert!(!sweep(4.0001));
        assert!(sweep(3.9999));
    }

    #[test]
    fn an_oversized_scan_is_refused_even_without_entities() {
        let large = ColliderBox::new([0.0; 3], [128.0; 3]);
        assert!(!turn(&[large], &[], [0.0; 2], [1.0, 0.0]));
    }
}
