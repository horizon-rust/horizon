//! A command that goes to every region, and a region that splits before or after it has run it.
use super::tests::{region_of_two_far_players, spare_game};
use super::*;
use crate::game::native_guest_turn_tests::guest;

/// The levels of the players 12 and 13, in the games that hold them.
fn levels<const N: usize>(games: [&Game<'_>; N]) -> [i32; 2] {
    let guests = games.map(|g| &g.lan.as_ref().unwrap().hub.guests);
    [12, 13].map(|conn| {
        let guest = (guests.iter().flat_map(|g| g.iter())).find(|g| g.conn == conn);
        guest.expect("in one of them").xp_level
    })
}

/// The server's game over the region and the `live` ones, without players.
fn server_of(region: &mut Game<'_>, live: Vec<RegionId>) -> Box<Game<'static>> {
    let host = region.lan.as_ref().unwrap();
    host.hub.publish_roster();
    let shell = host.region_shell();
    let mut server = spare_game(region);
    server.copy_world_settings_from(region);
    server.lan = Some(shell);
    server.regions.worker = false;
    server.regions.tasks = Arc::clone(&region.regions.tasks);
    server.regions.tasks.set_live(live);
    server
}

/// The server's game sends the command to the region and to another one (50). `test` gets the region, and the half that
/// split off it after `before`.
fn split_after(
    before: impl FnOnce(&mut Game<'_>),
    test: impl FnOnce(&mut Game<'_>, &mut Game<'_>, RegionId),
) {
    region_of_two_far_players(|region, spare, _, spares| {
        spares.give(spare);
        let mut server = server_of(region, vec![7, 50]);
        server.console_run_line("experience add @a 5 levels");
        before(region);
        let born = region.region_topology().born.into_iter().next();
        let mut born = born.expect("the far player's half");
        test(region, &mut born.game, born.id);
    });
}

#[test]
#[ignore = "daily"]
fn a_command_that_waits_in_a_region_that_splits_runs_in_both_halves() {
    crate::game::region_teleport_tests::on_server_stack(|| {
        split_after(
            |_| {},
            |a, b, _| {
                a.run_queued_tasks();
                b.run_queued_tasks();
                assert_eq!(levels([a, b]), [5, 5]);
            },
        );
    });
}

/// The new half then takes in a region where the command still waits.
#[test]
#[ignore = "daily"]
fn a_command_a_region_ran_before_it_split_does_not_run_again_in_the_new_half() {
    crate::game::region_teleport_tests::on_server_stack(|| {
        split_after(
            |region| {
                region.run_queued_tasks();
            },
            |a, b, born| {
                let tasks = Arc::clone(&b.regions.tasks);
                assert!(tasks.merge_would_repeat(born, 50), "they wait");
                tasks.merge_region(50, born);
                b.run_queued_tasks();
                assert_eq!(levels([a, b]), [5, 5]);
            },
        );
    });
}

/// The watchdog lets a region go that splits before (`split_first`) or after that, in the tick it never ends: nobody is
/// given the new half, so nothing may wait for it.
fn let_go_around_a_split(split_first: bool) {
    region_of_two_far_players(|region, spare, shared, spares| {
        spares.give(spare);
        let mut server = server_of(region, vec![7]);
        let mut slot = Slot::new(spare_game(region), 7);
        std::mem::forget(slot.game.take());
        region.regions.abandoned = Some(Arc::clone(&slot.cell.abandoned));
        let mut set = ResidentSet {
            games: vec![slot],
            lent: Arc::default(),
            shared: Arc::clone(&shared),
        };
        let split = |region: &mut Game<'_>| {
            let born = region.region_topology().born;
            assert_eq!(born.len(), 1, "the far player's half");
            std::mem::forget(born);
        };
        if split_first {
            split(region);
            assert_eq!(server.regions.tasks.live().len(), 2);
        }
        server.let_region_go(&mut set, 0, None, "its tick hangs (test)");
        if split_first {
            let owner = shared.map.owner_of_chunk((300, 0));
            assert!(owner.is_none(), "nobody can load the ground");
        } else {
            split(region);
        }
        assert!(server.regions.tasks.live().is_empty());
    });
}

#[test]
#[ignore = "daily"]
fn a_half_that_never_arrives_goes_with_the_region_it_split_off() {
    crate::game::region_teleport_tests::on_server_stack(|| let_go_around_a_split(true));
}

#[test]
#[ignore = "daily"]
fn a_region_that_was_let_go_adds_no_half() {
    crate::game::region_teleport_tests::on_server_stack(|| let_go_around_a_split(false));
}

/// The player 12 logs in again while their region still has them: the command finds them there alone.
#[test]
#[ignore = "daily"]
fn a_command_reaches_who_is_logging_in_again() {
    crate::game::region_teleport_tests::on_server_stack(|| {
        region_of_two_far_players(|region, _, _, _| {
            let mut server = server_of(region, vec![7]);
            (server.lan.as_mut().unwrap().hub.guests).push(guest(14, 12));
            server.console_run_line("experience add @a 5 levels");
            region.run_queued_tasks();
            assert_eq!(levels([region]), [5, 5]);
        });
    });
}

/// The player 12 left before their region ran the command, and came back to the server's game, which had run it. From
/// there they go to a region made for them.
#[test]
#[ignore = "daily"]
fn a_command_goes_after_who_came_back_into_a_new_region() {
    crate::game::region_teleport_tests::on_server_stack(|| {
        region_of_two_far_players(|region, mut new, _, _| {
            let mut server = server_of(region, vec![7]);
            server.console_run_line("experience add @a 5 levels");
            new.lan = Some(server.lan.as_ref().unwrap().region_shell());
            new.copy_world_settings_from(region);
            new.regions.tasks = Arc::clone(&region.regions.tasks);
            let mut back = guest(14, 12);
            back.placed = true;
            new.lan.as_mut().unwrap().hub.guests.push(back);
            server.region_born(&mut new, 60);
            new.run_queued_tasks();
            let guests = &new.lan.as_ref().unwrap().hub.guests;
            assert_eq!(guests.iter().next().unwrap().xp_level, 5);
        });
    });
}
