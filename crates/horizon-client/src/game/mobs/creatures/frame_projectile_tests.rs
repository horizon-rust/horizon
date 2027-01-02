//! A projectile that strikes an item frame hurts it (#11383): `ItemFrame.hurtServer`
//! gives the item up, an empty frame breaks, and a fixed one refuses the hit.
use crate::game::Game;
use horizon_client::chunk::Chunk;
use horizon_client::items::ItemStack;
use horizon_client::mobs::Who;
use horizon_client::motion::PlayerMotion;
use horizon_client::projectiles::{Hit, Projectile, ProjectileKind};
use horizon_core::geometry::Vec3;
use horizon_core::position::ChunkPos;
use std::sync::Arc;

fn game<'a>(resources: &'a mut Option<std::sync::Arc<crate::game::Resources>>) -> Game<'a> {
    let root = std::path::PathBuf::from(
        std::env::var_os("HORIZON_TEST_RESOURCES")
            .expect("set HORIZON_TEST_RESOURCES to prepared resources"),
    );
    let mut game = crate::game::game_tests::tests::loaded_game(
        resources,
        root.clone(),
        crate::game::execution_role::ExecutionRole::IntegratedServer,
    );
    game.build_registries();
    game.set_allow_commands(true);
    game.world
        .chunks
        .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
    game.block_ticks
        .add_empty_chunk(ChunkPos::new(0, 0))
        .unwrap();
    for command in [
        "forceload add 0 0",
        "fill 0 63 0 15 63 15 stone",
        "fill 4 64 0 4 66 15 stone",
    ] {
        assert!(game.run_command(command), "{command}");
    }
    game
}

/// An arrow from `(0.5, 64.5, z)` flying east into the wall at x = 4.
fn shoot(game: &mut Game<'_>, z: f64) {
    shoot_from(game, 64.5, z);
}

fn shoot_from(game: &mut Game<'_>, y: f64, z: f64) {
    assert!(game.run_command(&format!(
        "summon minecraft:arrow 0.5 {y} {z} {{Motion:[1.0d,0.0d,0.0d]}}"
    )));
    for _ in 0..10 {
        game.tick_projectiles().unwrap();
    }
}

fn dropped(game: &Game<'_>, item: &str) -> usize {
    game.dropped
        .iter()
        .filter(|d| &*d.stack.item == item)
        .count()
}

#[test]
#[ignore = "daily"]
fn an_arrow_knocks_the_item_out_then_breaks_the_frame() {
    let mut resources = None;
    let mut game = game(&mut resources);
    // On the wall's west face (Facing 4: west).
    assert!(game.run_command(
        "summon minecraft:item_frame 3.5 64.5 6.5 {Facing:4b,Item:{id:\"minecraft:diamond\",count:1}}"
    ));
    assert_eq!(game.item_frames.len(), 1);
    shoot(&mut game, 6.5);
    assert_eq!(game.item_frames.len(), 1, "the first hit leaves the frame");
    assert!(game.item_frames[0].item.is_none(), "the item came out");
    assert_eq!(dropped(&game, "minecraft:diamond"), 1);
    // The empty frame breaks and drops itself.
    shoot(&mut game, 6.5);
    assert!(game.item_frames.is_empty());
    assert_eq!(dropped(&game, "minecraft:item_frame"), 1);
}

#[test]
#[ignore = "daily"]
fn a_fixed_frame_refuses_the_arrow() {
    let mut resources = None;
    let mut game = game(&mut resources);
    assert!(game.run_command(
        "summon minecraft:item_frame 3.5 64.5 9.5 {Facing:4b,Fixed:1b,Item:{id:\"minecraft:diamond\",count:1}}"
    ));
    shoot(&mut game, 9.5);
    assert_eq!(game.item_frames.len(), 1);
    assert!(
        game.item_frames[0].item.is_some(),
        "a fixed frame keeps its item"
    );
    assert_eq!(dropped(&game, "minecraft:diamond"), 0);
    // The frame took the arrow's hit and refused it, so the arrow turned back
    // (`AbstractArrow.onHitEntity`'s deflection) instead of reaching the wall.
    assert!(
        game.creatures
            .projectiles
            .iter()
            .all(|p| p.position.x < 3.9),
        "the arrow went through the frame"
    );
}

