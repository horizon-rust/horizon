use super::*;
use crate::carrier::contact::{CarrierCell, Rotation};
use crate::carrier::model::{Cell, LocalPos};
use horizon_core::geometry::VoxelShape;

const EPSILON: f64 = 1.0e-9;

fn close(actual: f64, expected: f64) -> bool {
    (actual - expected).abs() < EPSILON
}

fn assert_vec(actual: Vec3, expected: Vec3) {
    assert!(
        close(actual.x, expected.x) && close(actual.y, expected.y) && close(actual.z, expected.z),
        "expected {expected:?}, got {actual:?}"
    );
}

fn assert_matrix(actual: [[f64; 3]; 3], expected: [[f64; 3]; 3]) {
    for row in 0..3 {
        for col in 0..3 {
            assert!(
                close(actual[row][col], expected[row][col]),
                "[{row}][{col}]: expected {expected:?}, got {actual:?}"
            );
        }
    }
}

fn geometry(cells: &[(i32, i32, i32)]) -> CarrierGeometry {
    CarrierGeometry::new(
        1,
        cells
            .iter()
            .map(|&(x, y, z)| CarrierCell::new(BlockPos::new(x, y, z), VoxelShape::block()))
            .collect(),
    )
    .unwrap()
}

fn body(cells: &[(i32, i32, i32)], mass_each: f64) -> RigidBody {
    RigidBody::new(
        MassProperties::from_cells(
            cells
                .iter()
                .map(|&(x, y, z)| (BlockPos::new(x, y, z), mass_each)),
        )
        .unwrap(),
    )
}

fn no_gravity() -> Environment {
    Environment {
        gravity: Vec3::ZERO,
    }
}

fn step_free(
    body: &mut RigidBody,
    geometry: &CarrierGeometry,
    placement: &RigidTransform,
    environment: &Environment,
) -> RigidTransform {
    body.step(
        geometry,
        placement,
        environment,
        &[],
        &ContactBudget::default(),
    )
    .unwrap()
    .placement
}

#[test]
fn two_cell_bar_has_its_centre_and_inertia() {
    // Unit cubes of 1 kg centred at (0.5,0.5,0.5) and (1.5,0.5,0.5): each
    // has m/6 = 1/6 about its own centre, plus m·0.5² off the X axis.
    let mass =
        MassProperties::from_cells([(BlockPos::new(0, 0, 0), 1.0), (BlockPos::new(1, 0, 0), 1.0)])
            .unwrap();
    assert_eq!(mass.mass(), 2.0);
    assert_vec(mass.center(), Vec3::new(1.0, 0.5, 0.5));
    assert_matrix(
        mass.inertia(),
        [
            [1.0 / 3.0, 0.0, 0.0],
            [0.0, 5.0 / 6.0, 0.0],
            [0.0, 0.0, 5.0 / 6.0],
        ],
    );
}

#[test]
fn l_shape_has_products_of_inertia() {
    // Centre of mass (5/6, 5/6, 1/2); offsets (-1/3,-1/3,0), (2/3,-1/3,0),
    // (-1/3,2/3,0) give Ixy = -Σ dx·dy = 1/3.
    let mass = MassProperties::from_cells([
        (BlockPos::new(0, 0, 0), 1.0),
        (BlockPos::new(1, 0, 0), 1.0),
        (BlockPos::new(0, 1, 0), 1.0),
    ])
    .unwrap();
    assert_vec(mass.center(), Vec3::new(5.0 / 6.0, 5.0 / 6.0, 0.5));
    assert_matrix(
        mass.inertia(),
        [
            [7.0 / 6.0, 1.0 / 3.0, 0.0],
            [1.0 / 3.0, 7.0 / 6.0, 0.0],
            [0.0, 0.0, 11.0 / 6.0],
        ],
    );
}

