//! Client/server command construction, EULA handling, readiness checks, and friend join.
use super::*;

/// Where the game keeps saves and options.txt: `HORIZON_HOME`, else `horizon` in the platform's
/// data folder (~/.local/share/horizon on Linux, as the release folders' horizon.sh uses). It is
/// never inside a version folder, so installing, updating or removing a version keeps the saves.
pub fn game_home() -> PathBuf {
    if let Some(home) = std::env::var_os("HORIZON_HOME").filter(|h| !h.is_empty()) {
        return PathBuf::from(home);
    }
    if cfg!(test) {
        return crate::data_location::test_home().join("game");
    }
    // A location that does not open stands in as the default folders, as
    // `data_location::startup` makes it for the window: never a panic here.
    if let Ok(Some(roots)) = crate::data_location::configured_roots() {
        return roots.game;
    }
    dirs::data_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("horizon")
}

/// Whether No AI is on: every AI feature hidden and off (`horizon_platform::no_ai`, kept in the
/// game's `horizon-extras.txt` so the game reads the same switch).
pub fn no_ai() -> bool {
    horizon_platform::no_ai::is_on(&game_home())
}

/// Turns No AI on or off for the launcher and the game.
pub fn set_no_ai(on: bool) -> Result<(), String> {
    horizon_platform::no_ai::set(&game_home(), on).map_err(|e| format!("Could not save No AI: {e}"))
}

pub use horizon_server_launch::launch::split_args;

/// The extra game arguments the player set in Settings, split into words.
pub fn game_args() -> Vec<String> {
    split_args(&Settings::load().game_args)
}

/// Appends the player's extra game arguments, so they add to the launcher's own or override them.
pub fn append_game_args(cmd: &mut Command) {
    cmd.args(game_args());
}

/// Renderer workarounds a player may have exported to start the launcher itself (a transparent
/// window on old Mesa drivers): they belong to the launcher's own webview and must not reach the
/// game, which picks its own backend. Inherited, they left the client on CPU rendering at 2-3 FPS
/// (#7832).
pub const LAUNCHER_RENDER_ENV: [&str; 4] = [
    "LIBGL_ALWAYS_SOFTWARE",
    "GALLIUM_DRIVER",
    "WEBKIT_DISABLE_DMABUF_RENDERER",
    "WEBKIT_DISABLE_COMPOSITING_MODE",
];

pub(super) fn strip_launcher_render_env(cmd: &mut Command) {
    for key in LAUNCHER_RENDER_ENV {
        cmd.env_remove(key);
    }
}

pub fn client_command(tag: &str) -> Command {
    client_command_in(tag, game_home())
}

/// A supervised launch leases a separate runtime slot and never uses the
/// player's game folder for that slot.
pub fn client_command_in(tag: &str, home: PathBuf) -> Command {
    let _ = fs::create_dir_all(&home);
    #[cfg(target_os = "android")]
    let mut cmd = crate::android::client(tag);
    #[cfg(not(target_os = "android"))]
    let mut cmd = Command::new(client_program(tag));
    if crate::developer_install::uses_developer(tag) {
        cmd.env("HORIZON_TELEMETRY_URL", "off");
    }
    crate::run_leases::mark(&mut cmd, &version_dir(tag));
    strip_launcher_render_env(&mut cmd);
    crate::telemetry::ping_only_if_allowed(&mut cmd, !Settings::load().ping_off);
    cmd.current_dir(&home)
        .env("HORIZON_HOME", &home)
        .env_remove("HORIZON_ACCOUNT_SESSIONS")
        .env_remove("HORIZON_LAUNCHER_EXE")
        .arg("--resources")
        .arg(resources(tag));
    // PipeWire remembers volume and mute per application name. The game's own name is
    // "PipeWire ALSA [horizon-client]", shared with development and test runs, where
    // muting it once left every later game silent: played from here it is "Horizon".
    if std::env::var_os("PIPEWIRE_PROPS").is_none() {
        cmd.env(
            "PIPEWIRE_PROPS",
            "{ application.name = \"Horizon\" media.role = \"Game\" }",
        );
    }
    cmd
}

