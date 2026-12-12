//! arismoko/horizon#3717: a block sharing volume with one of a player's collision exclusions is no wall: the
//! server's `isInWall` doesn't count it, and the client doesn't push its player out of it. Solid
//! collider boxes movement gathers for the player block a column the same way in the nudge.
use crate::game::Game;
use horizon_core::geometry::{Aabb, Vec3};
use std::sync::Arc;

fn aabb(b: [f64; 6]) -> Aabb {
    Aabb::new(
        Vec3::new(b[0], b[1], b[2]),
        Vec3::new(b[3], b[4], b[5]),
    )
}

/// An empty lit chunk: no suffocating blocks anywhere near the body.
fn open(game: &mut Game<'_>) {
    let mut chunk = horizon_client::chunk::Chunk::empty(0, 0);
    chunk.lit = true;
    game.world.chunks.insert((0, 0), Arc::new(chunk));
}

/// A player-sized body at (3.5, 64, 5.5): stone in its column (3, 64..=65, 5) and on its west,
/// north and south sides, so east is the one free side.
fn walled(game: &mut Game<'_>) {
    let mut chunk = horizon_client::chunk::Chunk::empty(0, 0);
    chunk.lit = true;
    game.world.chunks.insert((0, 0), Arc::new(chunk));
    let stone = game
        .pack
        .assets
        .registry
        .default_state("minecraft:stone")
        .unwrap();
    for y in 64..=65 {
        for (x, z) in [(3, 5), (2, 5), (3, 4), (3, 6)] {
            game.world.set(x, y, z, stone).unwrap();
        }
    }
}

fn exclude(game: &mut Game<'_>, boxes: &[[f64; 6]]) {
    let hub = &mut game.lan.as_mut().unwrap().hub;
    hub.update_guest(12, |g| g.collision_exclusions.set(boxes))
        .unwrap()
        .unwrap();
}

/// The opening over the body's own column.
const OPENING: [[f64; 6]; 1] = [[3.0, 64.0, 5.0, 4.0, 66.0, 6.0]];

#[test]
#[ignore = "daily"]
fn a_block_in_a_players_exclusions_does_not_suffocate_it() {
    crate::game::native_guest_turn_tests::with_guests(|game| {
        walled(game);
        let at = [3.5, 64.0, 5.5];
        let body = game
            .lan
            .as_ref()
            .unwrap()
            .hub
            .guest(12)
            .unwrap()
            .dimensions();
        assert!(
            game.in_wall(12, at, body),
            "its eyes are in the stone at y 65"
        );
        exclude(game, &[[10.0, 64.0, 10.0, 11.0, 66.0, 11.0]]);
        assert!(
            game.in_wall(12, at, body),
            "a box elsewhere changes nothing"
        );
        exclude(game, &OPENING);
        assert!(!game.in_wall(12, at, body));
    });
}

#[test]
#[ignore = "daily"]
fn a_block_in_a_players_exclusions_does_not_push_it_out() {
    crate::game::native_guest_turn_tests::with_guests(|game| {
        walled(game);
        let mut body =
            horizon_client::motion::PlayerMotion::new(game.motion, Vec3::new(3.5, 64.0, 5.5))
                .unwrap();
        let nudge = |game: &Game<'_>, body: &horizon_client::motion::PlayerMotion| {
            crate::game::closest_space_nudge(body, &game.world, game.res.facts(), &[])
        };
        // Every corner is in the stone; east is the nearest free side: 0.1 a tick east.
        assert_eq!(nudge(game, &body), [Some(0.1), None]);
        body.collision_exclusions.set(&OPENING).unwrap();
        assert_eq!(nudge(game, &body), [None, None]);
    });
}

#[test]
#[ignore = "daily"]
fn solid_boxes_on_three_sides_nudge_the_body_to_the_free_side() {
    crate::game::native_guest_turn_tests::with_guests(|game| {
        open(game);
        let body =
            horizon_client::motion::PlayerMotion::new(game.motion, Vec3::new(3.5, 64.0, 5.5))
                .unwrap();
        let nudge = |boxes: &[Aabb]| {
            crate::game::closest_space_nudge(&body, &game.world, game.res.facts(), boxes)
        };
        // No blocks around: nothing suffocates, boxes or not.
        assert_eq!(nudge(&[]), [None, None]);
        // A solid box over the body's column and on its west, north and south columns:
        // every corner is in one, and east is the one free side.
        let boxed = [
            aabb([3.0, 64.0, 5.0, 4.0, 66.0, 6.0]),
            aabb([2.0, 64.0, 5.0, 3.0, 66.0, 6.0]),
            aabb([3.0, 64.0, 4.0, 4.0, 66.0, 5.0]),
            aabb([3.0, 64.0, 6.0, 4.0, 66.0, 7.0]),
        ];
        assert_eq!(nudge(&boxed), [Some(0.1), None]);
        // A box on the free side too leaves nowhere to escape to.
        let mut walled_in = boxed.to_vec();
        walled_in.push(aabb([4.0, 64.0, 5.0, 5.0, 66.0, 6.0]));
        assert_eq!(nudge(&walled_in), [None, None]);
    });
}

#[test]
#[ignore = "daily"]
fn the_bodys_own_box_does_not_push_it_out() {
    crate::game::native_guest_turn_tests::with_guests(|game| {
        open(game);
        let body =
            horizon_client::motion::PlayerMotion::new(game.motion, Vec3::new(3.5, 64.0, 5.5))
                .unwrap();
        // Its own collider overlaps its column by construction; it is no wall to itself
        // (and the gather sites leave a passenger's vehicle-stack boxes out entirely).
        let own = [body.bounds()];
        assert_eq!(
            crate::game::closest_space_nudge(&body, &game.world, game.res.facts(), &own),
            [None, None]
        );
    });
}
