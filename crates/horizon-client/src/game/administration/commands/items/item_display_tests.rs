//! `/item` on an item display: `ItemDisplay.getSlot`.
use super::*;
use crate::game::game_tests::tests::server_game;

/// `ItemDisplay.getSlot(0)` is the item it shows, which `contents`, `container.0` and `hotbar.0`
/// name (`SlotRanges`). It has no other slot, and a block display has none.
#[test]
#[ignore = "daily"]
fn an_item_displays_slot_is_the_item_it_shows() {
    let mut resources = None;
    let mut game = server_game(&mut resources);
    game.build_registries();
    game.set_allow_commands(true);
    for kind in ["item_display", "block_display"] {
        assert!(game.run_command(&format!("summon {kind} 4.5 200 4.5")));
    }
    let display = game
        .others
        .iter()
        .find(|o| o.kind == "minecraft:item_display")
        .map(|o| o.id)
        .unwrap();
    let shown = |game: &mut Game<'_>| {
        let stack = game.slot_get(&Slot::Display(display));
        stack.map(|s| (s.item.to_string(), s.count))
    };
    let replace = |game: &mut Game<'_>, kind: &str, slot: &str, item: &str| {
        game.run_command(&format!(
            "item replace entity @e[type={kind},limit=1] {slot} with {item}"
        ))
    };
    assert_eq!(shown(&mut game), None);
    for (slot, item, count) in [
        ("contents", "diamond", 3),
        ("container.0", "stone", 1),
        ("hotbar.0", "apple", 2),
    ] {
        let with = format!("{item} {count}");
        assert!(replace(&mut game, "item_display", slot, &with), "{slot}");
        let expected = (format!("minecraft:{item}"), count);
        assert_eq!(shown(&mut game), Some(expected), "{slot}");
    }
    assert!(game.run_command("execute if items entity @e[type=item_display] contents apple"));
    assert!(!game.run_command("execute if items entity @e[type=item_display] contents stone"));
    assert!(!replace(&mut game, "item_display", "container.1", "stone"));
    assert!(!replace(&mut game, "block_display", "contents", "stone"));

    assert!(replace(&mut game, "item_display", "contents", "air"));
    assert_eq!(shown(&mut game), None);
    let saved = game.persist.raw.get(&display).and_then(|t| t.get("item"));
    assert_eq!(saved, None, "an empty item is not saved");
}
