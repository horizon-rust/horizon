//! Logs, crash reports, renderer start-crash fallback, and process log capture.
use super::*;

// ----- Logs and crash reports ---------------------------------------------------------------------

/// The game's logs (`latest.log` and the day archives), as it writes them in its home.
pub fn logs_dir() -> PathBuf {
    game_home().join("logs")
}

/// Where the game writes `crash-<date>_<time>-client.txt` when it crashes.
pub fn crash_reports_dir() -> PathBuf {
    game_home().join("crash-reports")
}

/// The crash reports in `dir`, oldest first (their names sort by time).
pub(super) fn crash_reports_in(dir: &Path) -> Vec<PathBuf> {
    let mut reports: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("crash-") && n.ends_with(".txt"))
        })
        .collect();
    reports.sort();
    reports
}

/// The newest crash report, if any.
pub fn newest_crash_report() -> Option<PathBuf> {
    crash_reports_in(&crash_reports_dir()).pop()
}

/// The newest crash report the game playing in `home` wrote at or after `since` (one from the
/// run that started then).
pub fn crash_report_since(home: &Path, since: std::time::SystemTime) -> Option<PathBuf> {
    crash_report_in_since(&home.join("crash-reports"), since)
}

pub(super) fn crash_report_in_since(dir: &Path, since: std::time::SystemTime) -> Option<PathBuf> {
    crash_reports_in(dir).into_iter().rev().find(|p| {
        fs::metadata(p)
            .and_then(|m| m.modified())
            .is_ok_and(|t| t >= since)
    })
}

/// The error a crash report describes, on one line: the lines between its description and the
/// stack (`panicked at src/game.rs:10:5: boom`).
pub fn crash_summary(report: &str) -> Option<String> {
    let mut lines = report
        .lines()
        .skip_while(|l| !l.starts_with("Description:"));
    lines.next()?;
    let error: Vec<&str> = lines
        .skip_while(|l| l.trim().is_empty())
        .take_while(|l| !l.trim().is_empty() && !l.starts_with('\t'))
        .map(str::trim)
        .collect();
    (!error.is_empty()).then(|| error.join(" "))
}

/// The line the game prints when it has drawn its first frame.
pub const GAME_FIRST_FRAME: &str = "Horizon: first frame";

/// A graphics API whose driver can crash natively at the renderer's start, before the game
/// can catch it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartCrash {
    Vulkan,
    OpenGl,
}

impl StartCrash {
    /// The API's name for the player.
    pub fn label(self) -> &'static str {
        match self {
            StartCrash::Vulkan => "Vulkan",
            StartCrash::OpenGl => "OpenGL",
        }
    }
}

/// The API a game's output ends in a crash on while its renderer started, and whether the game was
/// still asking that API for a GPU. The last adapter line (`Horizon renderer: <GPU> (<backend>,
/// <type>)`) names Vulkan or OpenGL (`Gl`), and no first frame follows. A native crash in a
/// graphics driver leaves no crash report, only those lines (#746, #18291). Without an adapter
/// line only Vulkan counts (#32817): a PC that has nothing but DirectX 12's software adapter must
/// not lose that one.
pub fn renderer_start_crash<S: AsRef<str>>(
    lines: impl IntoIterator<Item = S>,
) -> Option<(StartCrash, bool)> {
    let mut crashed = None;
    let mut asking_vulkan = false;
    for line in lines {
        let line = line.as_ref();
        if line.starts_with(GAME_FIRST_FRAME) {
            return None;
        }
        if let Some(backend) = adapter_backend(line) {
            asking_vulkan = false;
            crashed = match backend {
                "Vulkan" => Some((StartCrash::Vulkan, false)),
                "Gl" => Some((StartCrash::OpenGl, false)),
                _ => None,
            };
        } else if let Some(api) = asked_api(line) {
            asking_vulkan = api == "Vulkan";
        }
    }
    if asking_vulkan {
        return Some((StartCrash::Vulkan, true));
    }
    crashed
}

