//! The benchmark run in the player's own window: it drives the game, and hands everything else
//! to `horizon_client_gameplay::graphics_tuning`.
use horizon_bench::suggest::{CANDIDATES, Plan};
use horizon_client::benchmark::{
    InGame, InGameEvent, PLAN_FILE, RESULTS_DIR, SUGGEST_SCENARIO, WORLD,
};
use horizon_client::graphics::PresentMode;
use horizon_client::options_ui::Page;
use horizon_client::settings::Settings;
pub(crate) use horizon_client_gameplay::graphics_tuning::exit_if_supervisor_is_gone;
use horizon_client_gameplay::graphics_tuning::{
    STATE_DIR, Scratch, TUNING, Tuning, changes, lock, publish, value_of, world, write_json,
};
pub(super) use horizon_client_gameplay::graphics_tuning::{
    running, shown_suggestion, start_apis, stop, title_redraw, toggle, view, worker,
};
use std::fs::File;
use std::io;
use std::path::Path;
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, TryRecvError};

/// A run in the player's own game, until its world is closed again.
struct Session {
    events: Receiver<InGameEvent>,
    /// What the run restores.
    settings: Settings,
    hide_gui: bool,
    world: world::Cache,
    taken: world::Taken,
    generated: bool,
    /// Extra settings are tried, not only the player's own measured.
    tests: bool,
    outcome: Option<Result<(), String>>,
    scratch: Scratch,
    _lock: File,
}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);

/// Called once a normal title-screen renderer has selected an adapter.
pub(super) fn ready_at_title(resources: &Path) {
    horizon_client_gameplay::graphics_tuning::ready_at_title(
        super::Game::game_dir(),
        super::Game::options_path(),
        resources,
        cfg!(feature = "horizon-extras"),
    );
}

/// Held while a run measures: nothing that hides a gain or pauses it.
const HELD: [(&str, &str); 3] = [
    ("enableVsync", "false"),
    ("maxFps", "260"),
    ("pauseOnLostFocus", "false"),
];

fn set_setting(game: &mut super::Game, key: &str, value: &str) {
    let set = if horizon_client::options_file::keys().contains(&key) {
        game.apply_client_option(key, value)
    } else {
        game.set_graphics_option(key, value).map(drop)
    };
    if let Err(error) = set {
        log::warn!("Horizon graphics benchmark: couldn't set {key}: {error}");
    }
}

/// The widest a picture is taken.
const PICTURE_WIDTH: u32 = 7680;

/// The screenshot quality for pictures to zoom deep into, at a `window` this wide.
pub(super) fn picture_quality(window: u32) -> u32 {
    [4, 2]
        .into_iter()
        .find(|quality| window.saturating_mul(*quality) <= PICTURE_WIDTH)
        .unwrap_or(1)
}

/// Only the title may start a benchmark: it opens a world of its own. With `tests`, extra
/// settings are tried too.
pub(super) fn start(game: &mut super::Game, tests: bool) {
    let Some(state) = TUNING.get() else {
        return;
    };
    let mut tuning = state.lock().unwrap();
    if tuning.busy() || game.title.is_none() {
        return;
    }
    match begin(game, &tuning, tests) {
        Ok(session) => {
            *SESSION.lock().unwrap() = Some(session);
            tuning.in_game = Some(tests);
            tuning.error = None;
            tuning.previous_hardware = false;
        }
        Err(error) => {
            log::warn!("Horizon graphics benchmark: couldn't start: {error}");
            tuning.error = Some("The benchmark didn't finish. Try again.");
        }
    }
    tuning.refresh();
}

fn begin(game: &mut super::Game, tuning: &Tuning, tests: bool) -> io::Result<Session> {
    let state = tuning.dir.join(STATE_DIR);
    let lock = lock(&state)?;
    let scratch = Scratch::new(&state)?;
    write_json(
        &scratch.0.join(PLAN_FILE),
        &Plan {
            changes: if tests {
                changes(&game.settings)
            } else {
                Vec::new()
            },
        },
    )?;
    // What the player chose is on disk before anything is held in memory.
    game.settings.save(&super::Game::options_path());
    let world = world::Cache::new(&state, &tuning.identity.game_build);
    let radius = game.settings.render_distance.max(2) as u32;
    let taken = world.take(&tuning.dir, radius)?;
    let saved = tuning.dir.join("saves").join(WORLD);
    if saved.is_dir() {
        // It was made with these mods' worlds in mind: don't ask.
        horizon_client::save::level_mods::confirm(&saved);
    }
    let settings = game.settings.clone();
    let hide_gui = std::mem::replace(&mut game.ui.hide_gui, false);
    game.settings.hold_saves = true;
    for (key, value) in HELD {
        set_setting(game, key, value);
    }
    game.settings.horizon.present_mode = PresentMode::Auto;
    game.settings.horizon.dynamic_resolution = false;
    let window = game.window.as_ref().map_or(0, |w| w.inner_size().width);
    // Half a preview's width: a run keeps a picture of every change on disk.
    game.settings.horizon.screenshot_quality = (picture_quality(window) / 2).max(1);
    game.apply_settings();
    // Locks the person's input out and shows the panel.
    game.options.benchmark = Some(SUGGEST_SCENARIO.into());
    game.set_screen(super::Screen::Playing);
    let control = game
        .control
        .get_or_insert_with(horizon_client::control::Server::local);
    let events = horizon_client::benchmark::start_in_game(
        control.sender(),
        InGame {
            dir: scratch.0.clone(),
            game_dir: tuning.dir.clone(),
            generate: taken.generate,
        },
    );
    Ok(Session {
        events,
        settings,
        hide_gui,
        world,
        taken,
        generated: false,
        tests,
        outcome: None,
        scratch,
        _lock: lock,
    })
}

