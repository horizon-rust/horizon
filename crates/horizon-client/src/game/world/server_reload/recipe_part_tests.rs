//! `recipes_of_type_part` on a real game: the whole list, in order, and a `/reload` between two parts.
use super::*;
use crate::game::native_entity_refs::tests::with_client_game;
use mod_api::{DataPackFilesEvent, RecipePart, ServerHost};

const CRAFTING: &str = "minecraft:crafting";

fn read_all(host: &dyn Host, max: u32) -> Vec<RecipePart> {
    let mut parts = vec![host.recipes_of_type_part(CRAFTING, 0, max)];
    while let Some(next) = parts.last().and_then(|part| part.next) {
        parts.push(host.recipes_of_type_part(CRAFTING, next, max));
    }
    parts
}

fn whole_ids(host: &dyn Host) -> Vec<String> {
    let whole = host.recipes_of_type(CRAFTING);
    whole.iter().map(|recipe| recipe.id.clone()).collect()
}

fn assert_parts_are_the_whole(host: &dyn Host, max: u32) {
    let parts = read_all(host, max);
    assert!(parts.len() > 2, "vanilla fills several parts of {max}");
    assert!(
        parts
            .iter()
            .all(|part| part.revision == parts[0].revision && part.total == parts[0].total)
    );
    // Every field of every recipe, its ingredients' item sets aside: a set prints in any order.
    let text = |recipe: &mod_api::Recipe| {
        let inputs: Vec<_> = (recipe.ingredients.iter()).map(|i| &i.order).collect();
        format!(
            "{} {} {} {inputs:?} {:?} {}",
            recipe.id, recipe.kind, recipe.group, recipe.results, recipe.json
        )
    };
    let joined: Vec<_> = (parts.iter().flat_map(|part| &part.recipes))
        .map(text)
        .collect();
    let whole: Vec<_> = host.recipes_of_type(CRAFTING).iter().map(text).collect();
    assert_eq!(joined, whole, "parts of {max}");
}

/// Adds one crafting recipe, and only to the first load.
struct OneLoad(std::sync::atomic::AtomicUsize);
#[mod_api::__subscriptions]
impl Hooks for OneLoad {
    fn data_pack_files(&self, _: &mut dyn ServerHost, event: &mut DataPackFilesEvent<'_>) {
        if self.0.fetch_add(1, Ordering::SeqCst) == 0 {
            event.files.push((
                "recipe/part_probe:first_load".into(),
                br#"{"type":"minecraft:crafting_shapeless","ingredients":["minecraft:dirt"],
                    "result":{"id":"minecraft:stick"}}"#
                    .to_vec(),
            ));
        }
    }
}

#[test]
#[ignore = "daily"]
fn recipe_parts_are_the_whole_list_and_a_reload_changes_their_revision() {
    let mods = vec![ModEntry::new("part_probe", Box::new(OneLoad(0.into())))];
    mod_platform::testing::with_mods(mods.into(), || {
        with_game(|game| {
            let root = std::env::temp_dir().join(format!("recipe-parts-{}", std::process::id()));
            game.load_world(request(&root)).unwrap();
            for max in [1, 100, u32::MAX] {
                assert_parts_are_the_whole(game, max);
            }
            let unknown = (game as &dyn Host).recipes_of_type_part("nope:missing", 0, 10);
            assert_eq!(
                (unknown.recipes.len(), unknown.next, unknown.total),
                (0, None, 0)
            );

            let first = (game as &dyn Host).recipes_of_type_part(CRAFTING, 0, 10);
            let before = whole_ids(game);
            assert!(before.iter().any(|id| id == "part_probe:first_load"));
            assert!(game.run_command("reload"));
            let second =
                (game as &dyn Host).recipes_of_type_part(CRAFTING, first.next.unwrap(), 10);
            assert_ne!(
                second.revision, first.revision,
                "the reader must begin again"
            );
            assert_eq!(second.total, first.total - 1);
            assert_parts_are_the_whole(game, 100);
            assert!(
                !whole_ids(game)
                    .iter()
                    .any(|id| id == "part_probe:first_load")
            );
            let _ = std::fs::remove_dir_all(root);
        });
    });
}

#[test]
#[ignore = "daily"]
fn recipe_parts_are_empty_outside_a_world() {
    with_client_game(|game| {
        game.player = None;
        let part = (game as &dyn Host).recipes_of_type_part(CRAFTING, 0, 10);
        assert_eq!(
            (part.recipes.len(), part.next, part.total, part.revision),
            (0, None, 0, 0)
        );
    });
}
