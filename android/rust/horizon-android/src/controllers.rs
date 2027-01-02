//! Controllers. A `NativeActivity` gets their buttons and axes in the same queue as touches and
//! keys, where winit makes an unknown key of a button and a touch of a stick. Every event leaves
//! the queue through `AInputQueue_getEvent`, so this library has a function of that name in front of
//! Android's: it keeps the controllers' events for `gamepad::platform`, and hands on the rest.

use crate::java;
use horizon_client::android_gamepad::{self, Devices};
use horizon_client::gamepad::{GlyphStyle, Pulse, platform};
use std::ffi::{c_char, c_int, c_void};
use std::sync::{LazyLock, Mutex, OnceLock, PoisonError};
use std::time::Duration;

const SOURCE_GAMEPAD: i32 = 0x0000_0401;
const SOURCE_JOYSTICK: i32 = 0x0100_0010;
const TYPE_KEY: i32 = 1;
const TYPE_MOTION: i32 = 2;
const ACTION_UP: i32 = 1;
/// What `Devices` reads: the sticks, the hat and the triggers.
const AXES: [i32; 10] = [0, 1, 11, 14, 15, 16, 17, 18, 22, 23];

#[repr(C)]
pub(crate) struct Event {
    _opaque: [u8; 0],
}

#[link(name = "android")]
unsafe extern "C" {
    fn AInputQueue_finishEvent(queue: *mut c_void, event: *mut Event, handled: c_int);
    fn AInputEvent_getType(event: *const Event) -> i32;
    fn AInputEvent_getSource(event: *const Event) -> i32;
    fn AInputEvent_getDeviceId(event: *const Event) -> i32;
    fn AKeyEvent_getKeyCode(event: *const Event) -> i32;
    fn AKeyEvent_getAction(event: *const Event) -> i32;
    fn AMotionEvent_getAxisValue(event: *const Event, axis: i32, pointer: usize) -> f32;
}

unsafe extern "C" {
    fn dlopen(file: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
}

type GetEvent = unsafe extern "C" fn(*mut c_void, *mut *mut Event) -> i32;

static PADS: LazyLock<Mutex<Pads>> = LazyLock::new(Mutex::default);

#[derive(Default)]
struct Pads {
    devices: Devices,
    /// The one the game was told about.
    current: Option<i32>,
    /// [`watch`] runs.
    watched: bool,
}

/// Lets the game vibrate the controller or the phone.
pub fn start() {
    platform::on_vibrate(vibrate);
}

/// `GameActivity.vibrate`, with the stronger of the pulse's two motors: a phone has one.
fn vibrate(pulse: Pulse, on_pad: bool) {
    let level = (pulse.strong.max(pulse.weak).clamp(0.0, 1.0) * 255.0).round() as i32;
    let millis = pulse.millis.min(5000) as i32;
    if level == 0 || millis == 0 {
        return;
    }
    let pad = PADS.lock().unwrap_or_else(PoisonError::into_inner).current;
    let device = pad.filter(|_| on_pad).unwrap_or(-1);
    let arguments = [millis.into(), level.into(), device.into()];
    java::activity(|env, activity| {
        env.call_method(activity, "vibrate", "(III)V", &arguments)?
            .v()
    });
}

fn androids() -> GetEvent {
    static KNOWN: OnceLock<GetEvent> = OnceLock::new();
    *KNOWN.get_or_init(|| {
        // SAFETY: both strings end in a zero, 1 is RTLD_LAZY, and the function has this type in
        // android/input.h.
        unsafe {
            let function = dlsym(
                dlopen(c"libandroid.so".as_ptr(), 1),
                c"AInputQueue_getEvent".as_ptr(),
            );
            assert!(
                !function.is_null(),
                "libandroid has no AInputQueue_getEvent"
            );
            std::mem::transmute::<*mut c_void, GetEvent>(function)
        }
    })
}

/// Android's function without the controllers' events.
///
/// # Safety
/// As Android's: `queue` is a live input queue of this thread, `out` a place for the event.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn AInputQueue_getEvent(
    queue: *mut c_void,
    out: *mut *mut Event,
) -> i32 {
    let next = androids();
    loop {
        // SAFETY: the caller's promises; an event that is taken here is finished, once.
        unsafe {
            let result = next(queue, out);
            if result < 0 || !take(*out) {
                return result;
            }
            AInputQueue_finishEvent(queue, *out, 1);
        }
    }
}

