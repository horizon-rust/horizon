//! Fireball direct hits, ignition and explosion ownership.
use super::super::{
    BlockPos, DamageKind, Game, Hit, HurtOutcome, Projectile, Result, Who, damage_type,
};
use super::ImpactDamage;

impl Game<'_> {
    pub(super) fn land_small_fireball(
        &mut self,
        p: &Projectile,
        hit: Hit,
        damage: ImpactDamage<'_>,
    ) -> Result<()> {
        let ImpactDamage { source, aim, dealt } = damage;
        match hit {
            Hit::Entity { who, .. } => match who {
                Who::Player => {
                    // SmallFireball.onHitEntity: remember the fire, ignite,
                    // and restore it when the hurt is refused (a raised shield).
                    let remaining = self.player.as_ref().map(|p| p.fire_ticks);
                    if let Some(p) = self.player.as_mut() {
                        p.ignite_for_ticks(100)?;
                    }
                    let hurt = self.attack_hits_player(
                        5.0,
                        [p.previous.x, p.previous.y, p.previous.z],
                        // `DamageSources.fireball`: unattributed without an owner.
                        damage_type(DamageKind::Fireball, p.owner.is_some()),
                    );
                    if !hurt
                        && let Some(remaining) = remaining
                        && let Some(pl) = self.player.as_mut()
                    {
                        pl.set_remaining_fire_ticks(remaining);
                    }
                }
                Who::Mob(id) => {
                    let hurt = if let Some(m) = self.mobs.iter_mut().find(|m| m.id == id) {
                        let remaining = m.fire_ticks;
                        if !m.kind.flags.fire_immune {
                            m.ignite_for_ticks(100);
                        }
                        let hurt = m.damage_projectile(
                            crate::game::entity::damage_level_of!(self, scoped),
                            5.0,
                            source,
                            aim,
                            [p.velocity.x, p.velocity.z],
                        );
                        if !hurt.reported {
                            m.fire_ticks = remaining;
                        }
                        hurt
                    } else {
                        HurtOutcome::default()
                    };
                    self.settle_creaking_hurt(id);
                    *dealt += hurt.dealt;
                    if hurt.reported {
                        self.player_hurt_mob(p, id);
                        self.shot_post_attack(
                            p,
                            who,
                            "minecraft:small_fireball",
                            damage_type(DamageKind::Fireball, p.owner.is_some()),
                        );
                    } else if !self.mobs.iter().any(|m| m.id == id) {
                        // SmallFireball.onHitEntity: 5 damage to a boat or minecart.
                        self.hurt_vehicle(p, id, 5.0);
                    }
                }
            },
            Hit::Block { pos, face, .. } => {
                // SmallFireball.onHitBlock: a mob's only with mobGriefing
                // (NeoForge: `canEntityGrief` for the owner);
                // BaseFireBlock.getState placed with updates (the fire
                // ticks, ages and goes out where it can't stay).
                let fire = [pos[0] + face[0], pos[1] + face[1], pos[2] + face[2]];
                let may = match p.owner {
                    Some(Who::Mob(owner)) => self.can_entity_grief(Some(owner)),
                    _ => true,
                };
                if may
                    && self
                        .res
                        .facts()
                        .is_air(self.world.block(fire[0], fire[1], fire[2]))
                {
                    let at = BlockPos::new(fire[0], fire[1], fire[2]);
                    let state =
                        self.with_level(|b, level, ticks| b.fire_state_for(level, ticks, at));
                    self.level_set(fire, state)?;
                }
            }
            Hit::None => {}
        }
        Ok(())
    }

    pub(super) fn land_large_fireball(
        &mut self,
        p: &Projectile,
        hit: Hit,
        damage: ImpactDamage<'_>,
        atp: [f64; 3],
        power: f32,
    ) -> Result<()> {
        let ImpactDamage { source, aim, dealt } = damage;
        // Fireball explosions are caused by the shooter. A direct hit
        // on the player takes `projectile_owner`, so read the owner
        // from the fireball.
        let owner = match p.owner {
            Some(Who::Mob(id)) => Some(id),
            _ => None,
        };
        if let Hit::Entity { who, .. } = hit {
            match who {
                Who::Player => {
                    self.attack_hits_player(
                        6.0,
                        [p.previous.x, p.previous.y, p.previous.z],
                        // `DamageSources.fireball`: unattributed without an owner.
                        damage_type(DamageKind::Fireball, p.owner.is_some()),
                    );
                }
                Who::Mob(id) => {
                    let hurt = if let Some(m) = self.mobs.iter_mut().find(|m| m.id == id) {
                        m.damage_projectile(
                            crate::game::entity::damage_level_of!(self, scoped),
                            6.0,
                            source,
                            aim,
                            [p.velocity.x, p.velocity.z],
                        )
                    } else {
                        HurtOutcome::default()
                    };
                    self.settle_creaking_hurt(id);
                    *dealt += hurt.dealt;
                    if hurt.reported {
                        self.player_hurt_mob(p, id);
                    }
                    self.shot_post_attack(
                        p,
                        who,
                        "minecraft:fireball",
                        damage_type(DamageKind::Fireball, p.owner.is_some()),
                    );
                }
            }
        }
        self.combat.explosion_owner = owner;
        self.combat.explosion_in_water = p.touching_water;
        // The blast's source names the owner, so a dragon it kills
        // remembers the player who shot it.
        self.set_blast_by_player(p.owner == Some(Who::Player));
        // LargeFireball.onHit: the fire follows
        // `EventHooks.canEntityGrief(level, getOwner())`, so a mod's
        // answer for whoever owns the fireball decides: the ghast that
        // shot it, or the player who sent it back.
        let fire = self.large_fireball_fire(p.owner, p.guest);
        self.combat.explosion_direct = Some(p.id);
        // The ghast that shot it, or the player who sent it back,
        // hears from the blast's vibration (`VibrationInfo`).
        let event = self.projectile_blast_event(p.id, p.owner, p.guest);
        let result = self.explode_mob(
            atp,
            power,
            fire,
            crate::game::explosion::ExplosionSource::default()
                .with_silence(self.entity_silent(p.id))
                .with_entity(p.id, "minecraft:fireball")
                .with_event(event),
        );
        self.combat.explosion_direct = None;
        self.set_blast_by_player(false);
        self.combat.explosion_owner = None;
        self.combat.explosion_in_water = false;
        result
    }
}
