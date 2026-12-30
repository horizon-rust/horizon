//! Breeding completion: credit, partner cooldown and heart delivery.
use super::*;

impl Game<'_> {
    /// `Animal.finalizeSpawnChildFromBreeding` before the experience orb.
    pub(super) fn finalize_breeding(
        &mut self,
        parent: &Mob,
        partner: u32,
        child: Option<&Mob>,
        order: OrbOrder,
    ) {
        if let Some(cause) = breeding_credit(&mut self.love_cause, parent.id, partner) {
            let parent_view = self.mob_entity(parent);
            let partner_view = self
                .mobs
                .iter()
                .find(|m| m.id == partner)
                .map(|m| self.mob_entity(m))
                .unwrap_or_else(|| parent_view.clone());
            let child_view = child.map(|child| self.mob_entity(child));
            let who = cause.map_or(
                super::super::commands::Target::Player,
                super::super::commands::Target::Guest,
            );
            self.for_player(who, |g| {
                g.award_custom_stat("animals_bred", 1);
                g.trigger_bred(&parent_view, &partner_view, child_view.as_ref());
            });
        }
        if let Some(q) = self.mobs.iter_mut().find(|m| m.id == partner) {
            q.extra.age = 6000;
            q.extra.in_love = 0;
        }
        // TurtleBreedGoal overrides Animal's finalization and never broadcasts hearts.
        if order == OrbOrder::BeforeChild && parent.species() != Species::Turtle {
            self.mob_event_particles(parent.id, 18);
        }
    }
    /// `Rabbit.getBreedOffspring`: a fresh biome variant
    /// (`Rabbit.getRandomRabbitVariant`, from the level's random) one time in
    /// twenty, else a parent's colour by the breeding parent's own coin toss.
    /// Called before the child exists, where vanilla draws it; None for any
    /// other species.
    pub(super) fn bred_rabbit_variant(
        &mut self,
        parent: u32,
        p: &Mob,
        q: Option<&Mob>,
    ) -> Option<u8> {
        if p.species() != Species::Rabbit {
            return None;
        }
        let own = p.extra.variant;
        // `partner instanceof Rabbit`: a partner of another species draws no coin.
        let mate = q
            .filter(|q| q.species() == Species::Rabbit)
            .map(|q| q.extra.variant);
        let at = [p.position.x, p.position.y, p.position.z].map(|c| c.floor() as i32);
        let facts = self.biome_facts(at[0], at[1], at[2]);
        let fresh = horizon_client::mobs::rabbit::random_variant(
            facts.white_rabbit,
            facts.gold_rabbit,
            &mut self.world.random,
        );
        let Some(m) = self.mobs.iter_mut().find(|m| m.id == parent) else {
            return Some(own);
        };
        if m.random.next_int_bound(20).unwrap_or(1) == 0 {
            return Some(fresh);
        }
        // The coin is drawn only for a rabbit partner.
        Some(match mate {
            Some(mate) if m.random.next_boolean() => mate,
            _ => own,
        })
    }
    /// `Animal.finalizeSpawnChildFromBreeding`'s single experience orb, drawn
    /// from the breeding parent after the rule check.
    pub(super) fn award_breeding_experience(&mut self, parent: u32, at: [f64; 3]) {
        let mob_drops = self
            .ui
            .rules
            .bool_at(horizon_client::gamerules::vanilla::MOB_DROPS);
        if let Some(amount) = self
            .mobs
            .iter_mut()
            .find(|m| m.id == parent)
            .and_then(|m| horizon_client::mobs::breeding_experience(m, mob_drops))
        {
            self.add_orb(at, amount);
        }
    }
    pub(super) fn breeding_orb(
        &mut self,
        parent: u32,
        at: [f64; 3],
        experience: horizon_client::mobs::BreedExperience,
    ) {
        match experience {
            horizon_client::mobs::BreedExperience::Deferred => {
                self.award_breeding_experience(parent, at)
            }
            horizon_client::mobs::BreedExperience::Drawn(Some(amount)) => self.add_orb(at, amount),
            horizon_client::mobs::BreedExperience::Drawn(None) => {}
        }
    }
    /// Animal.spawnChildFromBreeding
    pub(super) fn breed(
        &mut self,
        parent: u32,
        partner: u32,
        equine: Option<Box<horizon_client::mobs::equine::Offspring>>,
        parent_variant: Option<bool>,
        wolf_voice: Option<u8>,
        experience: horizon_client::mobs::BreedExperience,
    ) -> Option<u32> {
        let p = self.mobs.iter().find(|m| m.id == parent).cloned()?;
        // BabyEntitySpawnEvent: not for an egg (turtle, frog, sniffer).
        if !matches!(
            p.species(),
            Species::Turtle | Species::Frog | Species::Sniffer
        ) && mod_api::__private::listened(mod_api::HookId::BabyEntitySpawn)
        {
            let mule = matches!(
                (
                    p.species(),
                    self.mobs
                        .iter()
                        .find(|m| m.id == partner)
                        .map(|m| m.species())
                ),
                (Species::Horse, Some(Species::Donkey)) | (Species::Donkey, Some(Species::Horse))
            );
            let kind = if mule {
                "minecraft:mule".to_owned()
            } else {
                super::super::native_hooks::mob_kind(&p)
            };
            let conn = self
                .love_cause
                .get(&parent)
                .or(self.love_cause.get(&partner))
                .copied();
            let player = conn.and_then(|c| self.killer_uuid(c));
            let player_entity_id = conn.and_then(|c| self.player_entity_id_by_connection(c));
            let mut cancel = false;
            self.native_baby_entity_spawn(
                parent,
                partner,
                player,
                player_entity_id,
                &kind,
                &mut cancel,
            );
            if cancel {
                breeding_credit(&mut self.love_cause, parent, partner);
                if let Some(q) = self.mobs.iter_mut().find(|m| m.id == partner) {
                    q.extra.age = 6000;
                    q.extra.in_love = 0;
                }
                return None;
            }
        }
        let q = self.mobs.iter().find(|m| m.id == partner).cloned();
        // Sniffer.spawnChildFromBreeding: an egg instead of a baby.
        if p.species() == Species::Sniffer {
            self.finalize_breeding(&p, partner, None, OrbOrder::BeforeChild);
            self.lay_sniffer_egg(&p);
            return None;
        }
        // TurtleBreedGoal.breed: the goal gave the mother her egg; only the
        // experience is left, and only with mob loot on.
        if matches!(p.species(), Species::Turtle | Species::Frog) {
            self.finalize_breeding(&p, partner, None, OrbOrder::BeforeChild);
            // One `new ExperienceOrb`, not split as `ExperienceOrb.award` does.
            self.award_breeding_experience(parent, [p.position.x, p.position.y, p.position.z]);
            return None;
        }
        let coin = if horizon_client::mobs::draws_parent_variant(p.species()) {
            match parent_variant {
                Some(choice) => choice,
                None => {
                    let parent = self.mobs.iter_mut().find(|m| m.id == parent)?;
                    parent.random.next_boolean()
                }
            }
        } else {
            // Other species either draw their own variants or do not need a coin.
            false
        };
        // The baby's variant; a rabbit draws its own (Rabbit.getBreedOffspring).
        let rabbit_variant = self.bred_rabbit_variant(parent, &p, q.as_ref());
        // Axolotl.getBreedOffspring: useRareVariant (one in 1200) makes it blue,
        // else either parent's variant. The draws come from the mother's random.
        let axolotl = if p.species() == Species::Axolotl {
            let other = q.as_ref().map_or(p.extra.variant, |q| q.extra.variant);
            self.mobs.iter_mut().find(|m| m.id == parent).map(|m| {
                if m.random.next_int_bound(1200).unwrap_or(1) == 0 {
                    // Axolotl.Variant.getRareSpawnVariant: the one blue, still a draw.
                    let _ = m.random.next_int_bound(1);
                    4
                } else if m.random.next_boolean() {
                    p.extra.variant
                } else {
                    other
                }
            })
        } else {
            None
        };
        // MushroomCow.getOffspringVariant, from the mother's random: the other
        // colour 1 time in 1024 when both parents share one, otherwise either
        // parent's colour by a coin flip.
        let mooshroom = if p.species() == Species::Mooshroom {
            let mate = q.as_ref().map_or(p.extra.variant, |q| q.extra.variant);
            let own = p.extra.variant;
            self.mobs.iter_mut().find(|m| m.id == parent).map(|m| {
                if own == mate && m.random.next_int_bound(1024).unwrap_or(1) == 0 {
                    if own == 1 { 0 } else { 1 }
                } else if m.random.next_boolean() {
                    own
                } else {
                    mate
                }
            })
        } else {
            None
        };
        // A horse and a donkey have a mule.
        let kind = match (p.species(), q.as_ref().map(|q| q.species())) {
            (Species::Horse, Some(Species::Donkey)) | (Species::Donkey, Some(Species::Horse)) => {
                "minecraft:mule".to_owned()
            }
            _ => p.kind.id.clone(),
        };
        // Animal.spawnChildFromBreeding: snapTo(this.position(), 0, 0) faces
        // the baby south without a level-random draw.
        let mut child = self.create_mob_reason(
            &kind,
            [p.position.x, p.position.y, p.position.z],
            true,
            SpawnSite::Raw,
            Some(0.0),
        )?;
        'offspring: {
            let child = &mut child;
            child.extra.age = -24000;
            // No Mob.finalizeSpawn either: no follow range bonus, right-handed.
            spawning::bred_offspring(child);
            // getBreedOffspring creates the baby without finalizeSpawn: it keeps
            // the default (`classic`) sound variant.
            child.extra.sound_variant = None;
            // Fox.getBreedOffspring runs no finalizeSpawn: nothing in the
            // baby fox's mouth.
            if p.species() == Species::Fox {
                child.extra.set_main_hand(None);
            }
            // Fox.FoxBreedGoal.breed: the baby trusts the players who fed its
            // parents into love.
            if p.species() == Species::Fox {
                let parent_cause = self
                    .love_cause
                    .get(&parent)
                    .copied()
                    .and_then(|conn| self.killer_uuid(conn));
                let partner_cause = self
                    .love_cause
                    .get(&partner)
                    .copied()
                    .and_then(|conn| self.killer_uuid(conn));
                horizon_client::mobs::fox::trust_breeders(
                    child,
                    parent_cause.map(horizon_client::lan::playerdata::uuid_ints),
                    partner_cause.map(horizon_client::lan::playerdata::uuid_ints),
                );
            }
            // Goat.getBreedOffspring: GoatAi.initMemories, then the baby
            // screams if the parent a coin toss picks does, or on a 2% roll.
            if p.species() == Species::Goat {
                child.extra.lost_horns = [false; 2];
                horizon_client::mobs::finalize::goat_init_memories(child, &mut self.world.random);
                let pick_parent = self.world.random.next_boolean();
                let parent_screams = if pick_parent {
                    p.extra.screaming
                } else {
                    q.as_ref().unwrap_or(&p).extra.screaming
                };
                child.extra.screaming = parent_screams || self.world.random.next_double() < 0.02;
            }
            // Inheritance was drawn synchronously in the breeding goal,
            // before the parent's later same-tick aiStep rolls.
            if let Some(o) = equine {
                horizon_client::mobs::equine::apply_offspring(child, &o);
                break 'offspring;
            }
            // Camel.getBreedOffspring creates a camel with default attributes.
            if horizon_client::mobs::camel::is_camel(p.species()) {
                break 'offspring;
            }
            if p.species() == Species::Cat {
                // Cat.getBreedOffspring.
                let other = q.as_ref().unwrap_or(&p);
                child.extra.variant = if coin {
                    p.extra.variant
                } else {
                    other.extra.variant
                };
                if p.extra.tame {
                    child.extra.tame = true;
                    child.extra.owner = p.extra.owner;
                    let mixed = dye_mix(
                        &self.loop_context,
                        world_recipes!(self),
                        &mut self.world.random,
                        p.extra.color,
                        other.extra.color,
                    );
                    child.extra.color = mixed;
                }
                break 'offspring;
            }
            if p.species() == Species::Wolf {
                // Wolf.getBreedOffspring: a parent's variant; tame parents
                // give a tame baby with their collar colours mixed.
                let other = q.as_ref().unwrap_or(&p);
                child.extra.variant = if coin {
                    p.extra.variant
                } else {
                    other.extra.variant
                };
                if p.extra.tame {
                    horizon_client::mobs::tame::set_tame(child, true);
                    child.extra.owner = p.extra.owner;
                    let mixed = dye_mix(
                        &self.loop_context,
                        world_recipes!(self),
                        &mut self.world.random,
                        p.extra.color,
                        other.extra.color,
                    );
                    child.extra.color = mixed;
                }
                child.extra.sound_variant = wolf_voice.or_else(|| self.bred_wolf_voice(parent));
                break 'offspring;
            }
            // Panda.getBreedOffspring: genes from both parents.
            if p.species() == Species::Panda {
                horizon_client::mobs::panda::inherit(child, &p, q.as_ref().unwrap_or(&p));
                break 'offspring;
            }
            // Axolotl.getBreedOffspring: the drawn variant, and the baby is persistent.
            if let Some(variant) = axolotl {
                child.extra.variant = variant;
                child.persistent = true;
                break 'offspring;
            }
            // Nautilus.getBreedOffspring: a tame parent's baby is tame too.
            if p.species() == Species::Nautilus && p.extra.tame {
                child.extra.tame = true;
                child.extra.owner = p.extra.owner;
                child.persistent = true;
            }
            // Offspring inherit a parent's variant (pigs/cows/chickens) or mixed wool.
            child.extra.variant = p.extra.variant;
            // Fox, Pig, Cow and Chicken.getBreedOffspring: either parent's variant.
            if horizon_client::mobs::draws_parent_variant(p.species())
                && p.species() != Species::Cat
                && !coin
            {
                child.extra.variant = q.as_ref().map_or(p.extra.variant, |q| q.extra.variant);
            }
            // The rabbit's own draw above.
            if let Some(variant) = rabbit_variant {
                horizon_client::mobs::rabbit::set_variant(child, variant);
            }
            if let Some(variant) = mooshroom {
                child.extra.variant = variant;
            }
            // Sheep.getBreedOffspring: the lamb's wool mixes both parents' dyes.
            if p.species() == Species::Sheep {
                let other = q.as_ref().unwrap_or(&p);
                let mixed = dye_mix(
                    &self.loop_context,
                    world_recipes!(self),
                    &mut self.world.random,
                    p.extra.color,
                    other.extra.color,
                );
                child.extra.color = mixed;
            }
        }
        let order = if horizon_client::mobs::orb_after_child(p.species()) {
            OrbOrder::AfterChild
        } else {
            OrbOrder::BeforeChild
        };
        self.finalize_breeding(&p, partner, Some(&child), order);
        let at = [p.position.x, p.position.y, p.position.z];
        match order {
            OrbOrder::AfterChild => {
                let joined = self.insert_spawned_mob(child);
                self.mob_event_particles(parent, 18);
                self.breeding_orb(parent, at, experience);
                joined
            }
            OrbOrder::BeforeChild => {
                self.breeding_orb(parent, at, experience);
                self.insert_spawned_mob(child)
            }
        }
    }
}

