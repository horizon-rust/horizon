//! Whom a nautilus angers at and whom its charge hits:
//! `NautilusAi.setAngerTarget` and `findNearestValidAttackTarget` with
//! `Sensor.isEntityAttackableIgnoringLineOfSight`, and `ChargeAttack.tick`'s
//! scan of the body's own box with `NautilusAi.ATTACK_TARGET_CONDITIONS`.
use super::hostile_target_tests::pool;
use super::*;
use crate::mobs::world::with_test_world;
use std::sync::Arc;

/// `ChargeAttack.tick` scans the body's own box with `chargeTargeting`,
/// not the remembered `ATTACK_TARGET`: a cow sharing the box takes the
/// hit while the remembered one stands outside it.
#[test]
fn a_charge_hits_the_entity_in_its_box_not_the_remembered_target() {
    let mut seen = None;
    let ran = with_test_world(&[], |_, types| {
        let kind = Arc::new(types.types["minecraft:cow"].clone());
        seen = Some((
            Mob::new(2, kind.clone(), Vec3::new(5.5, 64.0, 0.5), 0.0)
                .seen(None, &crate::items::Items::empty()),
            Mob::new(3, kind, Vec3::new(0.5, 64.0, 0.2), 0.0)
                .seen(None, &crate::items::Items::empty()),
        ));
    });
    let Some((target, bystander)) = seen.filter(|_| ran) else {
        return;
    };
    let mut events = Vec::new();
    let ran = with_test_world(&[target, bystander], |w, types| {
        let mut m = Mob::new(
            1,
            Arc::new(types.types["minecraft:nautilus"].clone()),
            Vec3::new(0.5, 64.0, 0.2),
            0.0,
        );
        m.ai.target = Some(Who::Mob(2));
        let mut goal = Charge::new(0.5);
        let mut test_level = crate::health::TestLevel::new(1);
        let level = &mut test_level.level();
        let mut cx = Cx {
            w,
            level,
            events: &mut events,
        };
        goal.tick(&mut m, &mut cx);
    });
    if !ran {
        return;
    }
    assert!(
        events
            .iter()
            .any(|e| matches!(e, MobEvent::AttackMob { target: 3, .. })),
        "the cow in the box takes the hit: {events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, MobEvent::AttackMob { target: 2, .. })),
        "the remembered cow outside the box is untouched"
    );
}

/// Cows at `at` (ids 2, 3, ...) beside a nautilus in the pool; `hits`
/// are the cows that hurt it, in order, each followed by its brain's
/// `setAngerTarget` when `brain_each_hit`, else all before one brain tick. Answers `ANGRY_AT` and what `find_target` picks
/// with the follow range `follow`, then with `follow_after`.
fn anger(
    at: &[Vec3],
    hits: &[u32],
    follow: f64,
    follow_after: f64,
    wall: bool,
    invisible: bool,
    brain_each_hit: bool,
) -> Option<(Option<Who>, Option<Who>, Option<Who>)> {
    let mut cows = None;
    crate::mobs::world::with_built_test_world(
        &[],
        |_, _| {},
        |_, types| {
            let kind = Arc::new(types.types["minecraft:cow"].clone());
            cows = Some(
                at.iter()
                    .zip(2..)
                    .map(|(&p, id)| {
                        let mut cow = Mob::new(id, kind.clone(), p, 0.0);
                        cow.invisible = invisible;
                        cow.seen(None, &crate::items::Items::empty())
                    })
                    .collect::<Vec<_>>(),
            );
        },
    );
    let cows = cows?;
    let mut out = None;
    crate::mobs::world::with_built_test_world(&cows, pool(wall), |w, types| {
        let kind = Arc::new(types.types["minecraft:nautilus"].clone());
        let mut m = Mob::new(1, kind, Vec3::new(0.5, 62.0, 0.5), 270.0);
        m.fluids.in_water = true;
        m.attrs.follow_range = follow;
        // Within the target cooldown, so only `ANGRY_AT` can answer.
        m.extra.counter = 100;
        let mut test_level = crate::health::TestLevel::new(1);
        let level = &mut test_level.level();
        for &id in hits {
            m.invulnerable = 0;
            assert!(m.damage(level, 1.0, crate::mobs::Damage::mob(id, [0.0; 3])));
            if brain_each_hit {
                set_anger_target(&mut m, w);
            }
        }
        set_anger_target(&mut m, w);
        let mut random = crate::mobs::world::level_random(1);
        let first = find_target(&mut m, w, &mut random);
        m.attrs.follow_range = follow_after;
        let then = find_target(&mut m, w, &mut random);
        out = Some((m.extra.angry_at, first, then));
    });
    out
}

