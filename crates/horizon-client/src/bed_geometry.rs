//! Existing pure bed geometry shared by gameplay and the reusable Mob layer.
use crate::blocks::StateFacts;
use horizon_core::geometry::Vec3;

/// The class every bed block has (`AbstractBedBlock`): a vanilla bed, and any block a mod
/// builds on a bed template (`minecraft:white_bed`), whatever its id.
pub const BED_CLASS: &str = "AbstractBedBlock";
/// `BlockTags.BEDS`.
pub const BEDS_TAG: &str = "minecraft:beds";
/// A block tag mods fill with blocks that are no beds but a sleeper may lie on (furniture put
/// to bed with `start_sleeping`).
pub const SLEEPABLE_TAG: &str = "horizon:sleepable";

/// Whether the block is a bed: `instanceof AbstractBedBlock` or listed in `#minecraft:beds`.
/// `in_tag(tag, block)` answers tag membership. Never goes by the block's id: a mod's beds
/// are not named `*_bed` (beach party's sun lounger).
pub fn is_bed(facts: &StateFacts, in_tag: impl Fn(&str, &str) -> bool) -> bool {
    facts.has_class(BED_CLASS) || in_tag(BEDS_TAG, &facts.name)
}

/// Whether a sleeper can lie on the block: a bed, or a block of `#horizon:sleepable`.
pub fn is_sleep_spot(facts: &StateFacts, in_tag: impl Fn(&str, &str) -> bool) -> bool {
    is_bed(facts, &in_tag) || in_tag(SLEEPABLE_TAG, &facts.name)
}

/// The part of a bed a sleeper lies on: `AbstractBedBlock.getSleepHeight`
/// answers with the shape of the block it is given, and `StrawBedBlock`
/// first walks a head over to its foot, so a straw bed is slept on at its
/// foot's shape while the head's own (the pillow's) is taller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SleepOn {
    /// The head itself: `BedBlock` and every other bed.
    Head,
    /// The foot the straw bed's head lies against.
    Foot,
}

/// `StrawBedBlock.getSleepHeight` then `AbstractBedBlock.getSleepHeight`: the
/// part whose shape the sleeper lies on, or no part at all. A straw bed's
/// head takes its foot's block, and only a foot of the same block will do:
/// with the foot broken, or replaced by something else, the height is empty
/// (`OptionalDouble.empty`) and `LivingEntity.startSleeping` returns false,
/// so nobody lies in the half that is left.
pub fn slept_on(
    bed: &str,
    part: Option<&str>,
    foot: Option<(&str, Option<&str>)>,
) -> Option<SleepOn> {
    if bed != "minecraft:straw_bed" || part != Some("head") {
        return Some(SleepOn::Head);
    }
    match foot {
        Some(("minecraft:straw_bed", Some("foot"))) => Some(SleepOn::Foot),
        _ => None,
    }
}

/// `VoxelShape.max(Axis.Y)` of the boxes the pack gives a block, in the
/// block's own coordinates: the top of the bed, `1.0` for a full cube, and
/// `None` for a shape with nothing in it (`VoxelShape.isEmpty`).
pub fn shape_top(boxes: impl IntoIterator<Item = [f64; 6]>, base_y: f64) -> Option<f64> {
    boxes
        .into_iter()
        .map(|b| b[4] - base_y)
        .fold(None, |top: Option<f64>, y| {
            Some(top.map_or(y, |top| top.max(y)))
        })
}

/// `LivingEntity.setPosToBed`: the middle of the sleeper's block, `0.125`
/// above the top of the shape, which `getSleepHeight` measured from that
/// block's own y.
pub fn pos_to_bed(head: [i32; 3], height: f64) -> Vec3 {
    Vec3::new(
        f64::from(head[0]) + 0.5,
        f64::from(head[1]) + height + 0.125,
        f64::from(head[2]) + 0.5,
    )
}

#[cfg(test)]
mod tests {
    use super::{SleepOn, is_bed, is_sleep_spot, pos_to_bed, shape_top, slept_on};
    use crate::blocks::StateFacts;
    use std::sync::Arc;

    /// A block's facts with a class chain and nothing else.
    fn block(name: &str, classes: &[&str]) -> StateFacts {
        let sound: Arc<str> = Arc::from("");
        StateFacts {
            name: Arc::from(name),
            emission: 0,
            dynamic_light: false,
            dampening: 0,
            skylight_down: false,
            shape_occlusion: false,
            can_occlude: false,
            solid_render: false,
            hardness: 1.0,
            requires_tool: false,
            replaceable: false,
            random_ticks: false,
            block_entity: false,
            render_shape: crate::blocks::RenderShape::Model,
            destroy_overlay: true,
            full_collision: false,
            friction: 0.6,
            explosion_resistance: 1.0,
            item: Arc::from(name),
            pick_item: Arc::from(name),
            sounds: crate::blocks::Sounds {
                volume: 1.0,
                pitch: 1.0,
                break_sound: sound.clone(),
                step: sound.clone(),
                place: sound.clone(),
                hit: sound.clone(),
                fall: sound,
            },
            fluid: crate::blocks::Fluid::None,
            fluid_level: 0,
            fluid_falling: false,
            waterlogged: false,
            random_offset: false,
            outline_offset: false,
            legacy_solid: false,
            sturdy_full: 0,
            classes: classes.iter().map(|c| Arc::from(*c)).collect(),
            outline: Arc::from([]),
            outline_edges: Arc::from([]),
            map_color: 0,
        }
    }

