//! AppleSkin's food model, read from a stack's components on Horizon's item API.
//!
//! AppleSkin asks `ItemStack.get(DataComponents.FOOD)` and `get(DataComponents.CONSUMABLE)`
//! through vanilla's component map. A Horizon mod reads the same two components from NBT: the
//! stack's own patch (`ItemStack::components`) over the item's prototype default
//! (`Host::item_default_component`), exactly the two layers `get` resolves.
//!
//! The port keeps AppleSkin's records as they were, so the arithmetic below reads like
//! `squeek/appleskin/helpers/FoodHelper.java` next to it:
//!
//! * `FoodProperties` -- `{nutrition, saturation, can_always_eat}` of `minecraft:food`.
//! * `Consumable` -- the `minecraft:apply_effects` entries of `minecraft:consumable`, one
//!   group per entry, so the regeneration pick below walks the same nesting AppleSkin's
//!   two loops walk.
//!
//! Not ported: `FoodValuesEvent`, AppleSkin's own plugin API. A Horizon mod that wants to
//! change the food values would need a hook of its own; nothing here publishes one, so the
//! "default" and "modified" values are the vanilla ones.

use mod_api::{EffectCategory, Host, ItemStack, Tag};

/// `FoodHelper.EMPTY_FOOD_COMPONENT` (`new FoodProperties.Builder().build()`): what
/// `getOrDefault` answers for a food item whose stack and prototype carry no component.
pub const EMPTY_FOOD: FoodProperties = FoodProperties {
    nutrition: 0,
    saturation: 0.0,
    can_always_eat: false,
};

/// `FoodProperties`: the `minecraft:food` component.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FoodProperties {
    /// `nutrition()`: half-shanks restored, 0..=20 in vanilla.
    pub nutrition: i32,
    /// `saturation()`: the saturation added, at most the food level.
    pub saturation: f32,
    /// `canAlwaysEat()`: edible with a full hunger bar (golden apples, honey bottles).
    pub can_always_eat: bool,
}

/// One `StatusEffectInstance` an `ApplyStatusEffectsConsumeEffect` applies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppliedEffect {
    /// The effect id as the component names it (`minecraft:regeneration`).
    pub id: String,
    /// `getDuration()` in ticks.
    pub duration: i32,
    /// `getAmplifier()`, from 0.
    pub amplifier: i32,
}

/// `Consumable`: the effects it applies on use, grouped one group per
/// `apply_effects` entry as `onConsumeEffects()` lists them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Consumable {
    pub apply_effects: Vec<Vec<AppliedEffect>>,
}

/// `ConsumableFood(food, consumable)`: the pair AppleSkin's helpers pass around.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ConsumableFood {
    pub food: FoodProperties,
    pub consumable: Consumable,
}

/// `FoodHelper.QueriedFoodResult`: the stack with the food it would restore. `modified` is
/// the vanilla answer here, since no `FoodValuesEvent` listener can change it.
#[derive(Clone, Debug, PartialEq)]
pub struct QueriedFood {
    pub default_food: FoodProperties,
    pub modified_food: FoodProperties,
    pub consumable: Consumable,
    pub stack: ItemStack,
}

/// `REGEN_EXHAUSTION_INCREMENT`: the exhaustion one health point of natural regeneration costs.
pub const REGEN_EXHAUSTION_INCREMENT: f32 = 6.0;
/// `MAX_EXHAUSTION`: the exhaustion that takes a saturation or food point (`FoodData.tick`).
pub const MAX_EXHAUSTION: f32 = 4.0;

/// `FoodHelper.isFood`: `has(FOOD) && has(CONSUMABLE)`, so a consumable without hunger
/// (a potion, milk) is not food and neither is a plain item.
pub fn is_food(stack: &ItemStack, host: &dyn Host) -> bool {
    component(stack, host, "minecraft:food").is_some()
        && component(stack, host, "minecraft:consumable").is_some()
}

/// `FoodHelper.canConsume` (`Player.canEat(canAlwaysEat)`): a food with
/// `can_always_eat` is eaten at any hunger, the rest only below 20.
pub fn can_consume(food: &FoodProperties, food_level: i32) -> bool {
    food.can_always_eat || food_level < 20
}

/// `FoodHelper.getDefaultFoodValues`: both components, `getOrDefault` for either missing.
pub fn default_food_values(stack: &ItemStack, host: &dyn Host) -> ConsumableFood {
    ConsumableFood {
        food: component(stack, host, "minecraft:food")
            .map(|tag| food_properties(&tag))
            .unwrap_or(EMPTY_FOOD),
        consumable: component(stack, host, "minecraft:consumable")
            .map(|tag| consumable(&tag))
            .unwrap_or_default(),
    }
}

