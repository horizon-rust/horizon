//! Settings → Touch controls, for a phone (docs/android.md): how a finger plays, and an editor
//! that lays the game's buttons out on a screen shaped like the phone's. They write the game's
//! own `horizon-touch.json` (horizon-client-render, touch/layout.rs, whose names, places and rules
//! these are). The app keeps one for every instance, and puts it where the game reads it.

use super::*;
use crate::glass_ui::{self as ui, white};
use crate::widgets::{button, finger_drags, switch, Kind};
use gpui::{canvas, relative, MouseButton, MouseMoveEvent, MouseUpEvent};
use horizon_theme::glass::{ink, radius};
use serde_json::{json, Map, Value};
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

/// With a joystick or a D-pad, and aiming with the crosshair or tapping the world.
const SCHEMES: [(&str, &str, bool); 4] = [
    ("Joystick, aim with the crosshair", "crosshair", false),
    ("Joystick, tap the world", "tap", false),
    ("D-pad, tap the world", "dpad", false),
    ("D-pad, aim with the crosshair", "dpad", true),
];
const MODES: [&str; 3] = ["crosshair", "tap", "dpad"];

/// The game's controls by its numbers for them: the name on it, its middle and its size.
const CONTROLS: [(&str, f64, f64, f64); 14] = [
    ("Move", 0.13, 0.76, 0.32),
    ("Sprint", 0.72, 0.78, 0.105),
    ("Jump", 0.92, 0.78, 0.16),
    ("Sneak", 0.81, 0.86, 0.115),
    ("Attack", 0.80, 0.64, 0.16),
    ("Use", 0.92, 0.52, 0.16),
    ("Chat", 0.46, 0.055, 0.075),
    ("Pause", 0.50, 0.055, 0.075),
    ("Options", 0.54, 0.055, 0.075),
    ("Inventory", 0.73, 0.95, 0.075),
    ("F3", 0.42, 0.055, 0.075),
    ("F5", 0.58, 0.055, 0.075),
    ("Swap", 0.80, 0.96, 0.075),
    ("Shield", 0.92, 0.36, 0.12),
];
const MOVE: usize = 0;
const SPRINT: usize = 1;
const JUMP: usize = 2;
const SNEAK: usize = 3;
const ATTACK: usize = 4;
const USE: usize = 5;
const INVENTORY: usize = 9;
const OFFHAND: usize = 12;
const SHIELD: usize = 13;
/// `button_visibility`: 0 follows the other settings.
const SHOWN: i64 = 1;
const HIDDEN: i64 = 2;

/// What a new button can do, besides pressing a key: the game's name for it, and ours.
const ACTIONS: [(&str, &str); 8] = [
    ("key.drop", "Drop"),
    ("key.swapOffhand", "Swap hands"),
    ("key.playerlist", "Players"),
    ("key.advancements", "Advancements"),
    ("key.screenshot", "Screenshot"),
    ("key.pickItem", "Pick block"),
    ("key.quickActions", "Quick actions"),
    ("key.toggleGui", "Hide HUD"),
];
/// The keys that aren't one letter, digit or F1 to F12 (horizon-client-input, keybinds.rs).
const KEYS: [&str; 16] = [
    "tab",
    "space",
    "enter",
    "escape",
    "left.shift",
    "left.control",
    "left.alt",
    "up",
    "down",
    "left",
    "right",
    "comma",
    "period",
    "slash",
    "minus",
    "equal",
];

const SMALLEST: f64 = 0.045;
const LARGEST: f64 = 0.45;
/// How close to the screen's edge a control's middle may be.
const EDGE: f64 = 0.025;

/// Whether this launcher's game is played with fingers. The variable is for looking at the page
/// on a computer.
pub(super) fn wanted() -> bool {
    cfg!(target_os = "android") || std::env::var_os("HORIZON_LAUNCHER_TOUCH").is_some()
}

/// Whether the launcher offers the Microsoft sign-in: a phone's only when this build can.
pub(super) fn signs_in() -> bool {
    !wanted() || horizon_launcher::account::client_id().is_some()
}

/// The sliders: the settings' own, and the two of the control being edited.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Knob {
    Sensitivity,
    GyroSpeed,
    ButtonScale,
    Size,
    Opacity,
}