#[test]
fn mass_table_overrides_move_the_centre_of_mass() {
    let cells = vec![
        Cell::new(LocalPos::new(0, 0, 0), "minecraft:stone", [], None).unwrap(),
        Cell::new(LocalPos::new(1, 0, 0), "minecraft:iron_block", [], None).unwrap(),
    ];
    let carrier = Carrier::new(
        7,
        1,
        0,
        RigidTransform::identity_at(Vec3::ZERO).unwrap(),
        cells,
    )
    .unwrap();
    let mut table = MassTable::default();
    table.set("minecraft:iron_block", 3000.0).unwrap();
    let mass = MassProperties::of_carrier(&carrier, &table).unwrap();
    assert_eq!(mass.mass(), DEFAULT_BLOCK_MASS + 3000.0);
    // (0.5·1000 + 1.5·3000) / 4000.
    assert_vec(mass.center(), Vec3::new(1.25, 0.5, 0.5));
}

#[test]
fn invalid_masses_are_refused() {
    let mut table = MassTable::default();
    assert_eq!(
        table.set("minecraft:stone", -1.0),
        Err(PhysicsRefused::MassOutOfRange)
    );
    assert_eq!(
        table.set("minecraft:stone", f64::NAN),
        Err(PhysicsRefused::NonFinite)
    );
    assert_eq!(table.mass_of("minecraft:stone"), DEFAULT_BLOCK_MASS);
    assert_eq!(
        MassProperties::from_cells([(BlockPos::new(0, 0, 0), 0.0)]),
        Err(PhysicsRefused::NoMass)
    );
}

#[test]
fn scaled_gravity_free_fall_matches_semi_implicit_euler() {
    let geometry = geometry(&[(0, 0, 0)]);
    let mut body = body(&[(0, 0, 0)], 1000.0);
    body.set_gravity_scale(0.5).unwrap();
    let start = RigidTransform::identity_at(Vec3::new(0.0, 100.0, 0.0)).unwrap();
    let mut placement = start;
    for _ in 0..10 {
        placement = step_free(&mut body, &geometry, &placement, &Environment::default());
    }
    // a = -0.5·9.81; v₁₀ = 10·a·dt; y₁₀ = a·dt²·(1+2+…+10).
    let a = -0.5 * 9.81;
    assert_vec(body.linear_velocity(), Vec3::new(0.0, 10.0 * a * 0.05, 0.0));
    let centre = body.mass_properties().center();
    assert_vec(
        placement.to_world(centre),
        Vec3::new(0.5, 100.5 + a * 0.0025 * 55.0, 0.5),
    );
}

#[test]
fn torque_spins_up_by_inverse_inertia() {
    // One 6 kg cube: I = 6/6 = 1 kg·block² on every axis.
    let geometry = geometry(&[(0, 0, 0)]);
    let mut body = body(&[(0, 0, 0)], 6.0);
    let start = RigidTransform::identity_at(Vec3::ZERO).unwrap();
    body.apply_torque(Vec3::new(0.0, 2.0, 0.0)).unwrap();
    let placement = step_free(&mut body, &geometry, &start, &no_gravity());
    // ω = τ·dt / I = 0.1 rad/s, turned 0.005 rad about the centre.
    assert_vec(body.angular_velocity(), Vec3::new(0.0, 0.1, 0.0));
    let expected = Rotation::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), 0.005).unwrap();
    for (got, want) in placement
        .rotation()
        .components()
        .into_iter()
        .zip(expected.components())
    {
        assert!(close(got, want), "rotation {placement:?}");
    }
    assert_vec(
        placement.to_world(Vec3::new(0.5, 0.5, 0.5)),
        Vec3::new(0.5, 0.5, 0.5),
    );
    // The torque was cleared: the next tick keeps the same spin.
    step_free(&mut body, &geometry, &placement, &no_gravity());
    assert_vec(body.angular_velocity(), Vec3::new(0.0, 0.1, 0.0));
}