/// Reads a controller's event; `false` for any other's.
///
/// # Safety
/// `event` came from the queue and isn't finished.
unsafe fn take(event: *const Event) -> bool {
    let from = |source: i32, one: i32| source & one == one;
    // SAFETY: the caller's promise, and each question fits the event's type.
    unsafe {
        let source = AInputEvent_getSource(event);
        if !from(source, SOURCE_GAMEPAD) && !from(source, SOURCE_JOYSTICK) {
            return false;
        }
        let id = AInputEvent_getDeviceId(event);
        let mut pads = PADS.lock().unwrap_or_else(PoisonError::into_inner);
        let used = match AInputEvent_getType(event) {
            TYPE_KEY => {
                let code = AKeyEvent_getKeyCode(event) as u32;
                if android_gamepad::button(code).is_none() {
                    return false;
                }
                let down = AKeyEvent_getAction(event) != ACTION_UP;
                pads.devices.key(id, code, down)
            }
            TYPE_MOTION if from(source, SOURCE_JOYSTICK) => {
                let mut used = false;
                for axis in AXES {
                    let value = AMotionEvent_getAxisValue(event, axis, 0);
                    used |= pads.devices.axis(id, axis as u32, f64::from(value));
                }
                used
            }
            _ => return false,
        };
        if used && pads.current != Some(id) {
            pads.current = Some(id);
            let known = describe(id);
            // One Android has no device for (another app's input) can't be asked after.
            if known.is_some() && !std::mem::replace(&mut pads.watched, true) {
                std::thread::spawn(watch);
            }
            let (style, name) = known.unwrap_or((GlyphStyle::Auto, String::new()));
            platform::connect(style, &name);
        }
        platform::set_state(pads.devices.state());
        true
    }
}

/// Lets go of everything once the current controller is gone. The queue has no event for that, and
/// a stick held at that moment would go on walking.
fn watch() {
    loop {
        std::thread::sleep(Duration::from_millis(500));
        let current = {
            let mut pads = PADS.lock().unwrap_or_else(PoisonError::into_inner);
            pads.watched = pads.current.is_some();
            pads.current
        };
        let Some(id) = current else { return };
        if !gone(id) {
            continue;
        }
        let mut pads = PADS.lock().unwrap_or_else(PoisonError::into_inner);
        if pads.current == Some(id) {
            pads.current = None;
            pads.devices.clear();
            platform::disconnect();
        }
    }
}

/// Whether Android no longer has the controller; `false` when it can't be asked.
fn gone(id: i32) -> bool {
    java::activity(|env, _| {
        let device = env.call_static_method(
            "android/view/InputDevice",
            "getDevice",
            "(I)Landroid/view/InputDevice;",
            &[id.into()],
        )?;
        Ok(device.l()?.is_null())
    })
    .unwrap_or(false)
}

/// What Android's `InputDevice` says of the controller.
fn describe(id: i32) -> Option<(GlyphStyle, String)> {
    java::activity(|env, _| {
        let device = env
            .call_static_method(
                "android/view/InputDevice",
                "getDevice",
                "(I)Landroid/view/InputDevice;",
                &[id.into()],
            )?
            .l()?;
        let vendor = env.call_method(&device, "getVendorId", "()I", &[])?.i()?;
        let product = env.call_method(&device, "getProductId", "()I", &[])?.i()?;
        let name = env
            .call_method(&device, "getName", "()Ljava/lang/String;", &[])?
            .l()?;
        let name: String = env.get_string(&name.into())?.into();
        let number = |n: i32| u16::try_from(n).ok().filter(|n| *n != 0);
        Ok((GlyphStyle::of_device(number(vendor), number(product)), name))
    })
}
