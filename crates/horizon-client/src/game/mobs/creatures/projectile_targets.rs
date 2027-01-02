//! What a projectile can strike: the mobs, the player, the dragon's parts and
//! End crystals, and the entities that are pickable (boats, minecarts, primed
//! TNT, falling blocks, armor stands and what hangs on or lies on a block: item
//! frames, paintings, cushions, leash knots), with the hits on the last two groups.
use super::super::Game;
use super::super::commands::Target;
use horizon_client::arrows::EntityHit;
use horizon_client::mobs::Who;
use horizon_client::projectiles::{Projectile, ProjectileKind};
use horizon_core::geometry::{Aabb, Vec3};

impl Game<'_> {
    /// The item frames, paintings, cushions and leash knots
    /// (`BlockAttachedEntity.isPickable`) and the falling blocks
    /// (`FallingBlockEntity.isPickable`), with their boxes.
    pub(in crate::game) fn attached_and_falling_boxes(&self) -> Vec<(u32, Aabb)> {
        let extents = |(lo, hi): ([f64; 3], [f64; 3])| {
            Aabb::new(
                Vec3::new(lo[0], lo[1], lo[2]),
                Vec3::new(hi[0], hi[1], hi[2]),
            )
        };
        let frames = self.item_frames.iter().map(|f| (f.id, f.bounds()));
        let paintings = self.paintings.iter().map(|p| (p.id, p.bounds()));
        let cushions = self.cushions.iter().map(|c| (c.id, c.bounds()));
        frames
            .chain(paintings)
            .chain(cushions)
            .map(|(id, bounds)| (id, extents(bounds)))
            .chain(self.knot_boxes())
            .chain(self.falling.iter().map(|f| (f.id, f.bounds())))
            .collect()
    }
    /// The boats, minecarts, primed TNT, armor stands, falling blocks and
    /// block-attached entities a projectile can strike
    /// (`VehicleEntity.isPickable`, `PrimedTnt.isPickable`,
    /// `ArmorStand.isPickable`: not a marker, `attached_and_falling_boxes`).
    /// A stand without gravity has `noPhysics` (`ArmorStand.hasPhysics`), which
    /// only hurting projectiles skip (`drop_no_physics_stands`).
    pub(in crate::game) fn pickable_object_targets(&self) -> Vec<(Who, Aabb)> {
        let mut targets: Vec<(Who, Aabb)> = self
            .boats
            .iter()
            .map(|b| (Who::Mob(b.id), b.bounds()))
            .collect();
        targets.extend(self.carts.iter().map(|c| (Who::Mob(c.id), c.bounds())));
        targets.extend(self.tnts.iter().map(|t| (Who::Mob(t.id), t.bounds())));
        let attached = self.attached_and_falling_boxes();
        targets.extend(attached.into_iter().map(|(id, b)| (Who::Mob(id), b)));
        targets.extend(
            self.armor_stands
                .iter()
                .filter(|a| !a.marker)
                .map(|a| (Who::Mob(a.id), a.bounds())),
        );
        targets
    }
    /// `AbstractHurtingProjectile.canHitEntity`: `!entity.noPhysics`; a
    /// shulker bullet has the same override (`ShulkerBullet.canHitEntity`:
    /// `super.canHitEntity(entity) && !entity.noPhysics`). A fireball, a
    /// wither skull, a dragon fireball, a wind charge and a shulker bullet
    /// fly through an armor stand whose effective `noPhysics` holds
    /// (`no_physics.unwrap_or(marker || no_gravity)`, as `ArmorStand`
    /// recomputes it); an arrow, a trident or a thrown item still hits it.
    /// Takes those stands out of `targets` for such a kind.
    pub(in crate::game) fn drop_no_physics_stands(
        &self,
        kind: &ProjectileKind,
        targets: &mut Vec<(Who, Aabb)>,
    ) {
        if !matches!(
            kind,
            ProjectileKind::SmallFireball
                | ProjectileKind::LargeFireball { .. }
                | ProjectileKind::DragonFireball
                | ProjectileKind::WitherSkull { .. }
                | ProjectileKind::WindCharge
                | ProjectileKind::BreezeWindCharge
                | ProjectileKind::ShulkerBullet { .. }
        ) {
            return;
        }
        targets.retain(|(who, _)| {
            !matches!(who, Who::Mob(id)
            if self.armor_stands.iter().any(|a| {
                a.id == *id && a.no_physics.unwrap_or(a.marker || a.no_gravity)
            }))
        });
    }
    /// A projectile's hit on armor stand `id`: `ArmorStand.hurtServer` for the
    /// projectile's damage type (`AbstractArrow`, `ThrownTrident`, `SmallFireball`,
    /// `LargeFireball`, `WitherSkull` and `WindCharge` `onHitEntity`). An arrow or
    /// a trident is then done: spent, or turned back when the stand refused it
    /// (true). Any other projectile goes on to its own hit (false): a burst, a
    /// break, an explosion. Not a stand: false, and nothing happens.
    pub(in crate::game) fn projectile_hits_stand(&mut self, p: &Projectile, id: u32) -> bool {
        if !self.armor_stands.iter().any(|a| a.id == id) {
            return false;
        }
        let damage_type = direct_damage_type(p);
        let causing = match p.owner {
            Some(Who::Player) => Some(Target::Player),
            Some(Who::Mob(owner)) => Some(Target::Mob(owner)),
            None => None,
        };
        if p.arrow.is_none() {
            self.damage_stand_by(id, damage_type, causing, Some(p.entity_type()));
            return false;
        }
        // AbstractArrow.onHitEntity rolls the arrow's damage (its crit) first.
        let mut arrow = p.clone();
        self.shot_damage(&mut arrow, Some("minecraft:armor_stand"), Who::Mob(id));
        let shot = Some(p.entity_type());
        let outcome = if self.damage_stand_by(id, damage_type, causing, shot) {
            EntityHit::Hurt
        } else {
            EntityHit::Refused
        };
        self.finish_arrow_hit(arrow, outcome);
        true
    }
    /// A projectile's hit on the item frame, painting, cushion or leash knot `id`:
    /// `BlockAttachedEntity.hurtServer`, which any damage reaches, 0 included. An
    /// arrow is then spent, or turned back when it was refused (true). Any other
    /// projectile goes on to its own hit (false): a break, a burst, an explosion.
    /// Not such an entity: false.
    pub(in crate::game) fn projectile_hits_attached(&mut self, p: &Projectile, id: u32) -> bool {
        if !hurts_what_it_hits(p) {
            return false;
        }
        let source = super::super::nonliving_hurt::projectile_by(p);
        let Some(hurt) = self.hurt_attached(id, source, direct_damage_type(p)) else {
            return false;
        };
        if p.arrow.is_none() {
            return false;
        }
        let outcome = if hurt {
            EntityHit::Hurt
        } else {
            EntityHit::Refused
        };
        self.finish_arrow_hit(p.clone(), outcome);
        true
    }
    /// Whether `id` is an item frame, painting, cushion or leash knot.
    pub(in crate::game) fn is_attached(&self, id: u32) -> bool {
        self.item_frames.iter().any(|f| f.id == id)
            || self.paintings.iter().any(|p| p.id == id)
            || self.cushions.iter().any(|c| c.id == id)
            || self.knot_boxes().any(|(knot, _)| knot == id)
    }
    /// `hurtServer` of the item frame, painting, cushion or leash knot `id` for a
    /// projectile's hit: whether it took the hit, or `None` when `id` is none of them.
    pub(in crate::game) fn hurt_attached(
        &mut self,
        id: u32,
        source: Option<Target>,
        damage_type: &str,
    ) -> Option<bool> {
        if self.item_frames.iter().any(|f| f.id == id) {
            let (creative, _) = self.causing_abilities(source);
            return Some(self.projectile_hurts_frame_from(id, source, creative, damage_type));
        }
        if self.paintings.iter().any(|p| p.id == id) {
            return Some(self.command_damage_painting(id, damage_type, source));
        }
        if self.cushions.iter().any(|c| c.id == id) {
            return Some(self.command_damage_cushion(id, damage_type, source));
        }
        if self.knot_boxes().any(|(knot, _)| knot == id) {
            return Some(self.hurt_knot(id, damage_type, source));
        }
        None
    }
    /// What a projectile can hit: the mobs, the player, the dragon's parts and
    /// the End crystals (under reserved ids, game/dragon.rs), and the vehicles
    /// and item frames.
    pub(in crate::game) fn projectile_targets(&self) -> Vec<(Who, Aabb)> {
        let mut targets: Vec<(Who, Aabb)> = self
            .mobs
            .iter()
            .filter(|m| m.alive())
            .map(|m| (Who::Mob(m.id), m.bounds()))
            .collect();
        if let Some(p) = self.player_view()
            && p.alive
            && !p.hidden
        {
            targets.push((Who::Player, p.bounds));
        }
        targets.extend(
            self.special_targets()
                .into_iter()
                .map(|(id, b)| (Who::Mob(id), b)),
        );
        // These are pickable for every projectile, so every kind shares this
        // one list.
        targets.extend(self.pickable_object_targets());
        targets
    }

    /// Write stamps of every source `projectile_targets` and guest projectile
    /// target caches read, so a per-entity tick hook rebuilds them only when it
    /// actually mutated a target source.
    pub(in crate::game) fn projectile_target_stamp(&self) -> ProjectileTargetStamp {
        ProjectileTargetStamp {
            mobs: self.mobs.stamp(),
            boats: self.boats.stamp(),
            carts: self.carts.stamp(),
            tnts: self.tnts.stamp(),
            item_frames: self.item_frames.stamp(),
            paintings: self.paintings.stamp(),
            cushions: self.cushions.stamp(),
            knots: self.knot_boxes().collect(),
            falling: self.falling.stamp(),
            armor_stands: self.armor_stands.stamp(),
            player: self
                .player_view()
                .filter(|p| p.alive && !p.hidden)
                .map(|p| p.bounds),
            special: self.special_targets(),
            guests: self.lan.as_ref().map_or_else(Vec::new, |h| {
                h.hub
                    .guests
                    .iter()
                    .filter(|g| h.hub.here(g))
                    .map(|g| {
                        (
                            g.conn,
                            g.entity_id as u32,
                            g.position,
                            g.dead,
                            g.spectator() || !g.loaded || h.hub.hidden.contains_key(&g.uuid),
                        )
                    })
                    .collect()
            }),
        }
    }
}