/// `BlockAttachedEntity.hurtServer`: `isInvulnerableToBase` refuses an
/// arrow's hit of a saved-`Invulnerable` frame: its item stays in it. A
/// plain frame beside it gives its item up to the same shot.
#[test]
#[ignore = "daily"]
fn an_invulnerable_frame_refuses_an_arrow() {
    let mut resources = None;
    let mut game = game(&mut resources);
    assert!(game.run_command(
        "summon minecraft:item_frame 3.5 64.5 6.5 {Facing:4b,Invulnerable:1b,Item:{id:\"minecraft:diamond\",count:1}}"
    ));
    assert!(game.run_command(
        "summon minecraft:item_frame 3.5 64.5 12.5 {Facing:4b,Item:{id:\"minecraft:diamond\",count:1}}"
    ));
    assert_eq!(game.item_frames.len(), 2);
    shoot(&mut game, 6.5);
    let kept = game
        .item_frames
        .iter()
        .find(|f| f.pos == [3, 64, 6])
        .expect("the invulnerable frame stays");
    assert!(kept.item.is_some(), "its item stays in it");
    assert_eq!(dropped(&game, "minecraft:diamond"), 0, "and nothing drops");
    shoot(&mut game, 12.5);
    let plain = game
        .item_frames
        .iter()
        .find(|f| f.pos == [3, 64, 12])
        .expect("the plain frame stays");
    assert!(plain.item.is_none(), "the plain frame gives its item up");
    assert_eq!(dropped(&game, "minecraft:diamond"), 1);
}

/// `BlockAttachedEntity.hurtServer` without `mobGriefing`: a mob's shot
/// takes a filled frame's item out but does not break the frame itself;
/// with the rule on it breaks whole.
#[test]
#[ignore = "daily"]
fn a_mob_shot_without_mob_griefing_takes_the_item_but_not_the_frame() {
    use crate::game::commands::Target;
    let mut resources = None;
    let mut game = game(&mut resources);
    assert!(game.run_command(
        "summon minecraft:item_frame 3.5 64.5 6.5 {Facing:4b,Item:{id:\"minecraft:diamond\",count:1}}"
    ));
    assert!(game.run_command("summon minecraft:item_frame 3.5 64.5 9.5 {Facing:4b}"));
    assert_eq!(game.item_frames.len(), 2);
    let filled = game.item_frames[0].id;
    let empty = game.item_frames[1].id;
    let mob = Some(Target::Mob(999));

    assert!(game.run_command("gamerule mob_griefing false"));
    assert!(
        !game.projectile_hurts_frame_from(empty, mob, false, "minecraft:arrow"),
        "the mob's hit does not break the empty frame"
    );
    assert_eq!(game.item_frames.len(), 2, "both frames stay");
    assert!(
        game.projectile_hurts_frame_from(filled, mob, false, "minecraft:arrow"),
        "but its item comes out"
    );
    assert_eq!(game.item_frames.len(), 2, "the filled frame stays");
    assert!(game.item_frames[0].item.is_none(), "emptied");
    assert_eq!(dropped(&game, "minecraft:diamond"), 1);

    // With `mobGriefing` on, the same hit breaks the now-empty frame whole.
    assert!(game.run_command("gamerule mob_griefing true"));
    assert!(game.projectile_hurts_frame_from(empty, mob, false, "minecraft:arrow"));
    assert_eq!(game.item_frames.len(), 1, "the empty frame broke");
    assert_eq!(dropped(&game, "minecraft:item_frame"), 1);
}

/// A `kind` of the mob 999's that strikes the entity `id` at `at`.
fn strike(game: &mut Game<'_>, kind: ProjectileKind, id: u32, at: Vec3) {
    let p = Projectile::new(kind, at, Some(Who::Mob(999)));
    let who = Who::Mob(id);
    game.projectile_hit(&p, Hit::Entity { who, at }).unwrap();
}

