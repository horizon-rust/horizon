//! The item tables a world shares with the startup tables when the only files native mods
//! contribute are `data_maps/` files (`stage_world_tables`): those files must not reach them.
use crate::items::Items;
use horizon_world::loot::PackOverlay;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// Everything the item tables answer with, in a form that compares: the items, their block
/// items, the registry order, every tag of every kind with its order, the songs and instruments
/// and the loot tables' ids.
fn fingerprint(items: &Items) -> String {
    let sets = |tags: &HashMap<String, HashSet<String>>| -> BTreeMap<String, BTreeSet<String>> {
        tags.iter()
            .map(|(name, members)| (name.clone(), members.iter().cloned().collect()))
            .collect()
    };
    let orders = |tags: &HashMap<String, Vec<String>>| -> BTreeMap<String, Vec<String>> {
        tags.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
    };
    let infos: BTreeMap<String, String> = items
        .items
        .iter()
        .map(|(id, info)| (id.to_string(), canonical(&format!("{info:?}"))))
        .collect();
    let block_items: BTreeMap<_, _> = items.block_items.iter().collect();
    let songs: BTreeMap<_, _> = items.songs.iter().map(|(k, v)| (k, canonical(&format!("{v:?}")))).collect();
    let instruments: BTreeMap<_, _> = items
        .instruments
        .iter()
        .map(|(k, v)| (k, canonical(&format!("{v:?}"))))
        .collect();
    let loot: BTreeSet<&str> = items.loot_table_ids().collect();
    format!(
        "{infos:?}\n{block_items:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{songs:?}\n{instruments:?}\n{loot:?}",
        items.order,
        items.registry_order,
        sets(&items.block_tags),
        sets(&items.item_tags),
        sets(&items.fluid_tags),
        orders(&items.item_tag_order),
        orders(&items.block_tag_order),
        orders(&items.fluid_tag_order),
        orders(&items.biome_tag_order),
        orders(&items.structure_tag_order),
        sets(&items.entity_type_tags),
    )
}


/// `text` (a Debug rendering) with the members of every `{ }` group sorted: a `HashSet` or
/// `HashMap` prints in the order its random hasher gave it, which is no difference between two
/// tables. Lists keep their order.
fn canonical(text: &str) -> String {
    fn group(chars: &[char], at: &mut usize) -> String {
        let (mut parts, mut member, mut depth) = (Vec::new(), String::new(), 0usize);
        while *at < chars.len() {
            let c = chars[*at];
            *at += 1;
            match c {
                '"' => {
                    member.push(c);
                    while *at < chars.len() {
                        let d = chars[*at];
                        *at += 1;
                        member.push(d);
                        if d == '\\' && *at < chars.len() {
                            member.push(chars[*at]);
                            *at += 1;
                        } else if d == '"' {
                            break;
                        }
                    }
                }
                '{' => {
                    let inner = group(chars, at);
                    member.push('{');
                    member.push_str(&inner);
                    member.push('}');
                }
                '}' => break,
                '[' | '(' => {
                    depth += 1;
                    member.push(c);
                }
                ']' | ')' => {
                    depth = depth.saturating_sub(1);
                    member.push(c);
                }
                ',' if depth == 0 => parts.push(std::mem::take(&mut member)),
                _ => member.push(c),
            }
        }
        parts.push(member);
        let mut parts: Vec<String> = parts.iter().map(|p| p.trim().to_owned()).collect();
        parts.sort();
        parts.join(", ")
    }
    let chars: Vec<char> = text.chars().collect();
    group(&chars, &mut 0)
}

fn load(root: &std::path::Path, files: &[(String, Vec<Vec<u8>>)]) -> Items {
    load_from(root, files, None)
}

fn load_from(
    root: &std::path::Path,
    files: &[(String, Vec<Vec<u8>>)],
    base: Option<&Items>,
) -> Items {
    let assets = crate::assets::Assets::load(root).unwrap();
    let facts = crate::blocks::BlockFacts::load(root, assets.registry).unwrap();
    let defaults = horizon_world::item_defaults::read(root).unwrap();
    let overlay = PackOverlay::new(files);
    match base {
        Some(base) => {
            Items::load_over(root, assets.registry, &facts, &overlay, &defaults, base).unwrap()
        }
        None => Items::load(root, assets.registry, &facts, &overlay, &defaults).unwrap(),
    }
}