/// The API a line of the game's search for a GPU asks next: `Horizon renderer: asking <API> for a
/// graphics device`, or `Horizon renderer: trying <API> (<why the ones before gave none>)`.
fn asked_api(line: &str) -> Option<&str> {
    let step = line.strip_prefix("Horizon renderer: ")?;
    match step.strip_prefix("asking ") {
        Some(rest) => rest.strip_suffix(" for a graphics device"),
        None => Some(step.strip_prefix("trying ")?.split_once(" (")?.0),
    }
}

/// The backend an adapter line names: `Horizon renderer: <GPU> (<backend>, <type>)`, `<type>`
/// one of wgpu's device types. The start's step lines can end in a parenthesis too, such as
/// `device ready; configuring the surface (1280x720 Bgra8Unorm, Fifo)`.
pub(super) fn adapter_backend(line: &str) -> Option<&str> {
    const DEVICE_TYPES: [&str; 5] = ["Other", "IntegratedGpu", "DiscreteGpu", "VirtualGpu", "Cpu"];
    let (_, tail) = line.strip_prefix("Horizon renderer: ")?.rsplit_once(" (")?;
    let (backend, kind) = tail.strip_suffix(')')?.split_once(", ")?;
    DEVICE_TYPES.contains(&kind).then_some(backend)
}

/// The game's graphics settings file in its home (the game's `graphics.rs`).
pub(super) const GRAPHICS_FILE: &str = "horizon-graphics.txt";

/// Where the game notes the API whose driver hung while it was asked for a GPU (the game's
/// `gfx::safe_start::WATCHDOG_MARKER`). The next start takes the note, leaves `graphicsApi` on Auto
/// and goes on after that API, until the graphics driver changes.
pub(super) const SKIP_API_FILE: &str = "horizon-gpu-watchdog-hung";

/// Has the next start in `home` skip Vulkan, whose driver crashed while the game asked it for a
/// GPU. False when a note can't be written, or when the last one is still there: that game is older
/// than the note (2026-11-22) and would ask Vulkan again.
fn skip_vulkan_next_start(home: &Path) -> bool {
    let note = home.join(SKIP_API_FILE);
    fs::remove_file(&note).is_err() && fs::write(&note, "api:vulkan\n").is_ok()
}

/// Whether `home`'s game already starts Auto on another API than Vulkan (`watchdogApi`). It asked
/// Vulkan only because that one gave no GPU, and would drop a note about it.
fn skips_vulkan(home: &Path) -> bool {
    crate::instances::read_text_capped(&home.join(GRAPHICS_FILE), crate::instances::MAX_TEXT_FILE)
        .is_ok_and(|text| {
            let held = text.lines().rev().find_map(|line| {
                let (key, value) = line.split_once(':')?;
                (key.trim() == "watchdogApi").then(|| value.trim().to_ascii_lowercase())
            });
            matches!(held.as_deref(), Some("dx12" | "opengl"))
        })
}

/// The graphics API (the game's setting name, and its label) Auto switches to after a native
/// crash at the renderer's start on `crashed`. Windows: DirectX 12 (#746), which then never
/// tries Vulkan or OpenGL again, so an Intel HD 4000 whose OpenGL driver crashes gets WARP
/// (#18291). Linux: OpenGL after Vulkan, where Auto also runs Mesa's hasvk on Ivy Bridge and
/// Haswell, which Mesa itself calls incomplete there (#4293); nothing after OpenGL, which Auto
/// normally reaches only because Vulkan had no device (see `start_crash_action_with_env`). `None` where the game has no other API (macOS:
/// Metal only).
pub fn start_crash_fallback(crashed: StartCrash, os: &str) -> Option<(&'static str, &'static str)> {
    match (crashed, os) {
        (_, "macos") => None,
        (_, "windows") => Some(("dx12", "DirectX 12")),
        (StartCrash::Vulkan, _) => Some(("opengl", "OpenGL")),
        (StartCrash::OpenGl, _) => None,
    }
}

/// Where a manual graphics API selection lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManualApiSource {
    HorizonGraphics,
    OptionsTxt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ConfiguredApi {
    Auto,
    Manual {
        source: ManualApiSource,
        api: &'static str,
        label: &'static str,
    },
}

