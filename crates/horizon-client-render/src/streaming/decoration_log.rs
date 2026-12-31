//! The order chunks were decorated in, for a developer: with `HORIZON_DECORATION_LOG` set to a file, each
//! line has a streamer's number and either a chunk it decorated (`d x z`) or the area it ranked the rest of
//! its chunks for (`r x z radius slots`). Chunks whose decorations can write to the same blocks are decorated
//! in the order of their lines, so the CPU can make the same world from them
//! (`tools/decoration_replay.py`).
use std::{
    fs::File,
    io::Write,
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicU32, Ordering::Relaxed},
    },
};

static LOG: LazyLock<Option<Mutex<File>>> = LazyLock::new(|| {
    let path = std::env::var_os("HORIZON_DECORATION_LOG")?;
    File::create(path).ok().map(Mutex::new)
});
static STREAMERS: AtomicU32 = AtomicU32::new(1);

fn line(line: std::fmt::Arguments<'_>) {
    if let Some(log) = &*LOG {
        let mut log = log.lock().unwrap_or_else(|e| e.into_inner());
        // A lost line shows in the replay.
        let _ = log.write_fmt(line);
    }
}
pub(super) fn decorated(streamer: u32, x: i32, z: i32) {
    line(format_args!("{streamer} d {x} {z}\n"));
}
pub(super) fn ranked(streamer: &mut u32, (x, z): (i32, i32), radius: i32, slots: u64) {
    if LOG.is_some() && *streamer == 0 {
        *streamer = STREAMERS.fetch_add(1, Relaxed);
    }
    line(format_args!("{streamer} r {x} {z} {radius} {slots}\n"));
}