/// `NautilusAi.setAngerTarget` and `findNearestValidAttackTarget`: a hit
/// stores `ANGRY_AT` only for an attacker within the follow range, a wall
/// between them notwithstanding (`isEntityAttackableIgnoringLineOfSight`);
/// a later hit from out of range leaves the stored anger; and an angry
/// target out of range is filtered, not forgotten.
#[test]
fn a_nautilus_angers_only_at_an_attacker_in_its_follow_range() {
    let near = Vec3::new(2.5, 62.0, 0.5);
    let far = Vec3::new(12.5, 62.0, 0.5);
    let behind = Vec3::new(6.5, 62.0, 0.5);
    let (Some(beyond), Some(walled), Some(second), Some(left), Some(unseen)) = (
        anger(&[far], &[2], 10.0, 10.0, false, false, true),
        anger(&[behind], &[2], 10.0, 10.0, true, false, true),
        anger(&[near, far], &[2, 3], 10.0, 10.0, false, false, true),
        anger(&[behind], &[2], 10.0, 4.0, false, false, true),
        anger(&[behind], &[2], 10.0, 10.0, false, true, true),
    ) else {
        return;
    };
    assert_eq!(beyond, (None, None, None), "past the follow range");
    let two = Some(Who::Mob(2));
    assert_eq!(walled, (two, two, two), "line of sight is ignored");
    assert_eq!(second, (two, two, two), "the far hit stores nothing");
    assert_eq!(
        left,
        (two, two, None),
        "out of range: filtered, still angry"
    );
    // An invisible cow with no armour is 7% as visible: 10 blocks shrink to the 2-block floor.
    assert_eq!(unseen, (None, None, None), "invisibility scales the range");
}

/// `AbstractNautilus.hurtServer` tests every hit as it lands: two hits
/// before one brain tick, an in-range one then one from out of range, leave
/// the anger on the first attacker; the other order ends on the second.
#[test]
fn hits_before_one_brain_tick_are_tested_in_the_order_they_landed() {
    let near = Vec3::new(2.5, 62.0, 0.5);
    let far = Vec3::new(12.5, 62.0, 0.5);
    let (Some(in_then_out), Some(out_then_in)) = (
        anger(&[near, far], &[2, 3], 10.0, 10.0, false, false, false),
        anger(&[far, near], &[2, 3], 10.0, 10.0, false, false, false),
    ) else {
        return;
    };
    let (two, three) = (Some(Who::Mob(2)), Some(Who::Mob(3)));
    assert_eq!(
        in_then_out,
        (two, two, two),
        "the far hit does not erase it"
    );
    assert_eq!(out_then_in, (three, three, three));
}

/// `ANGRY_AT` holds the attacker's UUID: a nautilus angry at one player does
/// not chase another the tick selects, and a hit by a player the tick does
/// not see waits for the tick that sees them.
#[test]
fn a_nautilus_stays_angry_at_the_player_who_hit_it_not_the_selected_one() {
    use crate::mobs::player_selection::{PlayerSelection, TickPlayer};
    let (a, b) = ([1, 0, 0, 1], [2, 0, 0, 2]);
    let player = |uuid, x| {
        let mut p = crate::mobs::world::test_player(Vec3::new(x, 62.0, 0.5));
        p.uuid = uuid;
        p
    };
    let seeing = |id| {
        PlayerSelection::new(
            vec![
                TickPlayer {
                    entity_id: 42,
                    connection: Some(7),
                    view: player(a, 2.5),
                },
                TickPlayer {
                    entity_id: 43,
                    connection: Some(8),
                    view: player(b, 3.5),
                },
            ],
            Some(id),
        )
        .expect("two players, one selected")
    };
    let (see_a, see_b) = (seeing(42), seeing(43));
    let mut out = None;
    crate::mobs::world::with_built_test_world(&[], pool(false), |w, types| {
        let world = |selection: &PlayerSelection| {
            let mut world = w.clone();
            world.player = Some(selection.selected().expect("selected").view.clone());
            world
        };
        let (mut wa, mut wb) = (world(&see_a), world(&see_b));
        wa.player_selection = Some(&see_a);
        wb.player_selection = Some(&see_b);
        let kind = Arc::new(types.types["minecraft:nautilus"].clone());
        let mut m = Mob::new(1, kind, Vec3::new(0.5, 62.0, 0.5), 270.0);
        m.fluids.in_water = true;
        m.attrs.follow_range = 10.0;
        // Within the target cooldown, so only `ANGRY_AT` can answer.
        m.extra.counter = 100;
        after_hurt(
            &mut m,
            &crate::mobs::Damage::player([2.5, 62.0, 0.5]),
            Some(a),
        );
        set_anger_target(&mut m, &wb);
        let waited = (m.extra.angry_at, named_players(&m).collect::<Vec<_>>());
        set_anger_target(&mut m, &wa);
        let angry = (m.extra.angry_at, m.extra.angry_player);
        let mut random = crate::mobs::world::level_random(1);
        let targets = (
            find_target(&mut m, &wa, &mut random),
            find_target(&mut m, &wb, &mut random),
        );
        out = Some((
            waited,
            angry,
            targets,
            named_players(&m).collect::<Vec<_>>(),
        ));
    });
    let Some((waited, angry, targets, named)) = out else {
        return;
    };
    assert_eq!(waited, (None, vec![a]), "kept for the tick that sees A");
    assert_eq!(angry, (Some(Who::Player), Some(a)));
    assert_eq!(targets, (Some(Who::Player), None), "B is not A");
    assert_eq!(named, vec![a], "its tick keeps seeing A");
}

