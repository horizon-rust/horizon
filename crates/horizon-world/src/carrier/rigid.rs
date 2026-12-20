//! Rigid-body physics for moving-structure carriers: part 1 of
//! horizon-rust/horizon#25236 (`docs/design/mod-api/carrier-rigid-bodies.md`).
//!
//! A carrier is either kinematic (its owner supplies each step, which the
//! contact kernel shortens to a collision-safe fraction) or dynamic: a
//! [`RigidBody`] integrates forces, torques and gravity into a step and
//! feeds it through the same kernel. Like the rest of `carrier`, this is a
//! pure, disabled piece: no `Host`, no `Game`, no gameplay wiring.
//!
//! What part 1 covers:
//! - mass properties (total mass, centre of mass, inertia tensor about it)
//!   from the cells, each a uniform unit cube whose mass comes from a
//!   [`MassTable`] a mod can override per block;
//! - forces and impulses at local points, torques, velocity read-back and
//!   validated velocity writes;
//! - per-body gravity scale (zero turns gravity off, negative lifts) and
//!   sleeping after [`SLEEP_TICKS`] still ticks;
//! - semi-implicit Euler integration at the fixed 20 Hz tick, the rotation
//!   about the centre of mass first, then the translation one axis at a
//!   time (Y, X, Z, as vanilla entity movement resolves) through
//!   [`CarrierGeometry::rotate_step`] and [`CarrierGeometry::translate_step`].
//!
//! Contact response is deliberately minimal here: a blocked rotation stops
//! the angular velocity and a blocked axis stops that velocity component
//! (fully inelastic, frictionless sliding on the free axes). Impulses with
//! friction and restitution, carrier–carrier contact and joints are the
//! follow-up parts listed in the design note.
//!
//! Units are SI with blocks as metres: kilograms, seconds, newtons. Linear
//! velocity is the centre of mass's, in blocks per second; angular velocity
//! is a world-space axis times radians per second. Forces and torques
//! accumulate between steps and are cleared by [`RigidBody::step`].

use super::contact::{
    CarrierGeometry, Contact, ContactBudget, MAX_ROTATION_RADIANS, MAX_TRANSLATION, Obstacle,
    Refused, RigidTransform,
};
use super::model::Carrier;
use horizon_core::geometry::Vec3;
use horizon_core::position::BlockPos;
use std::collections::BTreeMap;
use std::fmt;

/// The fixed simulation step: one server tick.
pub const TICK_SECONDS: f64 = 0.05;
/// The mass of a block the [`MassTable`] has no entry for, in kilograms
/// (a one-cubic-metre block at the density of water).
pub const DEFAULT_BLOCK_MASS: f64 = 1000.0;
/// The largest mass one block may be given.
pub const MAX_BLOCK_MASS: f64 = 1.0e6;
/// Standard gravity, the default downward acceleration in blocks/s².
pub const STANDARD_GRAVITY: f64 = 9.81;
/// The largest gravity scale magnitude a body accepts.
pub const MAX_GRAVITY_SCALE: f64 = 16.0;
/// Terminal linear speed in blocks/s: 95% of the contact kernel's one block
/// per step, so an integrated step never exceeds its refusal limit.
pub const MAX_LINEAR_SPEED: f64 = 0.95 * MAX_TRANSLATION / TICK_SECONDS;
/// Terminal angular speed in rad/s: 95% of five degrees per step.
pub const MAX_ANGULAR_SPEED: f64 = 0.95 * MAX_ROTATION_RADIANS / TICK_SECONDS;
/// Below this linear speed (blocks/s) a tick counts as still.
pub const SLEEP_LINEAR_SPEED: f64 = 0.05;
/// Below this angular speed (rad/s) a tick counts as still.
pub const SLEEP_ANGULAR_SPEED: f64 = 0.05;
/// Consecutive still ticks after which a body sleeps (one second).
pub const SLEEP_TICKS: u32 = 20;

