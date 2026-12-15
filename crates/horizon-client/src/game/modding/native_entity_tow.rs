//! Towed general entities for native server mods (`entity_move_with_collision`, `entity_tow`,
//! `entity_untow`, `entity_tow_state`): a declared general entity moves against the blocks as
//! `Entity.move` does, and can be hitched behind another entity, which the tick walk then follows
//! each tick as Nifty Carts' `AbstractDrawnEntity.pulledTick` does. The numbers and the plan are
//! `entities/general/tow.rs`'s; this is the world half. Server only: clients see the entity move
//! through the ordinary tracking updates of a general row.
use super::Game;
use super::commands::Target;
use super::entity::EntityHandle;
use super::general::tow::{self, Plan, Puller, TowEntry};
use super::move_gate::MoveWho;
use horizon_core::geometry::Vec3;
use horizon_world::entity_move::MoverType;
use mod_api::{EntityMoved, EntityRef, TowEnd, TowSpec, TowState};

/// How far under its feet a general entity looks for the ground it stands on
/// (`Entity.onGround` after a move that landed).
const GROUND_PROBE: f64 = 1.0e-3;

impl Game<'_> {
    /// Moves a general row by `delta` against the blocks (`Entity.move(MoverType.SELF, ...)`).
    pub(super) fn entity_move_with_collision(
        &mut self,
        entity: EntityRef,
        delta: [f64; 3],
        step_height: f64,
    ) -> Option<EntityMoved> {
        if !self.is_logical_server()
            || !delta.iter().all(|v| v.is_finite())
            || !step_height.is_finite()
            || step_height < 0.0
        {
            return None;
        }
        let Some(Target::General(id)) = self.native_entity_target(entity) else {
            return None;
        };
        self.general_move(entity, id, delta, step_height, None)
    }

    /// The move of the row `id`: the `entity_move` hook first, then the blocks' collision. `grounded`
    /// is what the caller knows of the row's `onGround`; `None` probes for ground under it.
    fn general_move(
        &mut self,
        entity: EntityRef,
        id: u32,
        delta: [f64; 3],
        step_height: f64,
        grounded: Option<bool>,
    ) -> Option<EntityMoved> {
        let level = self.entity_level(entity)?;
        let index = self
            .resident_entities
            .general
            .rows
            .iter()
            .position(|row| row.id == id)?;
        let (position, width, height) = {
            let row = &self.resident_entities.general.rows[index];
            if row.mount.is_some() {
                return None;
            }
            let (width, height) = row.effective_dimensions();
            (row.position, width, height)
        };
        let gate = self.entity_move(
            MoveWho::Entity(EntityHandle::General(index)),
            MoverType::SelfMovement,
            Vec3::new(delta[0], delta[1], delta[2]),
        );
        // A listener may have removed or reordered the rows.
        if self
            .resident_entities
            .general
            .rows
            .get(index)
            .is_none_or(|row| row.id != id)
        {
            return None;
        }
        let at = position.components();
        let still = EntityMoved {
            delta: [0.0; 3],
            on_ground: grounded.unwrap_or(false),
            horizontal_collision: false,
            vertical_collision: false,
        };
        if gate.skipped() {
            return Some(still);
        }
        let movement = gate.delta().components();
        if !movement.iter().all(|v| v.is_finite()) {
            return Some(still);
        }
        let bb = tow::box_at(at, width, height);
        let mut region = tow::reach(bb, movement, step_height);
        region[1] -= GROUND_PROBE;
        let boxes = self.level_collision_boxes(level, region)?;
        let on_ground = grounded.unwrap_or_else(|| {
            tow::collide_boxes(bb, &boxes, [0.0, -GROUND_PROBE, 0.0])[1] > -GROUND_PROBE
        });
        let moved = tow::move_over(bb, &boxes, movement, step_height, on_ground);
        let row = &mut self.resident_entities.general.rows[index];
        row.position = Vec3::new(
            at[0] + moved.delta[0],
            at[1] + moved.delta[1],
            at[2] + moved.delta[2],
        );
        row.velocity = Vec3::new(moved.delta[0], moved.delta[1], moved.delta[2]);
        Some(moved)
    }

    /// Hitches the general row `entity` behind `puller`.
    pub(super) fn entity_tow(
        &mut self,
        entity: EntityRef,
        puller: EntityRef,
        spec: TowSpec,
    ) -> bool {
        let numbers = [
            spec.spacing,
            spec.hitch,
            spec.slack,
            spec.minimum_rest,
            spec.release_before,
            spec.release_after,
            spec.step_height,
        ];
        if !self.is_logical_server()
            || entity == puller
            || !numbers.iter().all(|v| v.is_finite())
            || [
                spec.spacing,
                spec.slack,
                spec.minimum_rest,
                spec.release_before,
                spec.release_after,
                spec.step_height,
            ]
            .iter()
            .any(|v| *v < 0.0)
        {
            return false;
        }
        let Some(Target::General(id)) = self.native_entity_target(entity) else {
            return false;
        };
        if self.entity_level(entity) != self.entity_level(puller)
            || self.read_puller(puller).is_none()
        {
            return false;
        }
        let rows = &self.resident_entities.general.rows;
        if rows
            .iter()
            .find(|row| row.id == id)
            .is_none_or(|row| row.mount.is_some())
        {
            return false;
        }
        self.resident_entities.general.tows.insert(
            id,
            TowEntry {
                puller,
                spec,
                fall: 0.0,
                moved: EntityMoved {
                    delta: [0.0; 3],
                    on_ground: false,
                    horizontal_collision: false,
                    vertical_collision: false,
                },
                distance: 0.0,
                ended: None,
            },
        );
        true
    }

    /// Lets the general row go from its tow.
    pub(super) fn entity_untow(&mut self, entity: EntityRef) -> bool {
        let Some(Target::General(id)) = self.native_entity_target(entity) else {
            return false;
        };
        self.resident_entities.general.tows.remove(&id).is_some()
    }

    /// The row's tow as the last tick left it.
    pub(super) fn entity_tow_state(&self, entity: EntityRef) -> Option<TowState> {
        let Some(Target::General(id)) = self.native_entity_target(entity) else {
            return None;
        };
        let entry = self.resident_entities.general.tows.get(&id)?;
        Some(TowState {
            puller: entry.puller,
            distance: entry.distance,
            moved: entry.moved,
            ended: entry.ended,
        })
    }

    /// What the tow reads of its puller: where it is, which way it faces, how wide it is and
    /// whether it stands. None when it is gone.
    fn read_puller(&self, puller: EntityRef) -> Option<Puller> {
        let position = self.entity_position(puller)?;
        let yaw = f64::from(self.entity_rotation(puller)?[0]);
        let width = self.entity_dimensions(puller).map_or(0.6, |d| d[0]);
        let on_ground = self.entity_on_ground(puller).unwrap_or(true);
        Some(Puller {
            position,
            yaw,
            width,
            on_ground,
        })
    }

    /// One tick of the row `id`'s tow, before its own tick: `AbstractDrawnEntity.pulledTick`.
    pub(in crate::game) fn tick_tow(&mut self, id: u32) {
        let general = &self.resident_entities.general;
        let Some(&entry) = general.tows.get(&id) else {
            return;
        };
        if entry.ended.is_some() {
            return;
        }
        let Some(row) = general.rows.iter().find(|row| row.id == id) else {
            return;
        };
        let at = row.position.components();
        let height = row.effective_dimensions().1;
        let Some(epoch) = self.native_lifecycle.epoch() else {
            return;
        };
        let entity = EntityRef::new(epoch, id);
        let ended = |game: &mut Self, why: TowEnd| {
            if let Some(entry) = game.resident_entities.general.tows.get_mut(&id) {
                entry.ended = Some(why);
            }
        };
        let level = self.entity_level(entity);
        let puller = if level.is_some() && level == self.entity_level(entry.puller) {
            self.read_puller(entry.puller)
        } else {
            None
        };
        let Some(puller) = puller else {
            return ended(self, TowEnd::PullerGone);
        };
        // `Entity.tick`: gravity pulls the delta movement down before the move.
        let fall = tow::next_fall(entry.fall, entry.spec.gravity);
        let (yaw, pitch, movement) = match tow::plan(at, &puller, &entry.spec, fall) {
            Plan::Release(why) => return ended(self, why),
            Plan::Move {
                yaw,
                pitch,
                movement,
            } => (yaw, pitch, movement),
        };
        if let Some(row) = self
            .resident_entities
            .general
            .rows
            .iter_mut()
            .find(|row| row.id == id)
        {
            row.rotation = [yaw, pitch.unwrap_or(row.rotation[1])];
        }
        // `setOnGround(true)` before the move: a pulled entity may always climb a step.
        let Some(moved) =
            self.general_move(entity, id, movement, entry.spec.step_height, Some(true))
        else {
            return ended(self, TowEnd::PullerGone);
        };
        let now = self
            .resident_entities
            .general
            .rows
            .iter()
            .find(|row| row.id == id)
            .map_or(at, |row| row.position.components());
        let (behind, distance) = tow::left_behind(now, &puller, &entry.spec);
        // `shouldRemovePulling`: stopped by a wall, with the wall between it and its puller.
        let blocked = moved.horizontal_collision
            && level.is_some_and(|level| {
                let puller_height = self.entity_dimensions(entry.puller).map_or(1.0, |d| d[1]);
                self.level_line_of_sight(
                    level,
                    [now[0], now[1] + height, now[2]],
                    [
                        puller.position[0],
                        puller.position[1] + puller_height / 2.0,
                        puller.position[2],
                    ],
                ) == Some(false)
            });
        if let Some(entry) = self.resident_entities.general.tows.get_mut(&id) {
            // `Block.updateEntityAfterFallOn`: a landing or a ceiling ends the fall.
            entry.fall = if moved.vertical_collision { 0.0 } else { fall };
            entry.moved = moved;
            entry.distance = distance;
            entry.ended = if blocked {
                Some(TowEnd::Blocked)
            } else if behind {
                Some(TowEnd::LeftBehind)
            } else {
                None
            };
        }
    }

    /// Forgets the tows of rows that are gone.
    pub(in crate::game) fn prune_tows(&mut self) {
        let general = &mut self.resident_entities.general;
        if general.tows.is_empty() {
            return;
        }
        let rows = &general.rows;
        general
            .tows
            .retain(|id, _| rows.iter().any(|row| row.id == *id));
    }
}
