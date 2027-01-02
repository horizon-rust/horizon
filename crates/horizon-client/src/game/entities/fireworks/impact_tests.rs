//! Real rocket tick coverage for impact payloads and canceled explosions.
use super::*;
use crate::game::native_projectiles::impact_probe::{Action, point, with_probe};
use horizon_client::mobs::Mob;
use std::sync::Arc;

fn launch(game: &mut Game<'_>, lifetime: i32) {
    let mut r = Rocket::remote(71, Vec3::new(0.5, 64.5, 0.5), Vec3::new(4.0, 0.0, 0.0));
    r.angled = true;
    r.owner = Some(Who::Player);
    r.left_owner = true;
    r.lifetime = lifetime;
    r.explosions.push(FireworkExplosion::default());
    game.rockets.push(r);
}

#[test]
#[ignore = "daily"]
fn rocket_hits_report_geometry_and_cancellation_skips_the_explosion() {
    for entity in [false, true] {
        for action in [Action::Allow, Action::Cancel] {
            with_probe(action, true, |game, observed| {
                if entity {
                    let kind = game.res.mob_types().get("minecraft:pig").unwrap().clone();
                    game.mobs
                        .push(Mob::new(72, kind, Vec3::new(3.0, 64.0, 0.5), 0.0));
                } else {
                    let stone = game
                        .pack
                        .assets
                        .registry
                        .default_state("minecraft:stone")
                        .unwrap();
                    game.world.set(2, 64, 0, stone).unwrap();
                }
                launch(game, 100);
                game.tick_rockets();
                let hits = observed.hits.lock().unwrap();
                assert_eq!(hits.len(), 1);
                let hit = &hits[0];
                assert_eq!(hit.projectile, 71);
                assert_eq!(hit.kind, "minecraft:firework_rocket");
                assert_eq!(hit.owner, 7);
                assert_eq!(hit.dimension, "minecraft:overworld");
                if entity {
                    assert_eq!(hit.entity, Some(72));
                    assert_eq!(hit.entity_kind, "minecraft:pig");
                    point(hit.at, [2.55, 64.5, 0.5]);
                } else {
                    assert_eq!(hit.entity, None);
                    assert_eq!(hit.block, [2, 64, 0]);
                    assert_eq!(hit.face, [-1, 0, 0]);
                    point(hit.at, [2.0, 64.5, 0.5]);
                }
                if matches!(action, Action::Cancel) {
                    assert_eq!(game.rockets.len(), 1);
                    assert!(game.entity(71).is_some());
                    assert_eq!(game.rockets[0].life, 1);
                    if entity {
                        assert_eq!(game.mobs[0].health, 10.0);
                    }
                } else {
                    assert!(game.rockets.is_empty());
                    if entity {
                        assert!(game.mobs[0].health < 10.0);
                    }
                }
            });
        }
    }
}

/// `Projectile.canHitEntity` / `checkLeftOwner` over the owner's root-vehicle
/// tree: a rocket fired by a rider (owner pig 72 riding vehicle pig 70, with
/// fellow passenger pig 73 on the same vehicle) meets none of the tree until
/// its swept box has cleared every box in it, then hits the owner first.
#[test]
#[ignore = "daily"]
fn a_rider_rocket_misses_the_whole_vehicle_tree_until_it_leaves_it() {
    with_probe(Action::Allow, true, |game, observed| {
        let kind = game.res.mob_types().get("minecraft:pig").unwrap().clone();
        let pig = |id, x, mount| {
            let mut m = Mob::new(id, kind.clone(), Vec3::new(x, 64.0, 0.5), 0.0);
            m.extra.mount = mount;
            m
        };
        game.mobs.push(pig(70, 4.0, None));
        game.mobs.push(pig(72, 2.0, Some(70)));
        game.mobs.push(pig(73, 3.0, Some(70)));
        let mut r = Rocket::remote(71, Vec3::new(0.5, 64.5, 0.5), Vec3::new(5.0, 0.0, 0.0));
        r.angled = true;
        r.owner = Some(Who::Mob(72));
        r.lifetime = 100;
        r.explosions.push(FireworkExplosion::default());
        game.rockets.push(r);
        // Through the owner (its box starts at x=1.55), the fellow
        // passenger (2.55) and the vehicle (3.55) in one pass: no hit,
        // and still inside the tree.
        game.tick_rockets();
        assert!(observed.hits.lock().unwrap().is_empty());
        assert_eq!(game.rockets.len(), 1);
        assert!(!game.rockets[0].left_owner);
        assert!(game.mobs.iter().all(|m| m.health == 10.0));
        // Clear of every box in the tree: left, though nothing was met.
        game.rockets[0].position = Vec3::new(8.0, 64.5, 0.5);
        game.rockets[0].velocity = Vec3::new(2.0, 0.0, 0.0);
        game.tick_rockets();
        assert!(game.rockets[0].left_owner);
        // Back on the same line, the tree can be hit now: the owner first.
        game.rockets[0].position = Vec3::new(0.5, 64.5, 0.5);
        game.rockets[0].velocity = Vec3::new(2.0, 0.0, 0.0);
        game.tick_rockets();
        let hits = observed.hits.lock().unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].entity, Some(72));
        assert!(game.rockets.is_empty());
        assert!(game.mobs[1].health < 10.0);
    });
}

