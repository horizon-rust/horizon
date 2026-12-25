//! Client control, input and capture state.

use super::*;

#[derive(Default)]
pub(super) struct PendingPrompts {
    /// The link a chat click or client mod asks to open (`ConfirmLinkScreen`).
    pub(super) link: Option<String>,
    /// A link queued by `ClientHost::open_url` from a read-only hook, opened as
    /// `link` as soon as `&mut self` is available.
    pub(super) mod_link: std::cell::RefCell<Option<String>>,
    /// A command the player didn't type, waiting for their answer
    /// (game/network/remote_chat.rs).
    pub(super) command: Option<remote_chat::CommandPrompt>,
    /// A server's Code of Conduct to accept (game/interface/code_of_conduct.rs).
    pub(super) code_of_conduct: Option<code_of_conduct::Prompt>,
}

#[derive(Default)]
pub(super) struct InventoryClicks {
    /// A quick craft drag over inventory slots: (button, game slots so far).
    pub(super) drag: Option<(i32, Vec<usize>)>,
    /// `AbstractContainerScreen`'s quick craft and skip-release state.
    pub(super) clicks: horizon_client::container_screen::Clicks,
    /// The Mouse Tweaks extra's drag and wheel (`tweaks`).
    /// The wheel and hovered slot of `BundleMouseActions`.
    pub(super) bundle_mouse: bundles::BundleMouse,
    /// The last inventory click, for the double click that gathers a stack.
    pub(super) last: Option<(std::time::Instant, Option<usize>, bool)>,
    /// The pending double click (`doubleclick`): its release gathers or
    /// quick-moves (`mouseReleased`).
    pub(super) double_click: bool,
    /// `lastQuickMoved`: what the last Shift click moved, which a Shift
    /// double click moves every stack of.
    pub(super) last_quick_moved: Option<ItemStack>,
    /// The slot and tick of a shift-click the mods declined, so one physical click asks `menu_quick_move` once.
    pub(super) mod_quick_move_declined: Option<(usize, u64)>,
}

#[derive(Default)]
pub(super) struct PhysicalInput {
    // Physical input is separate from remapped and toggled movement keys.
    pub(super) keys: HashSet<KeyCode>,
    /// Keys whose first press a mod cancelled (`key_mapping_pre`): their repeats are never held.
    pub(super) rejected_keys: HashSet<KeyCode>,
    pub(super) buttons: HashSet<MouseButton>,
    /// Buttons as the window reported them, before Ctrl-click right-click
    /// emulation swaps Left for Right: what the physical-input queries read,
    /// so a held Ctrl+Left reports Left (a cancelled press keeps its entry
    /// until its release, unlike `buttons`).
    pub(super) raw_buttons: HashSet<MouseButton>,
    pub(super) agent_mouse_holds: [bool; 2],
    pub(super) drag_button: Option<MouseButton>,
    /// Control + left click as a right click (macOS).
    pub(super) right_click_emulation: horizon_client_input::mouse::RightClickEmulation,
    /// Hotbar slot whose current `key.use` hold was consumed by a block, entity, or
    /// non-shield item interaction, suppressing the Legacy 1.8.9 sword-blocking pose
    /// until `key.use` is released, a new press starts, the slot changes, or play ends.
    pub(super) legacy_block_suppressed: Option<usize>,
}

#[derive(Default)]
pub(super) struct PointerGrab {
    pub(super) captured: bool,
    /// Native grab mode used by winit. Linux window managers can drop the
    /// grab without a focus event, leaving `captured` true but stale.
    pub(super) mode: Option<CursorGrabMode>,
    /// The window held the pointer when it lost focus: the system lets a
    /// grabbed pointer go with the focus, and a window that comes back still
    /// wanting it takes it again (`MouseHandler.grabMouse`, whose grab
    /// outlives the window's focus).
    pub(super) regrab_on_refocus: bool,
    /// The `mouse_grab_pre` hook is firing for a grab in progress: a listener
    /// that asks for the grab again does not fire it a second time.
    pub(super) hook_active: bool,
    /// Where a mod's screen hook moves the pointer next (`set_pointer`), in GUI pixels.
    pub(super) request: std::cell::Cell<Option<(f32, f32)>>,
}

