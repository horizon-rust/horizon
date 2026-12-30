use super::*;
use horizon_launcher::backend::MultipleLaunchers;

// Windows' process-entry stack is only 1 MiB. Keep the entire launcher, including CLI
// dispatch, on an explicitly sized stack instead of constructing startup frames there.
// GPUI initializes OLE, creates windows and pumps their messages on this same thread:
// no COM or GUI state is constructed on the entry thread that waits for it.
// 16 MiB is a generous reserve, sixteen times the 1 MiB default that the startup regression
// test constrains the entry thread to; Windows commits a thread stack only as it grows.
#[cfg(windows)]
pub(super) fn run() {
    let launcher = std::thread::Builder::new()
        .name("launcher".into())
        .stack_size(16 * 1024 * 1024)
        .spawn(run_launcher)
        .unwrap_or_else(|error| {
            eprintln!(
                "{}",
                trf(
                    "Could not start the launcher: {error}",
                    &[("error", &error.to_string())],
                )
            );
            std::process::exit(1);
        });
    if let Err(payload) = launcher.join() {
        std::panic::resume_unwind(payload);
    }
}

// In particular, AppKit must stay on macOS's original main thread.
#[cfg(not(windows))]
pub(super) fn run() {
    run_launcher();
}

/// The bundled faces, which every window of the launcher's sets its text in.
pub(super) fn add_fonts(cx: &mut App) {
    cx.text_system()
        .add_fonts(vec![
            Cow::Borrowed(horizon_theme::fonts::GEIST_MONO),
            Cow::Borrowed(horizon_theme::fonts::BRICOLAGE_REGULAR),
            Cow::Borrowed(horizon_theme::fonts::BRICOLAGE_MEDIUM),
            Cow::Borrowed(horizon_theme::fonts::BRICOLAGE_SEMIBOLD),
            Cow::Borrowed(horizon_theme::fonts::BRICOLAGE_BOLD),
            Cow::Borrowed(horizon_theme::fonts::BRICOLAGE_DISPLAY_BOLD),
            Cow::Borrowed(horizon_theme::fonts::BRICOLAGE_DISPLAY_SEMIBOLD),
            Cow::Borrowed(horizon_theme::fonts::BRICOLAGE_HEADING_SEMIBOLD),
            Cow::Borrowed(horizon_theme::fonts::GEIST_REGULAR),
            Cow::Borrowed(horizon_theme::fonts::GEIST_MEDIUM),
            Cow::Borrowed(horizon_theme::fonts::GEIST_SEMIBOLD),
        ])
        .expect("bundled fonts");
}

/// CLI and MCP start cleanup before their command; a window schedules it on a worker instead.
pub(super) fn cleanup_updates() {
    #[cfg(windows)]
    backend::remove_replaced_binaries();
    backend::cleanup_launcher_updates();
}

/// GPUI draws once inside `open_window`, before the platform presents anything. Let the first
/// platform frame present that scene, then start the worker on the following frame callback.
pub(super) fn after_first_frame(window: &mut Window, work: impl FnOnce() + Send + 'static) {
    window.on_next_frame(move |window, _| {
        window.on_next_frame(move |_, cx| {
            cx.background_spawn(async move { work() }).detach();
        });
    });
}

/// What a desktop launch does about a launcher window that is already open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SecondLaunch {
    /// Open this launch's window as always.
    Open,
    /// Bring the open window forward and open nothing.
    FocusOpenWindow,
    /// Ask first whether another window should open.
    AskFirst,
}

/// Whether a launch opens its own window: only a lock taken by another launch stops
/// it, and then only as the player's multiple-windows choice says.
fn second_launch(what: MultipleLaunchers, already_open: bool) -> SecondLaunch {
    match (what, already_open) {
        (_, false) | (MultipleLaunchers::Allow, true) => SecondLaunch::Open,
        (MultipleLaunchers::Single, true) => SecondLaunch::FocusOpenWindow,
        (MultipleLaunchers::Warn, true) => SecondLaunch::AskFirst,
    }
}

/// The one-window lock (`launcher.lock` in the data folder), held for a desktop launch's
/// life: the operating system frees it when that process ends, however it ends.
enum LauncherLock {
    /// This launch holds it, with this launch's pid recorded in the file.
    Held(std::fs::File),
    /// Another launch holds it. Its pid where it has recorded one yet.
    AlreadyOpen(Option<u32>),
    /// The lock could not be taken or told apart: launch as always rather than refuse
    /// to open over a lock problem.
    Free,
}

/// Takes the lock at `path`, or learns who holds it. Fail-open: any trouble reading or
/// locking the file launches as today, because a stuck launcher is worse than a second
/// window.
fn take_launcher_lock(path: &std::path::Path) -> LauncherLock {
    let Some(parent) = path.parent() else {
        return LauncherLock::Free;
    };
    if std::fs::create_dir_all(parent).is_err() {
        return LauncherLock::Free;
    }
    let file = match std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
    {
        Ok(file) => file,
        Err(_) => return LauncherLock::Free,
    };
    match file.try_lock() {
        Ok(()) => {
            // Who holds it, for a later launch to bring that window forward, in the pid
            // file beside the lock: the lock's own bytes cannot be read by another
            // process while held (Windows locks are mandatory), so a pid written there
            // would be unreadable exactly when a second launch needs it. Written only
            // while held; a reader that finds none yet (the write has not landed) falls
            // back to any window of this launcher. A stale pid from a dead holder is
            // overwritten by the next one.
            let _ = std::fs::write(
                path.with_extension("pid"),
                format!("{}\n", std::process::id()),
            );
            LauncherLock::Held(file)
        }
        Err(std::fs::TryLockError::WouldBlock) => {
            let pid = std::fs::read_to_string(path.with_extension("pid"))
                .ok()
                .and_then(|text| {
                    text.trim()
                        .lines()
                        .next()
                        .and_then(|line| line.trim().parse().ok())
                });
            LauncherLock::AlreadyOpen(pid)
        }
        Err(_) => LauncherLock::Free,
    }
}

/// What bringing the open window forward found: it is in front now, a window is
/// there but would not come forward (or another platform showed a response without
/// one), no launcher window could be found at all (the holder may be shutting
/// down, its window already gone while its process still holds the lock), or the
/// platform could not say whether a window exists (no window probe answered:
/// Wayland, missing tools, a failed window-count query).
#[derive(Clone, Copy, PartialEq)]
#[allow(dead_code)] // `Unknown` is constructed only by the macOS/Linux focus helpers.
enum FocusOutcome {
    Focused,
    ExistsUnfocused,
    NoWindow,
    Unknown,
}

