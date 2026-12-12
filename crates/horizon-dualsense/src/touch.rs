//! A DualShock 4's or DualSense's touchpad, read from the pad's own HID input reports
//! (docs/controllers.md "Touchpad"). gilrs exposes neither the surface nor its click. Windows
//! receives a copy through Raw Input; elsewhere the pad is opened shared.
//!
//! The offsets follow SDL's `SDL_hidapi_ps4.c` and `SDL_hidapi_ps5.c`: the same reports the pad
//! already sends, one byte in after the report ID over USB and further in over Bluetooth.

#[cfg(not(windows))]
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
#[cfg(not(windows))]
use std::thread::JoinHandle;
#[cfg(not(windows))]
use std::time::Duration;

#[cfg(not(windows))]
use hidapi::{BusType, HidApi, HidDevice};

#[cfg(windows)]
mod raw_windows;

/// Where the touchpad is, and whether it is clicked. `at` is `[x, y]` in 0..1 (right and down)
/// while a finger is on the surface, `None` once it lifts.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sample {
    pub at: Option<[f32; 2]>,
    pub clicked: bool,
    /// Gyro X/Y/Z, normalized from the controller's signed sensor words.
    pub motion: [f32; 3],
    /// How many times a finger has landed on the surface, counted across every report the
    /// reader saw. A lift and a new touch between two reads still change it, so the client can
    /// tell them from a slide.
    pub landings: u64,
}

/// Which pad a reader follows: its ids, and which of several identical pads it is in the
/// system's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub vendor: u16,
    pub product: u16,
    pub index: usize,
}

impl Target {
    /// The pad with these ids, the `index`-th of its model in the order the system lists them.
    pub fn new(vendor: u16, product: u16, index: usize) -> Target {
        Target {
            vendor,
            product,
            index,
        }
    }
}

/// A pad's touchpad reader: a thread reading its reports into a shared sample.
pub struct Reader {
    target: Target,
    sample: Arc<Mutex<Sample>>,
    #[cfg(not(windows))]
    /// Dropped to end the thread (its read sees the channel closed).
    stop: Option<Sender<()>>,
    #[cfg(not(windows))]
    thread: Option<JoinHandle<()>>,
}

impl Reader {
    /// Start reading `target`'s touchpad. The pad is opened until it is there, and reopened if
    /// it goes to sleep or is unplugged.
    pub fn start(target: Target) -> Reader {
        let sample = Arc::new(Mutex::new(Sample::default()));
        #[cfg(windows)]
        {
            raw_windows::subscribe(target, &sample);
            Reader { target, sample }
        }
        #[cfg(not(windows))]
        {
            let theirs = Arc::clone(&sample);
            let (stop, stopped) = mpsc::channel();
            let thread = std::thread::Builder::new()
                .name("touchpad".into())
                .spawn(move || run(target, theirs, stopped))
                .map_err(|e| log::warn!("Horizon: touchpad: {e}"))
                .ok();
            Reader {
                target,
                sample,
                stop: Some(stop),
                thread,
            }
        }
    }

    /// The pad this reader follows.
    pub fn target(&self) -> Target {
        self.target
    }