/// The game's program: on macOS the one inside the version's Horizon.app, so the Dock and Cmd+Tab
/// show Horizon's name and icon (game_app.rs); the bare binary elsewhere, or if that fails.
pub(crate) fn client_program(tag: &str) -> PathBuf {
    let dir = version_dir(tag);
    #[cfg(target_os = "macos")]
    match crate::game_app::ensure(&dir) {
        Ok(program) => return program,
        Err(e) => eprintln!("Starting the game outside {}: {e}", crate::game_app::APP),
    }
    dir.join(CLIENT)
}

pub fn server_command(tag: &str, folder: &Path) -> Result<Command, String> {
    let program = version_dir(tag).join(CLIENT);
    let resources = resources(tag);
    // The program, its resources and the working folder must not be an instance's game
    // folder (or inside one, through a link): a server there mixes its files with the
    // player's saves and options.
    crate::instances::refuse_server_paths(&[folder, &program, &resources])?;
    let mut cmd = Command::new(program);
    if crate::developer_install::uses_developer(tag) {
        cmd.env("HORIZON_TELEMETRY_URL", "off");
    }
    crate::run_leases::mark(&mut cmd, &version_dir(tag));
    // A relative home would resolve again against the child's own working directory
    // (`<folder>/<folder>`), so refuse rather than fall back to the folder as given.
    let home = std::path::absolute(folder)
        .map_err(|e| format!("{}: {e}", plain(folder.to_path_buf()).display()))?;
    cmd.current_dir(folder);
    // The server's home is its folder, unless the launcher's own `HORIZON_HOME`
    // already relocates the game data: the child then inherits that instead.
    if std::env::var_os("HORIZON_HOME")
        .filter(|home| !home.is_empty())
        .is_none()
    {
        cmd.env("HORIZON_HOME", &home);
    }
    cmd.arg("--resources")
        .arg(resources)
        .args(["--dedicated", "--nogui"]);
    Ok(cmd)
}