#[test]
#[ignore = "daily"]
fn rockets_skip_misses_deflections_and_a_closed_gate_but_keep_lifetime_expiry() {
    for case in 0..5 {
        let action = if case == 4 {
            Action::Allow
        } else {
            Action::Cancel
        };
        with_probe(action, case != 2, |game, observed| {
            if case == 1 {
                let kind = game
                    .res
                    .mob_types()
                    .get("minecraft:breeze")
                    .unwrap()
                    .clone();
                game.mobs
                    .push(Mob::new(72, kind, Vec3::new(3.0, 64.0, 0.5), 0.0));
            } else if case >= 2 {
                let stone = game
                    .pack
                    .assets
                    .registry
                    .default_state("minecraft:stone")
                    .unwrap();
                game.world.set(2, 64, 0, stone).unwrap();
            }
            launch(game, if case >= 3 { 0 } else { 100 });
            if case == 4 {
                // A plain rocket still reports its block hit, but does not
                // explode on that hit even when it is allowed.
                game.rockets[0].explosions.clear();
                game.rockets[0].lifetime = 100;
            }
            game.tick_rockets();
            assert_eq!(observed.hits.lock().unwrap().len(), usize::from(case >= 3));
            match case {
                1 => {
                    assert_eq!(game.rockets.len(), 1);
                    assert_eq!(game.rockets[0].velocity.x, -2.0);
                }
                2 | 3 => assert!(game.rockets.is_empty()),
                _ => assert_eq!(game.rockets.len(), 1),
            }
        });
    }
}

/// `FireworkRocketEntity.tick`: the accelerated movement is restored
/// (`setDeltaMovement(movement2)`) even when the move hit a wall, so a
/// plain rocket scraped along one keeps its 1.15 horizontal factor.
#[test]
#[ignore = "daily"]
fn a_rocket_keeps_its_accelerated_motion_after_hitting_a_wall() {
    with_probe(Action::Allow, true, |game, _observed| {
        let stone = game
            .pack
            .assets
            .registry
            .default_state("minecraft:stone")
            .unwrap();
        game.world.set(2, 64, 0, stone).unwrap();
        let mut r = Rocket::remote(71, Vec3::new(0.5, 64.5, 0.5), Vec3::new(2.0, 0.0, 0.0));
        r.owner = Some(Who::Player);
        r.left_owner = true;
        game.rockets.push(r);
        game.tick_rockets();
        assert_eq!(
            game.rockets.len(),
            1,
            "a plain rocket flies on past the wall"
        );
        let v = game.rockets[0].velocity;
        assert!((v.x - 2.3).abs() < 1e-9, "{v:?}");
        assert!((v.y - 0.04).abs() < 1e-12, "{v:?}");
        assert_eq!(v.z, 0.0);
    });
}

/// `Projectile.lastDeflectedBy`: a breeze turns a rocket back once. Thrown
/// at the same breeze again the rocket passes through — no second reverse,
/// no further draw from its random, no `onHit`.
#[test]
#[ignore = "daily"]
fn a_rocket_is_not_deflected_twice_by_the_same_breeze() {
    with_probe(Action::Allow, true, |game, observed| {
        let kind = game
            .res
            .mob_types()
            .get("minecraft:breeze")
            .unwrap()
            .clone();
        game.mobs
            .push(Mob::new(72, kind, Vec3::new(3.0, 64.0, 0.5), 0.0));
        launch(game, 100);
        game.tick_rockets();
        assert_eq!(game.rockets.len(), 1);
        assert_eq!(game.rockets[0].velocity.x, -2.0, "turned back once");
        let after_first = game.rockets[0].random.clone().next_float();

        // The same rocket, thrown at the same breeze again.
        game.rockets[0].position = Vec3::new(0.5, 64.5, 0.5);
        game.rockets[0].velocity = Vec3::new(4.0, 0.0, 0.0);
        game.tick_rockets();
        assert_eq!(game.rockets.len(), 1, "no onHit discard");
        assert_eq!(
            game.rockets[0].velocity.x, 4.0,
            "not deflected a second time"
        );
        assert_eq!(
            game.rockets[0].random.clone().next_float(),
            after_first,
            "no second draw from the rocket's random"
        );
        assert_eq!(observed.hits.lock().unwrap().len(), 0);
    });
}

