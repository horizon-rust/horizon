//! The collision part of `ServerGamePacketListenerImpl.handlePlayerPositionChange`, through the
//! guest's collision exclusions (arismoko/horizon#3717): a mod's boxes in which the level's blocks don't stop the
//! player are the same boxes its client moves it through.
use super::{Guest, Hub, TickCtx};
use crate::collisions::{EntityCollisions, SceneCollisions};
use crate::lan::pullback::Cause;
use horizon_core::geometry::{Aabb, ShapeOp, Vec3, VoxelShape};
use horizon_world::{
    block_collision_scan::{BlockCollisionScan, BlockCollisionWorld},
    collision_context::{CollisionContext, EntityContextKind},
    collision_exclusions::Excluding,
    entity_obstruction::EntityIdentity,
    world_movement::{
        CollisionCheckRequest, EntityMovementWorld, MovementRequest, no_world_collision,
        resolve_world_movement,
    },
};
use std::io;

impl Hub {
    /// The collision part of handlePlayerPositionChange: whether the move
    /// counts as moved wrongly (logged), and what refused it, if anything (the
    /// player is sent back where they were), and whether it came down onto something.
    pub(super) fn collide(
        &self,
        i: usize,
        to: [f64; 3],
        ctx: &TickCtx,
    ) -> (bool, Option<Cause>, bool) {
        let g = &self.guests[i];
        // noPhysics (spectators) and sleepers move freely.
        let Some(binding) = ctx.collision else {
            return (false, None, false);
        };
        if g.spectator() || g.sleeping {
            return (false, None, false);
        }
        // Entity.collide: the level's blocks, the entities that `canBeCollidedWith` the
        // player and the world border's walls (`CollisionGetter.borderCollision`, at the
        // player's x and z before the move).
        let mut scene = EntityCollisions {
            blocks: SceneCollisions {
                world: ctx.world,
                binding,
                subject: None,
            },
            entities: &self.entity_colliders,
            border: Some((ctx.border.geometry(), [g.position[0], g.position[2]])),
        };
        // A Player-cause move through the move gate (arismoko/horizon#2414); the gate records the movement
        // unchanged and its delta is what the collision resolves.
        let requested = Vec3::new(
            to[0] - g.position[0],
            to[1] - g.position[1],
            to[2] - g.position[2],
        );
        let gate = crate::move_gate::armed(
            &self.loop_context,
            g.entity_id as u32,
            "minecraft:player",
            horizon_world::entity_move::MoverType::Player,
            requested,
        );
        let movement = gate.delta();
        // A listener's decision that is not the request (arismoko/horizon#2414, ruling 5): the
        // flag comes from the gate, not from comparing deltas here — a walk's
        // step is below «moved wrongly»'s threshold, and its cancel must
        // correct the guest all the same.
        let overridden = gate.overridden();
        // `player_move_check`: a mod may let a move the checks below refuse stand.
        // Not asked for the single-player owner, as the speed check never is.
        let owner = self.singleplayer_owner == Some(g.uuid);
        let allow = |reason| {
            !owner
                && crate::move_gate::move_check_allowed(&self.loop_context, g.uuid, &g.name, reason)
        };
        // A move with no exclusions pays this one check.
        if g.collision_exclusions.is_empty() {
            return check_move(g, to, requested, movement, overridden, &allow, &mut scene);
        }
        let boxes = g.collision_exclusions.boxes();
        check_move(
            g,
            to,
            requested,
            movement,
            overridden,
            &allow,
            &mut Excluding {
                world: &mut scene,
                boxes,
            },
        )
    }

    /// Whether guest `i`'s box at `at` rests on something: the same collision as a move's,
    /// exclusions included, cuts a little fall from there short. Unlike [`Self::collide`]'s
    /// `stands`, it doesn't need the move to have come down onto it: a client sends a landing
    /// already clipped to the floor.
    pub(super) fn supported(&self, i: usize, at: [f64; 3], ctx: &TickCtx) -> bool {
        let g = &self.guests[i];
        let Some(binding) = ctx.collision else {
            return false;
        };
        let mut scene = SceneCollisions {
            world: ctx.world,
            binding,
            subject: None,
        };
        if g.collision_exclusions.is_empty() {
            return rests(g, at, &mut scene);
        }
        let boxes = g.collision_exclusions.boxes();
        rests(
            g,
            at,
            &mut Excluding {
                world: &mut scene,
                boxes,
            },
        )
    }
}

