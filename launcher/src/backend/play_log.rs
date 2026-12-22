use super::{data_dir, PlayStepFailure, PlayStepTimer};
use std::process::{Child, Command};

/// Launcher-owned tree-lock primitives and optional Windows runtime state.
pub struct RuntimeGuard {
    _leases: Vec<crate::run_leases::Claim>,
    /// Why the command starts without its leases, for the launch log.
    pub warning: Option<String>,
    #[cfg(windows)]
    _windows: Option<crate::windows_runtime::Guard>,
}

pub fn prepare_command(cmd: Command) -> Result<(Command, RuntimeGuard), String> {
    crate::developer_offline::validate(&cmd)?;
    let mut warning = None;
    let lock_step = PlayStepTimer::start("locking the game's folders");
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut leases = match crate::run_leases::shared(&cmd) {
        Ok(leases) => {
            lock_step.done();
            leases
        }
        // Leases keep cleanup away from what a running game uses, and only Horizon's own game
        // runs from what the launcher cleans up: Java Edition starts without them (#18018).
        // A busy tree is a cleanup that ends soon, and its message says to wait for it.
        Err(error)
            if !crate::run_leases::is_horizon(&cmd)
                && !matches!(error, crate::native_cache::Error::Busy) =>
        {
            lock_step.done_with("skipped");
            warning = Some(crate::i18n::trf(
                "Starting without marking the game's folders as in use: {error}",
                &[("error", &crate::native_mods::cache_error(error))],
            ));
            Vec::new()
        }
        Err(error @ crate::native_cache::Error::Io(_)) => {
            lock_step.failed(PlayStepFailure::from_cache_error(&error));
            return Err(crate::refusals::unwritable(
                &crate::native_mods::cache_error(error),
                cmd.get_current_dir(),
                &data_dir(),
            ));
        }
        Err(error) => {
            lock_step.failed(PlayStepFailure::from_cache_error(&error));
            return Err(crate::native_mods::cache_error(error));
        }
    };
    #[cfg(windows)]
    let cmd = crate::windows_runtime::redirect(cmd);
    #[cfg(windows)]
    let guard = {
        let step = PlayStepTimer::start("setting up the game's run folder");
        match crate::windows_runtime::prepare(&cmd) {
            Ok(guard) => {
                step.done();
                guard
            }
            Err(e) => {
                step.failed(PlayStepFailure::from_io(&e));
                return Err(crate::i18n::trf(
                    "Could not run {program}: {error}",
                    &[
                        ("program", &cmd.get_program().to_string_lossy()),
                        ("error", &e.to_string()),
                    ],
                ));
            }
        }
    };
    // The staged copy is a new unit: the game can lease it only once it is registered.
    #[cfg(windows)]
    {
        let step = PlayStepTimer::start("locking the game's run copy");
        match crate::windows_runtime::leases(&cmd) {
            Ok(staged) => {
                step.done();
                leases.extend(staged);
            }
            Err(e) => {
                step.failed(PlayStepFailure::from_cache_error(&e));
                return Err(crate::native_mods::cache_error(e));
            }
        }
    }
    Ok((
        cmd,
        RuntimeGuard {
            _leases: leases,
            warning,
            #[cfg(windows)]
            _windows: guard,
        },
    ))
}

pub(super) fn spawn(cmd: &mut Command) -> Result<Child, String> {
    crate::run_leases::spawn(cmd, true).map_err(|error| {
        let error = crate::i18n::trf(
            "Could not complete game launch: {error}",
            &[("error", &error.to_string())],
        );
        app_control(cmd, error)
    })
}

/// `error`, why `cmd`'s process wasn't created, led by what to do when Windows' Smart App Control
/// refused Horizon's game: Windows' own words name no way on (#10354).
pub fn app_control(cmd: &Command, error: String) -> String {
    // A player's wrapper around the game carries the game's mark too: its block is its own.
    let program = std::path::Path::new(cmd.get_program()).file_name();
    match crate::run_leases::is_horizon(cmd)
        && program == std::path::Path::new(super::CLIENT).file_name()
        && crate::rust_toolchain::blocked_by_app_control(&error)
    {
        true => format!(
            "{}\n\n{error}",
            crate::rust_toolchain::smart_app_control_game()
        ),
        false => error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #10354: the way on comes first, and Windows' own error stays for a report. Only Horizon's
    /// own game is said to be blocked, and only when that is why it didn't start.
    #[test]
    fn a_game_smart_app_control_blocked_says_how_to_play() {
        let blocked = "An Application Control policy has blocked this file. (os error 4551); \
                       diagnostic log: launch-failure.log";
        let mut game = Command::new(crate::backend::CLIENT);
        crate::run_leases::mark(&mut game, std::path::Path::new("versions/nightly"));
        let said = app_control(&game, blocked.into());
        assert!(said.starts_with("Windows' Smart App Control"), "{said}");
        assert!(said.contains("press Play again"), "{said}");
        assert!(said.ends_with(blocked), "{said}");
        let missing = "The system cannot find the file specified. (os error 2)";
        assert_eq!(app_control(&game, missing.into()), missing);
        assert_eq!(app_control(&Command::new("java"), blocked.into()), blocked);
        let mut wrapper = Command::new("wrapper");
        crate::run_leases::mark(&mut wrapper, std::path::Path::new("versions/nightly"));
        assert_eq!(app_control(&wrapper, blocked.into()), blocked);
    }
}
