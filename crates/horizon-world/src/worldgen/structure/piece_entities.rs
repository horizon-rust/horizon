//! Entities a content mod's data places as a vanilla (non-jigsaw) structure piece generates: what a
//! mod's mixin at the tail of `StructurePiece.postProcess` does with `addFreshEntity` (Friends and
//! Foes' tuff golem in a stronghold library). A rule names the piece type, a chance, the entity, the
//! piece-local positions to choose from and how the entity turns and what it holds; it is placed at
//! most once per piece, and draws from the piece's random after the piece's own blocks, in this order:
//! the chance (`nextFloat() <= chance`), the position (`nextInt(positions)`), the turn
//! (`nextInt(turns)`), then the held item's enchantment levels.
use super::legacy::{PieceContext, PieceFrame, Result};
use super::processor::ProcessorRandom;
use horizon_core::nbt::{Compound, Tag};
use std::sync::OnceLock;

/// The held item of a rule's entity.
#[derive(Clone, Debug, PartialEq)]
pub struct HeldItem {
    pub item: String,
    /// `EnchantmentHelper.enchantItem(random, stack, level, false)` with the level drawn from
    /// `min..=max` (`Mth.randomBetweenInclusive`): the game picks the enchantments when it loads the
    /// entity, where it has the enchantment data.
    pub enchant_levels: Option<(i32, i32)>,
}

/// One entity a piece places.
#[derive(Clone, Debug, PartialEq)]
pub struct PieceEntityRule {
    /// The `StructurePieceType` id (`minecraft:shli`, a stronghold library).
    pub piece: String,
    /// The piece places it when `nextFloat() <= chance`; always when absent.
    pub chance: Option<f32>,
    pub entity: String,
    /// Piece-local `[x, y, z]` (`StructurePiece.getWorldPos`); the entity stands at their block's
    /// centre in x and z.
    pub positions: Vec<[i32; 3]>,
    /// `Some(n)`: the entity's yaw is `360 / n * nextInt(n)`.
    pub turns: Option<i32>,
    /// The entity's own saved fields, under `id`, `Pos` and `Rotation`.
    pub nbt: Compound,
    pub main_hand: Option<HeldItem>,
}

static RULES: OnceLock<Vec<PieceEntityRule>> = OnceLock::new();
static EMPTY: Vec<PieceEntityRule> = Vec::new();

#[cfg(test)]
thread_local! {
    static TEST_RULES: std::cell::Cell<Option<&'static Vec<PieceEntityRule>>> =
        const { std::cell::Cell::new(None) };
}

/// Install the process-wide rules once, before any world generates; a second call keeps the first.
pub fn install(rules: Vec<PieceEntityRule>) -> std::result::Result<(), Vec<PieceEntityRule>> {
    RULES.set(rules)
}

/// The installed rules, in registry order.
pub fn rules() -> &'static [PieceEntityRule] {
    #[cfg(test)]
    if let Some(rules) = TEST_RULES.get() {
        return rules;
    }
    RULES.get().unwrap_or(&EMPTY)
}

/// The rule's entity as the piece places it, drawing as the module's description says; `None` when
/// the chance declined it. `frame` is the piece's own, which turns local positions into the world's.
pub fn plan(
    rule: &PieceEntityRule,
    frame: &PieceFrame,
    random: &mut dyn ProcessorRandom,
) -> Option<Compound> {
    if let Some(chance) = rule.chance
        && random.float() > chance
    {
        return None;
    }
    let [x, y, z] = *rule
        .positions
        .get(random.int(rule.positions.len() as i32) as usize)?;
    let [bx, by, bz] = frame.world_pos(x, y, z);
    let yaw = rule.turns.map_or(0.0, |turns| {
        (360.0 / turns as f32) * random.int(turns) as f32
    });
    let levels = rule.main_hand.as_ref().and_then(|held| {
        held.enchant_levels
            .map(|(min, max)| random.int(max - min + 1) + min)
    });
    let mut nbt = rule.nbt.clone();
    nbt.insert("id".into(), Tag::String(rule.entity.as_str().into()));
    nbt.insert(
        "Pos".into(),
        Tag::List(
            [
                f64::from(bx as f32 + 0.5),
                f64::from(by),
                f64::from(bz as f32 + 0.5),
            ]
            .map(|v| Tag::Double(v.to_bits()))
            .to_vec(),
        ),
    );
    nbt.insert(
        "Rotation".into(),
        Tag::List(vec![
            Tag::Float(yaw.to_bits()),
            Tag::Float(0.0f32.to_bits()),
        ]),
    );
    if let Some(held) = &rule.main_hand {
        let mut equipment = match nbt.get(&"equipment".into()) {
            Some(Tag::Compound(map)) => map.clone(),
            _ => Compound::new(),
        };
        equipment.insert(
            "mainhand".into(),
            Tag::compound([
                ("id", Tag::String(held.item.as_str().into())),
                ("count", Tag::Int(1)),
            ]),
        );
        nbt.insert("equipment".into(), Tag::Compound(equipment));
        if let Some(levels) = levels {
            nbt.insert(ENCHANT_MAIN_HAND.into(), Tag::Int(levels));
        }
    }
    Some(nbt)
}

/// The key a placed entity carries until the game loads it: the levels to enchant its main hand
/// item with (`EnchantmentHelper.enchantItem`, no treasure), which need the enchantment data the
/// worldgen threads do not hold.
pub const ENCHANT_MAIN_HAND: &str = "horizon:enchant_main_hand";

