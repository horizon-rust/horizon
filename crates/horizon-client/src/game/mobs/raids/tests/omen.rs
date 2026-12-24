//! ServerPlayer keeps the position where Bad Omen converted, even while
//! another player ticks or the player data moves to another game.
use super::*;
use crate::game::native_guest_turn_tests::with_guests;

fn enter_village(game: &mut Game<'_>, conn: u32, y: i32) {
    let kind = game
        .res
        .mob_types()
        .get("minecraft:villager")
        .unwrap()
        .clone();
    let pos = Vec3::new(3.0, f64::from(y), 5.0);
    let mut villager = Mob::new(100 + conn, kind, pos, 0.0);
    villager.extra.home = Some([3, y, 5]);
    game.mobs.push(villager);
    game.as_guest(conn, |game| {
        game.player.as_mut().unwrap().position = pos;
        assert!(matches!(
            game.omen_tick(&EffectInstance::new("bad_omen", 100, 0)),
            OmenTick::Add(_)
        ));
    })
    .unwrap();
}

fn expire(game: &mut Game<'_>, conn: u32) {
    game.as_guest(conn, |game| {
        game.player.as_mut().unwrap().position = Vec3::new(30.0, 100.0, 5.0);
        game.omen_tick(&EffectInstance::new("raid_omen", 1, 0));
    })
    .unwrap();
}

#[test]
#[ignore = "daily"]
fn overlapping_guest_omens_start_each_raid_at_its_own_village() {
    with_guests(|game| {
        enter_village(game, 12, 64);
        enter_village(game, 13, 192);
        expire(game, 12);
        assert!(game.raiding.raids.nearby([3, 64, 5]).is_some());
        expire(game, 13);
        assert!(game.raiding.raids.nearby([3, 192, 5]).is_some());
    });
}

#[test]
#[ignore = "daily"]
fn a_saved_omen_survives_a_new_game_and_is_consumed_once() {
    let mut saved = None;
    with_guests(|game| {
        enter_village(game, 12, 192);
        saved = game.lan.as_ref().unwrap().hub.guests[0].saved.clone();
    });
    with_guests(|game| {
        game.lan
            .as_mut()
            .unwrap()
            .hub
            .guests
            .update(0, |g| g.saved = saved);
        expire(game, 12);
        let (_, raid) = game.raiding.raids.nearby([3, 192, 5]).unwrap();
        assert_eq!(raid.center, [3, 192, 5]);
        assert!(
            game.lan.as_ref().unwrap().hub.guests[0]
                .saved
                .as_ref()
                .and_then(|p| p.get("raid_omen_position"))
                .is_none()
        );
    });
}