pub fn eula_agreed(folder: &Path) -> bool {
    // Java properties, as the game reads it (ISO-8859-1 bytes): logical lines joined
    // over continuations, comments skipped, the last occurrence wins, keys and values
    // unescaped, trailing value space kept. A malformed escape refuses the whole file,
    // as the game's loader error does.
    let Ok(bytes) = fs::read(folder.join("eula.txt")) else {
        return false;
    };
    let text: Vec<char> = bytes.iter().map(|&b| char::from(b)).collect();
    pub(super) fn unescape(chars: &[char]) -> Option<String> {
        let mut out = String::new();
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            i += 1;
            if c != '\\' {
                out.push(c);
                continue;
            }
            let next = *chars.get(i)?;
            i += 1;
            if next == 'u' {
                if i + 4 > chars.len() {
                    return None;
                }
                let mut value = 0u32;
                for &h in &chars[i..i + 4] {
                    value = value * 16 + h.to_digit(16)?;
                }
                i += 4;
                out.push(char::from_u32(value)?);
            } else {
                out.push(match next {
                    't' => '\t',
                    'r' => '\r',
                    'n' => '\n',
                    'f' => '\u{c}',
                    other => other,
                });
            }
        }
        Some(out)
    }
    let mut agreed = false;
    let mut logical: Vec<char> = Vec::new();
    let mut continuing = false;
    let mut physical: Vec<char> = Vec::new();
    let mut entries: Vec<Vec<char>> = Vec::new();
    let mut skip_lf = false;
    for &c in text.iter().chain(std::iter::once(&'\n')) {
        if skip_lf {
            skip_lf = false;
            if c == '\n' {
                continue;
            }
        }
        if c == '\r' {
            skip_lf = true;
        }
        if c == '\n' || c == '\r' {
            // A comment physical line is dropped whole: like Java's reader, it never
            // continues onto the next line, so `# ...\\` cannot swallow the next entry.
            if !continuing
                && physical
                    .iter()
                    .find(|c| !matches!(c, ' ' | '\t' | '\u{c}'))
                    .is_some_and(|c| matches!(c, '#' | '!'))
            {
                physical.clear();
                continue;
            }
            // A continued segment's leading whitespace goes, its trailing backslash too.
            let mut piece: Vec<char> = if continuing {
                physical
                    .iter()
                    .skip_while(|c| matches!(c, ' ' | '\t' | '\u{c}'))
                    .copied()
                    .collect()
            } else {
                std::mem::take(&mut physical)
            };
            let trailing = piece.iter().rev().take_while(|&&b| b == '\\').count();
            if trailing % 2 == 1 {
                piece.pop();
                logical.extend(piece);
                continuing = true;
            } else {
                logical.extend(piece);
                entries.push(std::mem::take(&mut logical));
                continuing = false;
            }
            physical.clear();
        } else {
            physical.push(c);
        }
    }
    if continuing && !logical.is_empty() {
        entries.push(logical);
    }
    for line in &entries {
        let mut start = 0;
        while start < line.len() && matches!(line[start], ' ' | '\t' | '\u{c}') {
            start += 1;
        }
        if start >= line.len() || matches!(line[start], '#' | '!') {
            continue;
        }
        let mut key_len = start;
        let mut value_start = line.len();
        let mut has_sep = false;
        let mut preceding_backslash = false;
        while key_len < line.len() {
            let c = line[key_len];
            if (c == '=' || c == ':') && !preceding_backslash {
                value_start = key_len + 1;
                has_sep = true;
                break;
            } else if matches!(c, ' ' | '\t' | '\u{c}') && !preceding_backslash {
                value_start = key_len + 1;
                break;
            }
            preceding_backslash = c == '\\' && !preceding_backslash;
            key_len += 1;
        }
        while value_start < line.len() {
            let c = line[value_start];
            if !matches!(c, ' ' | '\t' | '\u{c}') {
                if !has_sep && (c == '=' || c == ':') {
                    has_sep = true;
                } else {
                    break;
                }
            }
            value_start += 1;
        }
        let (Some(key), Some(value)) = (
            unescape(&line[start..key_len]),
            unescape(&line[value_start..]),
        ) else {
            return false;
        };
        if key == "eula" {
            agreed = value.eq_ignore_ascii_case("true");
        }
    }
    agreed
}

/// Writes eula.txt as vanilla's server expects it, once the player agreed in the launcher.
pub fn agree_eula(folder: &Path) -> Result<(), String> {
    agree_eula_in(folder, &game_home(), &data_dir())
}

pub(super) fn agree_eula_in(folder: &Path, game_home: &Path, data: &Path) -> Result<(), String> {
    // Before the folder is made or anything written in it.
    crate::instances::refuse_server_path_in(folder, game_home, data)?;
    fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let text = "#By changing the setting below to TRUE you are indicating your agreement to our EULA (https://aka.ms/MinecraftEULA).\neula=true\n";
    fs::write(folder.join("eula.txt"), text).map_err(|e| e.to_string())
}

/// The Minecraft folder to prepare from: the one given, the one chosen in the launcher, or the
/// official launcher's default. It may be absent when imported files can be reused.
pub fn minecraft_dir(requested: Option<PathBuf>) -> Result<PathBuf, String> {
    Ok(requested
        .or(Settings::load().minecraft_dir)
        .or_else(default_minecraft_dir)
        .unwrap_or_else(|| prepare::artifacts::minecraft_dir(None)))
}

/// The server folder: the one given, the one chosen in the launcher, or `server/` in the data folder.
pub fn server_dir(requested: Option<PathBuf>) -> PathBuf {
    requested
        .or(Settings::load().server_dir)
        .unwrap_or_else(|| data_dir().join("server"))
}

