//! One process-wide Raw Input sink. A second hidapi reader competes with
//! Windows.Gaming.Input for reports instead of receiving a copy.

use std::collections::HashMap;
use std::mem::size_of;
use std::sync::{Arc, Mutex, OnceLock, Weak};

use windows::Win32::Foundation::{HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::{
    GetRawInputData, GetRawInputDeviceInfoW, GetRawInputDeviceList, HRAWINPUT, RAWINPUT,
    RAWINPUTDEVICE, RAWINPUTDEVICELIST, RID_DEVICE_INFO, RID_INPUT, RIDEV_DEVNOTIFY,
    RIDEV_INPUTSINK, RIDI_DEVICEINFO, RIM_TYPEHID, RegisterRawInputDevices,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, HWND_MESSAGE, MSG,
    RegisterClassW, TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_INPUT,
    WM_INPUT_DEVICE_CHANGE, WNDCLASSW,
};
use windows::core::w;

use super::{Sample, Target, parse};

struct Subscription {
    target: Target,
    sample: Weak<Mutex<Sample>>,
}

static SUBSCRIPTIONS: OnceLock<Mutex<Vec<Subscription>>> = OnceLock::new();
static HUB: OnceLock<()> = OnceLock::new();

pub(super) fn subscribe(target: Target, sample: &Arc<Mutex<Sample>>) {
    SUBSCRIPTIONS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .push(Subscription {
            target,
            sample: Arc::downgrade(sample),
        });
    HUB.get_or_init(|| {
        if let Err(e) = std::thread::Builder::new()
            .name("touchpad-raw-input".into())
            .spawn(run)
        {
            log::warn!("Horizon: touchpad Raw Input: {e}");
        }
    });
}

fn run() {
    if let Err(e) = unsafe { message_loop() } {
        log::warn!("Horizon: touchpad Raw Input: {e}");
    }
}

unsafe fn message_loop() -> windows::core::Result<()> {
    let module = unsafe { GetModuleHandleW(None)? };
    let instance = HINSTANCE(module.0);
    let class_name = w!("HorizonTouchpadRawInput");
    let class = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: instance,
        lpszClassName: class_name,
        ..Default::default()
    };
    if unsafe { RegisterClassW(&class) } == 0 {
        return Err(windows::core::Error::from_thread());
    }
    let window = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class_name,
            class_name,
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(instance),
            None,
        )?
    };
    let device = RAWINPUTDEVICE {
        usUsagePage: 0x01,
        usUsage: 0x05,
        dwFlags: RIDEV_INPUTSINK | RIDEV_DEVNOTIFY,
        hwndTarget: window,
    };
    unsafe { RegisterRawInputDevices(&[device], size_of::<RAWINPUTDEVICE>() as u32)? };
    log::info!("Horizon: touchpad: Windows Raw Input ready");

    let mut message = MSG::default();
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.as_bool() {
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    Ok(())
}

thread_local! {
    static TARGETS: std::cell::RefCell<HashMap<usize, Target>> =
        std::cell::RefCell::new(HashMap::new());
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_INPUT => unsafe { input(HRAWINPUT(lparam.0 as *mut _)) },
        WM_INPUT_DEVICE_CHANGE => {
            TARGETS.with(|targets| targets.borrow_mut().clear());
            clear();
        }
        _ => {}
    }
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

unsafe fn input(handle: HRAWINPUT) {
    let mut bytes = 0;
    let header_size = size_of::<windows::Win32::UI::Input::RAWINPUTHEADER>() as u32;
    if unsafe { GetRawInputData(handle, RID_INPUT, None, &mut bytes, header_size) } == u32::MAX
        || bytes < size_of::<RAWINPUT>() as u32
    {
        return;
    }
    // `RAWINPUT` needs pointer alignment; a byte Vec does not promise it.
    let words = bytes.div_ceil(size_of::<usize>() as u32) as usize;
    let mut storage = vec![0usize; words];
    let got = unsafe {
        GetRawInputData(
            handle,
            RID_INPUT,
            Some(storage.as_mut_ptr().cast()),
            &mut bytes,
            header_size,
        )
    };
    if got == u32::MAX || got < size_of::<RAWINPUT>() as u32 {
        return;
    }
    let raw = unsafe { &*storage.as_ptr().cast::<RAWINPUT>() };
    if raw.header.dwType != RIM_TYPEHID.0 {
        return;
    }
    let Some(target) = target(raw.header.hDevice) else {
        return;
    };
    // Keep this borrowed from `storage`: `bRawData` is the first byte of a variable-length
    // tail, so copying RAWHID would leave the pointer aimed at a one-byte local copy.
    let hid = unsafe { &raw.data.hid };
    let report_size = hid.dwSizeHid as usize;
    let report_count = hid.dwCount as usize;
    if report_size == 0 {
        return;
    }
    let data = hid.bRawData.as_ptr();
    let Some(data_offset) = (data as usize).checked_sub(storage.as_ptr() as usize) else {
        return;
    };
    let Some(data_bytes) = report_size.checked_mul(report_count) else {
        return;
    };
    if data_offset
        .checked_add(data_bytes)
        .is_none_or(|end| end > got as usize)
    {
        return;
    }
    for index in 0..report_count {
        let report =
            unsafe { std::slice::from_raw_parts(data.add(index * report_size), report_size) };
        let parsed = parse(target.vendor, target.product, report);
        if let Some(sample) = parsed {
            publish(target, sample);
        }
    }
}

