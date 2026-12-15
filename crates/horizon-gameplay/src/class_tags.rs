//! World-local generated class membership, shared by attachment and typed reads.
use horizon_client::blocks::BlockFacts;
use horizon_client::crafting::ResolvedSources;
use horizon_world::level::classes::Class;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

const PREFIX: &str = "horizon:class/";

/// A recipe can read generated membership through a block-tag ingredient.
/// Keep any such recipe on the world build path, including nested ingredients.
pub fn used_by_recipes(sources: &ResolvedSources) -> bool {
    fn refers_to_class(value: &Value) -> bool {
        match value {
            Value::String(text) => text.trim_start_matches('#').starts_with(PREFIX),
            Value::Array(values) => values.iter().any(refers_to_class),
            Value::Object(entries) => entries.values().any(refers_to_class),
            _ => false,
        }
    }
    sources
        .recipes
        .iter()
        .any(|recipe| refers_to_class(&recipe.resolved))
}

fn prepare(
    datapack: &HashMap<String, HashSet<String>>,
    facts: &BlockFacts,
) -> HashMap<String, HashSet<String>> {
    merge(
        datapack,
        facts.states.iter().map(|state| {
            (
                state.name.as_ref(),
                state.classes.iter().map(|name| name.as_ref()),
            )
        }),
    )
}

pub fn merge<'a>(
    datapack: &HashMap<String, HashSet<String>>,
    states: impl IntoIterator<Item = (&'a str, impl IntoIterator<Item = &'a str>)>,
) -> HashMap<String, HashSet<String>> {
    let mut tags = datapack.clone();
    tags.retain(|tag, _| {
        if tag.starts_with(PREFIX) {
            log::warn!("Ignoring reserved generated block tag {tag}");
            false
        } else {
            true
        }
    });
    for class in Class::ALL {
        tags.insert(class.tag().to_owned(), HashSet::new());
    }
    let mut seen = HashSet::new();
    for (block, chain) in states {
        if !seen.insert(block) {
            continue;
        }
        for name in chain {
            if let Some(class) = Class::from_java(name) {
                tags.get_mut(class.tag()).unwrap().insert(block.to_owned());
            }
        }
    }
    tags
}

/// Install generated membership into both views of the same tag table.
pub fn install(items: &mut horizon_items::items::Items, facts: &BlockFacts) {
    let generated = prepare(&items.block_tags, facts);
    items
        .block_tag_order
        .retain(|tag, _| !tag.starts_with(PREFIX));
    for (tag, members) in &generated {
        if tag.starts_with(PREFIX) {
            let mut members: Vec<_> = members.iter().cloned().collect();
            members.sort_unstable();
            items.block_tag_order.insert(tag.clone(), members);
        }
    }
    items.block_tags = generated;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn class_tags_include_mod_blocks_ancestors_and_deduplicate_states() {
        let datapack = HashMap::from([
            (
                "minecraft:fences".into(),
                HashSet::from(["minecraft:oak_fence".into()]),
            ),
            (
                "horizon:class/fence".into(),
                HashSet::from(["demo:stone".into()]),
            ),
        ]);
        let mut states = vec![("minecraft:oak_fence", vec!["FenceBlock", "Block"])];
        states.extend((0..4).map(|_| ("demo:rail", vec!["FenceBlock", "Block"])));
        states.push(("demo:stone", vec!["Block"]));
        let tags = merge(&datapack, states.clone());
        assert_eq!(
            tags["horizon:class/fence"],
            HashSet::from(["minecraft:oak_fence".into(), "demo:rail".into()])
        );
        assert_eq!(tags["horizon:class/fence"].len(), 2);
        assert!(tags["horizon:class/block"].contains("demo:rail"));
        assert!(!tags["horizon:class/wall"].contains("demo:rail"));
        assert!(!tags["minecraft:fences"].contains("demo:rail"));
        let reloaded = merge(
            &HashMap::from([("minecraft:fences".into(), HashSet::new())]),
            states,
        );
        assert_eq!(reloaded["horizon:class/fence"], tags["horizon:class/fence"]);
        assert!(reloaded["minecraft:fences"].is_empty());
        let second = merge(&HashMap::new(), [("demo:stone", ["Block"])]);
        assert_eq!(second["horizon:class/fence"].len(), 0);
    }
}
