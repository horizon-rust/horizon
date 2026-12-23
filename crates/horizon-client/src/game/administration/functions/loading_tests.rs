use super::*;
use serde_json::json;

#[test]
#[ignore = "daily"]
fn failed_pack_selection_keeps_the_live_library_and_saved_selection() {
    crate::game::native_entity_refs::tests::with_game(|game| {
        let dir = datapack::temp_folder().unwrap();
        let write_pack = |name: &str, predicate: serde_json::Value| {
            let pack = dir.join("datapacks").join(name);
            std::fs::create_dir_all(pack.join("data/prg/predicate")).unwrap();
            let metadata = json!({
                "pack": {
                    "description": "registry admission test",
                    "min_format": [121, 0],
                    "max_format": [121, 0]
                }
            });
            std::fs::write(pack.join("pack.mcmeta"), metadata.to_string()).unwrap();
            std::fs::write(
                pack.join(format!("data/prg/predicate/{name}.json")),
                predicate.to_string(),
            )
            .unwrap();
        };
        write_pack("base", json!({"type":"all_of", "terms":[]}));
        write_pack("extra", json!({"type":"inverted", "term":"prg:missing"}));
        let settings =
            json!({"enabled":["vanilla", "file/base"], "disabled":["file/extra"]}).to_string();
        let settings_path = dir.join("datapacks.json");
        std::fs::write(&settings_path, &settings).unwrap();
        game.world_root = dir.clone();
        game.reload_datapacks(false, &game.level.enabled_features.clone())
            .unwrap();
        game.build_registries();
        game.set_allow_commands(true);
        game.fns.schedule.schedule("prg:later", 100);
        let expected = vec![("prg:later", 100, 1)];
        // The first successful discovery records disabled built-in experiments.
        // A refused activation must retain that exact saved selection.
        let settings = std::fs::read_to_string(&settings_path).unwrap();

        assert!(!game.run_command("datapack enable \"file/extra\""));
        assert_eq!(game.fns.enabled, ["file/base"]);
        assert_eq!(std::fs::read_to_string(&settings_path).unwrap(), settings);
        assert!(game.fns.store.predicates.contains_key("prg:base"));
        assert!(!game.fns.store.predicates.contains_key("prg:extra"));
        assert_eq!(game.fns.schedule.iter().collect::<Vec<_>>(), expected);

        // The references bind now, but a later recipe failure must roll back
        // the very same state as the registry graph failure.
        write_pack("extra", json!({"type":"all_of", "terms":["prg:base"]}));
        let recipe = dir.join("datapacks/extra/data/prg/recipe/bad.json");
        std::fs::create_dir_all(recipe.parent().unwrap()).unwrap();
        std::fs::write(
            &recipe,
            r#"{"type":"stonecutting","ingredient":"stone","result":"prg:missing"}"#,
        )
        .unwrap();
        assert!(!game.run_command("datapack enable \"file/extra\""));
        assert_eq!(game.fns.enabled, ["file/base"]);
        assert_eq!(std::fs::read_to_string(&settings_path).unwrap(), settings);
        assert!(game.fns.store.predicates.contains_key("prg:base"));
        assert!(!game.fns.store.predicates.contains_key("prg:extra"));
        assert_eq!(game.fns.schedule.iter().collect::<Vec<_>>(), expected);

        // Repair the available pack. Enabling now commits both its library and selected id.
        std::fs::remove_file(recipe).unwrap();
        assert!(game.run_command("datapack enable \"file/extra\""));
        assert_eq!(game.fns.enabled, ["file/base", "file/extra"]);
        assert!(game.fns.store.predicates.contains_key("prg:extra"));
        let committed = std::fs::read_to_string(&settings_path).unwrap();
        assert_ne!(committed, settings);

        // Disabling the provider would break the newly admitted dependent pack, so retain both.
        assert!(!game.run_command("datapack disable \"file/base\""));
        assert_eq!(game.fns.enabled, ["file/base", "file/extra"]);
        assert_eq!(std::fs::read_to_string(&settings_path).unwrap(), committed);
        assert!(game.fns.store.predicates.contains_key("prg:base"));
        assert_eq!(game.fns.schedule.iter().collect::<Vec<_>>(), expected);
        std::fs::remove_dir_all(dir).unwrap();
    });
}