#[test]
fn off_centre_force_pushes_and_turns() {
    // Bar of two 1 kg cubes: centre (1,0.5,0.5), Iyy = 5/6. A 1 N push
    // along +Z at local (2,0.5,0.5) has arm (1,0,0) and torque (0,-1,0).
    let geometry = geometry(&[(0, 0, 0), (1, 0, 0)]);
    let mut body = body(&[(0, 0, 0), (1, 0, 0)], 1.0);
    let start = RigidTransform::identity_at(Vec3::ZERO).unwrap();
    body.apply_force(&start, Vec3::new(2.0, 0.5, 0.5), Vec3::new(0.0, 0.0, 1.0))
        .unwrap();
    step_free(&mut body, &geometry, &start, &no_gravity());
    assert_vec(body.linear_velocity(), Vec3::new(0.0, 0.0, 0.5 * 0.05));
    assert_vec(
        body.angular_velocity(),
        Vec3::new(0.0, -0.05 * 6.0 / 5.0, 0.0),
    );
}

#[test]
fn off_centre_impulse_changes_both_velocities_at_once() {
    // Same bar and arm as above: J = 1 N·s along +Z gives Δv = J/m = 0.5
    // and Δω = I⁻¹(r × J) = (0, -6/5, 0) before any step.
    let mut body = body(&[(0, 0, 0), (1, 0, 0)], 1.0);
    let start = RigidTransform::identity_at(Vec3::ZERO).unwrap();
    body.apply_impulse(&start, Vec3::new(2.0, 0.5, 0.5), Vec3::new(0.0, 0.0, 1.0))
        .unwrap();
    assert_vec(body.linear_velocity(), Vec3::new(0.0, 0.0, 0.5));
    assert_vec(body.angular_velocity(), Vec3::new(0.0, -6.0 / 5.0, 0.0));
}

#[test]
fn local_force_turns_with_the_carrier() {
    // Carrier turned a quarter about +Y: local +X points to world -Z.
    let mut body = body(&[(0, 0, 0)], 1.0);
    let turned = RigidTransform::new(
        Vec3::ZERO,
        Vec3::new(0.5, 0.5, 0.5),
        Rotation::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), std::f64::consts::FRAC_PI_2).unwrap(),
    )
    .unwrap();
    body.apply_local_force(&turned, Vec3::new(0.5, 0.5, 0.5), Vec3::new(1.0, 0.0, 0.0))
        .unwrap();
    let geometry = geometry(&[(0, 0, 0)]);
    step_free(&mut body, &geometry, &turned, &no_gravity());
    assert_vec(body.linear_velocity(), Vec3::new(0.0, 0.0, -0.05));
    assert_vec(body.angular_velocity(), Vec3::ZERO);
}

