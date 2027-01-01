//! Local-only graphics benchmark workloads driven through the game's control queue.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use horizon_bench::Frames;
use horizon_bench::suggest::{NOISE, Plan, Results, Sample, Suggestion, difference};

use crate::graphics_ui::change_name;
use crate::lang;

use super::{
    Control, SCENES, SEED, WORLD, fly, hold_scene, mark_world, near, poll, view_chunks,
    wait_loaded, wait_loaded_with, yaw,
};
use crate::control::Request;

/// `suggest`: measure the plan's changes in the benchmark world.
pub const SCENARIO: &str = "suggest";
/// In the worker's game folder: the changes to measure ([`Plan`]).
pub const PLAN_FILE: &str = "plan.json";
/// The folder of the worker's game folder holding [`Results`] and their screenshots.
pub const RESULTS_DIR: &str = "results";
pub const RESULTS_FILE: &str = "results.json";
/// In the benchmark world's folder once the scene's mobs and blocks are in it.
const FIXTURES_MARK: &str = "horizon-benchmark.fixtures";
const BASELINE_SHOT: &str = "baseline.png";
/// The same in the rain, for the change that only rain shows.
const RAIN_SHOT: &str = "rain.png";
/// The same at the window's own size, for the change a finer picture would smooth away.
const WINDOW_SHOT: &str = "window.png";
/// The scene's commands placed in one go.
const FIXTURE_BATCH: usize = 25;
/// Each measured flight.
const FLIGHT_SECONDS: f64 = 4.0;
/// How a worker exits when the player stops it from its window.
pub const STOPPED_EXIT: i32 = 3;

static STEP: Mutex<Option<String>> = Mutex::new(None);

/// What a worker is doing, for the panel over its window.
pub fn step() -> Option<String> {
    STEP.lock().unwrap().clone()
}

fn set_step(step: String) {
    *STEP.lock().unwrap() = Some(step);
}

pub fn clear_step() {
    *STEP.lock().unwrap() = None;
}

/// The player stopped the run in their own window.
static CANCEL: AtomicBool = AtomicBool::new(false);

pub fn cancel() {
    CANCEL.store(true, Ordering::Relaxed);
    set_step(lang::get("Stopping"));
}

pub(super) fn cancelled() -> bool {
    CANCEL.load(Ordering::Relaxed)
}

/// After a change, for meshes and textures it rebuilds to start.
const APPLY: Duration = Duration::from_secs(1);
/// Distant terrain is drawn once its tiles and quads have held still this long.
const LOD_QUIET: Duration = Duration::from_secs(2);
/// And given up on when they hold still this long while still short of its target.
const LOD_STALLED: Duration = Duration::from_secs(15);

/// [`wait_loaded`], then the distant terrain too: a flight over tiles still being sampled
/// would measure their generation, and a picture would miss them.
fn wait_scene(control: &Control, near: impl Fn(&serde_json::Value) -> bool) -> Result<(), String> {
    wait_loaded(control, near)?;
    let began = Instant::now();
    let (mut last, mut changed) = (None, Instant::now());
    while began.elapsed() < super::LOAD_LIMIT {
        if cancelled() {
            return Err("stopped".to_owned());
        }
        let status = control.status();
        let lod = &status["lod"];
        if lod["effective_distance"].as_u64().unwrap_or(0) == 0 {
            return Ok(());
        }
        let count = |key: &str| lod[key].as_u64().unwrap_or(0);
        let now = [
            "target_tiles",
            "sampled_target_tiles",
            "refined_target_columns",
            "resident_quads",
        ]
        .map(count);
        if last != Some(now) {
            (last, changed) = (Some(now), Instant::now());
        }
        let done = now[0] > 0 && now[1] >= now[0];
        if changed.elapsed() >= if done { LOD_QUIET } else { LOD_STALLED } {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(50));
    }
    Err("distant terrain did not finish".to_owned())
}

