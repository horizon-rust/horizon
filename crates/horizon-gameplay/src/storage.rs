//! Container opening statistics and chest connection rules.
use horizon_client::containers::{ChestHalf, is_chest_block, is_shulker_block};

/// The custom statistic a container block's `useWithoutItem` awards when it
/// opens: `ChestBlock.getOpenChestStat` is `Stats.OPEN_CHEST` for every chest
/// block (`CopperChestBlock` extends `ChestBlock` and does not override it),
/// with `TrappedChestBlock`'s `TRIGGER_TRAPPED_CHEST` the only override;
/// `BarrelBlock` awards `OPEN_BARREL`, `ShulkerBoxBlock` `OPEN_SHULKER_BOX`,
/// and a hopper, dropper or dispenser `INSPECT_HOPPER`/`_DROPPER`/`_DISPENSER`.
/// The ender chest's `OPEN_ENDERCHEST` comes from its own path.
pub fn open_stat(name: &str) -> Option<&'static str> {
    match name {
        "minecraft:trapped_chest" => Some("trigger_trapped_chest"),
        "minecraft:barrel" => Some("open_barrel"),
        "minecraft:hopper" => Some("inspect_hopper"),
        "minecraft:dropper" => Some("inspect_dropper"),
        "minecraft:dispenser" => Some("inspect_dispenser"),
        n if is_chest_block(n) => Some("open_chest"),
        n if is_shulker_block(n) => Some("open_shulker_box"),
        _ => None,
    }
}

/// A chest block state's half: its block, `type` and `facing`.
pub fn chest_half(state: &horizon_world::chunk::BlockState) -> Option<ChestHalf<'_>> {
    Some(ChestHalf {
        block: &state.name,
        kind: state.properties.get("type")?,
        facing: state.properties.get("facing")?,
    })
}
pub fn facing_step(facing: &str) -> (i32, i32) {
    match facing {
        "north" => (0, -1),
        "south" => (0, 1),
        "west" => (-1, 0),
        _ => (1, 0),
    }
}

/// `ChestBlock.getConnectedBlockPos` for a chest whose `type` is not single:
/// where its other half belongs, whatever stands there now.
pub fn chest_connected_pos(
    state: &horizon_world::chunk::BlockState,
    pos: [i32; 3],
) -> Option<[i32; 3]> {
    if !is_chest_block(&state.name) {
        return None;
    }
    let (dx, dz) = chest_half(state)?.connected_step()?;
    Some([pos[0] + dx, pos[1], pos[2] + dz])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn double_chest_halves_connect_around_the_facing() {
        let half = |kind, facing| ChestHalf {
            block: "minecraft:chest",
            kind,
            facing,
        };
        // A left half facing north connects east, a right half west.
        assert_eq!(half("left", "north").connected_step(), Some((1, 0)));
        assert_eq!(half("right", "north").connected_step(), Some((-1, 0)));
        assert_eq!(half("left", "south").connected_step(), Some((-1, 0)));
        assert_eq!(half("right", "east").connected_step(), Some((0, -1)));
        assert_eq!(half("single", "east").connected_step(), None);
    }
    #[test]
    fn copper_chests_join_like_chests() {
        let half = |block, kind| ChestHalf {
            block,
            kind,
            facing: "north",
        };
        for block in [
            "minecraft:chest",
            "minecraft:trapped_chest",
            "minecraft:copper_chest",
            "minecraft:waxed_weathered_copper_chest",
        ] {
            assert!(is_chest_block(block));
            assert!(half(block, "left").pairs_with(&half(block, "right")));
        }
        // ChestBlock.combine needs the same block on both halves.
        let copper = half("minecraft:copper_chest", "left");
        assert!(!copper.pairs_with(&half("minecraft:exposed_copper_chest", "right")));
        assert!(!is_chest_block("minecraft:ender_chest"));
    }
    #[test]
    fn shulker_boxes_are_recognised_by_name() {
        assert!(is_shulker_block("minecraft:red_shulker_box"));
        assert!(is_shulker_block("minecraft:shulker_box"));
        assert!(!is_shulker_block("minecraft:chest"));
    }
}
