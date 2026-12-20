# Design: rigid-body physics for carriers

Contract for [horizon-rust/horizon#25236](https://github.com/horizon-rust/horizon/issues/25236), built on
[moving structures](moving-structures.md). Motivation: porting Create Aeronautics (Sable), whose airships are
structures driven by forces (propellers, balloons, gravity) rather than by scripted steps.

## Where moving structures stand

What the physics builds on, as of this note:

| Slice of [moving structures](moving-structures.md#proposed-board-issues) | State |
| --- | --- |
| 1. Data model and bounded codec | Landed: `horizon-world/src/carrier/{model,codec}.rs` |
| 2. Transactional ownership store | Landed, not wired into gameplay: `horizon-client/src/carrier_store.rs`, `game/world/carrier_transfers.rs` |
| 5. Rigid contact kernel | Landed as a pure harness: `horizon-world/src/carrier/contact.rs` |
| 3, 4, 6–10: residency, local adapters, server contact integration, tracking, drawing, public handles, enablement | Not started |

So no carrier exists in a running world yet: nothing ticks one, sends one to clients or draws one, and the mod
API has no `StructureRef`. The physics therefore lands the same way the kernel did, as a pure disabled piece in
`horizon-world/src/carrier/rigid.rs`. Its server-tick and mod API wiring follow slices 6 and 9.

## Two motion modes

A carrier's `CarrierMotion` is `Kinematic` (the default) or `Dynamic(RigidBody)`.

- **Kinematic** is the existing contract: the owner (a `StructureMotionPart`) supplies a step, and the kernel
  commits only its collision-safe fraction. Excess motion is refused, never clamped.
- **Dynamic** integrates accumulated forces, torques and scaled gravity into a step, then feeds it through the
  same kernel. Rotation (about the centre of mass) goes first, then translation one axis at a time in vanilla's
  entity order Y, X, Z, each through `rotate_step` / `translate_step`. Tunnelling, crushing and the trust limits
  stay with the kernel.

Switching modes keeps the transform. Switching to dynamic starts the body at rest and awake.

## Units and integration

SI with blocks as metres: kilograms, seconds, newtons. The step is fixed at one tick (0.05 s), integrated
semi-implicitly (velocity first, then position with the new velocity), so results are deterministic and identical
on integrated, LAN and dedicated servers given the same inputs.

- Linear velocity is the centre of mass's, in blocks/s. Angular velocity is a world-space axis times rad/s.
- Speeds are capped at 95% of the kernel's per-step limits (19 blocks/s, about 4.75°/tick), so an integrated
  step never trips the kernel's refusal. This cap is a terminal speed of the simulation, not a clamp of a mod's
  request: velocity writes above it are refused.
- The gyroscopic term (`ω × Iω`) is left out for stability with explicit integration, so a free asymmetric
  body keeps its angular velocity instead of precessing. Revisit with an implicit gyroscopic solve if a port
  needs it.

## Mass properties

Each cell is a uniform unit cube centred at `cell + 0.5`. Its mass comes from a `MassTable`: a default
(1000 kg, a cubic metre at water density) plus overrides by canonical block name that mods set for their
blocks. Mass 0 makes a block weightless; negative, non-finite or above 10⁶ kg is refused. Total mass, centre of
mass and the inertia tensor about it (each cube's `m/6` plus the parallel-axis term) are recomputed when cells or
masses change; a carrier whose cells weigh nothing cannot be dynamic.

## Forces, gravity and sleeping

- `apply_force(point, force)`: a world-space force at a local point adds the force and `r × F` about the centre
  of mass. `apply_local_force` takes the force in the carrier frame, so a thruster turns with the ship.
  `apply_torque`, `apply_impulse(point, impulse)` (instant velocity change) complete the set. Accumulators clear
  after each step; a mod applies continuous forces every tick.
- Read-back: linear and angular velocity, the velocity of any local point (`v + ω × r`), mass, centre of mass,
  inertia. Validated velocity writes.
- Gravity: the level's acceleration (default 9.81 blocks/s² down) times a per-body scale within ±16. Zero turns
  it off; negative lifts.
- Sleeping: 20 consecutive ticks with no applied load, speed under 0.05 blocks/s and spin under 0.05 rad/s put
  the body to sleep. A sleeping body skips integration and costs no contact work. Any nonzero force, torque or
  impulse, a velocity write, a gravity-scale change or new mass properties wake it. The server integration must
  also wake bodies whose support changes (a block broken or placed in their swept bounds, another carrier
  touching them): that wiring belongs to part 3.

All inputs are untrusted: NaN, infinity and accumulator overflow are refused and leave the body unchanged; a
step the kernel refuses (budget, limits) also leaves it unchanged.

## Contact response in part 1

Part 1 has the minimal response the kinematic kernel allows: a blocked rotation stops the angular velocity, and
a blocked axis stops that component of the linear velocity (fully inelastic, frictionless on the free axes).
That is enough for a body to fall, land without penetration, slide and fall asleep. It is not enough for
tipping over an edge, bouncing or friction: part 2 replaces it.

## Plan

1. **Part 1 (this note's first pull request):** `carrier/rigid.rs`: motion modes, mass table and mass
   properties, forces/torques/impulses at local points, velocity read-back and writes, gravity scale, sleeping,
   integration through the kernel. Deterministic unit tests: inertia of known shapes, scaled free fall, torque
   to angular velocity, off-centre force and impulse, sleep and wake, landing.
2. **Part 2, contact impulses:** contact points and normals from the kernel's oriented-box tests (the kernel
   reports only which cells met today), a sequential-impulse solver with Coulomb friction and restitution per
   block (mod-set, like mass), resting contact without jitter, against world blocks.
3. **Part 3, server integration:** physics mode on the level carrier manager (after moving-structures slice 6):
   per-tick step in `tick_server`, wake on nearby block changes, obstacles gathered from the swept bounds,
   level gravity, persisted body state (codec schema 2: mode, velocities, gravity scale, sleep; forces are not
   persisted), tracked velocities for client extrapolation.
4. **Part 4, carrier–carrier contact:** both bodies dynamic, or one kinematic (infinite mass), using the kernel's
   carrier obstacles with UUID ordering for determinism.
5. **Part 5, joints:** carrier–carrier and carrier–world hinge (axis, optional limits and motor) and spring
   (rest length, stiffness, damping), solved with the contact impulses; broken joints when a mod-set impulse
   limit is exceeded.
6. **Part 6, mod API:** after moving-structures slice 9 adds `StructureRef`. Proposed: `StructureRef::motion_mode`
   / `set_motion_mode`, `apply_force`, `apply_local_force`, `apply_torque`, `apply_impulse`,
   `linear_velocity`, `angular_velocity`, `point_velocity`, `set_*_velocity`, `gravity_scale`,
   `set_gravity_scale`, `is_sleeping`, `wake`, `mass_properties`; `ServerHost::set_block_mass` and
   `set_block_friction` / `set_block_restitution`; `JointRef` for joints. Reads take `Host`, writes
   `ServerHost`, through the generated native/wasm boundary, with docs in `docs/native-mods.md`.

## Open questions

- **Default gravity.** 9.81 blocks/s² is physical; vanilla entities fall at about 0.08 blocks/tick², roughly
  32 blocks/s². Physical is proposed so masses and forces from physics-based mods (Sable, Valkyrien Skies) port
  unchanged; a level could expose its own value later.
- **Default block mass.** 1000 kg for every block until mods set theirs; an alternative is a per-material
  default (wood, stone, metal) from block properties.
- **Global budget.** Like the kinematic kernel, an aggregate cap on awake dynamic carriers per level should come
  from part 3's measurements.
