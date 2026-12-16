use super::*;

/// Memory probe, not a regression test: builds the tables for about a
/// million block states over the real prepared base, to read the peak with
/// `/usr/bin/time -v`. `HORIZON_TEST_RESOURCES` is the base, `TABLES_PROBE_STATES`
/// the number of mod states (default 1,070,000, past the 2^20 a world held before
/// `engine/block-state-cap`; set 1000000 without it) and `TABLES_PROBE_KEEP` keeps the
/// tables to compare two builds. Run with `--ignored`.
#[test]
#[ignore]
fn probe_tables_memory() {
    let Some(base) = prepared() else {
        return;
    };
    let want: usize = std::env::var("TABLES_PROBE_STATES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1_070_000);
    let scratch = std::env::temp_dir().join(format!("tables-probe-{}", std::process::id()));
    let _ = fs::remove_dir_all(&scratch);
    // Fence-like blocks of 2^16 states: the template's 32 states times 2^11 combinations of booleans.
    let mut files = vec![("horizon-mod.toml".to_owned(), manifest("probe", ""))];
    let mut left = want;
    let mut n = 0;
    while left >= 32 {
        let bools = if left >= 1 << 16 {
            11
        } else {
            (usize::BITS - 1 - (left / 32).leading_zeros()) as usize
        };
        let props: Vec<String> = (0..bools)
            .map(|i| format!(r#""p{i:02}":{{"type":"boolean"}}"#))
            .collect();
        files.push((
            format!("data/probe/horizon/block/wall{n}.json"),
            format!(
                r#"{{"template":"minecraft:oak_fence","item":false,"state_properties":{{{}}}}}"#,
                props.join(",")
            ),
        ));
        left -= 32 << bools;
        n += 1;
    }
    let dir = scratch.join("mod");
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let mods = [folder_mod(&dir, &files)];
    let out = scratch.join("out");
    let inventory = horizon_mod_package::enabled::EnabledMods::new(
        mods.iter().map(|m| (m.id.clone(), mod_api::Side::Both)),
    );
    let began = std::time::Instant::now();
    super::build(&base, Path::new(""), &mods, &out, &inventory).unwrap();
    eprintln!("built {n} blocks in {:?}", began.elapsed());
    let mut sizes: Vec<(u64, String)> = Vec::new();
    for name in JSON_TABLES.iter().chain(&NBT_TABLES) {
        if let Ok(m) = fs::metadata(out.join(name)) {
            sizes.push((m.len(), name.to_string()));
        }
    }
    sizes.sort();
    for (size, name) in sizes.iter().rev().take(8) {
        eprintln!("{size:>12} {name}");
    }
    if std::env::var_os("TABLES_PROBE_KEEP").is_none() {
        fs::remove_dir_all(&scratch).unwrap();
    }
}

/// The rows of a gameplay table as the old tree code wrote them: each `like` row replaced by the row it names.
fn gameplay_rows(bytes: &[u8]) -> Vec<serde_json::Value> {
    let doc: serde_json::Value = serde_json::from_slice(bytes).unwrap();
    let mut rows = doc["states"].as_array().unwrap().clone();
    for index in 0..rows.len() {
        if let Some(like) = rows[index].get("like").and_then(|like| like.as_u64()) {
            let mut row = rows[like as usize].clone();
            row["id"] = rows[index]["id"].clone();
            rows[index] = row;
        }
    }
    rows
}

/// The old tables: every row built as a tag or a JSON value first.
fn tree_bytes(base: &Path, plan: &Plan, name: &str) -> Vec<u8> {
    let path = base.join(name);
    if JSON_TABLES.contains(&name) {
        if name == "entity-types.json" {
            return plan.entity_types_json(&fs::read(&path).unwrap()).unwrap();
        }
        let mut doc = read_json(&path).unwrap();
        plan.json(name, &mut doc).unwrap();
        return serde_json::to_vec(&doc).unwrap();
    }
    let (mut named, _) = nbt::read_named(&fs::read(&path).unwrap(), Limits::tables()).unwrap();
    plan.nbt(&mut named.tag);
    if name == "cached-collision.nbt" || name == "worldgen/blocks/cached-collision.nbt" {
        plan.declared_shapes(&mut named.tag, true).unwrap();
    } else if name == "occlusion.nbt" {
        plan.declared_shapes(&mut named.tag, false).unwrap();
    } else if name == "worldgen/blocks/block-properties.nbt" {
        let occlusion = named.tag.get_mut("occlusion").unwrap();
        plan.declared_shapes(occlusion, false).unwrap();
    }
    nbt::write_named(&named, Limits::tables()).unwrap()
}

/// Every table of the base, rewritten for a handful of blocks that put each
/// kind of state row through the writer (declared properties of every sort, a
/// waterlogged one, declared shapes, a block with no properties), is the same
/// bytes as the old tag and value trees gave.
#[test]
fn the_streamed_tables_are_the_bytes_the_trees_gave() {
    let Some(base) = prepared() else {
        return;
    };
    let scratch = std::env::temp_dir().join(format!("tables-streamed-{}", std::process::id()));
    let _ = fs::remove_dir_all(&scratch);
    let blocks = [
        (
            "fence",
            r#"{"template":"minecraft:oak_fence","state_properties":{"zz_last":{"type":"boolean"},"a_first":{"type":"enum","values":["one","two","three"]}}}"#,
        ),
        (
            "log",
            r#"{"template":"minecraft:oak_log","item":false,"state_properties":{"lit":{"type":"boolean"},"waterlogged":{"type":"boolean"}},
              "shapes":{"properties":["axis"],"values":{"x":[[0,0.25,0.25,1,0.75,0.75]],"y":[[0.25,0,0.25,0.75,1,0.75]],"z":[[0.25,0.25,0,0.75,0.75,1]]}}}"#,
        ),
        (
            "wet",
            r#"{"template":"minecraft:stone","state_properties":{"waterlogged":{"type":"boolean"},"lit":{"type":"boolean"}}}"#,
        ),
        ("plain", r#"{"template":"minecraft:stone","item":false}"#),
        (
            "stairs",
            r#"{"template":"minecraft:oak_stairs","state_properties":{"b":{"type":"boolean"},"a":{"type":"boolean"}}}"#,
        ),
    ];
    let mut files = vec![("horizon-mod.toml".to_owned(), manifest("probe", ""))];
    for (id, declaration) in blocks {
        files.push((
            format!("data/probe/horizon/block/{id}.json"),
            declaration.to_owned(),
        ));
    }
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let mods = [folder_mod(&scratch.join("mod"), &files)];
    let plan = Plan::new(&base, &mods).unwrap();
    assert!(plan.blocks.iter().map(|b| b.order.len()).sum::<usize>() > 300);
    let out = scratch.join("out");
    let overlay = Overlay::new(&base, &out).unwrap();
    let jobs = table_jobs(&base, &overlay).unwrap();
    tables(&base, &plan, &overlay, &jobs).unwrap();
    for (name, _) in &jobs {
        let written = fs::read(out.join(name)).unwrap();
        let tree = tree_bytes(&base, &plan, name);
        if *name == "gameplay-facts.json" {
            // The rows that repeat an earlier one are `like` it, in a smaller table.
            assert!(written.len() < tree.len(), "{} bytes, not under {}", written.len(), tree.len());
            assert!(gameplay_rows(&written) == gameplay_rows(&tree), "{name}");
            continue;
        }
        assert!(
            written == tree,
            "{name}: {} bytes, not {}",
            written.len(),
            tree.len()
        );
    }
    assert!(jobs.len() >= 20, "only {} tables", jobs.len());
    fs::remove_dir_all(&scratch).unwrap();
}

/// A tag tree built to hit every case of the NBT row encoder: rows with
/// entries around `id` and `properties`, with no `properties` or no `id`, a
/// `properties` that is not a compound, another `states` list nested in a
/// compound, and declared properties sorting before, between and after the
/// template's own.
fn nbt_sample_rows() -> Vec<Tag> {
    let string = |s: &str| Tag::String(JavaString::from(s));
    let row = |entries: Vec<(&str, Tag)>| {
        Tag::Compound(Compound::from_iter(
            entries.into_iter().map(|(k, v)| (JavaString::from(k), v)),
        ))
    };
    let properties = |entries: &[(&str, &str)]| {
        Tag::Compound(Compound::from_iter(
            entries
                .iter()
                .map(|(k, v)| (JavaString::from(*k), string(v))),
        ))
    };
    vec![
        row(vec![
            ("id", string("minecraft:test")),
            ("properties", properties(&[("axis", "x"), ("lit", "true")])),
        ]),
        row(vec![
            ("aaa", Tag::Int(7)),
            ("id", string("minecraft:test")),
            ("properties", properties(&[("axis", "y")])),
            ("zzz", Tag::Compound(Compound::new())),
        ]),
        row(vec![("id", string("minecraft:test"))]),
        row(vec![("name", string("no id"))]),
        row(vec![
            ("id", string("minecraft:test")),
            ("properties", Tag::Int(3)),
        ]),
        row(vec![
            ("id", Tag::Int(1)),
            (
                "properties",
                properties(&[("zz", "a"), ("\u{e9}", "b"), ("a_first", "old")]),
            ),
        ]),
    ]
}

fn nbt_sample(rows: Vec<Tag>) -> Tag {
    Tag::Compound(Compound::from([
        (JavaString::from("states"), Tag::List(rows.clone())),
        (
            JavaString::from("cached_shapes"),
            Tag::IntArray((0..rows.len() as i32).collect()),
        ),
        (
            JavaString::from("blocks"),
            Tag::Compound(Compound::from([(
                JavaString::from("minecraft:test"),
                Tag::Byte(17),
            )])),
        ),
        (
            JavaString::from("inner"),
            Tag::Compound(Compound::from([
                (JavaString::from("states"), Tag::List(rows)),
                (JavaString::from("tail"), Tag::Float(1.5f32.to_bits())),
            ])),
        ),
        (JavaString::from("zz_after"), Tag::List(Vec::new())),
    ]))
}

fn streamed_nbt_bytes(plan: &Plan, tag: &Tag) -> Vec<u8> {
    assert!(streamed_nbt::can_stream(plan, tag));
    let mut tag = tag.clone();
    plan.nbt_keeping_states(&mut tag);
    let mut out = Vec::new();
    let mut sink = streamed_nbt::Sink::new(&mut out);
    let named = nbt::NamedTag {
        name: JavaString::from("table"),
        tag,
    };
    streamed_nbt::write_named(plan, named, &mut sink).unwrap();
    sink.finish().unwrap();
    out
}

fn tree_nbt_bytes(plan: &Plan, tag: &Tag) -> Vec<u8> {
    let mut tag = tag.clone();
    plan.nbt(&mut tag);
    let named = nbt::NamedTag {
        name: JavaString::from("table"),
        tag,
    };
    nbt::write_named(&named, Limits::tables()).unwrap()
}

fn nbt_plan(tag: &str, declaration: &str, rows: usize) -> (PathBuf, Plan<'static>) {
    let states: Vec<String> = (0..rows)
        .map(|_| r#"["minecraft:test",false,false,"",{"id":"minecraft:test"}]"#.to_owned())
        .collect();
    let facts = format!(
        r#"{{"states":[{}],"defaults":{{"minecraft:test":0}}}}"#,
        states.join(",")
    );
    let (base, mods) = block_base_of(tag, &[declaration], &facts);
    // The plan borrows its mods for as long as the process runs.
    let mods: &'static [ContentMod] = Box::leak(mods.into_boxed_slice());
    let base_path: &'static Path = Box::leak(base.clone().into_boxed_path());
    (base, Plan::new(base_path, mods).unwrap())
}

/// The NBT rows a block adds are the bytes the tag tree gave, whatever the
/// template row looks like and wherever the declared properties sort.
#[test]
fn streamed_nbt_rows_are_the_bytes_the_tag_tree_gave() {
    let declaration = r#"{"template":"minecraft:test","item":false,"state_properties":{
        "zz":{"type":"boolean"},"lit":{"type":"boolean"},
        "a_first":{"type":"enum","values":["x","y","z"]},"b":{"type":"boolean"}}}"#;
    let rows = nbt_sample_rows();
    let (base, plan) = nbt_plan("streamed-nbt-rows", declaration, rows.len());
    let tag = nbt_sample(rows);
    let (tree, streamed) = (tree_nbt_bytes(&plan, &tag), streamed_nbt_bytes(&plan, &tag));
    // 24 combinations of each of 6 template states, twice (the nested list).
    assert!(plan.blocks[0].order.len() >= 6 * 24);
    assert!(
        tree == streamed,
        "{} bytes, not {}",
        streamed.len(),
        tree.len()
    );
    fs::remove_dir_all(&base).unwrap();
}

/// A block with no declared properties adds its template's rows with only the
/// id changed, and a table the mods add no block to is its own bytes.
#[test]
fn streamed_nbt_rows_without_properties_or_blocks() {
    let rows = nbt_sample_rows();
    let tag = nbt_sample(rows.clone());
    let (base, plan) = nbt_plan(
        "streamed-nbt-plain",
        r#"{"template":"minecraft:test","item":false}"#,
        rows.len(),
    );
    assert!(tree_nbt_bytes(&plan, &tag) == streamed_nbt_bytes(&plan, &tag));
    fs::remove_dir_all(&base).unwrap();
    let (base, plan) = {
        let (base, mods) = block_base_of(
            "streamed-nbt-none",
            &[],
            r#"{"states":[["a",false,false,"",{"id":"a"}]],"defaults":{}}"#,
        );
        let mods: &'static [ContentMod] = Box::leak(mods.into_boxed_slice());
        let path: &'static Path = Box::leak(base.clone().into_boxed_path());
        (base, Plan::new(path, mods).unwrap())
    };
    let tag = nbt_sample(nbt_sample_rows().into_iter().take(1).collect());
    let original = nbt::write_named(
        &nbt::NamedTag {
            name: JavaString::from("table"),
            tag: tag.clone(),
        },
        Limits::tables(),
    )
    .unwrap();
    assert!(tree_nbt_bytes(&plan, &tag) == original);
    assert!(streamed_nbt_bytes(&plan, &tag) == original);
    fs::remove_dir_all(&base).unwrap();
}

/// The boundary of the byte cap: a table of exactly the cap's bytes is
/// written, one byte more is refused, as `nbt::write_named` does.
#[test]
fn streamed_nbt_obeys_the_byte_cap_exactly() {
    let rows = nbt_sample_rows();
    let tag = nbt_sample(rows.clone());
    let (base, plan) = nbt_plan(
        "streamed-nbt-cap",
        r#"{"template":"minecraft:test","item":false,"state_properties":{"lit":{"type":"boolean"}}}"#,
        rows.len(),
    );
    let size = streamed_nbt_bytes(&plan, &tag).len() as u64;
    let write = |cap: u64| {
        let mut tag = tag.clone();
        plan.nbt_keeping_states(&mut tag);
        let named = nbt::NamedTag {
            name: JavaString::from("table"),
            tag,
        };
        let mut sink = streamed_nbt::Sink::with_cap(Vec::new(), cap);
        streamed_nbt::write_named(&plan, named, &mut sink).map_err(|e| e.to_string())
    };
    assert!(write(size).is_ok());
    assert_eq!(write(size - 1).unwrap_err(), "byte limit exceeded");
    fs::remove_dir_all(&base).unwrap();
}

fn json_sample(tag: &str, declaration: &str) -> (PathBuf, Plan<'static>) {
    let facts = r#"{"states":[
      ["minecraft:test",false,false,"",{"id":"minecraft:test","properties":{"axis":"x"}}],
      ["minecraft:test",false,true,"",{"id":"minecraft:test","properties":{"axis":"y"}}],
      ["minecraft:test",true,false,"",{"id":"minecraft:test"}]],
      "defaults":{"minecraft:test":0}}"#;
    let (base, mods) = block_base_of(tag, &[declaration], facts);
    let mods: &'static [ContentMod] = Box::leak(mods.into_boxed_slice());
    let path: &'static Path = Box::leak(base.clone().into_boxed_path());
    (base, Plan::new(path, mods).unwrap())
}