/// A native mod's `data_maps/` files (Create's copper and simple_copper_pipes' are the pack's)
/// leave the item tables as they are, so a world may use the startup tables when those are
/// all it contributes; any other file a mod contributes does reach them.
#[test]
#[ignore = "daily"]
fn item_tables_do_not_read_a_native_mods_data_maps() {
    let root = std::path::PathBuf::from(
        std::env::var_os("HORIZON_TEST_RESOURCES").expect("resources"),
    );
    let json = |text: &str| vec![text.as_bytes().to_vec()];
    let data_maps = vec![
        (
            "data_maps/neoforge:block/oxidizables".to_owned(),
            json(r#"{"values":{"minecraft:copper_block":{"next_oxidation_stage":"minecraft:exposed_copper"}}}"#),
        ),
        (
            "data_maps/neoforge:block/waxables".to_owned(),
            json(r#"{"values":{"minecraft:copper_block":{"waxed":"minecraft:waxed_copper_block"}}}"#),
        ),
        (
            "data_maps/neoforge:item/fuel".to_owned(),
            json(r#"{"values":{"minecraft:stick":{"burn_time":100}}}"#),
        ),
    ];
    let startup = fingerprint(&load(&root, &[]));
    assert_eq!(
        startup,
        fingerprint(&load(&root, &data_maps)),
        "data maps changed the item tables"
    );
    // The check can tell: a loot table and an item tag from a mod are in the tables.
    let mut other = data_maps;
    other.push((
        "loot_table/test:probe".to_owned(),
        json(r#"{"type":"minecraft:generic","pools":[]}"#),
    ));
    assert_ne!(startup, fingerprint(&load(&root, &other)), "a loot table is read");
    other.pop();
    other.push((
        "tags/test:item/probe".to_owned(),
        json(r#"{"values":["minecraft:stick"]}"#),
    ));
    assert_ne!(startup, fingerprint(&load(&root, &other)), "an item tag is read");
}

/// A world with data packs reads its own tags, loot tables and enchantments but not another
/// copy of the item definitions: `Items::load_over` the startup tables answers what a fresh
/// `load` of the same packs does, with the definitions shared unless the packs add an entity
/// type tag (which the definitions read).
#[test]
#[ignore = "daily"]
fn items_loaded_over_the_startup_ones_equal_a_fresh_load() {
    let root = std::path::PathBuf::from(
        std::env::var_os("HORIZON_TEST_RESOURCES").expect("resources"),
    );
    let json = |text: &str| vec![text.as_bytes().to_vec()];
    let base = load(&root, &[]);
    let packs = vec![
        (
            "tags/test:block/probe".to_owned(),
            json(r#"{"values":["minecraft:stone"]}"#),
        ),
        (
            "tags/test:item/probe".to_owned(),
            json(r#"{"values":["minecraft:stick"]}"#),
        ),
        (
            "tags/minecraft:item/planks".to_owned(),
            json(r#"{"values":["minecraft:stick"]}"#),
        ),
        (
            "loot_table/test:probe".to_owned(),
            json(r#"{"type":"minecraft:generic","pools":[]}"#),
        ),
    ];
    let fresh = load(&root, &packs);
    let over = load_from(&root, &packs, Some(&base));
    assert_ne!(fingerprint(&base), fingerprint(&fresh), "the packs are read");
    assert_eq!(fingerprint(&fresh), fingerprint(&over), "packs without entity type tags");
    assert!(std::sync::Arc::ptr_eq(&over.items, &base.items), "the definitions are shared");
    assert!(std::sync::Arc::ptr_eq(&over.block_items, &base.block_items));
    assert!(std::sync::Arc::ptr_eq(&over.component_defaults, &base.component_defaults));
    // No packs at all: the startup tables again.
    assert_eq!(
        fingerprint(&base),
        fingerprint(&load_from(&root, &[], Some(&base))),
        "no packs"
    );
    // An entity type tag the definitions may read: loaded afresh, still the same answers.
    let mut with_entities = packs;
    with_entities.push((
        "tags/minecraft:entity_type/can_equip_saddle".to_owned(),
        json(r#"{"values":["minecraft:cow"]}"#),
    ));
    let fresh = load(&root, &with_entities);
    let over = load_from(&root, &with_entities, Some(&base));
    assert_eq!(fingerprint(&fresh), fingerprint(&over), "packs with an entity type tag");
    assert!(!std::sync::Arc::ptr_eq(&over.items, &base.items), "the definitions are loaded again");
}
