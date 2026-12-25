//! Pet-specific interactions take precedence over ordinary animal food.
use super::super::{Action, Game, ItemStack, RandomSource};
use super::{MobHand, MobResponse, Reward, WolfArmorChange};
use horizon_client::mobs::ai::{eating_sound, takes_food};

impl Game<'_> {
    fn pet_collar_color(&self, hand: &MobHand) -> Option<u8> {
        // The colour comes from the held stack's effective `minecraft:dye`
        // component, not from the item id: a patch wins, a removal means none.
        hand.held.as_ref().and_then(|h| {
            horizon_client::mobs::sheep_dye::dye_color(
                h,
                self.res
                    .items()
                    .get(&hand.item)
                    .and_then(|i| i.dye.as_deref()),
            )
        })
    }

    pub(super) fn interact_wolf_item(
        &mut self,
        index: usize,
        hand: &MobHand,
        is_food: bool,
    ) -> Option<MobResponse> {
        let item = &hand.item;
        let held = &hand.held;
        let remove_armor = hand.remove_armor;
        // Wolf/Cat.mobInteract: an owner's #wolf_collar_dyes /
        // #cat_collar_dyes item only ever dyes the collar; one of the colour
        // the collar already has (or with no dye component) does nothing.
        let wolf_collar_dye = world_items!(self)
            .item_tags
            .get("minecraft:wolf_collar_dyes")
            .is_some_and(|t| t.contains(item.as_str()));
        let collar_dye_color = self.pet_collar_color(hand);
        let acting = self.acting_player_uuid();
        let (acting_id, acting_entity_id) = (self.native_acting_id(), self.own_entity_id());
        let sneaking =
            self.keys.held(Action::Sneak) || self.keys.raw(&winit::keyboard::KeyCode::ShiftRight);
        let m = &mut self.mobs[index];
        let id = m.id;
        let mut response = MobResponse::default();
        let mut clear_wolf_target = false;
        // Entity.interact: shears take a tamed wolf's armor off for its owner.
        if remove_armor
            && m.extra.tame
            && m.extra.owner == Some(acting)
            && m.extra.body_id().is_some()
            && !sneaking
        {
            response.reward =
                Reward::WolfArmor(WolfArmorChange::Removed(m.equipment_stacks()[6].clone()));
            m.extra.set_body_stack(None);
            response.eat = Some(("item.armor.unequip_wolf", 1.0, 1.0));
            self.damage_held_tool();
        } else if m.extra.tame && is_food && m.health < m.attrs.max_health {
            // Wolf.mobInteract: heal, dye the collar or sit/stand when tame;
            // a bone tames a wild one a third of the time.
            let heal = self
                .res
                .items()
                .get(item)
                .and_then(|i| i.food.as_ref())
                .map_or(2.0, |f| f.0 as f32 * 2.0);
            // TamableAnimal.feed(.., 2.0F, 2.0F): heals twice the nutrition,
            // then playEatingSound, which wolves leave empty.
            m.heal(&self.loop_context, heal);
            response.consume = true;
        } else if item == "minecraft:wolf_armor"
            && m.extra.tame
            && m.extra.owner == Some(acting)
            && m.extra.body_id().is_none()
            && !m.is_baby()
            && !wolf_collar_dye
        {
            // Wolf.mobInteract: the owner puts wolf armor on a tamed adult.
            let mut body = ItemStack::new(item.as_str(), 1);
            body.damage = held.as_ref().map_or(0, |h| h.damage as i32).max(0) as u32;
            body.extra = held.as_ref().and_then(|h| h.extra.clone());
            m.extra.set_body_stack(Some(body));
            horizon_client::mobs::finalize::guarantee_equipped_drop(
                m,
                horizon_items::equipment::BODY,
            );
            response.consume = true;
            response.eat = Some(("item.armor.equip_wolf", 1.0, 1.0));
            response.reward = Reward::WolfArmor(WolfArmorChange::Equipped);
        } else if item == "minecraft:armadillo_scute"
            && m.extra.tame
            && m.extra.owner == Some(acting)
            && m.extra.sitting
            && m.extra.body_id().is_some()
            && m.extra.body_damage() > 0
            && !wolf_collar_dye
        {
            // Wolf.mobInteract: an armadillo scute repairs a sitting wolf's
            // armor by an eighth of its durability.
            m.extra.set_body_damage(
                m.extra.body_damage()
                    - (horizon_client::mobs::WOLF_ARMOR_DURABILITY as f32 * 0.125) as i32,
            );
            response.consume = true;
            response.eat = Some(("item.wolf_armor.repair", 1.0, 1.0));
        } else if m.extra.tame
            && m.extra.owner == Some(acting)
            && wolf_collar_dye
            && collar_dye_color.is_some_and(|c| c != m.extra.color)
        {
            m.extra.color = collar_dye_color.expect("the guard checked");
            response.consume = true;
        } else if m.extra.tame
            && m.extra.owner == Some(acting)
            && !wolf_collar_dye
            && !(is_food && takes_food(m))
        {
            // Wolf.mobInteract: Animal.mobInteract first breeds an adult or
            // grows a baby with the food; only when it did not does the owner
            // make the pet sit or stand.
            m.extra.sitting = !m.extra.sitting;
            // The goal's stop normally clears the pose, but a goal that
            // never started (a loaded pose) has no stop to run.
            if !m.extra.sitting {
                m.extra.sitting_pose = false;
            }
            m.ai.jumping = false;
            m.nav_stop();
            clear_wolf_target = true;
            self.world.mark_dirty((
                m.position.x.floor() as i32 >> 4,
                m.position.z.floor() as i32 >> 4,
            ));
        } else if !m.extra.tame && item == "minecraft:bone" && !horizon_client::mobs::tame::angry(m)
        {
            response.consume = true;
            let rolled = m.random.next_int_bound(3).unwrap_or(1) == 0;
            let tamed = rolled && !self.animal_tame_cancelled(index, acting_id, acting_entity_id);
            let m = &mut self.mobs[index];
            if tamed {
                horizon_client::mobs::tame::set_tame(m, true);
                m.extra.owner = Some(acting);
                m.persistent = true;
                m.nav_stop();
                clear_wolf_target = true;
                m.extra.sitting = true;
            }
            self.finish_pet_taming(index, tamed);
            self.mark_pet_dirty(index);
        } else {
            return None;
        }
        if clear_wolf_target {
            self.set_event_ai_target(id, None, self.actor.connection);
        }
        Some(response)
    }

    pub(super) fn interact_cat_item(
        &mut self,
        index: usize,
        hand: &MobHand,
        is_food: bool,
    ) -> Option<MobResponse> {
        let item = &hand.item;
        let cat_collar_dye = world_items!(self)
            .item_tags
            .get("minecraft:cat_collar_dyes")
            .is_some_and(|t| t.contains(item.as_str()));
        let collar_dye_color = self.pet_collar_color(hand);
        let acting = self.acting_player_uuid();
        let (acting_id, acting_entity_id) = (self.native_acting_id(), self.own_entity_id());
        let m = &mut self.mobs[index];
        // A cat collar-dye item of the collar's own colour (or with no dye
        // component) skips the heal branch below (vanilla's `else if`) but
        // still falls through to sitting; the wolf dye branch instead passes
        // to `super.mobInteract` past heal (which vanilla checks first),
        // armour and sit. A different colour dyes instead on both.
        let collar_dye_blocked = cat_collar_dye
            && m.extra.tame
            && m.extra.owner == Some(acting)
            && collar_dye_color.is_none_or(|c| c == m.extra.color);
        let mut response = MobResponse::default();
        // Cat.mobInteract: dye, heal or sit when tame; fish may tame a wild one.
        if m.extra.tame
            && m.extra.owner == Some(acting)
            && cat_collar_dye
            && collar_dye_color.is_some_and(|c| c != m.extra.color)
        {
            m.extra.color = collar_dye_color.expect("the guard checked");
            m.persistent = true;
            response.consume = true;
        } else if m.extra.tame
            && m.extra.owner == Some(acting)
            && is_food
            && m.health < m.attrs.max_health
            && !collar_dye_blocked
        {
            let heal = self
                .res
                .items()
                .get(item)
                .and_then(|i| i.food.as_ref())
                .map_or(1.0, |f| f.0 as f32);
            // TamableAnimal.feed.
            m.heal(&self.loop_context, heal);
            response.consume = true;
            response.eat = eating_sound(m, &mut self.world.random);
        } else if m.extra.tame && m.extra.owner == Some(acting) && !(is_food && takes_food(m)) {
            // Cat.mobInteract: Animal.mobInteract first breeds an adult or
            // grows a baby with the food; only when it did not does the owner
            // make the pet sit or stand.
            m.extra.sitting = !m.extra.sitting;
            // A loaded pose has no goal stop to clear it.
            if !m.extra.sitting {
                m.extra.sitting_pose = false;
            }
            self.world.mark_dirty((
                m.position.x.floor() as i32 >> 4,
                m.position.z.floor() as i32 >> 4,
            ));
        } else if !m.extra.tame && is_food {
            response.consume = true;
            m.persistent = true;
            let rolled = m.random.next_int_bound(3).unwrap_or(1) == 0;
            let tamed = rolled && !self.animal_tame_cancelled(index, acting_id, acting_entity_id);
            let m = &mut self.mobs[index];
            if tamed {
                m.extra.tame = true;
                m.extra.owner = Some(acting);
                m.extra.sitting = true;
            }
            response.eat = eating_sound(m, &mut self.world.random);
            self.finish_pet_taming(index, tamed);
            self.mark_pet_dirty(index);
        } else {
            return None;
        }
        Some(response)
    }

    pub(super) fn interact_parrot_item(
        &mut self,
        index: usize,
        hand: &MobHand,
        is_food: bool,
        center: [f64; 3],
    ) -> Option<MobResponse> {
        let parrot_poisonous = self
            .res
            .items()
            .item_tags
            .get("minecraft:parrot_poisonous_food")
            .is_some_and(|t| t.contains(hand.item.as_str()));
        let player_at = self.eye_position();
        let acting = self.acting_player_uuid();
        let (acting_id, acting_entity_id) = (self.native_acting_id(), self.own_entity_id());
        let m = &mut self.mobs[index];
        let mut response = MobResponse::default();
        // Parrot.mobInteract: the owner makes a tame parrot on the ground
        // sit or stand (poisonous food is handled apart).
        if m.extra.tame && m.extra.owner == Some(acting) && m.on_ground && !parrot_poisonous {
            m.extra.sitting = !m.extra.sitting;
            // A loaded pose has no goal stop to clear it.
            if !m.extra.sitting {
                m.extra.sitting_pose = false;
            }
            self.world.mark_dirty((
                m.position.x.floor() as i32 >> 4,
                m.position.z.floor() as i32 >> 4,
            ));
        } else if parrot_poisonous {
            // Parrot.mobInteract: #parrot_poisonous_food (a cookie) poisons the
            // parrot for 45 s and then hurts it with a player attack of
            // Float.MAX_VALUE, which an invulnerable one shrugs off.
            response.consume = true;
            m.add_effect("minecraft:poison", 900, 0);
            let id = m.id;
            let hurt = m.damage_with(
                crate::game::entity::damage_level_of!(self),
                f32::MAX,
                horizon_client::mobs::Damage::player(player_at.unwrap_or(center)),
                None,
            );
            self.award_dealt_stats(hurt.dealt);
            // The feeder gets the kill, as for a normal player attack.
            if hurt.reported {
                self.remember_mob_player_credit(id);
            }
        } else if !m.extra.tame && is_food {
            // Parrot.mobInteract: parrot food may tame a wild one (one time in
            // ten); a parrot never takes it as Animal food (isFood is false).
            response.consume = true;
            if !m.silent {
                let pitch = 1.0 + (m.random.next_float() - m.random.next_float()) * 0.2;
                response.eat = Some(("entity.parrot.eat", 1.0, pitch));
            }
            let rolled = m.random.next_int_bound(10).unwrap_or(1) == 0;
            let tamed = rolled && !self.animal_tame_cancelled(index, acting_id, acting_entity_id);
            let m = &mut self.mobs[index];
            if tamed {
                m.extra.tame = true;
                m.extra.owner = Some(acting);
            }
            self.finish_pet_taming(index, tamed);
        } else {
            return None;
        }
        Some(response)
    }

    fn finish_pet_taming(&mut self, index: usize, tamed: bool) {
        // TamableAnimal.spawnTamingParticles (entity event 7 or 6).
        self.mob_event_particles(self.mobs[index].id, if tamed { 7 } else { 6 });
        if tamed {
            let view = self.mob_entity(&self.mobs[index]);
            self.trigger_entity("minecraft:tame_animal", "entity", &view);
            self.pet_tamed(index);
        }
    }

    fn mark_pet_dirty(&mut self, index: usize) {
        let m = &self.mobs[index];
        self.world.mark_dirty((
            m.position.x.floor() as i32 >> 4,
            m.position.z.floor() as i32 >> 4,
        ));
    }

    pub(super) fn finish_wolf_armor_change(
        &mut self,
        index: usize,
        center: [f64; 3],
        change: WolfArmorChange,
    ) {
        let equip = match change {
            WolfArmorChange::Removed(stack) => {
                if let Some(stack) = stack {
                    // Mob.shearItem: PLAYER_SHEARED_EQUIPMENT with the armor and the wolf.
                    let target = self.mob_entity(&self.mobs[index]);
                    self.trigger_item_entity("minecraft:player_sheared_equipment", &stack, &target);
                    self.spawn_item(stack, [center[0], center[1] + 0.5, center[2]], [0.0; 3], 10);
                }
                false
            }
            WolfArmorChange::Equipped => true,
        };
        let id = self.mobs[index].id;
        let pos = self.mobs[index].position;
        self.mob_equip_event(id, [pos.x, pos.y, pos.z], equip);
    }
}