/// A run in the player's own game.
pub struct InGame {
    /// Holds [`PLAN_FILE`] and receives [`RESULTS_DIR`].
    pub dir: PathBuf,
    pub game_dir: PathBuf,
    /// The render distance the benchmark world has yet to be generated out to.
    pub generate: Option<u32>,
}

pub enum Event {
    /// The world now reaches the asked radius.
    Generated,
    Done(Result<(), String>),
}

/// Drives the game from its title screen; the caller closes the world when it is done.
pub fn start_in_game(requests: Sender<Request>, run: InGame) -> Receiver<Event> {
    CANCEL.store(false, Ordering::Relaxed);
    let (events, received) = mpsc::channel();
    thread::Builder::new()
        .name("horizon-benchmark".into())
        .spawn(move || {
            let control = Control(requests);
            let done = measure(&control, &run.dir, &run.game_dir, run.generate, &mut || {
                let _ = events.send(Event::Generated);
            });
            let _ = events.send(Event::Done(done.map(drop)));
        })
        .expect("spawn the benchmark thread");
    received
}

/// Loads the open world out to `radius` around where the runs fly, so closing it saves it.
fn generate(control: &Control, radius: u32) -> Result<(), String> {
    // The game loads out to its own render distance: a world "of radius N" is only built when that is N.
    let active = control.status()["render_distance"].as_u64();
    if active != Some(u64::from(radius)) {
        return Err(format!(
            "the world was requested at radius {radius}, but the game's render distance is {}",
            active.map_or_else(|| "unknown".to_owned(), |d| d.to_string())
        ));
    }
    let need = view_chunks(u64::from(radius)).max(1) as f64;
    let (_, start, end, pitch) = SCENES[1];
    for (index, spot) in [start, end].into_iter().enumerate() {
        hold_scene(control, spot, spot, pitch)?;
        wait_loaded_with(control, near(spot), &mut |status| {
            let have = status["chunks"].as_u64().unwrap_or(0) as f64;
            let done = (index as f64 + (have / need).min(1.0)) * 50.0;
            set_step(lang::tr(
                "Preparing the test world (one time): %s%%",
                &[&format!("{done:.0}")],
            ));
        })?;
    }
    Ok(())
}

/// The benchmark's one scene, mixing what the candidates change: a long view over forest and
/// hills while new chunks load, mobs, block entities, rain and smoke.
fn set_scene(control: &Control, game_dir: &Path) -> Result<(), String> {
    for line in [
        "command gamerule advance_time false",
        "command gamerule advance_weather false",
        "command weather rain",
        "time 6000",
    ] {
        control.call(line)?;
    }
    place_fixtures(control, &game_dir.join("saves").join(WORLD))
}

/// The scene's mobs and block entities, unless the world was saved with them. Counting them
/// would not tell: the terrain brings hundreds of its own.
fn place_fixtures(control: &Control, world: &Path) -> Result<(), String> {
    let mark = world.join(FIXTURES_MARK);
    if mark.exists() {
        return Ok(());
    }
    let (_, _, end, pitch) = SCENES[1];
    // Summons and blocks only land in loaded chunks: stand over them while placing.
    let over = [-1100.0, 120.0, -440.0];
    hold_scene(control, over, end, pitch)?;
    wait_loaded(control, near(over))?;
    let mut lines = Vec::new();
    for row in 0..10_u16 {
        for col in 0..20_u16 {
            let kind = ["pig", "cow", "sheep", "zombie", "armor_stand"][usize::from(row + col) % 5];
            let (x, z) = (
                -1119.0 + f64::from(col) * 2.0,
                -485.0 + f64::from(row) * 5.0,
            );
            lines.push(format!("summon minecraft:{kind} {x} 100 {z} {{NoAI:1b,NoGravity:1b,PersistenceRequired:1b}}"));
        }
    }
    for i in 0..300_usize {
        let (x, z) = (-1130 + (i % 30) as i32 * 2, -434 + (i / 30) as i32 * 3);
        // 120 chests, and 60 each of the other block entities.
        let block = ["chest", "oak_sign", "chest", "bell", "red_banner"][(i + i / 30) % 5];
        lines.push(format!("setblock {x} 100 {z} minecraft:{block}"));
    }
    // A few dozen a call: one call each waits on the server every time, and all of them
    // at once holds the window still for as long as that takes.
    let began = Instant::now();
    for (index, batch) in lines.chunks(FIXTURE_BATCH).enumerate() {
        set_step(lang::tr(
            "Building the test scene: %s%%",
            &[&(index * FIXTURE_BATCH * 100 / lines.len()).to_string()],
        ));
        control.call(&format!("benchmark-fixture commands {}", batch.join(";")))?;
    }
    log::info!(
        "Horizon graphics benchmark: built the test scene in {:.1} s",
        began.elapsed().as_secs_f64()
    );
    fs::write(mark, "placed\n").map_err(|e| e.to_string())
}