/// Why a mass, force, velocity or step was refused. Refusals leave the
/// body unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhysicsRefused {
    /// A NaN or infinite mass, point, force, torque, velocity or scale, or
    /// an accumulator that would overflow.
    NonFinite,
    /// A negative block mass, or one above [`MAX_BLOCK_MASS`].
    MassOutOfRange,
    /// Cells whose total mass is zero: nothing to simulate.
    NoMass,
    /// A gravity scale beyond ±[`MAX_GRAVITY_SCALE`].
    GravityScaleOutOfRange,
    /// A velocity write above the terminal speed.
    TooFast,
    /// The contact kernel refused the step.
    Contact(Refused),
}
impl From<Refused> for PhysicsRefused {
    fn from(refused: Refused) -> Self {
        Self::Contact(refused)
    }
}
impl fmt::Display for PhysicsRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonFinite => write!(f, "carrier physics refused: non-finite value"),
            Self::MassOutOfRange => write!(f, "carrier physics refused: block mass out of range"),
            Self::NoMass => write!(f, "carrier physics refused: the cells have no mass"),
            Self::GravityScaleOutOfRange => {
                write!(f, "carrier physics refused: gravity scale out of range")
            }
            Self::TooFast => write!(f, "carrier physics refused: velocity above terminal speed"),
            Self::Contact(refused) => write!(f, "{refused}"),
        }
    }
}
impl std::error::Error for PhysicsRefused {}

fn checked_mass(mass: f64) -> Result<f64, PhysicsRefused> {
    if !mass.is_finite() {
        return Err(PhysicsRefused::NonFinite);
    }
    if !(0.0..=MAX_BLOCK_MASS).contains(&mass) {
        return Err(PhysicsRefused::MassOutOfRange);
    }
    Ok(mass)
}

fn finite(v: Vec3) -> Result<Vec3, PhysicsRefused> {
    if v.is_finite() {
        Ok(v)
    } else {
        Err(PhysicsRefused::NonFinite)
    }
}

/// Per-block masses: a default plus overrides by canonical block name
/// (`minecraft:iron_block`). A mod sets the masses of its own blocks;
/// a mass of zero makes a block weightless.
#[derive(Clone, Debug, PartialEq)]
pub struct MassTable {
    default: f64,
    overrides: BTreeMap<Box<str>, f64>,
}
impl Default for MassTable {
    fn default() -> Self {
        Self {
            default: DEFAULT_BLOCK_MASS,
            overrides: BTreeMap::new(),
        }
    }
}
impl MassTable {
    /// A table giving unlisted blocks `default` kilograms.
    pub fn with_default(default: f64) -> Result<Self, PhysicsRefused> {
        Ok(Self {
            default: checked_mass(default)?,
            overrides: BTreeMap::new(),
        })
    }

    /// Sets the mass of one block, replacing an earlier entry.
    pub fn set(&mut self, block: &str, mass: f64) -> Result<(), PhysicsRefused> {
        self.overrides.insert(block.into(), checked_mass(mass)?);
        Ok(())
    }

    /// The mass of one block of `block`.
    pub fn mass_of(&self, block: &str) -> f64 {
        self.overrides.get(block).copied().unwrap_or(self.default)
    }
}

/// A row-major 3×3 matrix, enough for inertia tensors.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Mat3([[f64; 3]; 3]);
impl Mat3 {
    const ZERO: Self = Self([[0.0; 3]; 3]);

    fn mul_vec(self, v: Vec3) -> Vec3 {
        let m = self.0;
        Vec3::new(
            m[0][0] * v.x + m[0][1] * v.y + m[0][2] * v.z,
            m[1][0] * v.x + m[1][1] * v.y + m[1][2] * v.z,
            m[2][0] * v.x + m[2][1] * v.y + m[2][2] * v.z,
        )
    }

