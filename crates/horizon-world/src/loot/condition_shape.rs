//! `LootItemCondition.CODEC`'s shape, checked on a data pack's loot files when
//! they load. A condition that does not decode fails vanilla's whole reload;
//! read at roll time instead, an `inverted` or `all_of` around it would hold.

use super::PackOverlay;
use serde_json::Value;

/// The first data pack loot table, predicate or item modifier with a condition
/// vanilla cannot decode: its registry, id and the fault.
pub fn malformed_condition(overlay: &PackOverlay) -> Option<(&'static str, String, &'static str)> {
    for kind in ["predicate", "item_modifier", "loot_table"] {
        for (id, files) in overlay.kind(kind) {
            // Unreadable JSON is the loader's to report.
            let Ok(value) = serde_json::from_slice::<Value>(PackOverlay::top(files)) else {
                continue;
            };
            let checked = match kind {
                "predicate" => condition(&value),
                "item_modifier" => modifier(&value),
                _ => table(&value),
            };
            if let Err(why) = checked {
                return Some((kind, id.to_owned(), why));
            }
        }
    }
    None
}

type Check = Result<(), &'static str>;

/// The type's name, if it is vanilla's to know: a mod's own kind is not.
fn vanilla_type(value: &Value) -> Option<&str> {
    let kind = value["type"].as_str()?;
    match kind.split_once(':') {
        Some(("" | "minecraft", name)) => Some(name),
        Some(_) => None,
        None => Some(kind),
    }
}

fn each(value: &Value, check: fn(&Value) -> Check) -> Check {
    value.as_array().into_iter().flatten().try_for_each(check)
}

/// A field holding a condition, absent where the table leaves it out.
fn guard(holder: &Value) -> Check {
    holder.get("condition").map_or(Ok(()), condition)
}

fn condition(value: &Value) -> Check {
    match value {
        // A reference to a predicate, or an inline list of conditions.
        Value::String(_) => return Ok(()),
        Value::Array(terms) => return terms.iter().try_for_each(condition),
        Value::Object(_) if value["type"].is_string() => {}
        _ => return Err("a condition is not an object with a type"),
    }
    let Some(kind) = vanilla_type(value) else {
        return Ok(());
    };
    let required: &[&str] = match kind {
        "inverted" => &["term"],
        "all_of" | "any_of" => &["terms"],
        "random_chance" => &["chance"],
        "random_chance_with_enchanted_bonus" => {
            &["unenchanted_chance", "enchanted_chance", "enchantment"]
        }
        "entity_properties" => &["entity"],
        "entity_scores" => &["scores", "entity"],
        "table_bonus" => &["enchantment", "chances"],
        "time_check" => &["clock", "value"],
        "int_value_check" | "float_value_check" => &["value", "test"],
        "environment_attribute_check" => &["value"],
        "enchantment_active_check" => &["active"],
        "killed_by_player"
        | "match_block"
        | "match_tool"
        | "survives_explosion"
        | "damage_source_properties"
        | "location_check"
        | "weather_check" => &[],
        _ => return Err("unknown condition type"),
    };
    if required.iter().any(|field| value[field].is_null()) {
        return Err("a condition lacks a required field");
    }
    match kind {
        "inverted" => condition(&value["term"]),
        "all_of" | "any_of" => condition(&value["terms"]),
        _ => Ok(()),
    }
}

fn table(value: &Value) -> Check {
    each(&value["pools"], |pool| {
        guard(pool)?;
        modifier(&pool["modifier"])?;
        each(&pool["entries"], entry)
    })?;
    modifier(&value["modifier"])
}

fn entry(value: &Value) -> Check {
    guard(value)?;
    modifier(&value["modifier"])?;
    if vanilla_type(value) == Some("loot_table") && value["value"].is_object() {
        table(&value["value"])?;
    }
    each(&value["children"], entry)
}

fn modifier(value: &Value) -> Check {
    if value.is_array() {
        return each(value, modifier);
    }
    guard(value)?;
    match vanilla_type(value) {
        Some("sequence") => modifier(&value["functions"]),
        Some("filtered") => {
            modifier(&value["on_pass"])?;
            modifier(&value["on_fail"])
        }
        Some("modify_contents") => modifier(&value["modifier"]),
        Some("set_contents") => each(&value["entries"], entry),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Vanilla's codec refuses each of these files; read at roll time the first
    /// two would hold.
    #[test]
    fn a_packs_malformed_condition_is_found() {
        let found = |key: &str, json: &str| {
            let files = [(key.to_owned(), vec![json.as_bytes().to_vec()])];
            let overlay = PackOverlay {
                files: &files,
                ..PackOverlay::NONE
            };
            malformed_condition(&overlay).map(|(kind, id, _)| format!("{kind}/{id}"))
        };
        for (key, json) in [
            (
                "predicate/a:b",
                r#"{"type":"inverted","term":{"type":"no_such_type"}}"#,
            ),
            ("predicate/a:b", r#"{"type":"minecraft:all_of"}"#),
            (
                "item_modifier/a:b",
                r#"{"type":"set_count","condition":{"chance":1}}"#,
            ),
            (
                "loot_table/a:b",
                r#"{"pools":[{"entries":[{"type":"item",
                    "condition":{"type":"inverted","term":null}}]}]}"#,
            ),
        ] {
            assert_eq!(found(key, json).as_deref(), Some(key), "{json}");
        }
        // A reference, a mod's own type and a whole condition all load.
        let sound = r#"{"pools":[{"condition":{"type":"any_of","terms":[
            "a:other", {"type":"mymod:anything"},
            {"type":"minecraft:random_chance","chance":0.5}]}}]}"#;
        assert_eq!(found("loot_table/a:b", sound), None);
    }
}