/// The JSON lists of states are the bytes the value trees gave, for every
/// table that has them (rows by state, a bare list, ids in lists, a list per block).
#[test]
fn streamed_json_tables_are_the_bytes_the_value_trees_gave() {
    let declaration = r#"{"template":"minecraft:test","state_properties":{
        "waterlogged":{"type":"boolean"},"lit":{"type":"boolean"},
        "kind":{"type":"enum","values":["a","b","c"]}}}"#;
    let (base, plan) = json_sample("streamed-json", declaration);
    let n = plan.states;
    let rows = |row: &str| format!("[{}]", vec![row; n].join(","));
    let gameplay_row =
        r#"{"id":0,"item":"minecraft:test","sound":{"volume":1.0},"can_occlude":true}"#;
    let docs: Vec<(&str, String)> = vec![
        (
            "facts.json",
            r#"{"states":[
              ["minecraft:test",false,false,"",{"id":"minecraft:test","properties":{"axis":"x"}}],
              ["minecraft:test",false,true,"",{"id":"minecraft:test","properties":{"axis":"y"}}],
              ["minecraft:test",true,false,"",{"id":"minecraft:test"}]],
              "defaults":{"minecraft:test":0}}"#
                .to_owned(),
        ),
        ("gameplay-facts.json", format!(r#"{{"states":{},"x":1}}"#, rows(gameplay_row))),
        (
            "block-behaviours.json",
            format!(
                r#"{{"states":{},"blocks":[{{"name":"minecraft:test","fields":{{}}}}],"items":{{}}}}"#,
                rows(r#"["OPEN",3,0,0,false]"#)
            ),
        ),
        ("mob-data.json", format!(r#"{{"states":{}}}"#, rows(r#"["OPEN",129]"#))),
        ("worldgen/block_flags.json", rows(r#"[1,false]"#)),
        (
            "worldgen/blocks/structure-blocks.json",
            format!(
                r#"{{"rotate":{r},"mirror":{r},"full_block":{r},"states":{n}}}"#,
                r = format!("[{}]", (0..n).map(|i| i.to_string()).collect::<Vec<_>>().join(","))
            ),
        ),
        (
            "model-states.json",
            r#"{"minecraft:test":{"schema":{"axis":{"named":["x","y"]}},"states":[{"axis":"x"},{"axis":"y"},{}]}}"#
                .to_owned(),
        ),
        ("render-definitions.json", r#"{"minecraft:test":{"states":[0,1,2]}}"#.to_owned()),
    ];
    for (name, text) in docs {
        let doc: J = serde_json::from_str(&text).unwrap();
        let tree = {
            let mut doc = doc.clone();
            plan.json(name, &mut doc).unwrap();
            serde_json::to_vec(&doc).unwrap()
        };
        let mut doc = doc;
        let mut deferred = Vec::new();
        plan.json_streamed(name, &mut doc, &mut deferred).unwrap();
        assert!(!deferred.is_empty(), "{name}: nothing deferred");
        let mut streamed = Vec::new();
        streamed_json::write(&plan, &doc, &deferred, &mut streamed).unwrap();
        if name == "gameplay-facts.json" {
            // Rows that repeat an earlier one are written as `like` it: the same rows once put back.
            assert!(
                gameplay_rows(&streamed).len() == gameplay_rows(&tree).len()
                    && serde_json::from_slice::<serde_json::Value>(&streamed).unwrap()["states"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|row| row.get("like").is_some()),
                "no row repeats another"
            );
            assert!(streamed.len() < tree.len());
            assert_eq!(gameplay_rows(&tree), gameplay_rows(&streamed), "{name}");
            continue;
        }
        assert!(
            tree == streamed,
            "{name}: {} bytes, not {}",
            streamed.len(),
            tree.len()
        );
    }
    fs::remove_dir_all(&base).unwrap();
}