    /// The inverse through the adjugate; `None` for a singular matrix.
    fn inverse(self) -> Option<Self> {
        let m = self.0;
        let c00 = m[1][1] * m[2][2] - m[1][2] * m[2][1];
        let c01 = m[1][2] * m[2][0] - m[1][0] * m[2][2];
        let c02 = m[1][0] * m[2][1] - m[1][1] * m[2][0];
        let det = m[0][0] * c00 + m[0][1] * c01 + m[0][2] * c02;
        if !det.is_finite() || det <= 0.0 {
            // Inertia tensors of bodies with mass are positive definite.
            return None;
        }
        let inv = 1.0 / det;
        Some(Self([
            [
                c00 * inv,
                (m[0][2] * m[2][1] - m[0][1] * m[2][2]) * inv,
                (m[0][1] * m[1][2] - m[0][2] * m[1][1]) * inv,
            ],
            [
                c01 * inv,
                (m[0][0] * m[2][2] - m[0][2] * m[2][0]) * inv,
                (m[0][2] * m[1][0] - m[0][0] * m[1][2]) * inv,
            ],
            [
                c02 * inv,
                (m[0][1] * m[2][0] - m[0][0] * m[2][1]) * inv,
                (m[0][0] * m[1][1] - m[0][1] * m[1][0]) * inv,
            ],
        ]))
    }
}

/// Mass, centre of mass and inertia of a carrier's cells, in its local
/// frame. Each cell is a uniform unit cube centred at `cell + 0.5`, so its
/// own inertia about its centre is `m/6` on every axis; the parallel-axis
/// theorem moves it to the common centre of mass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MassProperties {
    mass: f64,
    center: Vec3,
    inertia: Mat3,
    inverse_inertia: Mat3,
}
impl MassProperties {
    /// The properties of `(local cell, mass)` pairs. Refuses invalid
    /// masses and cells weighing nothing in total.
    pub fn from_cells(
        cells: impl IntoIterator<Item = (BlockPos, f64)>,
    ) -> Result<Self, PhysicsRefused> {
        let mut weighted: Vec<(Vec3, f64)> = Vec::new();
        let mut mass = 0.0;
        let mut moment = Vec3::ZERO;
        for (cell, cell_mass) in cells {
            let cell_mass = checked_mass(cell_mass)?;
            if cell_mass == 0.0 {
                continue;
            }
            let centre = Vec3::new(
                f64::from(cell.x) + 0.5,
                f64::from(cell.y) + 0.5,
                f64::from(cell.z) + 0.5,
            );
            mass += cell_mass;
            moment = moment.add_vector(centre.scale(cell_mass));
            weighted.push((centre, cell_mass));
        }
        if mass <= 0.0 {
            return Err(PhysicsRefused::NoMass);
        }
        let center = moment.scale(1.0 / mass);
        // Second pass about the centre of mass, so large offsets do not
        // cancel catastrophically.
        let mut inertia = Mat3::ZERO;
        for (centre, m) in weighted {
            let d = centre.subtract(center);
            let d = [d.x, d.y, d.z];
            let d2 = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
            for (row, d_row) in d.iter().enumerate() {
                for (col, d_col) in d.iter().enumerate() {
                    let diagonal = if row == col { m / 6.0 + m * d2 } else { 0.0 };
                    inertia.0[row][col] += diagonal - m * d_row * d_col;
                }
            }
        }
        let inverse_inertia = inertia.inverse().ok_or(PhysicsRefused::NonFinite)?;
        Ok(Self {
            mass,
            center,
            inertia,
            inverse_inertia,
        })
    }

    /// The properties of a stored carrier's cells weighed by `table`.
    pub fn of_carrier(carrier: &Carrier, table: &MassTable) -> Result<Self, PhysicsRefused> {
        Self::from_cells(carrier.cells().iter().map(|cell| {
            let pos = cell.pos();
            (
                BlockPos::new(i32::from(pos.x()), i32::from(pos.y()), i32::from(pos.z())),
                table.mass_of(cell.name()),
            )
        }))
    }

    /// The total mass in kilograms.
    pub fn mass(&self) -> f64 {
        self.mass
    }
    /// The centre of mass in local coordinates.
    pub fn center(&self) -> Vec3 {
        self.center
    }
    /// The inertia tensor about the centre of mass, in the local frame,
    /// row-major, in kg·blocks².
    pub fn inertia(&self) -> [[f64; 3]; 3] {
        self.inertia.0
    }