/// `FoodHelper.query`: `None` for anything that is not food.
pub fn query(stack: &ItemStack, host: &dyn Host) -> Option<QueriedFood> {
    if !is_food(stack, host) {
        return None;
    }
    let defaults = default_food_values(stack, host);
    Some(QueriedFood {
        default_food: defaults.food,
        modified_food: defaults.food,
        consumable: defaults.consumable,
        stack: stack.clone(),
    })
}

/// `FoodHelper.isRotten`: an applied effect of the HARMFUL category, which is what makes the
/// hunger overlay and the tooltip icons draw the `_hunger` sprites (rotten flesh, spider eye).
pub fn is_rotten(consumable: &Consumable, host: &dyn Host) -> bool {
    for group in &consumable.apply_effects {
        for effect in group {
            let Some(key) = host.effect_key(&effect.id) else {
                continue;
            };
            if key.category(host) == Some(EffectCategory::Harmful) {
                return true;
            }
        }
    }
    false
}

/// `FoodHelper.getEstimatedHealthIncrement(player, consumableFood)`: the health the food would
/// restore, from natural regeneration and from any regeneration effect it applies. Zero for a
/// player at full health.
pub fn estimated_health_increment(
    health: f32,
    max_health: f32,
    food_level: i32,
    saturation: f32,
    exhaustion: f32,
    natural_regeneration: bool,
    food: &ConsumableFood,
) -> f32 {
    // `if (!player.isHurt()) return 0;` (`LivingEntity.isHurt`: alive and below the maximum).
    if !(health > 0.0 && health < max_health) {
        return 0.0;
    }
    let new_food_level = (food_level + food.food.nutrition).min(20);
    let mut increment = 0.0;
    // Health for natural regeneration.
    if new_food_level >= 18 && natural_regeneration {
        let new_saturation = (saturation + food.food.saturation).min(new_food_level as f32);
        increment = regeneration_health_increment(new_food_level, new_saturation, exhaustion);
    }
    // Health for a regeneration effect the food applies: `duration / max(50 >> amplifier, 1)`
    // points, one per `canApplyUpdateEffect` tick.
    for group in &food.consumable.apply_effects {
        for effect in group {
            if effect.id == "minecraft:regeneration" {
                // `duration / Math.max(50 >> amplifier, 1)` is integer division in Java, and
                // `Math.floor` of it changes nothing; integer division truncates alike.
                let divisor = (50i32.wrapping_shr(effect.amplifier as u32)).max(1);
                increment += f64::from(effect.duration / divisor) as f32;
                break;
            }
        }
    }
    increment
}

/// `FoodHelper.getEstimatedHealthIncrement(foodLevel, saturationLevel, exhaustionLevel)`:
/// a simulation of `FoodData.tick`'s natural regeneration, one health point per six
/// saturation or, once saturation is spent, per six food points, while the hunger bar
/// stays at 18 or above.
pub fn regeneration_health_increment(
    mut food_level: i32,
    mut saturation_level: f32,
    mut exhaustion_level: f32,
) -> f32 {
    if !exhaustion_level.is_finite() || !saturation_level.is_finite() {
        return 0.0;
    }
    let mut health = 0.0;
    while food_level >= 18 {
        while exhaustion_level > MAX_EXHAUSTION {
            exhaustion_level -= MAX_EXHAUSTION;
            if saturation_level > 0.0 {
                saturation_level = (saturation_level - 1.0).max(0.0);
            } else {
                food_level -= 1;
            }
        }
        // Without this compare the loop can spin forever on a saturation so small that adding
        // it to the exhaustion changes no bit of the exhaustion.
        if food_level >= 20 && saturation_level > f32::MIN_POSITIVE {
            // Fast regeneration: only the exhaustion grows in this branch, so the iterations
            // until it passes the maximum are computed at once instead of stepped through.
            let limited_saturation_level = saturation_level.min(REGEN_EXHAUSTION_INCREMENT);
            let exhaustion_until_above_max = next_up(MAX_EXHAUSTION) - exhaustion_level;
            let iterations = (exhaustion_until_above_max / limited_saturation_level)
                .ceil()
                .max(1.0) as i32;
            let iterations = iterations.max(1);
            health += (limited_saturation_level / REGEN_EXHAUSTION_INCREMENT)
                * iterations as f32;
            exhaustion_level += limited_saturation_level * iterations as f32;
        } else if food_level >= 18 {
            // Slow regeneration: one point per six exhaustion, four exhaustion a tick.
            health += 1.0;
            exhaustion_level += REGEN_EXHAUSTION_INCREMENT;
        }
    }
    health
}