/// Brings the open launcher's window forward. Windows can point at the holder's
/// window; elsewhere a second launch simply says so and opens nothing.
#[cfg(windows)]
fn focus_open_launcher(holder: Option<u32>) -> FocusOutcome {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    struct Search {
        holder: Option<u32>,
        found: HWND,
    }

    unsafe fn window_title(hwnd: HWND) -> String {
        let mut buffer = [0u16; 128];
        let length = GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32);
        if length <= 0 {
            String::new()
        } else {
            String::from_utf16_lossy(&buffer[..length as usize])
        }
    }

    unsafe extern "system" fn find(hwnd: HWND, state: isize) -> i32 {
        let search = &mut *(state as *mut Search);
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        let ours = match search.holder {
            Some(holder) => pid == holder,
            // The holder's pid had not landed in the lock yet: any other launcher's window.
            None => pid != std::process::id(),
        };
        if ours && window_title(hwnd).starts_with("Horizon Launcher") {
            search.found = hwnd;
            return 0;
        }
        1
    }

    let mut search = Search {
        holder,
        found: std::ptr::null_mut(),
    };
    unsafe {
        EnumWindows(Some(find), &mut search as *mut Search as isize);
    }
    if search.found.is_null() {
        return FocusOutcome::NoWindow;
    }
    let hwnd = search.found;
    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        BringWindowToTop(hwnd);
        if SetForegroundWindow(hwnd) != 0 {
            return FocusOutcome::Focused;
        }
        // Only the foreground thread may move the foreground, and this launch is not
        // it: borrow its input queue for the attempt, as a launcher activating its
        // open window from a second start does.
        let foreground = GetForegroundWindow();
        let mut foreground_pid = 0u32;
        let foreground_thread = GetWindowThreadProcessId(foreground, &mut foreground_pid);
        let ours = GetCurrentThreadId();
        if foreground_thread != 0
            && foreground_thread != ours
            && AttachThreadInput(ours, foreground_thread, 1) != 0
        {
            BringWindowToTop(hwnd);
            SetForegroundWindow(hwnd);
            AttachThreadInput(ours, foreground_thread, 0);
        }
        if GetForegroundWindow() == hwnd {
            FocusOutcome::Focused
        } else {
            FocusOutcome::ExistsUnfocused
        }
    }
}

/// Side-effect-free window check for grace polling. On Windows the search in
/// `focus_open_launcher` is itself passive until a window is found (and then
/// bringing it forward is the point), so the probe is the focus call.
#[cfg(windows)]
fn probe_window(pid: u32) -> FocusOutcome {
    focus_open_launcher(Some(pid))
}

/// Brings the open window forward where the platform lets another process do it
/// (macOS activation by pid); when there is no window to bring forward says so
/// (NoWindow, so the caller waits out a closing holder instead of exiting
/// windowless), and when activation is unavailable or fails shows a dialog so
/// the launch still visibly does something.
#[cfg(target_os = "macos")]
fn focus_open_launcher(holder: Option<u32>) -> FocusOutcome {
    // Window count distinguishes a live holder window from a closing holder
    // whose window is already gone (activation alone cannot: an app with no
    // windows still activates). A failed query falls through to activation.
    let window_count = holder.and_then(window_count_of);
    if window_count == Some(0) {
        return FocusOutcome::NoWindow;
    }
    if let Some(pid) = holder {
        let activated = std::process::Command::new("/usr/bin/osascript")
            .args([
                "-e",
                &format!(
                    "tell application \"System Events\" to set frontmost of (first process whose unix id is {pid}) to true"
                ),
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false);
        if activated {
            return FocusOutcome::Focused;
        }
    }
    let escape = |value: &str| value.replace('\\', "\\\\").replace('"', "\\\"");
    let text = escape(tr("Horizon Launcher is already open."));
    let title = escape(tr("Horizon Launcher"));
    let ok = escape(tr("OK"));
    let _ = std::process::Command::new("/usr/bin/osascript")
        .args([
            "-e",
            &format!(
                "display dialog \"{text}\" with title \"{title}\" buttons {{\"{ok}\"}} default button \"{ok}\""
            ),
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    if window_count.is_some() {
        FocusOutcome::ExistsUnfocused
    } else {
        FocusOutcome::Unknown
    }
}

/// How many windows `pid` has, when System Events can count them.
#[cfg(target_os = "macos")]
fn window_count_of(pid: u32) -> Option<u32> {
    std::process::Command::new("/usr/bin/osascript")
        .args([
            "-e",
            &format!(
                "tell application \"System Events\" to count windows of (first process whose unix id is {pid})"
            ),
        ])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| String::from_utf8_lossy(&out.stdout).trim().parse::<u32>().ok())
}

/// Side-effect-free window check for grace polling: counting windows neither
/// activates the app nor shows the dialog, unlike `focus_open_launcher`.
#[cfg(target_os = "macos")]
fn probe_window(pid: u32) -> FocusOutcome {
    match window_count_of(pid) {
        Some(0) => FocusOutcome::NoWindow,
        Some(_) => FocusOutcome::ExistsUnfocused,
        None => FocusOutcome::Unknown,
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn focus_open_launcher(holder: Option<u32>) -> FocusOutcome {
    // Where a tool can count the holder's windows (X11 wmctrl/xdotool), a
    // holder with none is closing: report NoWindow so the caller waits for its
    // lock instead of exiting on a notification. When no probe can answer
    // (Wayland, missing/erroring tools) the outcome is Unknown, handled by the
    // caller with a short lock grace rather than an instant exit.
    let probe = holder.and_then(windows_of);
    if probe == Some(false) {
        return FocusOutcome::NoWindow;
    }
    // No portable way to raise another process's window on Linux, so show the
    // response with whichever desktop tool exists; with none of them this launch
    // is still the "already open" exit the lock holder's existence justifies.
    let title = tr("Horizon Launcher");
    let text = tr("Horizon Launcher is already open.");
    let mut shown = std::process::Command::new("notify-send")
        .arg(&title)
        .arg(&text)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false);
    if !shown {
        shown = std::process::Command::new("zenity")
            .args([
                "--warning",
                &format!("--title={title}"),
                &format!("--text={text}"),
                &format!("--ok-label={}", tr("OK")),
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false);
    }
    if !shown {
        std::process::Command::new("kdialog")
            .arg("--title")
            .arg(&title)
            .arg("--sorry")
            .arg(&text)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .ok();
    }
    if probe == Some(true) {
        FocusOutcome::ExistsUnfocused
    } else {
        FocusOutcome::Unknown
    }
}

#[cfg(not(any(windows, unix)))]
fn focus_open_launcher(_holder: Option<u32>) -> FocusOutcome {
    FocusOutcome::ExistsUnfocused
}

#[cfg(not(any(windows, unix)))]
fn probe_window(_pid: u32) -> FocusOutcome {
    FocusOutcome::ExistsUnfocused
}

/// Side-effect-free window check for grace polling: the probe tools answer
/// without notifying, unlike `focus_open_launcher`.
#[cfg(all(unix, not(target_os = "macos")))]
fn probe_window(pid: u32) -> FocusOutcome {
    match windows_of(pid) {
        Some(true) => FocusOutcome::ExistsUnfocused,
        Some(false) => FocusOutcome::NoWindow,
        None => FocusOutcome::Unknown,
    }
}

/// Whether `pid` has windows a probe tool can see, when one can say (None: no
/// tool answered, or the session is Wayland, where wmctrl/xdotool only see
/// XWayland windows and a negative answer would mistake a live native Wayland
/// holder for a windowless one; a positive match is trusted on any session).
#[cfg(all(unix, not(target_os = "macos")))]
fn windows_of(pid: u32) -> Option<bool> {
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty());
    if let Ok(out) = std::process::Command::new("wmctrl").args(["-lp"]).output() {
        if out.status.success() {
            let pid_text = pid.to_string();
            let text = String::from_utf8_lossy(&out.stdout);
            let found = text
                .lines()
                .any(|line| line.split_whitespace().nth(2) == Some(pid_text.as_str()));
            if found || !wayland {
                return Some(found);
            }
            return None;
        }
    }
    if let Ok(out) = std::process::Command::new("xdotool")
        .args(["search", "--pid", &pid.to_string()])
        .output()
    {
        let found = !String::from_utf8_lossy(&out.stdout).trim().is_empty();
        if found {
            return Some(true);
        }
        // xdotool exits nonzero when nothing matches, but also on errors (no
        // DISPLAY, bad arguments): only a clean empty answer counts as seen-none.
        if out.status.success() && !wayland {
            return Some(false);
        }
        return None;
    }
    None
}

/// Asks, before a second window opens, whether it should. Windows shows the dialog;
/// elsewhere there is no cross-process prompt to borrow, so the launch stops (the
/// caller then focuses/prints as for a single window).
#[cfg(windows)]
fn warn_open_another() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }
    let text = wide(tr(
        "Horizon Launcher is already open. Open another window anyway?",
    ));
    let caption = wide(tr("Horizon Launcher"));
    let answer = unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            caption.as_ptr(),
            MB_YESNO | MB_ICONQUESTION | MB_SETFOREGROUND,
        )
    };
    answer == IDYES
}

