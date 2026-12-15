"""Run actual drag tracking, dispatch and cursor update with a fake mod."""
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from native_hook_sources import native_hook_sources

from test_world_input_capture import method

ROOT = Path(__file__).resolve().parents[1]


class ScreenMouseDraggedHookTests(unittest.TestCase):
    @unittest.skipUnless(shutil.which("rustc"), "requires Rust")
    def test_drag_lifecycle_delta_and_cancelled_cursor(self):
        source = (ROOT / "crates/horizon-client/src/game.rs").read_text(encoding="utf-8")
        hooks = native_hook_sources()
        hooks = hooks.replace("pub(super) fn", "fn").replace("super::glfw_", "glfw_")
        track = method(hooks, "track_drag_button")
        moved = method(hooks, "screen_mouse_moved")
        dispatch = method(hooks, "screen_mouse_dragged")
        start = source.index("                        let previous = self.cursor;", source.index("WindowEvent::CursorMoved { position"))
        cursor_end = source.index("                        if self.dialog_open()", start)
        cursor = source[start:cursor_end]
        start = source.index("        if let WindowEvent::Focused(false)")
        focus = source[start:source.index("        if let WindowEvent::ModifiersChanged", start)]
        fixture = r"""
use std::{cell::RefCell, collections::HashSet};
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)] enum MouseButton { Left, Right }
mod mod_api {
    pub enum HookId { ScreenMouseMovedPre }
    pub mod __private { pub fn listened(_: super::HookId) -> bool { true } }
}
mod winit {
    pub mod keyboard {
        #[derive(Clone, Copy)]
        pub struct ModifiersState(pub u32);
        impl ModifiersState {
            pub fn empty() -> Self { Self(0) }
        }
    }
}
use winit::keyboard::ModifiersState;
mod native_hooks {
    pub enum ScreenMousePost { Drag { button: i32, delta: [f32; 2] } }
    pub enum ScreenMousePre { NotFired, Canceled, Passed(ScreenMousePost) }
}
use native_hooks::{ScreenMousePost, ScreenMousePre};
fn glfw_button(button: MouseButton) -> i32 { match button { MouseButton::Left => 0, MouseButton::Right => 1 } }
fn glfw_modifiers(state: ModifiersState) -> u32 { state.0 }
struct View { mouse: (f32, f32) }
struct Point { x: f64, y: f64 }
struct Batch { scale: f32, width: f32 }
enum WindowEvent { Focused(bool) }
struct Pad { menu: PadMenu }
struct PadMenu { held: [bool; 2] }
struct Game { drag_button: Option<MouseButton>, physical_buttons: HashSet<MouseButton>, physical_keys: HashSet<i32>,
    raw_physical_buttons: HashSet<MouseButton>, pad: Pad,
    cursor: (f32, f32), modifiers: ModifiersState, synthetic: bool, open: bool, grabbed: bool,
    cancel: bool, cancel_move: bool, handled: usize, posts: usize,
    move_calls: RefCell<Vec<([f32; 2], (f32, f32), u32)>>,
    calls: RefCell<Vec<(i32, [f32; 2], (f32, f32))>> }
impl Game {
    fn pad_synthetic_input(&self) -> bool { self.synthetic }
    fn active_editor_overlay(&self) -> Option<()> { None }
    fn studio_mouse_dragged(&mut self, _: f32) -> bool { false }
    fn screen_mouse_hooks_input(&self) -> bool { !self.pad_synthetic_input() }
    fn screen_pointer_grab_active(&self) -> bool { self.grabbed }
    fn container_mouse_input_pre(&mut self, _: &ScreenMousePost) -> bool { false }
    fn screen_view_now(&self) -> Option<View> { self.open.then_some(View { mouse: self.cursor }) }
    fn native_screen_mouse_moved_pre(&self, view: &View, delta: [f32; 2], modifiers: u32, canceled: &mut bool) {
        self.move_calls.borrow_mut().push((delta, view.mouse, modifiers));
        *canceled = self.cancel_move;
    }
    fn native_screen_mouse_dragged_pre(&self, view: &View, button: i32, delta: [f32; 2], modifiers: u32, canceled: &mut bool) {
        assert_eq!(modifiers, 5);
        self.calls.borrow_mut().push((button, delta, view.mouse)); *canceled = self.cancel;
    }
    TRACK
    MOVED
    DISPATCH
    fn pointer(&mut self, position: Point) -> Result<(), ()> {
        let b = Batch { scale: 2.0, width: 640.0 };
        let mut mouse_post = None;
        CURSOR
        self.posts += usize::from(mouse_post.is_some());
        self.handled += 1; Ok(())
    }
    fn focus(&mut self, event: WindowEvent) { FOCUS }
}
#[test]
fn lifecycle_and_cancellation() {
    use MouseButton::{Left, Right};
    for cancel in [false, true] {
        let mut game = Game { drag_button: None, physical_buttons: HashSet::from([Left, Right]),
            raw_physical_buttons: HashSet::from([Left]),
            pad: Pad { menu: PadMenu { held: [false, false] } },
            physical_keys: HashSet::from([10]), cursor: (10.0, 10.0), modifiers: ModifiersState(5), synthetic: false,
            open: true, grabbed: false, cancel, cancel_move: false, handled: 0, posts: 0,
            move_calls: RefCell::new(vec![]), calls: RefCell::new(vec![]) };
        game.track_drag_button(Left, true);
        game.track_drag_button(Right, true);
        game.track_drag_button(Left, false);
        // Any release ends the drag (vanilla clears activeButton): right is still held, no drag.
        assert_eq!(game.drag_button, None);
        game.track_drag_button(Right, true);
        game.pointer(Point { x: 50.0, y: 30.0 }).unwrap();
        game.pointer(Point { x: 54.0, y: 34.0 }).unwrap();
        assert_eq!(game.cursor, (27.0, 17.0));
        assert_eq!(game.handled, if cancel { 0 } else { 2 });
        assert_eq!(game.posts, if cancel { 0 } else { 2 });
        assert_eq!(*game.calls.borrow(), [(1, [15.0, 5.0], (25.0, 15.0)), (1, [2.0, 2.0], (27.0, 17.0))]);
        game.calls.borrow_mut().clear();
        game.pointer(Point { x: 54.0, y: 34.0 }).unwrap();
        game.synthetic = true;
        game.pointer(Point { x: 56.0, y: 36.0 }).unwrap();
        game.synthetic = false; game.open = false;
        game.pointer(Point { x: 58.0, y: 38.0 }).unwrap();
        game.open = true; game.physical_buttons.clear();
        game.pointer(Point { x: 60.0, y: 40.0 }).unwrap();
        assert!(game.calls.borrow().is_empty());
        game.track_drag_button(Right, false);
        assert_eq!(game.drag_button, None);
        game.track_drag_button(Left, true);
        game.physical_buttons.insert(Left);
        game.focus(WindowEvent::Focused(false));
        assert_eq!(game.modifiers.0, 0);
        assert_eq!(game.drag_button, None);
        assert!(game.physical_buttons.is_empty() && game.physical_keys.is_empty());
        assert!(game.raw_physical_buttons.is_empty());
        game.pointer(Point { x: 62.0, y: 42.0 }).unwrap();
        assert!(game.calls.borrow().is_empty());
    }

    // Plain hover moves fire `screen_mouse_moved_pre` with delta; cancelling keeps the new cursor
    // position and skips drag hooks/handlers; grab skips hover moves too.
    let mut game = Game { drag_button: None, physical_buttons: HashSet::new(),
        raw_physical_buttons: HashSet::new(),
        pad: Pad { menu: PadMenu { held: [false, false] } },
        physical_keys: HashSet::new(), cursor: (10.0, 10.0), modifiers: ModifiersState(5), synthetic: false,
        open: true, grabbed: false, cancel: false, cancel_move: false, handled: 0, posts: 0,
        move_calls: RefCell::new(vec![]), calls: RefCell::new(vec![]) };
    game.pointer(Point { x: 30.0, y: 26.0 }).unwrap();
    assert_eq!(game.cursor, (15.0, 13.0));
    assert_eq!(*game.move_calls.borrow(), [([5.0, 3.0], (15.0, 13.0), 5)]);
    assert!(game.calls.borrow().is_empty(), "plain hover must not fire drag");

    game.move_calls.borrow_mut().clear();
    game.track_drag_button(Left, true);
    game.physical_buttons.insert(Left);
    game.cancel_move = true;
    game.pointer(Point { x: 40.0, y: 36.0 }).unwrap();
    assert_eq!(game.cursor, (20.0, 18.0), "canceled hover move keeps new cursor position");
    assert_eq!(*game.move_calls.borrow(), [([5.0, 5.0], (20.0, 18.0), 5)]);
    assert!(game.calls.borrow().is_empty(), "canceled hover move skips drag hook");
    assert_eq!(game.handled, 1, "canceled hover move skips drag handlers");

    game.move_calls.borrow_mut().clear();
    game.cancel_move = false;
    game.grabbed = true;
    game.pointer(Point { x: 44.0, y: 40.0 }).unwrap();
    assert!(game.move_calls.borrow().is_empty(), "grabbed screen skips hover move");
}
""".replace("TRACK", track).replace("MOVED", moved).replace("DISPATCH", dispatch).replace("CURSOR", cursor).replace("FOCUS", focus)
        with tempfile.TemporaryDirectory() as folder:
            src, exe = Path(folder) / "drag.rs", Path(folder) / "drag.exe"
            src.write_text(fixture, encoding="utf-8")
            subprocess.run(["rustc", "--edition=2024", "--test", str(src), "-o", str(exe)], check=True)
            subprocess.run([str(exe)], check=True)
