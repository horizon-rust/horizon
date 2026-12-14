use super::*;
use crate::game::input_trace::InputOrigin;
use mod_api::{
    ClientHost, Flow, Hooks, ModEntry, ScreenMouseDraggedPreEvent, ScreenMouseMovedPreEvent,
    ScreenPointerMotionEvent,
};
use mod_platform::testing::with_mods;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use winit::dpi::PhysicalPosition;
use winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};
use winit::event_loop::ControlFlow;

const PROBE: &str = "grab_probe";
const OTHER: &str = "grab_other";

#[derive(Clone, Default)]
struct Probe {
    events: Arc<Mutex<Vec<String>>>,
    cancel_move: Arc<AtomicBool>,
}

impl Probe {
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.events.lock().unwrap())
    }
}

#[mod_api::__subscriptions]
impl Hooks for Probe {
    fn screen_mouse_moved_pre(
        &self,
        _host: &dyn ClientHost,
        event: &mut ScreenMouseMovedPreEvent<'_>,
    ) -> Flow {
        self.events.lock().unwrap().push(format!(
            "move {} [{:.1},{:.1}]->[{:.1},{:.1}]",
            event.screen.id,
            event.delta[0],
            event.delta[1],
            event.screen.mouse[0],
            event.screen.mouse[1],
        ));
        if self.cancel_move.load(Ordering::Relaxed) {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }
    fn screen_mouse_dragged_pre(
        &self,
        _host: &dyn ClientHost,
        event: &mut ScreenMouseDraggedPreEvent<'_>,
    ) -> Flow {
        self.events.lock().unwrap().push(format!(
            "drag {} {} [{:.1},{:.1}]",
            event.screen.id, event.button, event.delta[0], event.delta[1],
        ));
        Flow::Continue
    }
    fn screen_pointer_motion(
        &self,
        _host: &dyn ClientHost,
        event: &mut ScreenPointerMotionEvent<'_>,
    ) {
        self.events.lock().unwrap().push(format!(
            "motion {} [{:.2},{:.2}]",
            event.screen.id, event.delta[0], event.delta[1],
        ));
    }
}

struct Idle;
#[mod_api::__subscriptions]
impl Hooks for Idle {}

struct NoEventLoop;
impl crate::game::event_loop::EventLoopCtl for NoEventLoop {
    fn exit(&self) {}
    fn set_control_flow(&self, _: ControlFlow) {}
}

fn with_mod_screen_game(
    mods: mod_api::Mods,
    test: impl FnOnce(&mut Game<'_>, winit::window::WindowId),
) {
    let mut builder = winit::event_loop::EventLoop::builder();
    #[cfg(target_os = "linux")]
    {
        use winit::platform::x11::EventLoopBuilderExtX11;
        builder.with_x11().with_any_thread(true);
    }
    #[cfg(target_os = "windows")]
    {
        use winit::platform::windows::EventLoopBuilderExtWindows;
        builder.with_any_thread(true);
    }
    let event_loop = builder.build().unwrap();
    #[allow(deprecated)]
    let window = Arc::new(
        event_loop
            .create_window(
                winit::window::Window::default_attributes()
                    .with_visible(false)
                    .with_inner_size(winit::dpi::PhysicalSize::new(320, 240)),
            )
            .unwrap(),
    );
    let id = window.id();
    with_mods(mods, || {
        crate::game::native_entity_refs::tests::with_client_game(|game| {
            game.options.offscreen = true;
            game.focused = true;
            game.window = Some(window.clone());
            game.renderer = Some(game.new_renderer(window.clone()).unwrap());
            game.title = None;
            game.player = Some(
                horizon_client::motion::PlayerMotion::new(
                    game.motion,
                    horizon_core::geometry::Vec3::ZERO,
                )
                .unwrap(),
            );
            test(game, id);
        });
    });
}

fn as_mod<R>(id: &'static str, f: impl FnOnce() -> R) -> R {
    let _guard = mod_api::__private::enter(id, "screen_pointer_grab_tests");
    f()
}

#[test]
fn mod_screen_pointer_tracks_grab_motion_and_screen_change() {
    let mut pointer = ModScreenPointer::default();
    assert!(!pointer.is_grabbed());
    assert!(!pointer.wants_refocus_regrab());
    pointer.moved(5.0, -3.0);
    assert_eq!(pointer.motion(), [0.0, 0.0]);

    // Scoped grab (`set_pointer_grab`): does not request refocus regrab.
    pointer.set_grab(true, false);
    assert!(pointer.is_grabbed());
    assert!(!pointer.wants_refocus_regrab());
    assert!(!refocus_regrabs(
        true,
        Screen::Mod,
        pointer.wants_refocus_regrab()
    ));
    pointer.moved(12.5, -7.25);
    assert_eq!(pointer.motion(), [12.5, -7.25]);

    // Changing screen clears the grab; entering Screen::Mod resets motion.
    pointer.screen_changed(Screen::Paused);
    assert!(!pointer.is_grabbed());
    pointer.screen_changed(Screen::Mod);
    assert_eq!(pointer.motion(), [0.0, 0.0]);

    // Legacy `mod_screen_grab_pointer` still asks to regrab on refocus.
    pointer.set_grab(true, true);
    assert!(pointer.wants_refocus_regrab());
    assert!(refocus_regrabs(
        true,
        Screen::Mod,
        pointer.wants_refocus_regrab()
    ));
    assert!(refocus_regrabs(true, Screen::Playing, false));
}

#[test]
#[ignore = "daily"]
fn hover_moves_fire_before_drag_and_a_screen_grab_ends_with_the_screen() {
    let name = "game::native_hooks::base::screen_pointer_grab_tests::hover_moves_fire_before_drag_and_a_screen_grab_ends_with_the_screen";
    if crate::game::native_entity_refs::tests::run_fresh_cases(
        name,
        "HORIZON_SCREEN_POINTER_GRAB_CHILD",
        &["lifecycle"],
    ) {
        return;
    }
    let probe = Probe::default();
    let mods: mod_api::Mods = vec![ModEntry::new(PROBE, Box::new(probe.clone()))].into();
    with_mod_screen_game(mods, |game, id| {
        assert!(game.mod_screen_open(PROBE));
        game.cursor = (10.0, 10.0);
        probe.take();

        // Plain hover move: fires `screen_mouse_moved_pre` with delta, not drag.
        let scale = Game::gui_metrics([320, 240], game.settings.gui_scale_inputs()).scale;
        let move_to = |game: &mut Game<'_>, x: f32, y: f32| {
            game.handle_window_event(
                &NoEventLoop,
                id,
                WindowEvent::CursorMoved {
                    device_id: DeviceId::dummy(),
                    position: PhysicalPosition::new(f64::from(x * scale), f64::from(y * scale)),
                },
                InputOrigin::User,
            );
        };
        move_to(game, 25.0, 18.0);
        assert_eq!(game.cursor, (25.0, 18.0));
        assert_eq!(probe.take(), ["move mod [15.0,8.0]->[25.0,18.0]"]);

        // Held-button drag: hover fires before drag.
        game.handle_window_event(
            &NoEventLoop,
            id,
            WindowEvent::MouseInput {
                device_id: DeviceId::dummy(),
                state: ElementState::Pressed,
                button: MouseButton::Left,
            },
            InputOrigin::User,
        );
        move_to(game, 30.0, 22.0);
        assert_eq!(
            probe.take(),
            ["move mod [5.0,4.0]->[30.0,22.0]", "drag mod 0 [5.0,4.0]",]
        );

        // Cancelling `screen_mouse_moved_pre` keeps the new cursor and skips drag.
        probe.cancel_move.store(true, Ordering::Relaxed);
        move_to(game, 35.0, 26.0);
        assert_eq!(game.cursor, (35.0, 26.0));
        assert_eq!(probe.take(), ["move mod [5.0,4.0]->[35.0,26.0]"]);
        probe.cancel_move.store(false, Ordering::Relaxed);

        // Scoped pointer grab: succeeds for the owning mod.
        assert!(as_mod(PROBE, || game.set_pointer_grab(true)));
        assert!(!as_mod(PROBE, || game.pointer_grabbed()));
        game.sync_screen_pointer_grab();
        assert!(as_mod(PROBE, || game.pointer_grabbed()));
        assert!(as_mod(PROBE, || game.set_pointer_grab(false)));
        assert!(as_mod(PROBE, || game.set_pointer_grab(true)));
        game.sync_screen_pointer_grab();
        assert!(game.captured);

        // Confined CursorMoved while grabbed is ignored (no cursor change, no hover/drag).
        let locked_cursor = game.cursor;
        move_to(game, 50.0, 50.0);
        assert_eq!(game.cursor, locked_cursor);
        assert!(probe.take().is_empty());

        // Raw relative motion reaches `screen_pointer_motion` without turning the camera.
        let (yaw, pitch) = (game.yaw, game.pitch);
        assert!(game.grabbed_pointer_motion(12.5, -7.25));
        assert_eq!(probe.take(), ["motion mod [12.50,-7.25]"]);
        assert_eq!(game.mod_screen_mouse_motion(PROBE), Some([12.5, -7.25]));
        assert_eq!((game.yaw, game.pitch), (yaw, pitch));

        // Focus loss must also release capture when control keeps world input active.
        let socket = std::env::temp_dir().join(format!("pointer-{}", std::process::id()));
        game.control = Some(horizon_client::control::Server::start(&socket).unwrap());
        game.handle_window_event(
            &NoEventLoop,
            id,
            WindowEvent::Focused(false),
            InputOrigin::User,
        );
        assert!(!as_mod(PROBE, || game.pointer_grabbed()));
        assert!(!game.captured);
        game.handle_window_event(
            &NoEventLoop,
            id,
            WindowEvent::Focused(true),
            InputOrigin::User,
        );
        assert!(!as_mod(PROBE, || game.pointer_grabbed()));
        assert!(!game.captured);

        game.control = None;

        // Screen change clears the grab automatically.
        assert!(as_mod(PROBE, || game.set_pointer_grab(true)));
        game.sync_screen_pointer_grab();
        assert!(game.captured);
        game.set_screen(Screen::Paused);
        assert!(!as_mod(PROBE, || game.pointer_grabbed()));
        assert!(!game.captured);

        // Closing back to the world clears the screen grab without fighting world capture.
        game.set_screen(Screen::Playing);
        assert!(game.mod_screen_open(PROBE));
        assert!(as_mod(PROBE, || game.set_pointer_grab(true)));
        game.sync_screen_pointer_grab();
        game.close_mod_screen();
        assert_eq!(game.screen, Screen::Playing);
        assert!(!as_mod(PROBE, || game.pointer_grabbed()));
        assert!(game.captured, "world pointer capture stays active");

        // Mod unload / disable releases the grab automatically.
        assert!(game.mod_screen_open(PROBE));
        assert!(as_mod(PROBE, || game.set_pointer_grab(true)));
        game.sync_screen_pointer_grab();
        assert!(game.captured);
        assert!(mod_api::__private::set_mod_enabled(PROBE, false));
        assert!(!as_mod(PROBE, || game.pointer_grabbed()));
        game.sync_screen_pointer_grab();
        assert!(!game.captured);
    });
}

#[test]
#[ignore = "daily"]
fn a_pointer_grab_is_refused_on_another_mods_screen() {
    let name = "game::native_hooks::base::screen_pointer_grab_tests::a_pointer_grab_is_refused_on_another_mods_screen";
    if crate::game::native_entity_refs::tests::run_fresh_cases(
        name,
        "HORIZON_SCREEN_POINTER_GRAB_OTHER_CHILD",
        &["other"],
    ) {
        return;
    }
    let mods: mod_api::Mods = vec![
        ModEntry::new(PROBE, Box::new(Idle)),
        ModEntry::new(OTHER, Box::new(Idle)),
    ]
    .into();
    with_mod_screen_game(mods, |game, _| {
        assert!(game.mod_screen_open(PROBE));
        assert!(as_mod(PROBE, || game.set_pointer_grab(true)));
        game.sync_screen_pointer_grab();
        assert!(!as_mod(OTHER, || game.set_pointer_grab(true)));
        assert!(!as_mod(OTHER, || game.set_pointer_grab(false)));
        assert!(!as_mod(OTHER, || game.pointer_grabbed()));
        assert!(as_mod(PROBE, || game.pointer_grabbed()));
        assert!(game.captured);
    });
}

#[test]
#[ignore = "daily"]
fn a_pointer_grab_is_refused_with_no_screen_open() {
    let name = "game::native_hooks::base::screen_pointer_grab_tests::a_pointer_grab_is_refused_with_no_screen_open";
    if crate::game::native_entity_refs::tests::run_fresh_cases(
        name,
        "HORIZON_SCREEN_POINTER_GRAB_NONE_CHILD",
        &["none"],
    ) {
        return;
    }
    let mods: mod_api::Mods = vec![ModEntry::new(PROBE, Box::new(Idle))].into();
    with_mod_screen_game(mods, |game, _| {
        game.screen = Screen::Playing;
        assert!(!as_mod(PROBE, || game.set_pointer_grab(true)));
        assert!(!as_mod(PROBE, || game.set_pointer_grab(false)));
        assert!(!as_mod(PROBE, || game.pointer_grabbed()));
    });
}

#[test]
#[ignore = "daily"]
fn a_pointer_grab_is_refused_while_the_window_is_unfocused() {
    let name = "game::native_hooks::base::screen_pointer_grab_tests::a_pointer_grab_is_refused_while_the_window_is_unfocused";
    if crate::game::native_entity_refs::tests::run_fresh_cases(
        name,
        "HORIZON_SCREEN_POINTER_GRAB_UNFOCUSED_CHILD",
        &["unfocused"],
    ) {
        return;
    }
    let mods: mod_api::Mods = vec![ModEntry::new(PROBE, Box::new(Idle))].into();
    with_mod_screen_game(mods, |game, _| {
        assert!(game.mod_screen_open(PROBE));
        game.focused = false;
        assert!(!as_mod(PROBE, || game.set_pointer_grab(true)));
        assert!(!as_mod(PROBE, || game.pointer_grabbed()));
        game.sync_screen_pointer_grab();
        assert!(!game.captured);
    });
}
