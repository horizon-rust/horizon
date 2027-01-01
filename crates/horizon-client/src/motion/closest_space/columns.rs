//! The column and exit tests shared by live movement and replay.
use crate::collisions::EntityObstacle;
use horizon_core::geometry::{Aabb, Vec3};

/// `LocalPlayer.moveTowardsClosestSpace`: test the four corners in order. A later corner can
/// overwrite a speed on the same axis, but must leave the other axis alone.
/// `LocalPlayer.suffocatesAt`: test the full cell across the body's height,
/// deflated by 1e-7 on every face, for both the starting column and each exit.
pub(super) fn nudge(
    position: Vec3,
    width: f32,
    body: Aabb,
    mod_boxes: &[EntityObstacle],
    block_in: impl Fn(i32, i32, &Aabb) -> bool,
) -> [Option<f64>; 2] {
    let mut out = [None; 2];
    let (min_y, max_y) = (body.min_position().y, body.max_position().y);
    let suffocates_at = |x: i32, z: i32, start: bool| {
        let (x0, z0) = (f64::from(x), f64::from(z));
        let area = Aabb::new(
            Vec3::new(x0 + 1.0e-7, min_y + 1.0e-7, z0 + 1.0e-7),
            Vec3::new(x0 + 1.0 - 1.0e-7, max_y - 1.0e-7, z0 + 1.0 - 1.0e-7),
        );
        // Vanilla blocks and potential exits use the entire column. A mod
        // part can start an escape only where the body actually overlaps it.
        let occupied = if start { area.intersect(body) } else { area };
        mod_boxes.iter().any(|b| b.intersects(occupied)) || block_in(x, z, &area)
    };
    let side = f64::from(width) * 0.35;
    let (px, pz) = (position.x, position.z);
    for (x, z) in [
        (px - side, pz + side),
        (px - side, pz - side),
        (px + side, pz - side),
        (px + side, pz + side),
    ] {
        let (bx, bz) = (x.floor() as i32, z.floor() as i32);
        if !suffocates_at(bx, bz, true) {
            continue;
        }
        let (xd, zd) = (x - f64::from(bx), z - f64::from(bz));
        // WEST, EAST, NORTH, SOUTH: (axis, step, distance to that edge).
        let mut closest = f64::MAX;
        let mut chosen = None;
        for (axis, step, distance) in [(0, -1, xd), (0, 1, 1.0 - xd), (1, -1, zd), (1, 1, 1.0 - zd)]
        {
            let (nx, nz) = if axis == 0 {
                (bx + step, bz)
            } else {
                (bx, bz + step)
            };
            if distance < closest && !suffocates_at(nx, nz, false) {
                closest = distance;
                chosen = Some((axis, step));
            }
        }
        if let Some((axis, step)) = chosen {
            out[axis] = Some(0.1 * f64::from(step));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(x: f64, z: f64) -> Aabb {
        Aabb::new(Vec3::new(x, 64.0, z), Vec3::new(x + 1.0, 66.0, z + 1.0))
    }

    fn escape(boxes: &[Aabb], blocks: &[(i32, i32)]) -> [Option<f64>; 2] {
        nudge(
            Vec3::new(3.5, 64.0, 5.5),
            0.6,
            Aabb::new(Vec3::new(3.2, 64.0, 5.2), Vec3::new(3.8, 65.8, 5.8)),
            &boxes
                .iter()
                .copied()
                .map(EntityObstacle::from)
                .collect::<Vec<_>>(),
            |x, z, _| blocks.contains(&(x, z)),
        )
    }

    #[test]
    fn a_rotated_compound_leaves_its_middle_column_open_for_escape() {
        use crate::collisions::CompoundCollider;
        use mod_api::ColliderBox;

        let arms = CompoundCollider::new(&[
            ColliderBox::new([-1.0, 1.0, 0.0], [1.0, 2.0, 3.0]),
            ColliderBox::new([1.0, 1.0, 0.0], [1.0, 2.0, 3.0]),
        ])
        .unwrap();
        let at = Vec3::new(3.5, 64.0, 5.5);
        let escape = |z| {
            nudge(
                at,
                0.6,
                Aabb::new(Vec3::new(3.2, 64.0, 5.2), Vec3::new(3.8, 65.8, 5.8)),
                &[arms.at(Vec3::new(at.x, at.y, z), [90.0, 0.0])],
                |_, z, _| z == 4,
            )
        };
        assert_eq!(escape(5.5), [None, None]);
        // The north arm now overlaps the player. Its only exit is into the gap to the south.
        assert_eq!(escape(6.5), [None, Some(0.1)]);
    }

    #[test]
    fn mod_boxes_block_the_start_and_the_exits_alongside_blocks() {
        let walls = [
            column(3.0, 5.0),
            column(2.0, 5.0),
            column(3.0, 4.0),
            column(3.0, 6.0),
            column(4.0, 5.0),
        ];
        assert_eq!(escape(&walls[1..], &[]), [None, None]);
        assert_eq!(escape(&walls[..4], &[]), [Some(0.1), None]);
        assert_eq!(escape(&walls, &[]), [None, None]);
        assert_eq!(escape(&walls[1..4], &[(3, 5)]), [Some(0.1), None]);
        assert_eq!(escape(&walls[..4], &[(4, 5)]), [None, None]);
        assert_eq!(escape(&walls[1..], &[(3, 5)]), [None, None]);
    }

    #[test]
    fn a_sliver_only_counts_inside_the_body() {
        let corner = |y| Aabb::new(Vec3::new(3.01, y, 5.01), Vec3::new(3.02, 66.0, 5.02));
        let walls = [(2, 5), (3, 4), (3, 6)];
        assert_eq!(escape(&[corner(65.79)], &walls), [None, None]);
        let inside = corner(65.79).move_by(Vec3::new(0.3, 0.0, 0.3));
        assert_eq!(escape(&[inside], &walls), [Some(0.1), None]);
        assert_eq!(escape(&[corner(65.8 - 1.0e-8)], &walls), [None, None]);
        let floor = column(3.0, 5.0).move_by(Vec3::new(0.0, -2.0, 0.0));
        assert_eq!(escape(&[floor], &walls), [None, None]);
    }

    #[test]
    fn later_corners_replace_only_their_own_axis() {
        // The west corners choose west; the two east corners choose north then south.
        let center = column(3.0, 5.0);
        let east = column(4.0, 5.0);
        assert_eq!(escape(&[center, east], &[]), [Some(-0.1), Some(0.1)]);
    }
}