/// `Math.nextUp(float)`: the next float towards positive infinity.
fn next_up(value: f32) -> f32 {
    if value.is_nan() || value == f32::INFINITY {
        return value;
    }
    if value == 0.0 {
        return f32::from_bits(1);
    }
    let bits = value.to_bits();
    if value > 0.0 {
        f32::from_bits(bits + 1)
    } else {
        f32::from_bits(bits - 1)
    }
}

/// The stack's `id` component: its own patch value, else the item's prototype default, with
/// a patch removal hiding the prototype's (vanilla's component map).
fn component(stack: &ItemStack, host: &dyn Host, id: &str) -> Option<Tag> {
    match patch_entry(stack, id) {
        PatchEntry::Value(tag) => Some(tag.clone()),
        PatchEntry::Removed => None,
        PatchEntry::Absent => host.item_default_component(stack.item(), id),
    }
}

/// What a stack's own component patch says about one component.
enum PatchEntry<'a> {
    /// The patch sets it.
    Value(&'a Tag),
    /// The patch removes the item's default (`!<id>`, the marker `ItemStack.remove` writes).
    Removed,
    /// The patch says nothing; the prototype's default stands.
    Absent,
}

fn patch_entry<'a>(stack: &'a ItemStack, id: &str) -> PatchEntry<'a> {
    let Some(components) = stack.components() else {
        return PatchEntry::Absent;
    };
    let removal = format!("!{id}");
    let mut value = None;
    let mut removed = false;
    for (key, tag) in components.as_nbt() {
        let key = key.to_string_lossy();
        if key == id {
            value = Some(tag);
        } else if key == removal {
            removed = true;
        }
    }
    // A patch holding both a value and its removal reads as removed, as the game reads it.
    if removed {
        PatchEntry::Removed
    } else {
        value.map_or(PatchEntry::Absent, PatchEntry::Value)
    }
}

/// `minecraft:food` as `FoodProperties`.
fn food_properties(tag: &Tag) -> FoodProperties {
    FoodProperties {
        nutrition: tag.get("nutrition").and_then(tag_i32).unwrap_or(0),
        saturation: tag
            .get("saturation")
            .and_then(tag_f32)
            .unwrap_or(0.0),
        can_always_eat: tag
            .get("can_always_eat")
            .and_then(tag_bool)
            .unwrap_or(false),
    }
}

/// `minecraft:consumable`'s `on_consume_effects`, keeping the `apply_effects` ones.
fn consumable(tag: &Tag) -> Consumable {
    let Some(Tag::List(effects)) = tag.get("on_consume_effects") else {
        return Consumable::default();
    };
    let mut apply_effects = Vec::new();
    for effect in effects {
        let kind = effect
            .get("type")
            .and_then(tag_str)
            .unwrap_or_else(|| "minecraft:apply_effects".to_owned());
        // `Identifier.withDefaultNamespace`: a bare `apply_effects` is minecraft's.
        let kind = match kind.split_once(':') {
            Some(("", path)) => format!("minecraft:{path}"),
            Some(_) => kind,
            None => format!("minecraft:{kind}"),
        };
        if kind != "minecraft:apply_effects" {
            continue;
        }
        let Some(Tag::List(specs)) = effect.get("effects") else {
            continue;
        };
        let group: Vec<AppliedEffect> = specs
            .iter()
            .filter_map(|spec| {
                Some(AppliedEffect {
                    id: spec.get("id").and_then(tag_str)?,
                    duration: spec.get("duration").and_then(tag_i32).unwrap_or(0),
                    amplifier: spec.get("amplifier").and_then(tag_i32).unwrap_or(0),
                })
            })
            .collect();
        apply_effects.push(group);
    }
    Consumable { apply_effects }
}

fn tag_str(tag: &Tag) -> Option<String> {
    match tag {
        // A `JavaString` is UTF-16 in NBT's modified UTF-8; the ids here are ASCII.
        Tag::String(value) => Some(value.to_string_lossy()),
        _ => None,
    }
}

fn tag_i32(tag: &Tag) -> Option<i32> {
    match tag {
        Tag::Byte(value) => Some(i32::from(*value)),
        Tag::Short(value) => Some(i32::from(*value)),
        Tag::Int(value) => Some(*value),
        Tag::Long(value) => Some(*value as i32),
        Tag::Float(bits) => Some(f32::from_bits(*bits) as i32),
        Tag::Double(bits) => Some(f64::from_bits(*bits) as i32),
        _ => None,
    }
}

fn tag_f32(tag: &Tag) -> Option<f32> {
    match tag {
        Tag::Byte(value) => Some(f32::from(*value)),
        Tag::Short(value) => Some(f32::from(*value)),
        Tag::Int(value) => Some(*value as f32),
        Tag::Long(value) => Some(*value as f32),
        Tag::Float(bits) => Some(f32::from_bits(*bits)),
        Tag::Double(bits) => Some(f64::from_bits(*bits) as f32),
        _ => None,
    }
}