impl Knob {
    fn range(self) -> (f64, f64) {
        match self {
            Self::Sensitivity => (0.1, 3.),
            Self::GyroSpeed => (0.25, 4.),
            Self::ButtonScale => (0.5, 2.),
            Self::Size => (SMALLEST, LARGEST),
            Self::Opacity => (0., 1.),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Sensitivity => "sensitivity",
            Self::GyroSpeed => "gyro_speed",
            Self::ButtonScale => "button_scale",
            Self::Size => "size",
            Self::Opacity => "opacity",
        }
    }
}

/// The game reads no more buttons of the player's own (touch/layout.rs).
const MOST_BUTTONS: usize = 32;

/// The settings file, and what is being changed.
#[derive(Default)]
pub(super) struct Touch {
    file: Option<Controls>,
    knobs: [Rc<Cell<Option<Bounds<Pixels>>>>; 5],
    dragged: Option<Knob>,
    /// The layout's editor is open.
    editing: bool,
    board: Rc<Cell<Option<Bounds<Pixels>>>>,
    chosen: Option<usize>,
    /// The held control's middle from the finger.
    held: Option<(f64, f64)>,
    adding: bool,
}

struct Controls {
    path: PathBuf,
    all: Map<String, Value>,
}

impl Controls {
    fn load() -> Self {
        // Beside the launcher's folder and the game's, as GameActivity reads it.
        let home = backend::data_dir();
        let path = home.parent().unwrap_or(&home).join("horizon-touch.json");
        let all = std::fs::read(&path)
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default();
        Self { path, all }
    }

    fn save(&self) {
        let half = self.path.with_extension("json.tmp");
        let text = Value::Object(self.all.clone()).to_string();
        let saved = std::fs::write(&half, text).and_then(|()| std::fs::rename(&half, &self.path));
        if let Err(error) = saved {
            crate::glass_toast::say(trf(
                "Could not save the touch controls: {error}",
                &[("error", &error.to_string())],
            ));
        }
    }

    fn set(&mut self, name: &str, value: impl Into<Value>) {
        self.all.insert(name.into(), value.into());
        self.save();
    }

    fn on(&self, name: &str, usual: bool) -> bool {
        self.all.get(name).and_then(Value::as_bool).unwrap_or(usual)
    }

    fn number(&self, name: &str) -> f64 {
        self.all.get(name).and_then(Value::as_f64).unwrap_or(1.)
    }

    fn mode(&self) -> usize {
        let mode = self.all.get("mode").and_then(Value::as_str);
        MODES.iter().position(|m| Some(*m) == mode).unwrap_or(0)
    }

    /// Whether attack and use have buttons and act on the crosshair.
    fn crosshair(&self) -> bool {
        self.mode() == 0 || self.mode() == 2 && self.on("split_controls", false)
    }

    fn buttons(&self) -> &[Value] {
        let own = self.all.get("custom_buttons").and_then(Value::as_array);
        own.map_or(&[], Vec::as_slice)
    }

    fn count(&self) -> usize {
        CONTROLS.len() + self.buttons().len()
    }

    /// The control's place with the current mode: the file's, or the one the game comes with.
    fn place(&self, control: usize) -> Place {
        let mode = self.mode();
        let kept = match control.checked_sub(CONTROLS.len()) {
            Some(own) => self.buttons().get(own).map(|b| &b["layouts"][mode]),
            None => (self.all.get("layouts")).map(|layouts| &layouts[mode][control]),
        };
        kept.and_then(Place::read)
            .unwrap_or_else(|| usual(mode, control.min(CONTROLS.len() - 1)))
    }

    /// Not saved: a drag does that at its end.
    fn put(&mut self, control: usize, place: &Place) {
        let mode = self.mode();
        if let Some(own) = control.checked_sub(CONTROLS.len()) {
            let buttons = self.all.get_mut("custom_buttons");
            let place_of = |b: &mut Value| b["layouts"][mode] = place.json();
            if let Some(button) = buttons.and_then(|all| all.get_mut(own)) {
                place_of(button);
            }
            return;
        }
        let whole = |layouts: &Value| {
            layouts.as_array().is_some_and(|rows| {
                let full = |row: &Value| row.as_array().is_some_and(|r| r.len() == CONTROLS.len());
                rows.len() == MODES.len() && rows.iter().all(full)
            })
        };
        if !self.all.get("layouts").is_some_and(whole) {
            let rows: Vec<Value> = (0..MODES.len()).map(usual_row).collect();
            self.all.insert("layouts".into(), rows.into());
        }
        self.all["layouts"][mode][control] = place.json();
    }

