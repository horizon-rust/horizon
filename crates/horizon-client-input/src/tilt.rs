//! Camera turns from a device's motion sensor. The platform's code [`turn`]s from the thread its
//! sensor speaks on, and the game [`take`]s what came in once per frame.
use std::sync::{Mutex, PoisonError};

static TURNED: Mutex<[f64; 2]> = Mutex::new([0.0; 2]);

/// Degrees to the right and down.
pub fn turn(yaw: f64, pitch: f64) {
    if yaw.is_finite() && pitch.is_finite() {
        let mut turned = TURNED.lock().unwrap_or_else(PoisonError::into_inner);
        turned[0] += yaw;
        turned[1] += pitch;
    }
}

/// The turn since the last call.
pub fn take() -> [f64; 2] {
    std::mem::take(&mut TURNED.lock().unwrap_or_else(PoisonError::into_inner))
}