/// [`Hub::supported`] against `world`'s blocks.
fn rests<W>(g: &Guest, at: [f64; 3], world: &mut W) -> bool
where
    W: BlockCollisionWorld<Error = io::Error> + EntityMovementWorld<Error = io::Error>,
{
    let d = g.dimensions();
    let half = f64::from(d.width) / 2.0;
    let bounds = Aabb::new(
        Vec3::new(at[0] - half, at[1], at[2] - half),
        Vec3::new(at[0] + half, at[1] + f64::from(d.height), at[2] + half),
    );
    let fall = Vec3::new(0.0, -1.0e-5, 0.0);
    resolve_world_movement(
        world,
        MovementRequest {
            entity: EntityIdentity(0),
            context: CollisionContext::position(at[1])
                .with_descending(g.sneaking)
                .with_entity_kind(EntityContextKind::Player),
            bounds,
            movement: fall,
            max_step: 0.0,
            on_ground: false,
            candidate_budget: 1_000_000,
        },
    )
    .is_ok_and(|done| done.y > fall.y)
}

/// [`Hub::collide`] against `world`'s blocks, entity boxes and border.
fn check_move<W>(
    g: &Guest,
    to: [f64; 3],
    requested: Vec3,
    movement: Vec3,
    overridden: bool,
    allow: &dyn Fn(mod_api::MoveFail) -> bool,
    world: &mut W,
) -> (bool, Option<Cause>, bool)
where
    W: BlockCollisionWorld<Error = io::Error> + EntityMovementWorld<Error = io::Error>,
{
    // getBoundingBox: the box of the body's pose (swimming and crawling
    // are 0.6 tall), so a swimmer under a ceiling isn't sent back.
    let d = g.dimensions();
    let (half, height) = (f64::from(d.width) / 2.0, f64::from(d.height));
    let at = |p: [f64; 3]| {
        Aabb::new(
            Vec3::new(p[0] - half, p[1], p[2] - half),
            Vec3::new(p[0] + half, p[1] + height, p[2] + half),
        )
    };
    let (old, new) = (at(g.position), at(to));
    // player.move, then how far from the target it ended (vanilla drops
    // the vertical part: `yDist > -0.5 || yDist < 0.5` always holds).
    // The mover's own sneaking, as CollisionContext.of(player): a sneaking
    // player descends through scaffolding. Its class picks the shapes declared
    // for players, as the client's own prediction does.
    let context = CollisionContext::position(g.position[1])
        .with_descending(g.sneaking)
        .with_entity_kind(EntityContextKind::Player);
    let done = resolve_world_movement(
        world,
        MovementRequest {
            entity: EntityIdentity(0),
            context,
            bounds: old,
            movement,
            max_step: 0.6,
            on_ground: g.on_ground,
            candidate_budget: 1_000_000,
        },
    )
    .ok();
    // The gate decides what actually moves: the requested delta, a listener's
    // replacement, or nothing (a cancel). «Moved wrongly» still measures the
    // **requested** move against what happened, as vanilla measures the
    // packet's target - a cancelled move that went nowhere is the full
    // discrepancy. A decision that is not the request fails whatever the
    // distance (arismoko/horizon#2414, ruling 5): a cancel or a replacement always sends the
    // guest a correction, so a walk's small step cannot slip under the
    // threshold and keep going. Vanilla's exemptions - a creative guest, and
    // the unobstructed-start check below - belong to the distance test alone
    // (review round 1): an overridden move is refused for a creative guest
    // and from an obstructed start too.
    let moved_wrongly = g.checks_wrong_moves()
        && done.is_some_and(|done| {
            let (dx, dz) = (requested.x - done.x, requested.z - done.z);
            dx * dx + dz * dz > 0.0625
        })
        // `player_move_check`: a mod may let it stand (the move gate's own decision, `overridden`,
        // is not asked about).
        && (overridden || !allow(mod_api::MoveFail::Wrongly));
    let fail = overridden || moved_wrongly;
    // Entity.move: verticalCollisionBelow, the player "stands on something".
    let stands = done.is_some_and(|done| movement.y < 0.0 && done.y != movement.y);
    if fail {
        let unobstructed = no_world_collision(
            world,
            CollisionCheckRequest {
                entity: EntityIdentity(0),
                context: CollisionContext::position(old.min_position().y)
                    .with_entity_kind(EntityContextKind::Player),
                bounds: old,
                candidate_budget: 1_000_000,
            },
        );
        // An overridden decision is refused from wherever it starts: the
        // unobstructed-old-box exemption is the distance test's, like
        // creative above (review round 1).
        if overridden || unobstructed.unwrap_or(true) {
            let cause = if overridden {
                Cause::Gate
            } else {
                Cause::MovedWrongly
            };
            return (true, Some(cause), stands);
        }
    }
    // `ServerGamePacketListenerImpl.isEntityCollidingWithAnythingNew`: an entity or a block
    // the old box did not already touch (`CollisionGetter.getPreMoveCollisions`: the entity
    // collisions, then the blocks; the border is not among them).
    let shrink = f64::from(1.0E-5_f32);
    let shrink = Vec3::new(shrink, shrink, shrink);
    let Ok(old_shape) = VoxelShape::from_box(old.deflate(shrink)) else {
        return (fail, None, stands);
    };
    let Ok(entities) = world.entity_collisions(EntityIdentity(0), new.deflate(shrink)) else {
        return (fail, None, stands);
    };
    for shape in entities {
        if !shape
            .join_is_not_empty(&old_shape, ShapeOp::AND)
            .unwrap_or(true)
        {
            return (fail, Some(Cause::Entity), stands);
        }
    }
    let Ok(scan) = BlockCollisionScan::new(world, context, new.deflate(shrink), false, 1 << 20)
    else {
        return (fail, None, stands);
    };
    for hit in scan {
        let Ok(hit) = hit else { break };
        if !hit
            .shape
            .join_is_not_empty(&old_shape, ShapeOp::AND)
            .unwrap_or(true)
        {
            // `player_move_check`: a mod may let the player into the block.
            if !overridden && allow(mod_api::MoveFail::ClippedIntoBlock) {
                break;
            }
            return (fail, Some(Cause::Block), stands);
        }
    }
    (fail, None, stands)
}