/// The events `ChargeAttack.tick` pushes for a nautilus (id 1) at `at` whose
/// `ATTACK_TARGET` is mob 2, with `others` as its tick's snapshot and
/// `teams` its scoreboard teams.
fn charge(
    others: &[crate::mobs::Seen],
    at: Vec3,
    teams: Option<crate::mobs::Teams<'_>>,
) -> Option<Vec<MobEvent>> {
    let mut events = Vec::new();
    let ran = with_test_world(others, |w, types| {
        let mut m = Mob::new(
            1,
            Arc::new(types.types["minecraft:nautilus"].clone()),
            at,
            0.0,
        );
        m.ai.target = Some(Who::Mob(2));
        let mut world = w.clone();
        if let Some(teams) = teams {
            world.teams = std::sync::Arc::new(teams);
        }
        let mut goal = Charge::new(0.5);
        let mut test_level = crate::health::TestLevel::new(1);
        let level = &mut test_level.level();
        let mut cx = Cx {
            w: &world,
            level,
            events: &mut events,
        };
        goal.tick(&mut m, &mut cx);
    });
    ran.then_some(events)
}

/// `TargetingConditions.test`'s `targeter.isAlliedTo(target)`: a mob on the
/// nautilus' team is no combat target, so the charge passes it over for the
/// stranger beside it.
#[test]
fn a_charge_passes_over_a_mob_on_its_own_team() {
    let mut seen = None;
    let ran = with_test_world(&[], |_, types| {
        let kind = Arc::new(types.types["minecraft:cow"].clone());
        seen = Some([
            Mob::new(2, kind.clone(), Vec3::new(0.5, 64.0, 0.2), 0.0)
                .seen(None, &crate::items::Items::empty()),
            Mob::new(3, kind, Vec3::new(0.5, 64.0, 0.2), 0.0)
                .seen(None, &crate::items::Items::empty()),
        ]);
    });
    let Some(others) = seen.filter(|_| ran) else {
        return;
    };
    let mut board = crate::scoreboard::Scoreboard::default();
    board.add_team("t");
    let team = board.team("t").expect("the team it just made").clone();
    let teams = crate::mobs::Teams {
        player: None,
        mobs: [(1, &team), (2, &team)].into_iter().collect(),
    };
    let Some(events) = charge(&others, Vec3::new(0.5, 64.0, 0.2), Some(teams)) else {
        return;
    };
    assert!(
        events
            .iter()
            .any(|e| matches!(e, MobEvent::AttackMob { target: 3, .. })),
        "the stranger in the box takes the hit: {events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, MobEvent::AttackMob { target: 2, .. })),
        "its team mate is untouched"
    );
}

/// `TargetingConditions.test` refuses the targeter itself, and the tick's
/// snapshot holds the nautilus being ticked: its own row in the box is
/// passed over for the cow there.
#[test]
fn a_charge_never_targets_the_nautilus_itself() {
    let mut seen = None;
    let ran = with_test_world(&[], |_, types| {
        let nautilus = Arc::new(types.types["minecraft:nautilus"].clone());
        let cow = Arc::new(types.types["minecraft:cow"].clone());
        seen = Some([
            Mob::new(1, nautilus, Vec3::new(0.5, 64.0, 0.2), 0.0)
                .seen(None, &crate::items::Items::empty()),
            Mob::new(2, cow, Vec3::new(0.5, 64.0, 0.2), 0.0)
                .seen(None, &crate::items::Items::empty()),
        ]);
    });
    let Some(others) = seen.filter(|_| ran) else {
        return;
    };
    let Some(events) = charge(&others, Vec3::new(0.5, 64.0, 0.2), None) else {
        return;
    };
    assert!(
        events
            .iter()
            .any(|e| matches!(e, MobEvent::AttackMob { target: 2, .. })),
        "the cow in the box takes the hit: {events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, MobEvent::AttackMob { target: 1, .. })),
        "it does not ram itself"
    );
}