    /// The inverse inertia tensor in world space, `R I⁻¹ Rᵀ`.
    fn world_inverse_inertia_mul(&self, placement: &RigidTransform, v: Vec3) -> Vec3 {
        let rotation = placement.rotation();
        rotation.rotate(self.inverse_inertia.mul_vec(rotation.inverse_rotate(v)))
    }
}

/// How a carrier moves: its owner's steps, or simulated physics.
#[derive(Clone, Debug, PartialEq)]
pub enum CarrierMotion {
    /// The owner supplies each step; the contact kernel commits only a
    /// collision-safe fraction of it. The default.
    Kinematic,
    /// Forces, torques and gravity drive the carrier.
    Dynamic(Box<RigidBody>),
}

/// The world a body moves in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Environment {
    /// Gravitational acceleration in blocks/s², before each body's scale.
    pub gravity: Vec3,
}
impl Default for Environment {
    fn default() -> Self {
        Self {
            gravity: Vec3::new(0.0, -STANDARD_GRAVITY, 0.0),
        }
    }
}

/// The outcome of one [`RigidBody::step`].
#[derive(Clone, Debug, PartialEq)]
pub struct BodyStep {
    /// The committed placement, its pivot at the centre of mass.
    pub placement: RigidTransform,
    /// Contacts met by the rotation and the axis translations, in the
    /// order they were met (each group in the kernel's stable order).
    pub contacts: Vec<Contact>,
}

/// The simulated state of a dynamic carrier.
#[derive(Clone, Debug, PartialEq)]
pub struct RigidBody {
    mass: MassProperties,
    linear_velocity: Vec3,
    angular_velocity: Vec3,
    gravity_scale: f64,
    force: Vec3,
    torque: Vec3,
    still_ticks: u32,
    sleeping: bool,
}
impl RigidBody {
    /// An awake body at rest with full gravity.
    pub fn new(mass: MassProperties) -> Self {
        Self {
            mass,
            linear_velocity: Vec3::ZERO,
            angular_velocity: Vec3::ZERO,
            gravity_scale: 1.0,
            force: Vec3::ZERO,
            torque: Vec3::ZERO,
            still_ticks: 0,
            sleeping: false,
        }
    }

    /// The body's mass properties.
    pub fn mass_properties(&self) -> &MassProperties {
        &self.mass
    }

    /// Replaces the mass properties after cells or masses change, keeping
    /// the velocities. Wakes the body.
    pub fn set_mass_properties(&mut self, mass: MassProperties) {
        self.mass = mass;
        self.wake();
    }

    /// The centre of mass's velocity in blocks/s.
    pub fn linear_velocity(&self) -> Vec3 {
        self.linear_velocity
    }
    /// The world-space angular velocity in rad/s.
    pub fn angular_velocity(&self) -> Vec3 {
        self.angular_velocity
    }
    /// The world velocity of the material point at `local_point`:
    /// `v + ω × r`.
    pub fn point_velocity(
        &self,
        placement: &RigidTransform,
        local_point: Vec3,
    ) -> Result<Vec3, PhysicsRefused> {
        let r = self.lever(placement, finite(local_point)?);
        Ok(self
            .linear_velocity
            .add_vector(self.angular_velocity.cross(r)))
    }

    /// Sets the linear velocity, refusing non-finite or terminal-exceeding
    /// values. Wakes the body.
    pub fn set_linear_velocity(&mut self, velocity: Vec3) -> Result<(), PhysicsRefused> {
        if finite(velocity)?.length() > MAX_LINEAR_SPEED {
            return Err(PhysicsRefused::TooFast);
        }
        self.linear_velocity = velocity;
        self.wake();
        Ok(())
    }
    /// Sets the angular velocity, refusing non-finite or terminal-exceeding
    /// values. Wakes the body.
    pub fn set_angular_velocity(&mut self, velocity: Vec3) -> Result<(), PhysicsRefused> {
        if finite(velocity)?.length() > MAX_ANGULAR_SPEED {
            return Err(PhysicsRefused::TooFast);
        }
        self.angular_velocity = velocity;
        self.wake();
        Ok(())
    }

