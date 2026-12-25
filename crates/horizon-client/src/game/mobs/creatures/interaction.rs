//! Held-item interactions. Species decide what happened before the shared
//! criterion, swing, sounds and inventory changes are applied.
mod pets;

use super::{
    Arc, Game, ItemStack, LevelSound, MobEvent, ParticleOptions, ParticleType, RandomSource,
    Result, SoundSource, Species, Vec3, bucketable, full_id,
};
use horizon_client::mobs::ai::{eating_sound_is_bound, feed_animal_with_love_decision, takes_food};

struct MobHand {
    item: String,
    held: Option<ItemStack>,
    shears: bool,
    remove_armor: bool,
}

#[derive(Default)]
struct MobResponse {
    consume: bool,
    sound: Option<(&'static str, f32, f32)>,
    // Eating or equipment sounds use the mob's own sound source.
    eat: Option<(&'static str, f32, f32)>,
    reward: Reward,
}

#[derive(Default)]
enum Reward {
    #[default]
    None,
    Give(&'static str, Option<Vec<(Arc<str>, i32)>>),
    WolfArmor(WolfArmorChange),
    Wool {
        drops_table: String,
        drops: Vec<(String, u32)>,
    },
}

enum WolfArmorChange {
    Removed(Option<ItemStack>),
    Equipped,
}

enum StewResponse {
    AlreadyFed,
    Fresh,
}

/// The love-mode hooks can move the fed animal or remove it altogether.
struct Feeding {
    index: usize,
    left: bool,
    response: MobResponse,
}

impl Game<'_> {
    pub(super) fn interact_with_mob_item(&mut self, mut index: usize) -> Result<bool> {
        let held = self.held().cloned();
        let item = held
            .as_ref()
            .map(|h| h.item.to_string())
            .unwrap_or_default();
        let shears = self.held_shears(crate::game::item_abilities::ability::SHEARS_HARVEST);
        let remove_armor =
            self.held_shears(crate::game::item_abilities::ability::SHEARS_REMOVE_ARMOR);
        let hand = MobHand {
            item,
            held,
            shears,
            remove_armor,
        };
        if self.try_mob_bucket_or_age_lock(index, &hand) {
            return Ok(true);
        }
        let creative = self.creative;
        // The hand's slot (Player.interactOn passes the hand).
        let selected = self.held_slot();
        if let Some(consumed) = self.try_specific_mob_interaction(index, &hand)? {
            return Ok(consumed);
        }
        // PiglinAi.mobInteract: hand over barter currency to admire.
        if self.mobs[index].alive()
            && hand
                .held
                .as_ref()
                .is_some_and(|h| self.give_piglin(index, h))
        {
            self.swing_arm();
            if !creative && let Some(stack) = self.stack_in_mut(selected).as_mut() {
                stack.count -= 1;
                if stack.count == 0 {
                    *self.stack_in_mut(selected) = None;
                }
            }
            return Ok(true);
        }

        // Snapshot the mob before an interaction hook can move or remove it.
        let m = &self.mobs[index];
        if !m.alive() {
            return Ok(false);
        }
        let species = m.species();
        let center = m.center();
        let feet = [m.position.x, m.position.y, m.position.z];
        // Its `getSoundSource()`, read now: a love-mode hook may remove the mob.
        let mob_source = m.sound_source();
        let mob = (m.id, crate::game::native_hooks::mob_kind(m));
        let is_food = m.kind.food.contains(&hand.item);
        let baby_turtle = species == Species::Turtle && m.is_baby();
        let response = match species {
            Species::Wolf => self.interact_wolf_item(index, &hand, is_food),
            Species::Cat => self.interact_cat_item(index, &hand, is_food),
            Species::Parrot => self.interact_parrot_item(index, &hand, is_food, center),
            Species::Cow | Species::Mooshroom | Species::Goat | Species::Sheep => {
                self.interact_farm_mob(index, &hand, feet)
            }
            _ => self.interact_other_mob_item(index, &hand.item, is_food),
        };
        let mut fed_mob_left = false;
        let response = match response {
            Some(response) => response,
            // HappyGhast.canFallInLove: never, so only a ghastling takes food.
            None if is_food
                && self.mobs[index].kind.flags.animal
                && species != Species::Parrot
                && (species != Species::HappyGhast || self.mobs[index].is_baby()) =>
            {
                let Some(fed) = self.feed_interacted_mob(index, species, &hand.item) else {
                    return Ok(true);
                };
                index = fed.index;
                fed_mob_left = fed.left;
                fed.response
            }
            None => return Ok(false),
        };

        // PlayerInteractTrigger: the item used on the mob, once the interaction took.
        if !fed_mob_left {
            self.trigger_mob_item_use(index, hand.held.as_ref());
        }
        // Turtle.ageBoundaryReached: food that finishes a baby's growth.
        if baby_turtle && !self.mobs[index].is_baby() {
            self.handle_mob_events(vec![MobEvent::GiftLoot {
                mob: self.mobs[index].id,
                table: "minecraft:gameplay/turtle_grow",
                at: feet,
            }])?;
        }
        self.swing_arm();
        match response.sound {
            // Sheep.shear: level.playSound(null, this, SHEEP_SHEAR, PLAYERS, 1, 1).
            // DyeItem.interactLivingEntity: level.playSound(player, sheep,
            // DYE_USE, PLAYERS, 1, 1), whose player is left out because their
            // client played it; Horizon's own client plays it from the packet,
            // so every player gets it.
            Some((s @ ("entity.sheep.shear" | "item.dye.use"), volume, pitch)) => {
                let name = full_id(s);
                let id = self.mobs[index].id;
                let sound =
                    LevelSound::new(&name, feet, volume, pitch).in_source(SoundSource::Players);
                self.play_bound_sound(sound, id, None);
            }
            Some((s, volume, pitch)) => {
                self.audio.play(&full_id(s), Some(feet), volume, pitch);
            }
            None => {}
        }
        if let Some((s, volume, pitch)) = response.eat {
            let name = full_id(s);
            if eating_sound_is_bound(species) {
                let sound =
                    LevelSound::new(&name, feet, volume, pitch).in_source(SoundSource::Neutral);
                self.play_bound_sound(sound, mob.0, None);
            } else {
                // The mob's own `playSound` or `onEquipItem` (wolf armor put on,
                // sheared off or repaired, a creeper lit): its `getSoundSource()`,
                // which an `item.*` name alone would put on PLAYERS.
                self.audio
                    .play_on(mob_source.index(), &name, Some(feet), volume, pitch);
            }
        }
        if response.consume
            && !creative
            && let Some(stack) = self.stack_in_mut(selected).as_mut()
        {
            stack.count -= 1;
            if stack.count == 0 {
                *self.stack_in_mut(selected) = None;
            }
        }
        match response.reward {
            Reward::None => {}
            Reward::Give(g, give_stew) => {
                let mut stack = ItemStack::new(g, 1);
                if let Some(effects) = give_stew {
                    stack.data_mut().stew_effects = effects;
                }
                if self.stack_in(selected).is_none() {
                    *self.stack_in_mut(selected) = Some(stack);
                } else if let Some(rest) = self.add_stack_to_inventory(stack) {
                    let at = self.eye_position().unwrap_or(center);
                    self.spawn_item(rest, at, [0.0, 0.0, 0.0], 40);
                }
                // The milk bucket is given: a cow, mooshroom or goat was milked.
                if g == "minecraft:milk_bucket"
                    && let (Some(player), Some(name)) =
                        (self.lan_acting_uuid, self.lan_acting_name.clone())
                {
                    self.native_player_milk_entity(player, &name, mob.0 as i32, &mob.1);
                }
            }
            Reward::WolfArmor(change) => self.finish_wolf_armor_change(index, center, change),
            Reward::Wool { drops_table, drops } => {
                let mut drops: Vec<ItemStack> = drops
                    .into_iter()
                    .map(|(item, count)| ItemStack::new(&item, count))
                    .collect();
                if !drops.is_empty() {
                    let player = Some(self.native_acting_id());
                    self.native_use_drops(
                        &drops_table,
                        feet,
                        None,
                        Some((mob.0, &mob.1)),
                        player,
                        hand.held.as_ref(),
                        &mut drops,
                    );
                }
                self.spawn_sheared_wool(drops, feet);
            }
        }
        Ok(true)
    }

    pub(super) fn trigger_mob_item_use(&mut self, index: usize, held: Option<&ItemStack>) {
        if let Some(stack) = held {
            let target = self.mob_entity(&self.mobs[index]);
            self.trigger_item_entity("minecraft:player_interacted_with_entity", stack, &target);
        }
    }

    fn try_mob_bucket_or_age_lock(&mut self, index: usize, hand: &MobHand) -> bool {
        let MobHand { item, held, .. } = hand;
        // Bucketable.bucketMobPickup: a water bucket scoops up a fish, a
        // tadpole or an axolotl, with the data its bucket carries.
        if item == "minecraft:water_bucket"
            && self.mobs[index].alive()
            && let Some((bucket, sound)) = bucketable(self.mobs[index].species())
        {
            let mut filled = ItemStack::new(bucket, 1);
            filled.extra = Some(std::sync::Arc::new(
                horizon_client::entity_nbt::bucket_components(&self.mobs[index]),
            ));
            // `pickupEntity.playSound(getPickupSound(), 1, 1)`: the mob's own
            // `Entity.playSound`, at its feet on its own source, and nothing
            // from a silent one.
            let m = &self.mobs[index];
            if !m.silent {
                let at = [m.position.x, m.position.y, m.position.z];
                self.audio
                    .play_on(m.sound_source().index(), sound, Some(at), 1.0, 1.0);
            }
            self.trigger_item("minecraft:filled_bucket", &filled);
            // PlayerInteractTrigger: the water bucket as it was, and the mob picked up.
            self.trigger_mob_item_use(index, held.as_ref());
            let species = bucket.trim_end_matches("_bucket").to_owned();
            let id = self.mobs[index].id as i32;
            // Leashable.dropLeash, then discard.
            self.break_leash(id as u32, true, false);
            self.mobs[index].removed = true;
            if self.creative {
                if let Some(rest) = self.add_stack_to_inventory(filled) {
                    self.spawn_item(rest, self.eye_position().unwrap_or([0.0; 3]), [0.0; 3], 40);
                }
            } else {
                *self.held_mut() = Some(filled);
            }
            if let (Some(player), Some(name)) = (self.lan_acting_uuid, self.lan_acting_name.clone())
            {
                self.native_player_bucket_entity(player, &name, id, &species);
            }
            self.swing_arm();
            return true;
        }
        // AgeableMob.mobInteract: a golden dandelion on a baby freezes its
        // growth, or lets it grow again.
        if self.mobs[index].alive() && self.age_lock_takes(&self.mobs[index], item) {
            let entity_id = self.mobs[index].id;
            self.set_age_locked(index);
            if let (Some(player), Some(name)) = (self.lan_acting_uuid, self.lan_acting_name.clone())
            {
                self.native_player_toggle_entity_age_lock(
                    player,
                    &name,
                    entity_id,
                    self.mobs[index].extra.age_locked,
                );
            }
            self.trigger_mob_item_use(index, held.as_ref());
            self.swing_arm();
            return true;
        }
        false
    }

    fn try_specific_mob_interaction(
        &mut self,
        index: usize,
        hand: &MobHand,
    ) -> Result<Option<bool>> {
        let MobHand {
            item, held, shears, ..
        } = hand;
        // Panda.mobInteract: bamboo, or a click on a panda lying on its back.
        if self.mobs[index].species() == Species::Panda && self.mobs[index].alive() {
            let taken = self.interact_panda(index, item);
            if taken {
                self.swing_arm();
            }
            return Ok(Some(taken));
        }
        if self.interact_zombie_villager(index, item) {
            return Ok(Some(true));
        }
        if self.interact_trader(index, item)? {
            self.swing_arm();
            return Ok(Some(true));
        }
        if !self.mobs[index].kind.food.contains(item)
            && self.interact_sheep_dye(index, self.hand, false)
        {
            // PlayerInteractTrigger: the dye as it was before it coloured the sheep.
            self.trigger_mob_item_use(index, held.as_ref());
            self.swing_arm();
            return Ok(Some(true));
        }
        if self.interact_allay(index, held.as_ref()) {
            self.swing_arm();
            return Ok(Some(true));
        }
        if self.interact_sulfur_cube(index, item)? {
            self.trigger_mob_item_use(index, held.as_ref());
            self.swing_arm();
            return Ok(Some(true));
        }
        if self.interact_armadillo(index, item) {
            self.trigger_mob_item_use(index, held.as_ref());
            self.swing_arm();
            return Ok(Some(true));
        }
        if self.interact_copper_golem(index, item) {
            self.swing_arm();
            return Ok(Some(true));
        }
        if self.interact_shear_mob(index, *shears) {
            self.swing_arm();
            return Ok(Some(true));
        }
        if let Some(sheared) = self.shear_saddle(index) {
            if sheared {
                self.swing_arm();
            }
            return Ok(Some(sheared));
        }
        // AbstractHorse.mobInteract: feed, equip or ride.
        if self.interact_mount(index, item) {
            self.swing_arm();
            return Ok(Some(true));
        }
        Ok(None)
    }

    fn interact_farm_mob(
        &mut self,
        index: usize,
        hand: &MobHand,
        feet: [f64; 3],
    ) -> Option<MobResponse> {
        let item = &hand.item;
        let held = &hand.held;
        let shears = hand.shears;
        let m = &mut self.mobs[index];
        let species = m.species();
        let mut response = MobResponse::default();
        // MushroomCow.getEffectsFromItemStack: the item's block supplies them.
        let flower = if species == Species::Mooshroom {
            world_items!(self).stew_effects(item).map(<[_]>::to_vec)
        } else {
            None
        };
        match species {
            Species::Cow | Species::Mooshroom if item == "minecraft:bucket" && !m.is_baby() => {
                response.reward = Reward::Give("minecraft:milk_bucket", None);
                response.consume = true;
                response.sound = Some(("entity.cow.milk", 1.0, 1.0));
            }
            // Goat.mobInteract: a bucket on an adult gives milk.
            Species::Goat if item == "minecraft:bucket" && !m.is_baby() => {
                response.reward = Reward::Give("minecraft:milk_bucket", None);
                response.consume = true;
                let milk = if m.extra.screaming {
                    "entity.goat.screaming.milk"
                } else {
                    "entity.goat.milk"
                };
                response.sound = Some((milk, 1.0, 1.0));
            }
            // MushroomCow.mobInteract: a bowl gives back what a flower left as
            // a suspicious stew, or plain stew when it holds no effects.
            Species::Mooshroom if item == "minecraft:bowl" && !m.is_baby() => {
                response.consume = true;
                match m.extra.stew_effects.take() {
                    Some(effects) => {
                        response.reward = Reward::Give("minecraft:suspicious_stew", Some(effects));
                        // `playSound(.., 1.0F, 1.0F)` at the feet.
                        response.eat = Some(("entity.mooshroom.suspicious_milk", 1.0, 1.0));
                    }
                    None => {
                        response.reward = Reward::Give("minecraft:mushroom_stew", None);
                        response.sound = Some(("entity.mooshroom.milk", 1.0, 1.0));
                    }
                }
            }
            Species::Mooshroom if shears && !m.is_baby() => {
                let player = Some(self.native_acting_id());
                self.shear_mooshroom(index, player, held.as_ref().expect("held shears"));
                let ctx = self.who_context(Some(horizon_client::mobs::Who::Player), None);
                self.post_game_event("minecraft:shear", feet, ctx);
                self.damage_held_tool();
            }
            // MushroomCow.mobInteract: a brown adult takes the flower's effects
            // unless it holds some already, when it only puffs smoke.
            Species::Mooshroom if m.extra.variant == 1 && !m.is_baby() && flower.is_some() => {
                if m.extra.stew_effects.is_some() {
                    self.show_stew_response(feet, StewResponse::AlreadyFed);
                } else {
                    m.extra.stew_effects = Some(flower.expect("the guard checked"));
                    response.consume = true;
                    response.eat = Some(("entity.mooshroom.eat", 2.0, 1.0));
                    self.show_stew_response(feet, StewResponse::Fresh);
                }
            }
            Species::Sheep if shears && !m.extra.sheared && !m.is_baby() => {
                self.audio.play_bound(
                    "minecraft:entity.sheep.shear",
                    7,
                    1.0,
                    1.0,
                    horizon_client::sound_engine::SoundEntity::new(m.id, feet, m.silent),
                    None,
                );
                m.extra.sheared = true;
                let color = horizon_client::mobs::render::DYE_NAMES[m.extra.color as usize & 15];
                let drops_table = format!("minecraft:shearing/sheep/{color}");
                let stacks = world_items!(self).loot_table(
                    &drops_table,
                    false,
                    None,
                    &mut self.world.random,
                );
                let drops = stacks
                    .into_iter()
                    .map(|s| (s.item.to_string(), s.count))
                    .collect();
                response.reward = Reward::Wool { drops_table, drops };
                let ctx = self.who_context(Some(horizon_client::mobs::Who::Player), None);
                self.post_game_event("minecraft:shear", feet, ctx);
                self.damage_held_tool();
            }
            _ => return None,
        }
        Some(response)
    }

    fn show_stew_response(&mut self, feet: [f64; 3], response: StewResponse) {
        let fresh = matches!(response, StewResponse::Fresh);
        // `SpellParticleOption.create(EFFECT, -1, 1)` is the plain white
        // effect particle; the smoke is the already-fed answer.
        let ty = if fresh {
            ParticleType::Effect
        } else {
            ParticleType::Smoke
        };
        let options = ParticleOptions::simple(ty);
        let at = [feet[0], feet[1] + 0.5, feet[2]];
        let (spread, count) = ([0.5, 0.0, 0.5], if fresh { 4 } else { 2 });
        // shortcut: scalar speed models DEFAULT randomization; 26.3 sends
        // ALTERNATIVE_WITH_SPEED with a per-axis maximum speed.
        self.particles
            .send_particles(&options, at, spread, 0.2, count);
        self.lan_send_particles(crate::game::lan_particles::QueuedParticle {
            dimension: self.dim.id(),
            options: options.into(),
            state: None,
            at,
            spread,
            speed: [0.2; 3],
            count: count as i32,
            randomization: 0,
            force: false,
        });
    }

    fn interact_other_mob_item(
        &mut self,
        index: usize,
        item: &str,
        is_food: bool,
    ) -> Option<MobResponse> {
        // Creeper.mobInteract: any item in #creeper_igniters, damaged when it
        // is damageable and used up otherwise.
        let creeper_igniter = self
            .res
            .items()
            .item_tags
            .get("minecraft:creeper_igniters")
            .is_some_and(|t| t.contains(item));
        let fish = self
            .res
            .items()
            .item_tags
            .get("minecraft:fishes")
            .is_some_and(|t| t.contains(item));
        let damageable = self.res.items().get(item).is_some_and(|i| i.max_damage > 0);
        let player_feet = self
            .player
            .as_ref()
            .map(|p| [p.position.x, p.position.y, p.position.z]);
        let acting = self.acting_player_uuid();
        let m = &mut self.mobs[index];
        let mut response = MobResponse::default();
        match m.species() {
            // IronGolem.mobInteract: an iron ingot repairs 25 health.
            Species::IronGolem
                if item == "minecraft:iron_ingot" && m.health < m.attrs.max_health =>
            {
                m.heal(&self.loop_context, 25.0);
                response.consume = true;
                response.eat = Some(("entity.iron_golem.repair", 1.0, m.golem_repair_pitch()));
            }
            Species::Creeper if creeper_igniter => {
                m.extra.flag = true;

                // FIRECHARGE_USE for a fire charge, else FLINTANDSTEEL_USE,
                // at the creeper's feet with a pitch from its own random.
                let event = if item == "minecraft:fire_charge" {
                    "item.firecharge.use"
                } else {
                    "item.flintandsteel.use"
                };
                response.eat = Some((event, 1.0, m.random.next_float() * 0.4 + 0.8));
                if damageable {
                    self.damage_held_tool();
                } else {
                    response.consume = true;
                }
                self.native_creeper_ignite(
                    self.mobs[index].id,
                    horizon_client::lan::playerdata::ints_uuid(acting),
                    item,
                );
            }
            // Dolphin.mobInteract: a fish makes a baby grow by a tenth and an
            // adult remember it (`gotFish`), to swim to a treasure.
            Species::Dolphin if fish => {
                response.eat = Some(("entity.dolphin.eat", 1.0, 1.0));
                if horizon_client::mobs::ai::can_age_up(m) {
                    let secs = ((-m.extra.age / 20) as f32 * 0.1) as i32;
                    horizon_client::mobs::ai::age_up(m, secs, true);
                } else {
                    m.extra.flag = true;
                }
                response.consume = true;
            }
            // Tadpole.feed: frog food ages it by a tenth of the time left to
            // grow into a frog (it grows on its next tick once past 24000).
            Species::Tadpole if is_food && !m.extra.age_locked => {
                response.consume = true;
                let left = 24_000 - m.extra.age;
                m.extra.age += ((left / 20) as f32 * 0.1) as i32 * 20;
                // One happy villager particle at rest about the body.
                self.particles_around_mob(
                    self.mobs[index].id,
                    "happy_villager",
                    horizon_client::particles::Burst::HORSE_EATING,
                );
            }
            // Bee.mobInteract: a wither rose or an open eyeblossom is eaten for
            // its `getBeeInteractionEffect` instead of breeding the bee.
            Species::Bee
                if is_food
                    && matches!(item, "minecraft:wither_rose" | "minecraft:open_eyeblossom") =>
            {
                if item == "minecraft:wither_rose" {
                    m.add_effect("minecraft:wither", 40, 0);
                } else {
                    m.add_effect("minecraft:poison", 25, 0);
                }
                response.consume = true;
            }
            // Ocelot.mobInteract: raw fish from a hand within 3 blocks, while it comes for the
            // food (`temptGoal.isRunning`), is used up; one time in three it trusts the player
            // (entity event 41, hearts), otherwise smoke (event 40). Anything else is
            // `Animal.mobInteract`.
            Species::Ocelot
                if is_food
                    && !m.extra.trusting
                    && m.ai.goals.is_running("OcelotTemptGoal")
                    && player_feet.is_some_and(|p| {
                        let d = [
                            p[0] - m.position.x,
                            p[1] - m.position.y,
                            p[2] - m.position.z,
                        ];
                        d[0] * d[0] + d[1] * d[1] + d[2] * d[2] < 9.0
                    }) =>
            {
                response.consume = true;
                let trusts = m.random.next_int_bound(3).unwrap_or(1) == 0;
                if trusts {
                    m.extra.trusting = true;
                }
                // `spawnTrustingParticles` on the clients: entity event 41 (hearts) or 40 (smoke).
                self.mob_event_particles(self.mobs[index].id, if trusts { 41 } else { 40 });
            }
            _ => return None,
        }
        Some(response)
    }

    fn feed_interacted_mob(
        &mut self,
        index: usize,
        species: Species,
        item: &str,
    ) -> Option<Feeding> {
        let acting = self.acting_player_uuid();
        let m = &self.mobs[index];
        // Animal.mobInteract: breed adults, speed up babies, then
        // playEatingSound (silent unless the species overrides it).
        let eligible = m.extra.age == 0 && takes_food(m);
        let (mut index, loved) = self.animal_love_decision(index, eligible)?;
        // Animal.mobInteract still consumes the client click when
        // an adult cannot breed, without swinging or taking food.
        let eat = feed_animal_with_love_decision(
            &mut self.mobs[index],
            &mut self.world.random,
            Some(acting),
            loved,
        )?;
        let mut response = MobResponse {
            consume: true,
            eat,
            ..Default::default()
        };
        let mut left = false;
        // Hoglin.mobInteract: setPersistenceRequired once it took the food.
        if species == Species::Hoglin {
            self.mobs[index].persistent = true;
        }
        // Axolotl.usePlayerItem: a tropical fish bucket is
        // emptied into a water bucket in its place.
        if species == Species::Axolotl && item == "minecraft:tropical_fish_bucket" {
            // ItemUtils.createFilledResult: in creative the
            // result is only given when none is already held.
            let has_bucket = self
                .inventory
                .iter()
                .flatten()
                .any(|s| &*s.item == "minecraft:water_bucket");
            if !self.creative || !has_bucket {
                response.reward = Reward::Give("minecraft:water_bucket", None);
            }
        }
        // Animal.setInLove: entity event 18 (a baby that
        // only grew is not in love).
        if loved && self.mobs[index].extra.in_love > 0 {
            let id = self.mobs[index].id;
            self.mob_credit.love_cause.insert(id, self.lan_acting);
            let kind = self.mobs[index].kind.id.clone();
            self.native_entity_enter_love_mode(id, &kind, self.lan_acting_uuid);
            if let Some(current_index) = self.feeding_animal_index(index, id) {
                index = current_index;
                self.mob_event_particles(id, 18);
            } else {
                left = true;
            }
        }
        Some(Feeding {
            index,
            left,
            response,
        })
    }

    fn spawn_sheared_wool(&mut self, drops: Vec<ItemStack>, feet: [f64; 3]) {
        for stack in drops {
            for _ in 0..stack.count {
                // `spawnAtLocation(stack, 1.0)`: an ItemEntity a block above
                // the feet with the constructor's own motion; Sheep.shear adds
                // this spread and sets the default pickup delay.
                let x =
                    (self.world.random.next_float() - self.world.random.next_float()) as f64 * 0.1;
                let y = self.world.random.next_float() as f64 * 0.05;
                let z =
                    (self.world.random.next_float() - self.world.random.next_float()) as f64 * 0.1;
                if let Some((id, _)) = self.spawn_item_own(
                    ItemStack {
                        count: 1,
                        ..stack.clone()
                    },
                    [feet[0], feet[1] + 1.0, feet[2]],
                    10,
                ) && let Some(e) = self.dropped_item_mut(id)
                {
                    e.velocity = e.velocity.add_vector(Vec3::new(x, y, z));
                }
            }
        }
    }
}