/// `TargetingConditions.test` reads the player the tick selected: the mode
/// and alliance checks must describe the same player `player_in_range` and
/// `target_info` do, not the one the tick started with.
#[test]
fn the_selected_player_decides_the_combat_conditions() {
    let mut out = None;
    let ran = with_test_world(&[], |w, types| {
        let kind = Arc::new(types.types["minecraft:nautilus"].clone());
        let at = |spectator| {
            let mut p = crate::mobs::world::test_player(Vec3::new(0.5, 64.0, 0.5));
            p.spectator = spectator;
            p
        };
        let mut verdicts = Vec::new();
        for (initial, selected) in [(true, false), (false, true)] {
            let selection = crate::mobs::player_selection::PlayerSelection::new(
                vec![crate::mobs::player_selection::TickPlayer {
                    entity_id: 42,
                    connection: Some(7),
                    view: at(selected),
                }],
                Some(42),
            )
            .expect("one player, selected");
            let mut world = w.clone();
            world.player = Some(at(initial));
            world.player_selection = Some(&selection);
            let mut m = Mob::new(1, kind.clone(), Vec3::new(0.5, 62.0, 0.5), 270.0);
            verdicts.push(combat_target(&mut m, &world, Who::Player, None, false));
        }
        out = Some(verdicts);
    });
    let Some(verdicts) = out.filter(|_| ran) else {
        return;
    };
    assert_eq!(
        verdicts,
        [true, false],
        "the selected player's mode decides, not the initial one's"
    );
}

/// `LivingEntity.canAttack` asks `canBeSeenAsEnemy`, false while
/// `Entity.isInvulnerable`: the charge passes over an `Invulnerable` cow and
/// one in its temporary window for the cow beside them, and an invulnerable
/// player is no combat target.
#[test]
fn a_charge_passes_over_an_invulnerable_target() {
    let mut seen = None;
    let ran = with_test_world(&[], |_, types| {
        let kind = Arc::new(types.types["minecraft:cow"].clone());
        let at = Vec3::new(0.5, 64.0, 0.2);
        let mut flagged = Mob::new(2, kind.clone(), at, 0.0);
        flagged.invulnerable_flag = true;
        let mut window = Mob::new(3, kind.clone(), at, 0.0);
        window.invulnerable_time = 60;
        let items = crate::items::Items::empty();
        seen = Some([
            flagged.seen(None, &items),
            window.seen(None, &items),
            Mob::new(4, kind, at, 0.0).seen(None, &items),
        ]);
    });
    let Some(others) = seen.filter(|_| ran) else {
        return;
    };
    let Some(events) = charge(&others, Vec3::new(0.5, 64.0, 0.2), None) else {
        return;
    };
    assert!(
        events
            .iter()
            .any(|e| matches!(e, MobEvent::AttackMob { target: 4, .. })),
        "the vulnerable cow takes the hit: {events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, MobEvent::AttackMob { target: 2 | 3, .. })),
        "the invulnerable ones are untouched"
    );
    let mut verdicts = None;
    let ran = with_test_world(&[], |w, types| {
        let kind = Arc::new(types.types["minecraft:nautilus"].clone());
        verdicts = Some([false, true].map(|invulnerable| {
            let mut p = crate::mobs::world::test_player(Vec3::new(0.5, 64.0, 0.5));
            p.invulnerable = invulnerable;
            let mut world = w.clone();
            world.player = Some(p);
            let mut m = Mob::new(1, kind.clone(), Vec3::new(0.5, 62.0, 0.5), 270.0);
            combat_target(&mut m, &world, Who::Player, None, false)
        }));
    });
    if ran {
        assert_eq!(
            verdicts,
            Some([true, false]),
            "an invulnerable player is refused"
        );
    }
}

/// `tellNeutralMobsThatIDied` selects `NeutralMob`s only, which
/// `AbstractNautilus` is not: its `ANGRY_AT` outlives the player's death.
#[test]
fn a_dead_player_is_not_forgiven() {
    let mut forgives = None;
    let ran = with_test_world(&[], |_, types| {
        let mut m = Mob::new(
            1,
            Arc::new(types.types["minecraft:nautilus"].clone()),
            Vec3::new(0.5, 64.0, 0.5),
            0.0,
        );
        m.extra.angry_at = Some(Who::Player);
        forgives = Some(crate::mobs::ai::forgives_dead_player(&m));
    });
    if ran {
        assert_eq!(forgives, Some(false));
    }
}