/// The damage type of a projectile's direct hit (`onHitEntity`).
pub(in crate::game) fn direct_damage_type(p: &Projectile) -> &'static str {
    match p.kind {
        ProjectileKind::Arrow { .. } => "minecraft:arrow",
        ProjectileKind::Trident { .. } => "minecraft:trident",
        // `DamageSources.fireball`: `unattributed_fireball` without an owner.
        ProjectileKind::SmallFireball | ProjectileKind::LargeFireball { .. } => {
            if p.owner.is_some() {
                "minecraft:fireball"
            } else {
                "minecraft:unattributed_fireball"
            }
        }
        // `WitherSkull.onHitEntity`: `magic` without an owner.
        ProjectileKind::WitherSkull { .. } if p.owner.is_none() => "minecraft:magic",
        ProjectileKind::WitherSkull { .. } => "minecraft:wither_skull",
        ProjectileKind::WindCharge | ProjectileKind::BreezeWindCharge => "minecraft:wind_charge",
        ProjectileKind::LlamaSpit => "minecraft:spit",
        ProjectileKind::ShulkerBullet { .. } => "minecraft:mob_projectile",
        // `ThrowableItemProjectile`s hurt with `thrown`.
        _ => "minecraft:thrown",
    }
}

/// Whether the projectile's `onHitEntity` calls `hurtServer` on what it struck. A
/// potion, a bottle and a dragon fireball only burst, and `LlamaSpit` needs its owner.
/// A large fireball and a wither skull hurt it in `direct_hit_breaks`, before they explode.
fn hurts_what_it_hits(p: &Projectile) -> bool {
    match p.kind {
        ProjectileKind::Potion(..)
        | ProjectileKind::ExperienceBottle
        | ProjectileKind::DragonFireball
        | ProjectileKind::LargeFireball { .. }
        | ProjectileKind::WitherSkull { .. } => false,
        ProjectileKind::LlamaSpit => p.owner.is_some(),
        _ => true,
    }
}