/// `ItemFrame.hurtServer` takes any damage, the 0 of `Snowball.onHitEntity` and
/// the 1 of a wind charge alike: the item comes out, then the frame breaks.
#[test]
#[ignore = "daily"]
fn a_snowball_and_a_wind_charge_hurt_frames() {
    let mut resources = None;
    let mut game = game(&mut resources);
    for z in [6.5, 12.5] {
        assert!(game.run_command(&format!(
            "summon minecraft:item_frame 3.5 64.5 {z} {{Facing:4b,Item:{{id:\"minecraft:diamond\",count:1}}}}"
        )));
    }
    let id = game.item_frames[1].id;
    for (diamonds, frames) in [(1, 2), (1, 1)] {
        assert!(
            game.run_command("summon minecraft:snowball 0.5 64.5 6.5 {Motion:[1.0d,0.0d,0.0d]}")
        );
        for _ in 0..10 {
            game.tick_projectiles().unwrap();
        }
        assert_eq!(dropped(&game, "minecraft:diamond"), diamonds);
        assert_eq!(game.item_frames.len(), frames);
    }
    assert_eq!(dropped(&game, "minecraft:item_frame"), 1);
    let at = Vec3::new(3.9, 64.5, 12.5);
    strike(&mut game, ProjectileKind::WindCharge, id, at);
    assert_eq!(dropped(&game, "minecraft:diamond"), 2);
}

/// `LlamaSpit.onHitEntity` deals 1 and `ShulkerBullet.onHitEntity` 4 to a boat
/// as well, which `VehicleEntity.hurtServer` counts tenfold.
#[test]
#[ignore = "daily"]
fn llama_spit_and_shulker_bullets_hurt_boats() {
    let mut resources = None;
    let mut game = game(&mut resources);
    let bullet = ProjectileKind::ShulkerBullet {
        target: None,
        dir: None,
        steps: 0,
        delta: [0.0; 3],
        seed: 0,
    };
    for (z, kind, damage) in [(4.5, ProjectileKind::LlamaSpit, 10.0), (10.5, bullet, 40.0)] {
        assert!(game.run_command(&format!("summon minecraft:oak_boat 2.5 64 {z}")));
        let id = game.boats.last().unwrap().id;
        strike(&mut game, kind, id, Vec3::new(2.5, 64.3, z));
        assert_eq!(game.boats.last().unwrap().damage, damage);
    }
}

/// `BlockAttachedEntity.isPickable` and `hurtServer`: an arrow breaks a painting,
/// a cushion and a leash knot and is spent; the lead on the knot falls.
#[test]
#[ignore = "daily"]
fn an_arrow_breaks_paintings_cushions_and_leash_knots() {
    use crate::game::commands::Target;
    use horizon_client::mobs::leash::Holder;
    let mut resources = None;
    let mut game = game(&mut resources);
    for command in [
        "summon minecraft:painting 3.5 64.5 5.5 {block_pos:[I;3,64,5],facing:1b,variant:\"minecraft:kebab\"}",
        "summon minecraft:cushion 2.5 64 8.5",
        "setblock 2 64 11 oak_fence",
        "summon minecraft:pig 2.5 70 11.5 {NoAI:1b}",
    ] {
        assert!(game.run_command(command), "{command}");
    }
    let knot = Some(Holder::Knot([2, 64, 11]));
    let pig = game.mobs.last().unwrap().id;
    game.mobs
        .iter_mut()
        .find(|m| m.id == pig)
        .unwrap()
        .extra
        .leash = knot;
    game.tie_knot([2, 64, 11]);

    // Without `mobGriefing` a mob's shot is refused.
    assert!(game.run_command("gamerule mob_griefing false"));
    let (painting, mob) = (game.paintings[0].id, Some(Target::Mob(999)));
    assert_eq!(
        game.hurt_attached(painting, mob, "minecraft:arrow"),
        Some(false)
    );
    assert_eq!(game.paintings.len(), 1);

    shoot(&mut game, 5.5);
    assert!(game.paintings.is_empty());
    assert_eq!(dropped(&game, "minecraft:painting"), 1);
    shoot_from(&mut game, 64.15, 8.5);
    assert!(game.cushions.is_empty());
    // `Entity.isInvulnerableToBase`: a mod's `Invulnerable` is on the knot itself.
    game.resident_entities.knots[0].base.invulnerable = true;
    let knot = game.resident_entities.knots[0].id;
    let refused = game.hurt_attached(knot, None, "minecraft:arrow");
    assert_eq!(refused, Some(false));
    game.resident_entities.knots[0].base.invulnerable = false;
    shoot(&mut game, 11.5);
    assert!(game.resident_entities.knots.is_empty());
    let pig = game.mobs.iter().find(|m| m.id == pig).unwrap();
    assert_eq!(pig.extra.leash, None);
    assert_eq!(dropped(&game, "minecraft:lead"), 1);
    assert!(
        game.creatures.projectiles.is_empty(),
        "every arrow is spent"
    );
}