impl Hub {
    /// Counts and logs that guest `i` is sent back to `from` after claiming `to` (horizon-rust/horizon#16273):
    /// which check did it, how long after the guest joined, was placed, entered the level and was last teleported,
    /// and whether the server's level holds the chunks of both spots and the client was sent the claim's. The
    /// first pull-back of each cause is logged, then the 2nd, 4th, 8th. Reports only: the caller sends the guest
    /// back.
    pub(super) fn note_pullback(
        &mut self,
        i: usize,
        cause: Cause,
        from: [f64; 3],
        to: [f64; 3],
        ctx: &TickCtx,
    ) {
        if !crate::lan::guest::trace_movement() {
            return;
        }
        let ticks = self.ticks;
        let chunk = |p: [f64; 3]| ((p[0].floor() as i32) >> 4, (p[2].floor() as i32) >> 4);
        let held = |p: [f64; 3]| ctx.world.chunks.contains_key(&chunk(p));
        let line = self.guests.update_nameless(i, |g| {
            let count = g.pullbacks.note(cause)?;
            Some(format!(
                "[pullback] {}: {} (#{count} of this cause, {} in all), back to ({:.2}, {:.2}, {:.2}) from a claim of \
                 ({:.2}, {:.2}, {:.2}); {} ticks since joining, {} since placed, {} since entering the level, \
                 {} since the last teleport{}; client loaded {}, loading {}; chunk held by the level: spot {}, \
                 claim {}; chunk sent to the client: claim {}; in {}",
                g.name,
                cause.name(),
                g.pullbacks.total(),
                from[0],
                from[1],
                from[2],
                to[0],
                to[1],
                to[2],
                ticks.saturating_sub(g.joined_tick),
                ticks.saturating_sub(g.placed_at),
                ticks.saturating_sub(g.level_entered),
                ticks.saturating_sub(g.teleport_tick),
                if g.awaiting_teleport.is_some() {
                    " (one awaits its answer)"
                } else {
                    ""
                },
                g.client_loaded(),
                g.loading,
                held(from),
                held(to),
                g.sent_chunks.contains(&chunk(to)),
                g.dimension,
            ))
        });
        if let Some(line) = line {
            log::info!("{line}");
        }
    }
}