    /// Where the touchpad was at the last report, and whether it was clicked.
    pub fn sample(&self) -> Sample {
        *self.sample.lock().unwrap_or_else(|p| p.into_inner())
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        #[cfg(not(windows))]
        {
            // Closing the channel ends the thread, which releases the pad first.
            self.stop = None;
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }
}

#[cfg(not(windows))]
/// How long a read waits before the thread looks for the stop signal, in milliseconds.
const READ_MILLIS: i32 = 20;
#[cfg(not(windows))]
/// How long to wait before looking for a pad that is not there.
const RETRY: Duration = Duration::from_millis(250);

#[cfg(not(windows))]
fn run(target: Target, sample: Arc<Mutex<Sample>>, stop: Receiver<()>) {
    let mut api = match HidApi::new() {
        Ok(api) => api,
        Err(e) => {
            log::warn!("Horizon: touchpad: {e}");
            return;
        }
    };
    let mut waiting = false;
    loop {
        let _ = api.refresh_devices();
        let Some(info) = find(&api, target) else {
            if !waiting {
                waiting = true;
                log::info!(
                    "Horizon: touchpad: waiting for {:04x}:{:04x}",
                    target.vendor,
                    target.product
                );
            }
            if wait(&stop) {
                return;
            }
            continue;
        };
        let device = match info.open_device(&api) {
            Ok(device) => device,
            Err(e) => {
                // No access (Linux without a udev rule): touch stays off.
                if !waiting {
                    waiting = true;
                    log::info!("Horizon: the touchpad can't be read: {e}");
                }
                if wait(&stop) {
                    return;
                }
                continue;
            }
        };
        waiting = false;
        if read_loop(&device, target, &sample, &stop) {
            return;
        }
        // The pad went: no finger on a surface that is not there.
        *sample.lock().unwrap_or_else(|p| p.into_inner()) = Sample::default();
    }
}

#[cfg(not(windows))]
/// Read the open pad until it goes or the reader is dropped; `true` when it is dropped.
fn read_loop(
    device: &HidDevice,
    target: Target,
    sample: &Mutex<Sample>,
    stop: &Receiver<()>,
) -> bool {
    let mut buf = [0u8; 128];
    loop {
        match device.read_timeout(&mut buf, READ_MILLIS) {
            Ok(0) => {}
            Ok(n) => {
                if let Some(now) = parse(target.vendor, target.product, &buf[..n]) {
                    store(sample, now);
                }
            }
            // Gone (unplugged, asleep): open it again.
            Err(_) => return false,
        }
        match stop.try_recv() {
            Ok(()) | Err(TryRecvError::Disconnected) => return true,
            Err(TryRecvError::Empty) => {}
        }
    }
}

#[cfg(not(windows))]
/// Wait for a pad to appear, or `true` when the reader is dropped first.
fn wait(stop: &Receiver<()>) -> bool {
    matches!(
        stop.recv_timeout(RETRY),
        Ok(()) | Err(RecvTimeoutError::Disconnected)
    )
}

#[cfg(not(windows))]
/// The `target`-th pad in the system's list. The gamepad collection leads the matches (a Sony
/// pad also lists a vendor-specific interface), wired ones before a stale Bluetooth entry.
fn find<'a>(api: &'a HidApi, target: Target) -> Option<&'a hidapi::DeviceInfo> {
    let mut pads: Vec<&hidapi::DeviceInfo> = api
        .device_list()
        .filter(|d| d.vendor_id() == target.vendor && d.product_id() == target.product)
        .collect();
    pads.sort_by_key(|d| {
        let gamepad = d.usage_page() == 1 && d.usage() == 5;
        (!gamepad, matches!(d.bus_type(), BusType::Bluetooth))
    });
    pads.get(target.index).or_else(|| pads.first()).copied()
}

/// A report from a pad with these ids, as a sample (`None`: another report, or one without a
/// touchpad).
pub fn parse(vendor: u16, product: u16, report: &[u8]) -> Option<Sample> {
    if crate::dualshock::is_dualshock(vendor, product) {
        dualshock(report)
    } else if crate::is_dualsense(vendor, product) {
        dualsense(report)
    } else {
        None
    }
}

/// A DualShock 4's report: USB state 0x01, or Bluetooth states 0x11..=0x19 with two extra bytes
/// before the packet.
pub fn dualshock(report: &[u8]) -> Option<Sample> {
    let packet = match report {
        [0x01, packet @ ..] => packet,
        [0x11..=0x19, _, _, packet @ ..] => packet,
        _ => return None,
    };
    // Buttons and hat at 4..7; the touchpad's click is bit 1 of the third.
    let clicked = packet.get(6).is_some_and(|b| b & 0x02 != 0);
    let at = finger(
        *packet.get(34)?,
        packet.get(35..38)?,
        *packet.get(38)?,
        packet.get(39..42)?,
        1920.0,
        920.0,
    );
    Some(Sample {
        at,
        clicked,
        motion: gyro(packet, 12),
        landings: 0,
    })
}

/// A DualSense's report: USB state 0x01 (the simple report of 10 or 78 bytes has no touchpad),
/// or Bluetooth's enhanced state 0x31 with one extra byte.
pub fn dualsense(report: &[u8]) -> Option<Sample> {
    let packet = match report {
        [0x01, packet @ ..] if packet.len() != 9 && packet.len() != 77 => packet,
        [0x31, _, packet @ ..] => packet,
        _ => return None,
    };
    let clicked = packet.get(9).is_some_and(|b| b & 0x04 != 0);
    let at = finger(
        *packet.get(32)?,
        packet.get(33..36)?,
        *packet.get(36)?,
        packet.get(37..40)?,
        1920.0,
        1070.0,
    );
    Some(Sample {
        at,
        clicked,
        motion: gyro(packet, 15),
        landings: 0,
    })
}

/// Store `now` in a reader's shared sample, counting a landing: a report with a finger where
/// the one before it had none is a new touch, even when the client read none of the reports in
/// between.
pub(super) fn store(sample: &Mutex<Sample>, now: Sample) {
    let mut shared = sample.lock().unwrap_or_else(|p| p.into_inner());
    let landings = shared.landings + u64::from(now.at.is_some() && shared.at.is_none());
    *shared = Sample { landings, ..now };
}

