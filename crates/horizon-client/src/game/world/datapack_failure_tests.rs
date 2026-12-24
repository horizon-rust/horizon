use super::native_entity_refs::tests::{run_fresh_cases, with_client_game};
use std::sync::mpsc::channel;

const NAME: &str =
    "game::datapack_failure_tests::a_world_with_a_broken_pack_opens_in_safe_mode_and_recovers";
const AT: [i32; 3] = [2, 100, 2];

/// Runs `read` on the server thread.
fn on_server<T: Send + 'static>(
    game: &super::Game<'_>,
    read: impl FnOnce(&mut super::Game<'_>) -> T + Send + 'static,
) -> T {
    let (tx, rx) = channel();
    let server = game.integrated.as_ref().expect("an integrated server");
    assert!(server.post(move |game| tx.send(read(game)).unwrap()));
    rx.recv_timeout(std::time::Duration::from_secs(120))
        .unwrap()
}

fn close(game: &mut super::Game<'_>) {
    game.remote = None;
    game.integrated.take().unwrap().stop().unwrap();
}

/// What the loaded world holds where the block was put, and whether the pack is on.
fn state(game: &super::Game<'_>) -> (String, bool) {
    on_server(game, |game| {
        let id = game.world.block(AT[0], AT[1], AT[2]);
        let block = game.pack.assets.registry.state(id).unwrap().name.clone();
        let on = game.fns.enabled().iter().any(|id| id == "file/faulty");
        (block.to_string(), on)
    })
}

/// `WorldOpenFlows.openWorldLoadLevelStem`: a pack that fails the load leads to the datapack
/// failure screen, whose safe mode loses nothing; the repaired pack loads again.
#[test]
#[ignore = "daily"]
fn a_world_with_a_broken_pack_opens_in_safe_mode_and_recovers() {
    if run_fresh_cases(NAME, "HORIZON_DATAPACK_FAILURE_CHILD", &["open"]) {
        return;
    }
    with_client_game(|game| {
        game.settings.render_distance = 2;
        game.settings.simulation_distance = 2;
        let options = horizon_client::title::WorldOptions {
            world_type: horizon_client::save::WorldPreset::Flat,
            ..Default::default()
        };
        game.open_integrated("broken", Some("Broken"), Some(1), true, Some(&options))
            .unwrap();
        on_server(game, |game| {
            let state = game
                .pack
                .assets
                .registry
                .default_state("minecraft:diamond_block");
            game.world.set(AT[0], AT[1], AT[2], state.unwrap()).unwrap();
        });
        close(game);

        let pack = std::path::Path::new("saves/broken/datapacks/faulty");
        let predicates = pack.join("data/fixture/predicate");
        std::fs::create_dir_all(&predicates).unwrap();
        std::fs::write(
            pack.join("pack.mcmeta"),
            r#"{"pack":{"description":"fixture"}}"#,
        )
        .unwrap();
        std::fs::write(predicates.join("broken.json"), r#"{"type":"inverted"}"#).unwrap();

        game.title = Some(game.new_title("saves".into()));
        game.open_existing_world("broken").unwrap();
        assert!(game.integrated.is_none());
        let title = game.title.as_mut().unwrap();
        assert!(
            matches!(
                &title.mode,
                horizon_client::title::Mode::DatapackFailure { folder, safe_failed: false }
                    if folder == "broken"
            ),
            "the failure screen"
        );
        let answer = title.answer_datapack_failure("broken".into(), true);
        assert!(matches!(answer, horizon_client::title::Action::Play { .. }));
        game.open_existing_world("broken").unwrap();
        assert_eq!(state(game), ("minecraft:diamond_block".into(), false));
        close(game);

        std::fs::write(
            predicates.join("broken.json"),
            r#"{"type":"inverted","term":{"type":"killed_by_player"}}"#,
        )
        .unwrap();
        game.title = Some(game.new_title("saves".into()));
        game.open_existing_world("broken").unwrap();
        assert_eq!(state(game), ("minecraft:diamond_block".into(), true));
        close(game);
    });
}