/// One flight through the scene, with smoke burst at its start.
fn sample(control: &Control, steady: &mut Vec<(Instant, Instant)>) -> Result<Sample, String> {
    let (name, start, end, pitch) = SCENES[1];
    hold_scene(control, start, end, pitch)?;
    wait_scene(control, near(start))?;
    control.call("benchmark-fixture particle campfire_signal_smoke -1100.5 108 -450 3 1 4 96")?;
    let frames: Frames = fly(control, name, start, end, FLIGHT_SECONDS, pitch, steady)?;
    Ok(Sample::of(&frames))
}

/// What a picture waits for before it is taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
    /// Nothing changed: what is on screen will do, unless it is still loading.
    AsShown,
    /// A setting changed what is drawn.
    Redraw,
    /// A setting changed how far the world loads.
    FullView,
}

/// After a preview's change, for the meshes it rebuilds to be queued.
const PREVIEW_APPLY: Duration = Duration::from_millis(200);
/// The preview's picture is taken once nothing has been drawn anew for this long.
const PREVIEW_QUIET: Duration = Duration::from_millis(250);
/// The same with distant terrain, whose tiles arrive further apart.
const PREVIEW_LOD_QUIET: Duration = Duration::from_millis(700);
/// And it stops waiting for distant terrain that has held still, short of its target, this long.
const PREVIEW_LOD_STALLED: Duration = Duration::from_secs(3);

/// Whether nothing waits to be loaded or meshed.
fn idle(status: &serde_json::Value) -> bool {
    status["pending_chunks"] == 0
        && status["reloading"] != true
        && status["streaming"].as_object().is_none_or(|stages| {
            // Protos outside the view distance wait for neighbours that are never generated.
            stages
                .iter()
                .all(|(k, v)| k == "protos" || v.as_u64().unwrap_or(0) == 0)
        })
}

/// The distant terrain's progress, and whether it has reached its target; `None` with none.
fn distant(status: &serde_json::Value) -> Option<([u64; 4], bool)> {
    let lod = &status["lod"];
    if lod["effective_distance"].as_u64().unwrap_or(0) == 0 {
        return None;
    }
    let now = [
        "target_tiles",
        "sampled_target_tiles",
        "refined_target_columns",
        "resident_quads",
    ]
    .map(|key| lod[key].as_u64().unwrap_or(0));
    Some((now, now[0] > 0 && now[1] >= now[0]))
}

fn wait_preview(control: &Control, wait: Wait, stop: &dyn Fn() -> bool) -> Result<(), String> {
    if wait == Wait::AsShown {
        let status = control.status();
        if idle(&status) && distant(&status).is_none_or(|(_, done)| done) {
            return Ok(());
        }
    } else {
        thread::sleep(PREVIEW_APPLY);
    }
    if wait == Wait::FullView {
        wait_loaded(control, |_| true)?;
    }
    let began = Instant::now();
    let (mut last, mut changed) = (None, Instant::now());
    while began.elapsed() < super::LOAD_LIMIT {
        if stop() {
            return Err("stopped".to_owned());
        }
        let status = control.status();
        let lod = distant(&status);
        // Not the mesh count: a running world redraws a few sections for as long as it runs.
        if !idle(&status) || last != Some(lod) {
            (last, changed) = (Some(lod), Instant::now());
        }
        let quiet = match lod {
            None => PREVIEW_QUIET,
            Some((_, true)) => PREVIEW_LOD_QUIET,
            Some((_, false)) => PREVIEW_LOD_STALLED,
        };
        if changed.elapsed() >= quiet {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(30));
    }
    Err("the world did not finish drawing".to_owned())
}