    fn visibility(&self, control: usize) -> i64 {
        let kept = (self.all.get("button_visibility")).and_then(|all| all[control].as_i64());
        kept.unwrap_or(0)
    }

    fn visible(&self, control: usize) -> bool {
        match self.visibility(control) {
            SHOWN => return true,
            HIDDEN => return false,
            _ => {}
        }
        match control {
            OFFHAND => self.on("offhand_button", false),
            SHIELD => self.on("shield_button", true) && !self.visible(USE),
            ATTACK | USE => self.crosshair(),
            SPRINT => {
                self.on("sprint_button", true)
                    && self.mode() != 2
                    && !self.on("sprint_with_joystick", false)
            }
            _ => true,
        }
    }

    fn show(&mut self, control: usize, shown: bool) {
        let mut all: Vec<i64> = (0..CONTROLS.len()).map(|i| self.visibility(i)).collect();
        all[control] = if shown { SHOWN } else { HIDDEN };
        self.set("button_visibility", all);
    }

    /// Adds a button; `key` is `key.keyboard.z`, or `action:key.drop`.
    fn add(&mut self, key: &str) -> usize {
        let index = self.buttons().len();
        let place = Place {
            x: 0.68 + (index % 3) as f64 * 0.1,
            y: 0.35 + (index / 3 % 3) as f64 * 0.12,
            size: 0.105,
            opacity: 0.65,
        };
        let places: Vec<Value> = MODES.iter().map(|_| place.json()).collect();
        let mut all = self.buttons().to_vec();
        all.push(json!({"key": key, "layouts": places}));
        self.set("custom_buttons", all);
        self.count() - 1
    }

    fn name(&self, control: usize) -> String {
        let Some(own) = control.checked_sub(CONTROLS.len()) else {
            return tr(CONTROLS[control].0).to_string();
        };
        let key = self.buttons()[own]["key"].as_str().unwrap_or_default();
        let action = key.strip_prefix("action:");
        match ACTIONS.iter().find(|(id, _)| Some(*id) == action) {
            Some((_, name)) => tr(name).to_string(),
            None => key_name(key.trim_start_matches("key.keyboard.")),
        }
    }

    /// Its middle and half its size on a screen of `width` and `height`: the game's sizes are of
    /// the height.
    fn at(&self, control: usize, width: f64, height: f64) -> (f64, f64, f64) {
        let place = self.place(control);
        let half = (place.size * self.number("button_scale")).min(1.) * height / 2.;
        let left_handed = self.on("left_handed", false);
        let mut x = place.x * width;
        if left_handed {
            x = width - x;
        }
        if control == OFFHAND && (place.x, place.y) == (0.80, 0.96) {
            // Not moved yet: the game puts it beside the inventory's button.
            let beside = self.at(INVENTORY, width, height);
            let away = beside.2 + half + 0.015 * height;
            x = beside.0 + if left_handed { -away } else { away };
        }
        let within = |at: f64, most: f64| at.min(most - half).max(half);
        (within(x, width), within(place.y * height, height), half)
    }
}

fn key_name(key: &str) -> String {
    key.replace('.', " ").to_uppercase()
}

struct Place {
    x: f64,
    y: f64,
    size: f64,
    opacity: f64,
}

impl Place {
    fn read(from: &Value) -> Option<Self> {
        Some(Self {
            x: from["center"][0].as_f64()?,
            y: from["center"][1].as_f64()?,
            size: from["size"].as_f64()?,
            opacity: from["opacity"].as_f64().unwrap_or(0.65),
        })
    }

    fn json(&self) -> Value {
        json!({"center": [self.x, self.y], "size": self.size, "opacity": self.opacity})
    }
}

/// Where the game puts a control by itself.
fn usual(mode: usize, control: usize) -> Place {
    let (_, x, y, size) = CONTROLS[control];
    let (x, y, size) = match (mode, control) {
        (2, SNEAK) => (0.13, 0.76, 0.10),
        (2, JUMP) => (0.90, 0.78, 0.14),
        _ => (x, y, size),
    };
    Place {
        x,
        y,
        size,
        opacity: 0.65,
    }
}

