//! Named loot rolls from server mods. The old fishing-style call only supplied
//! the presence of THIS_ENTITY. The parameterized call captures the entity too.

use crate::game::{Game, api_values::TryIntoEngine, commands::terrain_cmds::loot_location_block};
use horizon_core::nbt::Tag;
use horizon_items::items::{ItemStack, LootTableRoll};
use horizon_world::loot::{LootEntity, LootPlace, with_native_loot_place};
use mod_api::{EntityRef, LevelRef, LootBlockEntity, LootRoll, StackWriteError};

impl Game<'_> {
    pub(in crate::game) fn level_roll_loot(
        &mut self,
        level: LevelRef,
        table: &str,
        origin: [f64; 3],
        tool: Option<&ItemStack>,
        entity: Option<EntityRef>,
    ) -> Option<Vec<ItemStack>> {
        if !self.level_in_place(level) || !self.items().has_loot_table(table) {
            return None;
        }
        if let Some(entity) = entity {
            self.native_entity_target(entity)?;
        }
        self.roll_level_table(
            table,
            self.loot_place_at(origin, None),
            None,
            LootTableRoll {
                held: tool,
                this_entity: entity.is_some(),
                ..Default::default()
            },
        )
    }

    pub(in crate::game) fn level_roll_loot_with(
        &mut self,
        level: LevelRef,
        table: &str,
        roll: &LootRoll,
    ) -> Result<Option<Vec<ItemStack>>, StackWriteError> {
        // The tool is nested in an API record. Apply the same checked conversion
        // as the generated boundary for the direct tool argument to roll_loot.
        let tool = roll.tool.try_into_engine(self.items())?;
        Ok(self.roll_with_params(level, table, roll, tool.as_ref()))
    }

    fn roll_with_params(
        &mut self,
        level: LevelRef,
        table: &str,
        roll: &LootRoll,
        tool: Option<&ItemStack>,
    ) -> Option<Vec<ItemStack>> {
        let luck = roll.luck.unwrap_or_default();
        if !self.level_in_place(level)
            || !self.items().has_loot_table(table)
            || !(-1024.0..=1024.0).contains(&luck)
            || roll
                .origin
                .is_some_and(|p| !p.into_iter().all(f64::is_finite))
            || roll.explosion_radius.is_some_and(|r| !r.is_finite())
        {
            return None;
        }
        let block = match roll.block_state {
            Some(state) => Some(
                self.pack
                    .assets
                    .registry
                    .state(state.try_into_engine(&()).ok()?)?,
            ),
            None => None,
        };
        let entity = match roll.entity {
            Some(handle) => Some(self.death_loot_entity(self.native_entity_target(handle)?)?),
            None => None,
        };
        let data = entity.as_ref().and_then(|_| self.server_loot.get());
        let matcher = |predicate: &serde_json::Value, entity: &LootEntity| {
            data.as_ref()
                .is_some_and(|data| data.entity_matches(predicate, Some(entity)))
        };
        // A location_check reads the level at ORIGIN, even when the roll
        // names a different (or no) BLOCK_STATE and BLOCK_ENTITY.
        let mut place = match roll.origin {
            Some(origin) => self.loot_place_at(origin, None),
            None => self.hit_place(None),
        };
        let mut world = place.clone();
        let at = roll.origin.map(|p| p.map(|x| x.floor() as i32));
        if let (Some(pos), Some(block)) = (at, &world.block)
            && let Some(tag) = self.loot_block_entity(pos, &block.name)
        {
            set_block_entity(&mut world, tag, self.mod_entity_components(pos));
        }
        if let Some(source) = &roll.block_entity {
            match source {
                LootBlockEntity::Loaded(handle) => {
                    let ((x, y, z), name) = self.native_block_entity_write_target(*handle)?;
                    let pos = [x, y, z];
                    if Some(pos) == at {
                        place.block_entity = Some(world.block_entity.clone()?);
                        place.block_entity_components = world.block_entity_components.clone();
                    } else {
                        set_block_entity(
                            &mut place,
                            self.loot_block_entity(pos, &name)?,
                            self.mod_entity_components(pos),
                        );
                    }
                }
                LootBlockEntity::Saved(data) => {
                    if data
                        .values()
                        .any(|tag| horizon_client::nbt_path::too_deep(tag, 1))
                    {
                        return None;
                    }
                    set_block_entity(&mut place, Tag::Compound(data.clone()), None);
                }
                _ => return None,
            }
        }
        self.roll_level_table(
            table,
            place,
            Some(&world),
            LootTableRoll {
                held: tool,
                this: entity.as_ref().map(|e| (e, &matcher as &_)),
                block,
                explosion_radius: roll.explosion_radius,
                luck,
                ..Default::default()
            },
        )
    }

    /// Keep the table's random sequence, stack splitter, global modifiers and
    /// exploration-map search identical for both entry points.
    fn roll_level_table(
        &mut self,
        table: &str,
        place: LootPlace,
        world: Option<&LootPlace>,
        roll: LootTableRoll<'_>,
    ) -> Option<Vec<ItemStack>> {
        let origin = place.origin;
        let items = world_items!(self);
        let chunks = &self.world.chunks;
        let registry = self.pack.assets.registry;
        let location = |condition: &serde_json::Value| {
            let world = world?;
            if let Some(pos) = origin
                && let Some(matches) = loot_location_block(
                    condition,
                    pos.map(|x| x.floor() as i32),
                    chunks,
                    registry,
                    items,
                )
            {
                return Some(matches);
            }
            Some(items.matches_loot_location(condition, world))
        };
        let roll = LootTableRoll {
            location: Some(&location),
            ..roll
        };
        let mut drops = with_native_loot_place(place, || match items.loot_sequence(table) {
            Some(sequence) => {
                let random = self.rand_sequences.get(&sequence, self.level.seed);
                items.roll_loot_table_with(table, roll, random)
            }
            None => items.roll_loot_table_with(table, roll, &mut self.world.random),
        })?;
        self.search_drop_maps(&mut drops, origin, false);
        Some(drops)
    }
}

fn set_block_entity(
    place: &mut LootPlace,
    tag: Tag,
    implicit: Option<horizon_core::nbt::Compound>,
) {
    place.block_entity_components = Some(Tag::Compound(
        crate::block_entity_item::collected_components(&tag),
    ));
    crate::game::api_values::add_implicit_components(&mut place.block_entity_components, implicit);
    place.block_entity = Some(tag);
}
