//! Owner-created rotational throws, distinct from generic entity summoning.
use super::{Game, commands::Target};
use horizon_client::{
    items::ItemStack,
    projectiles::{Projectile, ProjectileKind},
};
use horizon_core::geometry::Vec3;
use mod_api::{Identifier, LivingRef, ProjectileRef};

impl Game<'_> {
    pub(super) fn spawn_projectile_from_rotation(
        &mut self,
        owner: LivingRef,
        entity_type: &Identifier,
        stack: &ItemStack,
        offset: f32,
        power: f32,
        inaccuracy: f32,
    ) -> Option<ProjectileRef> {
        if self.entity_ids_exhausted() {
            return None;
        }
        if self.remote.is_some() || ![offset, power, inaccuracy].into_iter().all(f32::is_finite) {
            return None;
        }
        let target = self.native_living_target(owner)?;
        if self
            .native_target_guest(target)
            .is_some_and(|guest| guest.dimension != self.dim.id())
        {
            return None;
        }
        // A stack whose `projectile_spawned` effects the engine cannot all
        // apply yet (arismoko/horizon#2670) is refused before anything is made or drawn,
        // rather than spawned without some of them.
        if !self.projectile_spawned_effects_applied(stack) {
            return None;
        }
        let mut carried = stack.clone();
        carried.count = 1;
        // A content mod's arrow type is an `AbstractArrow`, not a thrown item: it keeps the
        // stack it was shot as to be picked up, and its type id in every event.
        let arrow_type = horizon_client::projectiles::arrow_type(&entity_type.to_string());
        let kind = match entity_type.to_string().as_str() {
            "minecraft:snowball" => ProjectileKind::Snowball,
            "minecraft:egg" => ProjectileKind::Egg,
            "minecraft:ender_pearl" => ProjectileKind::EnderPearl,
            "minecraft:experience_bottle" => ProjectileKind::ExperienceBottle,
            "minecraft:wind_charge" => ProjectileKind::WindCharge,
            "minecraft:splash_potion" => ProjectileKind::Potion(Box::new(carried.clone()), false),
            "minecraft:lingering_potion" => ProjectileKind::Potion(Box::new(carried.clone()), true),
            _ if arrow_type.is_some() => ProjectileKind::Arrow {
                base_damage: f64::from(arrow_type?.damage),
                critical: false,
                effect: None,
            },
            id => ProjectileKind::Thrown(horizon_client::projectiles::thrown_type(id)?),
        };
        let entity = owner.entity();
        let [x, y, z] = self.entity_eye_position(entity)?;
        let [yaw, pitch] = self.entity_rotation(entity)?;
        let motion = self.native_entity_known_speed(entity)?;
        let on_ground = self.entity_on_ground(entity)?;
        let ((who, uuid, guest), vehicle) = self.native_projectile_owner_fields(Some(entity))?;
        // WindChargeItem's factory uses eye height directly; the other
        // supported factories use ThrowableItemProjectile's widened 0.1F offset.
        let start_y = if matches!(&kind, ProjectileKind::WindCharge) {
            y
        } else {
            y - f64::from(0.1_f32)
        };
        let mut shot = Projectile::new(kind, Vec3::new(x, start_y, z), who);
        (shot.owner_uuid, shot.guest, shot.owner_vehicle) = (uuid, guest, vehicle);
        shot.shoot_from_rotation(pitch, yaw, offset, power, inaccuracy, motion, on_ground);
        if let (Some(t), Some(a)) = (arrow_type, shot.arrow.as_mut()) {
            a.mod_type = Some(t);
            a.set_item(&if &*carried.item == t.item {
                carried
            } else {
                ItemStack::new(t.item, 1)
            });
            a.set_owner(who);
        } else {
            shot.item = Some(carried);
        }
        self.next_entity += 1;
        shot.id = self.next_entity;
        let id = shot.id;
        // The explicit owner may be an inactive guest: launch listeners must
        // see that player's identity, not the player currently swapped into Game.
        // Projectile.spawnProjectile: the spawn effects read the supplied
        // stack, whatever its count, and never change it.
        match target {
            t @ (Target::Player | Target::Guest(_)) => {
                self.for_player(t, |game| game.spawn_projectile(shot, stack))?
            }
            _ => self.spawn_projectile(shot, stack),
        };
        self.projectile(self.entity(id)?)
    }
}
