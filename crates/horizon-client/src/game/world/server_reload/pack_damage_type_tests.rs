//! A world pack's own damage types in its functions: `ServerFunctionLibrary` compiles the functions after
//! `RegistryDataLoader` has loaded the packs' damage types, so `damage @s 1 <pack type>` is a valid line.
use super::*;

#[test]
#[ignore = "daily"]
fn a_function_may_name_a_damage_type_from_the_world_packs() {
    let _publication = horizon_client::datapack_net::isolate_server_publication();
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path();
    let pack = root.join("datapacks/heat");
    write(
        &pack.join("pack.mcmeta"),
        r#"{"pack":{"description":"fixture","min_format":94,"max_format":94}}"#,
    );
    write(
        &pack.join("data/fixture/damage_type/heat.json"),
        r#"{"exhaustion":0.1,"message_id":"inFire","scaling":"never"}"#,
    );
    write(
        &pack.join("data/fixture/function/burn.mcfunction"),
        "damage @s 1 fixture:heat",
    );
    write(
        &root.join("datapacks.json"),
        r#"{"enabled":["vanilla","file/heat"],"disabled":[]}"#,
    );
    with_game(|game| {
        game.load_world(request(root)).unwrap();
        assert!(
            game.fns.store.functions.contains_key("fixture:burn"),
            "{:?}",
            game.fns.store.errors
        );
    });
}