/// Snapshot of projectile target sources' write stamps and live bounds.
#[derive(PartialEq)]
pub(in crate::game) struct ProjectileTargetStamp {
    mobs: horizon_client::join_seq::ListStamp,
    boats: horizon_client::join_seq::ListStamp,
    carts: horizon_client::join_seq::ListStamp,
    tnts: horizon_client::join_seq::ListStamp,
    item_frames: horizon_client::join_seq::ListStamp,
    paintings: horizon_client::join_seq::ListStamp,
    cushions: horizon_client::join_seq::ListStamp,
    knots: Vec<(u32, Aabb)>,
    falling: horizon_client::join_seq::ListStamp,
    armor_stands: horizon_client::join_seq::ListStamp,
    player: Option<Aabb>,
    special: Vec<(u32, Aabb)>,
    guests: Vec<(u32, u32, [f64; 3], bool, bool)>,
}

/// Cached projectile hit targets and per-pass entity metadata for `tick_projectiles_now`.
pub(super) struct ProjectileTargetCache {
    pub(super) targets: Vec<(Who, Aabb)>,
    pub(super) cells: horizon_client::projectile_reach::TargetCells,
    pub(super) free_stands: bool,
    pub(super) breezes: Vec<u32>,
    pub(super) has_guests: bool,
    pub(super) guests_due: bool,
    pub(super) targets_guests: Vec<(Who, Aabb)>,
    pub(super) cells_guests: horizon_client::projectile_reach::TargetCells,
    pub(super) guest_entities: Vec<(u32, u32)>,
    pub(super) host_dead: bool,
    pub(super) dead_guests: Vec<u32>,
    /// Their UUIDs, for a pearl linked to a connection its thrower has left since.
    pub(super) dead_guest_uuids: Vec<[i32; 4]>,
}

