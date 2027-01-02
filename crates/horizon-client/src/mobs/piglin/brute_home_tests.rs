use super::*;
use crate::mobs::sensor_scan_tests::kind;
use crate::mobs::world::with_built_test_world;
use horizon_world::registry::BlockRegistry;
use std::sync::Arc;

fn brute(at: Vec3, home: Option<[i32; 3]>) -> Mob {
    let mut kind = kind();
    Arc::make_mut(&mut kind).species = Species::PiglinBrute;
    let mut m = Mob::new(1, kind, at, 0.0);
    m.extra.home = home;
    m.on_ground = true;
    m
}
/// A stone floor under the brute, thick enough for `LandRandomPos` to climb out of, and the chunks the pathfinder reads.
fn build(world: &mut crate::world::World, registry: &BlockRegistry) {
    let stone = registry.default_state("minecraft:stone").unwrap();
    for cx in -4..4 {
        for cz in -4..4 {
            world
                .chunks
                .insert((cx, cz), Arc::new(crate::chunk::Chunk::empty(cx, cz)));
        }
    }
    for x in -64..64 {
        for z in -64..64 {
            for y in -8..0 {
                world.set(x, y, z, stone).unwrap();
            }
        }
    }
}
/// Where a new brute's first ten walks may end, over forty brutes standing still.
fn walks(w: &MobWorld, home: Option<[i32; 3]>) -> Vec<[i32; 3]> {
    let mut ends = Vec::new();
    for seed in 0..40 {
        let mut test_level = crate::health::TestLevel::new(seed);
        let mut events = Vec::new();
        let mut m = brute(Vec3::new(0.5, 0.0, 0.5), home);
        m.id = seed as u32;
        register_brute(&mut m);
        let mut cx = Cx {
            w,
            level: &mut test_level.level(),
            events: &mut events,
        };
        let mut goals = std::mem::take(&mut m.ai.goals);
        for _ in 0..10 {
            goals.tick(&mut m, &mut cx);
            ends.extend(m.ai.nav.path.as_ref().map(|p| p.target));
            m.age += 2;
        }
        m.ai.goals = goals;
    }
    ends
}
/// `StrollToPoi(HOME, 0.6F, 2, 100)` of `createIdleMovementBehaviors`: a brute
/// walks back to the spot it spawned at from up to a hundred blocks away.
#[test]
#[ignore = "daily"]
fn a_brute_that_wanders_off_walks_back_home() {
    assert!(
        with_built_test_world(&[], build, |w, _| {
            let mut w = w.clone();
            w.game_time = 1000;
            for (label, home, goes) in [
                ("24 blocks away", [24, 0, 0], true),
                ("5 blocks away", [5, 0, 0], true),
                ("past the memory's reach", [120, 0, 0], false),
            ] {
                assert_eq!(walks(&w, Some(home)).contains(&home), goes, "{label}");
            }
            let homeless = walks(&w, None);
            assert!(!homeless.is_empty(), "a brute with no home strolls");
        }),
        "vanilla data is missing"
    );
}
/// `nextOkStartTime` of `StrollToPoi` and `StrollAroundPoi(HOME, 0.6F, 5)`: after a
/// try the brute waits 80 ticks before the next walk home, 180 before one around it.
#[test]
#[ignore = "daily"]
fn a_brute_waits_between_its_walks_about_home() {
    assert!(
        with_built_test_world(&[], build, |w, _| {
            let mut w = w.clone();
            for (behaviour, home, wait) in [
                (IdleBehaviour::StrollToHome(0.6), [24, 0, 0], 80),
                (IdleBehaviour::StrollAroundHome(0.6), [3, 0, 0], 180),
            ] {
                let label = format!("{behaviour:?}");
                let mut test_level = crate::health::TestLevel::new(3);
                let mut events = Vec::new();
                let mut m = brute(Vec3::new(0.5, 0.0, 0.5), Some(home));
                let mut goal = IdleMovement::new([(behaviour, 1)]);
                for (time, goes) in [(0, true), (wait, false), (wait + 1, true)] {
                    w.game_time = 1000 + time;
                    let mut cx = Cx {
                        w: &w,
                        level: &mut test_level.level(),
                        events: &mut events,
                    };
                    assert!(goal.can_use(&mut m, &mut cx));
                    goal.start(&mut m, &mut cx);
                    assert_eq!(!m.ai.nav.is_done(), goes, "{label} after {time}");
                    goal.stop(&mut m, &mut cx);
                }
            }
            let mut test_level = crate::health::TestLevel::new(3);
            let mut events = Vec::new();
            let mut cx = Cx {
                w: &w,
                level: &mut test_level.level(),
                events: &mut events,
            };
            let mut away = brute(Vec3::new(0.5, 0.0, 0.5), Some([6, 0, 0]));
            let mut goal = IdleMovement::new([(IdleBehaviour::StrollAroundHome(0.6), 1)]);
            assert!(!goal.can_use(&mut away, &mut cx));
        }),
        "vanilla data is missing"
    );
}
/// `StrollToPoi` only sets `WALK_TARGET`: `MoveToTargetSink(150, 250)` turns to it and
/// keeps its timeout, so a walk home that is renewed every 80 ticks still times out.
#[test]
#[ignore = "daily"]
fn a_renewed_walk_home_keeps_its_timeout() {
    assert!(
        with_built_test_world(&[], build, |w, _| {
            let mut w = w.clone();
            let mut test_level = crate::health::TestLevel::new(3);
            let mut events = Vec::new();
            let mut m = brute(Vec3::new(0.5, 0.0, 0.5), Some([24, 0, 0]));
            let mut goal = IdleMovement::new([(IdleBehaviour::StrollToHome(0.6), 1)]);
            let mut walked = 0;
            loop {
                w.game_time = 1000 + walked;
                let mut cx = Cx {
                    w: &w,
                    level: &mut test_level.level(),
                    events: &mut events,
                };
                if walked == 0 {
                    assert!(goal.can_use(&mut m, &mut cx));
                    goal.start(&mut m, &mut cx);
                } else if !goal.can_continue(&mut m, &mut cx) {
                    break;
                }
                goal.tick(&mut m, &mut cx);
                m.age += 1;
                walked += 1;
                assert!(walked < 1000, "the walk never times out");
            }
            assert!((150..=252).contains(&walked), "{walked}");
        }),
        "vanilla data is missing"
    );
}
/// `SetWalkTargetFromLookTarget.create(speed, 3)`: a hoglin walks toward
/// what it looks at within 8, a piglin does the same unless it sees a
/// loved item, and neither walks to what is already within 3 or past 8.
#[test]
#[ignore = "daily"]
fn a_piglin_and_hoglin_walk_toward_what_they_look_at() {
    let items = crate::items::Items::empty();
    let other = |id: u32, species: Species, x: f64| {
        let mut kind = kind();
        Arc::make_mut(&mut kind).species = species;
        Mob::new(id, kind, Vec3::new(x, 0.0, 0.5), 0.0).seen(None, &items)
    };
    let walker = |species: Species, sees_loved: bool| {
        let mut kind = kind();
        Arc::make_mut(&mut kind).species = species;
        let mut m = Mob::new(1, kind, Vec3::new(0.5, 0.0, 0.5), 0.0);
        m.on_ground = true;
        m.extra.piglin.activity = Activity::Idle;
        m.extra.piglin.sees_loved = sees_loved;
        m
    };
    let near = [other(2, Species::Piglin, 5.5)];
    assert!(
        with_built_test_world(&near, build, |w, _| {
            let mut test_level = crate::health::TestLevel::new(3);
            let mut events = Vec::new();
            let mut cx = Cx {
                w,
                level: &mut test_level.level(),
                events: &mut events,
            };
            let mut hoglin_goal = WalkToLookTarget::new(0.4, false);
            let mut hoglin = walker(Species::Hoglin, false);
            assert!(hoglin_goal.can_use(&mut hoglin, &mut cx), "hoglin at 5");
            hoglin_goal.start(&mut hoglin, &mut cx);
            assert_eq!(hoglin.ai.nav.speed_modifier, 0.4);
            hoglin.position = Vec3::new(4.5, 0.0, 0.5);
            assert!(
                !hoglin_goal.can_continue(&mut hoglin, &mut cx),
                "the target came within 3 blocks: the approach stops"
            );
            // Manhattan, not Euclidean: 2.95 blocks away diagonally is
            // still 4 blocks off, so the approach has not arrived.
            hoglin.position = Vec3::new(2.9, 0.0, 1.9);
            assert!(
                hoglin_goal.can_continue(&mut hoglin, &mut cx),
                "diagonal 4 blocks off: not reached yet"
            );
            hoglin.position = Vec3::new(0.5, 0.0, 0.5);
            assert!(
                hoglin_goal.can_continue(&mut hoglin, &mut cx),
                "still approaching from 5 blocks away"
            );
            let mut piglin_goal = WalkToLookTarget::new(0.6, true);
            let mut piglin = walker(Species::Piglin, false);
            assert!(piglin_goal.can_use(&mut piglin, &mut cx), "piglin at 5");
            let mut admiring = walker(Species::Piglin, true);
            let mut loved_goal = WalkToLookTarget::new(0.6, true);
            assert!(
                !loved_goal.can_use(&mut admiring, &mut cx),
                "seeing a loved item gates the walk off"
            );
        }),
        "vanilla data is missing"
    );
    let close = [other(2, Species::Piglin, 2.0)];
    assert!(
        with_built_test_world(&close, build, |w, _| {
            let mut test_level = crate::health::TestLevel::new(3);
            let mut events = Vec::new();
            let mut m = walker(Species::Hoglin, false);
            let mut cx = Cx {
                w,
                level: &mut test_level.level(),
                events: &mut events,
            };
            let mut goal = WalkToLookTarget::new(0.4, false);
            assert!(
                !goal.can_use(&mut m, &mut cx),
                "already within the close-enough distance"
            );
        }),
        "vanilla data is missing"
    );
    let far = [other(2, Species::Piglin, 20.5)];
    assert!(
        with_built_test_world(&far, build, |w, _| {
            let mut test_level = crate::health::TestLevel::new(3);
            let mut events = Vec::new();
            let mut m = walker(Species::Hoglin, false);
            let mut cx = Cx {
                w,
                level: &mut test_level.level(),
                events: &mut events,
            };
            let mut goal = WalkToLookTarget::new(0.4, false);
            assert!(!goal.can_use(&mut m, &mut cx), "past the look range");
        }),
        "vanilla data is missing"
    );
    // The nearest visible entity is already within 3: it blocks the
    // approach instead of the hoglin picking a farther one.
    let blocked = [
        other(2, Species::Piglin, 2.0),
        other(3, Species::Piglin, 5.5),
    ];
    assert!(
        with_built_test_world(&blocked, build, |w, _| {
            let mut test_level = crate::health::TestLevel::new(3);
            let mut events = Vec::new();
            let mut m = walker(Species::Hoglin, false);
            let mut cx = Cx {
                w,
                level: &mut test_level.level(),
                events: &mut events,
            };
            let mut goal = WalkToLookTarget::new(0.4, false);
            assert!(
                !goal.can_use(&mut m, &mut cx),
                "the nearest entity is already within 3 blocks"
            );
        }),
        "vanilla data is missing"
    );
    // A visible but unreachable target (walled off): no path is forced,
    // and the search backs off instead of re-running every tick.
    fn walled(world: &mut crate::world::World, registry: &horizon_world::registry::BlockRegistry) {
        build(world, registry);
        let stone = registry.default_state("minecraft:stone").unwrap();
        for z in -3..=3 {
            for y in 0..=3 {
                world.set(2, y, z, stone).unwrap();
            }
        }
    }
    let walled_off = [other(2, Species::Piglin, 5.5)];
    assert!(
        with_built_test_world(&walled_off, walled, |w, _| {
            let mut test_level = crate::health::TestLevel::new(3);
            let mut events = Vec::new();
            let mut m = walker(Species::Hoglin, false);
            let mut cx = Cx {
                w,
                level: &mut test_level.level(),
                events: &mut events,
            };
            let mut goal = WalkToLookTarget::new(0.4, false);
            assert!(
                !goal.can_use(&mut m, &mut cx),
                "the target cannot be reached"
            );
            assert!(
                !goal.can_use(&mut m, &mut cx),
                "and the failed search backs off"
            );
        }),
        "vanilla data is missing"
    );
}

