//! A glide's turn in the hub ([`Hub::anticheat_glide`]): a line in the anticheat log, not more
//! than one in a while, none in a grace window, and no violation level.
use super::*;
use crate::lan::prediction::Over;
use horizon_anticheat::{Check, Config, GraceReason};

#[test]
fn a_glide_off_is_logged_now_and_then_and_counts_for_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("anticheat.log");
    let (mut hub, _rx) = hub_with_a_guest();
    hub.set_anticheat(Config {
        log: log.to_str().unwrap().to_owned(),
        ..Config::default()
    });
    let conn = hub.guests[0].conn;
    let over = Over {
        ticks: 1,
        weight: 5.0,
        ..Over::default()
    };
    let glide = |hub: &mut Hub, tick| {
        hub.ticks = tick;
        hub.anticheat_glide(conn, &over, "minecraft:overworld", "none");
    };
    for tick in [100, 101, 139, 140] {
        glide(&mut hub, tick);
    }
    hub.ticks = 180;
    hub.anticheat_grace(0, GraceReason::Teleport);
    glide(&mut hub, 180);
    let level = hub.guests[0]
        .anticheat
        .vl(&Config::default(), Check::Prediction, hub.ticks);
    assert_eq!(level, 0.0);
    assert!(hub.guests[0].left_reason.is_empty());
    hub.anticheat = None;
    let text = std::fs::read_to_string(&log).unwrap();
    let lines = text
        .lines()
        .filter(|l| l.contains(" gliding, would fail prediction: "))
        .count();
    assert_eq!(lines, 2, "at 100 and 140: {text}");
}
