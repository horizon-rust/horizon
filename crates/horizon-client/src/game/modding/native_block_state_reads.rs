//! Block-state facts a mod reads without a position (light, friction, solid render, the
//! correct-tool rule) and a player's harvest rule: the game's own tables (`StateFacts`, the
//! world's `Items::correct_for_drops` as the dig reads it).
use super::Game;
use super::native_server::PlayerRead;
use horizon_client::items::ItemStack;
use horizon_world::registry::BlockStateId;
use mod_api::{LevelRef, PlayerRef};

impl Game<'_> {
    /// `BlockState.getLightEmission()`. None for an unknown state.
    pub(super) fn block_state_light_emission(&self, state: BlockStateId) -> Option<u8> {
        self.pack.assets.registry.state(state)?;
        Some(self.res.facts().get(state).emission)
    }
    /// `Block.getFriction()`. None for an unknown state.
    pub(super) fn block_state_friction(&self, state: BlockStateId) -> Option<f32> {
        self.pack.assets.registry.state(state)?;
        Some(self.res.facts().get(state).friction)
    }
    /// `BlockState.isSolidRender()`. None for an unknown state.
    pub(super) fn block_state_solid_render(&self, state: BlockStateId) -> Option<bool> {
        self.pack.assets.registry.state(state)?;
        Some(self.res.facts().get(state).solid_render)
    }
    /// `BlockTags.FIRE` (`minecraft:fire`, `minecraft:soul_fire`): the state's block is in the tag.
    /// None for an unknown state.
    pub(super) fn block_state_is_fire(&self, state: BlockStateId) -> Option<bool> {
        self.pack.assets.registry.state(state)?;
        let name = &self.res.facts().get(state).name;
        Some(self.items().block_in_tag("minecraft:fire", name))
    }
    /// `BlockState.isRedstoneConductor` for the state alone (without a level). None for an unknown
    /// state.
    pub(super) fn block_state_is_redstone_conductor(&self, state: BlockStateId) -> Option<bool> {
        self.pack.assets.registry.state(state)?;
        Some(
            self.res.behaviours().facts(state).flags
                & horizon_world::level::data::state_flags::CONDUCTOR
                != 0,
        )
    }
    /// `BlockState.requiresCorrectToolForDrops()`. None for an unknown state.
    pub(super) fn block_state_requires_correct_tool(&self, state: BlockStateId) -> Option<bool> {
        self.pack.assets.registry.state(state)?;
        Some(self.res.facts().get(state).requires_tool)
    }
    /// `ItemStack.isCorrectToolForDrops(state)`. None for an unknown state.
    pub(super) fn block_state_correct_tool_for_drops(
        &self,
        state: BlockStateId,
        stack: &ItemStack,
    ) -> Option<bool> {
        self.pack.assets.registry.state(state)?;
        let name = &self.res.facts().get(state).name;
        Some(self.items().correct_for_drops(Some(stack), name))
    }
    /// `Player.hasCorrectToolForDrops(state)` for the stack in the player's selected slot,
    /// without the mods' harvest hooks. None for an unknown state or an unavailable player.
    pub(super) fn player_has_correct_tool_for_drops(
        &self,
        player: PlayerRef,
        state: BlockStateId,
    ) -> Option<bool> {
        self.pack.assets.registry.state(state)?;
        // The selected hotbar stack (`Inventory.getSelectedItem`), never the acting hand: an
        // off-hand use leaves the player's tool rule as it was.
        let held = match self.player_read_both(player)? {
            PlayerRead::Acting { .. } => self.stack_in(self.selected),
            PlayerRead::Guest(guest) => guest.inventory.get(guest.selected)?.as_ref(),
        };
        let facts = self.res.facts().get(state);
        Some(
            self.items()
                .has_correct_tool_for_drops(held, facts.requires_tool, &facts.name),
        )
    }
    /// `BlockBehaviour.getDestroyProgress(state, player, level, pos)` for a supplied `state`,
    /// using the player's selected hotbar slot, effects, mining modifiers, and harvest /
    /// break-speed hooks. None for an unknown state, stale/unavailable/dead player, a level
    /// other than the active one, or a re-entrant call from inside a harvest or break-speed hook.
    pub(super) fn player_destroy_progress(
        &mut self,
        player: PlayerRef,
        level: LevelRef,
        pos: [i32; 3],
        state: BlockStateId,
    ) -> Option<f32> {
        if Game::in_destroy_progress_hook() {
            return None;
        }
        self.pack.assets.registry.state(state)?;
        if self.is_logical_server() {
            if !self.level_handle_current(level) || level.dimension() != self.dim.key() {
                return None;
            }
            let mut progress = None;
            self.native_as_player_handle(player, |game| {
                progress = Some(game.destroy_progress_for_state(pos, state));
            });
            return progress;
        }
        if !self.remote.as_ref().is_some_and(|r| r.logged_in)
            || !self.level_handle_current(level)
            || level.dimension() != self.native_level_key()
            || self.local_player()? != player
        {
            return None;
        }
        Some(self.destroy_progress_for_state(pos, state))
    }
}

