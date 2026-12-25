//! Arrow and trident damage, post-attack effects and deflection.
use super::super::{EntityHit, Game, MobEvent, Projectile, Result, Species, Who, arrow_miss};
use super::ImpactDamage;

impl Game<'_> {
    // ThrownTrident.onHitEntity: 8 damage (Impaling on aquatic mobs),
    // dealt whether or not the hurt lands, then it bounces off.
    pub(super) fn land_trident_on_entity(
        &mut self,
        p: &Projectile,
        who: Who,
        damage: ImpactDamage<'_>,
    ) {
        let ImpactDamage { source, aim, dealt } = damage;
        let mut trident = p.clone();
        let victim = match who {
            Who::Mob(id) => self
                .mobs
                .iter()
                .find(|m| m.id == id)
                .map(|m| m.kind.id.clone()),
            Who::Player => Some("minecraft:player".to_owned()),
        };
        let amount = self.shot_damage(&mut trident, victim.as_deref(), who);
        let hurt = match who {
            Who::Player => self.attack_hits_player(
                amount,
                [p.previous.x, p.previous.y, p.previous.z],
                "minecraft:trident",
            ),
            Who::Mob(id) => {
                let hit = self.damage_projectile_with_weapon(p, id, amount, source, aim);
                *dealt += hit.dealt;
                hit.reported
            }
        };
        let outcome = if hurt {
            self.shot_post_attack(p, who, "minecraft:trident", "minecraft:trident");
            // `ThrownTrident.onHitEntity`'s attacker loop on the
            // trident item, thrower a mob or gone or not. Stock
            // Fire Aspect refuses for an owned trident (it needs
            // a direct source); a datapack effect without that
            // requirement applies, and an ownerless trident's
            // source is direct (the trident is its own causing
            // entity), so Fire Aspect applies there too.
            if let Some(stack) = p.arrow.as_ref().map(|a| a.pickup_item.clone()) {
                self.item_post_attack(
                    &stack,
                    who,
                    p.owner,
                    "minecraft:trident",
                    "minecraft:trident",
                    p.owner == Some(Who::Player) && p.guest.is_none(),
                );
            }
            EntityHit::Hurt
        } else {
            EntityHit::Refused
        };
        self.finish_arrow_hit(trident, outcome);
    }

    pub(super) fn land_arrow_on_entity(
        &mut self,
        p: &Projectile,
        who: Who,
        damage: ImpactDamage<'_>,
    ) -> Result<()> {
        let ImpactDamage { source, aim, dealt } = damage;
        let mut arrow = p.clone();
        let victim = match who {
            Who::Player => Some("minecraft:player".to_owned()),
            Who::Mob(id) => self
                .mobs
                .iter()
                .find(|m| m.id == id)
                .map(|m| m.kind.id.clone()),
        };
        let amount = self.shot_damage(&mut arrow, victim.as_deref(), who);
        let player_fire = self.player.as_ref().map(|pl| pl.fire_ticks);
        // AbstractArrow.onHitEntity saves the fire, ignites, then puts
        // it back when hurtOrSimulate fails and the target still takes
        // a projectile's side effects.
        let mob_fire = match who {
            Who::Mob(id) => self.mobs.iter().find(|m| m.id == id).map(|m| m.fire_ticks),
            Who::Player => None,
        };
        let mut dodged = false;
        // AbstractArrow.onHitEntity: a burning arrow sets its target alight.
        if p.arrow.as_ref().is_some_and(|a| a.on_fire()) {
            self.handle_mob_events(vec![MobEvent::Ignite(who, 5)])?;
        }
        let hurt = match who {
            Who::Player => {
                let hurt = self.arrow_hits_player(amount, p);
                // AbstractArrow.onHitEntity: a hit that hurt leaves a
                // non-piercing arrow stuck in the body.
                if hurt && p.arrow.as_ref().is_some_and(|a| (a.pierce as i8) <= 0) {
                    self.combat.stuck.add_arrow();
                }
                hurt
            }
            Who::Mob(id) => {
                let outcome = self.damage_projectile_with_weapon(p, id, amount, source, aim);
                *dealt += outcome.dealt;
                let hurt = outcome.reported;
                // AbstractArrow.onHitEntity: a hit that hurt leaves a
                // non-piercing arrow stuck in the body, as it does a
                // player's.
                if hurt
                    && p.arrow.as_ref().is_some_and(|a| (a.pierce as i8) <= 0)
                    && let Some(m) = self.mobs.iter_mut().find(|m| m.id == id)
                {
                    m.extra.stuck.add_arrow();
                }
                dodged = !hurt
                    && self.mobs.iter().find(|m| m.id == id).is_some_and(|m| {
                        m.species() == Species::Enderman
                            && horizon_client::mobs::enderman::dodges(m, &source)
                    });
                if p.owner == Some(Who::Player) {
                    self.remember_mob_player_credit(id);
                    if hurt
                        && outcome.tail_ran
                        && let Some(m) = self.mobs.iter().find(|m| m.id == id)
                    {
                        // LivingEntity.hurtServer: PLAYER_HURT_ENTITY.
                        let victim = self.mob_entity(m);
                        let spectral = p
                            .arrow
                            .as_ref()
                            .is_some_and(|a| &*a.pickup_item.item == "minecraft:spectral_arrow");
                        let kind = if spectral {
                            "minecraft:spectral_arrow"
                        } else {
                            "minecraft:arrow"
                        };
                        let direct =
                            self.projectile_view(kind, p.position, |g| g.projectile_nbt(p));
                        self.player_hit(&victim, "minecraft:arrow", Some(direct), amount);
                    }
                    // AbstractArrow.onHitEntity: a piercing arrow adds what it
                    // killed to its list and passes the whole list on every
                    // hurt; any other arrow passes its victim on a kill.
                    if hurt && let Some(m) = self.mobs.iter().find(|m| m.id == id) {
                        let killed = !m.alive();
                        let victim = self.mob_entity(m);
                        let weapon = p.arrow.as_ref().and_then(|a| a.fired_from_weapon.as_ref());
                        match arrow
                            .arrow
                            .as_mut()
                            .and_then(|a| a.pierced_and_killed.as_mut())
                        {
                            Some(list) => {
                                if killed {
                                    list.push(victim);
                                }
                                let victims = list.clone();
                                self.trigger_killed_by_arrow(&victims, weapon);
                            }
                            None if killed => self.trigger_killed_by_arrow(&[victim], weapon),
                            None => {}
                        }
                    }
                }
                hurt
            }
        };
        self.apply_arrow_punch(p, who, hurt)?;
        if hurt {
            let spectral = p
                .arrow
                .as_ref()
                .is_some_and(|a| &*a.pickup_item.item == "minecraft:spectral_arrow");
            let direct = if spectral {
                "minecraft:spectral_arrow"
            } else {
                "minecraft:arrow"
            };
            self.shot_post_attack(p, who, direct, "minecraft:arrow");
            self.arrow_post_hurt_effects(p, who);
        }
        match (hurt, who) {
            (true, _) => self.finish_arrow_hit(arrow, EntityHit::Hurt),
            // What the player took no damage from (a raised shield)
            // keeps its fire as it was and turns the arrow back.
            (false, Who::Player) => {
                if let (Some(pl), Some(ticks)) = (self.player.as_mut(), player_fire) {
                    pl.set_remaining_fire_ticks(ticks);
                }
                self.finish_arrow_hit(arrow, EntityHit::Refused);
            }
            // EnderMan.hurtServer teleported away: the arrow flies on.
            (false, Who::Mob(_)) if dodged => {
                self.finish_arrow_hit(arrow, arrow_miss(true));
            }
            // hurtOrSimulate returned false and
            // projectileReceivesSideEffectsOnHit(false) is the default
            // (Shulker.hurtServer on a closed shell, invulnerability).
            // The fire the arrow just set goes back, then
            // deflect(REVERSE, entity, owner, false, 0.2). The hit
            // sound plays only when the hurt lands.
            (false, Who::Mob(id)) => {
                if let (Some(m), Some(ticks)) =
                    (self.mobs.iter_mut().find(|m| m.id == id), mob_fire)
                {
                    m.fire_ticks = ticks;
                }
                self.finish_arrow_hit(arrow, arrow_miss(false));
            }
        }
        Ok(())
    }

    fn apply_arrow_punch(&mut self, p: &Projectile, who: Who, hurt: bool) -> Result<()> {
        // doKnockback: Punch pushes along the flight, less the target's
        // knockback resistance.
        let flight = (p.velocity.x * p.velocity.x + p.velocity.z * p.velocity.z).sqrt();
        let resistance = match who {
            Who::Player => self
                .player
                .as_mut()
                .and_then(|pl| pl.attribute("minecraft:knockback_resistance").ok())
                .unwrap_or(0.0),
            Who::Mob(id) => self
                .mobs
                .iter()
                .find(|m| m.id == id)
                .map_or(0.0, |m| m.knockback_resistance()),
        };
        let knockback = if !hurt {
            0.0
        } else if let Some(weapon) = p.arrow.as_ref().and_then(|a| a.fired_from_weapon.as_ref()) {
            let victim = match who {
                Who::Player => Some("minecraft:player"),
                Who::Mob(id) => self
                    .mobs
                    .iter()
                    .find(|m| m.id == id)
                    .map(|m| m.kind.id.as_str()),
            };
            let owner = match p.owner {
                Some(Who::Player) => Some("minecraft:player"),
                Some(Who::Mob(id)) => self
                    .mobs
                    .iter()
                    .find(|m| m.id == id)
                    .map(|m| m.kind.id.as_str()),
                None => None,
            };
            let arrow_type = if p
                .arrow
                .as_ref()
                .is_some_and(|a| &*a.pickup_item.item == "minecraft:spectral_arrow")
            {
                "minecraft:spectral_arrow"
            } else {
                "minecraft:arrow"
            };
            // `Enchantment.damageContext`: ORIGIN is the victim's position.
            let origin = match who {
                Who::Player => self
                    .player
                    .as_ref()
                    .map(|p| [p.position.x, p.position.y, p.position.z]),
                Who::Mob(id) => self
                    .mobs
                    .iter()
                    .find(|m| m.id == id)
                    .map(|m| [m.position.x, m.position.y, m.position.z]),
            };
            let ctx = horizon_client::enchant::EffectContext {
                this: victim,
                origin,
                attacker: owner,
                direct_attacker: Some(arrow_type),
                damage_type: Some("minecraft:arrow"),
                items: Some(self.res.items()),
                ..Default::default()
            };
            self.res.stations().enchantments.modify_value(
                Some(weapon),
                "minecraft:knockback",
                &ctx,
                &mut self.world.random,
                0.0,
            )
        } else {
            p.bonus.punch as f32
        };
        let push = f64::from(knockback) * 0.6 * (1.0 - resistance).max(0.0);
        if hurt && push > 0.0 && flight > 1e-6 {
            let k = push / flight;
            self.handle_mob_events(vec![MobEvent::Push {
                target: who,
                velocity: [p.velocity.x * k, 0.1, p.velocity.z * k],
            }])?;
        }
        Ok(())
    }
}