/// A launch `restart_with` (or the update installer's replacement start) spawned: it
/// must open its window even though the process it replaces still holds the lock (that
/// process exits right after spawning it), or a restart in Single window mode could
/// leave no launcher open at all. Read once and scrubbed from the environment, so
/// programs this launch starts later (the game, post-exit commands) do not pose as
/// the restart and bypass the choice.
fn restarted_launch() -> bool {
    let restarted =
        std::env::var_os("HORIZON_LAUNCHER_RESTARTED").is_some_and(|value| value == "1");
    std::env::remove_var("HORIZON_LAUNCHER_RESTARTED");
    restarted
}

/// Whether a pid is a live process: registered windows are pruned by this, so a
/// pid left by a window that exited without cleanup (kill, crash) stops counting.
#[cfg(windows)]
fn pid_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return false;
        }
        let mut code = 0u32;
        let alive = GetExitCodeProcess(handle, &mut code) != 0 && code == 259;
        CloseHandle(handle);
        alive
    }
}

#[cfg(unix)]
fn pid_alive(pid: u32) -> bool {
    std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

#[cfg(not(any(windows, unix)))]
fn pid_alive(_pid: u32) -> bool {
    false
}

/// A token identifying one process generation, recorded beside a registry pid
/// and re-checked on read: pids are reused after a process exits, so liveness
/// alone would let an unrelated later process pose as a registered launcher
/// and block Single window for as long as it lives.
#[cfg(windows)]
fn process_generation(pid: u32) -> Option<String> {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME};
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut creation = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let mut exit_time = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let mut kernel_time = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let mut user_time = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let ok = GetProcessTimes(
            handle,
            &mut creation,
            &mut exit_time,
            &mut kernel_time,
            &mut user_time,
        ) != 0;
        CloseHandle(handle);
        ok.then(|| format!("{}:{}", creation.dwHighDateTime, creation.dwLowDateTime))
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn process_generation(pid: u32) -> Option<String> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // After the comm in parens, fields resume at state (field 3); starttime is
    // field 22, the 20th field after the closing paren.
    stat.rsplit(')')
        .next()?
        .split_whitespace()
        .nth(19)
        .map(str::to_string)
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
fn process_generation(pid: u32) -> Option<String> {
    let out = std::process::Command::new("/bin/ps")
        .env("LC_ALL", "C")
        .env("TZ", "UTC")
        .args(["-o", "lstart=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .filter(|text| !text.is_empty())
}

#[cfg(not(any(windows, unix)))]
fn process_generation(_pid: u32) -> Option<String> {
    None
}

/// One registry line: a pid and the generation token recorded for it at
/// registration (`pid|generation`; a bare pid is a pre-generation entry and
/// never validates).
fn registry_entry(line: &str) -> Option<(u32, Option<String>)> {
    let line = line.trim();
    let (pid_text, generation) = match line.split_once('|') {
        Some((pid_text, generation)) if !generation.trim().is_empty() => {
            (pid_text, Some(generation.trim().to_string()))
        }
        _ => (line, None),
    };
    let pid: u32 = pid_text.trim().parse().ok()?;
    Some((pid, generation))
}

/// Whether a registry entry still identifies the launcher process it was
/// written for: alive, and the same generation as when it registered.
fn registered_pid_is_live(pid: u32, generation: Option<&str>) -> bool {
    if !pid_alive(pid) {
        return false;
    }
    match (generation, process_generation(pid).as_deref()) {
        (Some(saved), Some(current)) => saved == current,
        _ => false,
    }
}

/// The validated pids registered when a wait began. A launcher that registers
/// after that snapshot claimed its window at its own deadline during our wait:
/// its window may be pending or already closed again when we probe, so it
/// counts only through the pending-claim grace in `any_registered_window`.
fn validated_registry_pids(registry: &std::path::Path) -> std::collections::HashSet<u32> {
    std::fs::read_to_string(registry)
        .map(|text| {
            text.lines()
                .filter_map(registry_entry)
                .filter(|(pid, generation)| registered_pid_is_live(*pid, generation.as_deref()))
                .map(|(pid, _)| pid)
                .collect()
        })
        .unwrap_or_default()
}

/// Whether any live registered launcher other than the original holder
/// `except` (and this process) has a window or an unanswerable state, probing
/// each in turn. Used before a deadline open: the lock holder may be
/// windowless while a survivor opened by an earlier deadline launch is very
/// much windowed, and a first-entry lookup would miss it (entries append in
/// launch order, holder first). An entry registered after the wait began
/// counts through a bounded grace for its window to appear: that launch
/// already passed its own deadline check and claimed the open, but its window
/// appears only later, so two launches waiting past one lock holder's deadline
/// would otherwise both open. A claim whose window never appears (it closed
/// during our wait) releases at grace end, so this launch opens instead of
/// exiting windowless. The `except` holder is skipped only when it was
/// already registered at wait start (the holder this launch waited on, probed
/// separately by callers); a replacement holder that registered after the
/// snapshot counts like any other new claim, so a lock takeover and a deadline
/// open cannot both win.
fn any_registered_window(
    registry: &std::path::Path,
    except: Option<u32>,
    seen_at_wait_start: &std::collections::HashSet<u32>,
    probe: &dyn Fn(u32) -> FocusOutcome,
) -> bool {
    let ours = std::process::id();
    let Ok(text) = std::fs::read_to_string(registry) else {
        return false;
    };
    text.lines()
        .filter_map(registry_entry)
        .any(|(pid, generation)| {
            pid != ours
                && registered_pid_is_live(pid, generation.as_deref())
                && (Some(pid) != except || !seen_at_wait_start.contains(&pid))
                && (probe(pid) != FocusOutcome::NoWindow
                    || (!seen_at_wait_start.contains(&pid)
                        && pending_claim_window_appears(pid, probe)))
        })
}

/// Whether a claim registered during this wait shows a window within a bounded
/// grace. The claiming launch registers before its window exists, so an
/// immediate NoWindow proves nothing; polling distinguishes a pending window
/// (appears, claim stands) from a closed one (never appears within the grace,
/// claim released). Probing is side-effect-free, so the polls cannot spam
/// notifications or dialogs at the other launch.
fn pending_claim_window_appears(pid: u32, probe: &dyn Fn(u32) -> FocusOutcome) -> bool {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        if probe(pid) != FocusOutcome::NoWindow {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

/// Serializes the deadline decision across processes: under a short claim lock
/// (the registry's sibling), re-checks for a windowed or newly registered
/// launcher and, if clear, registers this launch before releasing it. Two
/// launches reaching their deadlines together therefore cannot both pass the
/// check before either registers: the second, serialized behind the claim,
/// sees the first's registration (after its wait-start snapshot) and counts it
/// through the pending-claim grace in `any_registered_window`. A
/// claim that sits unclaimed past the bound also refuses, which is the safe
/// side (the other launch opens). Claim file errors fall back to the plain
/// check, as lock errors do elsewhere.
fn claim_deadline_open(
    registry: &std::path::Path,
    except: Option<u32>,
    seen_at_wait_start: &std::collections::HashSet<u32>,
    probe: &dyn Fn(u32) -> FocusOutcome,
) -> bool {
    let claim_path = registry.with_extension("claim");
    let claim = match std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&claim_path)
    {
        Ok(file) => file,
        Err(_) => return !any_registered_window(registry, except, seen_at_wait_start, probe),
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        match claim.try_lock() {
            Ok(()) => break,
            Err(std::fs::TryLockError::WouldBlock) => {
                if std::time::Instant::now() >= deadline {
                    return false;
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Err(std::fs::TryLockError::Error(_)) => {
                return !any_registered_window(registry, except, seen_at_wait_start, probe);
            }
        }
    }
    let clear = !any_registered_window(registry, except, seen_at_wait_start, probe);
    if clear {
        register_launcher_pid(registry);
    }
    clear
}

/// The first other live launcher window a previous launch registered in
/// `registry` (oldest first), if any. Registration closes the watcher's poll
/// gap: a launch between the holder exiting and a survivor's next poll still
/// finds the survivor here and focuses it instead of opening a new window.
fn other_live_launcher_pid(registry: &std::path::Path) -> Option<u32> {
    let ours = std::process::id();
    std::fs::read_to_string(registry)
        .ok()?
        .lines()
        .find_map(|line| {
            let (pid, generation) = registry_entry(line)?;
            (pid != ours && registered_pid_is_live(pid, generation.as_deref())).then_some(pid)
        })
}

/// Records this window's pid and generation in `registry`, pruning entries
/// that no longer identify a live launcher. Written on every desktop launch
/// that opens a window, whichever path led here.
fn register_launcher_pid(registry: &std::path::Path) {
    let ours = std::process::id();
    let mut lines: Vec<String> = std::fs::read_to_string(registry)
        .map(|text| {
            text.lines()
                .filter_map(registry_entry)
                .filter(|(pid, generation)| {
                    *pid != ours && registered_pid_is_live(*pid, generation.as_deref())
                })
                .map(|(pid, generation)| match generation {
                    Some(generation) => format!("{pid}|{generation}"),
                    None => pid.to_string(),
                })
                .collect()
        })
        .unwrap_or_default();
    let own = match process_generation(ours) {
        Some(generation) => format!("{ours}|{generation}"),
        None => ours.to_string(),
    };
    if !lines
        .iter()
        .any(|line| registry_entry(line).is_some_and(|(pid, _)| pid == ours))
    {
        lines.push(own);
    }
    let _ = std::fs::write(registry, lines.join("\n"));
}

/// Keeps a window that opened without the lock (Allow, or an accepted Ask first)
/// registered for later launches: when the holder exits, this window takes the lock
/// and records its pid, so the next launch finds and focuses a survivor instead of
/// opening another window. Losing survivors keep watching, so the handoff chains.
fn watch_for_launcher_lock(path: std::path::PathBuf) {
    let _ = std::thread::Builder::new()
        .name("launcher-lock-handoff".into())
        .spawn(move || loop {
            match take_launcher_lock(&path) {
                LauncherLock::Held(file) => {
                    // Kept for the rest of this process's life.
                    Box::leak(Box::new(file));
                    break;
                }
                LauncherLock::AlreadyOpen(_) | LauncherLock::Free => {
                    std::thread::sleep(std::time::Duration::from_secs(2));
                }
            }
        });
}

fn run_launcher() {
    // First, before any other thread reads the environment.
    horizon_launcher::update_handoff::take_min_restarted_env();
    // Same for the restart marker: read and scrubbed here, before any thread or
    // child process could inherit it; the gate below uses this saved value.
    let restarted = restarted_launch();
    if let Some(code) = backend::prepare_job::worker() {
        std::process::exit(code);
    }
    horizon_platform::mod_package::holder::retain_capability();
    if let Some(code) = native_mods::internals_rustc_wrapper() {
        std::process::exit(code);
    }
    if let Err(error) = console::attach_for_cli() {
        eprintln!(
            "{}",
            trf(
                "Could not restore the launcher's terminal streams: {error}",
                &[("error", &error.to_string())],
            )
        );
        std::process::exit(1);
    }
    // Windows setup: `setup --quiet` / `uninstall --quiet` run here without a window, and never
    // reach the CLI parser below (so neither the MCP tools nor the completions list them).
    #[cfg(windows)]
    if let Some(code) = horizon_launcher::installer::run_quiet() {
        std::process::exit(code);
    }
    if let Some(worker) = horizon_launcher::relocation::Worker::from_args() {
        let code = if worker.restarts() {
            move_window::run(worker)
        } else {
            worker.run_and_finish(|_| {}, &std::sync::atomic::AtomicBool::new(false))
        };
        std::process::exit(code);
    }
    // A broken location must still open a window: startup() falls back to the default
    // folders and records the error, which Settings shows with Retry and Use the default folder.
    // It keeps the migration lease for the life of the process.
    let _location_error = horizon_launcher::data_location::startup();
    perf::process_started();
    backend::exe_path();
    if let Some(code) = horizon_launcher::update_handoff::run() {
        std::process::exit(code);
    }
    // What the launcher downloads goes through the player's proxy, if they set one: the parts
    // that build their own agents (`horizon-port-pack`) are told before anything starts.
    let settings = horizon_launcher::backend::Settings::load();
    horizon_launcher::proxy::announce(settings.proxy.clone(), settings.custom_cert_path.clone());

    // The setup wizard and `horizon-launcher.exe uninstall` (what Control Panel runs) are windows,
    // not CLI commands: asked of the CLI parser first, `uninstall` was refused as an unknown
    // subcommand, with the error going to the console that Control Panel's start doesn't have.
    #[cfg(windows)]
    let setup_window = horizon_launcher::installer::window_mode();
    #[cfg(not(windows))]
    let setup_window: Option<horizon_launcher::setup_args::Mode> = None;
    // Held by a desktop launch for its life (released at the drop after the window ran):
    // a second launch finds it taken and knows the first window is open.
    let mut launcher_lock: Option<std::fs::File> = None;
    if setup_window.is_none() {
        if let Some(code) = cli::run() {
            std::process::exit(code);
        }
        // The gate below prints in the player's language, not the English default the
        // desktop setup would otherwise select only after creating its window.
        horizon_launcher::i18n::set(settings.language());
        // The multiple-windows choice, counted at this launch: the lock is taken either
        // way, so changing it in the open window applies to the next launch, which reads
        // the setting afresh. CLI commands ran above and are never gated. A restarted
        // launch always opens (its predecessor still holds the lock until it exits).
        let lock_path = backend::data_dir().join("launcher.lock");
        let registry_path = lock_path.with_extension("pids");
        let lock = take_launcher_lock(&lock_path);
        let registered = other_live_launcher_pid(&registry_path);
        let already_open =
            (matches!(lock, LauncherLock::AlreadyOpen(_)) || registered.is_some()) && !restarted;
        // The pid a focus should aim at: the lock holder's, or (in the watcher's
        // poll gap, when this launch just took the free lock) the registered
        // survivor's.
        let focus_pid = match &lock {
            LauncherLock::AlreadyOpen(pid) => *pid,
            _ => registered,
        };
        match second_launch(settings.multiple_launchers(), already_open) {
            SecondLaunch::Open => match lock {
                LauncherLock::Held(file) => launcher_lock = Some(file),
                LauncherLock::AlreadyOpen(_) => watch_for_launcher_lock(lock_path),
                LauncherLock::Free => {}
            },
            SecondLaunch::FocusOpenWindow => {
                drop(lock);
                let seen_at_wait_start = validated_registry_pids(&registry_path);
                let initial = focus_open_launcher(focus_pid);
                match initial {
                    FocusOutcome::Focused | FocusOutcome::ExistsUnfocused => {
                        eprintln!("{}", tr("Horizon Launcher is already open."));
                        std::process::exit(0);
                    }
                    FocusOutcome::Unknown => {
                        // The platform could not say whether a window exists
                        // (no probe answered): the response just shown proves
                        // nothing either way. Give a closing holder a short
                        // grace polling the lock: if it frees we open ours,
                        // if the same holder still holds it at grace end we
                        // exit as already-open without hanging on it.
                        let grace = std::time::Instant::now() + std::time::Duration::from_secs(5);
                        let mut grace_tried = focus_pid;
                        'grace: loop {
                            std::thread::sleep(std::time::Duration::from_millis(250));
                            match take_launcher_lock(&lock_path) {
                                LauncherLock::Held(file) => {
                                    if let Some(other) = other_live_launcher_pid(&registry_path) {
                                        if Some(other) != grace_tried {
                                            grace_tried = Some(other);
                                            match focus_open_launcher(Some(other)) {
                                                FocusOutcome::Focused
                                                | FocusOutcome::ExistsUnfocused => {
                                                    eprintln!(
                                                        "{}",
                                                        tr("Horizon Launcher is already open.")
                                                    );
                                                    std::process::exit(0);
                                                }
                                                _ => {}
                                            }
                                        }
                                        if std::time::Instant::now() >= grace {
                                            eprintln!(
                                                "{}",
                                                tr("Horizon Launcher is already open.")
                                            );
                                            std::process::exit(0);
                                        }
                                    } else {
                                        launcher_lock = Some(file);
                                        break 'grace;
                                    }
                                }
                                LauncherLock::AlreadyOpen(current) => {
                                    if current != grace_tried {
                                        grace_tried = current;
                                        match focus_open_launcher(current) {
                                            FocusOutcome::Focused
                                            | FocusOutcome::ExistsUnfocused => {
                                                eprintln!(
                                                    "{}",
                                                    tr("Horizon Launcher is already open.")
                                                );
                                                std::process::exit(0);
                                            }
                                            _ => {}
                                        }
                                    }
                                    if std::time::Instant::now() >= grace {
                                        eprintln!("{}", tr("Horizon Launcher is already open."));
                                        std::process::exit(0);
                                    }
                                }
                                LauncherLock::Free => break 'grace,
                            }
                        }
                    }
                    FocusOutcome::NoWindow => {}
                }
                // No window to focus: the holder may be shutting down (its window
                // already gone while its process holds the lock until exit; router
                // cleanup alone can keep it alive ~30s). Wait bounded for the lock
                // to free and open ours instead of leaving no launcher open.
                // Focus is retried when the holder changes, and on Windows on
                // every poll (a passive window lookup there, so a holder whose
                // window appears late is still found; other platforms focus
                // only on holder change to avoid activation/notification spam).
                // A holder with a window that would not focus still exited
                // above without opening a duplicate.
                if initial == FocusOutcome::NoWindow {
                    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(35);
                    let mut tried = focus_pid;
                    loop {
                        std::thread::sleep(std::time::Duration::from_millis(250));
                        match take_launcher_lock(&lock_path) {
                            LauncherLock::Held(file) => {
                                if let Some(other) = other_live_launcher_pid(&registry_path) {
                                    let outcome = if cfg!(windows) || Some(other) != tried {
                                        tried = Some(other);
                                        focus_open_launcher(Some(other))
                                    } else {
                                        FocusOutcome::NoWindow
                                    };
                                    match outcome {
                                        FocusOutcome::Focused | FocusOutcome::ExistsUnfocused => {
                                            eprintln!(
                                                "{}",
                                                tr("Horizon Launcher is already open.")
                                            );
                                            std::process::exit(0);
                                        }
                                        FocusOutcome::NoWindow | FocusOutcome::Unknown => {}
                                    }
                                    if std::time::Instant::now() >= deadline {
                                        // One last probe of the survivor before
                                        // opening ours over it: its window may
                                        // have appeared since the cached probe
                                        // (it registers before creating the window).
                                        match focus_open_launcher(Some(other)) {
                                            FocusOutcome::Focused
                                            | FocusOutcome::ExistsUnfocused
                                            | FocusOutcome::Unknown => {
                                                eprintln!(
                                                    "{}",
                                                    tr("Horizon Launcher is already open.")
                                                );
                                                std::process::exit(0);
                                            }
                                            FocusOutcome::NoWindow => {}
                                        }
                                        if !claim_deadline_open(
                                            &registry_path,
                                            None,
                                            &seen_at_wait_start,
                                            &probe_window,
                                        ) {
                                            eprintln!(
                                                "{}",
                                                tr("Horizon Launcher is already open.")
                                            );
                                            std::process::exit(0);
                                        }
                                        launcher_lock = Some(file);
                                        break;
                                    }
                                } else {
                                    launcher_lock = Some(file);
                                    break;
                                }
                            }
                            LauncherLock::AlreadyOpen(current) => {
                                let outcome = if cfg!(windows) || current != tried {
                                    tried = current;
                                    focus_open_launcher(current)
                                } else {
                                    FocusOutcome::NoWindow
                                };
                                match outcome {
                                    FocusOutcome::Focused | FocusOutcome::ExistsUnfocused => {
                                        eprintln!("{}", tr("Horizon Launcher is already open."));
                                        std::process::exit(0);
                                    }
                                    FocusOutcome::NoWindow | FocusOutcome::Unknown => {}
                                }
                                if std::time::Instant::now() >= deadline {
                                    // One last probe before opening ours: a holder
                                    // window that appeared (or was there all along
                                    // on a platform whose focus has side effects we
                                    // rationed) still ends this launch as already-open.
                                    match focus_open_launcher(current) {
                                        FocusOutcome::Focused
                                        | FocusOutcome::ExistsUnfocused
                                        | FocusOutcome::Unknown => {
                                            eprintln!(
                                                "{}",
                                                tr("Horizon Launcher is already open.")
                                            );
                                            std::process::exit(0);
                                        }
                                        FocusOutcome::NoWindow => {}
                                    }
                                    if !claim_deadline_open(
                                        &registry_path,
                                        current,
                                        &seen_at_wait_start,
                                        &probe_window,
                                    ) {
                                        eprintln!("{}", tr("Horizon Launcher is already open."));
                                        std::process::exit(0);
                                    }
                                    // No window after a full shutdown's grace: open
                                    // ours rather than leave none; the watcher
                                    // registers us with the lock when the stuck
                                    // holder finally exits.
                                    watch_for_launcher_lock(lock_path.clone());
                                    break;
                                }
                            }
                            LauncherLock::Free => break,
                        }
                    }
                }
            }
            #[cfg(windows)]
            SecondLaunch::AskFirst => {
                if !warn_open_another() {
                    let _ = focus_open_launcher(focus_pid);
                    eprintln!("{}", tr("Horizon Launcher is already open."));
                    std::process::exit(0);
                }
                watch_for_launcher_lock(lock_path);
            }
            #[cfg(not(windows))]
            SecondLaunch::AskFirst => {
                // No dialog here: warn_open_another's false is the platform, not
                // a user's No, so it must not end the launch while a closing
                // holder's lock is about to free. Focus (or notify) once for the
                // response, then wait bounded for the lock: open ours when it
                // frees, and only a holder still holding at the deadline ends
                // this launch as already-open.
                drop(lock);
                let mut tried = focus_pid;
                match focus_open_launcher(focus_pid) {
                    FocusOutcome::Focused | FocusOutcome::ExistsUnfocused => {
                        eprintln!("{}", tr("Horizon Launcher is already open."));
                        std::process::exit(0);
                    }
                    FocusOutcome::NoWindow | FocusOutcome::Unknown => {}
                }
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(35);
                let mut opened = false;
                loop {
                    std::thread::sleep(std::time::Duration::from_millis(250));
                    match take_launcher_lock(&lock_path) {
                        LauncherLock::Held(file) => {
                            if let Some(other) = other_live_launcher_pid(&registry_path) {
                                if Some(other) != tried {
                                    tried = Some(other);
                                    match focus_open_launcher(Some(other)) {
                                        FocusOutcome::Focused | FocusOutcome::ExistsUnfocused => {
                                            eprintln!(
                                                "{}",
                                                tr("Horizon Launcher is already open.")
                                            );
                                            std::process::exit(0);
                                        }
                                        FocusOutcome::NoWindow | FocusOutcome::Unknown => {}
                                    }
                                }
                                if std::time::Instant::now() >= deadline {
                                    eprintln!("{}", tr("Horizon Launcher is already open."));
                                    std::process::exit(0);
                                }
                            } else {
                                launcher_lock = Some(file);
                                opened = true;
                                break;
                            }
                        }
                        LauncherLock::AlreadyOpen(current) => {
                            if current != tried {
                                tried = current;
                                match focus_open_launcher(current) {
                                    FocusOutcome::Focused | FocusOutcome::ExistsUnfocused => {
                                        eprintln!("{}", tr("Horizon Launcher is already open."));
                                        std::process::exit(0);
                                    }
                                    FocusOutcome::NoWindow | FocusOutcome::Unknown => {}
                                }
                            }
                            if std::time::Instant::now() >= deadline {
                                eprintln!("{}", tr("Horizon Launcher is already open."));
                                std::process::exit(0);
                            }
                        }
                        LauncherLock::Free => break,
                    }
                }
                if !opened {
                    watch_for_launcher_lock(lock_path);
                }
            }
        }
        register_launcher_pid(&registry_path);
        // No subcommand, even with global flags: this is a desktop launch. CLI operations
        // opt in separately so reading the log never appends to it.
        horizon_launcher::launcher_log::start();
        horizon_launcher::launcher_log::info("Opening the launcher window");
        horizon_launcher::held_update::finish_started();
    }
    // Steam's Game Mode: a scale for its screen, not the one gamescope's made-up monitor size
    // gives. After the CLI/compiler-wrapper exits above, so those non-GUI invocations never
    // probe X11, and still before GPUI reads the environment.
    crate::gamescope::set_scale();
    // The GPU's texture limit, which caps the pictures made from disk (`picture_cache`).
    horizon_launcher::pictures::probe_gpu_limit();
    gpui_platform::application()
        .with_assets(blocks::Assets)
        // `move`: the closure owns `setup_window`; `run` wants it to outlive this frame.
        .run(move |cx: &mut App| {
            add_fonts(cx);
            cx.bind_keys(key_bindings());
            cx.on_action(|_: &Quit, cx| shut_down(cx));
            // The key press is being handled inside the window, so the window can only be
            // removed once that update has finished.
            cx.on_action(|_: &CloseWindow, cx| {
                cx.defer(|cx| {
                    for window in cx.windows() {
                        let _ = window.update(cx, |_, window, _| window.remove_window());
                    }
                })
            });
            cx.set_menus(menus());
            // The setup exe (and `horizon-launcher.exe uninstall`) opens its own window instead.
            #[cfg(windows)]
            if let Some(mode) = setup_window {
                setup_page::open(mode, cx);
                return;
            }
            #[cfg(not(windows))]
            let _ = setup_window;
            // On a gamescope screen the window fits what its scale leaves (gamescope.rs);
            // elsewhere these are the sizes it always opened at.
            let (window, least) = crate::gamescope::window_sizes();
            let bounds = Bounds::centered(None, size(px(window.0), px(window.1)), cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(least.0), px(least.1))),
                    titlebar: Some(titlebar::options()),
                    #[cfg(target_os = "linux")]
                    window_decorations: Some(gpui::WindowDecorations::Client),
                    app_id: Some("horizon-launcher".into()),
                    // GPUI draws a window without focus at most every 33 ms to save energy. A
                    // benchmark's window often starts without it (KDE keeps focus from windows
                    // a background process opens), and it measures drawing, not that limit.
                    inactive_frame_interval: if perf::Bench::wanted() {
                        None
                    } else {
                        WindowOptions::default().inactive_frame_interval
                    },
                    ..Default::default()
                },
                |window, cx| cx.new(|cx| crate::window_root::Shell::new(window, cx)),
            )
            .expect("window");
            cx.on_window_closed(|cx, _| shut_down(cx)).detach();
            cx.activate(true);
        });
    drop(launcher_lock);
}

#[cfg(test)]
mod tests {
    use super::after_first_frame;
    use gpui::{AppContext, TestAppContext};

    #[gpui::test]
    fn cleanup_waits_until_after_the_first_platform_frame(cx: &mut TestAppContext) {
        let scratch = tempfile::tempdir().unwrap();
        let retired = scratch.path().join("retired-launcher");
        std::fs::write(&retired, b"old launcher").unwrap();
        let cleanup_target = retired.clone();
        let window = cx.add_window(move |window, _| {
            after_first_frame(window, move || {
                std::fs::remove_file(cleanup_target).unwrap();
            });
            gpui::EmptyView
        });
        cx.run_until_parked();
        assert!(retired.exists(), "opening the window must not run cleanup");

        // Test windows have no platform frame loop; deliver each batch of frame callbacks by hand.
        let next_frame = |cx: &mut TestAppContext| {
            cx.update_window(window.into(), |_, window, cx| {
                window.simulate_next_frame(cx);
            })
            .unwrap();
            cx.run_until_parked();
        };
        next_frame(cx);
        assert!(retired.exists(), "the first frame must precede cleanup");

        next_frame(cx);
        assert!(!retired.exists(), "cleanup must run after the first frame");

        // Later frames must leave newly created files alone: startup cleanup only runs once.
        std::fs::write(&retired, b"keep").unwrap();
        next_frame(cx);
        assert_eq!(std::fs::read(&retired).unwrap(), b"keep");
    }

    #[test]
    fn a_second_launch_follows_the_multiple_windows_choice() {
        use super::{second_launch, MultipleLaunchers, SecondLaunch};
        assert_eq!(
            second_launch(MultipleLaunchers::Allow, true),
            SecondLaunch::Open
        );
        assert_eq!(
            second_launch(MultipleLaunchers::Single, true),
            SecondLaunch::FocusOpenWindow
        );
        assert_eq!(
            second_launch(MultipleLaunchers::Warn, true),
            SecondLaunch::AskFirst
        );
        assert_eq!(
            second_launch(MultipleLaunchers::Single, false),
            SecondLaunch::Open
        );
        assert_eq!(
            second_launch(MultipleLaunchers::Warn, false),
            SecondLaunch::Open
        );
    }

    /// A second launch is another process, so the holder is one too: this test spawns
    /// itself holding the lock (the `preparer_tree` pattern). It must: on Windows a
    /// second handle in this process takes the lock again (locks are per-process
    /// there), so only a real second process contends, as a real second launch does.
    #[test]
    #[ignore = "daily"]
    fn the_launcher_lock_tells_a_second_launch_who_holds_it() {
        use super::LauncherLock;
        if let Ok(path) = std::env::var("HORIZON_LAUNCHER_LOCK_HOLDER") {
            // The spawned holder: take the lock (recording this process's pid beside
            // it), then hold it until the parent launch kills this process.
            match super::take_launcher_lock(std::path::Path::new(&path)) {
                LauncherLock::Held(_) => {
                    std::thread::sleep(std::time::Duration::from_secs(120));
                }
                _ => panic!("the holder launch takes the lock"),
            }
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let lock = dir.path().join("launcher.lock");
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--include-ignored",
                "--exact",
                "startup::tests::the_launcher_lock_tells_a_second_launch_who_holds_it",
                "--nocapture",
            ])
            .env("HORIZON_LAUNCHER_LOCK_HOLDER", &lock)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let holder = child.id();
        // Wait until the holder records its pid beside the lock (it writes only while
        // holding it), so the take below is a genuine second launch, not a race.
        let pid_file = lock.with_extension("pid");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        loop {
            let recorded = std::fs::read_to_string(&pid_file)
                .ok()
                .and_then(|text| text.trim().parse::<u32>().ok());
            if recorded == Some(holder) {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "holder never took the lock"
            );
            assert!(
                child.try_wait().unwrap().is_none(),
                "holder exited before taking the lock"
            );
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        match super::take_launcher_lock(&lock) {
            LauncherLock::AlreadyOpen(Some(pid)) => assert_eq!(pid, holder),
            _ => panic!("a second launch learns the holder is open"),
        }
        child.kill().unwrap();
        let _ = child.wait();
        // Free again once the holder process is gone: poll briefly, its exit is async.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        loop {
            match super::take_launcher_lock(&lock) {
                LauncherLock::Held(_) => break,
                _ => {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "lock stayed taken after the holder died"
                    );
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
            }
        }
    }

    /// Deadline claims, with the window probe controlled so the test does not
    /// depend on desktop probe tools existing (a tool-less Linux host would
    /// otherwise turn NoWindow into Unknown and flip the outcome): the holder
    /// child registers a real validated entry, then scripted probes cover each
    /// claim state — Unknown refuses, a replacement holder (in `except`, but
    /// registered after the snapshot) whose window appears during the grace
    /// refuses, the original holder (in the snapshot, in `except`) is skipped
    /// at once, and a registration whose window never appears releases after
    /// the grace. The simultaneous check-and-register case is covered by the
    /// claim lock plus live two-launch testing.
    #[test]
    #[ignore = "daily"]
    fn deadline_claims_track_pending_replacement_and_closed_windows() {
        use super::{
            claim_deadline_open, register_launcher_pid, validated_registry_pids, FocusOutcome,
        };
        use std::collections::HashSet;
        if let Ok(path) = std::env::var("HORIZON_LAUNCHER_CLAIM_HOLDER") {
            register_launcher_pid(std::path::Path::new(&path));
            std::thread::sleep(std::time::Duration::from_secs(120));
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let registry = dir.path().join("launcher.pids");
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--include-ignored",
                "--exact",
                "startup::tests::deadline_claims_track_pending_replacement_and_closed_windows",
                "--nocapture",
            ])
            .env("HORIZON_LAUNCHER_CLAIM_HOLDER", &registry)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let holder = child.id();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        loop {
            if validated_registry_pids(&registry).contains(&holder) {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "holder never registered"
            );
            assert!(
                child.try_wait().unwrap().is_none(),
                "holder exited before registering"
            );
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        let snapshot_before_first_claim = HashSet::new();
        let ours = std::process::id();
        // Unknown probe: production keeps Unknown as "window may exist", so the
        // claim refuses without registering and without waiting out a grace.
        let unknown = |_: u32| FocusOutcome::Unknown;
        assert!(
            !claim_deadline_open(&registry, None, &snapshot_before_first_claim, &unknown),
            "an unknown window state must refuse the claim"
        );
        assert!(!validated_registry_pids(&registry).contains(&ours));
        // Replacement holder: the holder sits in `except` (it now holds the main
        // lock) but registered after the snapshot, with its window still
        // pending when first probed and open by the third probe. The claim
        // must count it through the grace and refuse.
        let calls = std::cell::Cell::new(0);
        let appearing = |pid: u32| {
            if pid == holder {
                let n = calls.get();
                calls.set(n + 1);
                if n >= 2 {
                    FocusOutcome::ExistsUnfocused
                } else {
                    FocusOutcome::NoWindow
                }
            } else {
                FocusOutcome::NoWindow
            }
        };
        assert!(
            !claim_deadline_open(
                &registry,
                Some(holder),
                &snapshot_before_first_claim,
                &appearing
            ),
            "a replacement holder whose window appears during the grace keeps the claim"
        );
        assert!(!validated_registry_pids(&registry).contains(&ours));
        // Original holder: registered before the wait and passed as `except` is
        // skipped (callers probe it separately), so the claim opens at once.
        let mut snapshot_with_holder = HashSet::new();
        snapshot_with_holder.insert(holder);
        let no_window = |_: u32| FocusOutcome::NoWindow;
        let fast_start = std::time::Instant::now();
        assert!(
            claim_deadline_open(&registry, Some(holder), &snapshot_with_holder, &no_window),
            "the original holder in the snapshot does not block the claim"
        );
        assert!(
            fast_start.elapsed() < std::time::Duration::from_secs(4),
            "skipping the original holder must not wait out the grace"
        );
        assert!(validated_registry_pids(&registry).contains(&ours));
        // Closed claim: a post-snapshot registration whose window never appears
        // releases after the grace; the claim opens (we are already registered
        // from the case above, which the claim re-check excludes as ours).
        let grace_start = std::time::Instant::now();
        assert!(
            claim_deadline_open(&registry, None, &snapshot_before_first_claim, &no_window),
            "a registration whose window never appears releases after the pending grace"
        );
        assert!(
            grace_start.elapsed() >= std::time::Duration::from_millis(4500),
            "the claim waited out the pending grace before releasing"
        );
        child.kill().unwrap();
        let _ = child.wait();
    }
}
