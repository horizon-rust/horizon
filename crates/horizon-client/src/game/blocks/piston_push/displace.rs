//! Collided entity displacement (`Entity.move(MoverType, Vec3)`) for `EntityRef::displace`.
use super::*;

impl Game<'_> {
    /// `Entity.move(mover, delta)` for a mod's `EntityRef::displace` on a simulated
    /// entity in the entity walk: fires `entity_move` once, moves a `noPhysics` body
    /// the whole way through walls, enforces the piston per-tick axis limit when
    /// `mover == MoverType::Piston`, and otherwise runs the collided move (blocks,
    /// world border, solid entities, step-up, ground flag) while leaving velocity
    /// untouched. Returns how far the entity moved, or `None` if it is dead/removed,
    /// the destination is out of world bounds, or collision fails.
    pub(in crate::game) fn displace_walk_entity(
        &mut self,
        handle: EntityHandle,
        delta: Vec3,
        mover: MoverType,
    ) -> Option<Vec3> {
        let target = MoveWho::Entity(handle);
        let mob_step = match handle {
            EntityHandle::Mob(i) => self
                .mobs
                .get(i)
                .map(|m| m.max_up_step(&self.motion.attributes)),
            _ => None,
        };
        let (body, no_physics) = with_entity!(self, handle, entity => {
            if !entity.is_alive() || entity.is_removed() {
                return None;
            }
            let stored = self.persist.no_physics.get(&entity.id()).copied();
            (
                Body {
                    bounds: Entity::bounds(entity),
                    position: entity.position(),
                    on_ground: entity.on_ground(),
                    step_height: mob_step.unwrap_or_else(|| entity.get_step_height()),
                    supported: false,
                },
                entity.no_physics(stored),
            )
        });
        let mut gate = self.entity_move(target, mover, delta);
        if gate.skipped() {
            return Some(Vec3::ZERO);
        }
        let mut movement = gate.delta();
        if no_physics {
            let dest = [
                body.position.x + movement.x,
                body.position.y + movement.y,
                body.position.z + movement.z,
            ];
            if !super::super::native_entity_moves::in_bounds(dest) {
                return None;
            }
            if movement.length_squared() > 0.0 {
                self.apply_push(&mut gate, target, movement);
            }
            return Some(movement);
        }
        if mover == MoverType::Piston {
            let time = self.world.game_time;
            movement = match handle {
                EntityHandle::Mob(i) => self.mobs[i]
                    .piston
                    .limit(movement, || Ok::<i64, ()>(time))
                    .ok()?,
                _ => PistonMovement::default()
                    .limit(movement, || Ok::<i64, ()>(time))
                    .ok()?,
            };
        }
        let entities = self.pushed_entity_colliders(target);
        let moved = pushed_movement(
            &mut gate,
            SceneCollisions {
                world: &self.world,
                binding: self.collision,
                subject: None,
            },
            self.border.geometry(),
            [body.position.x, body.position.z],
            body.bounds,
            movement,
            body.step_height,
            body.on_ground,
            None,
            &entities,
        )
        .ok()?;
        let dest = [
            body.position.x + moved.x,
            body.position.y + moved.y,
            body.position.z + moved.z,
        ];
        if !super::super::native_entity_moves::in_bounds(dest) {
            return None;
        }
        self.set_pushed_on_ground(target, movement, moved);
        if moved.length_squared() > 0.0 {
            self.apply_push(&mut gate, target, moved);
        }
        Some(moved)
    }
}
