//! A nautilus's pufferfish target, and the water pool the target tests share.
use super::*;
use std::sync::Arc;

/// A pool from x -8 to 8, with a stone wall at x = 3 when `wall`.
pub(super) fn pool(
    wall: bool,
) -> impl FnOnce(&mut crate::world::World, &horizon_world::registry::BlockRegistry) {
    move |world, registry| {
        let water = registry.default_state("minecraft:water").unwrap();
        let stone = registry.default_state("minecraft:stone").unwrap();
        for cx in -1..2 {
            for cz in -1..1 {
                world
                    .chunks
                    .insert((cx, cz), Arc::new(crate::chunk::Chunk::empty(cx, cz)));
            }
        }
        for x in -8..=18 {
            for y in 60..=66 {
                for z in -4..=4 {
                    let block = if wall && x == 3 { stone } else { water };
                    world.set(x, y, z, block).unwrap();
                }
            }
        }
    }
}

/// `NautilusAi.findNearestValidAttackTarget`: past the cooldown and the
/// level random's 1 in 2, the target is the closest #nautilus_hostiles in
/// water among NEAREST_VISIBLE_LIVING_ENTITIES, so not a pufferfish behind
/// stone. Each seed is a fresh level random.
fn targets(wall: bool, fish_at: Vec3) -> Option<Vec<Option<Who>>> {
    let mut out = None;
    let mut fish = None;
    crate::mobs::world::with_built_test_world(
        &[],
        |_, _| {},
        |_, types| {
            let kind = Arc::new(types.types["minecraft:pufferfish"].clone());
            fish = Some(Mob::new(2, kind, fish_at, 0.0).seen(None, &crate::items::Items::empty()));
        },
    );
    let fish = fish?;
    crate::mobs::world::with_built_test_world(&[fish], pool(wall), |w, types| {
        let kind = Arc::new(types.types["minecraft:nautilus"].clone());
        let picks = (0..16)
            .map(|seed| {
                let mut m = Mob::new(1, kind.clone(), Vec3::new(0.5, 62.0, 0.5), 270.0);
                m.fluids.in_water = true;
                let mut level = crate::mobs::world::level_random(seed);
                find_target(&mut m, w, &mut level)
            })
            .collect();
        out = Some(picks);
    });
    out
}

#[test]
#[ignore = "daily"]
fn a_nautilus_only_targets_a_pufferfish_it_sees() {
    let near = Vec3::new(6.5, 62.0, 0.5);
    // 16 out on x and 3 on z: inside the sensor's box, past range(16).
    let far = Vec3::new(16.5, 62.0, 3.5);
    let (Some(open), Some(walled), Some(beyond)) = (
        targets(false, near),
        targets(true, near),
        targets(false, far),
    ) else {
        return;
    };
    assert!(open.contains(&Some(Who::Mob(2))), "{open:?}");
    assert!(open.iter().all(|t| t.is_none() || *t == Some(Who::Mob(2))));
    assert!(walled.iter().all(Option::is_none), "{walled:?}");
    assert!(beyond.iter().all(Option::is_none), "{beyond:?}");
}