/// What the launcher tells the player after a native crash at the renderer's start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartCrashAction {
    /// `graphicsApi` was `auto` (or unset) and has been switched to `api_label`.
    Switched {
        crashed: &'static str,
        api_label: &'static str,
    },
    /// `graphicsApi` stays `auto`, and the next start skips the crashed API
    /// ([`skip_vulkan_next_start`]).
    Skipped { crashed: &'static str },
    /// An environment variable (`HORIZON_GRAPHICS_API` or `WGPU_BACKEND`) overrides config files.
    EnvOverride {
        crashed: &'static str,
        var_name: &'static str,
    },
    /// The player explicitly chose a graphics API, so settings were left untouched.
    Manual {
        crashed: &'static str,
        chosen: &'static str,
        source: ManualApiSource,
        fallback: Option<(&'static str, &'static str)>,
    },
}

pub(super) fn env_graphics_override(
    horizon_api: Option<&str>,
    wgpu_backend: bool,
) -> Option<&'static str> {
    let horizon_active = horizon_api.is_some_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "auto" | "vulkan" | "dx12" | "opengl"
        )
    });
    match (wgpu_backend, horizon_active) {
        (true, true) => Some("WGPU_BACKEND and HORIZON_GRAPHICS_API"),
        (true, false) => Some("WGPU_BACKEND"),
        (false, true) => Some("HORIZON_GRAPHICS_API"),
        (false, false) => None,
    }
}

pub(super) fn options_manual_api(home: &Path) -> Option<(&'static str, &'static str)> {
    let text = crate::instances::read_text_capped(
        &home.join("options.txt"),
        crate::instances::MAX_TEXT_FILE,
    )
    .ok()?;
    let mut last = None;
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        if key.trim() == "preferredGraphicsBackend" {
            last = match value.trim().trim_matches('"') {
                "opengl" => Some(("opengl", "OpenGL")),
                "vulkan" => Some(("vulkan", "Vulkan")),
                _ => None,
            };
        }
    }
    last
}

pub(super) fn configured_api(home: &Path) -> ConfiguredApi {
    if let Ok(text) = crate::instances::read_text_capped(
        &home.join(GRAPHICS_FILE),
        crate::instances::MAX_TEXT_FILE,
    ) {
        let mut last = None;
        for line in text.lines() {
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            if key.trim() == "graphicsApi" {
                let val = value.trim();
                last = if val.eq_ignore_ascii_case("opengl") {
                    Some((ManualApiSource::HorizonGraphics, "opengl", "OpenGL"))
                } else if val.eq_ignore_ascii_case("vulkan") {
                    Some((ManualApiSource::HorizonGraphics, "vulkan", "Vulkan"))
                } else if val.eq_ignore_ascii_case("dx12") {
                    Some((ManualApiSource::HorizonGraphics, "dx12", "DirectX 12"))
                } else {
                    None
                };
            }
        }
        if let Some((source, api, label)) = last {
            return ConfiguredApi::Manual { source, api, label };
        }
    }
    if let Some((api, label)) = options_manual_api(home) {
        return ConfiguredApi::Manual {
            source: ManualApiSource::OptionsTxt,
            api,
            label,
        };
    }
    ConfiguredApi::Auto
}

pub(super) fn manual_crash_fallback(
    crashed: StartCrash,
    os: &str,
    chosen_api: &str,
) -> Option<(&'static str, &'static str)> {
    match os {
        "macos" => None,
        "windows" => {
            if chosen_api != "dx12" {
                Some(("dx12", "DirectX 12"))
            } else {
                None
            }
        }
        _ => match (chosen_api, crashed) {
            ("opengl", StartCrash::OpenGl) => Some(("vulkan", "Vulkan")),
            ("vulkan", StartCrash::Vulkan) => Some(("opengl", "OpenGL")),
            ("dx12", StartCrash::Vulkan) => Some(("opengl", "OpenGL")),
            ("dx12", StartCrash::OpenGl) => Some(("vulkan", "Vulkan")),
            // Chosen API failed cleanly and the other API fallback crashed.
            ("opengl", StartCrash::Vulkan) | ("vulkan", StartCrash::OpenGl) => None,
            _ => None,
        },
    }
}

