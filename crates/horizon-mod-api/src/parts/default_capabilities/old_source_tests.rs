//! Source as mods published for 26.3 wrote it. A change that stops it compiling stops those
//! mods: give what is new a name of its own.
use crate::parts::capabilities::tests::{Marked, ordered_world};
use crate::parts::*;
use crate::parts::tests::here;
use crate::{ENERGY, ITEMS, ModContainer, ModEnergyBuffer, ModEntry, RegistrationContext, Screen};

/// Every field, with no `..Default::default()`.
struct Literals;
#[mod_api::__subscriptions]
impl Hooks for Literals {
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        let press = r.block_key("old:press");
        r.block_container(
            &press,
            ModContainer {
                slots: 2,
                faces: std::array::from_fn(|_| vec![0, 1]),
                inputs: vec![0],
                outputs: vec![1],
                menu: Some("old:press".to_owned()),
            },
        );
        r.block_energy(
            &press,
            ModEnergyBuffer {
                capacity: 1000,
                max_insert: 100,
                max_extract: 0,
                insert_faces: [true; 6],
                extract_faces: [false; 6],
            },
        );
        r.block_part(press, Parts26);
        let cup = r.item_key("old:cup");
        r.item_part(cup, Parts26);
        assert!(r.is_block_capability_registered(&ITEMS, &press));
        assert!(r.is_block_capability_registered(&ENERGY, &press));
    }
}

#[test]
fn full_struct_literals_compile_and_register() {
    let mods: crate::Mods = vec![ModEntry::new("old", Box::new(Literals))].into();
    crate::__private::part_tests::install_parts_fixture(&mods).unwrap();
    let screen = Screen {
        width: 176.0,
        height: 166.0,
        slots: vec![Some([8.0, 18.0]), None],
        inventory_y: 84.0,
        inventory_x: 8.0,
        own_labels: false,
        own_background: false,
        recipe_book: None,
        recipe_book_toggle: None,
    };
    assert_eq!(screen.slots[0], Some([8.0, 18.0]));
}

/// Capability providers that return their handler.
struct Providers;
#[mod_api::__subscriptions]
impl Hooks for Providers {
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        let kind = r.block_entity_type_key("test:ordered");
        r.block_entity_capability(&ITEMS, &kind, |host, at| {
            host.block_entity(at.level, at.pos)?;
            (at.pos[0] == 7).then(|| Box::new(Marked(41)) as _)
        });
        let bin = r.block_key("test:void_bin");
        r.block_capability(&ITEMS, &bin, |_host, at, _state, entity| {
            (entity.is_none() && at.side.is_some()).then(|| Box::new(Marked(5)) as _)
        });
    }
}

#[test]
fn providers_that_return_their_handler_answer_a_lookup() {
    let mods: crate::Mods = vec![ModEntry::new("old", Box::new(Providers))].into();
    crate::__private::install(mods.clone());
    install_parts(&mods, &crate::parts::tests::rule_schema(), |_| false).unwrap();
    mod_vocab::__private::resolve_block_keys(["minecraft:air", "test:void_bin"], |_| {
        horizon_mod_runtime::block_definitions::BlockDefinition::new(&[&Default::default()], 0)
            .map_err(|e| format!("{e:?}"))
    })
    .unwrap();
    mark_game_thread();
    let mut world = ordered_world();
    world.level.set_block([3, 64, 0], "test:void_bin");
    let host: &mut dyn ServerHost = &mut world;
    let mut size = |x, side| {
        let found = here().capability(host, &ITEMS, [x, 64, 0], side)?;
        Some(found.size(host))
    };
    assert_eq!(size(7, None), Some(41));
    assert_eq!(size(9, None), Some(27), "the game answers first");
    assert_eq!(size(3, Some(Direction::Up)), Some(5));
    assert_eq!(size(3, None), None);
}

/// Attached to a block and an item: part methods with the hosts they had, and the flat fields of a placement.
struct Parts26;
#[mod_api::horizon_part]
impl BlockPart for Parts26 {
    fn neighbor_changed(
        &self,
        level: &mut dyn crate::LevelTicksHost,
        event: &mut crate::NeighborChangedEvent,
    ) {
        let pos = [event.pos.x, event.pos.y, event.pos.z];
        if level.has_neighbor_signal(pos) {
            level.schedule_block_tick(pos, event.state.block(), 2);
        }
    }
    fn state_for_placement(
        &self,
        _: &dyn crate::LevelHost,
        event: &mut crate::StateForPlacementEvent,
    ) -> Option<Option<crate::BlockState>> {
        let (yaw, pitch) = (event.context.yaw, event.context.pitch);
        (event.context.sneaking && yaw + pitch > 0.0).then_some(None)
    }
}
#[mod_api::horizon_part]
impl crate::ItemPart for Parts26 {
    fn use_animation(&self, _: &dyn crate::ClientHost, event: &mut crate::UseAnimationEvent<'_>) {
        *event.animation = crate::UseAnimation::Drink;
    }
}

/// The game sets a placement's source; the flat fields repeat it, a dispenser's as
/// `DirectionalPlaceContext.getRotation` gives them.
#[test]
fn a_placements_flat_fields_follow_its_source() {
    use crate::{BlockPos, PlacementContext, PlacementSource};
    let pos = BlockPos::new(0, 0, 0);
    let mut context = PlacementContext::new(pos, Direction::Up, None);
    context.set_source(PlacementSource::Player {
        yaw: 90.0,
        pitch: -30.0,
        sneaking: true,
    });
    let flat = |c: &PlacementContext| (c.yaw, c.pitch, c.sneaking);
    assert_eq!(flat(&context), (90.0, -30.0, true));
    for (direction, yaw) in [
        (Direction::South, 0.0),
        (Direction::West, 90.0),
        (Direction::North, 180.0),
        (Direction::East, 270.0),
        (Direction::Up, -90.0),
        (Direction::Down, -90.0),
    ] {
        let placed = PlacementContext::directional(pos, direction, Direction::Up, None);
        assert_eq!(flat(&placed), (yaw, 0.0, false));
    }
}
