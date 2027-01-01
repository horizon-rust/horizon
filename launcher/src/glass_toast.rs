//! What the launcher just did, said for 4.2 s (the mockup's `say`): a small card at the window's
//! top right.
//!
//! Any handler can say something, even one with only `&mut App`: the line waits here and the
//! launcher's drain (every 80 ms) draws it, then lets it go.

use super::*;
use crate::glass_ui::{self as ui, white};
use horizon_theme::glass::ink;
use std::path::Path;
use std::sync::Mutex;

/// How long a line stays (`setTimeout(…, 4200)`).
const SHOWN: Duration = Duration::from_millis(4200);

/// How long a line takes to fade out once its time is up.
const LEAVE: Duration = horizon_theme::MOVE.duration();

/// The line, when it was said, and its number (a new one restarts the 4.2 s).
static LINE: Mutex<Option<(String, Instant, u64)>> = Mutex::new(None);

/// Says `text` now, in place of whatever was said before.
pub(super) fn say(text: impl Into<String>) {
    let mut line = LINE.lock().unwrap_or_else(|e| e.into_inner());
    let n = line.as_ref().map_or(1, |l| l.2 + 1);
    *line = Some((text.into(), Instant::now(), n));
}

/// The line still showing, its number, and whether its time is up (it is fading out).
fn current() -> Option<(String, u64, bool)> {
    let mut line = LINE.lock().unwrap_or_else(|e| e.into_inner());
    if line
        .as_ref()
        .is_some_and(|l| l.1.elapsed() >= SHOWN + LEAVE)
    {
        *line = None;
    }
    line.as_ref()
        .map(|l| (l.0.clone(), l.2, l.1.elapsed() >= SHOWN))
}

/// What the toast is saying now.
#[cfg(test)]
pub(super) fn said() -> Option<String> {
    current().map(|line| line.0)
}

/// How far the line is in, 0 to 1: it fades in as it is said and out when its time is up, and
/// a new line said while one fades out turns back from where it was.
fn shown(leaving: bool) -> f32 {
    crate::motion::toward("toast", !leaving, crate::motion::POP)
}

/// Opens `path` in the system's file manager (or its app).
pub(super) fn open(cx: &mut App, path: &Path) {
    cx.open_with_system(path);
}

impl Launcher {
    /// From the drain: whether the line changed (a new one, or the last one gone).
    pub(super) fn toast_tick(&mut self) -> bool {
        let now = current();
        let leaving = now.as_ref().is_some_and(|l| l.2);
        let n = now.map(|l| l.1);
        // A line fading out is drawn again so its fade starts on time, without a pointer move.
        let changed = n != self.toast_seen || leaving;
        self.toast_seen = n;
        changed
    }

    /// The toast, over every page and screen.
    pub(super) fn toast_float(&self) -> Option<Div> {
        let (said, _, leaving) = current()?;
        let p = shown(leaving);
        let (toast, line) = {
            let line = ui::text(13., FontWeight::NORMAL, ink::FULL).text_color(white(ink::FULL));
            (crate::glass::float(20.), line)
        };
        Some(
            div()
                .absolute()
                .top(px(24.))
                .right(px(24.))
                .max_w(px(420.))
                .child(
                    toast
                        .relative()
                        // A long line wraps inside the window.
                        .min_w_0()
                        .px(px(16.))
                        .py(px(12.))
                        .opacity(p)
                        .top(px(crate::motion::POP_RISE * (1. - p)))
                        .child(line.relative().child(said)),
                ),
        )
    }
}
