use super::*;

/// A base root whose one block, `minecraft:test` (axis x/y), is extended with a `boiling`
/// property by a mod that declares no block of its own.
fn extended_base(tag: &str, extension: &str) -> (PathBuf, Vec<ContentMod>) {
    let (base, _) = block_base(tag, &[]);
    let dir = base.parent().unwrap().join("ext-mod");
    let mods = vec![folder_mod(
        &dir,
        &[
            ("horizon-mod.toml", &manifest("testmod", "")),
            ("data/testmod/horizon/block_extension/test.json", extension),
        ],
    )];
    (base, mods)
}

const BOILING: &str = r#"{"block":"minecraft:test","state_properties":{"boiling":{"type":"boolean"}},"default_state":{"boiling":"false"}}"#;

fn properties(row: &J) -> &J {
    let J::Arr(parts) = row else { panic!("row") };
    parts[4].get("properties").unwrap()
}

#[test]
fn a_block_extension_keeps_the_old_ids_and_appends_the_new_states() {
    let (base, mods) = extended_base("ext-facts", BOILING);
    let plan = Plan::new(&base, &mods).unwrap();
    assert_eq!(plan.extensions.len(), 1);
    assert!(plan.blocks.is_empty());
    let mut facts: J =
        serde_json::from_slice(&fs::read(base.join("facts.json")).unwrap()).unwrap();
    plan.json("facts.json", &mut facts).unwrap();
    let Some(J::Arr(rows)) = facts.get("states") else {
        panic!("states")
    };
    // 2 old states, one added per old state (boiling=true)
    assert_eq!(rows.len(), 4);
    for (id, axis, boiling) in [(0, "x", "false"), (1, "y", "false"), (2, "x", "true"), (3, "y", "true")] {
        let props = properties(&rows[id]);
        assert_eq!(props.get("axis"), Some(&J::Str(axis.into())), "state {id}");
        assert_eq!(props.get("boiling"), Some(&J::Str(boiling.into())), "state {id}");
        let J::Arr(parts) = &rows[id] else { panic!() };
        assert_eq!(parts[0], J::Str("minecraft:test".into()), "state {id} keeps its block name");
    }
    // the default state is still state 0 and the vanilla block is not renamed
    assert_eq!(facts.get("defaults").and_then(|d| d.get("minecraft:test")), Some(&J::Num(0.into())));
    assert_eq!(plan.states, 2);
    fs::remove_dir_all(base.parent().unwrap()).unwrap();
}

#[test]
fn a_block_extension_default_state_picks_the_value_the_old_states_get() {
    let json = r#"{"block":"minecraft:test","state_properties":{"mode":{"type":"enum","values":["a","b","c"]}},"default_state":{"mode":"b"}}"#;
    let (base, mods) = extended_base("ext-default", json);
    let plan = Plan::new(&base, &mods).unwrap();
    let mut facts: J =
        serde_json::from_slice(&fs::read(base.join("facts.json")).unwrap()).unwrap();
    plan.json("facts.json", &mut facts).unwrap();
    let Some(J::Arr(rows)) = facts.get("states") else {
        panic!("states")
    };
    assert_eq!(rows.len(), 2 + 2 * 2);
    assert_eq!(properties(&rows[0]).get("mode"), Some(&J::Str("b".into())));
    assert_eq!(properties(&rows[1]).get("mode"), Some(&J::Str("b".into())));
    let added: Vec<_> = rows[2..].iter().map(|r| properties(r).get("mode").cloned().unwrap()).collect();
    assert_eq!(added, ["c", "a", "c", "a"].map(|v| J::Str(v.into())));
    fs::remove_dir_all(base.parent().unwrap()).unwrap();
}

#[test]
fn a_block_extension_extends_the_nbt_tables_and_the_gameplay_rows() {
    let (base, mods) = extended_base("ext-nbt", BOILING);
    let plan = Plan::new(&base, &mods).unwrap();
    let mut tag = Tag::Compound(Compound::from([
        (
            JavaString::from("states"),
            Tag::List(vec![test_state_row("x"), test_state_row("y")]),
        ),
        (JavaString::from("cached_shapes"), Tag::IntArray(vec![7, 9])),
    ]));
    plan.nbt(&mut tag);
    let Some(Tag::List(states)) = tag.get("states") else { panic!("states") };
    let Some(Tag::IntArray(shapes)) = tag.get("cached_shapes") else { panic!("shapes") };
    assert_eq!(states.len(), 4);
    assert_eq!(shapes, &vec![7, 9, 7, 9]);
    let boiling = |i: usize| match states[i].get("properties").and_then(|p| p.get("boiling")) {
        Some(Tag::String(v)) => v.to_string_lossy(),
        other => panic!("{other:?}"),
    };
    assert_eq!([boiling(0), boiling(1), boiling(2), boiling(3)], ["false", "false", "true", "true"]);
    // gameplay rows: one more per old state, the vanilla block keeps its item
    let mut gameplay: J =
        serde_json::from_slice(&fs::read(base.join("gameplay-facts.json")).unwrap()).unwrap();
    plan.json("gameplay-facts.json", &mut gameplay).unwrap();
    let Some(J::Arr(rows)) = gameplay.get("states") else { panic!("states") };
    assert_eq!(rows.len(), 4);
    for row in rows {
        assert_eq!(row.get("item"), Some(&J::Str("minecraft:test".into())));
    }
    fs::remove_dir_all(base.parent().unwrap()).unwrap();
}