/// `DataPackCommand.listAvailablePacks` runs `PackRepository.reload` first: a
/// pack copied into the world while it runs becomes available (and
/// `/datapack enable` finds it), and a removed one leaves the list.
#[test]
#[ignore = "daily"]
fn datapack_list_rescans_the_world_folder() {
    crate::game::native_entity_refs::tests::with_game(|game| {
        let dir = datapack::temp_folder().unwrap();
        let write_pack = |name: &str| {
            let pack = dir.join("datapacks").join(name);
            std::fs::create_dir_all(pack.join("data/prl/predicate")).unwrap();
            let metadata = json!({
                "pack": {
                    "description": "list rescan test",
                    "min_format": [121, 0],
                    "max_format": [121, 0]
                }
            });
            std::fs::write(pack.join("pack.mcmeta"), metadata.to_string()).unwrap();
            std::fs::write(
                pack.join(format!("data/prl/predicate/{name}.json")),
                json!({"type":"all_of", "terms":[]}).to_string(),
            )
            .unwrap();
        };
        write_pack("base");
        write_pack("gone");
        std::fs::write(
            dir.join("datapacks.json"),
            json!({"enabled":["vanilla", "file/base", "file/gone"], "disabled":[]}).to_string(),
        )
        .unwrap();
        game.world_root = dir.clone();
        game.reload_datapacks(false, &game.level.enabled_features.clone())
            .unwrap();
        game.build_registries();
        game.set_allow_commands(true);

        write_pack("new");
        std::fs::remove_dir_all(dir.join("datapacks/gone")).unwrap();
        // Before a list the repository is the one loaded, as vanilla's is.
        assert!(!game.run_command("datapack enable \"file/new\""));

        assert!(game.run_command("datapack list"));
        assert_eq!(game.fns.enabled, ["file/base"]);
        assert!(game.fns.packs.iter().any(|pack| pack.id == "file/new"));
        assert!(!game.fns.packs.iter().any(|pack| pack.id == "file/gone"));
        // So do the `enable` and `disable` suggestions.
        let reg = &game.ui.registries;
        assert!(reg.datapacks_disabled.iter().any(|id| id == "file/new"));
        assert!(!reg.datapacks_enabled.iter().any(|id| id == "file/gone"));
        assert!(game.run_command("datapack enable \"file/new\""));
        assert_eq!(game.fns.enabled, ["file/base", "file/new"]);
        assert!(game.fns.store.predicates.contains_key("prl:new"));
        let _ = std::fs::remove_dir_all(&dir);
    });
}

/// A content mod's invalid recipe is skipped and its others load. The same file in a world's pack
/// refuses the load, also when it only replaces a valid one of the mod.
#[test]
fn an_invalid_recipe_is_skipped_in_a_mod_and_refused_in_a_world_pack() {
    use horizon_assets::resource_source::{Resource, ResourceSource};
    use horizon_client::{
        crafting::Recipes,
        items::{ItemInfo, Items},
    };
    use horizon_world::native_load_context::{DataLoadOrigin, LoadContext, LoadInputs};

    let shaped = |keys: serde_json::Value| {
        json!({"type": "minecraft:crafting_shaped", "pattern": ["A"], "key": keys,
            "result": {"id": "minecraft:stick"}})
        .to_string()
    };
    let good = shaped(json!({"A": "minecraft:stone"}));
    let unused_key = shaped(json!({"A": "minecraft:stone", "T": "minecraft:stone"}));
    let bad_station = json!({"type": "minecraft:stonecutting", "ingredient": "minecraft:stone",
        "result": {"id": "voltz:missing"}})
    .to_string();
    let mut items = Items::empty();
    items.items = Arc::new(
        ["minecraft:stone", "minecraft:stick"]
            .map(|id| {
                let id: Arc<str> = id.into();
                let info = ItemInfo {
                    id: id.clone(),
                    max_stack: 64,
                    ..Default::default()
                };
                (id, info)
            })
            .into_iter()
            .collect(),
    );
    // The errors of a load over the mod's and the world pack's recipes, and the files its tables read.
    let load = |in_mod: &[(&str, &str)], in_world: &[(&str, &str)]| {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path();
        std::fs::create_dir_all(root.join("data/minecraft/recipe")).unwrap();
        let pack = root.join("datapacks/pack");
        std::fs::create_dir_all(pack.join("data/voltz/recipe")).unwrap();
        let meta = r#"{"pack":{"description":"fixture"}}"#;
        std::fs::write(pack.join("pack.mcmeta"), meta).unwrap();
        for (name, text) in in_world {
            std::fs::write(pack.join(format!("data/voltz/recipe/{name}.json")), text).unwrap();
        }
        let selection = r#"{"enabled":["file/pack"],"disabled":[]}"#;
        std::fs::write(root.join("datapacks.json"), selection).unwrap();
        let content = ResourceSource::indexed(
            in_mod
                .iter()
                .map(|(name, text)| {
                    let file = Resource::bytes(text.as_bytes().to_vec()).owned_by("voltz".into());
                    (format!("data/voltz/recipe/{name}.json"), file)
                })
                .collect(),
        );
        let stack = pack_stack(root, root, &Default::default(), &content, true, &[], &[]);
        let conditions = horizon_world::conditions::LoadConditions::new([]);
        let errors = stack.check_recipes(root, &conditions, &[], &items);
        let files = content_overlay(&stack);
        let overlay = horizon_world::loot::PackOverlay::new(&files);
        let inputs = Arc::new(LoadInputs::new(Default::default(), Default::default()));
        let context = LoadContext::new(DataLoadOrigin::ServerDataLoad, inputs, [] as [&str; 0]);
        let recipes = Recipes::load(root, &items, &overlay, &context);
        let keys: Vec<String> = files.into_iter().map(|(key, _)| key).collect();
        (errors, keys, recipes)
    };

    let (errors, files, recipes) = load(
        &[
            ("bad", &unused_key),
            ("bad_station", &bad_station),
            ("broken", "{broken"),
            ("good", &good),
        ],
        &[],
    );
    assert_eq!(errors, [""; 0]);
    assert_eq!(files, ["recipe/voltz:good"]);
    assert!(recipes.unwrap().recipe("voltz:good").is_some());

    let (errors, _, recipes) = load(&[("good", &good)], &[("bad", &unused_key), ("broken", "{")]);
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert!(errors.iter().any(|e| e.contains("unused key symbol 'T'")));
    assert!(errors.iter().any(|e| e.contains("broken.json")));
    assert!(recipes.is_err());

    for in_mod in [&good, &unused_key] {
        let (errors, _, recipes) = load(&[("gear", in_mod)], &[("gear", &unused_key)]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("data/voltz/recipe/gear.json"));
        assert!(recipes.is_err());
    }
}
