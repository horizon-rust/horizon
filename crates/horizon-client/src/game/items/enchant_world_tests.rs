//! Hand-written enchantment definitions loaded through a world's pack stack.
use super::{Game, native_entity_refs::tests::with_game, sculk::TEST_POSTED_EVENTS};
use horizon_client::{
    chunk::Chunk,
    items::ItemStack,
    mobs::Who,
    motion::PlayerMotion,
    particles::ParticleType,
    projectiles::{Projectile, ProjectileKind},
};
use horizon_core::{geometry::Vec3, position::ChunkPos};
use serde_json::{Value, json};
use std::{fs, sync::Arc};

fn with_pack(effects: Value, run: impl FnOnce(&mut Game<'_>)) {
    with_game(|game| {
        let root = tempfile::tempdir().unwrap();
        let pack = root.path().join("datapacks/effects");
        let data = pack.join("data/fixture");
        for folder in ["enchantment", "function", "worldgen/block_state_provider"] {
            fs::create_dir_all(data.join(folder)).unwrap();
        }
        fs::write(
            pack.join("pack.mcmeta"),
            r#"{"pack":{"description":"test effects"}}"#,
        )
        .unwrap();
        fs::write(
            root.path().join("datapacks.json"),
            r#"{"enabled":["file/effects"],"disabled":[]}"#,
        )
        .unwrap();
        fs::write(
            data.join("worldgen/block_state_provider/log.json"),
            r#"{"id":"minecraft:oak_log"}"#,
        )
        .unwrap();
        fs::write(
            data.join("function/mark.mcfunction"),
            "execute if entity @s[type=minecraft:zombie] run setblock ~1 ~ ~ minecraft:gold_block\n\
             execute if entity @s[type=minecraft:arrow] run setblock ~1 ~ ~ minecraft:iron_block\n",
        )
        .unwrap();
        fs::write(
            data.join("function/obstacle.mcfunction"),
            "kill @e[type=minecraft:armor_stand,tag=earlier]\nsummon minecraft:oak_boat ~2 ~ ~\n",
        )
        .unwrap();
        fs::write(
            data.join("function/replace_hand.mcfunction"),
            "item replace entity @p weapon.mainhand with minecraft:diamond 3\n",
        )
        .unwrap();
        let definition = json!({
            "description":"test", "supported_items":["minecraft:iron_boots","minecraft:bow"],
            "weight":1, "max_level":1, "anvil_cost":1, "slots":["feet","mainhand"],
            "min_cost":{"base":1,"per_level_above_first":0},
            "max_cost":{"base":1,"per_level_above_first":0},
            "effects":effects,
        });
        fs::write(
            data.join("enchantment/world.json"),
            serde_json::to_vec(&definition).unwrap(),
        )
        .unwrap();
        game.world_root = root.path().to_owned();
        game.build_registries();
        game.set_allow_commands(true);
        let stack = game.reload_datapacks(false, &[]).unwrap();
        let resources = game.options.resources.clone();
        game.world_tables = game
            .stage_world_tables(&stack, false, &resources)
            .unwrap()
            .0;
        assert!(game.stations().enchantments.get("fixture:world").is_some());
        assert!(game.fns.store.functions.contains_key("fixture:mark"));
        game.world
            .chunks
            .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
        game.block_ticks
            .add_empty_chunk(ChunkPos::new(0, 0))
            .unwrap();
        game.player = Some(PlayerMotion::new(game.motion, Vec3::new(3.5, 65.0, 3.5)).unwrap());
        run(game);
    });
}

fn enchanted(item: &str) -> ItemStack {
    let mut stack = ItemStack::new(item, 1);
    stack.data_mut().enchantments = vec![("fixture:world".into(), 1)];
    stack
}

#[test]
#[ignore = "daily"]
fn inverted_location_checks_the_block_below_the_wearer() {
    with_pack(
        json!({"location_changed":[{
            "requirements":{"type":"minecraft:inverted","term":{
                "type":"minecraft:location_check","offsetY":-1,
                "predicate":{"block":{"blocks":"minecraft:stone"}}
            }},
            "effect":{"type":"replace_block","offset":[0,-1,0],"block_state":"fixture:log"}
        }]}),
        |game| {
            game.armor[3] = Some(enchanted("minecraft:iron_boots"));
            assert!(game.run_command("setblock 3 64 3 stone"));
            game.location_changed_effects([3.5, 65.0, 3.5], false, true);
            assert!(game.run_command("execute if block 3 64 3 stone"));
            assert!(game.run_command("setblock 3 64 3 dirt"));
            game.location_changed_effects([3.5, 65.0, 3.5], false, true);
            assert!(game.run_command("execute if block 3 64 3 oak_log"));
        },
    );
}

#[test]
#[ignore = "daily"]
fn location_effects_update_one_block_and_post_only_successful_changes() {
    with_pack(
        json!({"location_changed":[{"effect":{"type":"all_of","effects":[
            {"type":"replace_block","offset":[0,-1,0],"predicate":{"type":"matching_blocks","blocks":"stone"},
             "block_state":"fixture:log","trigger_game_event":"block_place"},
            {"type":"set_block_properties","offset":[0,-1,0],"properties":{"axis":"x","unknown":"x"},
             "trigger_game_event":"block_change"}
        ]}}]}),
        |game| {
            assert!(game.run_command("setblock 3 64 3 stone"));
            game.armor[3] = Some(enchanted("minecraft:iron_boots"));
            TEST_POSTED_EVENTS.with(|e| *e.borrow_mut() = Some(Vec::new()));
            // Newly equipped in the same cell, then a repeat with a failed predicate
            // and a no-op property change.
            for force in [false, true] {
                game.location_changed_effects([3.5, 65.0, 3.5], false, force);
            }
            let events = TEST_POSTED_EVENTS.with(|e| e.borrow_mut().take().unwrap());
            assert!(game.run_command("execute if block 3 64 3 oak_log[axis=x]"));
            let at = [3.5, 64.5, 3.5];
            assert_eq!(
                events,
                vec![
                    ("minecraft:block_place", at, Some(Who::Player)),
                    ("minecraft:block_change", at, Some(Who::Player)),
                ]
            );
        },
    );
}

#[test]
#[ignore = "daily"]
fn tick_function_runs_as_the_wearer_at_its_feet_and_restores_permissions() {
    with_pack(
        json!({"tick":[{"effect":{"type":"run_function","function":"fixture:mark"}}]}),
        |game| {
            assert!(game.run_command("difficulty normal"));
            assert!(game.run_command(r#"summon zombie 8.5 65 8.5 {NoAI:1b,NoGravity:1b,PersistenceRequired:1b,equipment:{feet:{id:"minecraft:iron_boots",components:{"minecraft:enchantments":{"fixture:world":1}}}}}"#));
            game.chat_capture = Some(Vec::new());
            game.fns.permission = Some(0);
            let permission = game.ui.registries.permission;
            game.tick_creatures().unwrap();
            assert_eq!(game.fns.permission, Some(0));
            assert_eq!(game.ui.registries.permission, permission);
            assert!(game.chat_capture.take().unwrap().is_empty());
            assert!(game.run_command("execute if block 9 65 8 gold_block"));
            assert!(game.run_command("execute if block 4 65 3 air"));
        },
    );
}

#[test]
#[ignore = "daily"]
fn stand_moves_after_a_tick_function_removes_an_earlier_stand_and_summons_a_boat() {
    with_pack(
        json!({"tick":[{"effect":{"type":"run_function","function":"fixture:obstacle"}}]}),
        |game| {
            assert!(game.run_command("forceload add 0 0"));
            // The first stand travels against an empty obstacle grid.
            assert!(game.run_command(r#"summon armor_stand 2.5 65 2.5 {Tags:["earlier"]}"#));
            assert!(game.run_command("summon armor_stand 8.5 65 8.5"));
            let second = &mut game.armor_stands[1];
            let id = second.id;
            second.equipment[horizon_items::equipment::FEET] =
                Some(enchanted("minecraft:iron_boots"));
            second.velocity = Vec3::new(3.0, 0.0, 0.0);
            game.tick_armor_stands().unwrap();
            assert_eq!(game.armor_stands.len(), 1);
            let stand = &game.armor_stands[0];
            assert_eq!(stand.id, id);
            assert_eq!(game.boats.len(), 1);
            // The stand moved, but stopped against the new boat at x=10.5.
            assert!(stand.position.x > 8.5 && stand.position.x < 10.5);
        },
    );
}

#[test]
#[ignore = "daily"]
fn arrow_hit_uses_the_projectile_and_its_incoming_motion_at_the_hit() {
    with_pack(
        json!({"hit_block":[{"effect":{"type":"all_of","effects":[
            {"type":"run_function","function":"fixture:mark"},
            {"type":"replace_block","block_state":{"id":"minecraft:decorated_pot"}},
            {"type":"spawn_particles","particle":{"type":"flame"},
             "horizontal_position":{"type":"entity_position","offset":0.125},
             "vertical_position":{"type":"entity_position"},
             "horizontal_velocity":{"base":0.125},
             "vertical_velocity":{"movement_scale":-0.5},"speed":2}
        ]}}]}),
        |game| {
            assert!(game.run_command("gamemode survival"));
            // The default already allows the hit. Setting it again fails with commands.gamerule.not_set.
            assert!(
                game.ui
                    .rules
                    .bool_at(horizon_client::gamerules::vanilla::PROJECTILES_CAN_BREAK_BLOCKS)
            );
            assert!(game.run_command("setblock 5 64 5 stone"));
            let mut arrow = Projectile::new(
                ProjectileKind::Arrow {
                    base_damage: 2.0,
                    critical: false,
                    effect: None,
                },
                Vec3::new(5.5, 65.25, 5.5),
                Some(Who::Player),
            );
            arrow.velocity = Vec3::new(0.0, -0.5, 0.0);
            arrow.arrow.as_mut().unwrap().fired_from_weapon = Some(enchanted("minecraft:bow"));
            game.add_projectile(arrow);
            game.particles.created_requests = Some(Vec::new());
            game.tick_projectiles_now().unwrap();
            let flames: Vec<_> = game
                .particles
                .created_requests
                .take()
                .unwrap()
                .into_iter()
                .filter(|(p, _, _)| p.ty == ParticleType::Flame)
                .collect();
            assert!(game.run_command("execute if block 6 64 5 iron_block"));
            // The arrow struck stone, so it must not shatter the replacement.
            assert!(game.run_command("execute if block 5 64 5 decorated_pot"));
            assert_eq!(flames.len(), 1);
            assert_eq!(flames[0].1, [5.625, 65.0 - f64::from(1.0e-5_f32), 5.625]);
            assert_eq!(flames[0].2, [0.25, 0.5, 0.25]);
        },
    );
}

#[test]
#[ignore = "daily"]
fn projectile_spawned_block_event_keeps_the_arrow_and_shooter() {
    use horizon_client::containers::BlockEntity;
    use horizon_client_core::who::EventSource;
    with_pack(
        json!({"projectile_spawned":[{"effect":{
            "type":"replace_block","offset":[-1,-1,0],
            "block_state":{"id":"minecraft:gold_block"},"trigger_game_event":"block_place"
        }}]}),
        |game| {
            game.sculk_prepare();
            let sensor = game
                .pack
                .assets
                .registry
                .default_state("minecraft:sculk_sensor")
                .unwrap();
            game.world.set(1, 64, 1, sensor).unwrap();
            game.sculk_sync_index();
            let mut arrow = Projectile::new(
                ProjectileKind::Arrow {
                    base_damage: 2.0,
                    critical: false,
                    effect: None,
                },
                Vec3::new(6.5, 65.0, 1.5),
                Some(Who::Player),
            );
            arrow.arrow.as_mut().unwrap().fired_from_weapon = Some(enchanted("minecraft:bow"));
            let id = game.spawn_projectile(arrow, &ItemStack::new("minecraft:arrow", 1));
            assert!(game.run_command("execute if block 5 64 1 gold_block"));
            let Some(BlockEntity::Sculk(sensor)) = game.world.block_entities.get(&(1, 64, 1))
            else {
                panic!("sensor missing");
            };
            let (heard, _) = sensor.vibration.selector.current.unwrap();
            assert_eq!(heard.event, "minecraft:block_place");
            assert_eq!(heard.source, Some(EventSource::Entity(id)));
            assert_eq!(heard.owner, Some(Who::Player));
        },
    );
}

#[test]
#[ignore = "daily"]
fn survival_throws_leave_a_launch_functions_replacement_stack_intact() {
    with_pack(
        json!({"projectile_spawned":[{"effect":{"type":"run_function","function":"fixture:replace_hand"}}]}),
        |game| {
            assert!(game.run_command("gamemode survival"));
            for item in [
                "minecraft:snowball",
                "minecraft:egg",
                "minecraft:ender_pearl",
                "minecraft:wind_charge",
            ] {
                let stack = enchanted(item);
                *game.held_mut() = Some(stack.clone());
                assert!(game.throw_item(&stack).unwrap());
                assert_eq!(
                    game.held(),
                    Some(&ItemStack::new("minecraft:diamond", 3)),
                    "{item}"
                );
            }
        },
    );
}

#[test]
#[ignore = "daily"]
fn thrown_and_dispensed_tridents_emit_one_particle_at_launch() {
    with_pack(
        json!({"projectile_spawned":[{"effect":{
            "type":"spawn_particles","particle":{"type":"flame"},
            "horizontal_position":{"type":"entity_position"},
            "vertical_position":{"type":"entity_position"},
            "horizontal_velocity":{"base":0.0},
            "vertical_velocity":{"base":0.0},"speed":0.0
        }}]}),
        |game| {
            let stack = enchanted("minecraft:trident");
            *game.held_mut() = Some(stack.clone());
            game.particles.created_requests = Some(Vec::new());
            game.release_trident(10);
            game.shoot_trident_item(
                Vec3::new(5.5, 65.5, 5.5),
                [1.0, 0.0, 0.0],
                &stack,
                2.5,
                0.0,
                None,
            );
            let flames: Vec<_> = game
                .particles
                .created_requests
                .take()
                .unwrap()
                .into_iter()
                .filter_map(|(p, at, _)| (p.ty == ParticleType::Flame).then_some(at))
                .collect();
            assert_eq!(game.tridents.len(), 2);
            let start = game.tridents[0].position;
            assert_eq!(flames, [[start.x, start.y, start.z], [5.5, 65.5, 5.5]]);
        },
    );
}

#[test]
#[ignore = "daily"]
fn bow_hooks_identify_the_arrow_even_when_launch_summons_a_boat() {
    use std::sync::Mutex;
    struct Shots(Arc<Mutex<Vec<u32>>>);
    #[mod_api::__subscriptions]
    impl mod_api::Hooks for Shots {
        fn entity_shoot_bow(
            &self,
            _: &mut dyn mod_api::ServerHost,
            event: &mut mod_api::EntityShootBowEvent<'_>,
        ) {
            self.0.lock().unwrap().push(event.projectile);
        }
    }
    let heard = Arc::new(Mutex::new(Vec::new()));
    let mods = vec![mod_api::ModEntry::new(
        "shots",
        Box::new(Shots(heard.clone())),
    )]
    .into();
    mod_platform::testing::with_mods(mods, || {
        with_pack(
            json!({"projectile_spawned":[{"effect":{"type":"run_function","function":"fixture:obstacle"}}]}),
            |game| {
                game.creative = true;
                let bow = enchanted("minecraft:bow");
                *game.held_mut() = Some(bow.clone());
                game.release_bow(&bow, 20);
                let mut crossbow = enchanted("minecraft:crossbow");
                crossbow.data_mut().charged = vec![ItemStack::new("minecraft:arrow", 1)];
                *game.held_mut() = Some(crossbow.clone());
                assert!(game.use_crossbow(&crossbow));
                assert_eq!(game.boats.len(), 2);
                let arrows: Vec<_> = game.creatures.projectiles.iter().map(|p| p.id).collect();
                assert_eq!(arrows.len(), 2);
                assert_eq!(*heard.lock().unwrap(), arrows);
            },
        );
    });
}