#[test]
fn a_still_body_sleeps_and_a_force_wakes_it() {
    let geometry = geometry(&[(0, 0, 0)]);
    let mut body = body(&[(0, 0, 0)], 1.0);
    body.set_linear_velocity(Vec3::new(0.01, 0.0, 0.0)).unwrap();
    let mut placement = RigidTransform::identity_at(Vec3::ZERO).unwrap();
    for _ in 0..SLEEP_TICKS - 1 {
        placement = step_free(&mut body, &geometry, &placement, &no_gravity());
    }
    assert!(!body.is_sleeping());
    placement = step_free(&mut body, &geometry, &placement, &no_gravity());
    assert!(body.is_sleeping());
    assert_eq!(body.linear_velocity(), Vec3::ZERO);
    // Asleep it does not move, even under gravity.
    let parked = step_free(&mut body, &geometry, &placement, &Environment::default());
    assert_eq!(parked.translation(), placement.translation());
    body.apply_force(
        &placement,
        Vec3::new(0.5, 0.5, 0.5),
        Vec3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    assert!(!body.is_sleeping());
    step_free(&mut body, &geometry, &placement, &no_gravity());
    assert_vec(body.linear_velocity(), Vec3::new(0.05, 0.0, 0.0));
}

#[test]
fn a_faster_body_stays_awake() {
    let geometry = geometry(&[(0, 0, 0)]);
    let mut body = body(&[(0, 0, 0)], 1.0);
    body.set_linear_velocity(Vec3::new(1.0, 0.0, 0.0)).unwrap();
    let mut placement = RigidTransform::identity_at(Vec3::ZERO).unwrap();
    for _ in 0..SLEEP_TICKS * 2 {
        placement = step_free(&mut body, &geometry, &placement, &no_gravity());
    }
    assert!(!body.is_sleeping());
    assert_vec(placement.to_world(Vec3::ZERO), Vec3::new(2.0, 0.0, 0.0));
}

#[test]
fn falling_body_lands_on_the_floor_and_sleeps() {
    let geometry = geometry(&[(0, 0, 0)]);
    let mut body = body(&[(0, 0, 0)], 1000.0);
    let floor = [Obstacle::world_block(
        BlockPos::new(0, 63, 0),
        VoxelShape::block(),
    )];
    let mut placement = RigidTransform::identity_at(Vec3::new(0.0, 66.0, 0.0)).unwrap();
    for _ in 0..60 {
        placement = body
            .step(
                &geometry,
                &placement,
                &Environment::default(),
                &floor,
                &ContactBudget::default(),
            )
            .unwrap()
            .placement;
    }
    // Resting on the floor's top face at y = 64, no penetration.
    let bottom = placement.to_world(Vec3::ZERO).y;
    assert!((bottom - 64.0).abs() < 1.0e-6, "bottom at {bottom}");
    assert!(body.is_sleeping());
}

#[test]
fn a_blocked_axis_stops_while_the_free_axis_slides() {
    let geometry = geometry(&[(0, 0, 0)]);
    let mut body = body(&[(0, 0, 0)], 1.0);
    let floor = [
        Obstacle::world_block(BlockPos::new(0, 63, 0), VoxelShape::block()),
        Obstacle::world_block(BlockPos::new(1, 63, 0), VoxelShape::block()),
    ];
    let resting = RigidTransform::identity_at(Vec3::new(0.0, 64.0, 0.0)).unwrap();
    body.set_linear_velocity(Vec3::new(2.0, -1.0, 0.0)).unwrap();
    let step = body
        .step(
            &geometry,
            &resting,
            &Environment::default(),
            &floor,
            &ContactBudget::default(),
        )
        .unwrap();
    assert!(!step.contacts.is_empty());
    assert_vec(
        step.placement.to_world(Vec3::ZERO),
        Vec3::new(0.1, 64.0, 0.0),
    );
    assert_vec(body.linear_velocity(), Vec3::new(2.0, 0.0, 0.0));
}

#[test]
fn invalid_inputs_leave_the_body_unchanged() {
    let mut body = body(&[(0, 0, 0)], 1.0);
    let placement = RigidTransform::identity_at(Vec3::ZERO).unwrap();
    let before = body.clone();
    assert_eq!(
        body.apply_force(&placement, Vec3::ZERO, Vec3::new(f64::NAN, 0.0, 0.0)),
        Err(PhysicsRefused::NonFinite)
    );
    assert_eq!(
        body.apply_torque(Vec3::new(f64::INFINITY, 0.0, 0.0)),
        Err(PhysicsRefused::NonFinite)
    );
    assert_eq!(
        body.set_linear_velocity(Vec3::new(MAX_LINEAR_SPEED * 2.0, 0.0, 0.0)),
        Err(PhysicsRefused::TooFast)
    );
    assert_eq!(
        body.set_gravity_scale(MAX_GRAVITY_SCALE + 1.0),
        Err(PhysicsRefused::GravityScaleOutOfRange)
    );
    assert_eq!(body, before);
}

#[test]
fn rebasing_the_pivot_keeps_every_point_in_place() {
    let placement = RigidTransform::new(
        Vec3::new(3.0, 4.0, 5.0),
        Vec3::new(1.0, 0.0, 0.0),
        Rotation::from_axis_angle(Vec3::new(1.0, 2.0, 3.0), 0.7).unwrap(),
    )
    .unwrap();
    let rebased = rebase_pivot(&placement, Vec3::new(-2.0, 5.0, 0.5)).unwrap();
    for point in [
        Vec3::ZERO,
        Vec3::new(1.0, 1.0, 1.0),
        Vec3::new(-4.0, 2.0, 7.0),
    ] {
        assert_vec(rebased.to_world(point), placement.to_world(point));
    }
}