/// `Animal.finalizeSpawnChildFromBreeding`'s player: the one who fed the
/// parent, or else the one who fed the partner (`getLoveCause`). `Some(None)`
/// is the host, `Some(Some(conn))` a guest. Both animals are spent.
/// `DyeColor.getMixedColor`: the colour of the crafting recipe that mixes
/// the two dyes, else one of the two picked at random.
pub(super) fn dye_mix(
    context: &horizon_world::native_load_context::LoopContext,
    recipes: &Recipes,
    random: &mut impl RandomSource,
    a: u8,
    b: u8,
) -> u8 {
    if let Some(mixed) = dye_color_mix_in_recipes(context, recipes, a, b) {
        return mixed;
    }
    if random.next_boolean() { a } else { b }
}

/// `DyeColor.findColorMixInRecipes`: the dye colour a two-dye crafting recipe
/// makes, when its result carries a `minecraft:dye` component.
pub(super) fn dye_color_mix_in_recipes(
    context: &horizon_world::native_load_context::LoopContext,
    recipes: &Recipes,
    a: u8,
    b: u8,
) -> Option<u8> {
    recipes.dye_color_mix(context, a, b)
}

pub(super) fn breeding_credit(
    love_cause: &mut std::collections::HashMap<u32, Option<u32>>,
    parent: u32,
    partner: u32,
) -> Option<Option<u32>> {
    let from_parent = love_cause.remove(&parent);
    let from_partner = love_cause.remove(&partner);
    from_parent.or(from_partner)
}
