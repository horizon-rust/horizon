//! World-changing `EnchantmentEntityEffect`s shared by equipped items and projectiles.
use super::{Column, Game, commands::Target, level_flags};
use horizon_client::{
    block_transform, enchant::EffectContext, enchantment_particles, items::ItemStack, mobs::Who,
    particles::ParticleType, random_source, sculk,
};
use horizon_client_core::identifier::parse_identifier;
use horizon_core::{geometry::Vec3, nbt::Tag, position::BlockPos, random::EntityRandom};
use serde_json::Value;

pub(super) use horizon_gameplay::enchant_effects::{
    BlockHit, HitProjectile,
    location_and_repair::{affects_world, world_effect},
};

struct Wearer {
    on_ground: bool,
    riding: bool,
    tick: u32,
}

impl Game<'_> {
    pub(super) fn has_world_hit_effects(&self, weapon: &ItemStack) -> bool {
        weapon.all_enchantments().iter().any(|(id, _)| {
            self.stations()
                .enchantments
                .get(id)
                .is_some_and(|definition| {
                    definition.effects["minecraft:hit_block"]
                        .as_array()
                        .is_some_and(|entries| {
                            entries.iter().any(|entry| affects_world(&entry["effect"]))
                        })
                })
        })
    }

    pub(super) fn apply_worn_effects(&mut self, effects: Vec<(&Value, u32)>, target: Target) {
        if effects.is_empty() || self.remote.is_some() || self.options.execution_role.is_client() {
            return;
        }
        for (entry, level) in effects {
            let Some(at) = self.target_position(target) else {
                return;
            };
            let (who, wearer) = match target {
                Target::Player => {
                    let Some(p) = self.player.as_ref().filter(|p| !p.client_side) else {
                        return;
                    };
                    (
                        Who::Player,
                        Wearer {
                            on_ground: p.ground.on_ground,
                            riding: self.riding.is_some(),
                            tick: p.health.tick_count as u32,
                        },
                    )
                }
                Target::Mob(id) => {
                    let Some(m) = self.mob_by_id(id).filter(|m| !m.removed) else {
                        return;
                    };
                    (
                        Who::Mob(id),
                        Wearer {
                            on_ground: m.on_ground,
                            riding: m.extra.mount.is_some(),
                            tick: m.age.wrapping_add(1),
                        },
                    )
                }
                Target::Stand(id) => {
                    let Some(a) = self.armor_stands.iter().find(|a| a.id == id) else {
                        return;
                    };
                    (
                        Who::Mob(id),
                        Wearer {
                            on_ground: a.on_ground,
                            riding: a.vehicle.is_some(),
                            tick: a.age as u32,
                        },
                    )
                }
                _ => return,
            };
            let effect = &entry["effect"];
            let req = &entry["requirements"];
            if effect["type"] == "minecraft:replace_disk" {
                if super::enchant_effects::location_requirements(
                    req,
                    wearer.on_ground,
                    wearer.riding,
                ) {
                    self.replace_disk(effect, level, at, who);
                }
            } else if req.is_null()
                || self.worn_requirement(req, level, target, at, &wearer) == Some(true)
            {
                self.apply_world_effect(effect, target, at, None);
            }
        }
    }

    /// Keep a missing predicate context distinct from a failed check so an
    /// inversion cannot authorize an effect we could not evaluate.
    fn worn_requirement(
        &mut self,
        req: &Value,
        level: u32,
        target: Target,
        at: [f64; 3],
        wearer: &Wearer,
    ) -> Option<bool> {
        let kind = req["type"].as_str().or(req["condition"].as_str())?;
        match kind {
            "minecraft:all_of" | "minecraft:any_of" => {
                let all = kind == "minecraft:all_of";
                for term in req["terms"].as_array()? {
                    if self.worn_requirement(term, level, target, at, wearer)? != all {
                        return Some(!all);
                    }
                }
                return Some(all);
            }
            "minecraft:inverted" => {
                return Some(!self.worn_requirement(&req["term"], level, target, at, wearer)?);
            }
            "minecraft:entity_properties" if req["entity"] == "this" => {
                for (key, value) in req["predicate"].as_object()? {
                    let matches = match key.as_str() {
                        "minecraft:flags"
                            if value.as_object()?.keys().all(|k| k == "is_on_ground") =>
                        {
                            value
                                .get("is_on_ground")
                                .is_none_or(|v| v.as_bool() == Some(wearer.on_ground))
                        }
                        "minecraft:vehicle" if value.as_object()?.is_empty() => wearer.riding,
                        "minecraft:periodic_tick" => {
                            let period = u32::try_from(value.as_u64()?).ok()?;
                            period != 0 && wearer.tick.is_multiple_of(period)
                        }
                        "type" | "minecraft:entity_type" => true,
                        _ => return None,
                    };
                    if !matches {
                        return Some(false);
                    }
                }
            }
            "minecraft:random_chance" | "minecraft:location_check" => {}
            _ => return None,
        }
        let entity = self.target_type_cow(target);
        // LocationCheck tests the entire predicate at origin + offset. Capture
        // that cell and consume the offsets here so the loot evaluator neither
        // shifts the position twice nor rejects facts captured at the new origin.
        let mut at = at;
        let mut adjusted;
        let mut req = req;
        let place = if kind == "minecraft:location_check" {
            let axes = ["offsetX", "offsetY", "offsetZ"];
            if axes.iter().any(|key| req.get(*key).is_some()) {
                adjusted = req.clone();
                let fields = adjusted.as_object_mut()?;
                for (coord, key) in at.iter_mut().zip(axes) {
                    if let Some(offset) = fields.remove(key) {
                        *coord += f64::from(i32::try_from(offset.as_i64()?).ok()?);
                    }
                }
                req = &adjusted;
            }
            let place = self.loot_place_at(at, None);
            let predicate = &req["predicate"];
            if !predicate.is_null() {
                for (key, value) in predicate.as_object()? {
                    // The enchantment context resolves block and fluid tags only.
                    let available = match key.as_str() {
                        "position" | "dimension" => true,
                        "biomes" => {
                            place.biome.is_some()
                                && !value.as_str().is_some_and(|s| s.starts_with('#'))
                        }
                        "structures" => {
                            place.structures.is_some()
                                && !value.as_str().is_some_and(|s| s.starts_with('#'))
                        }
                        "block" => {
                            place.block.is_some()
                                && value.as_object()?.keys().all(|k| {
                                    matches!(k.as_str(), "blocks" | "state" | "properties")
                                })
                        }
                        "fluid" => place.fluid_captured && value["state"].is_null(),
                        "light" => place.light.is_some(),
                        "can_see_sky" => place.can_see_sky.is_some(),
                        "smokey" => place.smokey.is_some(),
                        _ => false,
                    };
                    if !available {
                        return None;
                    }
                }
            }
            Some(place)
        } else {
            None
        };
        let ctx = EffectContext {
            this: Some(&entity),
            origin: Some(at),
            items: Some(world_items!(self)),
            place: place.as_ref(),
            ..Default::default()
        };
        Some(
            world_stations!(self)
                .enchantments
                .condition(req, level, &ctx, &mut self.world.random),
        )
    }

    pub(super) fn apply_world_effect(
        &mut self,
        effect: &Value,
        target: Target,
        at: [f64; 3],
        motion: Option<Vec3>,
    ) {
        if self.remote.is_some() || self.options.execution_role.is_client() {
            return;
        }
        match effect["type"].as_str() {
            Some("minecraft:all_of") => {
                for child in effect["effects"].as_array().into_iter().flatten() {
                    self.apply_world_effect(child, target, at, motion);
                }
            }
            Some("minecraft:replace_block" | "minecraft:set_block_properties") => {
                self.enchantment_block(effect, target, at)
            }
            Some("minecraft:run_function") => {
                if let Some(id) = effect["function"].as_str().and_then(parse_identifier)
                    && self.target_position(target).is_some()
                {
                    self.run_enchantment_function(&id, target, at);
                }
            }
            Some("minecraft:spawn_particles") => {
                self.enchantment_particle(effect, target, at, motion)
            }
            _ => {}
        }
    }

    /// Allow a state provider to read the level while advancing the entity's
    /// own stream. Sampling cannot mutate the game, so the index stays valid.
    fn enchantment_sample<R>(
        &mut self,
        target: Target,
        sample: impl FnOnce(&Self, &mut EntityRandom, Vec3, [f32; 2]) -> Option<R>,
    ) -> Option<R> {
        match target {
            Target::Player => {
                let p = self.player.as_ref()?;
                let mut random = p.random.clone();
                let result = sample(
                    self,
                    &mut random,
                    self.known_player_movement(),
                    [p.dimensions.width, p.dimensions.height],
                );
                self.player.as_mut()?.random = random;
                result
            }
            Target::Mob(id) => {
                let index = self.mob_index.find(&self.mobs, id)?;
                let m = &self.mobs[index];
                let mut random = m.random.clone();
                let result = sample(self, &mut random, m.velocity, [m.width(), m.height()]);
                self.mobs[index].random = random;
                result
            }
            Target::Stand(id) => {
                let index = self.armor_stands.iter().position(|a| a.id == id)?;
                let stand = &self.armor_stands[index];
                let mut random = stand
                    .enchantment_random
                    .clone()
                    .unwrap_or_else(|| EntityRandom::own(random_source::entity()));
                let [width, height, _] = stand.dims();
                let result = sample(self, &mut random, stand.velocity, [width, height]);
                self.armor_stands
                    .update_quiet(index, |s| s.enchantment_random = Some(random));
                result
            }
            Target::Projectile(id) => {
                let list = &self.creatures.projectiles;
                let index = list.iter().position(|p| p.id == id)?;
                let p = &list[index];
                let mut random = p.random.0.clone();
                let result = sample(self, &mut random, p.velocity, [p.width(), p.height()]);
                self.creatures
                    .projectiles
                    .update(index, |p| p.random.0 = random);
                result
            }
            Target::Trident(id) => {
                let index = self.tridents.iter().position(|t| t.id == id)?;
                let trident = &self.tridents[index];
                let mut random = trident.random.clone();
                let [width, height, _] = trident.dims();
                let result = sample(self, &mut random, trident.velocity, [width, height]);
                self.tridents.update_quiet(index, |t| t.random = random);
                result
            }
            Target::Rocket(id) => {
                let index = self.rockets.iter().position(|r| r.id == id)?;
                let rocket = &self.rockets[index];
                let mut random = rocket.random.clone();
                let [width, height, _] = rocket.dims();
                let result = sample(self, &mut random, rocket.velocity, [width, height]);
                self.rockets.update_quiet(index, |r| r.random = random);
                result
            }
            _ => None,
        }
    }

    fn enchantment_block(&mut self, effect: &Value, target: Target, at: [f64; 3]) {
        let Some(pos) = block_transform::effect_position(effect, at) else {
            return;
        };
        let event = match effect.get("trigger_game_event") {
            Some(value) => {
                let Some(event) = value
                    .as_str()
                    .and_then(parse_identifier)
                    .as_deref()
                    .and_then(sculk::intern)
                else {
                    return;
                };
                Some(event)
            }
            None => None,
        };
        let Some(new) = self.enchantment_sample(target, |game, random, _, _| {
            let registry = &game.pack.assets.registry;
            let around = Column {
                game,
                world: &game.world,
                registry,
                pos,
            };
            // Inline states and simple providers need no registry walk.
            let named = |key: &str| {
                game.world_tables
                    .as_ref()?
                    .bound
                    .files
                    .entries("worldgen/block_state_provider")
                    .find_map(|(id, data)| (id == key).then_some(data))
            };
            let state = block_transform::enchantment_state(
                effect,
                game.items(),
                registry,
                named,
                &around,
                random,
            )?;
            registry.resolve(&state).ok()
        }) else {
            return;
        };
        // A block update can remove a projectile before the event is posted.
        let event = event.and_then(|id| self.enchantment_event_source(target).map(|ctx| (id, ctx)));
        let [x, y, z] = pos;
        let changed = self.with_level(|b, level, ticks| {
            b.set_block(
                level,
                ticks,
                BlockPos::new(x, y, z),
                new,
                level_flags::UPDATE_ALL,
            )
        });
        if self.process_level_events().is_err() || !changed {
            return;
        }
        if let Some((event, ctx)) = event {
            self.post_game_event(event, pos.map(|v| f64::from(v) + 0.5), ctx);
        }
    }

    /// Level.gameEvent(entity, event, pos) supplies the entity alone. For a
    /// projectile, the vibration records its shooter too.
    fn enchantment_event_source(&mut self, target: Target) -> Option<sculk::Context> {
        Some(match target {
            Target::Player => self.player_context(None),
            Target::Mob(id) => self.mob_context(id, None),
            Target::Stand(id) => self.entity_event_context(id, None),
            Target::Projectile(id) => {
                let p = self.creatures.projectiles.iter().find(|p| p.id == id)?;
                self.projectile_event_context(id, p.owner, p.guest)
            }
            Target::Rocket(id) => {
                let r = self.rockets.iter().find(|r| r.id == id)?;
                self.projectile_event_context(id, r.owner, r.guest)
            }
            Target::Trident(id) => {
                let t = self.tridents.iter().find(|t| t.id == id)?;
                let owner = t
                    .guest
                    .and_then(|conn| self.lan.as_ref()?.hub.guest(conn))
                    .map(|_| Who::Player)
                    .or_else(|| t.owner_uuid.and_then(|uuid| self.who_by_uuid(uuid)));
                self.projectile_event_context(id, owner, t.guest)
            }
            _ => return None,
        })
    }

    fn enchantment_particle(
        &mut self,
        effect: &Value,
        target: Target,
        at: [f64; 3],
        motion: Option<Vec3>,
    ) {
        if target == Target::Player && self.current_staff_vanished() {
            return;
        }
        let particle = &effect["particle"];
        let Some(ty) = particle["type"]
            .as_str()
            .and_then(parse_identifier)
            .as_deref()
            .and_then(ParticleType::from_name)
        else {
            return;
        };
        let Ok(Tag::Compound(mut opts)) = horizon_core::json_nbt::json_to_tag(particle) else {
            return;
        };
        opts.remove(&"type".into());
        let Some(spawn) = self.enchantment_sample(target, |_, random, v, dims| {
            enchantment_particles::sample(
                effect,
                at,
                motion.unwrap_or(v).components(),
                dims,
                random,
            )
        }) else {
            return;
        };
        let _ = self.send_typed_particles(
            ty,
            (!opts.is_empty()).then_some(opts),
            spawn,
            0,
            false,
            None,
        );
    }
}
