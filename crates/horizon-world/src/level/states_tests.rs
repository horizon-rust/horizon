//! A vanilla block extended by a mod owns a second run of state ids.
use super::*;
use serde_json::{Value, json};

type Properties<'a> = &'a [(&'a str, &'a str)];

fn row(name: &str, properties: Properties) -> Value {
    let map: serde_json::Map<String, Value> = properties
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).into()))
        .collect();
    json!([name, false, false, "", {"id": name, "properties": map}])
}

/// stone, `cauldron[level 0..2]` extended with `boiling` (old states keep
/// `boiling=false`), a mod block, then the extension's states: old state major.
fn registry(extra: impl Fn(&mut Vec<Value>)) -> io::Result<BlockRegistry> {
    let mut rows = vec![row("minecraft:stone", &[])];
    let levels = ["0", "1", "2"];
    for level in levels {
        rows.push(row(
            "minecraft:cauldron",
            &[("level", level), ("boiling", "false")],
        ));
    }
    for facing in ["north", "south"] {
        rows.push(row(
            "minecraft:head",
            &[("facing", facing), ("mode", "a"), ("wet", "false")],
        ));
    }
    rows.push(row("mod:block", &[]));
    extra(&mut rows);
    let defaults: std::collections::BTreeMap<String, usize> = rows
        .iter()
        .enumerate()
        .rev()
        .map(|(i, r)| (r[0].as_str().unwrap().to_owned(), i))
        .collect();
    BlockRegistry::from_facts_json(
        json!({"states": rows, "defaults": defaults})
            .to_string()
            .as_bytes(),
    )
}

fn extended(rows: &mut Vec<Value>) {
    for level in ["0", "1", "2"] {
        rows.push(row(
            "minecraft:cauldron",
            &[("level", level), ("boiling", "true")],
        ));
    }
    // Two extension properties: mode a/b/c and wet, all-default combination left out.
    for facing in ["north", "south"] {
        for (mode, wet) in [
            ("a", "true"),
            ("b", "false"),
            ("b", "true"),
            ("c", "false"),
            ("c", "true"),
        ] {
            rows.push(row(
                "minecraft:head",
                &[("facing", facing), ("mode", mode), ("wet", wet)],
            ));
        }
    }
}

#[test]
fn an_extended_block_owns_two_runs_and_old_ids_stay() {
    let registry = registry(extended).unwrap();
    let mut table = StateTable::new(&registry).unwrap();
    assert_eq!(table.state_count(), 1 + 3 + 2 + 1 + 3 + 10);
    let cauldron = table.block_by_name("minecraft:cauldron").unwrap();
    let head = table.block_by_name("minecraft:head").unwrap();
    // The old run is where it was.
    assert_eq!(table.info(cauldron).base, BlockStateId(1));
    assert_eq!(table.info(cauldron).count, 3);
    assert_eq!(table.default_state(cauldron), BlockStateId(1));
    assert_eq!(table.info(cauldron).state_ids().count(), 6);
    for id in 0..table.state_count() as u32 {
        let id = BlockStateId(id);
        assert!(table.is(id, table.block(id)));
    }
    assert_eq!(table.block(BlockStateId(8)), cauldron);
    assert_eq!(table.name(BlockStateId(9)), "minecraft:cauldron");
    let (level, boiling) = (table.key("level"), table.key("boiling"));
    for old in 1..4 {
        let old = BlockStateId(old);
        assert_eq!(table.int(old, level), old.0 as i32 - 1);
        assert!(!table.bool(old, boiling));
        assert!(table.has(old, boiling));
        let hot = table.with_bool(old, boiling, true).unwrap();
        assert_eq!(
            hot,
            BlockStateId(old.0 + 6),
            "the appended run, old state major"
        );
        assert_eq!(table.int(hot, level), old.0 as i32 - 1);
        assert!(table.bool(hot, boiling));
        assert_eq!(table.with_bool(hot, boiling, false), Some(old));
        assert_eq!(table.with_int(hot, level, 2).map(|s| s.0), Some(9));
        assert_eq!(table.cycle(old, boiling), hot);
        assert_eq!(table.cycle(hot, boiling), old);
    }
    // The old state's level still moves inside the first run.
    assert_eq!(
        table.with_int(BlockStateId(1), level, 2),
        Some(BlockStateId(3))
    );
    assert_eq!(table.int_range(BlockStateId(1), boiling), None);
    assert_eq!(table.values(cauldron, boiling).count(), 2);
    // Two extension properties: every combination reachable from every old state.
    let (facing, mode, wet) = (table.key("facing"), table.key("mode"), table.key("wet"));
    for (old, facing_name) in [(4u32, "north"), (5, "south")] {
        let old = BlockStateId(old);
        assert_eq!(table.text(old, mode), "a");
        assert!(!table.bool(old, wet));
        for value in ["a", "b", "c"] {
            for flag in [false, true] {
                let state = table.with_text(old, mode, value).unwrap();
                let state = table.with_bool(state, wet, flag).unwrap();
                assert_eq!(table.text(state, mode), value);
                assert_eq!(table.bool(state, wet), flag);
                assert_eq!(table.text(state, facing), facing_name);
                assert_eq!(table.block(state), head);
                // Same property order from any starting point.
                let other = table.with_bool(old, wet, flag).unwrap();
                let other = table.with_text(other, mode, value).unwrap();
                assert_eq!(state, other);
                let (a, b) = (table.name(state), registry.state(state).unwrap());
                assert_eq!(a, b.name);
                assert_eq!(b.properties["mode"], value);
                assert_eq!(b.properties["wet"], flag.to_string());
                assert_eq!(b.properties["facing"], facing_name);
            }
        }
    }
    // `withPropertiesOf` from a state of the second run.
    let from = table.with_text(BlockStateId(5), mode, "c").unwrap();
    let copy = table.with_properties_of(head, from);
    assert_eq!(table.text(copy, mode), "c");
    assert_eq!(table.text(copy, facing), "south");
    // Blocks without an extension are untouched.
    let stone = table.block_by_name("minecraft:stone").unwrap();
    assert_eq!(table.info(stone).state_ids().count(), 1);
    assert_eq!(table.with_bool(BlockStateId(0), boiling, true), None);
}

#[test]
fn without_extension_states_the_table_is_as_before() {
    let registry = registry(|_| {}).unwrap();
    let mut table = StateTable::new(&registry).unwrap();
    let boiling = table.key("boiling");
    assert_eq!(table.state_count(), 7);
    assert!(table.has(BlockStateId(1), boiling));
    assert_eq!(table.with_bool(BlockStateId(1), boiling, true), None);
}

#[test]
fn a_second_run_that_is_not_an_extension_is_refused() {
    // A second run of states that does not hold every combination.
    let bad = registry(|rows| {
        rows.push(row(
            "minecraft:cauldron",
            &[("level", "0"), ("boiling", "true")],
        ));
    });
    let err = StateTable::new(&bad.unwrap()).err().unwrap();
    assert!(err.to_string().contains("not contiguous"), "{err}");
    // A third run.
    let bad = registry(|rows| {
        extended(rows);
        rows.push(row("mod:block2", &[]));
        for level in ["0", "1", "2"] {
            rows.push(row(
                "minecraft:cauldron",
                &[("level", level), ("boiling", "maybe")],
            ));
        }
    });
    assert!(StateTable::new(&bad.unwrap()).is_err());
}