/// Resolves a renderer start crash in `lines` on `os`: has the next start skip Vulkan when it
/// crashed while it was asked for a GPU ([`StartCrashAction::Skipped`]), or switches `run_home`
/// (and `game_home` when also on Auto) to the fallback API, reports
/// [`StartCrashAction::EnvOverride`] when an environment variable overrides settings, or reports [`StartCrashAction::Manual`] when the
/// player explicitly chose an API.
pub fn start_crash_action<S: AsRef<str>>(
    lines: impl IntoIterator<Item = S>,
    os: &str,
    run_home: &Path,
    game_home: &Path,
    build: &str,
) -> Option<StartCrashAction> {
    let horizon_api = std::env::var("HORIZON_GRAPHICS_API").ok();
    let wgpu_backend = std::env::var_os("WGPU_BACKEND").is_some();
    start_crash_action_with_env(
        lines,
        os,
        run_home,
        game_home,
        build,
        horizon_api.as_deref(),
        wgpu_backend,
    )
}

pub(super) fn start_crash_action_with_env<S: AsRef<str>>(
    lines: impl IntoIterator<Item = S>,
    os: &str,
    run_home: &Path,
    game_home: &Path,
    build: &str,
    horizon_api_env: Option<&str>,
    wgpu_backend_env: bool,
) -> Option<StartCrashAction> {
    let (crashed, asking) = renderer_start_crash(lines)?;
    if let Some(var_name) = env_graphics_override(horizon_api_env, wgpu_backend_env) {
        return Some(StartCrashAction::EnvOverride {
            crashed: crashed.label(),
            var_name,
        });
    }
    match configured_api(run_home) {
        ConfiguredApi::Manual { source, api, label } => {
            if os == "macos" {
                return None;
            }
            Some(StartCrashAction::Manual {
                crashed: crashed.label(),
                chosen: label,
                source,
                fallback: manual_crash_fallback(crashed, os, api),
            })
        }
        ConfiguredApi::Auto => {
            if asking && skips_vulkan(run_home) {
                return None;
            }
            if asking && skip_vulkan_next_start(run_home) {
                return Some(StartCrashAction::Skipped {
                    crashed: crashed.label(),
                });
            }
            let (api, label) = start_crash_fallback(crashed, os).or_else(|| {
                // Auto may have bypassed a usable Vulkan driver after device losses.
                // A native OpenGL crash cannot leave the game's own loss marker.
                if crashed != StartCrash::OpenGl || os != "linux" {
                    return None;
                }
                let text = crate::instances::read_text_capped(
                    &run_home.join(GRAPHICS_FILE),
                    crate::instances::MAX_TEXT_FILE,
                )
                .ok()?;
                text.lines()
                    .any(|line| line.starts_with("lostDriver:Vulkan "))
                    .then_some(("auto", "Auto"))
            })?;
            match switch_after_start_crash(run_home, game_home, api, build) {
                Ok(true) => Some(StartCrashAction::Switched {
                    crashed: crashed.label(),
                    api_label: label,
                }),
                Ok(false) => None,
                Err(e) => {
                    eprintln!("Horizon launcher: could not switch to {label}: {e}");
                    None
                }
            }
        }
    }
}

/// Whether a game's exit can be a native crash in a graphics driver. On Windows, an NTSTATUS error
/// code such as 0xC0000005; Stop's `TerminateProcess` leaves exit code 1. On Unix, a signal other
/// than the SIGKILL Stop sends to the game's group or the SIGTERM and SIGINT of a shutdown; or
/// a fault reported by the run holder (`horizon_mod_package::holder::enter`). Older games
/// report every signal as 1, so retain their fallback when the renderer log also matches.
pub fn native_crash_exit(status: std::process::ExitStatus) -> bool {
    #[cfg(windows)]
    {
        status
            .code()
            .is_some_and(|code| code as u32 & 0xC000_0000 == 0xC000_0000)
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        match status.signal() {
            Some(signal) => ![libc::SIGKILL, libc::SIGTERM, libc::SIGINT].contains(&signal),
            // Wrappers can also return ordinary high exit codes. Recognize only native faults.
            None => status.code().is_some_and(|code| {
                code == 1
                    || matches!(
                        code - 128,
                        libc::SIGSEGV
                            | libc::SIGBUS
                            | libc::SIGILL
                            | libc::SIGABRT
                            | libc::SIGFPE
                            | libc::SIGTRAP
                    )
            }),
        }
    }
}