/// `InteractWith.of(PIGLIN, 8, ..., 0.6, 2)` and its `PIGLIN_BRUTE` twin:
/// a brute walks to the nearest visible piglin or brute within 8 blocks
/// at 0.6, and goes to neither one already within 2 nor one past 8.
#[test]
#[ignore = "daily"]
fn a_brute_visits_a_nearby_piglin_or_brute() {
    let items = crate::items::Items::empty();
    let other = |id: u32, species: Species, x: f64| {
        let mut kind = kind();
        Arc::make_mut(&mut kind).species = species;
        Mob::new(id, kind, Vec3::new(x, 0.0, 0.5), 0.0).seen(None, &items)
    };
    let near_piglin = [other(2, Species::Piglin, 5.5)];
    assert!(
        with_built_test_world(&near_piglin, build, |w, _| {
            let mut test_level = crate::health::TestLevel::new(3);
            let mut events = Vec::new();
            let mut m = brute(Vec3::new(0.5, 0.0, 0.5), None);
            let mut cx = Cx {
                w,
                level: &mut test_level.level(),
                events: &mut events,
            };
            let mut goal = BruteVisit::new(Species::Piglin);
            assert!(goal.can_use(&mut m, &mut cx), "a piglin 5 blocks away");
            goal.start(&mut m, &mut cx);
            assert_eq!(m.ai.nav.speed_modifier, 0.6, "InteractWith walks at 0.6");
            let mut brute_goal = BruteVisit::new(Species::PiglinBrute);
            assert!(!brute_goal.can_use(&mut m, &mut cx), "no brute is near");
        }),
        "vanilla data is missing"
    );
    let far_piglin_near_brute = [
        other(2, Species::Piglin, 20.5),
        other(3, Species::PiglinBrute, 5.5),
    ];
    assert!(
        with_built_test_world(&far_piglin_near_brute, build, |w, _| {
            let mut test_level = crate::health::TestLevel::new(3);
            let mut events = Vec::new();
            let mut m = brute(Vec3::new(0.5, 0.0, 0.5), None);
            let mut cx = Cx {
                w,
                level: &mut test_level.level(),
                events: &mut events,
            };
            let mut piglin_goal = BruteVisit::new(Species::Piglin);
            assert!(
                !piglin_goal.can_use(&mut m, &mut cx),
                "the piglin is past 8 blocks"
            );
            let mut brute_goal = BruteVisit::new(Species::PiglinBrute);
            assert!(brute_goal.can_use(&mut m, &mut cx), "a brute 5 blocks away");
        }),
        "vanilla data is missing"
    );
    let close_piglin = [other(2, Species::Piglin, 2.0)];
    assert!(
        with_built_test_world(&close_piglin, build, |w, _| {
            let mut test_level = crate::health::TestLevel::new(3);
            let mut events = Vec::new();
            let mut m = brute(Vec3::new(0.5, 0.0, 0.5), None);
            let mut cx = Cx {
                w,
                level: &mut test_level.level(),
                events: &mut events,
            };
            let mut goal = BruteVisit::new(Species::Piglin);
            assert!(
                !goal.can_use(&mut m, &mut cx),
                "already within the close-enough distance"
            );
        }),
        "vanilla data is missing"
    );
    // The piglin twin (`PiglinAi`): a piglin walks to a piglin the same way.
    assert!(
        with_built_test_world(&near_piglin, build, |w, _| {
            let mut test_level = crate::health::TestLevel::new(3);
            let mut events = Vec::new();
            let mut kind = kind();
            Arc::make_mut(&mut kind).species = Species::Piglin;
            let mut m = Mob::new(1, kind, Vec3::new(0.5, 0.0, 0.5), 0.0);
            m.on_ground = true;
            let mut cx = Cx {
                w,
                level: &mut test_level.level(),
                events: &mut events,
            };
            let mut goal = BruteVisit::new(Species::Piglin);
            assert!(
                goal.can_use(&mut m, &mut cx),
                "a piglin 5 blocks away is visited"
            );
        }),
        "vanilla data is missing"
    );
    // Within the path's arrival tolerance (block-Manhattan 2) though past
    // 2 blocks entity-to-entity: no visit starts (it could not advance).
    let stub = [other(2, Species::Piglin, 5.99)];
    assert!(
        with_built_test_world(&stub, build, |w, _| {
            let mut test_level = crate::health::TestLevel::new(3);
            let mut events = Vec::new();
            let mut m = brute(Vec3::new(3.5, 0.0, 0.5), None);
            let mut cx = Cx {
                w,
                level: &mut test_level.level(),
                events: &mut events,
            };
            let mut goal = BruteVisit::new(Species::Piglin);
            assert!(
                !goal.can_use(&mut m, &mut cx),
                "2.49 blocks away but inside the arrival tolerance"
            );
        }),
        "vanilla data is missing"
    );
    // The nearest visible piglin is already close: it blocks the visit
    // instead of the brute picking a farther piglin.
    let blocked = [
        other(2, Species::Piglin, 2.0),
        other(3, Species::Piglin, 5.5),
    ];
    assert!(
        with_built_test_world(&blocked, build, |w, _| {
            let mut test_level = crate::health::TestLevel::new(3);
            let mut events = Vec::new();
            let mut m = brute(Vec3::new(0.5, 0.0, 0.5), None);
            let mut cx = Cx {
                w,
                level: &mut test_level.level(),
                events: &mut events,
            };
            let mut goal = BruteVisit::new(Species::Piglin);
            assert!(
                !goal.can_use(&mut m, &mut cx),
                "the nearest piglin is already within 2 blocks"
            );
        }),
        "vanilla data is missing"
    );
}

