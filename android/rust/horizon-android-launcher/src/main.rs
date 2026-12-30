//! The launcher's commands as a program, beside its window (the library of this package), for what
//! the desktop's window starts itself again for: a compiler's place in a build of native mods, and
//! the process that stands for a running game. Everything it does is the desktop launcher's code;
//! this file only names the pieces `main.rs` there puts together.
//!
//! LGPL-3.0-or-later like the launcher, and a program of its own: the game doesn't link it.
#[path = "../../../../launcher/src/cli_tools.rs"]
mod cli_tools;
#[path = "../../../../launcher/src/developer_play.rs"]
mod developer_play;
#[path = "../../../../launcher/src/game_tools.rs"]
mod game_tools;
#[path = "../../../../launcher/src/mcp.rs"]
mod mcp;
#[path = "../../../../launcher/src/perf.rs"]
mod perf;

/// In the launcher's own folder, so that `cli.rs` finds its parts in `cli/`.
#[path = "../../../../launcher/src"]
mod commands {
    use super::*;
    pub(super) mod cli;
}

use commands::cli;
use horizon_launcher::i18n::tr;
use horizon_launcher::{account, backend, instances};

mod startup {
    /// An app updates as an APK, so no earlier program waits to be deleted.
    pub(super) fn cleanup_updates() {}
}

/// A Stop button may end this process alone. The compilers it started end with it.
fn stop_together() {
    extern "C" fn stop(_: libc::c_int) {
        // SAFETY: kill may be called in a handler, and 0 is this process's own group, made below.
        unsafe { libc::kill(0, libc::SIGKILL) };
    }
    // SAFETY: plain calls on this process, before it has threads or children. Without a group of
    // its own the handler stays away, as the app would be in the one it ends.
    unsafe {
        if libc::setpgid(0, 0) == 0 {
            let stop: extern "C" fn(libc::c_int) = stop;
            libc::signal(libc::SIGTERM, stop as libc::sighandler_t);
        }
    }
}

fn main() {
    // Cargo starts this program in the compiler's place while it builds mods with crates.
    if let Some(code) = horizon_launcher::native_mods::internals_rustc_wrapper() {
        std::process::exit(code);
    }
    #[cfg(target_os = "android")]
    if let Some(code) = horizon_launcher::android::play() {
        std::process::exit(code);
    }
    stop_together();
    std::process::exit(cli::run().unwrap_or(2));
}