/// Switches the crashed run's home from Auto to `api`, and only when it was on Auto the game home
/// too: the GPU is the same for every profile, while an instance that chose its own API keeps
/// every home as it is. True when the run's home changed. Each home that changed to DirectX 12
/// records the switch and the game version `build` that crashed (`api_fallback`), so its
/// instance can show it and offer the way back; a record that can't be written changes nothing
/// else.
pub fn switch_after_start_crash(
    run_home: &Path,
    game_home: &Path,
    api: &str,
    build: &str,
) -> Result<bool, String> {
    if !switch_from_auto(run_home, api)? {
        return Ok(false);
    }
    let record = |home: &Path| {
        if api != "dx12" {
            return;
        }
        if let Err(e) = api_fallback::record_switch(home, "auto", api, build) {
            eprintln!("Horizon launcher: could not record the switch to {api}: {e}");
        }
    };
    record(run_home);
    if game_home != run_home {
        match switch_from_auto(game_home, api) {
            Ok(true) => record(game_home),
            Ok(false) => {}
            Err(e) => eprintln!("Horizon launcher: could not switch the game home to {api}: {e}"),
        }
    }
    Ok(true)
}

/// Whether `home`'s options.txt names a graphics API the player chose in Video Settings
/// (`preferredGraphicsBackend:"opengl"` or `"vulkan"`), which the game runs when `graphicsApi` is
/// unset or `auto` (the game's `settings.rs`).
pub(super) fn options_choose_api(home: &Path) -> bool {
    crate::instances::read_text_capped(&home.join("options.txt"), crate::instances::MAX_TEXT_FILE)
        .is_ok_and(|text| {
            text.lines().any(|line| {
                line.split_once(':').is_some_and(|(key, value)| {
                    key.trim() == "preferredGraphicsBackend"
                        && matches!(value.trim().trim_matches('"'), "opengl" | "vulkan")
                })
            })
        })
}

/// Sets `graphicsApi:<api>` in `home`'s graphics settings when it is unset or `auto` and options.txt
/// names no API either. Drop automatic API holds that could override the new choice.
pub fn switch_from_auto(home: &Path, api: &str) -> Result<bool, String> {
    if options_choose_api(home) {
        return Ok(false);
    }
    let path = home.join(GRAPHICS_FILE);
    let text = match crate::instances::read_text_capped(&path, crate::instances::MAX_TEXT_FILE) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    // The effective value is the last line's (as `configured_api` and the game read it):
    // an earlier manual choice a later `auto` overrode does not block the switch.
    let mut effective: Option<String> = None;
    for line in text.lines() {
        if let Some((key, value)) = line.split_once(':') {
            if key.trim() == "graphicsApi" {
                effective = Some(value.trim().to_owned());
            }
        }
    }
    if effective.is_some_and(|v| !v.eq_ignore_ascii_case("auto")) {
        return Ok(false);
    }
    let mut lines: Vec<String> = Vec::new();
    let mut placed = false;
    for line in text.lines() {
        match line.split_once(':') {
            Some((key, _)) if key.trim() == "graphicsApi" => {
                if !placed {
                    lines.push(format!("graphicsApi:{api}"));
                    placed = true;
                }
            }
            Some((key, _))
                if matches!(key.trim(), "watchdogApi" | "watchdogDriver" | "lostDriver") => {}
            _ => lines.push(line.to_owned()),
        }
    }
    if !placed {
        lines.push(format!("graphicsApi:{api}"));
    }
    fs::create_dir_all(home).map_err(|e| format!("{}: {e}", home.display()))?;
    horizon_platform::settings_file::write(&path, &(lines.join("\n") + "\n"))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(true)
}

