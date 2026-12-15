//! A mod's general entity type is aimed at only when it opted in
//! (`Registrar::set_general_entity_pickable`): the crosshair's ray finds its row by the row's
//! box, the server resolves it for a click packet, and the mod hooks hear its type key. A type
//! that did not opt in (a label, a marker box) stays invisible to all of it.
use super::*;
use crate::game::native_entity_refs::tests::with_game;
use crate::game::remote_vehicles::general_pick;
use horizon_client::chunk::Chunk;
use mod_api::{
    EntitySpawn, GeneralEntityCategory, GeneralSavePolicy, Hooks, LevelRef, Registrar, SpawnBody,
};

/// The fixture mod: a pickable 2 x 1 cart and a label that never opted in.
struct Declare;

#[mod_api::__subscriptions]
impl Hooks for Declare {
    fn register(&self, r: &mut dyn Registrar, _: &mod_api::RegistrationContext) {
        for (path, width) in [("cart", 2.0), ("label", 2.0)] {
            r.declare_general_entity(
                path,
                GeneralEntityCategory::Misc,
                width,
                1.0,
                GeneralSavePolicy::NoSave,
                true,
                8,
                3,
                1,
                &[],
            )
            .unwrap();
        }
        r.set_general_entity_pickable("cart", true).unwrap();
    }
}

fn with_pickables(test: impl FnOnce(&mut Game<'_>, LevelRef)) {
    mod_platform::__private::initialize().expect("test registration requires the mod API runtime");
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::Registration);
    let mods: mod_api::Mods = vec![mod_api::ModEntry::new("mymod", Box::new(Declare))].into();
    mod_platform::testing::with_mods(mods, || {
        with_game(|game| {
            game.options.dedicated = Some(Vec::new());
            game.native_level_opened(crate::game::Dim::Overworld);
            game.build_registries();
            game.reset_entity_residency();
            game.world
                .chunks
                .insert((0, 0), std::sync::Arc::new(Chunk::empty(0, 0)));
            let _world = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
            let level = game.level(game.dim.id()).unwrap();
            test(game, level)
        })
    });
}

fn spawn(game: &mut Game<'_>, level: LevelRef, kind: &str, at: [f64; 3]) -> u32 {
    game.level_spawn_entity(level, kind, at, &EntitySpawn::new(SpawnBody::General))
        .expect("a declared type in a loaded chunk spawns")
        .id()
}

#[test]
#[ignore = "daily"]
fn only_a_type_that_opted_in_is_picked_and_resolved_for_a_click() {
    with_pickables(|game, level| {
        // The unpickable label stands in front of the cart on the same line of sight.
        let label = spawn(game, level, "mymod:label", [0.5, 64.0, 3.5]);
        let cart = spawn(game, level, "mymod:cart", [0.5, 64.0, 5.5]);
        let rows = &game.resident_entities.general.rows;
        let by = |id: u32| rows.iter().find(|r| r.id == id).unwrap();
        assert!(by(cart).pickable());
        assert!(!by(label).pickable());

        let (eye, dir) = ([0.5, 64.5, 0.5], [0.0, 0.0, 1.0]);
        // The ray goes through the label to the cart's near face (z = 4.5).
        let (id, distance, origin) = general_pick(rows, None, eye, dir, 6.0).unwrap();
        assert_eq!(id, cart as i32);
        assert!((distance - 4.0).abs() < 1e-9, "{distance}");
        assert_eq!(origin, [0.5, 64.0, 5.5]);
        // Out of reach, off to the side, and the vehicle the player rides all miss.
        assert_eq!(general_pick(rows, None, eye, dir, 3.0), None);
        assert_eq!(general_pick(rows, None, [3.0, 64.5, 0.5], dir, 6.0), None);
        assert_eq!(general_pick(rows, Some(cart), eye, dir, 6.0), None);

        // The server resolves the pickable row for a click packet, at its own position, and
        // not the label; the mod hooks hear the declared type.
        let (lo, hi, at) = game.object_target(cart as i32).unwrap();
        assert_eq!((lo, hi), ([-0.5, 64.0, 4.5], [1.5, 65.0, 6.5]));
        assert_eq!(at, [0.5, 64.0, 5.5]);
        assert!(game.object_target(label as i32).is_none());
        assert_eq!(
            game.target_type(crate::game::commands::Target::General(cart)),
            "mymod:cart"
        );
        assert!(matches!(
            game.level_entity(cart as i32),
            Some(crate::game::commands::Target::General(id)) if id == cart
        ));
    });
}

#[test]
#[ignore = "daily"]
fn a_rows_dimension_override_sizes_its_pick_box() {
    with_pickables(|game, level| {
        let cart = spawn(game, level, "mymod:cart", [0.5, 64.0, 0.5]);
        let eye = [1.2, 64.5, -4.5];
        let dir = [0.0, 0.0, 1.0];
        let rows = &mut game.resident_entities.general.rows;
        // The declared 2-wide box spans x -0.5..1.5.
        assert!(general_pick(rows, None, eye, dir, 6.0).is_some());
        rows.iter_mut()
            .find(|r| r.id == cart)
            .unwrap()
            .dimensions_override = Some((0.5, 0.5));
        assert_eq!(general_pick(rows, None, eye, dir, 6.0), None);
    });
}
