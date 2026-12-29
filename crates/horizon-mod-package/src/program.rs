//! The file the game's own files stand beside: the wasm standard library, its native mods.
use std::{io, path::PathBuf};

/// The game's executable. On Android the running program is the system's, so there it is the file
/// `GameActivity` names, in a folder of the app's.
pub fn program() -> io::Result<PathBuf> {
    if cfg!(target_os = "android") {
        std::env::var_os("HORIZON_ANDROID_PROGRAM")
            .map(PathBuf::from)
            .ok_or_else(|| io::Error::other("HORIZON_ANDROID_PROGRAM is not set"))
    } else {
        std::env::current_exe()
    }
}
