//! Text a platform's own keyboard hands over whole, for systems whose window sends only keys of it
//! (Android). The platform's code [`push`]es from whichever thread it arrives on, and the game
//! [`take`]s it once per frame for the text box that has the focus.
use std::sync::{Mutex, OnceLock, PoisonError};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Typed {
    Text(String),
    Backspace,
    Enter,
}

static TYPED: Mutex<Vec<Typed>> = Mutex::new(Vec::new());
static SHOW: OnceLock<fn(bool)> = OnceLock::new();

/// How the platform's keyboard comes and goes. The first call counts.
pub fn on_show(show: fn(bool)) {
    let _ = SHOW.set(show);
}

/// Asks for the platform's keyboard, or puts it away; `false` where there is no [`on_show`].
pub fn show(shown: bool) -> bool {
    SHOW.get().map(|show| show(shown)).is_some()
}

/// Whether the platform has a keyboard to show.
pub fn shows() -> bool {
    SHOW.get().is_some()
}

pub fn push(typed: Typed) {
    TYPED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(typed);
}

/// What was typed since the last call.
pub fn take() -> Vec<Typed> {
    std::mem::take(&mut TYPED.lock().unwrap_or_else(PoisonError::into_inner))
}
