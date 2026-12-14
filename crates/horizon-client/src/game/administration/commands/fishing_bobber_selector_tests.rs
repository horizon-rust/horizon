use super::{Dim, Game, Target};
use crate::game::{
    fishing::Hook, native_entity_refs::tests::bind_local_player,
    native_guest_turn_tests::with_guests,
};
use horizon_client::{
    command::{Reader, selector},
    motion::PlayerMotion,
};
use horizon_core::geometry::Vec3;

fn select(game: &mut Game<'_>, raw: &str) -> Vec<Target> {
    let mut reader = Reader::new(raw);
    let parsed = selector::parse(&mut reader, &game.ui.registries, true).unwrap();
    game.select(&parsed)
}

#[test]
#[ignore = "daily"]
fn cast_bobbers_are_selected_once_in_their_owners_level() {
    with_guests(|game| {
        game.build_registries();
        game.set_allow_commands(true);
        game.player = Some(PlayerMotion::new(game.motion, Vec3::new(4.0, 64.0, 4.0)).unwrap());
        bind_local_player(game, 1, 99);
        let at = Vec3::new(6.0, 64.0, 4.0);
        game.install_fishing_hook(Hook::remote(900, at, [0, 0, 0, 900]));

        // The guest casts at the same coordinates, but in the Nether.
        let back = game.enter_command_level(Dim::Nether).unwrap();
        game.lan
            .as_mut()
            .unwrap()
            .hub
            .update_guest(12, |g| g.dimension = Dim::Nether.id().into())
            .unwrap();
        game.as_guest(12, |guest| {
            guest.install_fishing_hook(Hook::remote(901, at, [0, 0, 0, 901]));
        })
        .unwrap();
        let near = "@e[type=fishing_bobber,x=6,y=64,z=4,distance=..1]";
        assert_eq!(select(game, near), [Target::Hook(901)]);
        game.enter_command_level(back);
        assert_eq!(select(game, near), [Target::Hook(900)]);
        assert_eq!(
            select(game, "@e[type=minecraft:fishing_bobber]"),
            [Target::Hook(900), Target::Hook(901)]
        );
        assert!(game.run_command("execute if entity @n[type=minecraft:fishing_bobber]"));
        assert!(game.run_command("kill @e[type=fishing_bobber]"));
        assert!(game.hook.is_none());
        assert!(select(game, "@e[type=fishing_bobber]").is_empty());
    });
}