    /// The tags a test world lists: `(tag, block)` pairs.
    fn tags<'a>(listed: &'a [(&'a str, &'a str)]) -> impl Fn(&str, &str) -> bool + 'a {
        move |tag, block| listed.contains(&(tag, block))
    }

    /// A mod's bed is a bed by its class chain (`BedBlock`, `AbstractBedBlock`, `Block`) as the
    /// bed template gives it, not by an id ending in `_bed`: beach party's `beach_sun_lounger`
    /// sleeps, sets the spawn and explodes like any bed, with no tag entry needed.
    #[test]
    fn a_mod_block_on_a_bed_template_is_a_bed_whatever_its_id() {
        let lounger = block(
            "beachparty:beach_sun_lounger",
            &["BedBlock", "AbstractBedBlock", "Block"],
        );
        assert!(is_bed(&lounger, tags(&[])));
        assert!(is_sleep_spot(&lounger, tags(&[])));
        // A look-alike id is no bed without the class.
        let fake = block("beachparty:fake_bed", &["Block"]);
        assert!(!is_bed(&fake, tags(&[])));
        assert!(!is_sleep_spot(&fake, tags(&[])));
    }

    /// `#minecraft:beds` still makes a bed (`getBedOrientation`, the villagers' POI), also for a
    /// block with no bed class.
    #[test]
    fn the_beds_tag_makes_a_bed() {
        let towel = block("beachparty:beach_towel", &["Block"]);
        let listed = [("minecraft:beds", "beachparty:beach_towel")];
        assert!(is_bed(&towel, tags(&listed)));
        assert!(!is_bed(&towel, tags(&[("minecraft:beds", "other:bed")])));
    }

    /// A block of `#horizon:sleepable` is slept on but is no bed: villagers, spawn rules and the
    /// beds' rules do not see it (`is_bed` stays false).
    #[test]
    fn a_sleepable_block_is_a_spot_not_a_bed() {
        let chair = block(
            "immersive_furniture:furniture",
            &["BaseEntityBlock", "Block"],
        );
        let listed = [("horizon:sleepable", "immersive_furniture:furniture")];
        assert!(is_sleep_spot(&chair, tags(&listed)));
        assert!(!is_bed(&chair, tags(&listed)));
        assert!(!is_sleep_spot(&chair, tags(&[])));
        // A tag of another name does not count.
        let other = [("minecraft:sleepable", "immersive_furniture:furniture")];
        assert!(!is_sleep_spot(&chair, tags(&other)));
    }

    /// `StrawBedBlock.getSleepHeight`: a straw bed's head is slept on at its
    /// foot, and one whose foot is gone - or is not a straw bed's foot any
    /// more - has no height, so `startSleeping` gives up on it.
    #[test]
    fn a_straw_beds_head_is_slept_on_at_its_foot() {
        let straw = "minecraft:straw_bed";
        assert_eq!(slept_on(straw, Some("head"), None), None, "missing foot");
        assert_eq!(
            slept_on(straw, Some("head"), Some((straw, None))),
            None,
            "missing foot part"
        );
        assert_eq!(
            slept_on(straw, Some("head"), Some((straw, Some("foot")))),
            Some(SleepOn::Foot)
        );
        assert_eq!(
            slept_on(straw, Some("head"), Some((straw, Some("head")))),
            None,
            "a head facing another head"
        );
        assert_eq!(
            slept_on(straw, Some("head"), Some(("minecraft:oak_planks", None))),
            None,
            "the foot was replaced"
        );
        assert_eq!(
            slept_on(
                straw,
                Some("head"),
                Some(("minecraft:red_bed", Some("foot")))
            ),
            None,
            "the foot is another bed"
        );
        assert_eq!(
            slept_on(straw, Some("foot"), None),
            Some(SleepOn::Head),
            "a straw bed's foot sleeps on its own shape"
        );
        assert_eq!(
            slept_on("minecraft:red_bed", Some("head"), None),
            Some(SleepOn::Head),
            "an ordinary bed's head is its own shape"
        );
    }

    /// `AbstractBedBlock.getSleepHeight`: the tallest box of the shape, from
    /// the block's own y; a shape with nothing in it has no height.
    #[test]
    fn the_height_is_the_top_of_the_shape() {
        // The boxes are the pack's, in world space, as `outline_boxes` gives them.
        let bed = [[10.0, 70.0, 5.0, 11.0, 70.5625, 6.0]];
        assert_eq!(shape_top(bed, 70.0), Some(0.5625));
        let pillow = [[10.0, 70.0, 5.0, 11.0, 70.6875, 6.0]];
        assert_eq!(shape_top(pillow, 70.0), Some(0.6875));
        let two = [
            [10.0, 70.0, 5.0, 11.0, 70.5625, 6.0],
            [10.0, 70.0, 5.0, 10.5, 70.25, 5.5],
        ];
        assert_eq!(shape_top(two, 70.0), Some(0.5625), "the tallest box");
        assert_eq!(shape_top([], 70.0), None, "a bed with no shape");
    }

    /// `setPosToBed`: `0.125` above the height, in the middle of the block.
    /// A straw bed's head slept on a foot `7/16` tall at y 70 puts the player
    /// at 70.5625, where the head's own `9/16` (or the flat 0.5625 every bed
    /// was given) had them at 70.6875.
    #[test]
    fn the_sleeper_lies_an_eighth_above_the_shape() {
        let at = pos_to_bed([10, 70, 5], 0.4375);
        assert_eq!((at.x, at.y, at.z), (10.5, 70.5625, 5.5));
        assert_eq!(pos_to_bed([10, 70, 5], 0.5625).y, 70.6875);
    }
}