impl Game<'_> {
    /// Builds the projectile hit target cache for one tick (or rebuilds it after
    /// a per-entity hook mutated a target source).
    pub(super) fn projectile_target_cache(&self) -> ProjectileTargetCache {
        let targets = self.projectile_targets();
        let free_stands = self
            .armor_stands
            .iter()
            .any(|a| a.no_physics.unwrap_or(a.marker || a.no_gravity));
        let breezes: Vec<u32> = self
            .mobs
            .iter()
            .filter(|m| m.alive() && m.species() == horizon_client::mobs::Species::Breeze)
            .map(|m| m.id)
            .collect();
        let has_guests = self.lan_has_projectile_targets();
        let lazy = has_guests && self.lan_projectile_guests_lazy();
        let (targets_guests, cells_guests) = if has_guests && !lazy {
            self.lan_projectile_guest_cells(&targets)
        } else {
            Default::default()
        };
        let cells = horizon_client::projectile_reach::TargetCells::new(&targets);
        let guest_entities = self.lan_guest_entities();
        let host_dead = self.player_view().is_some_and(|p| !p.alive);
        let (dead_guests, dead_guest_uuids) =
            self.lan.as_ref().map_or_else(Default::default, |h| {
                let dead = h.hub.guests.iter().filter(|g| g.dead);
                dead.map(|g| (g.conn, horizon_client::lan::playerdata::uuid_ints(g.uuid)))
                    .unzip()
            });
        ProjectileTargetCache {
            targets,
            cells,
            free_stands,
            breezes,
            has_guests,
            guests_due: lazy,
            targets_guests,
            cells_guests,
            guest_entities,
            host_dead,
            dead_guests,
            dead_guest_uuids,
        }
    }

    /// Runs batch `entity_tick_pre` for non-`entity_tick_each` projectiles before
    /// `self.creatures.projectiles.lift()`, returning the round and whether any
    /// eligible projectile needs per-entity Pre/Post delivery.
    pub(super) fn native_projectile_pre_batch(
        &mut self,
        ticking: &impl Fn(i32, i32) -> bool,
        lo: horizon_client::join_seq::JoinSeq,
        hi: horizon_client::join_seq::JoinSeq,
    ) -> (super::super::native_ticks::TickRound, bool) {
        let mut round = self.native_tick_round();
        if round.is_listening() {
            let mut i = 0;
            while let Some(p) = self.creatures.projectiles.get(i) {
                let (id, join, at, kind) = (p.id, p.join, p.position, p.entity_type());
                if join >= lo
                    && join < hi
                    && !self.entity_joined_this_pass(id)
                    && ticking(at.x.floor() as i32, at.z.floor() as i32)
                    && !round.each(kind)
                {
                    self.creatures.projectiles.update(i, |p| p.previous = at);
                    let before_stamp = self.creatures.projectiles.stamp();
                    self.native_tick_pre_batch(
                        &mut round,
                        id,
                        super::super::native_ticks::TickKind::Fixed(kind),
                    );
                    if self.creatures.projectiles.stamp() != before_stamp {
                        i = self
                            .creatures
                            .projectiles
                            .iter()
                            .position(|p| !self.entity_joined_this_pass(p.id) && p.join > join)
                            .unwrap_or(self.creatures.projectiles.len());
                        continue;
                    }
                }
                i += 1;
            }
        }
        let has_each = round.has_each()
            && self.creatures.projectiles.iter().any(|p| {
                p.join >= lo
                    && p.join < hi
                    && !self.entity_joined_this_pass(p.id)
                    && round.each(p.entity_type())
            });
        (round, has_each)
    }

    /// Hands the lifted projectile list back to `self.creatures.projectiles` for a
    /// per-entity hook, lifts it again afterwards, and remaps loop state or rebuilds
    /// target caches only when the hook mutated them. Returns whether the projectile
    /// list changed membership or order.
    pub(super) fn projectile_yield_each(
        &mut self,
        projectiles: &mut horizon_client::join_seq::JoinList<Projectile, false>,
        proj_ids: &mut Vec<u32>,
        keep_flags: &mut Vec<bool>,
        impacts: &mut Vec<super::super::native_projectiles::Impact>,
        cache: &mut ProjectileTargetCache,
        fire: impl FnOnce(&mut Self),
    ) -> bool {
        let pass = projectiles.take_owned_pass();
        self.creatures
            .projectiles
            .restore(pass, horizon_client::join_seq::RestoreOrder::SpawnsFirst);
        let proj_stamp = self.creatures.projectiles.stamp();
        let target_stamp = self.projectile_target_stamp();
        fire(self);
        let proj_changed = self.creatures.projectiles.stamp() != proj_stamp;
        let targets_changed = self.projectile_target_stamp() != target_stamp;
        *projectiles = self.creatures.projectiles.lift();
        let reordered = proj_changed
            && !proj_ids
                .iter()
                .copied()
                .eq(projectiles.iter().map(|p| p.id));
        if reordered {
            let indices: std::collections::HashMap<_, _> = projectiles
                .iter()
                .enumerate()
                .map(|(i, p)| (p.id, i))
                .collect();
            let mut new_keep = vec![true; projectiles.len()];
            for (id, &keep) in proj_ids.iter().zip(keep_flags.iter()) {
                if let Some(&i) = indices.get(id) {
                    new_keep[i] = keep;
                }
            }
            impacts.retain_mut(|imp| {
                let Some(&i) = indices.get(&proj_ids[imp.index]) else {
                    return false;
                };
                imp.index = i;
                true
            });
            *keep_flags = new_keep;
            proj_ids.clear();
            proj_ids.extend(projectiles.iter().map(|p| p.id));
        }
        if targets_changed {
            *cache = self.projectile_target_cache();
        }
        reordered
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_client::entities::ArmorStand;

    /// `ShulkerBullet.canHitEntity`: super's check and `!entity.noPhysics`.
    /// A bullet flies through a stand whose effective `noPhysics` holds —
    /// written `true` even without no-gravity, or no-gravity with none
    /// written — but hits one written `false` under no-gravity, and an
    /// arrow still hits every stand.
    #[test]
    #[ignore = "daily"]
    fn a_shulker_bullet_flies_through_no_physics_stands_but_an_arrow_hits_them() {
        crate::game::native_entity_refs::tests::with_game(|game| {
            let stand = |id, no_gravity, no_physics: Option<bool>| {
                let mut a = ArmorStand::new(id, Vec3::new(f64::from(id), 64.0, 0.0), 0.0);
                a.no_gravity = no_gravity;
                a.no_physics = no_physics;
                a
            };
            game.armor_stands.extend([
                stand(1, false, None),
                stand(2, true, None),
                stand(3, false, Some(true)),
                stand(4, true, Some(false)),
            ]);
            let targets = |game: &Game<'_>| {
                game.armor_stands
                    .iter()
                    .map(|a| (Who::Mob(a.id), a.bounds()))
                    .collect::<Vec<_>>()
            };
            let ids = |list: &[(Who, Aabb)]| {
                list.iter()
                    .filter_map(|(who, _)| match who {
                        Who::Mob(id) => Some(*id),
                        Who::Player => None,
                    })
                    .collect::<Vec<_>>()
            };
            let bullet = ProjectileKind::ShulkerBullet {
                target: None,
                dir: None,
                steps: 0,
                delta: [0.0; 3],
                seed: 0,
            };
            let mut bullet_targets = targets(game);
            game.drop_no_physics_stands(&bullet, &mut bullet_targets);
            assert_eq!(
                ids(&bullet_targets),
                [1, 4],
                "the bullet keeps the stands with physics, drops the rest"
            );
            let mut arrow_targets = targets(game);
            game.drop_no_physics_stands(
                &ProjectileKind::Arrow {
                    base_damage: 2.0,
                    critical: false,
                    effect: None,
                },
                &mut arrow_targets,
            );
            assert_eq!(ids(&arrow_targets), [1, 2, 3, 4], "an arrow hits them all");
        });
    }
}
