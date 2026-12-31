//! A splitscreen player joining or leaving keeps the thread's parts and cauldron table, which
//! every player's game on it reads. Prepared resources only.
use crate::game::{
    Audio, Game, Options, Progress, Screen, Settings, cauldron_interactions,
    execution_role::ExecutionRole, load_resources, native_entity_refs::tests::run_fresh_cases,
};
use horizon_client::items::ItemStack;
use mod_api::{
    Hooks, IsCombineRepairableEvent, ItemPart, LoopContext, ModEntry, Registrar,
    RegistrationContext,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// A part on the planks tag, counting how often a game asks it.
#[derive(Clone)]
struct Part(Arc<AtomicUsize>);

#[mod_api::horizon_part]
impl ItemPart for Part {
    fn is_combine_repairable(&self, _: &dyn LoopContext, _: &mut IsCombineRepairableEvent<'_>) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

struct Mod(Part);

#[mod_api::__subscriptions]
impl Hooks for Mod {
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        // By tag: these are the parts only a world's own table holds.
        r.item_part_tag("minecraft:planks", self.0.clone());
    }
}

/// A game on a server's connection, its mods' parts resolved; a splitscreen player's is
/// made as `start_guest` makes it.
fn connected(name: &str, split_guest: bool) -> Game<'static> {
    let root = std::path::PathBuf::from(std::env::var_os("HORIZON_TEST_RESOURCES").unwrap());
    let settings = Settings::default();
    let loaded = load_resources(
        horizon_assets::resource_source::ResourceRoot::directory(root.clone()),
        Vec::new(),
        None,
        &root,
        &settings,
        std::time::Instant::now(),
        false,
        ExecutionRole::IntegratedServer,
        &Progress::new(),
        &mut |_, _| unreachable!(),
    )
    .unwrap();
    let mut options = Options::parse(std::iter::empty()).unwrap().unwrap();
    options.resources = root.clone();
    options.execution_role = ExecutionRole::Client;
    options.split_guest = split_guest;
    let res = Box::leak(Box::new(loaded.resources));
    let mut game = Game::new(
        res,
        loaded.pack,
        loaded.gui.unwrap(),
        options,
        settings,
        Audio::silent(&horizon_assets::resource_source::ResourceSource::directory(
            root,
        )),
        None,
    )
    .unwrap();
    let (client, server) = horizon_protocol::connection::Pipe::pair();
    // The far end stays open: the connection is live while the game is.
    std::mem::forget(server);
    game.connect_local(client, name).unwrap();
    game.title = None;
    game.screen = Screen::Playing;
    game
}

/// How many times `game` asks the planks' part for one combine.
fn asks(game: &Game<'_>, asked: &AtomicUsize) -> usize {
    let before = asked.load(Ordering::Relaxed);
    let planks = ItemStack::new("minecraft:oak_planks", 1);
    let mut repairable = false;
    crate::game::native_item_menu_parts::is_combine_repairable(
        &game.loop_context,
        &planks,
        &mut repairable,
    );
    asked.load(Ordering::Relaxed) - before
}

/// P1 in its world with the part resolved, in a fresh process.
fn with_first_player(case: &str, test: impl FnOnce(&Game<'static>, &AtomicUsize)) {
    if run_fresh_cases(
        &format!("game::split::players::shared_parts_tests::{case}"),
        "HORIZON_SPLIT_PARTS_CASE",
        &["1"],
    ) {
        return;
    }
    crate::entry::install_client_hooks();
    let asked = Arc::new(AtomicUsize::new(0));
    let mods: mod_api::Mods = vec![ModEntry::new(
        "split-parts",
        Box::new(Mod(Part(asked.clone()))),
    )]
    .into();
    mod_platform::testing::with_mods(mods.clone(), || {
        crate::game::api_values::install_parts(&mods).unwrap();
        let p1 = connected("P1", false);
        p1.resolve_parts().unwrap();
        assert_eq!(asks(&p1, &asked), 1, "P1 alone");
        test(&p1, &asked);
    });
}

#[test]
#[ignore = "daily"]
fn a_joining_player_keeps_p1s_parts() {
    with_first_player("a_joining_player_keeps_p1s_parts", |p1, asked| {
        // Still on its profile page: no world of its own yet.
        let _guest = connected("P2", true);
        assert_eq!(asks(p1, asked), 1, "after a player joins");
    });
}

#[test]
#[ignore = "daily"]
fn a_leaving_player_keeps_p1s_parts_and_cauldrons() {
    with_first_player(
        "a_leaving_player_keeps_p1s_parts_and_cauldrons",
        |p1, asked| {
            let mut guest = connected("P2", true);
            guest.resolve_parts().unwrap();
            let cauldrons = cauldron_interactions::snapshot();
            guest.leave_server(None).unwrap();
            assert_eq!(asks(p1, asked), 1, "after a player leaves");
            assert!(
                Arc::ptr_eq(&cauldrons, &cauldron_interactions::snapshot()),
                "the cauldron table was replaced"
            );
        },
    );
}