#[test]
fn a_block_extension_is_refused_for_a_property_the_block_has_or_an_unknown_block() {
    let clash = r#"{"block":"minecraft:test","state_properties":{"axis":{"type":"boolean"}}}"#;
    let (base, mods) = extended_base("ext-clash", clash);
    assert!(Plan::new(&base, &mods).is_err());
    fs::remove_dir_all(base.parent().unwrap()).unwrap();
    let unknown = r#"{"block":"minecraft:nothing","state_properties":{"boiling":{"type":"boolean"}}}"#;
    let (base, mods) = extended_base("ext-unknown", unknown);
    assert!(Plan::new(&base, &mods).is_err());
    fs::remove_dir_all(base.parent().unwrap()).unwrap();
}

/// A base root with `extended_base`'s extension plus a second mod whose block names the extended
/// vanilla block as its template.
fn extended_base_with_copy(tag: &str) -> (PathBuf, Vec<ContentMod>) {
    let (base, mut mods) = extended_base(tag, BOILING);
    let dir = base.parent().unwrap().join("copy-mod");
    mods.push(folder_mod(
        &dir,
        &[
            ("horizon-mod.toml", &manifest("copymod", "")),
            ("data/copymod/horizon/block/copy.json", r#"{"template":"minecraft:test"}"#),
        ],
    ));
    (base, mods)
}

#[test]
fn a_mod_block_with_an_extended_template_does_not_gain_the_extension_properties() {
    let (base, mods) = extended_base_with_copy("ext-template");
    let plan = Plan::new(&base, &mods).unwrap();
    // the mod's own block first (ids 2, 3), then the extension's new states (ids 4, 5)
    let mut facts: J = serde_json::from_slice(&fs::read(base.join("facts.json")).unwrap()).unwrap();
    plan.json("facts.json", &mut facts).unwrap();
    let Some(J::Arr(rows)) = facts.get("states") else { panic!("states") };
    assert_eq!(rows.len(), 6);
    for id in [2, 3] {
        let J::Arr(parts) = &rows[id] else { panic!() };
        assert_eq!(parts[0], J::Str("copymod:copy".into()), "state {id}");
        assert_eq!(properties(&rows[id]).get("boiling"), None, "state {id} has no boiling");
        assert!(properties(&rows[id]).get("axis").is_some(), "state {id}");
    }
    assert_eq!(properties(&rows[0]).get("boiling"), Some(&J::Str("false".into())));
    assert_eq!(properties(&rows[4]).get("boiling"), Some(&J::Str("true".into())));
    // the same in an NBT `states` table, read as a tree and as it is streamed
    let table = || {
        Tag::Compound(Compound::from([(
            JavaString::from("states"),
            Tag::List(vec![test_state_row("x"), test_state_row("y")]),
        )]))
    };
    let check = |states: &[Tag], how: &str| {
        assert_eq!(states.len(), 6, "{how}");
        let boiling = |i: usize| match states[i].get("properties").and_then(|p| p.get("boiling")) {
            Some(Tag::String(v)) => Some(v.to_string_lossy().to_string()),
            _ => None,
        };
        assert_eq!(boiling(0).as_deref(), Some("false"), "{how}: the vanilla state gains the default");
        assert_eq!(boiling(2), None, "{how}: the copy keeps the template as it was");
        assert_eq!(boiling(3), None, "{how}: the copy keeps the template as it was");
        assert_eq!(boiling(4).as_deref(), Some("true"), "{how}");
    };
    let mut tree = table();
    plan.nbt(&mut tree);
    let Some(Tag::List(states)) = tree.get("states") else { panic!("states") };
    check(states, "tree");
    let mut named = nbt::NamedTag { name: JavaString::from(""), tag: table() };
    plan.nbt_keeping_states(&mut named.tag);
    let mut bytes = Vec::new();
    {
        let mut sink = streamed_nbt::Sink::new(&mut bytes);
        streamed_nbt::write_named(&plan, named, &mut sink).unwrap();
        sink.finish().unwrap();
    }
    let (read, _) = nbt::read_named(&bytes, Limits::tables()).unwrap();
    let Some(Tag::List(states)) = read.tag.get("states") else { panic!("states") };
    check(states, "streamed");
    fs::remove_dir_all(base.parent().unwrap()).unwrap();
}