/// Read three little-endian signed gyro words. The values are normalized so the client can apply
/// one sensitivity curve to DS4 and DualSense reports without claiming a unit calibration.
fn gyro(packet: &[u8], offset: usize) -> [f32; 3] {
    let mut out = [0.0; 3];
    for (axis, value) in out.iter_mut().enumerate() {
        let i = offset + axis * 2;
        let Some(bytes) = packet.get(i..i + 2) else {
            return [0.0; 3];
        };
        *value = f32::from(i16::from_le_bytes([bytes[0], bytes[1]])) / 32768.0;
    }
    out
}

/// The first finger down on the surface, from its counter and three data bytes: the 12-bit x
/// and y, scaled to 0..1. A counter with its high bit set means that finger is not down.
fn finger(
    counter1: u8,
    data1: &[u8],
    counter2: u8,
    data2: &[u8],
    scale_x: f32,
    scale_y: f32,
) -> Option<[f32; 2]> {
    let data = if counter1 & 0x80 == 0 {
        data1
    } else if counter2 & 0x80 == 0 {
        data2
    } else {
        return None;
    };
    let x = u16::from(data[0]) | (u16::from(data[1] & 0x0f) << 8);
    let y = u16::from(data[1] >> 4) | (u16::from(data[2]) << 4);
    Some([
        (f32::from(x) / scale_x).clamp(0.0, 1.0),
        (f32::from(y) / scale_y).clamp(0.0, 1.0),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    const SONY: u16 = crate::SONY;
    const DS4: u16 = 0x09cc;
    const DS5: u16 = crate::DUALSENSE;

    /// A DualShock 4 USB report with the touch at `x`, `y` (raw 12-bit) and `clicked`, or no
    /// finger when `x` is `None`.
    fn ds4_usb(x: Option<u16>, y: u16, clicked: bool) -> Vec<u8> {
        let mut r = vec![0u8; 64];
        r[0] = 0x01;
        if clicked {
            r[7] = 0x02;
        }
        if let Some(x) = x {
            r[35] = 0x04;
            r[36] = x as u8;
            r[37] = (((x >> 8) & 0x0f) as u8) | (((y & 0x0f) as u8) << 4);
            r[38] = (y >> 4) as u8;
        } else {
            r[35] = 0x80;
        }
        r[39] = 0x80;
        r
    }

    /// The same over Bluetooth: 0x11 and two extra bytes.
    fn ds4_bt(x: Option<u16>, y: u16, clicked: bool) -> Vec<u8> {
        let usb = ds4_usb(x, y, clicked);
        let mut r = vec![0u8; 78];
        r[0] = 0x11;
        r[1] = 0xc0;
        r[2] = 0x01;
        r[3..3 + usb.len() - 1].copy_from_slice(&usb[1..]);
        r
    }

    /// A DualSense USB report with the touch at `x`, `y` (raw 12-bit) and `clicked`.
    fn ds5_usb(x: Option<u16>, y: u16, clicked: bool) -> Vec<u8> {
        let mut r = vec![0u8; 64];
        r[0] = 0x01;
        if clicked {
            r[10] = 0x04;
        }
        if let Some(x) = x {
            r[33] = 0x04;
            r[34] = x as u8;
            r[35] = (((x >> 8) & 0x0f) as u8) | (((y & 0x0f) as u8) << 4);
            r[36] = (y >> 4) as u8;
        } else {
            r[33] = 0x80;
        }
        r[37] = 0x80;
        r
    }

    /// The same over Bluetooth's enhanced mode: 0x31 and one extra byte.
    fn ds5_bt(x: Option<u16>, y: u16, clicked: bool) -> Vec<u8> {
        let usb = ds5_usb(x, y, clicked);
        let mut r = vec![0u8; 78];
        r[0] = 0x31;
        r[1] = 0x02;
        r[2..2 + usb.len() - 1].copy_from_slice(&usb[1..]);
        r
    }

    #[test]
    fn a_dualshock4_places_the_finger_over_usb_and_bluetooth() {
        // The centre of the surface: 960 of 1920, 460 of 920.
        let usb = dualshock(&ds4_usb(Some(960), 460, false)).unwrap();
        assert_eq!(usb.at, Some([0.5, 0.5]));
        assert!(!usb.clicked);
        let bt = dualshock(&ds4_bt(Some(960), 460, false)).unwrap();
        assert_eq!(bt.at, Some([0.5, 0.5]));
    }

    #[test]
    fn a_dualsense_places_the_finger_over_usb_and_bluetooth() {
        // 960 of 1920, 535 of 1070.
        let usb = dualsense(&ds5_usb(Some(960), 535, false)).unwrap();
        assert_eq!(usb.at, Some([0.5, 0.5]));
        let bt = dualsense(&ds5_bt(Some(960), 535, false)).unwrap();
        assert_eq!(bt.at, Some([0.5, 0.5]));
    }

    #[test]
    fn the_click_is_the_touchpads_button() {
        assert!(dualshock(&ds4_usb(Some(0), 0, true)).unwrap().clicked);
        assert!(!dualshock(&ds4_usb(Some(0), 0, false)).unwrap().clicked);
        assert!(dualsense(&ds5_usb(Some(0), 0, true)).unwrap().clicked);
        assert!(!dualsense(&ds5_bt(Some(0), 0, false)).unwrap().clicked);
    }

    #[test]
    fn reads_gyro_axes_from_both_families() {
        let mut ds4 = ds4_usb(Some(0), 0, false);
        ds4[13..15].copy_from_slice(&16384i16.to_le_bytes());
        ds4[15..17].copy_from_slice(&(-8192i16).to_le_bytes());
        assert_eq!(dualshock(&ds4).unwrap().motion, [0.5, -0.25, 0.0]);

        let mut ds5 = ds5_usb(Some(0), 0, false);
        ds5[16..18].copy_from_slice(&8192i16.to_le_bytes());
        assert_eq!(dualsense(&ds5).unwrap().motion, [0.25, 0.0, 0.0]);
    }

    #[test]
    fn a_landing_the_client_never_saw_empty_still_counts() {
        let sample = Mutex::new(Sample::default());
        for (at, want) in [
            (Some([0.2, 0.2]), 1),
            (Some([0.3, 0.3]), 1), // a slide, not a new touch
            (None, 1),             // lifted
            (Some([0.8, 0.8]), 2), // touched again, elsewhere: the jump is no slide
        ] {
            store(
                &sample,
                Sample {
                    at,
                    ..Sample::default()
                },
            );
            assert_eq!(sample.lock().unwrap().landings, want, "{at:?}");
        }
    }

    #[test]
    fn a_lifted_finger_is_no_position_and_a_second_one_still_is() {
        assert_eq!(dualshock(&ds4_usb(None, 0, false)).unwrap().at, None);
        assert_eq!(dualsense(&ds5_usb(None, 0, false)).unwrap().at, None);
        // The first finger lifts, the second stays: its place is the one reported.
        let mut r = ds4_usb(Some(960), 460, false);
        r[35] = 0x80;
        r[39] = 0x04;
        r[40] = 480u16 as u8;
        r[41] = (1) | ((230 & 0x0f) as u8) << 4;
        r[42] = (230 >> 4) as u8;
        assert_eq!(dualshock(&r).unwrap().at, Some([0.25, 0.25]));
    }

    #[test]
    fn a_dualsenses_simple_report_carries_no_touchpad() {
        let mut simple = vec![0u8; 10];
        simple[0] = 0x01;
        assert_eq!(dualsense(&simple), None);
        let mut bluetooth = vec![0u8; 78];
        bluetooth[0] = 0x01;
        assert_eq!(dualsense(&bluetooth), None);
    }

    #[test]
    fn another_reports_id_is_not_a_touchpad() {
        assert_eq!(dualshock(&[0x05, 0, 0]), None);
        assert_eq!(dualsense(&[0x02, 0, 0]), None);
        assert_eq!(parse(SONY, DS4, &[0x05, 0, 0]), None);
        assert_eq!(parse(SONY, DS5, &[0x02, 0, 0]), None);
        assert_eq!(parse(0x045e, 0x0b12, &ds4_usb(Some(0), 0, false)), None);
    }

    #[test]
    fn each_family_is_read_the_way_its_id_says() {
        assert!(parse(SONY, DS4, &ds4_usb(Some(960), 460, true)).is_some());
        assert!(parse(SONY, DS5, &ds5_usb(Some(960), 535, true)).is_some());
        // Another maker's pad, whatever its report looks like, is not one.
        assert_eq!(parse(0x045e, 0x0b12, &ds5_usb(Some(960), 535, true)), None);
        assert_eq!(parse(0x045e, 0x0b12, &ds4_usb(Some(960), 460, true)), None);
    }

    #[test]
    fn a_position_past_the_surface_stays_on_it() {
        // 4095 of 1920 clamps to the right edge; 4095 of 920 past the bottom.
        assert_eq!(
            dualshock(&ds4_usb(Some(4095), 4095, false)).unwrap().at,
            Some([1.0, 1.0])
        );
    }
}
