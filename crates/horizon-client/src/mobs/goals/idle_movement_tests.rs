use super::*;
use crate::mobs::world::with_built_test_world;
use horizon_world::registry::BlockRegistry;

/// A stone floor and the chunks the pathfinder reads. It is as thick as a stroll's
/// spots go down (`LandRandomPos` climbs out of solid blocks), so a spot is found.
fn floor(world: &mut crate::world::World, registry: &BlockRegistry) {
    let stone = registry.default_state("minecraft:stone").unwrap();
    for cx in -2..2 {
        for cz in -2..2 {
            world
                .chunks
                .insert((cx, cz), Arc::new(crate::chunk::Chunk::empty(cx, cz)));
        }
    }
    for x in -24..24 {
        for z in -24..24 {
            for y in 56..64 {
                world.set(x, y, z, stone).unwrap();
            }
        }
    }
}

/// `RandomStroll` starts whenever there is no walk target. Alone, with nothing
/// to look at, a mob sets off at once unless the shuffle puts `DoNothing` first:
/// 1 time in 3 by weight, 1 in 2 for an armadillo. A brute has no home here.
#[test]
#[ignore = "daily"]
fn idle_brain_mobs_set_off_at_once() {
    let ran = with_built_test_world(&[], floor, |w, types| {
        for (name, share) in [
            ("piglin", 2.0 / 3.0),
            ("piglin_brute", 2.0 / 3.0),
            ("hoglin", 2.0 / 3.0),
            ("zoglin", 2.0 / 3.0),
            ("goat", 2.0 / 3.0),
            ("armadillo", 0.5),
            ("allay", 2.0 / 3.0),
        ] {
            let kind = Arc::new(types.types[&format!("minecraft:{name}")].clone());
            let mut walking = 0;
            for id in 0..300 {
                let at = Vec3::new(0.5, 64.0, 0.5);
                let mut m = Mob::new(id, kind.clone(), at, 0.0);
                m.on_ground = true;
                // Brain strolls do not read it.
                m.ai.no_action_time = 200;
                // A goat with cooldowns is in its idle activity.
                m.extra.memories = vec![
                    ("ram_cooldown_ticks", 600, i64::MAX),
                    ("long_jump_cooling_down", 600, i64::MAX),
                ];
                let mut test_level = crate::health::TestLevel::new(i64::from(id));
                let mut events = Vec::new();
                let mut cx = Cx {
                    w,
                    level: &mut test_level.level(),
                    events: &mut events,
                };
                let mut goals = std::mem::take(&mut m.ai.goals);
                goals.tick(&mut m, &mut cx);
                walking += i32::from(!m.ai.nav.is_done());
            }
            let got = f64::from(walking) / 300.0;
            assert!((got - share).abs() < 0.12, "{name}: {got}, not {share}");
        }
    });
    assert!(ran, "vanilla data is missing");
}

/// While a hoglin walks, its `RunOne` can only start `DoNothing(30, 60)` again and
/// again, so at the end of the walk it waits out the last one. `ArmadilloAi`'s
/// `RunOne` wants `WALK_TARGET` absent: an armadillo sets off again at once.
#[test]
#[ignore = "daily"]
fn a_pause_begun_during_the_walk_outlasts_it() {
    let ran = with_built_test_world(&[], floor, |w, types| {
        let kind = Arc::new(types.types["minecraft:hoglin"].clone());
        for waits_for_walk in [false, true] {
            let mut m = Mob::new(1, kind.clone(), Vec3::new(0.5, 64.0, 0.5), 0.0);
            m.on_ground = true;
            let mut goal = IdleMovement::new([
                (IdleBehaviour::stroll(0.4), 1),
                (IdleBehaviour::DoNothing, 1),
            ]);
            if waits_for_walk {
                goal = goal.waiting_for_walk();
            }
            let mut test_level = crate::health::TestLevel::new(1);
            let mut events = Vec::new();
            let mut cx = Cx {
                w,
                level: &mut test_level.level(),
                events: &mut events,
            };
            while m.ai.nav.is_done() {
                if !goal.can_continue(&mut m, &mut cx) && goal.can_use(&mut m, &mut cx) {
                    goal.start(&mut m, &mut cx);
                }
                m.age += 1;
            }
            goal.tick(&mut m, &mut cx);
            m.nav_stop();
            let mut waited = 0;
            assert!(!goal.can_continue(&mut m, &mut cx));
            while goal.paused(&m) {
                m.age += 1;
                waited += 1;
            }
            assert!(m.ai.nav.is_done());
            if waits_for_walk {
                assert_eq!(waited, 0);
            } else {
                assert!((29..=61).contains(&waited), "{waited}");
            }
        }
    });
    assert!(ran, "vanilla data is missing");
}

/// A brain's pause takes nothing from the mob's `GoalSelector`: a goal that a mod
/// adds behind the idle movement gets its turn while the mob stands still.
#[test]
#[ignore = "daily"]
fn a_later_goal_runs_during_the_pauses() {
    let ran = with_built_test_world(&[], floor, |w, types| {
        for name in ["goat", "armadillo", "piglin_brute", "zoglin", "allay"] {
            let kind = Arc::new(types.types[&format!("minecraft:{name}")].clone());
            let mut m = Mob::new(1, kind, Vec3::new(0.5, 64.0, 0.5), 0.0);
            m.on_ground = true;
            let mut goals = std::mem::take(&mut m.ai.goals);
            let spot = |m: &mut Mob, _: &mut Cx| Some([m.position.x + 3.0, 64.0, 0.5]);
            goals.add(9, Stroll::new(1.0).position(spot).named("mod"));
            let mut test_level = crate::health::TestLevel::new(1);
            let mut events = Vec::new();
            let mut cx = Cx {
                w,
                level: &mut test_level.level(),
                events: &mut events,
            };
            let ran = (0..6000).any(|_| {
                goals.tick(&mut m, &mut cx);
                m.nav_stop();
                m.age += 2;
                goals.is_running("mod")
            });
            assert!(ran, "{name}");
        }
    });
    assert!(ran, "vanilla data is missing");
}

/// `MoveToTargetSink(150, 250)` also ends a walk to another entity that never arrives,
/// however often the target moves on.
#[test]
#[ignore = "daily"]
fn a_walk_to_an_entity_times_out() {
    #[derive(Clone, Debug)]
    struct Chase;
    impl Goal for Chase {
        goal_clone!();
        fn flags(&self) -> u8 {
            MOVE
        }
        fn can_use(&mut self, _: &mut Mob, _: &mut Cx) -> bool {
            true
        }
    }
    let ran = with_built_test_world(&[], floor, |w, types| {
        let kind = Arc::new(types.types["minecraft:allay"].clone());
        let mut m = Mob::new(1, kind, Vec3::new(0.5, 64.0, 0.5), 0.0);
        let mut goal = IdleMovement::new([(IdleBehaviour::Walk(Box::new(Chase)), 1)]);
        let mut test_level = crate::health::TestLevel::new(1);
        let mut events = Vec::new();
        let mut cx = Cx {
            w,
            level: &mut test_level.level(),
            events: &mut events,
        };
        assert!(goal.can_use(&mut m, &mut cx));
        goal.start(&mut m, &mut cx);
        let mut walked = 0;
        while goal.can_continue(&mut m, &mut cx) {
            m.age += 1;
            walked += 1;
            assert!(walked < 1000, "the walk never times out");
        }
        assert!((151..=251).contains(&walked), "{walked}");
    });
    assert!(ran, "vanilla data is missing");
}
