//! Collision for a moving compound. A general entity has zero step height.
//! Resolve one shared displacement on each axis before trying the next so
//! no part detaches or travels through a wall when another part stops first.

use super::*;
use horizon_core::geometry::{COLLISION_EPSILON, OrientedBox};
use horizon_world::{
    block_collision_scan::{BlockCollisionScan, scan_cells},
    entity_obstruction::EntityIdentity,
};

pub fn resolve_compound<W>(
    gate: &mut MoveGate,
    scene: &mut EntityCollisions<'_, W>,
    parts: &[OrientedBox],
    movement: Vec3,
) -> crate::Result<Vec3>
where
    W: BlockCollisionWorld<Error = io::Error> + EntityMovementWorld<Error = io::Error>,
{
    if gate.skipped() {
        return Ok(Vec3::ZERO);
    }
    let mut moved = Vec3::ZERO;
    // Bound the *whole* sweep, including repeated searches through the
    // same cells by different parts. A failed scan makes no partial move.
    let mut remaining = 1_000_000_usize;
    for axis in movement.step_order() {
        let mut amount = movement.component(axis);
        for part in parts {
            if amount.abs() < COLLISION_EPSILON {
                amount = 0.0;
                break;
            }
            let part = part.moved(moved);
            let area = part
                .bounds()
                .expand_towards(Vec3::ZERO.with_component(axis, amount));
            let id = EntityIdentity(0);
            for shape in scene.entity_collisions(id, area)? {
                for &b in shape.boxes() {
                    amount = OrientedBox::from(b).collide(axis, &part, amount);
                }
            }
            for b in scene.oriented_collisions(area) {
                amount = b.collide(axis, &part, amount);
            }
            if let Some(border) = scene.movement_border(id, area)? {
                // Border walls are infinite axis-aligned planes. Their first
                // contact is the part's extreme point on that axis.
                amount = border.collide(axis, part.bounds(), amount);
            }
            if amount == 0.0 || scene.scan_finds_nothing(area) {
                continue;
            }
            let cells = scan_cells(area).ok_or("invalid compound collision bounds")?;
            remaining = remaining
                .checked_sub(cells)
                .ok_or("compound collision scan too large")?;
            let context = CollisionContext::position(part.bounds().min_position().y);
            for hit in BlockCollisionScan::new(scene, context, area, false, cells)? {
                for &b in hit?.shape.boxes() {
                    amount = OrientedBox::from(b).collide(axis, &part, amount);
                }
                if amount == 0.0 {
                    break;
                }
            }
        }
        moved = moved.with_component(axis, amount);
    }
    Ok(moved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collisions::{CompoundCollider, EmptyCollisions};
    use mod_api::ColliderBox;

    #[test]
    fn walking_onto_a_low_diagonal_beam_uses_the_movers_step_height() {
        let beam =
            CompoundCollider::new(&[ColliderBox::new([1.0, 0.25, 0.0], [0.5, 0.5, 3.0])]).unwrap();
        let mut scene = EntityCollisions {
            blocks: EmptyCollisions,
            entities: &[beam.at(Vec3::ZERO, [45.0, 0.0])],
            border: None,
        };
        let body = Aabb::new(Vec3::new(-1.8, 0.0, -0.3), Vec3::new(-1.2, 1.8, 0.3));
        let walk = Vec3::new(2.5, 0.0, 0.0);
        let mut gate = MoveGate::new();
        gate.arm(MoverType::Player, walk);
        let stopped = entities_resolve(&mut gate, &mut scene, body, walk, 0.4, true).unwrap();
        assert!(stopped.x < 2.5 && stopped.y == 0.0);
        let stepped = entities_resolve(&mut gate, &mut scene, body, walk, 0.6, true).unwrap();
        assert_eq!(stepped, Vec3::new(2.5, 0.5, 0.0));
    }

    #[test]
    fn one_arm_stops_the_whole_body_and_an_obstacle_in_the_gap_does_not() {
        let arms = CompoundCollider::new(&[
            ColliderBox::new([0.0, 0.5, 2.0], [1.0; 3]),
            ColliderBox::new([0.0, 0.5, -2.0], [1.0; 3]),
        ])
        .unwrap();
        let EntityObstacle::Compound(moving) = arms.at(Vec3::ZERO, [0.0; 2]) else {
            unreachable!()
        };
        // One block in the empty middle, then a sideways beam across one arm.
        let post = Aabb::new(Vec3::new(1.0, 0.0, -0.5), Vec3::new(2.0, 2.0, 0.5));
        let beam = CompoundCollider::new(&[
            ColliderBox::new([0.0, 0.5, 1.0], [3.0, 1.0, 1.0]).rotated([0.0, 1.0, 0.0, 1.0])
        ])
        .unwrap();
        let mut scene = EntityCollisions {
            blocks: EmptyCollisions,
            entities: &[post.into(), beam.at(Vec3::new(4.0, 0.0, 0.0), [0.0; 2])],
            border: None,
        };
        let request = Vec3::new(9.0, 0.0, 0.0);
        let mut gate = MoveGate::new();
        gate.arm(MoverType::SelfMovement, request);
        let moved = resolve_compound(&mut gate, &mut scene, moving.parts(), request).unwrap();
        assert!((moved.x - 3.0).abs() < 1e-8, "{moved:?}");
    }
}