/// The open world as it stands, once what a setting just changed has drawn: the before and
/// after view's picture.
/// Setting `stop` gives this capture up, its queued screenshot included.
pub fn take_picture(
    requests: Sender<Request>,
    path: PathBuf,
    wait: Wait,
    stop: Arc<AtomicBool>,
) -> Receiver<Result<(), String>> {
    CANCEL.store(false, Ordering::Relaxed);
    let (done, received) = mpsc::channel();
    thread::Builder::new()
        .name("horizon-preview".into())
        .spawn(move || {
            let control = Control(requests);
            let stopped = || stop.load(Ordering::Relaxed);
            let shot = wait_preview(&control, wait, &stopped).and_then(|()| {
                let line = format!("screenshot {}", path.display());
                control.call_cancellable(&line, stop.clone()).map(drop)
            });
            let _ = done.send(shot);
        })
        .expect("spawn the preview thread");
    received
}

/// Puts the camera where every picture is taken from.
fn frame_scene(control: &Control) -> Result<(), String> {
    let (_, [x, _, z], end, _) = SCENES[1];
    let at = [x, 112.0, z + 55.0];
    hold_scene(control, at, end, 14.0)?;
    control.call(&format!("look {:.3} 14", yaw(at, end)))?;
    wait_scene(control, near(at))
}

/// Stops the world in rain or clear weather, so that clouds, rain and mobs are in the same
/// place in every picture taken until it runs again.
fn freeze_weather(control: &Control, rain: bool) -> Result<(), String> {
    control.call("command tick unfreeze")?;
    control.call(if rain {
        "command weather rain"
    } else {
        "command weather clear"
    })?;
    let full = if rain { 1.0 } else { 0.0 };
    let began = Instant::now();
    // The rain fades in and out over a few seconds.
    while control.call("benchmark-fixture weather")?["rain_level"].as_f64() != Some(full) {
        if cancelled() {
            return Err("stopped".to_owned());
        }
        if began.elapsed() >= super::LOAD_LIMIT {
            return Err("the weather did not change".to_owned());
        }
        thread::sleep(Duration::from_millis(100));
    }
    control.call("command tick freeze")?;
    thread::sleep(Duration::from_millis(500));
    Ok(())
}

fn apply(control: &Control, key: &str, value: &str) -> Result<(), String> {
    control.call(&format!("options-set {key} {value}"))?;
    thread::sleep(APPLY);
    Ok(())
}