/// The last `lines` lines of `file`, or why it cannot be read.
pub(super) fn tail_of(file: &Path, lines: usize) -> Result<String, String> {
    let bytes = fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let text = String::from_utf8_lossy(&bytes);
    let all: Vec<&str> = text.lines().collect();
    Ok(all[all.len().saturating_sub(lines)..].join("\n") + "\n")
}

/// `logs --launcher`: the local launcher log only, never included in a game bug report.
pub fn read_launcher_log(lines: usize) -> Result<(PathBuf, String), String> {
    let path = crate::launcher_log::path();
    let text = tail_of(&path, lines.max(1))?;
    Ok((path, text))
}

/// `logs`: the end of the game's latest.log, or with `crash` its newest crash report. The path
/// read comes first.
pub fn read_logs(lines: usize, crash: bool) -> Result<(PathBuf, String), String> {
    if crash {
        let path = newest_crash_report()
            .ok_or_else(|| format!("No crash report in {}.", crash_reports_dir().display()))?;
        let text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        return Ok((path, text));
    }
    let path = logs_dir().join("latest.log");
    let text = tail_of(&path, lines.max(1))?;
    Ok((path, text))
}

/// A process whose output is kept: the last `LOG_KEEP` lines, and its result once it ends.
pub struct Logged {
    pub running: Running,
    pub log: Arc<Mutex<KeptLog>>,
    pub exit: Arc<Mutex<Option<Result<(), String>>>>,
}

pub const LOG_KEEP: usize = 2000;

/// The last `LOG_KEEP` lines, and how many there have been.
#[derive(Default)]
pub struct KeptLog {
    pub(super) lines: std::collections::VecDeque<String>,
    pub(super) seen: usize,
}

impl KeptLog {
    pub(super) fn push(&mut self, line: String) {
        self.lines.push_back(line);
        self.seen += 1;
        if self.lines.len() > LOG_KEEP {
            self.lines.pop_front();
        }
    }

    /// How many lines there have been: what [`Self::since`] takes to give the later ones.
    pub fn seen(&self) -> usize {
        self.seen
    }

    pub fn tail(&self, lines: usize) -> Vec<String> {
        let skip = self.lines.len().saturating_sub(lines);
        self.lines.iter().skip(skip).cloned().collect()
    }

    /// The lines after the `seen`th, as far as they are kept. The number of lines kept doesn't tell them
    /// apart: it stays the same once older ones go.
    pub fn since(&self, seen: usize) -> Vec<String> {
        self.tail(self.seen.saturating_sub(seen))
    }
}

impl Logged {
    pub fn start(job: Job, cmd: Command) -> Result<Self, String> {
        let (tx, rx) = std::sync::mpsc::channel();
        let running = spawn(job, cmd, tx)?;
        let log = Arc::new(Mutex::new(KeptLog::default()));
        let exit = Arc::new(Mutex::new(None));
        let (l, e) = (log.clone(), exit.clone());
        std::thread::spawn(move || {
            for msg in rx {
                match msg {
                    Msg::Line(_, line) => {
                        l.lock().unwrap_or_else(|e| e.into_inner()).push(line);
                    }
                    Msg::Exit(_, result) => {
                        *e.lock().unwrap_or_else(|e| e.into_inner()) =
                            Some(result.map_err(String::from))
                    }
                    _ => {}
                }
            }
        });
        Ok(Self { running, log, exit })
    }

    pub fn finished(&self) -> Option<Result<(), String>> {
        self.exit.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn tail(&self, lines: usize) -> Vec<String> {
        self.log
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .tail(lines)
    }

    pub fn wait(&self) -> Result<(), String> {
        loop {
            if let Some(result) = self.finished() {
                return result;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }

    /// Asks a server to stop, and kills it if it has not after `grace`.
    pub fn stop(&mut self, grace: std::time::Duration) {
        self.running.send("stop");
        let start = std::time::Instant::now();
        while self.finished().is_none() && start.elapsed() < grace {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        if self.finished().is_none() {
            self.running.kill();
        }
    }
}
