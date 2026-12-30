//! `LivingEntity.causeFallDamage` hurts nothing in `#fall_damage_immune`: the
//! loaded tag says which mobs those are.
use crate::mobs::world::with_test_world;

#[test]
#[ignore = "daily"]
fn the_vanilla_fall_damage_immune_tag_decides_who_a_fall_hurts() {
    let ran = with_test_world(&[], |_, types| {
        let immune = |id: &str| types.types[id].flags.fall_immune;
        for id in [
            "minecraft:copper_golem",
            "minecraft:iron_golem",
            "minecraft:snow_golem",
            "minecraft:shulker",
            "minecraft:magma_cube",
            "minecraft:cat",
        ] {
            assert!(immune(id), "a fall does not hurt {id}");
        }
        // Only the magma cube is in the tag, not the slime it extends.
        for id in ["minecraft:slime", "minecraft:pig"] {
            assert!(!immune(id), "a fall hurts {id}");
        }
    });
    if !ran {
        eprintln!("skipping: no resources");
    }
}