/// `PiglinBruteAi.wasHurtBy` erases nothing: a hit does not cost the brute
/// the home it walks back to. `PiglinAi.wasHurtBy` erases
/// CELEBRATE_LOCATION, which is the same field for a piglin.
#[test]
#[ignore = "daily"]
fn a_hit_leaves_the_brutes_home_alone() {
    assert!(
        with_built_test_world(&[], build, |w, _| {
            let mut lr = crate::mobs::world::level_random(5);
            let mut events = Vec::new();
            let mut m = brute(Vec3::new(0.5, 0.0, 0.5), Some([24, 0, 0]));
            piglin_hurt(&mut m, w, &mut lr, &mut events, Who::Mob(999));
            assert_eq!(m.extra.home, Some([24, 0, 0]), "the brute keeps it");
            let mut kind = kind();
            Arc::make_mut(&mut kind).species = Species::Piglin;
            let mut piglin = Mob::new(2, kind, Vec3::new(0.5, 0.0, 0.5), 0.0);
            piglin.extra.home = Some([24, 0, 0]);
            piglin_hurt(&mut piglin, w, &mut lr, &mut events, Who::Mob(999));
            assert_eq!(piglin.extra.home, None, "the piglin drops its celebration");
        }),
        "vanilla data is missing"
    );
}
/// `ATE_RECENTLY` is separate from hunt cooldown and shields in offhand are retained.
#[test]
fn piglin_eat_separate_from_hunt_timer_and_retains_shield() {
    let mut kind = kind();
    Arc::make_mut(&mut kind).species = Species::Piglin;
    let mut piglin = Mob::new(3, kind, Vec3::new(0.5, 0.0, 0.5), 0.0);
    piglin.extra.piglin.hunt_wait = Some(1200);
    eat(&mut piglin);
    assert_eq!(piglin.extra.piglin.hunt_wait, Some(1200));
    assert!(has_eaten_recently(&piglin));
    piglin.extra.set_slot_id(
        horizon_items::equipment::OFFHAND,
        Some("minecraft:shield".into()),
    );
    stop_admiring(&mut piglin);
    assert_eq!(piglin.extra.off_hand_id(), Some("minecraft:shield"));
}
