//! Thrown item contact, followed by the effect at the landing point.
use super::super::{
    Direction, Game, Hit, ItemStack, Projectile, ProjectileKind, RandomSource, SpawnSite, Vec3, Who,
};
use super::ImpactDamage;

impl Game<'_> {
    pub(super) fn land_egg(
        &mut self,
        p: &Projectile,
        hit: Hit,
        contact: ImpactDamage<'_>,
        atp: [f64; 3],
    ) {
        if let Hit::Entity {
            who: Who::Player, ..
        } = hit
        {
            self.mob_hits_player(
                0.0,
                [p.previous.x, p.previous.y, p.previous.z],
                "minecraft:thrown",
            );
        } else if let Hit::Entity {
            who: Who::Mob(id), ..
        } = hit
        {
            self.thrown_zero_damage(p, id, "minecraft:egg", contact);
        }
        // ThrownEgg.onHit: 1/8 chance of a chick, 1/32 of four, both
        // rolls on the egg's own random (`this.random`), not the level's.
        let mut egg_random = p.random.0.clone();
        if egg_random.next_int_bound(8).unwrap_or(1) == 0 {
            let n = if egg_random.next_int_bound(32).unwrap_or(1) == 0 {
                4
            } else {
                1
            };
            for _ in 0..n {
                // EntityType.create(TRIGGERED): never persistent.
                // ThrownEgg.onHit snaps the chick to the egg's own
                // yaw (`snapTo(pos, getYRot(), 0)`), so it faces the
                // way the egg flew, with no level-random yaw draw.
                let Some(mut c) = self.create_mob_reason(
                    "minecraft:chicken",
                    atp,
                    false,
                    SpawnSite::Raw,
                    Some(p.yaw),
                ) else {
                    continue;
                };
                (c.extra.age, c.extra.variant) = (-24000, p.egg_variant.unwrap_or(0));
                // fudgePositionAfterSizeChange(ZERO_SIZED_DIMENSIONS): the
                // chick's centre moves to free space within a chick-sized
                // box around the hit; with none, this chick and the rest
                // are not added.
                let world = self.mob_world_base(&[]);
                let fits = c.fudge_position_after_size_change(&world, 0.0, 0.0);
                if !fits {
                    self.discard_unjoined_mob::<()>(c.id);
                    break;
                }
                self.insert_spawned_mob(c);
            }
        }
        self.thrown_break_event(p.id, atp);
        self.item_burst(atp, p);
    }

    /// Both eggs and pearls deal zero damage on contact, even to vehicles.
    fn thrown_zero_damage(
        &mut self,
        p: &Projectile,
        id: u32,
        kind: &'static str,
        damage: ImpactDamage<'_>,
    ) {
        let ImpactDamage { source, aim, dealt } = damage;
        if let Some(m) = self.mobs.iter_mut().find(|m| m.id == id) {
            let hurt = m.damage_projectile(
                crate::game::entity::damage_level_of!(self, scoped),
                0.0,
                source,
                aim,
                [p.velocity.x, p.velocity.z],
            );
            self.settle_creaking_hurt(id);
            *dealt += hurt.dealt;
            if hurt.reported {
                self.thrown_hurt_mob(p, id, kind, 0.0, hurt.tail_ran);
            }
        } else {
            self.hurt_vehicle(p, id, 0.0);
        }
    }

    pub(super) fn land_ender_pearl(&mut self, p: &Projectile, hit: Hit, contact: ImpactDamage<'_>) {
        // ThrownEnderpearl.onHit: 32 PORTAL particles at the impact,
        // drawn from the pearl's own random before the teleport. The
        // server's addParticle sends nothing: each client draws its own
        // burst where the pearl lands there (`remote_projectile_tick`).
        let mut random = p.random.0.clone();
        let portal = horizon_client::particles::ParticleOptions::simple(
            horizon_client::particles::ParticleType::Portal,
        );
        let sparks = crate::game::remote_projectiles::ender_pearl_sparks(p.position, &mut random);
        for (at, v) in sparks {
            self.particles.add(&portal, at, v);
        }
        if let Hit::Entity {
            who: Who::Player, ..
        } = hit
        {
            self.pearl_player_contact(p, false);
        } else if let Hit::Entity {
            who: Who::Mob(id), ..
        } = hit
            && let Some(conn) = self
                .lan
                .as_ref()
                .and_then(|host| host.hub.guests.find_entity(id as i32, |_| true))
                .map(|g| g.conn)
        {
            if self.actor.connection == Some(conn) {
                self.pearl_player_contact(p, false);
            } else {
                let attack = self.current_attack();
                let team = self.player_team().cloned();
                self.guest_hit_by(conn, |g| {
                    let refused = p.owner == Some(Who::Player)
                        && !g.player_may_harm(g.player_team(), team.as_ref());
                    g.with_attack(attack, |g| g.pearl_player_contact(p, refused))
                });
            }
        } else if let Hit::Entity {
            who: Who::Mob(id), ..
        } = hit
        {
            self.thrown_zero_damage(p, id, "minecraft:ender_pearl", contact);
        }
        // To where the pearl started its last tick (oldPosition).
        let mut to = p.previous;
        let mut damage = 5.0;
        let mut cancel = false;
        // EntityTeleportEvent.EnderPearl: a server player's pearl.
        if p.owner == Some(Who::Player)
            && let Some(from) = self.player.as_ref().map(|pl| pl.position)
            && let Some(owner) = self.native_acting_player().map(|player| player.entity())
        {
            let dimension = self.dim;
            let target;
            (target, damage, cancel) =
                self.native_pearl_teleport(owner, p.id, from, to, damage, hit);
            cancel |= self.dim != dimension
                || self.player.as_ref().is_none_or(|pl| pl.position != from)
                || self.native_acting_player().map(|player| player.entity()) != Some(owner);
            // A target that is not a number keeps the pearl's.
            if target.iter().all(|v| v.is_finite()) {
                to = Vec3::new(target[0], target[1], target[2]);
            }
        }
        // ThrownEnderpearl.isAllowedToTeleportOwner: an owner who is
        // dead or asleep cannot take the pearl, so it is discarded
        // where it lands (no teleport and no 5 damage).
        let taken = self.player.as_ref().is_some_and(|pl| {
            horizon_client::projectiles::owner_can_take_pearl(
                !pl.health.dead_or_dying(),
                self.sleeping.is_some(),
            )
        });
        if p.owner == Some(Who::Player) && taken && !cancel {
            // ThrownEnderpearl: 5% endermite where the player was
            // (when monsters spawn), teleport, 5 damage. The roll is
            // the pearl's own random after the particle burst above
            // (`this.random.nextFloat()`), not the level's.
            if random.next_float() < 0.05
                && self
                    .ui
                    .rules
                    .bool_at(horizon_client::gamerules::vanilla::SPAWN_MONSTERS)
                && self.ui.difficulty != 0
                && let Some(pl) = self.player.as_ref()
            {
                let from = pl.position;
                // ThrownEnderpearl snaps the mite to its owner:
                // `snapTo(owner pos, owner yRot, owner xRot)`.
                if let Some(mut mite) = self.create_mob_reason(
                    "minecraft:endermite",
                    [from.x, from.y, from.z],
                    false,
                    SpawnSite::Raw,
                    Some(self.yaw),
                ) {
                    mite.head_pitch = self.pitch.clamp(-90.0, 90.0);
                    mite.previous_head_pitch = mite.head_pitch;
                    self.insert_spawned_mob(mite);
                }
            }
            // ThrownEnderpearl: a pearl still on its own portal
            // cooldown leaves it on its owner
            // (`owner.setPortalCooldown()`, the player's delay).
            let pearl_on_cooldown = self.pearl_portal_cooldown(p.id) > 0;
            if pearl_on_cooldown {
                // A pearl lands in the level tick, outside any guest
                // turn, where `portals.player` is only the transit
                // copy guest turns swap in and out: write the
                // owner's stored slot (the one the server travel
                // pass reads) and the transit copy too, so the
                // cooldown is there whichever side reads it next.
                // The paired turn swaps restore the transit copy,
                // so no other guest keeps it. Without a hosted
                // owner (a dedicated or local game) the transit
                // copy is the player's own.
                let own_id = self.own_entity_id();
                if let Some(host) = self.lan.as_mut()
                    && let Some(conn) = host
                        .hub
                        .guests
                        .iter()
                        .find(|g| {
                            (own_id != 0 && g.entity_id == own_id)
                                || host.hub.singleplayer_owner.is_some_and(|o| o == g.uuid)
                        })
                        .map(|g| g.conn)
                {
                    host.play.entry(conn).or_default().portal.cooldown = 10;
                }
                self.portals.player.cooldown = 10;
            }
            self.pearl_takes_owner(to, damage);
        }
        if let Some(Who::Mob(id)) = p.owner {
            self.mob_pearl_teleport(p, id, hit);
        }
    }

    // AbstractThrownPotion.onHit, then onHitAsPotion from the stack it
    // flies as: the splash happens where the hit was, a lingering
    // potion's cloud sits at the mob it hit (ThrownLingeringPotion),
    // and the potion that lands names the hurt it deals.
    pub(super) fn land_thrown_bottle(&mut self, p: &Projectile, hit: Hit, at: Vec3) {
        // A bottle flies as the bottle item (`getDefaultItem`).
        let bottle;
        let stack = match &p.kind {
            ProjectileKind::Potion(stack, _) => stack,
            _ => {
                bottle = Box::new(ItemStack::new("minecraft:experience_bottle", 1));
                &bottle
            }
        };
        let block = match hit {
            Hit::Block { pos, face, .. } => Some((
                pos,
                Direction::approximate_nearest(Vec3::new(
                    f64::from(face[0]),
                    f64::from(face[1]),
                    f64::from(face[2]),
                )),
            )),
            _ => None,
        };
        let mob = match hit {
            Hit::Entity {
                who: Who::Player, ..
            } => self.player.as_ref().map(|pv| pv.position),
            Hit::Entity {
                who: Who::Mob(id), ..
            } => self.mobs.iter().find(|m| m.id == id).map(|m| m.position),
            _ => None,
        };
        let owner = self.potion_owner(p.owner, p.guest);
        let item = stack.item.to_string();
        self.splash(
            stack,
            at,
            mob,
            block,
            p.age,
            &owner,
            self.entity_silent(p.id),
            p.velocity,
        );
        if stack.item.as_ref() != "minecraft:experience_bottle" {
            self.native_potion_splash(&item, [at.x, at.y, at.z]);
        }
    }
}