#[cfg(test)]
mod tests {
    use super::super::native_guest_turn_tests::with_guests;
    use crate::game::api_values::TryIntoApi;
    use horizon_client::items::ItemStack;
    use mod_api::{BlockState, HostBlockStates};

    /// Each read answers from vanilla's tables for a block whose answer is known.
    #[test]
    #[ignore = "daily"]
    fn block_state_reads_answer_vanillas_facts_through_the_host() {
        with_guests(|game| {
            let registry = game.pack.assets.registry;
            let state = |name: &str| -> BlockState {
                registry
                    .default_state(name)
                    .unwrap()
                    .try_into_api()
                    .unwrap()
            };
            let (stone, obsidian, dirt) = (
                state("minecraft:stone"),
                state("minecraft:obsidian"),
                state("minecraft:dirt"),
            );
            let (glowstone, ice, glass) = (
                state("minecraft:glowstone"),
                state("minecraft:ice"),
                state("minecraft:glass"),
            );
            let facts = game.block_states();
            assert_eq!(facts.light_emission(glowstone), Some(15));
            assert_eq!(facts.light_emission(stone), Some(0));
            assert_eq!(facts.friction(ice), Some(0.98));
            assert_eq!(facts.friction(stone), Some(0.6));
            assert_eq!(facts.is_solid_render(stone), Some(true));
            assert_eq!(facts.is_solid_render(glass), Some(false));
            assert_eq!(facts.is_fire(state("minecraft:fire")), Some(true));
            assert_eq!(facts.is_fire(state("minecraft:soul_fire")), Some(true));
            assert_eq!(facts.is_fire(stone), Some(false));
            assert_eq!(facts.is_fire(state("minecraft:air")), Some(false));
            assert_eq!(facts.is_redstone_conductor(stone), Some(true));
            assert_eq!(facts.is_redstone_conductor(glass), Some(false));
            assert_eq!(
                facts.is_redstone_conductor(state("minecraft:air")),
                Some(false)
            );
            assert_eq!(facts.requires_correct_tool(obsidian), Some(true));
            assert_eq!(facts.requires_correct_tool(dirt), Some(false));
            // A wooden pickaxe mines stone's drops but not obsidian's (it needs diamond).
            let wooden = ItemStack::new("minecraft:wooden_pickaxe", 1)
                .try_into_api()
                .unwrap();
            assert_eq!(facts.is_correct_tool_for_drops(stone, &wooden), Some(true));
            assert_eq!(
                facts.is_correct_tool_for_drops(obsidian, &wooden),
                Some(false)
            );

            // Guest 12's hand: empty harvests dirt but not stone; a wooden pickaxe stone too.
            let player = game.player(12).unwrap();
            let hold = |game: &mut super::Game<'_>, stack: Option<ItemStack>| {
                game.lan
                    .as_mut()
                    .unwrap()
                    .hub
                    .update_guest(12, |guest| guest.inventory[guest.selected] = stack)
                    .unwrap();
            };
            hold(game, None);
            assert_eq!(player.has_correct_tool_for_drops(game, dirt), Some(true));
            assert_eq!(player.has_correct_tool_for_drops(game, stone), Some(false));
            hold(game, Some(ItemStack::new("minecraft:wooden_pickaxe", 1)));
            assert_eq!(player.has_correct_tool_for_drops(game, stone), Some(true));
            assert_eq!(
                player.has_correct_tool_for_drops(game, obsidian),
                Some(false)
            );
        });
    }

    /// The acting player's tool rule reads the selected slot even while the off hand acts
    /// (`Player.hasCorrectToolForDrops` asks `Inventory.getSelectedItem`).
    #[test]
    #[ignore = "daily"]
    fn the_acting_players_tool_rule_reads_the_selected_slot_during_an_off_hand_use() {
        super::super::native_entity_refs::tests::with_game(|game| {
            use horizon_client::motion::PlayerMotion;
            use horizon_core::geometry::Vec3;

            game.options.dedicated = Some(Vec::new());
            game.player = Some(PlayerMotion::new(game.motion, Vec3::new(4.5, 64.0, 4.5)).unwrap());
            game.lan_acting_uuid = Some(123);
            game.lan_acting_entity = Some(0);
            game.lan_acting_name = Some("Miner".into());
            game.lan_acting_permission = Some(0);
            game.inventory[game.selected] = Some(ItemStack::new("minecraft:wooden_pickaxe", 1));
            game.offhand = Some(ItemStack::new("minecraft:stick", 1));
            game.hand = crate::game::Hand::Off;
            let player = game.native_acting_player().unwrap();
            let stone: BlockState = game
                .pack
                .assets
                .registry
                .default_state("minecraft:stone")
                .unwrap()
                .try_into_api()
                .unwrap();
            assert_eq!(player.has_correct_tool_for_drops(game, stone), Some(true));
        });
    }

    /// Stone conducts redstone and glass doesn't, read at a position of the level.
    #[test]
    #[ignore = "daily"]
    fn a_level_handle_reads_whether_a_block_conducts_redstone() {
        super::super::native_entity_refs::tests::with_game(|game| {
            use horizon_client::chunk::Chunk;
            use std::sync::Arc;

            game.options.dedicated = Some(Vec::new());
            game.world
                .chunks
                .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
            let registry = game.pack.assets.registry;
            game.world
                .set(5, 64, 5, registry.default_state("minecraft:stone").unwrap())
                .unwrap();
            game.world
                .set(6, 64, 5, registry.default_state("minecraft:glass").unwrap())
                .unwrap();
            let level = game.level(game.dim.id()).unwrap();
            assert_eq!(level.is_redstone_conductor(game, [5, 64, 5]), Some(true));
            assert_eq!(level.is_redstone_conductor(game, [6, 64, 5]), Some(false));
            // A chunk the level doesn't hold has no block to read.
            assert_eq!(level.is_redstone_conductor(game, [500, 64, 5]), None);
        });
    }

    /// `PlayerRef::destroy_progress` matches digging that block for a supplied state, returns 0.0
    /// for unbreakable bedrock, differs between bare hand and pickaxe, ignores the offhand, and
    /// returns None for an unknown state or a dead player.
    #[test]
    #[ignore = "daily"]
    fn player_destroy_progress_matches_digging_for_supplied_state() {
        super::super::native_entity_refs::tests::with_game(|game| {
            use horizon_client::chunk::Chunk;
            use horizon_client::motion::PlayerMotion;
            use horizon_core::geometry::Vec3;
            use std::sync::Arc;

            game.options.dedicated = Some(Vec::new());
            game.world
                .chunks
                .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
            let mut body = PlayerMotion::new(game.motion, Vec3::new(4.5, 64.0, 4.5)).unwrap();
            body.ground.on_ground = true;
            game.player = Some(body);
            game.lan_acting_uuid = Some(123);
            game.lan_acting_entity = Some(0);
            game.lan_acting_name = Some("Miner".into());
            game.lan_acting_permission = Some(0);

            let registry = game.pack.assets.registry;
            let stone_id = registry.default_state("minecraft:stone").unwrap();
            let bedrock_id = registry.default_state("minecraft:bedrock").unwrap();
            let stone: BlockState = stone_id.try_into_api().unwrap();
            let bedrock: BlockState = bedrock_id.try_into_api().unwrap();
            let unknown = BlockState::from(mod_api::BlockStateRecord::new(stone.block(), u16::MAX));

            let stone_pos = [5, 64, 5];
            let air_pos = [6, 64, 5];
            game.world
                .set(stone_pos[0], stone_pos[1], stone_pos[2], stone_id)
                .unwrap();

            let level = game.level(game.dim.id()).unwrap();
            let player = game.native_acting_player().unwrap();

            // Iron pickaxe in selected slot (stick in offhand while offhand acts: selected slot wins).
            game.inventory[game.selected] = Some(ItemStack::new("minecraft:iron_pickaxe", 1));
            game.offhand = Some(ItemStack::new("minecraft:stick", 1));
            game.hand = crate::game::Hand::Off;

            let dig_progress = game.destroy_progress(stone_pos);
            let query_progress = player
                .destroy_progress(game, level, air_pos, stone)
                .expect("valid query");
            assert_eq!(query_progress, dig_progress);
            assert!(query_progress > 0.0);

            // Unbreakable state (bedrock) returns 0.0.
            assert_eq!(
                player.destroy_progress(game, level, air_pos, bedrock),
                Some(0.0)
            );

            // Bare hand differs from pickaxe on stone.
            game.inventory[game.selected] = None;
            let hand_progress = player
                .destroy_progress(game, level, air_pos, stone)
                .expect("bare hand query");
            assert!(hand_progress > 0.0);
            assert!(hand_progress < query_progress);

            // Unknown state returns None.
            assert_eq!(player.destroy_progress(game, level, air_pos, unknown), None);

            // Dead player returns None.
            game.player
                .as_mut()
                .unwrap()
                .set_health(0.0, false)
                .unwrap();
            assert_eq!(player.destroy_progress(game, level, air_pos, stone), None);
        });
    }

    /// Re-entrant `PlayerRef::destroy_progress` calls from inside `player_harvest_check` or
    /// `player_break_speed` return `None` instead of recursing without bound.
    #[test]
    #[ignore = "daily"]
    fn player_destroy_progress_from_inside_hooks_returns_none() {
        use std::sync::{Arc, Mutex};

        struct ReentrantProbe {
            state: BlockState,
            answers: Arc<Mutex<Vec<(&'static str, Option<f32>)>>>,
        }

        #[mod_api::__subscriptions]
        impl mod_api::Hooks for ReentrantProbe {
            fn player_harvest_check(
                &self,
                host: mod_api::HostSide<'_>,
                event: &mut mod_api::PlayerHarvestCheckEvent,
            ) {
                if let mod_api::HostSide::Server(host) = host {
                    let player = host.players().acting_player().unwrap();
                    let level = player.level(host).unwrap();
                    let ans = player.destroy_progress(host, level, event.pos, self.state);
                    self.answers.lock().unwrap().push(("harvest_check", ans));
                }
            }
            fn player_break_speed(
                &self,
                host: mod_api::HostSide<'_>,
                event: &mut mod_api::PlayerBreakSpeedEvent,
            ) -> mod_api::Flow {
                if let mod_api::HostSide::Server(host) = host {
                    let player = host.players().acting_player().unwrap();
                    let level = player.level(host).unwrap();
                    let ans = player.destroy_progress(host, level, event.pos, self.state);
                    self.answers.lock().unwrap().push(("break_speed", ans));
                }
                mod_api::Flow::Continue
            }
        }

        super::super::native_entity_refs::tests::with_game(|game| {
            use horizon_client::motion::PlayerMotion;
            use horizon_core::geometry::Vec3;

            game.options.dedicated = Some(Vec::new());
            let mut body = PlayerMotion::new(game.motion, Vec3::new(4.5, 64.0, 4.5)).unwrap();
            body.ground.on_ground = true;
            game.player = Some(body);
            game.lan_acting_uuid = Some(123);
            game.lan_acting_entity = Some(0);
            game.lan_acting_name = Some("Miner".into());
            game.lan_acting_permission = Some(0);
            game.inventory[game.selected] = Some(ItemStack::new("minecraft:iron_pickaxe", 1));

            let stone: BlockState = game
                .pack
                .assets
                .registry
                .default_state("minecraft:stone")
                .unwrap()
                .try_into_api()
                .unwrap();
            let level = game.level(game.dim.id()).unwrap();
            let player = game.native_acting_player().unwrap();

            let answers = Arc::new(Mutex::new(Vec::new()));
            let mods: mod_api::Mods = vec![mod_api::ModEntry::new(
                "reentrant-probe",
                Box::new(ReentrantProbe {
                    state: stone,
                    answers: answers.clone(),
                }),
            )]
            .into();
            mod_platform::testing::with_mods(mods, || {
                let outer = player.destroy_progress(game, level, [5, 64, 5], stone);
                assert!(outer.is_some_and(|p| p > 0.0));
            });

            let seen = answers.lock().unwrap();
            assert_eq!(
                seen.as_slice(),
                &[("harvest_check", None), ("break_speed", None)]
            );
        });
    }
}
