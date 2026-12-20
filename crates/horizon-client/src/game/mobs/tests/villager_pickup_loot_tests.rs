//! A villager that cannot pick up loot leaves wanted food on the ground (#20561).
use super::*;
use crate::game::native_entity_refs::tests::with_game;
use horizon_client::items::ItemStack;

#[test]
#[ignore = "daily"]
fn villager_without_can_pick_up_loot_leaves_bread() {
    mod_platform::testing::with_mods(Vec::new().into(), || {
        with_game(|g| {
            g.build_registries();
            g.set_allow_commands(true);
            g.world.chunks.insert(
                (0, 0),
                std::sync::Arc::new(horizon_client::chunk::Chunk::empty(0, 0)),
            );
            // No `CanPickUpLoot` tag at all reads as false (`Mob.readAdditionalSaveData`
            // defaults it to false, unlike a piglin's true), so only the explicit `1b` takes the bread.
            for (nbt, takes) in [("CanPickUpLoot:0b,", false), ("", false), ("CanPickUpLoot:1b,", true)] {
                g.mobs.clear();
                g.dropped.clear();
                let cmd = format!("summon minecraft:villager 0 100 0 {{{nbt}NoAI:1b}}");
                assert!(g.run_command(&cmd), "{cmd}");
                assert_eq!(g.mobs[0].can_pick_up_loot(), takes, "{nbt}");
                let id = g.mobs[0].id;
                g.creatures.ticked.insert(id);
                g.spawn_item(ItemStack::new("minecraft:bread", 1), [0.0, 100.0, 0.0], [0.0; 3], 0);
                g.villager_pickups();
                assert_eq!(g.dropped.is_empty(), takes, "{nbt}");
                assert_eq!(
                    villager::ext(&g.mobs[0]).map_or(0, |e| e.count_item("minecraft:bread")),
                    u32::from(takes),
                    "{nbt}"
                );
            }
        })
    });
}