/// The player's own settings, then each change that helps the side holding them up, then their
/// own again, so a drift of the machine doesn't pass for a gain.
pub(super) fn measure(
    control: &Control,
    work: &Path,
    game_dir: &Path,
    build: Option<u32>,
    generated: &mut dyn FnMut(),
) -> Result<PathBuf, String> {
    let plan: Plan =
        serde_json::from_slice(&fs::read(work.join(PLAN_FILE)).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    super::check_world_owned(game_dir)?;
    set_step(lang::get("Loading the test world"));
    control.call(&format!("open {WORLD} {SEED} creative"))?;
    mark_world(game_dir)?;
    // The player spawns once the world opens; teleporting before that has no one to move.
    poll(control, super::LOAD_LIMIT, |status| {
        !status["player"]["position"].is_null() && status["screen"] != "title"
    })?;
    wait_loaded(control, |_| true)?;
    if let Some(radius) = build {
        generate(control, radius)?;
        generated();
    }
    let dir = work.join(RESULTS_DIR);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut steady = Vec::new();
    set_step(lang::get("Building the test scene"));
    set_scene(control, game_dir)?;
    // Before the first sample: every run is measured without the HUD.
    control.call("key f1 tap")?;
    set_step(lang::get("Measuring your settings"));
    // Thrown away: pipelines, caches and the first load of the scene's assets.
    sample(control, &mut steady)?;
    let start = sample(control, &mut steady)?;
    let changes = plan.changes;
    let mut measured = Vec::new();
    for (index, change) in changes.iter().enumerate() {
        set_step(lang::tr(
            "Testing: %s (%s of %s)",
            &[
                &change_name(&change.key, &change.value),
                &(index + 1).to_string(),
                &changes.len().to_string(),
            ],
        ));
        apply(control, &change.key, &change.value)?;
        measured.push(sample(control, &mut steady)?);
        apply(control, &change.key, &change.before)?;
    }
    let mut baselines = vec![start];
    let mut suggestions = Vec::new();
    if !changes.is_empty() {
        set_step(lang::get("Measuring your settings"));
        let end = sample(control, &mut steady)?;
        baselines.push(end);
        // The flight left the camera elsewhere: back to where the pictures are from, once
        // for all of them.
        frame_scene(control)?;
        // Chunks a change rebuilds would still be fading in when their picture is taken, and
        // the vignette eases even in a frozen world. The run's end puts both back.
        control.call("options-set chunkSectionFadeInTime 0")?;
        control.call("options-set vignette false")?;
        // The rain's pictures first: the others are taken in clear weather, and the ones at
        // the window's size last.
        let rain = |index: &usize| changes[*index].key == "weatherRadius";
        let sampled = |index: &usize| changes[*index].key == "mipmapLevels";
        let mut order: Vec<usize> = (0..changes.len()).collect();
        order.sort_by_key(|index| (!rain(index), sampled(index)));
        let (mut weather, mut referenced) = (None, None);
        for (taken, index) in order.into_iter().enumerate() {
            set_step(lang::tr(
                "Taking pictures (%s of %s)",
                &[&(taken + 1).to_string(), &changes.len().to_string()],
            ));
            let (change, with) = (&changes[index], &measured[index]);
            let Some(gain) = difference(&start, with, &end, NOISE) else {
                continue;
            };
            let raining = rain(&index);
            let reference = if raining {
                RAIN_SHOT
            } else if sampled(&index) {
                // The run's end puts the quality back.
                control.call("options-set screenshotQuality 1")?;
                WINDOW_SHOT
            } else {
                BASELINE_SHOT
            };
            if weather != Some(raining) {
                freeze_weather(control, raining)?;
                weather = Some(raining);
            }
            if referenced != Some(reference) {
                control.call(&format!("screenshot {}", dir.join(reference).display()))?;
                referenced = Some(reference);
            }
            let shot = format!("{index}.png");
            // Not [`apply`]: the wait is for the redraw, not a fixed time before a flight.
            control.call(&format!("options-set {} {}", change.key, change.value))?;
            wait_preview(control, Wait::Redraw, &cancelled)?;
            control.call(&format!("screenshot {}", dir.join(&shot).display()))?;
            control.call(&format!("options-set {} {}", change.key, change.before))?;
            suggestions.push(Suggestion {
                change: change.clone(),
                gain,
                screenshot: shot,
                reference: (reference != BASELINE_SHOT).then(|| reference.to_owned()),
            });
        }
        control.call("command tick unfreeze")?;
        // As the world is kept for the next run.
        control.call("command weather rain")?;
    }
    suggestions.sort_by(|a, b| b.gain.total_cmp(&a.gain));
    let results = Results {
        version: horizon_bench::suggest::RESULTS_VERSION,
        baseline: Sample::mean(&baselines).ok_or("no baseline")?,
        screenshot: BASELINE_SHOT.to_owned(),
        suggestions,
        tested: false,
        apis: Vec::new(),
        identity: Default::default(),
    };
    let path = dir.join(RESULTS_FILE);
    fs::write(
        &path,
        serde_json::to_vec(&results).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    Ok(path)
}
