//! The replay's backlog credit through what drops the replay: a respawn and a level change top a
//! spent credit up to one honest lag burst (140 ticks at 68 each) at most once in 10 minutes, and a
//! reconnect within those 10 minutes comes back with the credit it left with.
use super::pending_move_tests::with_input_context;
use super::*;
use crate::lan::prediction::LagCredit;
use crate::lan::prediction::record::Record;

/// One honest lag burst: 140 ticks at 68 each.
const FLOOR: u32 = 9_520;
/// 10 minutes of hub ticks.
const TEN_MINUTES: u64 = 12_000;

fn spent(hub: &mut Hub) {
    hub.guests.update(0, |g| {
        g.record.get_or_insert_default().lag.left = Some(0);
    });
}

/// Guest 0 leaves at hub tick `now`: the anticheat keeps its credit.
fn keep(hub: &mut Hub, now: u64) {
    let g = &hub.guests[0];
    hub.anticheat
        .as_deref_mut()
        .unwrap()
        .keep_lag_credit(g, now);
}

fn ac(hub: &mut Hub) -> &mut crate::lan::anticheat::Anticheat {
    hub.anticheat.as_deref_mut().unwrap()
}

fn left(hub: &Hub) -> Option<u32> {
    hub.guests[0].record.as_ref().and_then(|r| r.lag.left)
}

#[test]
fn a_respawn_or_a_level_change_tops_a_spent_credit_up_once_in_ten_minutes() {
    let drops: [fn(&mut Hub); 2] = [
        |hub| with_input_context(|ctx| hub.respawn(0, [0.5, 64.0, 0.5], None, ctx)),
        |hub| {
            with_input_context(|ctx| hub.change_level(0, [0.5, 64.0, 0.5], 0.0, None, true, 0, ctx))
        },
    ];
    for (k, drop) in drops.into_iter().enumerate() {
        let (mut hub, _rx) = hub_with_a_guest();
        hub.ticks = 1_000;
        spent(&mut hub);
        drop(&mut hub);
        assert_eq!(left(&hub), Some(FLOOR), "drop {k}: topped up");
        // Spent again at once: the next drop within 10 minutes tops nothing up.
        spent(&mut hub);
        hub.ticks += TEN_MINUTES - 1;
        drop(&mut hub);
        assert_eq!(left(&hub), Some(0), "drop {k}: once in 10 minutes");
        hub.ticks += 1;
        drop(&mut hub);
        assert_eq!(left(&hub), Some(FLOOR), "drop {k}: again after 10 minutes");
        // A credit above the floor is kept as it is.
        hub.guests
            .update(0, |g| g.record.as_mut().unwrap().lag.left = Some(FLOOR + 1));
        hub.ticks += TEN_MINUTES;
        drop(&mut hub);
        assert_eq!(left(&hub), Some(FLOOR + 1), "drop {k}: above the floor");
    }
}

#[test]
fn a_reconnect_within_ten_minutes_comes_back_with_the_credit_it_left_with() {
    let (mut hub, _rx) = hub_with_a_guest();
    hub.set_anticheat(horizon_anticheat::Config::default());
    let uuid = hub.guests[0].uuid;
    // Left with a credit above the floor, spent below it but topped up a minute ago, and spent
    // with no top-up for 10 minutes.
    let leaves = [
        (
            LagCredit {
                left: Some(FLOOR + 68),
                topped_up: None,
            },
            100,
            Some(FLOOR + 68),
        ),
        (
            LagCredit {
                left: Some(0),
                topped_up: Some(50_000 - 1_200),
            },
            100,
            Some(0),
        ),
        (
            LagCredit {
                left: Some(0),
                topped_up: Some(50_000 - TEN_MINUTES),
            },
            100,
            Some(FLOOR),
        ),
    ];
    for (k, (lag, after, back)) in leaves.into_iter().enumerate() {
        hub.guests.update(0, |g| {
            g.replay = None;
            let mut record = Box::<Record>::default();
            record.lag = lag;
            g.record = Some(record);
        });
        keep(&mut hub, 50_000);
        let returned = ac(&mut hub).returning_lag_credit(uuid, 50_000 + after);
        assert_eq!(returned.and_then(|l| l.left), back, "leave {k}");
    }
    // Back more than 10 minutes after leaving: a new player, the full credit.
    keep(&mut hub, 50_000);
    assert_eq!(
        ac(&mut hub).returning_lag_credit(uuid, 50_000 + TEN_MINUTES),
        None
    );
}
