//! A held turn (riding, sleeping) drops the replay but not its backlog credit: the replay that
//! starts again at the teleport ending it goes on with what was left, so dismounting or waking
//! over and over buys no new one.

use super::fuzz::*;
use super::*;
use crate::lan::prediction::turn::{Turn, turn};

#[test]
fn a_held_turn_keeps_the_spent_credit_for_the_next_replay() {
    let Some(f) = fixture() else {
        return;
    };
    let at = [23.5, 5.0, 3.5];
    let body = PlayerMotion::new(&f.motion, Vec3::new(at[0], at[1], at[2])).unwrap();
    let mut record = Record::default();
    let mut replay = None;
    let still = |_: &mut PlayerMotion, _: Keys, _: bool| Ok(());
    let inputs = |held: bool| Turn {
        held,
        waiting: false,
        position: at,
        tolerance: 0.03,
        blatant_speed: 0.25,
    };
    record.teleported(at, false);
    turn(&mut record, &mut replay, &body, inputs(false), still);
    replay.as_deref_mut().expect("a replay").lag_credit = 68;
    // Mounted (or asleep): the replay goes, the credit stays.
    turn(&mut record, &mut replay, &body, inputs(true), still);
    assert!(replay.is_none());
    // Dismounted: the teleport that ends it starts the replay again, with the credit left.
    record.teleported(at, false);
    turn(&mut record, &mut replay, &body, inputs(false), still);
    assert_eq!(replay.as_deref().expect("a replay").lag_credit, 68);
    // A fresh player, never held, starts with the full 200 ticks at 68.
    let (mut record, mut replay) = (Record::default(), None);
    record.teleported(at, false);
    turn(&mut record, &mut replay, &body, inputs(false), still);
    assert_eq!(replay.as_deref().expect("a replay").lag_credit, 13_600);
}

/// A client that keeps every pong back, or answers each 99 ticks late (one short of counting as
/// unanswered), with blocks changing where it goes, flies free only as long as its backlog credit
/// lasts. One that stands where the server has it is never counted.
#[test]
fn late_or_withheld_pongs_and_changes_nearby_excuse_no_longer_than_the_credit() {
    let Some(f) = fixture() else {
        return;
    };
    let at = [23.5, 40.0, 3.5];
    let body = PlayerMotion::new(&f.motion, Vec3::new(at[0], at[1], at[2])).unwrap();
    let still = |_: &mut PlayerMotion, _: Keys, _: bool| Ok(());
    for (flies, late_by) in [false, true]
        .into_iter()
        .flat_map(|flies| [(flies, None), (flies, Some(99))])
    {
        let (mut record, mut replay) = (Record::default(), None);
        record.teleported(at, false);
        let (mut early, mut late) = (0, 0);
        for tick in 1..=600_u64 {
            let x = at[0] + if flies { tick as f64 } else { 0.0 };
            record.changed_near(tick, [x.floor() as i32, 40, 3]);
            record.pinged(tick);
            if let Some(sent) = late_by.and_then(|by| tick.checked_sub(by))
                && sent > 0
            {
                assert!(record.pong(sent, sent));
            }
            record.moved(Some([x, at[1], at[2]]), None, 0);
            record.tick_end(0, false);
            let inputs = Turn {
                held: false,
                waiting: false,
                position: at,
                tolerance: 0.03,
                blatant_speed: 0.25,
            };
            let (over, _) = turn(&mut record, &mut replay, &body, inputs, still);
            let counted = over.map_or(0, |o| o.ticks + o.gross);
            if tick <= 200 {
                early += counted;
            } else if tick > 400 {
                late += counted;
            }
        }
        let case = format!("flies {flies}, late by {late_by:?}");
        assert_eq!(early, 0, "{case}: the lag spike's allowance");
        assert_eq!(late > 0, flies, "counted {late} ticks, {case}");
    }
}

/// An honest client's lag spike: its pongs stop for five seconds while it moves on through blocks
/// the server changed, then they all arrive. Nothing of it is counted, during or after.
#[test]
fn a_lag_spike_with_changes_nearby_is_not_counted() {
    let Some(f) = fixture() else {
        return;
    };
    let at = [23.5, 40.0, 3.5];
    let body = PlayerMotion::new(&f.motion, Vec3::new(at[0], at[1], at[2])).unwrap();
    let still = |_: &mut PlayerMotion, _: Keys, _: bool| Ok(());
    let (mut record, mut replay) = (Record::default(), None);
    record.teleported(at, false);
    let mut x = at[0];
    for tick in 1..=300_u64 {
        let spike = (101..=200).contains(&tick);
        if spike {
            x += 1.0;
            record.changed_near(tick, [x.floor() as i32, 40, 3]);
        }
        record.pinged(tick);
        if !spike {
            // The first answer after the spike answers for the whole of it.
            assert!(record.pong(tick, tick));
        }
        record.moved(Some([x, at[1], at[2]]), None, 0);
        record.tick_end(0, false);
        let inputs = Turn {
            held: false,
            waiting: false,
            position: at,
            tolerance: 0.03,
            blatant_speed: 0.25,
        };
        let (over, _) = turn(&mut record, &mut replay, &body, inputs, still);
        let counted = over.map_or(0, |o| o.ticks + o.gross);
        assert_eq!(counted, 0, "tick {tick}");
    }
}
