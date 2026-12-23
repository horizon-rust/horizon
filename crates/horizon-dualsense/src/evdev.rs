//! Vibration through a Linux event device that takes `FF_RUMBLE` and nothing else
//! (docs/controllers.md "Rumble"). Gilrs only vibrates pads that also list the periodic effects
//! and a gain, which the kernel adds for every real pad's driver. A pad made in user space lists
//! what its maker asked for: Steam Input's virtual pad (28de:11ff) says `FF_RUMBLE` alone.
//!
//! The end of a vibration is written too. A user-space pad has to keep the effect's own length
//! itself, and Steam's doesn't: it goes on until it is told to stop
//! (<https://github.com/ValveSoftware/steam-for-linux/issues/13997>).
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

const EV_FF: u16 = 0x15;
const FF_RUMBLE: u16 = 0x50;
/// Room for `FF_MAX` (0x7f).
type FfBits = [u8; 16];
const EVIOCGBIT_FF: libc::Ioctl = libc::_IOR::<FfBits>(b'E' as u32, 0x20 + EV_FF as u32);
const EVIOCSFF: libc::Ioctl = libc::_IOW::<libc::ff_effect>(b'E' as u32, 0x80);

/// One vibration: the two motors' levels and how long they run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pulse {
    pub strong: u16,
    pub weak: u16,
    pub length: Duration,
}

/// An open event device and the thread that writes to it: uploading an effect to a user-space
/// pad waits for its maker's answer. Dropped, the vibration stops.
pub struct Link {
    pulses: Sender<Pulse>,
}

impl Link {
    /// Open the event device at `path`; an error when it can't be written to or takes no
    /// `FF_RUMBLE`.
    pub fn open(path: &Path) -> io::Result<Link> {
        let file = OpenOptions::new().write(true).open(path)?;
        if !takes_rumble(&ff_bits(&file)?) {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "it lists no FF_RUMBLE",
            ));
        }
        let (pulses, receiver) = mpsc::channel();
        std::thread::Builder::new()
            .name("pad rumble".into())
            .spawn(move || run(&mut Device { file, effect: -1 }, &receiver))?;
        Ok(Link { pulses })
    }

    /// Add a vibration to those playing.
    pub fn play(&self, pulse: Pulse) {
        // A closed channel is a pad that went away; the thread has said so.
        let _ = self.pulses.send(pulse);
    }
}

fn takes_rumble(bits: &FfBits) -> bool {
    bits[usize::from(FF_RUMBLE / 8)] & (1 << (FF_RUMBLE % 8)) != 0
}

fn ff_bits(file: &File) -> io::Result<FfBits> {
    let mut bits = FfBits::default();
    // SAFETY: the request carries the buffer's size, so the kernel writes at most that much.
    let result = unsafe { libc::ioctl(file.as_raw_fd(), EVIOCGBIT_FF, bits.as_mut_ptr()) };
    if result < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(bits)
}

/// What the thread drives: the event device, or a test's record of it.
trait Motors {
    fn play(&mut self, pulse: Pulse) -> io::Result<()>;
    fn stop(&mut self) -> io::Result<()>;
}