fn usual_row(mode: usize) -> Value {
    let row: Vec<Value> = (0..CONTROLS.len()).map(|c| usual(mode, c).json()).collect();
    row.into()
}

/// The game's screen, wide over high: the app says it, as the launcher has less than all of it.
fn aspect() -> f32 {
    let said = std::env::var("HORIZON_ANDROID_SCREEN").unwrap_or_default();
    let sides = said.split_once('x').and_then(|(a, b)| {
        let (a, b) = (a.parse::<f32>().ok()?, b.parse::<f32>().ok()?);
        (a > 0. && b > 0.).then(|| a.max(b) / a.min(b))
    });
    sides.unwrap_or(20. / 9.)
}

/// Whether the phone can tell how it turns.
fn turns() -> bool {
    #[cfg(target_os = "android")]
    {
        static TURNS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *TURNS.get_or_init(|| {
            horizon_gpui_android::activity(|env, activity| {
                env.call_method(activity, "gyroscope", "()Z", &[])?.z()
            })
            .unwrap_or(false)
        })
    }
    #[cfg(not(target_os = "android"))]
    true
}

impl Launcher {
    fn touch(&mut self) -> &mut Controls {
        self.touch.file.get_or_insert_with(Controls::load)
    }

    /// Settings' rows about touch.
    pub(super) fn touch_rows(&mut self, cx: &mut Context<Self>) -> Vec<Div> {
        let t = self.theme;
        let touch = self.touch();
        let now = (MODES[touch.mode()], touch.mode() == 2 && touch.crosshair());
        let (crosshair, gyro) = (touch.crosshair(), touch.on("gyro", false));
        let mut schemes = div().flex().flex_wrap().gap(px(8.));
        for (i, (name, mode, split)) in SCHEMES.into_iter().enumerate() {
            let on = now == (mode, split);
            schemes = schemes.child(
                keyboard(div().id(("touch-scheme", i)), &t)
                    .flex_1()
                    .min_w(px(200.))
                    .p(px(12.))
                    .rounded(px(radius::ROW))
                    .bg(white(if on { 0.18 } else { 0.05 }))
                    .hover(|d| d.bg(white(0.12)))
                    .cursor_pointer()
                    .child(ui::text(13.5, FontWeight::MEDIUM, ink::FULL).child(tr(name)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.touch().set("split_controls", split);
                        this.touch().set("mode", mode);
                        cx.notify();
                    })),
            );
        }
        let mut rows = vec![
            ui::setting_row_stacked(
                tr("How you play"),
                about("With tapping, a tap uses or places where your finger is and hits a mob under it. Holding mines, eats or draws a bow."),
                schemes.into_any_element(),
            ),
            ui::setting_row(
                tr("Button layout"),
                about("Move, resize, hide and add buttons"),
                Some(
                    button("touch-layout", "Edit layout", Kind::Secondary, &t)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.touch.editing = true;
                            this.touch.chosen = None;
                            cx.notify();
                        }))
                        .into_any_element(),
                ),
            ),
            self.touch_knob_row("Camera speed", Knob::Sensitivity, cx),
            self.touch_knob_row("Button size", Knob::ButtonScale, cx),
        ];
        if turns() {
            rows.push(self.touch_switch("Turn the phone to look around", "gyro", cx));
            if gyro {
                rows.push(self.touch_knob_row("Turning speed", Knob::GyroSpeed, cx));
            }
        }
        for (name, key) in [
            ("Joystick appears under the finger", "dynamic_joystick"),
            ("Sprint past the joystick’s edge", "sprint_with_joystick"),
            ("Sprint button stays on", "sprint_toggle"),
            ("Tap and hold the world as well", "crosshair_gestures"),
            ("Swap hands button", "offhand_button"),
            ("Left-handed", "left_handed"),
        ] {
            if key != "crosshair_gestures" || crosshair {
                rows.push(self.touch_switch(name, key, cx));
            }
        }
        rows.push(ui::setting_row(
            tr("Reset touch controls"),
            about(
                "Every touch setting, the layout and the buttons you added go back to the start.",
            ),
            Some(
                button("touch-reset", "Reset", Kind::Secondary, &t)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.touch().all.clear();
                        this.touch().save();
                        cx.notify();
                    }))
                    .into_any_element(),
            ),
        ));
        rows
    }

    fn touch_switch(
        &mut self,
        name: &'static str,
        key: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        let t = self.theme;
        let on = self.touch().on(key, false);
        let id = format!("touch-{key}");
        ui::setting_row(
            tr(name),
            None,
            Some(
                switch(id, on, &t)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.touch().set(key, !on);
                        cx.notify();
                    }))
                    .into_any_element(),
            ),
        )
    }

    fn touch_knob_row(&mut self, name: &'static str, knob: Knob, cx: &mut Context<Self>) -> Div {
        let slider = self.touch_slider(knob, cx).into_any_element();
        ui::setting_row_stacked(tr(name), None, slider)
    }

    fn knob_value(&mut self, knob: Knob) -> f64 {
        match (knob, self.touch.chosen) {
            (Knob::Size, Some(control)) => self.touch().place(control).size,
            (Knob::Opacity, Some(control)) => self.touch().place(control).opacity,
            _ => self.touch().number(knob.name()),
        }
    }

    /// A slider over the full width, its value beside it.
    fn touch_slider(&mut self, knob: Knob, cx: &mut Context<Self>) -> Div {
        const THUMB: f32 = 20.;
        let t = self.theme;
        let value = self.knob_value(knob);
        let (least, most) = knob.range();
        let at = ((value - least) / (most - least)).clamp(0., 1.) as f32;
        let shown = match knob {
            // Of the usual size of a button.
            Knob::Size => value / 0.16,
            _ => value,
        };
        let area = self.touch.knobs[knob as usize].clone();
        let end = |this: &mut Self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>| {
            if this.touch.dragged.take().is_some() {
                this.touch().save();
                cx.notify();
            }
        };
        let track = keyboard(div().id(("touch-knob", knob as usize)), &t)
            .relative()
            .flex()
            .flex_1()
            .items_center()
            .h(px(36.))
            .rounded(px(8.))
            .cursor_pointer()
            .child(
                canvas(move |bounds, _, _| area.set(Some(bounds)), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(
                div()
                    .h(px(6.))
                    .w_full()
                    .rounded_full()
                    .bg(white(0.12))
                    .child(
                        div()
                            .h_full()
                            .w(relative(at))
                            .rounded_full()
                            .bg(ui::color(ui::look().accent_soft)),
                    ),
            )
            .child(
                // The knob's middle goes from one end to the other.
                div()
                    .absolute()
                    .left_0()
                    .right(px(THUMB))
                    .h(px(THUMB))
                    .child(
                        div()
                            .absolute()
                            .left(relative(at))
                            .size(px(THUMB))
                            .rounded_full()
                            .bg(ui::paper()),
                    ),
            )
            .child(finger_drags())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    this.touch.dragged = Some(knob);
                    this.turn_knob(knob, ev.position, THUMB, cx);
                }),
            )
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                if ev.pressed_button == Some(MouseButton::Left) && this.touch.dragged == Some(knob)
                {
                    this.turn_knob(knob, ev.position, THUMB, cx);
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(end))
            .on_mouse_up_out(MouseButton::Left, cx.listener(end));
        let percent = (shown * 100.).round().to_string();
        div()
            .flex()
            .items_center()
            .gap(px(14.))
            .w_full()
            .child(track)
            .child(
                ui::tabular(ui::text(13., FontWeight::NORMAL, 0.6))
                    .w(px(44.))
                    .text_right()
                    .child(trf("{value}%", &[("value", &percent)])),
            )
    }

    fn turn_knob(&mut self, knob: Knob, to: Point<Pixels>, thumb: f32, cx: &mut Context<Self>) {
        let Some(area) = self.touch.knobs[knob as usize].get() else {
            return;
        };
        let across = f32::from(to.x - area.origin.x) - thumb / 2.;
        let at = across / (f32::from(area.size.width) - thumb).max(1.);
        let (least, most) = knob.range();
        let value = least + f64::from(at.clamp(0., 1.)) * (most - least);
        // In whole percents, but for a size, which is a small number.
        let value = (value * 1000.).round() / 1000.;
        match (knob, self.touch.chosen) {
            (Knob::Size | Knob::Opacity, Some(control)) => {
                let mut place = self.touch().place(control);
                if knob == Knob::Size {
                    place.size = value;
                } else {
                    place.opacity = value;
                }
                self.touch().put(control, &place);
            }
            (Knob::Size | Knob::Opacity, None) => {}
            _ => {
                let value = (value * 100.).round() / 100.;
                self.touch().all.insert(knob.name().into(), value.into());
            }
        }
        cx.notify();
    }

    /// Escape, which Back is on a phone: one step out of the editor.
    pub(super) fn touch_escape(&mut self) -> bool {
        let touch = &mut self.touch;
        if !touch.editing {
            return false;
        }
        if touch.adding {
            touch.adding = false;
        } else if touch.chosen.take().is_none() {
            touch.editing = false;
        }
        true
    }

    /// The layout's editor, over everything: a screen like the game's with its buttons on it, and
    /// under it what can be done.
    pub(super) fn touch_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.touch.editing {
            return None;
        }
        let space = window.viewport_size();
        let (wide, high) = (f32::from(space.width), f32::from(space.height));
        // Beside the board on a phone held sideways; under it upright.
        let sideways = wide > high;
        let (most_wide, most_high) = if sideways {
            (wide - 24. - 12. - 260., high - 24.)
        } else {
            (wide - 24., high * 0.5)
        };
        let width = most_wide.min(most_high * aspect()).max(120.);
        let height = width / aspect();
        let t = self.theme;
        let board = self.touch_board(width, height, cx);
        let tools = self.touch_tools(cx);
        Some(
            div()
                .id("touch-editor")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .bg(gpui::rgb(t.night.page))
                .flex()
                .when(!sideways, |d| d.flex_col())
                .items_center()
                .justify_center()
                .gap(px(12.))
                .p(px(12.))
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .child(board)
                .child(crate::pad_nav::viewport_scope(
                    crate::glass::plate(radius::PANEL)
                        .id("touch-tools")
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .p(px(16.))
                        .overflow_y_scroll()
                        .when(sideways, |d| d.w(px(260.)).max_h_full())
                        .when(!sideways, |d| {
                            d.w_full().max_w(px(520.)).max_h(relative(0.45))
                        })
                        .children(tools),
                ))
                .into_any_element(),
        )
    }

    fn touch_board(&mut self, width: f32, height: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let chosen = self.touch.chosen;
        let area = self.touch.board.clone();
        let touch = self.touch();
        let controls: Vec<Div> = (0..touch.count())
            .map(|control| {
                let (x, y, half) = touch.at(control, width.into(), height.into());
                let off = control < CONTROLS.len() && !touch.visible(control);
                let seen = if off {
                    0.12
                } else {
                    touch.place(control).opacity.max(0.15) as f32
                };
                let on = chosen == Some(control);
                let half = half as f32;
                let name = touch.name(control);
                // The longest that fits, down to what can still be read.
                let size = (half * 3.2 / name.chars().count().max(3) as f32).clamp(6., 12.);
                div()
                    .absolute()
                    .left(px(x as f32 - half))
                    .top(px(y as f32 - half))
                    .size(px(half * 2.))
                    .rounded(px(if control == MOVE { half } else { half * 0.35 }))
                    .border(px(if on { 2. } else { 1. }))
                    .border_color(if on {
                        ui::color(ui::look().accent_soft)
                    } else {
                        white(seen)
                    })
                    .bg(white(seen * 0.3))
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .child(
                        ui::text(size, FontWeight::MEDIUM, if off { 0.35 } else { 1. })
                            .whitespace_nowrap()
                            .child(name),
                    )
            })
            .collect();
        let end = |this: &mut Self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>| {
            if this.touch.held.take().is_some() {
                this.touch().save();
                cx.notify();
            }
        };
        div()
            .id("touch-board")
            .relative()
            .flex_none()
            .w(px(width))
            .h(px(height))
            .rounded(px(radius::LARGE))
            .overflow_hidden()
            .border_1()
            .border_color(white(0.14))
            // Sky over ground, so that a faint button shows as it will.
            .bg(gpui::linear_gradient(
                180.,
                gpui::linear_color_stop(gpui::rgb(0x5a7fc4), 0.),
                gpui::linear_color_stop(gpui::rgb(0x35523a), 1.),
            ))
            .child(
                canvas(move |bounds, _, _| area.set(Some(bounds)), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .children(controls)
            .child(finger_drags())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    this.touch.adding = false;
                    this.hold_control(ev.position);
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if ev.pressed_button == Some(MouseButton::Left) {
                    this.drag_control(ev.position, cx);
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(end))
            .on_mouse_up_out(MouseButton::Left, cx.listener(end))
    }

    /// The point on the board, and the board's size.
    fn on_board(&self, at: Point<Pixels>) -> Option<(f64, f64, f64, f64)> {
        let board = self.touch.board.get()?;
        let of = |p: Pixels| f64::from(f32::from(p));
        let at = at - board.origin;
        Some((
            of(at.x),
            of(at.y),
            of(board.size.width),
            of(board.size.height),
        ))
    }

    fn hold_control(&mut self, at: Point<Pixels>) {
        let Some((x, y, width, height)) = self.on_board(at) else {
            return;
        };
        let touch = self.touch();
        let mut found = None;
        for control in 0..touch.count() {
            let (cx, cy, half) = touch.at(control, width, height);
            // The last is on top.
            if (x - cx).abs() <= half && (y - cy).abs() <= half {
                found = Some((control, (cx - x, cy - y)));
            }
        }
        self.touch.chosen = found.map(|(control, _)| control);
        self.touch.held = found.map(|(_, from)| from);
    }

    fn drag_control(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let (Some(control), Some((dx, dy))) = (self.touch.chosen, self.touch.held) else {
            return;
        };
        let Some((x, y, width, height)) = self.on_board(at) else {
            return;
        };
        let within = |at: f64| (at.clamp(EDGE, 1. - EDGE) * 1000.).round() / 1000.;
        let touch = self.touch();
        let mut place = touch.place(control);
        place.x = within((x + dx) / width);
        if touch.on("left_handed", false) {
            place.x = 1. - place.x;
        }
        place.y = within((y + dy) / height);
        touch.put(control, &place);
        cx.notify();
    }

    fn touch_tools(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = self.theme;
        let title = |text: String| {
            ui::text(16., FontWeight::SEMIBOLD, ink::FULL)
                .child(text)
                .into_any_element()
        };
        let line = |text: &'static str| {
            ui::text(13., FontWeight::NORMAL, 0.6)
                .child(tr(text))
                .into_any_element()
        };
        let buttons = |all: Vec<Stateful<Div>>| {
            div()
                .flex()
                .flex_wrap()
                .gap(px(8.))
                .children(all)
                .into_any_element()
        };
        if self.touch.adding {
            return self.touch_new_buttons(title, line, cx);
        }
        let Some(control) = self.touch.chosen else {
            let room = self.touch().buttons().len() < MOST_BUTTONS;
            let add = room.then(|| {
                button("touch-add", "Add a button", Kind::Secondary, &t).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.touch.adding = true;
                        cx.notify();
                    },
                ))
            });
            let reset = button("touch-places", "Reset", Kind::Secondary, &t).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    let touch = this.touch();
                    for control in 0..CONTROLS.len() {
                        touch.put(control, &usual(touch.mode(), control));
                    }
                    touch.save();
                    cx.notify();
                },
            ));
            let done = button("touch-done", "Done", Kind::Primary, &t).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    this.touch.editing = false;
                    cx.notify();
                },
            ));
            return vec![
                title(tr("Button layout").to_string()),
                line("Drag a button to move it. Tap one for its size and more."),
                buttons(add.into_iter().chain([reset, done]).collect()),
            ];
        };
        let name = self.touch().name(control);
        let slider = |name: &'static str, slider: Div| {
            div()
                .flex()
                .flex_col()
                .child(ui::text(13., FontWeight::MEDIUM, 0.8).child(tr(name)))
                .child(slider)
                .into_any_element()
        };
        let size = slider("Size", self.touch_slider(Knob::Size, cx));
        let opacity = slider("Opacity", self.touch_slider(Knob::Opacity, cx));
        let mut last = Vec::new();
        if let Some(own) = control.checked_sub(CONTROLS.len()) {
            last.push(
                button("touch-delete", "Delete", Kind::Secondary, &t).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        let mut all = this.touch().buttons().to_vec();
                        all.remove(own);
                        this.touch.chosen = None;
                        this.touch().set("custom_buttons", all);
                        cx.notify();
                    },
                )),
            );
        } else if control != MOVE {
            let shown = self.touch().visible(control);
            let label = if shown { "Hide" } else { "Show" };
            last.push(
                button("touch-hide", label, Kind::Secondary, &t).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        this.touch().show(control, !shown);
                        cx.notify();
                    },
                )),
            );
        }
        last.push(
            button("touch-chosen", "Done", Kind::Primary, &t).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    this.touch.chosen = None;
                    cx.notify();
                },
            )),
        );
        vec![title(name), size, opacity, buttons(last)]
    }

    /// What a new button can be: something the game does, or a key, for a mod's shortcut say.
    fn touch_new_buttons(
        &mut self,
        title: impl Fn(String) -> AnyElement,
        line: impl Fn(&'static str) -> AnyElement,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = self.theme;
        let chips = |all: Vec<(String, String)>| {
            let chips = all.into_iter().map(|(key, name)| {
                let id = SharedString::from(format!("touch-new-{key}"));
                keyboard(div().id(id), &t)
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(radius::ROW))
                    .bg(white(0.08))
                    .hover(|d| d.bg(white(0.14)))
                    .cursor_pointer()
                    .child(ui::text(13., FontWeight::MEDIUM, ink::FULL).child(name))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let added = this.touch().add(&key);
                        this.touch.chosen = Some(added);
                        this.touch.adding = false;
                        cx.notify();
                    }))
            });
            let chips: Vec<_> = chips.collect();
            div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .children(chips)
                .into_any_element()
        };
        let actions = ACTIONS
            .iter()
            .map(|(id, name)| (format!("action:{id}"), tr(name).to_string()))
            .collect();
        let letters = ('a'..='z').chain('0'..='9').map(String::from);
        let keys = letters
            .chain((1..=12).map(|n| format!("f{n}")))
            .chain(KEYS.map(String::from))
            .map(|key| (format!("key.keyboard.{key}"), key_name(&key)))
            .collect();
        vec![
            title(tr("Add a button").to_string()),
            chips(actions),
            line("Or a key, for a mod’s shortcut for example:"),
            chips(keys),
        ]
    }
}

