//! macOS GameController: the fallback reader for pads gilrs lists but hears
//! nothing from (#22867).
//!
//! gilrs reads macOS pads through IOKit, and IOHID input values need the
//! Input Monitoring permission. That permission is keyed to the app's
//! signing identity, which an ad-hoc signed nightly changes every build, so
//! the grant never sticks and no prompt appears (gilrs never asks):
//! enumeration still lists the pad, but no value ever arrives. A standalone
//! IOHID reader run from a terminal works instead, because the terminal
//! already holds the grant. GameController needs no such permission: the
//! system daemon (`gamecontrollerd`) owns the pad and hands values to any
//! process, which is also the backend SDL3's MFi driver uses on macOS.
//!
//! So: poll `[GCController controllers]` and read each
//! controller's extended gamepad, like SDL's MFi driver, but only as a
//! fallback -- `Pads::read` asks here only when gilrs produced no
//! touched pad this read, so pads gilrs hears keep gilrs' states, events
//! and taps. The reads are level-based; button edges come from successive
//! polls downstream, as with the virtual pad. GameController's stick Ys are
//! already up-positive, the convention Horizon's PadState uses.
#[link(name = "GameController", kind = "framework")]
unsafe extern "C" {}

use horizon_client::gamepad::GcPad;
use objc2::msg_send;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject};
use objc2_foundation::{NSArray, NSString};

/// Polls `[GCController controllers]`. `started` also records that
/// background monitoring was turned on, which SDL's driver does too: with
/// it off, GameController stops reporting a pad while the game is
/// unfocused, and `pad` stays in use in the background.
#[derive(Default)]
pub(super) struct Reader {
    started: bool,
    announced: bool,
    /// The pad being played, kept while it stays connected: its whole state
    /// is read each poll, not only the axes that first touched it (a stick
    /// back under the takeover threshold is still a stick).
    selected: Option<Retained<AnyObject>>,
}

/// One poll of the GameController pads.
#[derive(Default)]
pub(super) struct Polled {
    /// Every extended gamepad, by name.
    pub names: Vec<String>,
    /// The pad being played, whole: its name and state.
    pub pad: Option<(String, GcPad)>,
    /// The pad being played went away since the last poll.
    pub dropped: bool,
}

impl Reader {
    /// Every extended gamepad GameController reports, and which one is being
    /// played: empty when the framework or the pads are absent.
    pub(super) fn poll(&mut self) -> Polled {
        autoreleasepool(|_| {
            let Some(class) = AnyClass::get(c"GCController") else {
                return Polled::default();
            };
            if !self.started {
                self.started = true;
                // SAFETY: the class property setter, with a BOOL argument.
                let _: () = unsafe { msg_send![class, setShouldMonitorBackgroundEvents: true] };
            }
            // SAFETY: `controllers` is the class method returning the
            // connected controllers, retained like any object return.
            let controllers: Retained<NSArray<AnyObject>> =
                unsafe { msg_send![class, controllers] };
            let mut pads = Vec::new();
            for index in 0..controllers.count() {
                let controller = controllers.objectAtIndex(index);
                // SAFETY: `extendedGamepad` is nil for a controller with no
                // extended profile (a micro gamepad); nothing else is read
                // from such a controller.
                let gamepad: Option<Retained<AnyObject>> =
                    unsafe { msg_send![&controller, extendedGamepad] };
                let Some(gamepad) = gamepad else {
                    continue;
                };
                // SAFETY: `vendorName` is the controller's vendor name string,
                // or nil. (`GCController` has no `name` property: asking for
                // one raises an unrecognized-selector exception.)
                let name: Option<Retained<NSString>> =
                    unsafe { msg_send![&controller, vendorName] };
                let name = name.map_or_else(
                    || format!("GameController pad {}", index + 1),
                    |name| name.to_string(),
                );
                pads.push((controller, name, read_extended(&gamepad)));
            }
            let same = |a: &Retained<AnyObject>, b: &Retained<AnyObject>| std::ptr::eq(&**a, &**b);
            // Someone using a pad other than `not` takes the play over, as a
            // gilrs pad's event does.
            let touched = |not: Option<&Retained<AnyObject>>| {
                pads.iter().position(|(controller, _, pad)| {
                    pad.touched() && not.is_none_or(|not| !same(controller, not))
                })
            };
            let mut dropped = false;
            // The pad being played stays selected while it is connected: its
            // whole state is read, not only what first touched it.
            let selected = match &self.selected {
                Some(selected) => {
                    match pads
                        .iter()
                        .position(|(controller, _, _)| same(controller, selected))
                    {
                        Some(i) => Some(touched(Some(selected)).unwrap_or(i)),
                        None => {
                            dropped = true;
                            touched(None)
                        }
                    }
                }
                None => touched(None),
            };
            self.selected = selected.map(|i| pads[i].0.clone());
            let names: Vec<String> = pads.iter().map(|(_, name, _)| name.clone()).collect();
            if !self.announced && !pads.is_empty() {
                self.announced = true;
                log::info!(
                    "Controller reader (GameController): {} connected ({})",
                    pads.len(),
                    names.join(", ")
                );
            }
            Polled {
                names,
                pad: selected.map(|i| (pads[i].1.clone(), pads[i].2)),
                dropped,
            }
        })
    }
}

