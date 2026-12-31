//! The order chunks were decorated in, for a developer: with `HORIZON_DECORATION_LOG` set to a file, each
//! line has a streamer's number and either a decoration it got back (`d x z`) or the area the streamer
//! ranked the rest of its chunks for (`r x z radius slots`). Chunks whose decorations can write to the same
//! blocks never decorate at once, so their lines are in their order and the CPU can make the same world from
//! them (`tools/decoration_replay.py`).
use std::{
    fs::File,
    io::Write,
    sync::{
        LazyLock, Mutex, OnceLock,
        atomic::{AtomicU32, Ordering::Relaxed},
    },
};

static LOG: LazyLock<Option<Mutex<File>>> = LazyLock::new(|| {
    let path = std::env::var_os("HORIZON_DECORATION_LOG")?;
    File::create(path).ok().map(Mutex::new)
});
static STREAMERS: AtomicU32 = AtomicU32::new(1);

/// A streamer's number in the log, which it gets with its first line.
#[derive(Default)]
pub(super) struct DecorationLog(OnceLock<u32>);

impl DecorationLog {
    fn line(&self, line: std::fmt::Arguments<'_>) {
        if let Some(log) = &*LOG {
            let streamer = self.0.get_or_init(|| STREAMERS.fetch_add(1, Relaxed));
            let mut log = log.lock().unwrap_or_else(|e| e.into_inner());
            // A lost line shows in the replay.
            let _ = writeln!(log, "{streamer} {line}");
        }
    }
    /// Call where the result is accepted: one that shutdown leaves out is not in the save either.
    pub(super) fn decorated(&self, x: i32, z: i32) {
        self.line(format_args!("d {x} {z}"));
    }
    pub(super) fn ranked(&self, (x, z): (i32, i32), radius: i32, slots: u64) {
        self.line(format_args!("r {x} {z} {radius} {slots}"));
    }
}
