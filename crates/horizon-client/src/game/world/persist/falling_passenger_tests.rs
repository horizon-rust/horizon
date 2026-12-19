use crate::game::{Audio, Game, Options, Progress, Settings, load_resources};
use crate::game::execution_role;
use horizon_assets::resource_source::{ResourceRoot, ResourceSource};
use horizon_client::chunk::Chunk;
use horizon_client::motion::PlayerMotion;
use horizon_core::{geometry::Vec3, position::{BlockPos, ChunkPos}};
use std::{path::PathBuf, sync::Arc};

fn with_game(test: impl FnOnce(&mut Game<'_>)) {
    let root = PathBuf::from(std::env::var_os("HORIZON_TEST_RESOURCES").unwrap());
    let settings = Settings::default();
    let loaded = load_resources(
        ResourceRoot::directory(root.clone()),
        Vec::new(),
        None,
        &root,
        &settings,
        std::time::Instant::now(),
        false,
        execution_role::ExecutionRole::IntegratedServer,
        &Progress::new(),
        &mut |_, _| unreachable!(),
    )
    .unwrap();
    let mut options = Options::parse(std::iter::empty()).unwrap().unwrap();
    options.resources = root.clone();
    options.game_dir = Some(
        PathBuf::from(std::env::var_os("HORIZON_HOME").unwrap()).join(format!(
            "falling-passengers-{:?}",
            std::thread::current().id()
        )),
    );
    options.execution_role = crate::game::execution_role::ExecutionRole::IntegratedServer;
    let mut game = Game::new(
        &loaded.resources,
        loaded.pack,
        loaded.gui.unwrap(),
        options,
        settings,
        Audio::silent(&ResourceSource::directory(root.clone())),
        None,
    )
    .unwrap();
    game.build_registries();
    game.set_allow_commands(true);
    game.world
        .chunks
        .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
    game.block_ticks
        .add_empty_chunk(ChunkPos::new(0, 0))
        .unwrap();
    game.player = Some(PlayerMotion::new(game.motion, Vec3::new(2.5, 200.0, 2.5)).unwrap());
    game.creative = true;
    test(&mut game);
}

#[test]
#[ignore = "daily"]
fn summon_falling_block_loads_non_mob_passengers() {
    with_game(|game| {
        assert!(game.run_command(
            r#"summon minecraft:falling_block 4.5 200 4.5 {BlockState:{id:stone},Passengers:[{id:armor_stand,Health:0f,Passengers:[{id:falling_block,BlockState:{id:stone}}]}]}"#
        ));
        assert_eq!(game.falling.len(), 2, "both falling blocks should load");
        assert_eq!(game.armor_stands.len(), 1, "the armor stand should load");
        let root = game
            .falling
            .iter()
            .find(|falling| !game.persist.falling_vehicles.contains_key(&falling.id))
            .expect("the summoned falling block is the vehicle");
        let stand = &game.armor_stands[0];
        assert_eq!(
            stand.vehicle,
            Some(root.id),
            "the stand should ride the root"
        );
        let child = game
            .falling
            .iter()
            .find(|falling| game.persist.falling_vehicles.get(&falling.id) == Some(&stand.id))
            .expect("the nested falling block is the stand's passenger");
        assert_eq!(
            game.persist.falling_vehicles.get(&child.id),
            Some(&stand.id)
        );
    });
}

#[test]
#[ignore = "daily"]
fn mounted_falling_block_ticks_its_lifetime_and_expires() {
    with_game(|game| {
        assert!(game.run_command(
            r#"summon minecraft:falling_block 4.5 200 4.5 {BlockState:{id:stone},Passengers:[{id:falling_block,Time:600,BlockState:{id:gravel}}]}"#
        ));
        let (&child_id, _) = game
            .persist
            .falling_vehicles
            .iter()
            .find(|(child, _)| game.falling.iter().any(|falling| falling.id == **child))
            .expect("the nested falling block should be mounted");
        let child_index = game
            .falling
            .iter()
            .position(|falling| falling.id == child_id)
            .unwrap();
        game.tick_one_falling(child_index, &[]).unwrap();
        assert!(
            game.falling.iter().all(|falling| falling.id != child_id),
            "a mounted falling block at Time:600 should expire on its next tick"
        );
    });
}

#[test]
#[ignore = "daily"]
fn falling_block_passenger_stays_attached_to_any_loaded_vehicle() {
    with_game(|game| {
        assert!(game.run_command(
            r#"summon minecraft:tnt 4.5 200 4.5 {Fuse:100,Passengers:[{id:falling_block,BlockState:{id:gravel}}]}"#
        ));
        let (&child_id, &vehicle_id) = game
            .persist
            .falling_vehicles
            .iter()
            .find(|(child, vehicle)| {
                game.falling.iter().any(|falling| falling.id == **child)
                    && game.falling.iter().all(|falling| falling.id != **vehicle)
            })
            .expect("the falling block should retain its non-falling vehicle");
        let target = game.level_entity(vehicle_id as i32).unwrap();
        let at = game.target_position(target).unwrap();
        let bounds = game.local_passenger_vehicle_bounds(vehicle_id).unwrap();
        let expected = Vec3::new(at[0], bounds.max_position().y, at[2]);
        let child_index = game
            .falling
            .iter()
            .position(|falling| falling.id == child_id)
            .unwrap();
        let age = game.falling[child_index].age;
        game.tick_one_falling(child_index, &[]).unwrap();
        let child = game
            .falling
            .iter()
            .find(|falling| falling.id == child_id)
            .expect("the mounted child should remain present");
        assert_eq!(child.position, expected);
        assert_eq!(child.age, age + 1, "rideTick still advances the block age");
        assert_eq!(
            game.persist.falling_vehicles.get(&child_id),
            Some(&vehicle_id),
            "the passenger should remain linked to its TNT vehicle"
        );

        let moved_vehicle = Vec3::new(8.5, 210.0, 8.5);
        game.tnts
            .iter_mut()
            .find(|tnt| tnt.id == vehicle_id)
            .expect("the TNT vehicle should remain present")
            .position = moved_vehicle;
        let target = game.level_entity(vehicle_id as i32).unwrap();
        let at = game.target_position(target).unwrap();
        let bounds = game.local_passenger_vehicle_bounds(vehicle_id).unwrap();
        let moved_expected = Vec3::new(at[0], bounds.max_position().y, at[2]);

        game.tick_one_falling(child_index, &[]).unwrap();
        let child = game
            .falling
            .iter()
            .find(|falling| falling.id == child_id)
            .expect("the mounted child should stay present after its vehicle moves");
        assert_eq!(child.position, moved_expected);
        assert_eq!(child.age, age + 2, "each mounted tick advances the block age");
        assert_eq!(
            game.persist.falling_vehicles.get(&child_id),
            Some(&vehicle_id),
            "the moving vehicle should keep its passenger link"
        );
    });
}

#[test]
#[ignore = "daily"]
fn a_landed_root_outlives_its_stand_and_the_child_command_block_runs() {
    with_game(|game| {
        let stone = game
            .pack
            .assets
            .registry
            .default_state("minecraft:stone")
            .unwrap();
        let mut center = Chunk::empty(0, 0);
        center.lit = true;
        game.world.chunks.insert((0, 0), Arc::new(center));
        for x in -1..=1 {
            for z in -1..=1 {
                if x == 0 && z == 0 {
                    continue;
                }
                let mut chunk = Chunk::empty(x, z);
                chunk.lit = true;
                game.world.chunks.insert((x, z), Arc::new(chunk));
                game.block_ticks
                    .add_empty_chunk(ChunkPos::new(x, z))
                    .unwrap();
            }
        }
        game.load_ticking_neighbourhood(0, 0);
        assert!(game.run_command("forceload add 0 0"));
        game.update_chunk_tickets();
        assert!(crate::game::ticking_chunk(&game.world, 0, 0));
        assert!(game.tickets.levels().block_ticking(0, 0));
        game.world.set(4, 0, 4, stone).unwrap();
        game.world.set(5, 0, 4, stone).unwrap();
        assert!(game.run_command(
            r#"summon minecraft:falling_block 4.5 2 4.5 {BlockState:{id:command_block,properties:{facing:"up",conditional:"false"}},TileEntityData:{auto:1b,Command:"setblock 7 64 8 minecraft:diamond_block"},Passengers:[{id:armor_stand,Health:0f,Passengers:[{id:falling_block,BlockState:{id:repeating_command_block,properties:{facing:"up",conditional:"false"}},TileEntityData:{auto:1b,Command:"setblock 8 64 8 minecraft:gold_block"}}]}]}"#
        ));
        let root_id = game
            .falling
            .iter()
            .find(|falling| !game.persist.falling_vehicles.contains_key(&falling.id))
            .expect("the summoned root falling block is loaded")
            .id;
        let stand_id = game
            .armor_stands
            .first()
            .expect("the root's armor stand passenger is loaded")
            .id;
        let child_id = game
            .falling
            .iter()
            .find(|falling| game.persist.falling_vehicles.get(&falling.id) == Some(&stand_id))
            .expect("the nested falling block is loaded under the stand")
            .id;
        game.armor_stands
            .iter_mut()
            .find(|stand| stand.id == stand_id)
            .unwrap()
            .scale = 0.5;
        let stand_y = game
            .armor_stands
            .iter()
            .find(|stand| stand.id == stand_id)
            .unwrap()
            .position
            .y;
        let seat = game.falling_passenger_position(stand_id).unwrap().0;
        assert_eq!(
            seat.y - stand_y,
            f64::from(1.975_f32 * 0.5),
            "the falling passenger uses the scaled stand height"
        );

        // The root lands first. Its passenger remains until the stand's
        // deathTime expires, then the child falls and places its command block.
        for _ in 0..12 {
            game.world.game_time += 1;
            game.tick_world(true).unwrap();
            if game.falling.iter().all(|falling| falling.id != root_id) {
                break;
            }
        }
        assert!(game.falling.iter().all(|falling| falling.id != root_id));
        assert!(game.armor_stands.iter().any(|stand| stand.id == stand_id));
        assert!(game.falling.iter().any(|falling| falling.id == child_id));
        let root_block = (4, 1, 4);
        let Some(horizon_client::containers::BlockEntity::CommandBlock(root_command)) =
            game.world.block_entities.get(&root_block)
        else {
            panic!("the landed root's command block entity is loaded");
        };
        assert_eq!(
            root_command.command,
            "setblock 7 64 8 minecraft:diamond_block"
        );
        assert!(root_command.auto);
        assert!(
            game.block_ticks
                .blocks
                .all_queued()
                .any(|tick| tick.pos == BlockPos::new(4, 1, 4)),
            "the landed automatic command block has its first scheduled tick"
        );

        for _ in 0..45 {
            if game
                .armor_stands
                .iter()
                .any(|stand| stand.id == stand_id && stand.death_time == 19)
            {
                // Give the detached child an open cell beside the landed root.
                game.falling.for_each_mut(|child| {
                    if child.id == child_id {
                        child.position.x = 5.5;
                        child.previous.x = 5.5;
                    }
                });
            }
            game.world.game_time += 1;
            game.tick_world(true).unwrap();
            if game.armor_stands.iter().all(|stand| stand.id != stand_id)
                && game.falling.iter().all(|falling| falling.id != child_id)
            {
                break;
            }
        }
        assert!(game.armor_stands.iter().all(|stand| stand.id != stand_id));
        assert!(game.falling.iter().all(|falling| falling.id != child_id));
        // The child can land on the tick the dead stand is discarded, so its
        // automatic command block runs on the following tick.
        game.world.game_time += 1;
        game.tick_world(true).unwrap();
        let Some(horizon_client::containers::BlockEntity::CommandBlock(root_command)) =
            game.world.block_entities.get(&root_block)
        else {
            panic!("the landed root's command block entity remains present");
        };
        assert_eq!(
            root_command.success_count,
            1,
            "root command output: {:?}",
            root_command.last_output
        );
        let command_blocks: Vec<_> = game
            .world
            .block_entities
            .iter()
            .filter_map(|(pos, entity)| match entity {
                horizon_client::containers::BlockEntity::CommandBlock(command) => Some((
                    *pos,
                    command.command.clone(),
                    command.success_count,
                )),
                _ => None,
            })
            .collect();
        let Some(child_pos) = command_blocks
            .iter()
            .find(|(_, command, _)| command == "setblock 8 64 8 minecraft:gold_block")
            .map(|(pos, _, _)| *pos)
        else {
            panic!("the child command block did not land: {command_blocks:?}");
        };
        let Some(horizon_client::containers::BlockEntity::CommandBlock(child_command)) =
            game.world.block_entities.get(&child_pos)
        else {
            unreachable!("child position came from a command block entity");
        };
        assert_eq!(child_command.success_count, 1, "child at {child_pos:?}");
        assert_eq!(
            game.world.block(7, 64, 8).0,
            game.pack
                .assets
                .registry
                .default_state("minecraft:diamond_block")
                .unwrap()
                .0,
            "the root command block executes after landing"
        );
        assert_eq!(
            game.world.block(8, 64, 8).0,
            game.pack
                .assets
                .registry
                .default_state("minecraft:gold_block")
                .unwrap()
                .0,
            "the child's command runs after its parent stand expires and it lands; placed command blocks: {:?}",
            game.world
                .block_entities
                .iter()
                .filter_map(|(pos, entity)| match entity {
                    horizon_client::containers::BlockEntity::CommandBlock(command) => Some((
                        *pos,
                        command.command.clone(),
                        command.auto,
                        command.success_count,
                    )),
                    _ => None,
                })
                .collect::<Vec<_>>()
        );
    });
}