    /// The gravity scale: 1 is normal, 0 off, negative lifts.
    pub fn gravity_scale(&self) -> f64 {
        self.gravity_scale
    }
    /// Sets the gravity scale within ±[`MAX_GRAVITY_SCALE`]. Wakes the body
    /// when it changes.
    pub fn set_gravity_scale(&mut self, scale: f64) -> Result<(), PhysicsRefused> {
        if !scale.is_finite() {
            return Err(PhysicsRefused::NonFinite);
        }
        if scale.abs() > MAX_GRAVITY_SCALE {
            return Err(PhysicsRefused::GravityScaleOutOfRange);
        }
        if scale != self.gravity_scale {
            self.gravity_scale = scale;
            self.wake();
        }
        Ok(())
    }

    /// Whether the body sleeps: it skips integration until woken.
    pub fn is_sleeping(&self) -> bool {
        self.sleeping
    }
    /// Wakes the body and restarts its still-tick count.
    pub fn wake(&mut self) {
        self.sleeping = false;
        self.still_ticks = 0;
    }

    /// The world-space arm from the centre of mass to `local_point`.
    fn lever(&self, placement: &RigidTransform, local_point: Vec3) -> Vec3 {
        placement
            .rotation()
            .rotate(local_point.subtract(self.mass.center))
    }

    /// Adds a world-space `force` (N) acting at `local_point` for the next
    /// step: the force itself plus its torque about the centre of mass.
    /// A nonzero force wakes the body.
    pub fn apply_force(
        &mut self,
        placement: &RigidTransform,
        local_point: Vec3,
        force: Vec3,
    ) -> Result<(), PhysicsRefused> {
        let r = self.lever(placement, finite(local_point)?);
        let force = finite(force)?;
        let total = finite(self.force.add_vector(force))?;
        let torque = finite(self.torque.add_vector(r.cross(force)))?;
        self.force = total;
        self.torque = torque;
        if force != Vec3::ZERO {
            self.wake();
        }
        Ok(())
    }

    /// [`Self::apply_force`] with the force given in the carrier's local
    /// frame, so it turns with the carrier (a thruster or propeller).
    pub fn apply_local_force(
        &mut self,
        placement: &RigidTransform,
        local_point: Vec3,
        local_force: Vec3,
    ) -> Result<(), PhysicsRefused> {
        let force = placement.rotation().rotate(finite(local_force)?);
        self.apply_force(placement, local_point, force)
    }

    /// Adds a world-space torque (N·blocks) for the next step. A nonzero
    /// torque wakes the body.
    pub fn apply_torque(&mut self, torque: Vec3) -> Result<(), PhysicsRefused> {
        let torque = finite(torque)?;
        self.torque = finite(self.torque.add_vector(torque))?;
        if torque != Vec3::ZERO {
            self.wake();
        }
        Ok(())
    }

    /// Changes the velocities at once by a world-space `impulse` (N·s) at
    /// `local_point`; the result is capped at the terminal speeds. A
    /// nonzero impulse wakes the body.
    pub fn apply_impulse(
        &mut self,
        placement: &RigidTransform,
        local_point: Vec3,
        impulse: Vec3,
    ) -> Result<(), PhysicsRefused> {
        let r = self.lever(placement, finite(local_point)?);
        let impulse = finite(impulse)?;
        let linear = finite(
            self.linear_velocity
                .add_vector(impulse.scale(1.0 / self.mass.mass)),
        )?;
        let angular = finite(
            self.angular_velocity.add_vector(
                self.mass
                    .world_inverse_inertia_mul(placement, r.cross(impulse)),
            ),
        )?;
        self.linear_velocity = capped(linear, MAX_LINEAR_SPEED);
        self.angular_velocity = capped(angular, MAX_ANGULAR_SPEED);
        if impulse != Vec3::ZERO {
            self.wake();
        }
        Ok(())
    }

