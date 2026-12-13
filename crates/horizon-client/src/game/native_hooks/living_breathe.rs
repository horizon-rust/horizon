use super::*;
use horizon_client::breathing::{AirStep, Breath};

impl Game<'_> {
    /// An entity's breathing this tick (`LivingBreatheEvent`, posted from
    /// `LivingEntity.baseTick` every tick on a server).
    pub(in crate::game) fn native_living_breathe(
        &mut self,
        entity: LivingRef,
        can_breathe: &mut bool,
        consume: &mut i32,
        refill: &mut i32,
    ) {
        self.fire_living_breathe(entity, can_breathe, consume, refill);
    }

    /// Fire `living_breathe` for a paused mob inside one transaction.
    ///
    /// Returns `Some(answer)` when the update should be applied to the decided
    /// air, or `None` when the mob is no longer eligible or the listener changed
    /// its air (rolling back transactional writes while leaving the mob's air as
    /// the listener left it).
    pub(in crate::game) fn fire_mob_breathing(
        &mut self,
        mob_id: u32,
        step: AirStep,
    ) -> Option<Breath> {
        let eligible = self
            .mobs
            .iter()
            .any(|m| m.id == mob_id && m.alive() && !m.removed && m.air == step.air);
        if !eligible {
            return None;
        }
        if !self.is_logical_server() {
            return Some(step.breath);
        }
        let Some(entity) = self.entity(mob_id).and_then(|e| self.living(e)) else {
            return Some(step.breath);
        };
        let dim = self.dim;
        let expected_air = step.air;
        let result: Result<Breath, ()> = mod_api::run_transaction(self, |game, _| {
            let mut can_breathe = step.breath.can_breathe;
            let mut consume = step.breath.consume;
            let mut refill = step.breath.refill;
            game.native_living_breathe(entity, &mut can_breathe, &mut consume, &mut refill);
            let valid = game.dim == dim
                && game.entity(mob_id) == Some(entity.entity())
                && game
                    .mobs
                    .iter()
                    .any(|m| m.id == mob_id && m.alive() && !m.removed && m.air == expected_air);
            if !valid {
                return Err(());
            }
            Ok(Breath {
                can_breathe,
                consume,
                refill,
            })
        });
        result.ok()
    }

    /// Fire `living_breathe` for the acting server guest player inside one
    /// transaction.
    ///
    /// Returns `Some(answer)` when the update should be applied to the decided
    /// air, or `None` when the player is gone, dead, in another dimension, or
    /// has different air after the listener returns (rolling back transactional
    /// writes while leaving the player's air as the listener left it).
    pub(in crate::game) fn fire_player_breathing(&mut self, step: AirStep) -> Option<Breath> {
        let entity_id = self
            .player
            .as_ref()
            .filter(|p| !p.health.dead_or_dying() && p.air == step.air)
            .map(|p| p.entity_id as u32)?;
        if !self.is_logical_server() {
            return Some(step.breath);
        }
        let Some(entity) = self.entity(entity_id).and_then(|e| self.living(e)) else {
            return Some(step.breath);
        };
        let dim = self.dim;
        let expected_air = step.air;
        let result: Result<Breath, ()> = mod_api::run_transaction(self, |game, _| {
            let mut can_breathe = step.breath.can_breathe;
            let mut consume = step.breath.consume;
            let mut refill = step.breath.refill;
            game.native_living_breathe(entity, &mut can_breathe, &mut consume, &mut refill);
            let valid = game.dim == dim
                && game.entity(entity_id) == Some(entity.entity())
                && game.player.as_ref().is_some_and(|p| {
                    p.entity_id as u32 == entity_id
                        && !p.health.dead_or_dying()
                        && p.air == expected_air
                });
            if !valid {
                return Err(());
            }
            Ok(Breath {
                can_breathe,
                consume,
                refill,
            })
        });
        result.ok()
    }
}