fn clear() {
    let mut subscriptions = SUBSCRIPTIONS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    subscriptions.retain(|subscription| {
        let Some(sample) = subscription.sample.upgrade() else {
            return false;
        };
        *sample.lock().unwrap_or_else(|p| p.into_inner()) = Sample::default();
        true
    });
}

fn publish(target: Target, now: Sample) {
    let mut subscriptions = SUBSCRIPTIONS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    subscriptions.retain(|subscription| {
        let Some(sample) = subscription.sample.upgrade() else {
            return false;
        };
        if subscription.target == target {
            super::store(&sample, now);
        }
        true
    });
}

fn target(device: HANDLE) -> Option<Target> {
    let key = device.0 as usize;
    TARGETS.with(|targets| {
        if let Some(target) = targets.borrow().get(&key).copied() {
            return Some(target);
        }
        let all = unsafe { targets_now() };
        *targets.borrow_mut() = all;
        targets.borrow().get(&key).copied()
    })
}

/// Raw Input's gamepads in system enumeration order. This mirrors the model/index naming used by
/// the gamepad backend and keeps identical pads separate.
unsafe fn targets_now() -> HashMap<usize, Target> {
    let mut count = 0;
    if unsafe { GetRawInputDeviceList(None, &mut count, size_of::<RAWINPUTDEVICELIST>() as u32) }
        == u32::MAX
    {
        return HashMap::new();
    }
    let mut devices = vec![RAWINPUTDEVICELIST::default(); count as usize];
    let got = unsafe {
        GetRawInputDeviceList(
            Some(devices.as_mut_ptr()),
            &mut count,
            size_of::<RAWINPUTDEVICELIST>() as u32,
        )
    };
    if got == u32::MAX {
        return HashMap::new();
    }
    let mut next: HashMap<(u16, u16), usize> = HashMap::new();
    let mut targets = HashMap::new();
    for device in devices.into_iter().take(got as usize) {
        if device.dwType != RIM_TYPEHID {
            continue;
        }
        let Some((vendor, product)) = (unsafe { device_ids(device.hDevice) }) else {
            continue;
        };
        if !crate::dualshock::is_dualshock(vendor, product) && !crate::is_dualsense(vendor, product)
        {
            continue;
        }
        let index = next.entry((vendor, product)).or_default();
        targets.insert(
            device.hDevice.0 as usize,
            Target::new(vendor, product, *index),
        );
        *index += 1;
    }
    targets
}

unsafe fn device_ids(device: HANDLE) -> Option<(u16, u16)> {
    let mut info = RID_DEVICE_INFO {
        cbSize: size_of::<RID_DEVICE_INFO>() as u32,
        ..Default::default()
    };
    let mut bytes = info.cbSize;
    if unsafe {
        GetRawInputDeviceInfoW(
            Some(device),
            RIDI_DEVICEINFO,
            Some((&mut info as *mut RID_DEVICE_INFO).cast()),
            &mut bytes,
        )
    } == u32::MAX
        || info.dwType != RIM_TYPEHID
    {
        return None;
    }
    let hid = unsafe { info.Anonymous.hid };
    (hid.usUsagePage == 1 && hid.usUsage == 5).then_some((
        u16::try_from(hid.dwVendorId).ok()?,
        u16::try_from(hid.dwProductId).ok()?,
    ))
}
