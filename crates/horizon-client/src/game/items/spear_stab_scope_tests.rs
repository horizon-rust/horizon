use super::*;
use horizon_client::{chunk::Chunk, motion::PlayerMotion};
use horizon_core::geometry::Vec3;
use std::sync::Arc;

/// Only a spear's use builds the list of the players it could stab.
#[test]
fn only_a_spear_in_use_needs_the_players_to_stab() {
    let mut inventory = vec![None; 36];
    inventory[0] = Some(ItemStack::new("minecraft:iron_spear", 1));
    inventory[1] = Some(ItemStack::new("minecraft:shield", 1));
    let spear = ItemStack::new("minecraft:wooden_spear", 1);
    assert!(spear_players::uses_spear(&inventory, None, 0));
    assert!(!spear_players::uses_spear(&inventory, None, 1));
    assert!(!spear_players::uses_spear(&inventory, None, 2));
    assert!(!spear_players::uses_spear(&inventory, None, 99));
    assert!(spear_players::uses_spear(
        &inventory,
        Some(&spear),
        shield::OFFHAND_SLOT
    ));
    assert!(!spear_players::uses_spear(
        &inventory,
        Some(&inventory[1].clone().unwrap()),
        shield::OFFHAND_SLOT
    ));
    assert!(!spear_players::uses_spear(
        &inventory,
        None,
        shield::OFFHAND_SLOT
    ));
}

/// A world with one survival player at (0.5, 64, 0.5) and nothing else, as
/// `melee_hit_tests` builds it.
fn game() -> Game<'static> {
    let root = std::path::PathBuf::from(
        std::env::var_os("HORIZON_TEST_RESOURCES")
            .expect("set HORIZON_TEST_RESOURCES to prepared resources"),
    );
    let settings = Settings::default();
    let loaded = load_resources(
        horizon_assets::resource_source::ResourceRoot::directory(root.clone()),
        Vec::new(),
        None,
        &root,
        &settings,
        std::time::Instant::now(),
        false,
        crate::game::execution_role::ExecutionRole::IntegratedServer,
        &Progress::new(),
        &mut |_, _| unreachable!(),
    )
    .unwrap();
    let mut options = Options::parse(std::iter::empty()).unwrap().unwrap();
    options.resources = root.clone();
    options.execution_role = crate::game::execution_role::ExecutionRole::IntegratedServer;
    let res: &'static _ = Box::leak(Box::new(loaded.resources));
    let mut game = Game::new(
        res,
        loaded.pack,
        loaded.gui.unwrap(),
        options,
        settings,
        Audio::silent(&horizon_assets::resource_source::ResourceSource::directory(
            root.to_path_buf(),
        )),
        None,
    )
    .unwrap();
    game.player = Some(PlayerMotion::new(game.motion, Vec3::new(0.5, 64.0, 0.5)).unwrap());
    game.creative = false;
    game.mode = horizon_client::command::args::GameMode::Survival;
    // A full attack charge (`getAttackStrengthScale(0.5)` = 1).
    game.attack_ticks = 20;
    game.build_registries();
    game.set_allow_commands(true);
    game.world
        .chunks
        .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
    game
}

/// A still pig at (`x`, 64, `z`); its entity id.
fn summon_pig(game: &mut Game<'_>, x: f64, z: f64) -> u32 {
    assert!(game.run_command(&format!(
        "summon minecraft:pig {x} 64.0 {z} {{NoAI:1b,NoGravity:1b,Silent:1b,PersistenceRequired:1b}}"
    )));
    game.mobs.last().unwrap().id
}

/// Attacker (`LivingEntity.getAttackRangeWith`): a jab reaches as far as the
/// held spear stack's `attack_range`, not always the builtin spear reach
/// (2 to 4.5). A patch replaces it (`max_reach` 6.5 reaches the far pig a
/// plain spear misses; 2.0 misses the near pig a plain spear hits).
#[test]
#[ignore = "daily"]
fn a_spear_jab_follows_its_stack_attack_range() {
    let mut game = game();
    // Four pigs south of the player, in separate jab lines.
    let near_plain = summon_pig(&mut game, -1.74, 3.69);
    let far_plain = summon_pig(&mut game, -0.73, 6.27);
    let far_long = summon_pig(&mut game, 1.73, 6.27);
    let near_short = summon_pig(&mut game, 2.74, 3.69);
    let health = |game: &Game<'_>, id: u32| game.mobs.iter().find(|m| m.id == id).unwrap().health;
    let aim = |game: &mut Game<'_>, id: u32| {
        let center = game.mobs.iter().find(|m| m.id == id).unwrap().center();
        let eye = game.eye_position().expect("player");
        let (dx, dy, dz) = (center[0] - eye[0], center[1] - eye[1], center[2] - eye[2]);
        game.yaw = (-dx).atan2(dz).to_degrees() as f32;
        game.pitch = (-dy).atan2((dx * dx + dz * dz).sqrt()).to_degrees() as f32;
    };
    let spear = |max_reach: Option<f32>| {
        let mut stack = ItemStack::new("minecraft:wooden_spear", 1);
        if let Some(max_reach) = max_reach {
            stack.data_mut().set_other(
                "minecraft:attack_range",
                Some(horizon_client::scoreboard::json_to_tag(
                    &serde_json::json!({
                        "min_reach": 0.0,
                        "max_reach": max_reach,
                        "hitbox_margin": 0.125,
                    }),
                )),
            );
        }
        stack
    };
    let jab = |game: &mut Game<'_>, stack: ItemStack, at: u32| {
        aim(game, at);
        game.inventory[game.selected] = Some(stack);
        assert!(game.jab().is_some(), "the spear jabbed");
    };

    jab(&mut game, spear(None), near_plain);
    assert!(
        health(&game, near_plain) < 10.0,
        "a plain spear reaches the near pig (builtin 4.5)"
    );
    jab(&mut game, spear(None), far_plain);
    assert_eq!(
        health(&game, far_plain),
        10.0,
        "a plain spear does not reach the far pig"
    );
    jab(&mut game, spear(Some(6.5)), far_long);
    assert!(
        health(&game, far_long) < 10.0,
        "a spear patched to max_reach 6.5 reaches the far pig"
    );
    jab(&mut game, spear(Some(2.0)), near_short);
    assert_eq!(
        health(&game, near_short),
        10.0,
        "a spear patched to max_reach 2.0 misses the near pig"
    );
}