fn about(text: &'static str) -> Option<AnyElement> {
    Some(div().child(tr(text)).into_any_element())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn controls(all: Value) -> Controls {
        Controls {
            path: PathBuf::new(),
            all: all.as_object().cloned().unwrap_or_default(),
        }
    }

    /// The game shows the same buttons for the same settings (touch/layout.rs).
    #[test]
    fn the_buttons_follow_how_you_play() {
        let usual = controls(json!({}));
        assert!(usual.visible(ATTACK) && usual.visible(USE) && !usual.visible(SHIELD));
        let tap = controls(json!({"mode": "tap"}));
        assert!(!tap.visible(ATTACK) && tap.visible(SHIELD) && tap.visible(SPRINT));
        let dpad = controls(json!({"mode": "dpad", "split_controls": true}));
        assert!(dpad.visible(ATTACK) && !dpad.visible(SPRINT));
        let hidden = controls(json!({"button_visibility": [0, 0, HIDDEN]}));
        assert!(!hidden.visible(JUMP) && hidden.visible(SNEAK));
    }

    #[test]
    fn a_moved_control_keeps_the_other_modes_and_controls() {
        let mut touch = controls(json!({"mode": "tap"}));
        let place = Place {
            x: 0.5,
            y: 0.25,
            size: 0.2,
            opacity: 1.,
        };
        touch.put(JUMP, &place);
        assert_eq!(touch.all["layouts"][1][JUMP]["center"], json!([0.5, 0.25]));
        assert_eq!(touch.all["layouts"][0][JUMP]["center"], json!([0.92, 0.78]));
        assert_eq!(touch.all["layouts"][1][SNEAK]["size"], json!(0.115));
        assert_eq!(touch.at(JUMP, 200., 100.), (100., 25., 10.));
    }

    #[test]
    fn a_left_handed_player_has_the_controls_mirrored() {
        let touch = controls(json!({"left_handed": true}));
        let (x, ..) = touch.at(JUMP, 200., 100.);
        assert!((x - 16.).abs() < 1e-9, "{x}");
        // The player's own buttons too.
        let mut touch = touch;
        touch.all.insert(
            "custom_buttons".into(),
            json!([{"layouts": [{"center": [0.7, 0.5], "size": 0.1, "opacity": 1.0}]}]),
        );
        let (x, ..) = touch.at(CONTROLS.len(), 200., 100.);
        assert!((x - 60.).abs() < 1e-9, "{x}");
    }
}
