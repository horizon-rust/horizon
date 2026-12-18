use super::*;
use horizon_world::conditions::LoadConditions;
/// Only 26.3's canonical worldgen feature folder is admitted.
#[test]
fn worldgen_entry_reads_the_feature_folder() {
    assert_eq!(
        worldgen_entry("data/zinc/worldgen/feature/ore_zinc.json"),
        Some(("worldgen/features.json", "zinc:ore_zinc".to_owned()))
    );
    assert_eq!(
        worldgen_entry("data/zinc/worldgen/biome/foo.json"),
        Some(("worldgen/biomes.json", "zinc:foo".to_owned()))
    );
    // Vanilla's biomes are not read from mods.
    assert_eq!(
        worldgen_entry("data/minecraft/worldgen/biome/plains.json"),
        None
    );
    // A NeoForge data map on biomes is not a biome.
    assert_eq!(
        worldgen_entry("data/zinc/data_maps/worldgen/biome/map_color.json"),
        None
    );
    for folder in ["configured_feature", "nope"] {
        assert_eq!(
            worldgen_entry(&format!("data/zinc/worldgen/{folder}/ore_zinc.json")),
            None
        );
    }
}

#[test]
#[ignore = "daily"]
fn registered_conditions_select_content_root_tags_and_structure_modifiers() {
    let scratch = tempfile::tempdir().unwrap();
    let Some(base) = prepared() else {
        return;
    };
    let inventory =
        horizon_mod_package::enabled::EnabledMods::new([("testmod".into(), mod_api::Side::Both)]);
    let package = folder_mod(
        &scratch.path().join("mod"),
        &[
            ("horizon-mod.toml", &manifest("testmod", "")),
            (
                "data/testmod/tags/block/flag.json",
                r#"{"neoforge:conditions":[{"type":"testmod:flag","value":true}],"values":["minecraft:stone"]}"#,
            ),
            (
                "data/testmod/neoforge/structure_modifier/rabbits.json",
                r#"{"neoforge:conditions":[{"type":"testmod:flag","value":true}],"type":"neoforge:add_spawns","structures":"minecraft:swamp_hut","spawners":{"type":"minecraft:rabbit","weight":3,"minCount":1,"maxCount":1}}"#,
            ),
        ],
    );
    let mut previous: Option<PathBuf> = None;
    for enabled in [true, false] {
        let conditions = LoadConditions::new(["testmod"]).with_lookup(
            BTreeMap::from([("testmod".into(), "testmod".into())]),
            move |name, args| {
                (name == "testmod:flag").then(|| Ok(enabled && args["value"].as_bool().unwrap()))
            },
        );
        let out = super::super::resource_root_with_conditions(
            &base,
            Path::new(""),
            std::slice::from_ref(&package),
            &scratch.path().join("cache"),
            &inventory,
            &conditions,
        )
        .unwrap();
        let tag_file = out.join("data/testmod/tags/block/flag.json");
        assert!(tag_file.exists());
        if enabled {
            let value: serde_json::Value =
                serde_json::from_slice(&fs::read(tag_file).unwrap()).unwrap();
            assert_eq!(value["values"], serde_json::json!(["minecraft:stone"]));
            assert!(value.get("neoforge:conditions").is_none());
        }
        let spawns = crate::mobs::spawn_selection::StructureSpawns::load(&out);
        let rabbits = spawns
            .get("minecraft:swamp_hut", "creature")
            .is_some_and(|entry| {
                entry
                    .spawns
                    .iter()
                    .any(|spawn| spawn.entity == "minecraft:rabbit")
            });
        assert_eq!(rabbits, enabled);
        assert_eq!(conditions.check_errors(), Ok(()));
        if let Some(old) = &previous {
            assert_ne!(old, &out);
            assert!(
                old.join("data/testmod/tags/block/flag.json").exists(),
                "old usable root was overwritten"
            );
        }
        previous = Some(out);
    }
}