/// A thrown trident flies in a list of its own, and meets the same entities.
#[test]
#[ignore = "daily"]
fn a_thrown_trident_hits_frames_and_paintings() {
    let mut resources = None;
    let mut game = game(&mut resources);
    for command in [
        "summon minecraft:painting 3.5 64.5 5.5 {block_pos:[I;3,64,5],facing:1b,variant:\"minecraft:kebab\"}",
        "summon minecraft:item_frame 3.5 64.5 8.5 {Facing:4b}",
    ] {
        assert!(game.run_command(command), "{command}");
    }
    for z in [5.5, 8.5] {
        let from = Vec3::new(0.5, 64.5, z);
        let mut trident = crate::game::trident::ThrownTrident::remote(900, from, 0.0, 0.0);
        trident.velocity = Vec3::new(4.0, 0.0, 0.0);
        game.tridents.push(trident);
        game.tickets.update(None);
        game.tick_tridents();
        assert!(game.tridents[0].dealt_damage);
        game.tridents.clear();
    }
    assert!(game.paintings.is_empty() && game.item_frames.is_empty());
}

/// `FallingBlockEntity.isPickable`, whose `hurtServer` refuses every hit: the
/// arrow is turned back in front of it (`ProjectileDeflection.REVERSE`).
#[test]
#[ignore = "daily"]
fn an_arrow_bounces_off_a_falling_block() {
    let mut resources = None;
    let mut game = game(&mut resources);
    assert!(game.run_command(
        "summon minecraft:falling_block 2.5 64 8.5 {BlockState:{Name:\"minecraft:sand\"},Time:1,NoGravity:1b}"
    ));
    shoot(&mut game, 8.5);
    assert_eq!(game.falling.len(), 1);
    assert!(game.creatures.projectiles[0].position.x < 2.01);
}

/// `Projectile.canHitEntity`: until a projectile has left its owner it can't hit
/// what the owner rides. A snowball thrown straight down passes the thrower's own
/// cushion, a player's or a mob's, and breaks one they are not seated on.
#[test]
#[ignore = "daily"]
fn a_snowball_thrown_down_spares_only_the_throwers_own_cushion() {
    let mut resources = None;
    let mut game = game(&mut resources);
    let snowball = ItemStack::new("minecraft:snowball", 1);
    let down = |game: &mut Game<'_>, by_mob: bool, seated: bool| {
        game.cushions.retain(|_| false);
        game.mobs.retain(|_| false);
        (game.player, game.riding) = (None, None);
        assert!(game.run_command("summon minecraft:cushion 2.5 64 8.5"));
        let cushion = seated.then(|| game.cushions[0].id);
        if by_mob {
            assert!(game.run_command("summon minecraft:pig 2.5 64.2 8.5 {NoAI:1b}"));
            let pig = game.mobs.last().unwrap().id;
            let mob = game.mobs.iter_mut().find(|m| m.id == pig).unwrap();
            mob.extra.mount = cushion;
            let from = Vec3::new(2.5, 65.5, 8.5);
            let mut p = Projectile::new(ProjectileKind::Snowball, from, Some(Who::Mob(pig)));
            p.velocity = Vec3::new(0.0, -1.5, 0.0);
            game.spawn_mob_projectile(p);
        } else {
            let y = if seated { 64.0 } else { 65.5 };
            let at = Vec3::new(2.5, y, 8.5);
            game.player = Some(PlayerMotion::new(game.motion, at).unwrap());
            // At rest: a throw takes on what its thrower last moved.
            game.previous_position = at;
            game.riding = cushion;
            game.pitch = 90.0;
            assert!(game.throw_item(&snowball).unwrap());
        }
        for _ in 0..10 {
            game.tick_projectiles().unwrap();
        }
        let flying: Vec<_> = (game.creatures.projectiles.iter())
            .map(|p| (p.position, p.velocity))
            .collect();
        assert!(
            flying.is_empty(),
            "mob {by_mob}, seated {seated}: {flying:?}"
        );
        game.cushions.len()
    };
    for by_mob in [false, true] {
        assert_eq!(down(&mut game, by_mob, true), 1, "mob: {by_mob}");
        assert_eq!(down(&mut game, by_mob, false), 0, "mob: {by_mob}");
    }
}
