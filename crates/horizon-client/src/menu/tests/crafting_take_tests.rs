//! `ResultSlot.remove` counts what was asked for, not the whole stack the
//! result container hands over.
use super::{stack, with_bare_menu, with_menu};
use crate::menu::{Env, Input, Kind, Maps};
use std::cell::Cell;

/// A right click asks for half the result, and `ResultContainer.removeItem`
/// still hands over all of it: vanilla awards `min(amount, count)` = 2 for
/// four planks, not 4.
#[test]
#[ignore = "daily"]
fn a_secondary_click_counts_only_the_amount_it_asked_for() {
    with_menu(Kind::Crafting, |env, menu| {
        menu.creative = false;
        menu.set_slot(env, 1, stack("oak_log", 1));
        assert_eq!(menu.slot(0).map(|s| s.count), Some(4));
        menu.click(env, 0, 1, Input::Pickup).unwrap();
        // The whole result stack goes to the cursor.
        assert_eq!(menu.carried.as_ref().map(|s| s.count), Some(4));
        let counted: Vec<_> = menu
            .crafted_counts
            .iter()
            .map(|(item, count)| (item.to_string(), *count))
            .collect();
        assert_eq!(counted, [("minecraft:oak_planks".to_owned(), 2)]);
    });
}

#[test]
#[ignore = "daily"]
fn a_number_key_take_counts_the_whole_result() {
    with_menu(Kind::Crafting, |env, menu| {
        menu.creative = false;
        menu.set_slot(env, 1, stack("oak_log", 1));
        menu.click(env, 0, 0, Input::Swap).unwrap();
        assert_eq!(menu.player_item(0).map(|s| s.count), Some(4));
        assert_eq!(menu.crafted_counts, [("minecraft:oak_planks".into(), 4)]);
    });
}

struct TestMaps(Cell<i32>);
impl Maps for TestMaps {
    fn with_staged(&self, edit: &mut dyn FnMut(&dyn Maps) -> bool) -> bool {
        let last = self.0.get();
        let accepted = edit(self);
        if !accepted {
            self.0.set(last);
        }
        accepted
    }

    fn state(&self, id: i32) -> Option<(bool, u8)> {
        (id == 0).then_some((false, 0))
    }

    fn derive(&self, id: i32, _scale: bool) -> Option<i32> {
        self.state(id)?;
        self.0.set(self.0.get() + 1);
        Some(self.0.get())
    }
}

/// Landing prediction must find the transferred map, even though ResultSlot
/// processes a second copy, and leave both IDs available for the real click.
#[test]
fn crafting_map_landing_does_not_spend_either_map_id() {
    with_bare_menu(Kind::Crafting, |env, menu| {
        let maps = TestMaps(Cell::new(0));
        let env = Env {
            maps: Some(&maps),
            ..*env
        };
        let mut result = stack("filled_map", 1).unwrap();
        result.data_mut().map_id = Some(0);
        result.data_mut().map_post_processing = Some(1);
        menu.set_slot(&env, 0, Some(result));
        assert_eq!(menu.clone().quick_move_landing(&env, 0), [45]);
        assert_eq!(maps.0.get(), 0);

        menu.click(&env, 0, 0, Input::QuickMove).unwrap();
        let moved = menu.slot(45).unwrap().data().unwrap();
        assert_eq!(moved.map_id, Some(1));
        assert_eq!(moved.map_post_processing, None);
        assert_eq!(maps.0.get(), 2);
    });
}

#[test]
fn cartography_keeps_the_same_processed_result_until_taken() {
    with_bare_menu(Kind::Cartography, |env, menu| {
        let maps = TestMaps(Cell::new(0));
        let env = Env {
            maps: Some(&maps),
            ..*env
        };
        let mut source = stack("filled_map", 1).unwrap();
        source.data_mut().map_id = Some(0);
        menu.set_slot(&env, 0, Some(source));
        menu.set_slot(&env, 1, stack("glass_pane", 1));
        for i in 0..36 {
            menu.set_player_item(i, stack("stone", 64));
        }
        menu.click(&env, 2, 0, Input::QuickMove).unwrap();
        let result = menu.slot(2).unwrap().clone();
        assert_eq!(result.data().unwrap().map_id, Some(1));
        assert_eq!(result.data().unwrap().map_post_processing, None);

        menu.set_player_item(8, None);
        menu.click(&env, 2, 0, Input::QuickMove).unwrap();
        assert_eq!(menu.player_item(8), Some(&result));
        assert_eq!(maps.0.get(), 1);
    });
}