#[derive(Default)]
pub(super) struct SplitView {
    /// Offscreen rendering into a visible splitscreen window still accepts native input.
    pub(super) window: bool,
    /// This view's corner in its shared window; cursor warps include the offset.
    pub(super) origin: [u32; 2],
    /// Splitscreen: what it draws over this player's view (its badge, questions, notices).
    pub(super) hud: split::Hud,
    /// Splitscreen: this player's own Microsoft account session (one of the launcher's other
    /// accounts), in place of the process's (P1's) for its connections and skin.
    pub(super) auth: Option<std::sync::Arc<horizon_client::auth::AuthSession>>,
    /// The visible window of a game an agent started, until a person clicks into it: its
    /// pointer grab stays inside the game as `--offscreen`'s does, so the person's pointer is
    /// never taken, hidden or moved, and their keys and mouse don't reach the game.
    pub(super) unclaimed_window: bool,
    /// The modifiers the person last held at it, applied at the claim (`held_modifiers`).
    pub(super) unclaimed_modifiers: Option<winit::event::Modifiers>,
}

pub(super) struct FrameCounters {
    pub(super) fps: f32,
    pub(super) sample_frames: u64,
    pub(super) sample_at: Instant,
    pub(super) frame_stats: horizon_client::control::FrameStats,
    /// This thread's and all threads' allocation counts at the last rendered frame.
    pub(super) alloc_mark: Option<(
        horizon_threads::alloc_count::Counts,
        horizon_threads::alloc_count::Counts,
    )>,
    /// This play session's frame and tick times, for opt-in performance statistics.
    pub(super) perf: horizon_client::telemetry::Session,
    /// `Minecraft.gpuUtilization`: the last timed frame's GPU time over its
    /// CPU time, in percent.
    pub(super) gpu_utilization: f64,
}

impl FrameCounters {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            fps: 0.0,
            sample_frames: 0,
            sample_at: now,
            frame_stats: Default::default(),
            alloc_mark: None,
            perf: Default::default(),
            gpu_utilization: 0.0,
        }
    }
}

#[derive(Default)]
pub(super) struct FrameCapture {
    /// Control replies waiting for a rendered frame or a benchmark deadline.
    pub(super) screenshot: Option<pending_screenshot::Pending>,
    /// `screenshot-sequence` while it runs.
    pub(super) screenshot_sequence: Option<screenshot_sequence::Sequence>,
    /// `panorama`: the capture whose faces the renderer is drawing, those being written, and the
    /// tickets mods ask about (`runtime/panorama.rs`).
    pub(super) panorama: Option<panorama::Capture>,
    pub(super) panorama_writing: Vec<panorama::Writing>,
    pub(super) panorama_tickets: panorama::Tickets,
    /// `render-capture DIR`: replied once the renderer wrote the scene.
    pub(super) render: Option<std::sync::mpsc::Sender<String>>,
}

#[derive(Default)]
pub(super) struct NativeScreen {
    /// The stock screen a mod screen replaced or covers, or `None` over the world.
    pub(super) replaced: Option<ReplacedScreen>,
    /// The mod whose own screen is open (`Screen::Mod`).
    pub(super) screen: Option<String>,
    /// The server menu `(window_id, generation)` a mod's sub-screen opened over
    /// (`mod_screen_open_over_menu`), so closing the sub-screen returns to its
    /// container screen without closing the menu.
    pub(super) menu: Option<(i32, u64)>,
    /// The menu that screen was over when the server closed it, detached
    /// for its reads and title until the screen is removed
    /// (`remote::DetachedMenu`).
    pub(super) detached_menu: Option<remote::DetachedMenu>,
    /// The pointer grab a mod asked for on its own screen, and the motion since.
    pub(super) pointer: native_hooks::ModScreenPointer,
}
