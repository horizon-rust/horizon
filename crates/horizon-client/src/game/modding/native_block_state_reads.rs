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
    /// `BlockState.getLightDampening()`. None for an unknown state.
    pub(super) fn block_state_light_dampening(&self, state: BlockStateId) -> Option<u8> {
        self.pack.assets.registry.state(state)?;
        Some(self.res.facts().get(state).dampening)
    }
    /// `BlockState.isSuffocating` for the state alone (without a level position). None for an
    /// unknown state or when the answer depends on a position or block entity.
    pub(super) fn block_state_is_suffocating(&self, state: BlockStateId) -> Option<bool> {
        self.pack.assets.registry.state(state)?;
        self.mob_suffocation().constant(state)
    }
    /// `BlockState.isValidSpawn` for `state` and `entity_type`. None for an unknown state or an
    /// entity type with no spawn species.
    pub(super) fn block_state_is_valid_spawn(
        &self,
        state: BlockStateId,
        entity_type: &str,
    ) -> Option<bool> {
        self.pack.assets.registry.state(state)?;
        let species = horizon_client::mobs::spawn_rules::species_of_vanilla_id(entity_type)
            .or_else(|| self.res.mob_types().get(entity_type).map(|t| t.species))?;
        Some(horizon_client::mobs::spawn_rules::is_valid_spawn_on(
            species,
            self.res.facts(),
            self.res.mob_data(),
            state,
        ))
    }
    /// `BlockState.isSuffocating(level, pos)` for a supplied `state` at `pos` (which need not
    /// be the block stored there). Reads active and parked server levels and the client's
    /// current or viewed level, never loads chunks. None for an unloaded or out-of-height
    /// position, a stale handle, an unknown state, or a collision query error.
    pub(super) fn level_state_is_suffocating(
        &self,
        level: LevelRef,
        state: BlockStateId,
        pos: [i32; 3],
    ) -> Option<bool> {
        self.pack.assets.registry.state(state)?;
        let world = self.native_level_view_world(level)?;
        if !world.is_loaded_at(pos[0], pos[1], pos[2]) {
            return None;
        }
        let suffocation = self.mob_suffocation();
        let mut scene = horizon_client::collisions::SceneCollisions {
            world,
            binding: suffocation.collisions(),
            subject: None,
        };
        suffocation.is_suffocating(&mut scene, state, pos).ok()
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

            // Light dampening: stone 15, water and leaves 1, glass and air 0.
            let water = state("minecraft:water");
            let leaves = state("minecraft:oak_leaves");
            let air = state("minecraft:air");
            assert_eq!(facts.light_dampening(stone), Some(15));
            assert_eq!(facts.light_dampening(water), Some(1));
            assert_eq!(facts.light_dampening(leaves), Some(1));
            assert_eq!(facts.light_dampening(glass), Some(0));
            assert_eq!(facts.light_dampening(air), Some(0));

            // Constant suffocation: stone and mud yes, glass/leaves/moving piston no,
            // shulker box needs a position so None.
            let mud = state("minecraft:mud");
            let moving_piston = state("minecraft:moving_piston");
            let shulker = state("minecraft:shulker_box");
            let piston_retracted = state("minecraft:piston");
            assert_eq!(facts.is_suffocating(stone), Some(true));
            assert_eq!(facts.is_suffocating(mud), Some(true));
            assert_eq!(facts.is_suffocating(glass), Some(false));
            assert_eq!(facts.is_suffocating(leaves), Some(false));
            assert_eq!(facts.is_suffocating(moving_piston), Some(false));
            assert_eq!(facts.is_suffocating(piston_retracted), Some(true));
            assert_eq!(facts.is_suffocating(shulker), None);

            // Spawn validity: stone yes, slab/glowstone no, leaves for ocelot/parrot,
            // ice for polar bear, magma for fire-immune mobs, non-mob entity None.
            let slab = state("minecraft:stone_slab");
            let magma = state("minecraft:magma_block");
            assert_eq!(facts.is_valid_spawn(stone, "minecraft:zombie"), Some(true));
            assert_eq!(facts.is_valid_spawn(slab, "minecraft:zombie"), Some(false));
            assert_eq!(
                facts.is_valid_spawn(glowstone, "minecraft:zombie"),
                Some(false)
            );
            assert_eq!(facts.is_valid_spawn(leaves, "minecraft:ocelot"), Some(true));
            assert_eq!(facts.is_valid_spawn(leaves, "minecraft:parrot"), Some(true));
            assert_eq!(
                facts.is_valid_spawn(leaves, "minecraft:zombie"),
                Some(false)
            );
            assert_eq!(
                facts.is_valid_spawn(ice, "minecraft:polar_bear"),
                Some(true)
            );
            assert_eq!(facts.is_valid_spawn(ice, "minecraft:zombie"), Some(false));
            assert_eq!(facts.is_valid_spawn(magma, "minecraft:blaze"), Some(true));
            assert_eq!(facts.is_valid_spawn(magma, "minecraft:zombie"), Some(false));
            assert_eq!(facts.is_valid_spawn(stone, "minecraft:arrow"), None);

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

            // `LevelRef::state_is_suffocating`: tests a supplied state (not the stored block) at
            // a level position, consulting the shulker box block entity there when needed.
            use horizon_client::block_entity_anim::{Shulker, ShulkerStatus};
            let state = |name: &str| -> BlockState {
                registry
                    .default_state(name)
                    .unwrap()
                    .try_into_api()
                    .unwrap()
            };
            let stone = state("minecraft:stone");
            let glass = state("minecraft:glass");
            let shulker = state("minecraft:shulker_box");
            let pos = [7, 64, 5];

            // State-only read of a shulker box stays None (needs a position).
            assert_eq!(game.block_states().is_suffocating(shulker), None);

            // Supplied states over an air cell, without modifying the world.
            assert_eq!(level.state_is_suffocating(game, stone, pos), Some(true));
            assert_eq!(level.state_is_suffocating(game, glass, pos), Some(false));
            // No shulker block entity at `pos` counts as closed (`Blocks.shulkerBox`).
            assert_eq!(level.state_is_suffocating(game, shulker, pos), Some(true));

            // With a shulker box block entity at `pos`, only Closed suffocates; stone ignores it.
            for status in [
                ShulkerStatus::Closed,
                ShulkerStatus::Opening,
                ShulkerStatus::Opened,
                ShulkerStatus::Closing,
            ] {
                game.world.shulkers.insert(
                    pos,
                    Shulker {
                        status,
                        ..Default::default()
                    },
                );
                assert_eq!(
                    level.state_is_suffocating(game, shulker, pos),
                    Some(status == ShulkerStatus::Closed),
                );
                assert_eq!(level.state_is_suffocating(game, stone, pos), Some(true));
            }
            // Adjacent loaded cell with no shulker box block entity still counts as closed.
            assert_eq!(
                level.state_is_suffocating(game, shulker, [8, 64, 5]),
                Some(true)
            );
            // Unloaded chunk and out-of-height positions return None.
            assert_eq!(level.state_is_suffocating(game, stone, [500, 64, 5]), None);
            assert_eq!(level.state_is_suffocating(game, stone, [7, 1000, 5]), None);
        });
    }
}