#[test]
fn code_only_mods_with_registered_conditions_reuse_their_root() {
    let scratch = tempfile::tempdir().unwrap();
    let base = scratch.path().join("base");
    fs::create_dir_all(base.join("assets")).unwrap();
    fs::write(base.join("horizon-resources.json"), b"{}").unwrap();
    let inventory =
        horizon_mod_package::enabled::EnabledMods::new([("codeonly".into(), mod_api::Side::Both)]);
    let roots: Vec<PathBuf> = (0..2)
        .map(|_| {
            let conditions = LoadConditions::new(["codeonly"]).with_lookup(
                BTreeMap::from([("codeonly".into(), "codeonly".into())]),
                |_, _| Some(Ok(true)),
            );
            assert!(conditions.has_registered());
            super::super::resource_root_with_conditions(
                &base,
                Path::new(""),
                &[],
                &scratch.path().join("cache"),
                &inventory,
                &conditions,
            )
            .unwrap()
        })
        .collect();
    assert_ne!(roots[0], base);
    assert_eq!(roots[0], roots[1]);
}

#[test]
fn conditional_base_tag_does_not_gate_later_accepted_layers() {
    let base = r#"{"neoforge:conditions":[{"type":"neoforge:mod_loaded","modid":"code_only"}],"values":["minecraft:stone"]}"#;
    let more = [J::Str("minecraft:dirt".into())];
    for enabled in [false, true] {
        let merged: serde_json::Value = serde_json::from_str(
            &merge_tag(
                Some(base),
                &[TagLayers {
                    values: more.as_slice(),
                    remove: &[],
                }],
                false,
                "conditional",
                &horizon_world::conditions::LoadConditions::new(if enabled {
                    vec!["code_only"]
                } else {
                    vec![]
                }),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(
            merged["values"],
            serde_json::json!(["minecraft:stone", "minecraft:dirt"])
        );
        assert!(merged.get("neoforge:conditions").is_none());
    }
}

#[test]
fn tags_merge_without_repeats() {
    let vanilla = r#"{"values": ["minecraft:stone"]}"#;
    let more = [
        J::Str("ruby:ruby_block".into()),
        J::Str("minecraft:stone".into()),
    ];
    let merged: serde_json::Value = serde_json::from_str(
        &merge_tag(
            Some(vanilla),
            &[TagLayers {
                values: more.as_slice(),
                remove: &[],
            }],
            false,
            "t",
            &horizon_world::conditions::LoadConditions::vanilla(),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        merged["values"],
        serde_json::json!(["minecraft:stone", "ruby:ruby_block", "minecraft:stone"])
    );
}

#[test]
#[ignore = "daily"]
fn failed_condition_build_removes_generated_staging() {
    let Some(base) = prepared() else {
        return;
    };
    let scratch = tempfile::tempdir().unwrap();
    let package = folder_mod(
        &scratch.path().join("module"),
        &[
            ("horizon-mod.toml", &manifest("testmod", "")),
            (
                "data/testmod/neoforge/structure_modifier/bad.json",
                r#"{"neoforge:conditions":[{"type":"testmod:flag","value":"bad"}],"values":["minecraft:stone"]}"#,
            ),
        ],
    );
    let conditions = LoadConditions::new([]).with_lookup(
        BTreeMap::from([("testmod".into(), "testmod".into())]),
        |name, _| (name == "testmod:flag").then(|| Err("bad value".into())),
    );
    let out = scratch.path().join("candidate");
    let error = super::super::build_with_conditions(
        &base,
        Path::new(""),
        &[package],
        &out,
        &horizon_mod_package::enabled::EnabledMods::default(),
        &conditions,
    )
    .unwrap_err()
    .to_string();
    assert!(
        error.contains("data/testmod/neoforge/structure_modifier/bad.json"),
        "{error}"
    );
    assert!(!out.exists());
    assert!(!scratch.path().join("candidate-tables").exists());
}

#[test]
fn removals_follow_the_tag_file_and_a_replace_drops_them() {
    let vanilla =
        r#"{"values": ["minecraft:stone", "minecraft:dirt"], "remove": ["minecraft:sand"]}"#;
    let ids = |ids: &[&str]| -> Vec<J> { ids.iter().map(|i| J::Str((*i).into())).collect() };
    let merged: serde_json::Value = serde_json::from_str(
        &merge_tag(
            Some(vanilla),
            &[TagLayers {
                values: &ids(&["test:ruby"]),
                remove: &ids(&["minecraft:dirt"]),
            }],
            false,
            "t",
            &LoadConditions::vanilla(),
        )
        .unwrap(),
    )
    .unwrap();
    // The vanilla file's removals apply right after its values, then the
    // mods' adds and removals join `values` in load order, each removal
    // carried as `{"id", "remove": true}`.
    assert_eq!(
        merged["values"],
        serde_json::json!(["minecraft:stone", "minecraft:dirt",
            {"id": "minecraft:sand", "remove": true}, "test:ruby",
            {"id": "minecraft:dirt", "remove": true}])
    );
    assert_eq!(merged["remove"], serde_json::Value::Null);
    let file = "data/minecraft/tags/item/things.json";
    let mut merge = TagMerge::default();
    merge.add("a", file, false, true, &ids(&["a:x"]));
    if let Some((_, remove)) = merge.layers.last_mut() {
        remove.extend(ids(&["minecraft:dirt"]));
    }
    merge.add("b", file, true, true, &ids(&["b:y"]));
    assert!(merge.layers.iter().all(|(_, remove)| remove.is_empty()));
}

#[test]
fn replacing_a_content_tag_keeps_replace_for_lower_layers() {
    let file = "data/c/tags/item/ingots/iron.json";
    let values = [J::Str("minecraft:gold_ingot".into())];
    let mut merge = TagMerge::default();
    merge.add("fixture", file, true, true, &values);
    let merged: serde_json::Value = serde_json::from_str(
        &merge_tag(
            None,
            &merge.layers(),
            merge.replaced,
            file,
            &LoadConditions::vanilla(),
        )
        .unwrap(),
    )
    .unwrap();

    let seed = serde_json::json!({"values": ["minecraft:iron_ingot"]});
    let mut layers = horizon_world::tag_layers::TagLayers::from_file(&seed);
    layers.push(&merged);
    assert_eq!(layers.build(|_| Vec::new()), ["minecraft:gold_ingot"]);
}

/// The order the mods' layers keep: a lower mod's removal, then a higher
/// mod's add of the same entry, ends with the entry in the merged file, and
/// the folder walks it back in.
#[test]
fn a_higher_mod_adds_back_what_a_lower_one_removed() {
    let ids = |ids: &[&str]| -> Vec<J> { ids.iter().map(|i| J::Str((*i).into())).collect() };
    let file = "data/minecraft/tags/item/things.json";
    let mut merge = TagMerge::default();
    merge.add("low", file, false, true, &ids(&["a:x"]));
    if let Some((_, remove)) = merge.layers.last_mut() {
        remove.extend(ids(&["minecraft:sand"]));
    }
    merge.add("high", file, false, true, &ids(&["minecraft:sand", "b:y"]));
    merge.add("last", file, false, true, &[]);
    if let Some((_, remove)) = merge.layers.last_mut() {
        remove.extend(ids(&["minecraft:stone"]));
    }
    merge.add("restore", file, false, true, &ids(&["minecraft:stone"]));
    merge.add("remove-again", file, false, true, &[]);
    if let Some((_, remove)) = merge.layers.last_mut() {
        remove.extend(ids(&["minecraft:stone"]));
    }
    let merged: serde_json::Value = serde_json::from_str(
        &merge_tag(
            Some(r#"{"values": ["minecraft:stone", "minecraft:sand"]}"#),
            &merge.layers(),
            false,
            "t",
            &LoadConditions::vanilla(),
        )
        .unwrap(),
    )
    .unwrap();
    // The fold (TagLayers::build) reads the entries in order: x, sand out,
    // sand back in, y.
    let layers = horizon_world::tag_layers::TagLayers::from_file(&merged);
    assert_eq!(
        layers.build(|_| Vec::new()),
        ["a:x", "minecraft:sand", "b:y"]
    );
}

#[test]
fn a_mods_noise_density_and_settings_files_are_its_own_never_vanillas() {
    assert_eq!(
        worldgen_entry("data/inc/worldgen/noise/climate/erosion.json"),
        Some(("worldgen/noises.json", "inc:climate/erosion".to_owned()))
    );
    assert_eq!(
        worldgen_entry("data/inc/worldgen/density_function/climate/depth.json"),
        Some(("worldgen/densities.json", "inc:climate/depth".to_owned()))
    );
    assert_eq!(
        worldgen_entry("data/inc/worldgen/noise_settings/nether_climate.json"),
        Some((SETTINGS, "inc:nether_climate".to_owned()))
    );
    for vanilla in [
        "data/minecraft/worldgen/noise/temperature.json",
        "data/minecraft/worldgen/density_function/y.json",
        "data/minecraft/worldgen/noise_settings/nether.json",
    ] {
        assert_eq!(worldgen_entry(vanilla), None, "{vanilla}");
    }
}

#[test]
fn a_router_override_replaces_only_the_climate_inputs_of_the_settings_it_names() {
    let text = r#"{"horizon:router_override":"minecraft:nether","noise_router":{"erosion":"inc:climate/erosion","depth":0.5}}"#;
    let addition = Addition::read(SETTINGS, text).unwrap().expect("an override");
    let mut doc: J = serde_json::from_str(
        r#"{"minecraft:nether":"{\"noise_router\":{\"erosion\":0.0,\"depth\":0.0,\"final_density\":1.0}}","minecraft:overworld":"{\"noise_router\":{\"erosion\":1.0}}"}"#,
    )
    .unwrap();
    addition.apply(&mut doc).unwrap();
    let nether: J = match doc.get("minecraft:nether") {
        Some(J::Str(t)) => serde_json::from_str(t).unwrap(),
        other => panic!("{other:?}"),
    };
    let router = nether.get("noise_router").unwrap();
    assert_eq!(router.get("erosion"), Some(&J::Str("inc:climate/erosion".into())));
    assert_eq!(router.get("depth"), Some(&J::Num(serde_json::Number::from_f64(0.5).unwrap())));
    assert_eq!(router.get("final_density"), Some(&J::Num(serde_json::Number::from_f64(1.0).unwrap())));
    // The Overworld's settings are not named: untouched.
    assert_eq!(
        doc.get("minecraft:overworld"),
        Some(&J::Str(r#"{"noise_router":{"erosion":1.0}}"#.into()))
    );
    // Terrain inputs are refused, a plain settings file is no override.
    let terrain = r#"{"horizon:router_override":"minecraft:nether","noise_router":{"final_density":0}}"#;
    assert!(Addition::read(SETTINGS, terrain).is_err());
    assert!(Addition::read(SETTINGS, r#"{"noise_router":{}}"#).unwrap().is_none());
}

#[test]
fn a_terrain_router_override_may_set_the_terrain_inputs_and_the_surface_rule() {
    let text = r#"{"horizon:router_override":"minecraft:nether","horizon:router_override_terrain":true,"material_rule":{"type":"minecraft:block","result_state":{"Name":"minecraft:stone"}},"noise_router":{"final_density":"inc:final_density","erosion":0.5}}"#;
    let addition = Addition::read(SETTINGS, text).unwrap().expect("an override");
    let mut doc: J = serde_json::from_str(
        r#"{"minecraft:nether":"{\"material_rule\":\"minecraft:nether\",\"noise_router\":{\"erosion\":0.0,\"final_density\":1.0}}"}"#,
    )
    .unwrap();
    addition.apply(&mut doc).unwrap();
    let nether: J = match doc.get("minecraft:nether") {
        Some(J::Str(t)) => serde_json::from_str(t).unwrap(),
        other => panic!("{other:?}"),
    };
    let router = nether.get("noise_router").unwrap();
    assert_eq!(router.get("final_density"), Some(&J::Str("inc:final_density".into())));
    assert_eq!(router.get("erosion"), Some(&J::Num(serde_json::Number::from_f64(0.5).unwrap())));
    assert!(matches!(nether.get("material_rule"), Some(J::Obj(_))));
    // The flag must be true: a false flag keeps the climate-only rule.
    let off = r#"{"horizon:router_override":"minecraft:nether","horizon:router_override_terrain":false,"noise_router":{"final_density":0}}"#;
    assert!(Addition::read(SETTINGS, off).is_err());
}

/// A content root built for registered conditions is found again by a later start: it is the
/// same folder while the handlers answer as they did, and a new one, beside the old, when one
/// answer changes. The next start then reuses the new one.
#[test]
#[ignore = "daily"]
fn a_root_built_with_registered_conditions_is_reused_while_the_answers_hold() {
    let scratch = tempfile::tempdir().unwrap();
    let Some(base) = prepared() else {
        return;
    };
    let inventory =
        horizon_mod_package::enabled::EnabledMods::new([("testmod".into(), mod_api::Side::Both)]);
    let package = folder_mod(
        &scratch.path().join("mod"),
        &[
            ("horizon-mod.toml", &manifest("testmod", "")),
            (
                "data/testmod/tags/block/flag.json",
                r#"{"neoforge:conditions":[{"type":"testmod:flag","value":true}],"values":["minecraft:stone"]}"#,
            ),
            // Conditions on files the build reads are what a root depends on.
            (
                "data/testmod/neoforge/structure_modifier/rabbits.json",
                r#"{"neoforge:conditions":[{"type":"testmod:flag","value":true}],"type":"neoforge:add_spawns","structures":"minecraft:swamp_hut","spawners":{"type":"minecraft:rabbit","weight":3,"minCount":1,"maxCount":1}}"#,
            ),
        ],
    );
    let cache = scratch.path().join("cache");
    let start = |enabled: bool| {
        let conditions = LoadConditions::new(["testmod"]).with_lookup(
            BTreeMap::from([("testmod".into(), "testmod".into())]),
            move |name, args| {
                (name == "testmod:flag").then(|| Ok(enabled && args["value"].as_bool().unwrap()))
            },
        );
        super::super::resource_root_with_conditions(
            &base,
            Path::new(""),
            std::slice::from_ref(&package),
            &cache,
            &inventory,
            &conditions,
        )
        .unwrap()
    };
    let first = start(true);
    let saved = fs::read_to_string(first.join("horizon-mod-content-handler-answers.json")).unwrap();
    assert!(saved.contains("testmod:flag"), "the answers are recorded: {saved}");
    // Same answers: the same root, without a build (the tag file is the one the build wrote).
    let written = fs::metadata(first.join("data/testmod/tags/block/flag.json"))
        .unwrap()
        .modified()
        .unwrap();
    let again = start(true);
    assert_eq!(first, again);
    assert_eq!(
        written,
        fs::metadata(again.join("data/testmod/tags/block/flag.json"))
            .unwrap()
            .modified()
            .unwrap()
    );
    // One answer changed: a new root, and the old one is left whole.
    let changed = start(false);
    assert_ne!(first, changed);
    assert!(first.join("data/testmod/tags/block/flag.json").exists());
    // The index now names the new one.
    assert_eq!(start(false), changed);
    // The old answers no longer match the index's root: built again, a third root.
    let third = start(true);
    assert_ne!(third, changed);
    assert_ne!(third, first);
}
