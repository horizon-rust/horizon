//! The port's half of `tools/test_appleskin_parity.py`.
//!
//! Reads the cases the driver wrote (`APPLESKIN_PARITY_INPUTS`), runs the port's own functions
//! over them, and writes one answer line per case (`APPLESKIN_PARITY_OUTPUT`). The driver
//! compares the lines with `AppleSkinOracle`'s, which runs AppleSkin 26.3's arithmetic over the
//! same cases.
//!
//! The tokens are `key=value`, and every float is the hex of its `to_bits()`, so both sides
//! compare exactly rather than within a tolerance:
//!
//! ```text
//! index=7 nutrition=8 saturation=3ff66666 always=0 health=41200000 maxhealth=41a00000
//! absorption=0 food=17 player_sat=3f800000 exh=0 naturalregen=1 animations=1 tick=200
//! width=427 height=240 hardcore=1 maxflash=3f266666 flashticks=0,3,11
//! effects=minecraft:regeneration:100:0, minecraft:poison:20:0/minecraft:speed:20:0
//! ```
//!
//! The answers are the numbers AppleSkin computes: the estimated health increment (natural
//! regeneration and a regen effect), the two rows' jittered offsets, the flash alpha at the
//! sampled ticks, the tooltip's bar counts and labels, and the F3 line. What needs a host
//! (the stack's components, the effect categories, the font's width) is the mod's own unit
//! tests' business, so it stays out of here.

use horizon_appleskin::{debug, food, hud, tooltip};
use std::collections::HashMap;
use std::fs;

fn bits(value: f32) -> String {
    format!("{:x}", value.to_bits())
}

fn float(text: &str) -> f32 {
    f32::from_bits(u32::from_str_radix(text, 16).expect("a float's bits"))
}

fn offsets(points: &[hud::IntPoint]) -> String {
    if points.is_empty() {
        return "-".to_owned();
    }
    points
        .iter()
        .map(|point| format!("{},{}", point.x, point.y))
        .collect::<Vec<_>>()
        .join(";")
}

fn answer(fields: &HashMap<&str, &str>, index: &str) -> String {
    let nutrition: i32 = fields["nutrition"].parse().expect("nutrition");
    let food_saturation = float(fields["saturation"]);
    let health = float(fields["health"]);
    let max_health = float(fields["maxhealth"]);
    let absorption = float(fields["absorption"]);
    let player_saturation = float(fields["player_sat"]);
    let exhaustion = float(fields["exh"]);
    let food_level: i32 = fields["food"].parse().expect("food");
    let tick: i32 = fields["tick"].parse().expect("tick");
    let natural_regeneration = fields["naturalregen"] == "1";
    let animations = fields["animations"] == "1";
    let hardcore = fields["hardcore"] == "1";

    // `minecraft:apply_effects` entries: one group per entry, `{id, duration, amplifier}`.
    let mut apply_effects = Vec::new();
    if fields["effects"] != "-" {
        for group in fields["effects"].split('/') {
            let mut applied = Vec::new();
            for effect in group.split(',') {
                let parts: Vec<&str> = effect.split(':').collect();
                assert_eq!(parts.len(), 4, "{effect} is <namespace>:<path>:<duration>:<amplifier>");
                applied.push(food::AppliedEffect {
                    id: format!("{}:{}", parts[0], parts[1]),
                    duration: parts[2].parse().expect("duration"),
                    amplifier: parts[3].parse().expect("amplifier"),
                });
            }
            apply_effects.push(applied);
        }
    }
    let properties = food::FoodProperties {
        nutrition,
        saturation: food_saturation,
        can_always_eat: fields["always"] == "1",
    };
    let consumable_food = food::ConsumableFood {
        food: properties,
        consumable: food::Consumable {
            apply_effects: apply_effects.clone(),
        },
    };

    let estimated = food::estimated_health_increment(
        health,
        max_health,
        food_level,
        player_saturation,
        exhaustion,
        natural_regeneration,
        &consumable_food,
    );

    let frame = hud::Frame {
        tick,
        health,
        max_health,
        absorption,
        food: food_level,
        saturation: player_saturation,
        exhaustion,
        hardcore,
        vehicle_hearts: 0,
        show_food: true,
        can_hurt_player: true,
        peaceful: false,
        poison: false,
        wither: false,
        regeneration: false,
        natural_regeneration,
        width: fields["width"].parse().expect("width"),
        height: fields["height"].parse().expect("height"),
    };
    let mut cache = hud::OffsetsCache::default();
    let health_offsets = offsets(cache.health(&frame, animations));
    let food_offsets = offsets(cache.food(&frame, animations));

    let overlay = tooltip::FoodOverlay::new(properties, properties, consumable_food.consumable.clone());

    let max_flash_alpha = float(fields["maxflash"]);
    let mut flash = hud::Flash::default();
    let mut sampled = Vec::new();
    let mut step = 0;
    if fields["flashticks"] != "-" {
        for wanted in fields["flashticks"].split(',') {
            let wanted: i32 = wanted.parse().expect("a flash tick");
            while step < wanted {
                flash.advance(max_flash_alpha);
                step += 1;
            }
            sampled.push(bits(flash.alpha));
        }
    }
    let flash = if sampled.is_empty() {
        "-".to_owned()
    } else {
        sampled.join(";")
    };

    // An absent `x<n>` label is the driver's `-`, the same token the oracle writes.
    let hunger_text = overlay.hunger_bars_text.clone().unwrap_or_else(|| "-".to_owned());
    let saturation_text = overlay
        .saturation_bars_text
        .clone()
        .unwrap_or_else(|| "-".to_owned());
    let hunger_bars = overlay.hunger_bars;
    let saturation_bars = overlay.saturation_bars;
    let debug = debug::line(food_level, player_saturation, exhaustion).replace(' ', "_");
    let estimated = bits(estimated);
    format!(
        "index={index} estimated={estimated} healthoffsets={health_offsets} \
         foodoffsets={food_offsets} hungerbars={hunger_bars} hungerbarstext={hunger_text} \
         saturationbars={saturation_bars} saturationbarstext={saturation_text} flash={flash} \
         debug={debug}"
    )
}

#[test]
fn parity() {
    let Ok(inputs) = std::env::var("APPLESKIN_PARITY_INPUTS") else {
        // The driver sets both; a plain `cargo test` has no cases to answer.
        return;
    };
    let output = std::env::var("APPLESKIN_PARITY_OUTPUT").expect("the output path");
    let text = fs::read_to_string(inputs).expect("the cases");
    let mut lines = String::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        let mut fields = HashMap::new();
        for token in &tokens {
            let (key, value) = token.split_once('=').expect("key=value");
            fields.insert(key, value);
        }
        let index = fields.get("index").copied().expect("index").to_owned();
        lines.push_str(&answer(&fields, &index));
        lines.push('\n');
    }
    fs::write(output, lines).expect("writing the answers");
}
