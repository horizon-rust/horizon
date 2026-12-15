//! `GoalContext::shoot` (engine/living-templates): the projectile a mod goal
//! fires is owned by its mob and starts where the goal says.
use super::goal_shot;
use horizon_client::mobs::{Mob, Who};
use horizon_client::projectiles::ProjectileKind;
use horizon_core::geometry::Vec3;

fn mob() -> Mob {
    let types = super::super::mods::living_mod_types();
    Mob::new(
        7,
        types["ruby:ghoul"].clone(),
        Vec3::new(0.5, 64.0, 0.5),
        0.0,
    )
}

#[test]
fn a_snowball_shot_is_the_mobs_and_flies_at_its_speed() {
    let mut m = mob();
    let p = goal_shot(
        &mut m,
        "minecraft:snowball",
        [0.5, 65.5, 0.5],
        [3.0, 0.0, 4.0],
        1.6,
        0.0,
    )
    .expect("a snowball is taken");
    assert!(matches!(p.kind, ProjectileKind::Snowball));
    assert_eq!(p.owner, Some(Who::Mob(7)));
    assert_eq!([p.position.x, p.position.y, p.position.z], [0.5, 65.5, 0.5]);
    // no inaccuracy: the normalized direction times the speed (an f32)
    let v = [p.velocity.x, p.velocity.y, p.velocity.z];
    assert!(
        (v[0] - 0.96).abs() < 1e-6 && v[1].abs() < 1e-9 && (v[2] - 1.28).abs() < 1e-6,
        "{v:?}"
    );
}

#[test]
fn a_small_fireball_flies_along_the_direction() {
    let mut m = mob();
    let p = goal_shot(
        &mut m,
        "minecraft:small_fireball",
        [0.0, 70.0, 0.0],
        [0.0, -2.0, 0.0],
        1.0,
        0.0,
    )
    .expect("a small fireball is taken");
    assert!(matches!(p.kind, ProjectileKind::SmallFireball));
    assert_eq!(p.owner, Some(Who::Mob(7)));
    assert!((p.velocity.y + 0.1).abs() < 1e-9);
}

#[test]
fn other_kinds_and_bad_numbers_shoot_nothing() {
    let mut m = mob();
    assert!(
        goal_shot(
            &mut m,
            "ruby:not_a_thrown_type",
            [0.0; 3],
            [1.0, 0.0, 0.0],
            1.0,
            0.0
        )
        .is_none()
    );
    assert!(
        goal_shot(
            &mut m,
            "minecraft:arrow",
            [0.0; 3],
            [1.0, 0.0, 0.0],
            1.0,
            0.0
        )
        .is_none()
    );
    assert!(
        goal_shot(
            &mut m,
            "minecraft:snowball",
            [f64::NAN, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            1.0,
            0.0
        )
        .is_none()
    );
    assert!(goal_shot(&mut m, "minecraft:snowball", [0.0; 3], [0.0; 3], 1.0, 0.0).is_none());
    assert!(
        goal_shot(
            &mut m,
            "minecraft:snowball",
            [0.0; 3],
            [1.0, 0.0, 0.0],
            f32::INFINITY,
            0.0
        )
        .is_none()
    );
}