/// Why `tag` can't run or be built on yet ([`ready`]).
#[derive(Debug, PartialEq, Eq)]
pub enum NotReady {
    /// A native build whose base version isn't installed: the words to show.
    Reinstall(String),
    /// This version, `tag`'s own or a native build's base, is installed but not prepared.
    Unprepared(String),
}

impl From<NotReady> for String {
    fn from(not: NotReady) -> Self {
        match not {
            NotReady::Reinstall(error) => error,
            NotReady::Unprepared(tag) => prepare_hint(&tag),
        }
    }
}

/// What the command line says when `tag` (a version that is prepared itself, never a native
/// build) is not prepared. The window prepares it instead (#18659).
pub fn prepare_hint(tag: &str) -> String {
    format!(
        "{tag} is not prepared yet. Prepare it first: `horizon-launcher prepare --version {tag}` \
         uses your own Minecraft {v}, or downloads it from Mojang for the signed-in account \
         that owns it.",
        v = game_version(tag)
    )
}

/// Whether `tag` is prepared, with the run-time reports it needs completed when another copy has
/// them; else why not, naming the version to prepare.
pub fn ready(tag: &str) -> Result<(), NotReady> {
    let about = crate::native_mods::about(tag);
    if let Some(about) = &about {
        if !version_dir(&about.base).join(COMPLETE).is_file() {
            return Err(NotReady::Reinstall(crate::i18n::trf(
                "This native build needs its base version {base}; reinstall it.",
                &[("base", &about.base)],
            )));
        }
    }
    let tag = about.as_ref().map_or(tag, |about| about.base.as_str());
    // Before the check: a damaged report it cannot replace makes the version unprepared.
    complete_reports(&versions_dir(), tag);
    if check_prepared(tag) {
        Ok(())
    } else {
        Err(NotReady::Unprepared(tag.to_owned()))
    }
}

/// [`ready`], its refusal as the command line words it.
pub fn need_prepared(tag: &str) -> Result<(), String> {
    ready(tag).map_err(String::from)
}

/// The client's command, once the owner gate lets it start and its resources are prepared. Past
/// the gate, a sign-in that can't be renewed (no network, expired) still lets the game start,
/// offline.
pub fn client(tag: &str) -> Result<Command, String> {
    client_as(tag, None)
}

/// [`client`] with the account to recheck once the game runs ([`client_as_with_recheck`]).
pub fn client_with_recheck(tag: &str) -> Result<(Command, Option<String>), String> {
    client_as_with_recheck(tag, None)
}

/// What the command line adds to a refusal to play for want of an account.
pub const SIGN_IN_HINT: &str = "Sign in with `horizon-launcher account sign-in`.";

/// Start the game straight into a friend's world: `--server friend:CODE`.
pub fn join_friend(cmd: &mut Command, code: &str) -> Result<(), String> {
    horizon_friends::invite::parse_detailed(code).map_err(|e| e.to_string())?;
    let code: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    cmd.arg("--server")
        .arg(format!("{}{code}", horizon_friends::ADDRESS_PREFIX));
    Ok(())
}

/// The dedicated server's command in `folder`, once prepared and the EULA is agreed to.
pub fn server(tag: &str, folder: &Path, accept_eula: bool) -> Result<Command, String> {
    // Before the folder is made, the EULA written, or anything else touched.
    crate::instances::refuse_server_path_in(folder, &game_home(), &data_dir())?;
    if let Some(error) = game_architecture_launch_error(tag) {
        return Err(error);
    }
    need_prepared(tag)?;
    if accept_eula {
        agree_eula(folder)?;
    }
    if !eula_agreed(folder) {
        return Err("Running a server needs your agreement to the Minecraft EULA (https://aka.ms/MinecraftEULA). Accept it to continue.".into());
    }
    fs::create_dir_all(folder)
        .map_err(|e| format!("{}: {e}", plain(folder.to_path_buf()).display()))?;
    let folder = std::path::absolute(folder)
        .map_err(|e| format!("{}: {e}", plain(folder.to_path_buf()).display()))?;
    server_command(tag, &folder)
}
