//! `/item` on a projectile: `AbstractArrow.getSlot` and `Fireball.getSlot`.
use super::*;
use crate::game::game_tests::tests::server_game;

/// The item of the only `kind` summoned, read through its `contents` slot.
fn held(game: &mut Game<'_>, kind: &str) -> Option<(String, u32)> {
    let target = match game.tridents.first() {
        Some(trident) if kind == "trident" => Target::Trident(trident.id),
        _ => {
            let id = format!("minecraft:{kind}");
            let mut projectiles = game.creatures.projectiles.iter();
            Target::Projectile(projectiles.find(|p| p.entity_type() == id)?.id)
        }
    };
    let slots = game.slots_named(&Owner::Entity(target), "contents");
    let stack = game.slot_get(slots.first()?)?;
    Some((stack.item.to_string(), stack.count))
}

/// An arrow and a trident hold the stack picking them up gives, a fireball one of the item it is
/// drawn as, and an empty stack puts the entity type's own item back. A snowball has no slot.
#[test]
#[ignore = "daily"]
fn a_projectiles_slot_is_the_item_it_holds() {
    let mut resources = None;
    let mut game = server_game(&mut resources);
    game.build_registries();
    game.set_allow_commands(true);
    let replace = |game: &mut Game<'_>, kind: &str, slot: &str, item: &str| {
        game.run_command(&format!(
            "item replace entity @e[type={kind},limit=1] {slot} with {item}"
        ))
    };
    for (kind, own, kept) in [
        ("arrow", "arrow", 3),
        ("spectral_arrow", "spectral_arrow", 3),
        ("trident", "trident", 3),
        ("small_fireball", "fire_charge", 1),
        ("fireball", "fire_charge", 1),
    ] {
        assert!(game.run_command(&format!("summon {kind} 4.5 200 4.5 {{NoGravity:1b}}")));
        let own = Some((format!("minecraft:{own}"), 1));
        assert_eq!(held(&mut game, kind), own, "{kind}");
        for slot in ["contents", "container.0", "hotbar.0"] {
            assert!(replace(&mut game, kind, slot, "apple 3"), "{kind} {slot}");
            let apple = Some(("minecraft:apple".to_owned(), kept));
            assert_eq!(held(&mut game, kind), apple, "{kind} {slot}");
            assert!(replace(&mut game, kind, slot, "air"), "{kind} {slot}");
            assert_eq!(held(&mut game, kind), own, "{kind} {slot}");
        }
        assert!(!replace(&mut game, kind, "container.1", "stone"), "{kind}");
    }
    assert!(game.run_command("summon snowball 4.5 200 4.5 {NoGravity:1b}"));
    assert!(!replace(&mut game, "snowball", "contents", "stone"));
}

/// `Arrow.setPickupItemStack` runs `updateColor`: the arrow has the effect of its new item.
#[test]
#[ignore = "daily"]
fn an_arrow_given_a_tipped_arrow_carries_its_effect() {
    let mut resources = None;
    let mut game = server_game(&mut resources);
    game.build_registries();
    game.set_allow_commands(true);
    assert!(game.run_command("summon arrow 4.5 200 4.5 {NoGravity:1b}"));
    assert_eq!(game.creatures.projectiles[0].arrow_effect_color(), -1);
    let give = "item replace entity @e[type=arrow,limit=1] contents with ";
    assert!(game.run_command(&format!(
        "{give}tipped_arrow[potion_contents=\"minecraft:poison\"]"
    )));
    assert_ne!(game.creatures.projectiles[0].arrow_effect_color(), -1);
    assert!(game.run_command(&format!("{give}arrow")));
    assert_eq!(game.creatures.projectiles[0].arrow_effect_color(), -1);
}