/// Runs `rule` for `piece` just after its `postProcess`: whether an entity was added (the piece then
/// places no more of this rule).
pub fn place(rule: &PieceEntityRule, frame: &PieceFrame, c: &mut PieceContext<'_>) -> Result<bool> {
    let Some(nbt) = plan(rule, frame, c.random) else {
        return Ok(false);
    };
    c.world.entity(nbt)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worldgen::structure::legacy::PieceFrame;
    use horizon_core::{
        bounding_box::BoundingBox,
        geometry::Direction,
        random::{LegacyRandom, RandomSource},
    };

    fn rule() -> PieceEntityRule {
        PieceEntityRule {
            piece: "minecraft:shli".into(),
            chance: Some(0.75),
            entity: "ruby:golem".into(),
            positions: vec![[5, 1, 4], [5, 1, 6], [5, 1, 8], [5, 1, 10]],
            turns: Some(4),
            nbt: Compound::from_iter([("Pose".into(), Tag::Int(5))]),
            main_hand: Some(HeldItem {
                item: "minecraft:book".into(),
                enchant_levels: Some((1, 30)),
            }),
        }
    }
    fn frame(direction: Direction) -> PieceFrame {
        PieceFrame::new(
            BoundingBox::new([100, 40, 200], [113, 50, 214]),
            Some(direction),
        )
    }
    fn doubles(tag: Option<&Tag>) -> Vec<f64> {
        match tag {
            Some(Tag::List(list)) => list
                .iter()
                .map(|t| match t {
                    Tag::Double(bits) => f64::from_bits(*bits),
                    other => panic!("{other:?}"),
                })
                .collect(),
            other => panic!("{other:?}"),
        }
    }

    /// The draws are the original's: `nextFloat() <= 0.75`, `nextInt(4)` for the spot, `nextInt(4)`
    /// for the turn, `nextInt(30) + 1` for the book; the entity stands in the middle of the block
    /// `getWorldPos(5, 1, z)` names, whichever way the piece faces.
    #[test]
    fn a_rule_draws_in_the_originals_order_and_places_in_piece_coordinates() {
        let rule = rule();
        let mut placed = 0;
        for seed in 0..200 {
            for direction in [
                Direction::North,
                Direction::East,
                Direction::South,
                Direction::West,
            ] {
                let frame = frame(direction);
                let seed = seed * 2_654_435_761_i64 + 12_345;
                let mut ours = LegacyRandom::new(seed);
                let mut theirs = LegacyRandom::new(seed);
                let planned = plan(&rule, &frame, &mut ours);
                if theirs.next_float() > 0.75 {
                    assert!(
                        planned.is_none(),
                        "seed {seed}: declined draws only the chance"
                    );
                    assert_eq!(ours.next_long(), theirs.next_long());
                    continue;
                }
                placed += 1;
                let nbt = planned.expect("chance passed");
                let spot = theirs.next_int_bound(4).unwrap() as usize;
                let turn = theirs.next_int_bound(4).unwrap();
                let levels = theirs.next_int_bound(30).unwrap() + 1;
                assert_eq!(ours.next_long(), theirs.next_long(), "no other draws");
                let [x, y, z] = rule.positions[spot];
                let [bx, by, bz] = frame.world_pos(x, y, z);
                assert_eq!(
                    doubles(nbt.get(&"Pos".into())),
                    [f64::from(bx) + 0.5, f64::from(by), f64::from(bz) + 0.5]
                );
                let Some(Tag::List(rotation)) = nbt.get(&"Rotation".into()) else {
                    panic!()
                };
                assert_eq!(rotation[0], Tag::Float((90.0f32 * turn as f32).to_bits()));
                assert_eq!(
                    nbt.get(&"id".into()),
                    Some(&Tag::String("ruby:golem".into()))
                );
                assert_eq!(nbt.get(&"Pose".into()), Some(&Tag::Int(5)));
                assert_eq!(nbt.get(&ENCHANT_MAIN_HAND.into()), Some(&Tag::Int(levels)));
                let Some(Tag::Compound(equipment)) = nbt.get(&"equipment".into()) else {
                    panic!()
                };
                assert_eq!(
                    equipment.get(&"mainhand".into()),
                    Some(&Tag::compound([
                        ("id", Tag::String("minecraft:book".into())),
                        ("count", Tag::Int(1)),
                    ]))
                );
            }
        }
        // About three times in four (200 seeds, each tried in 4 directions).
        assert!((480..=720).contains(&placed), "{placed}");
    }

    /// A rule with no chance, one position, no turn and a plain item still draws the position (the
    /// original's `nextInt(1)` consumes a draw) and nothing else.
    #[test]
    fn a_bare_rule_draws_only_the_position() {
        let rule = PieceEntityRule {
            chance: None,
            positions: vec![[1, 2, 3]],
            turns: None,
            nbt: Compound::new(),
            main_hand: Some(HeldItem {
                item: "minecraft:stick".into(),
                enchant_levels: None,
            }),
            ..rule()
        };
        let frame = frame(Direction::South);
        let (mut ours, mut theirs) = (LegacyRandom::new(9), LegacyRandom::new(9));
        let nbt = plan(&rule, &frame, &mut ours).unwrap();
        theirs.next_int_bound(1).unwrap();
        assert_eq!(ours.next_long(), theirs.next_long());
        assert!(nbt.get(&ENCHANT_MAIN_HAND.into()).is_none());
        let Some(Tag::List(rotation)) = nbt.get(&"Rotation".into()) else {
            panic!()
        };
        assert_eq!(rotation[0], Tag::Float(0.0f32.to_bits()));
    }
}