fn tag_bool(tag: &Tag) -> Option<bool> {
    match tag {
        Tag::Byte(value) => Some(*value != 0),
        Tag::Short(value) => Some(*value != 0),
        Tag::Int(value) => Some(*value != 0),
        Tag::Long(value) => Some(*value != 0),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compound(entries: &[(&str, Tag)]) -> Tag {
        Tag::compound(entries.iter().map(|(key, tag)| (*key, tag.clone())))
    }

    #[test]
    fn food_properties_read_every_number_tag() {
        let food = compound(&[
            ("nutrition", Tag::Int(4)),
            ("saturation", Tag::Double(0.6f64.to_bits())),
            ("can_always_eat", Tag::Byte(1)),
        ]);
        assert_eq!(
            food_properties(&food),
            FoodProperties {
                nutrition: 4,
                saturation: 0.6,
                can_always_eat: true,
            }
        );
    }

    #[test]
    fn a_food_without_can_always_eat_is_not() {
        assert_eq!(
            food_properties(&compound(&[("nutrition", Tag::Int(1))])),
            FoodProperties {
                nutrition: 1,
                saturation: 0.0,
                can_always_eat: false,
            }
        );
    }

    #[test]
    fn consumable_keeps_apply_effects_groups() {
        let regeneration = compound(&[
            ("type", Tag::String("minecraft:apply_effects".into())),
            (
                "effects",
                Tag::List(vec![compound(&[
                    ("id", Tag::String("minecraft:regeneration".into())),
                    ("duration", Tag::Int(100)),
                    ("amplifier", Tag::Int(1)),
                ])]),
            ),
        ]);
        let clear = compound(&[("type", Tag::String("minecraft:clear_all_effects".into()))]);
        let consumable = consumable(&compound(&[(
            "on_consume_effects",
            Tag::List(vec![regeneration, clear]),
        )]));
        assert_eq!(
            consumable.apply_effects,
            vec![vec![AppliedEffect {
                id: "minecraft:regeneration".into(),
                duration: 100,
                amplifier: 1,
            }]]
        );
    }

    #[test]
    fn bare_apply_effects_type_is_minecrafts() {
        let effect = compound(&[
            ("type", Tag::String("apply_effects".into())),
            ("effects", Tag::List(Vec::new())),
        ]);
        let consumable = consumable(&compound(&[("on_consume_effects", Tag::List(vec![effect]))]));
        assert_eq!(consumable.apply_effects, vec![Vec::new()]);
    }

    #[test]
    fn a_full_health_player_gains_nothing() {
        let food = ConsumableFood {
            food: FoodProperties {
                nutrition: 4,
                saturation: 0.6,
                can_always_eat: false,
            },
            consumable: Consumable::default(),
        };
        assert_eq!(
            estimated_health_increment(20.0, 20.0, 10, 0.0, 0.0, true, &food),
            0.0
        );
    }

    /// `duration / max(50 >> amplifier, 1)`: regeneration II over 100 ticks restores 4.
    #[test]
    fn a_regeneration_effect_adds_its_points() {
        let food = ConsumableFood {
            food: FoodProperties {
                nutrition: 4,
                saturation: 1.2,
                can_always_eat: false,
            },
            consumable: Consumable {
                apply_effects: vec![vec![AppliedEffect {
                    id: "minecraft:regeneration".into(),
                    duration: 100,
                    amplifier: 1,
                }]],
            },
        };
        // Hunger stays below 18, so only the effect counts: floor(100 / 25) = 4.
        assert_eq!(
            estimated_health_increment(10.0, 20.0, 10, 0.0, 0.0, true, &food),
            4.0
        );
    }

    /// A saturated bar at hunger 20 regenerates one point per six saturation.
    #[test]
    fn fast_regeneration_counts_saturation() {
        // 12 saturation, exhaustion 0: 2 iterations of 6 saturation each.
        let health = regeneration_health_increment(20, 12.0, 0.0);
        assert_eq!(health, 2.0);
    }

    /// Without saturation, 18+ hunger regenerates one point per six exhaustion.
    #[test]
    fn slow_regeneration_counts_food() {
        assert_eq!(regeneration_health_increment(18, 0.0, 0.0), 1.0);
    }

    #[test]
    fn a_spent_hunger_bar_regenerates_nothing() {
        assert_eq!(regeneration_health_increment(17, 10.0, 0.0), 0.0);
    }

    #[test]
    fn next_up_steps_one_bit() {
        assert_eq!(next_up(4.0), f32::from_bits(4.0f32.to_bits() + 1));
        assert!(next_up(4.0) > 4.0);
    }
}