/// `Projectile.hitTargetOrDeflectSelf` on a rocket hitting Breezes: the
/// first hit reverses it (one draw, the yaw turning), a repeat hit on the
/// same breeze still reports the deflection but turns and draws nothing.
#[test]
#[ignore = "run by tools/test_firework_deflect_parity.py"]
fn firework_deflect_parity_fixture() {
    use horizon_core::random::{EntityRandom, LegacyRandom, RandomSource};
    use std::io::Write;
    let input =
        std::fs::read_to_string(std::env::var("HORIZON_FIREWORK_DEFLECT_INPUT").unwrap()).unwrap();
    let mut out =
        std::fs::File::create(std::env::var("HORIZON_FIREWORK_DEFLECT_OUTPUT").unwrap()).unwrap();
    for line in input.lines() {
        let parts: Vec<_> = line.split_whitespace().collect();
        let seed: i64 = parts[0].parse().unwrap();
        let yaw: f32 = parts[1].parse().unwrap();
        let mut r = Rocket::remote(
            71,
            Vec3::ZERO,
            Vec3::new(
                parts[2].parse().unwrap(),
                parts[3].parse().unwrap(),
                parts[4].parse().unwrap(),
            ),
        );
        r.random = EntityRandom::own(LegacyRandom::new(seed));
        r.rotation = [yaw, 0.0];
        let mut old_yaw = yaw;
        let mut trace = Vec::new();
        for target in &parts[5..] {
            let id: u32 = target.parse::<u32>().unwrap() + 10;
            let turned = r.deflect_reverse(id);
            let sounds = i32::from(turned.is_some());
            // A repeat hit on the same breeze returns the deflection
            // without deflecting again (`hitTargetOrDeflectSelf`).
            let deflection = if turned.is_some() || r.last_deflected_by == Some(id) {
                "REVERSE"
            } else {
                "NONE"
            };
            if let Some(rotation) = turned {
                r.rotation[0] += rotation;
                old_yaw += rotation;
            }
            trace.push(format!(
                "{:016x},{:016x},{:016x}:{:08x}:{:08x}:{sounds}:{deflection}",
                r.velocity.x.to_bits(),
                r.velocity.y.to_bits(),
                r.velocity.z.to_bits(),
                r.rotation[0].to_bits(),
                old_yaw.to_bits(),
            ));
        }
        trace.push(format!(
            "next:{:08x}",
            r.random.clone().next_float().to_bits()
        ));
        writeln!(out, "{}", trace.join(" ")).unwrap();
    }
}

/// `FireworkRocketEntity.tick` free flight against a wall: the accelerated
/// motion is restored after the move even when the wall stopped it.
#[test]
#[ignore = "run by tools/test_firework_deflect_parity.py"]
fn firework_wall_parity_fixture() {
    use std::io::Write;
    let input =
        std::fs::read_to_string(std::env::var("HORIZON_FIREWORK_WALL_INPUT").unwrap()).unwrap();
    let mut out =
        std::fs::File::create(std::env::var("HORIZON_FIREWORK_WALL_OUTPUT").unwrap()).unwrap();
    for line in input.lines() {
        let p: Vec<_> = line.split_whitespace().collect();
        let wall_x: i32 = p[0].parse().unwrap();
        let mut rocket = Rocket::remote(
            71,
            Vec3::new(
                p[2].parse().unwrap(),
                p[3].parse().unwrap(),
                p[4].parse().unwrap(),
            ),
            Vec3::new(
                p[5].parse().unwrap(),
                p[6].parse().unwrap(),
                p[7].parse().unwrap(),
            ),
        );
        rocket.horizontal_collision = p[1] == "1";
        rocket.owner = Some(Who::Player);
        rocket.left_owner = true;
        rocket.lifetime = 100;
        with_probe(Action::Allow, true, |game, _observed| {
            let stone = game
                .pack
                .assets
                .registry
                .default_state("minecraft:stone")
                .unwrap();
            game.world.set(wall_x, 64, 0, stone).unwrap();
            game.rockets.push(rocket);
            game.tick_rockets();
            assert_eq!(
                game.rockets.len(),
                1,
                "a plain rocket flies on past the wall"
            );
            let r = &game.rockets[0];
            writeln!(
                out,
                "{:016x},{:016x},{:016x}:{:016x},{:016x},{:016x}:{}",
                r.position.x.to_bits(),
                r.position.y.to_bits(),
                r.position.z.to_bits(),
                r.velocity.x.to_bits(),
                r.velocity.y.to_bits(),
                r.velocity.z.to_bits(),
                i32::from(r.horizontal_collision),
            )
            .unwrap();
        });
    }
}