    /// Advances one tick from `placement`: integrates the accumulated
    /// force, torque and scaled gravity (semi-implicit Euler, capped at the
    /// terminal speeds), then rotates about the centre of mass and
    /// translates along Y, X and Z through the contact kernel. A blocked
    /// rotation stops the angular velocity; a blocked axis stops that
    /// velocity component. Clears the accumulators. A sleeping body with
    /// nothing applied stays put. Refusals leave the body unchanged.
    pub fn step(
        &mut self,
        geometry: &CarrierGeometry,
        placement: &RigidTransform,
        environment: &Environment,
        obstacles: &[Obstacle],
        budget: &ContactBudget,
    ) -> Result<BodyStep, PhysicsRefused> {
        let mut current = rebase_pivot(placement, self.mass.center)?;
        if self.sleeping {
            self.force = Vec3::ZERO;
            self.torque = Vec3::ZERO;
            return Ok(BodyStep {
                placement: current,
                contacts: Vec::new(),
            });
        }
        let loaded = self.force != Vec3::ZERO || self.torque != Vec3::ZERO;
        let acceleration = self
            .force
            .scale(1.0 / self.mass.mass)
            .add_vector(finite(environment.gravity)?.scale(self.gravity_scale));
        let mut linear = finite(
            self.linear_velocity
                .add_vector(acceleration.scale(TICK_SECONDS)),
        )?;
        let mut angular = finite(
            self.angular_velocity.add_vector(
                self.mass
                    .world_inverse_inertia_mul(&current, self.torque)
                    .scale(TICK_SECONDS),
            ),
        )?;
        linear = capped(linear, MAX_LINEAR_SPEED);
        angular = capped(angular, MAX_ANGULAR_SPEED);

        let mut contacts = Vec::new();
        let angle = angular.length() * TICK_SECONDS;
        if angle > 0.0 {
            let step = geometry.rotate_step(&current, angular, angle, obstacles, budget)?;
            if step.fraction > 0.0 {
                current = current.rotated(angular, angle * step.fraction)?;
            }
            if step.fraction < 1.0 {
                angular = Vec3::ZERO;
            }
            contacts.extend(step.contacts);
        }
        let delta = linear.scale(TICK_SECONDS);
        let mut components = [linear.x, linear.y, linear.z];
        for (index, unit) in [
            (1, Vec3::new(0.0, 1.0, 0.0)),
            (0, Vec3::new(1.0, 0.0, 0.0)),
            (2, Vec3::new(0.0, 0.0, 1.0)),
        ] {
            let along = unit.scale(delta.components()[index]);
            if along == Vec3::ZERO {
                continue;
            }
            let step = geometry.translate_step(&current, along, obstacles, budget)?;
            current = current.translated(along.scale(step.fraction));
            if step.fraction < 1.0 {
                components[index] = 0.0;
            }
            contacts.extend(step.contacts);
        }
        linear = Vec3::new(components[0], components[1], components[2]);

        // Commit only now, so a refused step leaves the body unchanged.
        self.linear_velocity = linear;
        self.angular_velocity = angular;
        self.force = Vec3::ZERO;
        self.torque = Vec3::ZERO;
        let still = !loaded
            && linear.length() < SLEEP_LINEAR_SPEED
            && angular.length() < SLEEP_ANGULAR_SPEED;
        if still {
            self.still_ticks = self.still_ticks.saturating_add(1);
            if self.still_ticks >= SLEEP_TICKS {
                self.sleeping = true;
                self.linear_velocity = Vec3::ZERO;
                self.angular_velocity = Vec3::ZERO;
            }
        } else {
            self.still_ticks = 0;
        }
        Ok(BodyStep {
            placement: current,
            contacts,
        })
    }
}

/// `v` shortened to at most `limit` long.
fn capped(v: Vec3, limit: f64) -> Vec3 {
    let length = v.length();
    if length > limit {
        v.scale(limit / length)
    } else {
        v
    }
}

/// The same world placement expressed with its pivot at local `pivot`:
/// `t' = t + (c - c') + R(c' - c)`, so every local point keeps its world
/// position and later rotation steps turn about the new pivot.
pub fn rebase_pivot(placement: &RigidTransform, pivot: Vec3) -> Result<RigidTransform, Refused> {
    let old = placement.pivot();
    let translation = placement
        .translation()
        .add_vector(old.subtract(pivot))
        .add_vector(placement.rotation().rotate(pivot.subtract(old)));
    RigidTransform::new(translation, pivot, placement.rotation())
}

#[cfg(test)]
mod tests;