/// Whether a GameController button input is pressed; a missing element
/// (a pad without that control) reads as not pressed.
fn pressed(input: Option<&AnyObject>) -> bool {
    match input {
        None => false,
        // SAFETY: `isPressed` is the button input's BOOL property.
        Some(input) => unsafe { msg_send![input, isPressed] },
    }
}

/// A GameController axis or button input's value (triggers run 0..1); a
/// missing element reads as 0.
fn value(input: Option<&AnyObject>) -> f32 {
    match input {
        None => 0.0,
        // SAFETY: `value` is the input's float property.
        Some(input) => unsafe { msg_send![input, value] },
    }
}

/// A thumbstick pair as `[x, y]`, right and up positive: GameController's
/// Y is already positive upward, as Horizon's `PadState` wants it (SDL
/// negates it only for its own down-positive convention).
fn stick(pair: Option<&AnyObject>) -> [f32; 2] {
    let Some(pair) = pair else {
        return [0.0; 2];
    };
    // SAFETY: `xAxis`/`yAxis` are the pair's axis inputs, or nil.
    let x: Option<Retained<AnyObject>> = unsafe { msg_send![pair, xAxis] };
    let y: Option<Retained<AnyObject>> = unsafe { msg_send![pair, yAxis] };
    [value(x.as_deref()), value(y.as_deref())]
}

/// One extended gamepad as a [`GcPad`], positional like gilrs' SDL layout:
/// A is the bottom face button (south), B the right (east), X the left
/// (west) and Y the top (north); the menu button is Start and the options
/// button Select, as SDL's MFi driver maps them. Every element may be nil
/// on a pad without that control and then reads as idle.
fn read_extended(pad: &AnyObject) -> GcPad {
    // SAFETY: every selector below is an `GCExtendedGamepad` element
    // property (present since macOS 10.15 at the latest, and the game
    // needs macOS 12), returning its button/axis input or nil, retained
    // like any object return.
    let button_a: Option<Retained<AnyObject>> = unsafe { msg_send![pad, buttonA] };
    let button_b: Option<Retained<AnyObject>> = unsafe { msg_send![pad, buttonB] };
    let button_x: Option<Retained<AnyObject>> = unsafe { msg_send![pad, buttonX] };
    let button_y: Option<Retained<AnyObject>> = unsafe { msg_send![pad, buttonY] };
    let left_shoulder: Option<Retained<AnyObject>> = unsafe { msg_send![pad, leftShoulder] };
    let right_shoulder: Option<Retained<AnyObject>> = unsafe { msg_send![pad, rightShoulder] };
    let left_trigger: Option<Retained<AnyObject>> = unsafe { msg_send![pad, leftTrigger] };
    let right_trigger: Option<Retained<AnyObject>> = unsafe { msg_send![pad, rightTrigger] };
    let left_thumbstick_button: Option<Retained<AnyObject>> =
        unsafe { msg_send![pad, leftThumbstickButton] };
    let right_thumbstick_button: Option<Retained<AnyObject>> =
        unsafe { msg_send![pad, rightThumbstickButton] };
    let button_menu: Option<Retained<AnyObject>> = unsafe { msg_send![pad, buttonMenu] };
    let button_options: Option<Retained<AnyObject>> = unsafe { msg_send![pad, buttonOptions] };
    let left_thumbstick: Option<Retained<AnyObject>> = unsafe { msg_send![pad, leftThumbstick] };
    let right_thumbstick: Option<Retained<AnyObject>> = unsafe { msg_send![pad, rightThumbstick] };
    let dpad: Option<Retained<AnyObject>> = unsafe { msg_send![pad, dpad] };
    let (dpad_up, dpad_down, dpad_left, dpad_right) = match dpad.as_deref() {
        // SAFETY: `up`/`down`/`left`/`right` are the direction pad's
        // button inputs, or nil.
        Some(dpad) => {
            let up: Option<Retained<AnyObject>> = unsafe { msg_send![dpad, up] };
            let down: Option<Retained<AnyObject>> = unsafe { msg_send![dpad, down] };
            let left: Option<Retained<AnyObject>> = unsafe { msg_send![dpad, left] };
            let right: Option<Retained<AnyObject>> = unsafe { msg_send![dpad, right] };
            (up, down, left, right)
        }
        None => (None, None, None, None),
    };
    GcPad {
        south: pressed(button_a.as_deref()),
        east: pressed(button_b.as_deref()),
        west: pressed(button_x.as_deref()),
        north: pressed(button_y.as_deref()),
        left_bumper: pressed(left_shoulder.as_deref()),
        right_bumper: pressed(right_shoulder.as_deref()),
        select: pressed(button_options.as_deref()),
        start: pressed(button_menu.as_deref()),
        left_stick: pressed(left_thumbstick_button.as_deref()),
        right_stick: pressed(right_thumbstick_button.as_deref()),
        dpad_up: pressed(dpad_up.as_deref()),
        dpad_down: pressed(dpad_down.as_deref()),
        dpad_left: pressed(dpad_left.as_deref()),
        dpad_right: pressed(dpad_right.as_deref()),
        left_trigger: value(left_trigger.as_deref()),
        right_trigger: value(right_trigger.as_deref()),
        left_stick_axis: stick(left_thumbstick.as_deref()),
        right_stick_axis: stick(right_thumbstick.as_deref()),
    }
}