/// `FireworkRocketEntity.tick` uses `Projectile.canHitEntity`, which a boat and an
/// armor stand pass, and `dealExplosionDamage` hurts every `LivingEntity` it sees:
/// the stand breaks (`#is_explosion`), the boat is not even shaken.
#[test]
#[ignore = "daily"]
fn a_rocket_goes_off_on_boats_and_stands_and_its_blast_breaks_the_stand() {
    for stand in [false, true] {
        with_probe(Action::Allow, true, |game, observed| {
            let at = Vec3::new(3.0, 64.0, 0.5);
            if stand {
                let stand = horizon_client::entities::ArmorStand::new(72, at, 0.0);
                game.armor_stands.push(stand);
            } else {
                let boat = crate::game::boats::Boat::new(72, "oak".into(), at, 0.0);
                game.boats.push(boat);
            }
            launch(game, 100);
            game.tick_rockets();
            assert_eq!(observed.hits.lock().unwrap()[0].entity, Some(72));
            assert!(game.rockets.is_empty());
            assert!(game.armor_stands.is_empty());
            assert!(game.boats.iter().all(|b| b.damage == 0.0));
            assert_eq!(game.boats.len(), usize::from(!stand));
        });
    }
}

/// `DamageSources.fireworks(this, owner)`: an enchantment that spares its wearer from rockets
/// looks at the rocket (`direct_attacker`), whoever shot it.
#[test]
#[ignore = "daily"]
fn a_stand_immune_to_rockets_stays_when_a_player_shoots_one() {
    with_probe(Action::Allow, true, |game, _| {
        let features = game.level.enabled_features.clone();
        let packs = game.open_world_datapacks(&features).unwrap();
        let resources = game.options.resources.clone();
        let staged = game.stage_world_tables(&packs, false, &resources);
        game.world_tables = staged.unwrap().0;
        let tables = game.world_tables.as_mut().and_then(Arc::get_mut).unwrap();
        let mut enchantments = (*tables.stations.enchantments).clone();
        let frost_walker = (enchantments.list.iter_mut())
            .find(|e| &*e.id == "minecraft:frost_walker")
            .unwrap();
        frost_walker.effects["minecraft:damage_immunity"] = serde_json::json!([{
            "effect": {},
            "requirements": {
                "condition": "minecraft:entity_properties",
                "entity": "direct_attacker",
                "predicate": {"minecraft:entity_type": "minecraft:firework_rocket"},
            },
        }]);
        Arc::make_mut(&mut tables.stations).enchantments = Arc::new(enchantments);
        for (id, worn) in [(72, true), (73, false)] {
            let at = Vec3::new(3.0, 64.0, if worn { 0.5 } else { 2.5 });
            let mut stand = horizon_client::entities::ArmorStand::new(id, at, 0.0);
            let mut boots = horizon_client::items::ItemStack::new("minecraft:diamond_boots", 1);
            boots.data_mut().enchantments = vec![("minecraft:frost_walker".into(), 1)];
            stand.equipment[horizon_items::equipment::FEET] = worn.then_some(boots);
            game.armor_stands.push(stand);
        }
        let by = Some(crate::game::commands::Target::Player);
        for id in [72, 73] {
            let rocket = Some("minecraft:firework_rocket");
            game.damage_stand_by(id, "minecraft:fireworks", by, rocket);
        }
        let left: Vec<u32> = game.armor_stands.iter().map(|a| a.id).collect();
        assert_eq!(left, [72]);
    });
}

/// `dealExplosionDamage` needs a clear line to the feet or the middle.
#[test]
#[ignore = "daily"]
fn a_rocket_blast_spares_the_stand_behind_a_wall() {
    with_probe(Action::Allow, true, |game, _| {
        let registry = &game.pack.assets.registry;
        let stone = registry.default_state("minecraft:stone").unwrap();
        for y in [64, 65] {
            game.world.set(2, y, 0, stone).unwrap();
        }
        for (id, x, z) in [(72, 3.5, 0.5), (73, 0.5, 2.5)] {
            let at = Vec3::new(x, 64.0, z);
            let stand = horizon_client::entities::ArmorStand::new(id, at, 0.0);
            game.armor_stands.push(stand);
        }
        launch(game, 100);
        game.tick_rockets();
        assert!(game.rockets.is_empty());
        let left: Vec<u32> = game.armor_stands.iter().map(|a| a.id).collect();
        assert_eq!(left, [72]);
    });
}