/// Play what arrives until the sender or the pad is gone. Vibrations that overlap add up, as
/// gilrs' do. The first failure is logged.
fn run(motors: &mut impl Motors, pulses: &Receiver<Pulse>) {
    let mut playing: Vec<(Pulse, Instant)> = Vec::new();
    let mut failed = false;
    let mut next = pulses.recv().ok();
    let mut open = next.is_some();
    while open {
        let now = Instant::now();
        playing.extend(next.take().map(|pulse| (pulse, now + pulse.length)));
        playing.retain(|(_, end)| *end > now);
        let result = match playing.iter().map(|(_, end)| *end).max() {
            Some(last) => motors.play(Pulse {
                strong: sum(playing.iter().map(|(pulse, _)| pulse.strong)),
                weak: sum(playing.iter().map(|(pulse, _)| pulse.weak)),
                length: last - now,
            }),
            None => motors.stop(),
        };
        if let Err(e) = result {
            if !std::mem::replace(&mut failed, true) {
                log::warn!("Controller vibration: the event device refused it: {e}");
            }
            if e.raw_os_error() == Some(libc::ENODEV) {
                return;
            }
        }
        let received = match playing.iter().map(|(_, end)| *end).min() {
            Some(first) => pulses.recv_timeout(first.saturating_duration_since(Instant::now())),
            None => pulses.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        open = received != Err(RecvTimeoutError::Disconnected);
        next = received.ok();
    }
    if !playing.is_empty() {
        let _ = motors.stop();
    }
}

fn sum(levels: impl Iterator<Item = u16>) -> u16 {
    levels.fold(0, u16::saturating_add)
}

struct Device {
    file: File,
    /// The uploaded effect, -1 before the first. One is enough: each vibration rewrites it.
    /// Closing the file removes it.
    effect: i16,
}

impl Device {
    fn upload(&mut self, pulse: Pulse) -> io::Result<()> {
        // SAFETY: `ff_effect` is plain integers, for which zero is a value.
        let mut effect: libc::ff_effect = unsafe { std::mem::zeroed() };
        effect.type_ = FF_RUMBLE;
        effect.id = self.effect;
        effect.replay.length = u16::try_from(pulse.length.as_millis()).unwrap_or(u16::MAX);
        let levels = libc::ff_rumble_effect {
            strong_magnitude: pulse.strong,
            weak_magnitude: pulse.weak,
        };
        // SAFETY: `u` stands for the C union, whose size and alignment cover `ff_rumble_effect`;
        // the ioctl reads and writes one `ff_effect`.
        let result = unsafe {
            (&raw mut effect.u)
                .cast::<libc::ff_rumble_effect>()
                .write(levels);
            libc::ioctl(self.file.as_raw_fd(), EVIOCSFF, &raw mut effect)
        };
        if result < 0 {
            return Err(io::Error::last_os_error());
        }
        self.effect = effect.id;
        Ok(())
    }

    fn run_effect(&mut self, times: i32) -> io::Result<()> {
        // SAFETY: `input_event` is plain integers, for which zero is a value.
        let mut event: libc::input_event = unsafe { std::mem::zeroed() };
        event.type_ = EV_FF;
        event.code = self.effect as u16;
        event.value = times;
        // SAFETY: the bytes of `event`, zeroed whole above, for as long as it lives.
        let bytes = unsafe {
            std::slice::from_raw_parts(
                (&raw const event).cast::<u8>(),
                size_of::<libc::input_event>(),
            )
        };
        self.file.write_all(bytes)
    }
}

impl Motors for Device {
    fn play(&mut self, pulse: Pulse) -> io::Result<()> {
        if let Err(e) = self.upload(pulse) {
            // The kernel no longer knows the effect: upload it as a new one, as SDL does.
            if self.effect < 0 || e.raw_os_error() != Some(libc::EINVAL) {
                return Err(e);
            }
            self.effect = -1;
            self.upload(pulse)?;
        }
        self.run_effect(1)
    }

    fn stop(&mut self) -> io::Result<()> {
        if self.effect < 0 {
            return Ok(());
        }
        self.run_effect(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The levels written, in order; `None` is a stop.
    #[derive(Default)]
    struct Written(Vec<Option<(u16, u16)>>);

    impl Motors for Written {
        fn play(&mut self, pulse: Pulse) -> io::Result<()> {
            self.0.push(Some((pulse.strong, pulse.weak)));
            Ok(())
        }
        fn stop(&mut self) -> io::Result<()> {
            self.0.push(None);
            Ok(())
        }
    }

    fn pulse(strong: u16, weak: u16, millis: u64) -> Pulse {
        Pulse {
            strong,
            weak,
            length: Duration::from_millis(millis),
        }
    }

    /// `B: FF=` in /proc/bus/input/devices, high word first.
    fn listed(high: u64, low: u64) -> FfBits {
        let mut bits = FfBits::default();
        bits[..8].copy_from_slice(&low.to_le_bytes());
        bits[8..].copy_from_slice(&high.to_le_bytes());
        bits
    }

    #[test]
    fn steams_virtual_pad_takes_rumble() {
        assert!(takes_rumble(&listed(0x10000, 0)), "Steam's: FF=10000 0");
        assert!(
            takes_rumble(&listed(0x1_0703_0000, 0)),
            "a real pad's driver: FF=107030000 0"
        );
        assert!(!takes_rumble(&listed(0, 0)));
        assert!(!takes_rumble(&listed(0x1_0702_0000, 0)), "no FF_RUMBLE");
    }

    #[test]
    fn a_vibration_is_told_to_stop_when_its_time_is_up() {
        let (sender, receiver) = mpsc::channel();
        let game = std::thread::spawn(move || {
            sender.send(pulse(60_000, 10_000, 20)).unwrap();
            // Longer than the pulse, with the pad still in use.
            std::thread::sleep(Duration::from_millis(400));
        });
        let mut written = Written::default();
        run(&mut written, &receiver);
        game.join().unwrap();
        assert_eq!(written.0, [Some((60_000, 10_000)), None]);
    }

    #[test]
    fn overlapping_vibrations_add_up_and_the_longer_one_plays_on() {
        let (sender, receiver) = mpsc::channel();
        sender.send(pulse(40_000, 100, 600)).unwrap();
        sender.send(pulse(40_000, 200, 200)).unwrap();
        let game = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(1500));
            drop(sender);
        });
        let mut written = Written::default();
        run(&mut written, &receiver);
        game.join().unwrap();
        assert_eq!(
            written.0,
            [
                Some((40_000, 100)),
                Some((65_535, 300)),
                Some((40_000, 100)),
                None
            ]
        );
    }

    #[test]
    fn letting_go_of_the_pad_stops_it_mid_vibration() {
        let (sender, receiver) = mpsc::channel();
        sender.send(pulse(1, 1, 60_000)).unwrap();
        drop(sender);
        let mut written = Written::default();
        run(&mut written, &receiver);
        assert_eq!(written.0, [Some((1, 1)), None]);
    }
}
