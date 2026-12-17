//! `model-states.json` read as typed blocks (`ModelBlock`) gives the block models the same
//! schema and states as the value tree did.
use horizon_client_render::models::catalog::{ModelBlock, ModelBlockFacts};
use serde_json::Value;
use std::collections::BTreeMap;

const DOCUMENT: &str = r#"{
  "minecraft:acacia_button": {"schema": {"face": {"named": ["ceiling", "floor", "wall"]}, "powered": {"named": ["false", "true"]}},
    "states": [{"face": "floor", "powered": "true"}, {"face": "floor", "powered": "false"}, {"face": "wall", "powered": "true"}], "extra": [1, 2]},
  "minecraft:cauldron": {"schema": {}, "states": [{}]},
  "minecraft:sapling": {"schema": {"stage": {"integer": [0, 1]}}, "states": [{"stage": "0"}, {"stage": "1"}]}
}"#;

#[test]
fn typed_blocks_give_the_schema_and_states_the_value_tree_gave() {
    let tree: BTreeMap<String, Value> = serde_json::from_str(DOCUMENT).unwrap();
    let typed: BTreeMap<String, ModelBlock<'_>> = serde_json::from_str(DOCUMENT).unwrap();
    assert_eq!(tree.len(), typed.len());
    for (name, value) in &tree {
        let block = &typed[name];
        assert_eq!(ModelBlockFacts::schema(value), ModelBlockFacts::schema(block), "{name}");
        let (a, b) = (value.states().unwrap(), block.states().unwrap());
        assert_eq!(a, b, "{name}");
    }
    assert_eq!(typed["minecraft:acacia_button"].states().unwrap().len(), 3);
}

#[test]
fn a_block_without_states_is_refused_when_it_is_read() {
    let typed: BTreeMap<String, ModelBlock<'_>> =
        serde_json::from_str(r#"{"a:b": {"schema": {}}}"#).unwrap();
    assert!(typed["a:b"].states().is_err());
    let tree: BTreeMap<String, Value> = serde_json::from_str(r#"{"a:b": {"schema": {}}}"#).unwrap();
    assert!(tree["a:b"].states().is_err());
}
