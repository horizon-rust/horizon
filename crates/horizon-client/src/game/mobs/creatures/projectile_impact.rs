//! Contact with special targets can consume the hit before the landing effects.
mod arrow;
mod fireball;
mod throwable;

use super::{
    Damage, DealtStats, EntityHit, Game, Hit, HurtOutcome, Projectile, ProjectileKind,
    RandomSource, Result, Species, Vec3, Who, pickable_projectile_hit,
};
use horizon_client::mobs::Aim;

/// The direct hit's source and aim, with credit kept in the enclosing attack.
struct ImpactDamage<'a> {
    source: Damage,
    aim: Option<Aim>,
    dealt: &'a mut DealtStats,
}

impl Game<'_> {
    /// Whether a hit on a dragon part or crystal consumes the whole impact.
    pub(super) fn dragon_contact_ends_hit(&mut self, p: &Projectile, id: u32) -> bool {
        let by_player = p.owner == Some(Who::Player);
        if p.arrow.is_some() {
            // AbstractArrow.onHitEntity: spent if the part or crystal took
            // it, else turned back (a perched dragon sets it alight first).
            let mut arrow = p.clone();
            let amount = self.shot_damage(
                &mut arrow,
                Some(if id >= crate::game::dragon::CRYSTAL_IDS {
                    "minecraft:end_crystal"
                } else {
                    "minecraft:ender_dragon"
                }),
                Who::Mob(id),
            );
            let outcome = match self.hit_special(
                id,
                amount,
                by_player,
                self.projectile_damage_kind(p),
                Some(p),
            ) {
                crate::game::dragon::Hurt::Landed { .. } => EntityHit::Hurt,
                crate::game::dragon::Hurt::Refused => EntityHit::Refused,
                crate::game::dragon::Hurt::Shrugged => {
                    if let Some(a) = arrow.arrow.as_mut() {
                        a.ignite_for_seconds(1.0);
                    }
                    EntityHit::Refused
                }
            };
            self.finish_arrow_hit(arrow, outcome);
            return true;
        }
        let amount = match p.kind {
            ProjectileKind::SmallFireball => 5.0,
            ProjectileKind::LargeFireball { .. } => 6.0,
            ProjectileKind::IceBall => p.ice_ball_damage(),
            ProjectileKind::Thrown(t) => t.damage,
            _ => 0.0,
        };
        let kind = match p.kind {
            ProjectileKind::SmallFireball | ProjectileKind::LargeFireball { .. } => {
                horizon_client::mobs::DamageKind::Fireball
            }
            _ => horizon_client::mobs::DamageKind::Thrown,
        };
        self.hit_special(id, amount, by_player, kind, Some(p));
        // ThrowableProjectile.onHit goes on after onHitEntity: a pearl
        // still takes its owner to where it broke (into the crystal's
        // blast), an egg still hatches, a snowball still breaks. A large
        // fireball still explodes (LargeFireball.onHit), whatever the
        // part or crystal made of its hit (both refuse fire), and the
        // blast takes the crystal.
        !matches!(
            p.kind,
            ProjectileKind::EnderPearl
                | ProjectileKind::Egg
                | ProjectileKind::Snowball
                | ProjectileKind::IceBall
                | ProjectileKind::Thrown(_)
                | ProjectileKind::LargeFireball { .. }
        )
    }

    pub(super) fn arrow_hit_object(&mut self, p: &Projectile, id: u32) -> bool {
        if self.item_frames.iter().any(|f| f.id == id) {
            // AbstractArrow.onHitEntity on an item frame: spent when the
            // frame took the hit, turned back when a fixed one refused it.
            let (cause, creative) = self.projectile_source(p.owner, p.guest);
            let damage_type = horizon_client::health::damage_type(
                self.projectile_damage_kind(p),
                cause.is_some(),
            );
            let hurt = self.projectile_hurts_frame_from(id, cause, creative, damage_type);
            let outcome = if hurt {
                EntityHit::Hurt
            } else {
                EntityHit::Refused
            };
            self.finish_arrow_hit(p.clone(), outcome);
            return true;
        }
        if let Some(i) = self.carts.iter().position(|c| c.id == id) {
            // AbstractArrow.onHitEntity on a minecart.
            let mut arrow = p.clone();
            let victim_type = self.carts[i].kind.id().to_owned();
            let amount = self.shot_damage(&mut arrow, Some(&victim_type), Who::Mob(id));
            let burning = p.arrow.as_ref().is_some_and(|a| a.on_fire());
            let creative = p.owner == Some(Who::Player) && self.creative;
            let kind = self.carts[i].kind.id();
            let damage_type = horizon_client::health::damage_type(
                self.projectile_damage_kind(p),
                p.owner.is_some(),
            );
            let refused = self.vehicle_refuses_projectile(p, id, kind, damage_type);
            if !refused {
                self.arrow_hits_cart(
                    i, amount, p.velocity, burning, creative, p.owner, p.guest, p.id,
                );
            }
            self.finish_arrow_hit(
                arrow,
                if refused {
                    EntityHit::Refused
                } else {
                    EntityHit::Hurt
                },
            );
            return true;
        }
        if let Some(i) = self.boats.iter().position(|b| b.id == id) {
            // AbstractArrow.onHitEntity on a boat: VehicleEntity.hurtServer
            // takes the arrow's damage, and the arrow is spent.
            let mut arrow = p.clone();
            let victim_type = self.boats[i].entity_type();
            let amount = self.shot_damage(&mut arrow, Some(&victim_type), Who::Mob(id));
            let cause = crate::game::nonliving_hurt::projectile_by(p);
            let creative = self.causing_abilities(cause).0;
            let kind = self.boats[i].entity_type();
            let damage_type = horizon_client::health::damage_type(
                self.projectile_damage_kind(p),
                p.owner.is_some(),
            );
            let refused = self.vehicle_refuses_projectile(p, id, &kind, damage_type);
            if !refused {
                self.hurt_boat_by(i, amount, creative, cause);
            }
            self.finish_arrow_hit(
                arrow,
                if refused {
                    EntityHit::Refused
                } else {
                    EntityHit::Hurt
                },
            );
            return true;
        }
        false
    }

    pub(super) fn apply_projectile_landing(
        &mut self,
        p: &Projectile,
        hit: Hit,
        at: Vec3,
        dealt: &mut DealtStats,
    ) -> Result<()> {
        let atp = [at.x, at.y, at.z];
        // Projectile.onHit: the landing is heard, as the shooter's, even in
        // the turn of the player it hit.
        self.projectile_landed_by(p.id, p.owner, p.guest, atp);
        // Both fireballs keep the `fireball` damage kind. The scoped
        // projectile attack carries their actual class.
        let source_kind = self.projectile_damage_kind(p);
        let attacker_species = match p.owner {
            Some(Who::Mob(id)) => self.mobs.iter().find(|m| m.id == id).map(|m| m.species()),
            _ => None,
        };
        // `SulfurCube.hurtServer`: a direct hit by a burning `AbstractArrow`
        // (an arrow or a thrown trident on fire) lights an explosive cube
        // inside the hurt, without making the damage type fire. The flag
        // reads the projectile's own on-fire state and its arrow state.
        let direct_on_fire = matches!(
            p.kind,
            ProjectileKind::Arrow { .. } | ProjectileKind::Trident { .. }
        ) && (p.on_fire() || p.arrow.as_ref().is_some_and(|a| a.on_fire()));
        let source = Damage {
            kind: source_kind,
            attacker: p
                .owner
                .filter(|who| *who == Who::Player || attacker_species.is_some()),
            from: Some([p.previous.x, p.previous.y, p.previous.z]),
            attacker_species,
            direct: true,
            direct_on_fire,
        };
        let aim = self.attacker_aim(source.attacker);
        let damage = ImpactDamage { source, aim, dealt };
        match (&p.kind, hit) {
            (ProjectileKind::Trident { .. }, Hit::Entity { who, .. }) => {
                self.land_trident_on_entity(p, who, damage);
            }
            // AbstractArrow.onHitBlock plays its sound itself (ArrowEvent).
            (ProjectileKind::Trident { .. }, Hit::Block { .. }) => {}
            // AbstractArrow.onHitEntity on a ghast's fireball or a wind charge:
            // `hurtOrSimulate` fails (`AbstractHurtingProjectile.hurtServer` is
            // false; the projectile turned in `Projectile.onHit`, which already
            // ran), so the arrow takes `deflect(REVERSE, 0.2)` instead of vanishing.
            (
                ProjectileKind::Arrow { .. },
                Hit::Entity {
                    who: Who::Mob(id), ..
                },
            ) if pickable_projectile_hit(id).is_some() => {
                let mut arrow = p.clone();
                arrow.arrow_damage();
                self.finish_arrow_hit(arrow, EntityHit::Refused);
            }
            (ProjectileKind::Arrow { .. }, Hit::Entity { who, .. }) => {
                self.land_arrow_on_entity(p, who, damage)?;
            }
            // AbstractArrow.onHitBlock plays its sound itself (ArrowEvent).
            (ProjectileKind::Arrow { .. }, Hit::Block { .. }) => {}
            (ProjectileKind::Snowball, hit) => {
                // Snowball.getDamage: 3 to blazes, 0 otherwise.
                let blaze = matches!(hit, Hit::Entity { who: Who::Mob(id), .. }
                    if self.mobs.iter().any(|m| m.id == id && m.species() == Species::Blaze));
                let amount = if blaze { 3.0 } else { 0.0 };
                self.ball_hit_entity(
                    p,
                    hit,
                    "minecraft:snowball",
                    amount,
                    damage.source,
                    damage.aim,
                    damage.dealt,
                );
                self.thrown_break_event(p.id, atp);
                self.item_burst(atp, p);
            }
            // IceBall.getDamage: ceil(speed * 1.3).
            (ProjectileKind::IceBall, hit) => {
                let amount = p.ice_ball_damage();
                self.ball_hit_entity(
                    p,
                    hit,
                    "minecraft:ice_ball",
                    amount,
                    damage.source,
                    damage.aim,
                    damage.dealt,
                );
                self.thrown_break_event(p.id, atp);
                self.item_burst(atp, p);
                // ThrowableBallProjectile.onHit after onHitEntity: the break sound.
                let pitch = 0.4 / (self.world.random.next_float() * 0.4 + 0.8);
                self.audio
                    .play("minecraft:entity.ice_ball.break", Some(atp), 0.5, pitch);
            }
            // a mod's copy of Snowball: its damage to anything it hits.
            (ProjectileKind::Thrown(t), hit) => {
                self.ball_hit_entity(
                    p,
                    hit,
                    t.id,
                    t.damage,
                    damage.source,
                    damage.aim,
                    damage.dealt,
                );
                self.thrown_break_event(p.id, atp);
                self.item_burst(atp, p);
            }
            (ProjectileKind::Egg, hit) => self.land_egg(p, hit, damage, atp),
            (ProjectileKind::EnderPearl, hit) => self.land_ender_pearl(p, hit, damage),
            (ProjectileKind::SmallFireball, hit) => self.land_small_fireball(p, hit, damage)?,
            (ProjectileKind::LargeFireball { power }, hit) => {
                self.land_large_fireball(p, hit, damage, atp, *power as f32)?;
            }
            (ProjectileKind::Potion(..) | ProjectileKind::ExperienceBottle, hit) => {
                self.land_thrown_bottle(p, hit, at);
            }
            // LlamaSpit.onHitEntity hurts only when the owner is a LivingEntity.
            (ProjectileKind::LlamaSpit, Hit::Entity { .. }) if p.owner.is_none() => {}
            (ProjectileKind::LlamaSpit, Hit::Entity { who, .. }) => {
                self.land_llama_spit(p, who, damage)
            }
            // ShulkerBullet.onHitEntity: 4 damage, then levitation for 10 s.
            (ProjectileKind::ShulkerBullet { .. }, Hit::Entity { who, .. }) => {
                self.land_shulker_bullet(p, who, damage)?;
            }
            // DragonFireball.onHit (its own owner's hit never gets here): the
            // dragon's breath where it burst.
            (ProjectileKind::DragonFireball, _) => self.dragon_fireball_on_hit(at),
            (ProjectileKind::WitherSkull { .. }, hit) => {
                let who = match hit {
                    Hit::Entity { who, .. } => Some(who),
                    _ => None,
                };
                self.wither_skull_hit(p, who, atp)?;
            }
            (ProjectileKind::ShulkerBullet { .. }, Hit::Block { .. }) => {
                self.shulker_bullet_block_effect(atp)
            }
            _ => {}
        }
        Ok(())
    }

    fn land_llama_spit(&mut self, p: &Projectile, who: Who, damage: ImpactDamage<'_>) {
        let ImpactDamage { source, aim, dealt } = damage;
        match who {
            Who::Player => {
                self.attack_hits_player(
                    1.0,
                    [p.previous.x, p.previous.y, p.previous.z],
                    "minecraft:spit",
                );
            }
            Who::Mob(id) => {
                if let Some(m) = self.mobs.iter_mut().find(|m| m.id == id) {
                    let hurt = m.damage_projectile(
                        crate::game::entity::damage_level_of!(self, scoped),
                        1.0,
                        source,
                        aim,
                        [p.velocity.x, p.velocity.z],
                    );
                    self.settle_creaking_hurt(id);
                    *dealt += hurt.dealt;
                    if hurt.reported {
                        self.shot_post_attack(p, who, "minecraft:llama_spit", "minecraft:spit");
                    }
                }
            }
        }
    }

    fn land_shulker_bullet(
        &mut self,
        p: &Projectile,
        who: Who,
        damage: ImpactDamage<'_>,
    ) -> Result<()> {
        let ImpactDamage { source, aim, dealt } = damage;
        match who {
            Who::Player => {
                // Only a hit that hurt (`wasHurt`) brings the levitation.
                if self.attack_hits_player(
                    4.0,
                    [p.previous.x, p.previous.y, p.previous.z],
                    "minecraft:mob_projectile",
                ) {
                    self.give_player_effect("minecraft:levitation", 200, 0);
                }
            }
            Who::Mob(id) => {
                let hurt = if let Some(m) = self.mobs.iter_mut().find(|m| m.id == id) {
                    let hurt = m.damage_projectile(
                        crate::game::entity::damage_level_of!(self, scoped),
                        4.0,
                        source,
                        aim,
                        [p.velocity.x, p.velocity.z],
                    );
                    if hurt.reported {
                        // Shulker.hurtServer: a shulker hit by a bullet.
                        horizon_client::mobs::shulker::hit_by_bullet(m);
                    }
                    hurt
                } else {
                    HurtOutcome::default()
                };
                self.settle_creaking_hurt(id);
                *dealt += hurt.dealt;
                if hurt.reported {
                    // The hurt's teleport (`teleportSomewhere`,
                    // `hitByShulkerBullet`) comes before the levitation.
                    self.settle_hurt_teleports()?;
                    self.shot_post_attack(
                        p,
                        who,
                        "minecraft:shulker_bullet",
                        "minecraft:mob_projectile",
                    );
                    if let Some(m) = self.mobs.iter_mut().find(|m| m.id == id) {
                        m.add_effect("minecraft:levitation", 200, 0);
                    }
                }
            }
        }
        Ok(())
    }

    // ShulkerBullet.onHitBlock: `ServerLevel.sendParticles(EXPLOSION, x, y, z,
    // 2, 0.2, 0.2, 0.2, 0)` reaches the players, then the hit sound.
    fn shulker_bullet_block_effect(&mut self, atp: [f64; 3]) {
        let options = horizon_client::particles::ParticleOptions::simple(
            horizon_client::particles::ParticleType::Explosion,
        );
        self.particles
            .send_particles(&options, atp, [0.2; 3], 0.0, 2);
        self.lan_send_particles(crate::game::lan_particles::QueuedParticle {
            dimension: self.dim.id(),
            options: options.into(),
            state: None,
            at: atp,
            spread: [0.2; 3],
            speed: [0.0; 3],
            count: 2,
            randomization: 0,
            force: false,
        });
        self.audio
            .play("minecraft:entity.shulker_bullet.hit", Some(atp), 1.0, 1.0);
    }
}