/// Called every frame: once the run is over, closes its world and then puts everything back.
pub(super) fn tick(game: &mut super::Game) {
    if let Err(error) = game.refill_benchmark_compare() {
        log::warn!("Horizon graphics benchmark: couldn't show the pictures: {error}");
        game.ui.options.compare = None;
    }
    let mut slot = SESSION.lock().unwrap();
    let Some(session) = slot.as_mut() else {
        return;
    };
    loop {
        match session.events.try_recv() {
            Ok(InGameEvent::Generated) => session.generated = true,
            Ok(InGameEvent::Done(done)) => session.outcome = Some(done),
            Err(TryRecvError::Disconnected) if session.outcome.is_none() => {
                session.outcome = Some(Err("the benchmark thread ended".into()));
            }
            Err(_) => break,
        }
    }
    if session.outcome.is_none() || game.pending_save.is_some() || game.rest_loader.is_some() {
        return;
    }
    if game.title.is_none() {
        if let Err(error) = game.begin_closing_save(false) {
            log::warn!("Horizon graphics benchmark: couldn't close its world: {error}");
        }
        return;
    }
    let Some(session) = slot.take() else {
        return;
    };
    drop(slot);
    finish(game, session);
}

/// How far the world a run ends with reaches; 0 throws it away.
fn kept_radius(taken: world::Taken, generated: bool, stopped: bool) -> u32 {
    match taken.generate {
        // Half enlarged: it still reaches as far as it did, 0 when it was new.
        Some(_) if stopped && !generated => taken.held,
        Some(radius) => radius,
        None => taken.held,
    }
}

fn finish(game: &mut super::Game, session: Session) {
    horizon_client::benchmark::clear_step();
    game.options.benchmark = None;
    game.ui.hide_gui = session.hide_gui;
    // Each through its own setter, for what it rebuilds, where a stopped run left it changed.
    for key in CANDIDATES
        .iter()
        .map(|c| c.key)
        .chain(HELD.iter().map(|(key, _)| *key))
    {
        let was = value_of(&session.settings, key);
        if let Some(was) = was
            && value_of(&game.settings, key).as_ref() != Some(&was)
        {
            set_setting(game, key, &was);
        }
    }
    game.settings = session.settings;
    game.apply_settings();

    let Some(state) = TUNING.get() else {
        return;
    };
    let mut tuning = state.lock().unwrap();
    let stopped = session.outcome.as_ref().is_some_and(Result::is_err);
    let radius = kept_radius(session.taken, session.generated, stopped);
    let saved = tuning.dir.join("saves").join(WORLD);
    if saved.is_dir()
        && let Err(error) = session.world.keep(&saved, radius)
    {
        log::warn!("Horizon graphics benchmark: couldn't keep its world: {error}");
    }
    let kept = tuning.dir.join(STATE_DIR).join(RESULTS_DIR);
    let results = match session.outcome {
        Some(Ok(())) => {
            // Trying settings keeps what the API test found.
            let previous = tuning.results.as_ref().filter(|_| session.tests);
            publish(
                &session.scratch.0,
                &kept,
                &tuning.identity,
                session.tests,
                previous,
            )
            .map_err(|error| error.to_string())
        }
        Some(Err(error)) => Err(error),
        None => Err("no outcome".into()),
    };
    tuning.in_game = None;
    match results {
        Ok(results) => {
            tuning.results = Some(results);
            tuning.current.clear();
        }
        Err(error) if error.ends_with("stopped") => tuning.error = Some("Stopped."),
        Err(error) => {
            log::warn!("Horizon graphics benchmark failed: {error}");
            tuning.error = Some("The benchmark didn't finish. Try again.");
        }
    }
    tuning.refresh();
    drop(tuning);
    game.open_options_at(true, Page::Graphics);
    game.ui.options.show_benchmark();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_stopped_while_enlarging_the_world_keeps_what_it_had() {
        let taken = world::Taken {
            held: 12,
            generate: Some(32),
        };
        assert_eq!(kept_radius(taken, false, true), 12);
        assert_eq!(kept_radius(taken, true, true), 32);
    }
}
