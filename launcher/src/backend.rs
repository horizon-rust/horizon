//! Everything that is not UI: GitHub, installs, resource preparation, the game's processes and
//! updates. The GUI, the CLI and the MCP server all go through this module. Functions here
//! block; the GUI runs them on threads and reads their messages.
use crate::download_retry::Failure as DownloadFailure;
use crate::i18n::trf;
use crate::{account, mojang, sources};
use horizon_platform::{prepare, prepared_files};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

pub mod prepare_job;
mod prepare_store;
use prepare_store::{prepare_minecraft_dir, OwnerDownload, PrepareMinecraft};

/// Authority for game, launcher and native SDK release reads.
pub const REPO: &str = "horizon-rust/horizon";

/// Where a crash is reported.
pub fn issues_url() -> String {
    horizon_addresses::ISSUES.to_owned()
}
pub const README_URL: &str = horizon_addresses::LAUNCHER_README;
/// The players' page on connecting an AI agent (https://playhorizon.dev/docs/agents).
pub const AGENT_DOCS_URL: &str = "https://playhorizon.dev/docs/agents";
/// This launcher's version: the release workflow sets `HORIZON_LAUNCHER_VERSION` from the
/// tag it builds (no version-bump commits); other builds say Cargo.toml's.
pub const VERSION: &str = version_or(option_env!("HORIZON_LAUNCHER_VERSION"));
/// Launcher releases are tagged `launcher@X.Y.Z` from 0.2 on (docs/versioning.md), and Horizon's
/// own `vX.Y.Z`. Before 0.2 they were `launcher-vX.Y.Z` and `vYYYY.MM.DD[.N]`: every 0.2 tag is
/// newer than every one of those ([`release_order`]).
pub const LAUNCHER_TAG_PREFIX: &str = "launcher@";
/// The launcher tags from before 0.2 (`launcher-v0.16.0`).
pub const OLD_LAUNCHER_TAG_PREFIX: &str = "launcher-v";

const fn version_or(injected: Option<&'static str>) -> &'static str {
    match injected {
        Some(v) if !v.is_empty() => v,
        _ => env!("CARGO_PKG_VERSION"),
    }
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct Release {
    pub tag: String,
    pub name: String,
    pub body: String,
    pub date: String,
    /// When it was published, `HH:MM` UTC (empty if GitHub didn't say).
    pub time: String,
    pub asset: Option<(String, u64)>,
    /// The signed list still names this build but offers its game for no platform: its files were
    /// taken down, and only its SDK index is left for mods built against it.
    pub withdrawn: bool,
    /// Listed and installed by hand, never as an update: a GitHub pre-release of the old Alpha
    /// channel (v0.2.1 on), or a Nightly older than the current one.
    pub prerelease: bool,
    /// A Nightly's GitHub tag (`nightly`, or `nightly-<date>` for the last week's): its files and
    /// signature are there, while `tag` is the version it installs as (`nightly-2026-10-28-0c02067`).
    /// None for a release.
    pub nightly: Option<String>,
    /// The Minecraft version the build plays, as the signed list names it (`dist::Tag::minecraft`);
    /// None when the list doesn't say. The Versions page groups builds by it.
    pub minecraft: Option<String>,
}

pub mod api_fallback;
mod look_settings;
mod play_log;
mod play_step_log;
mod process_output;
mod release_assets;
mod release_notes;
pub use play_step_log::{format_play_duration, play_step, PlayStepFailure, PlayStepTimer};
pub use release_assets::PLATFORMS;
pub use release_notes::{markdown_to_text, notes_summary};

/// `a == b`, in a const context.
const fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// This system's entry of `PLATFORMS`: the game's asset and the launcher's.
const fn platform_assets(os: &str, arch: &str) -> Option<(&'static str, &'static str)> {
    let mut i = 0;
    while i < PLATFORMS.len() {
        let (o, a, game, launcher) = PLATFORMS[i];
        if same(o, os) && same(a, arch) {
            return Some((game, launcher));
        }
        i += 1;
    }
    None
}

/// Both follow this launcher's own architecture. An x64 launcher on a Windows ARM64 PC (under
/// emulation) keeps updating itself, installing games and building native mods as x64, so a player
/// whose emulated setup works is never moved to an ARM64 build by an update. The ARM64 launcher is
/// what `horizon-launcher-setup-arm64.exe` installs.
const OWN_ASSETS: Option<(&str, &str)> =
    platform_assets(std::env::consts::OS, std::env::consts::ARCH);
/// The game build this launcher installs, None where Horizon has none.
pub const ASSET: Option<&str> = match OWN_ASSETS {
    Some((game, _)) => Some(game),
    None => None,
};
/// The launcher build this launcher updates itself from.
pub const LAUNCHER_ASSET: Option<&str> = match OWN_ASSETS {
    Some((_, launcher)) => Some(launcher),
    None => None,
};
/// The game build the ARM64 Windows launcher installs from a release that has no ARM64 one (every
/// release before it, or a Nightly whose ARM64 job failed): the x64 build, which Windows runs under
/// emulation.
const GAME_FALLBACK: Option<&str> = game_fallback_for(std::env::consts::OS, std::env::consts::ARCH);

mod architecture;
mod crash_recovery;
mod launch;
mod prepare_run;
mod resources;
mod versions;

pub(crate) use architecture::native_mod_architecture_error;
use architecture::{
    architecture_for_asset, game_assets_for, native_windows_architecture,
    selected_game_architecture, InstalledGameArchitecture, GAME_BUILD_ARCHITECTURE,
};
pub use architecture::{
    can_choose_game_architecture, game_architecture_launch_error, needs_game_architecture_install,
    GameArchitecture,
};
use crash_recovery::GRAPHICS_FILE;
pub use crash_recovery::{
    crash_report_since, crash_reports_dir, crash_summary, logs_dir, native_crash_exit,
    newest_crash_report, read_launcher_log, read_logs, renderer_start_crash, start_crash_action,
    start_crash_fallback, switch_after_start_crash, switch_from_auto, KeptLog, Logged,
    ManualApiSource, StartCrash, StartCrashAction, GAME_FIRST_FRAME, LOG_KEEP,
};
pub(crate) use launch::client_program;
pub use launch::{
    agree_eula, append_game_args, client, client_command, client_command_in, client_with_recheck,
    eula_agreed, game_args, game_home, join_friend, minecraft_dir, need_prepared, no_ai,
    prepare_hint, ready, server, server_command, server_dir, set_no_ai, split_args, NotReady,
    LAUNCHER_RENDER_ENV, SIGN_IN_HINT,
};
pub(crate) use prepare_run::GLIBC_LOADER;
pub use prepare_run::{
    default_minecraft_dir, prepare_offers_mojang, prepare_step, set_prepare_step, MinecraftFrom,
    PrepareStep,
};
use prepare_run::{incomplete_or_not_found, minecraft_folders, preparer, sounds};
#[cfg(windows)]
pub(crate) use resources::copy_dir_except;
pub use resources::{
    check_prepared, crash_needs_prepare, forget_prepared, game_version, has_sounds, is_prepared,
    prepare_target, prepared_in, resources, resources_summary, unprepare,
};
use resources::{
    complete_assets_in, complete_reports, read_json, resources_at, reuse_files, reuse_prepared_in,
    spawn_cache_preparation, PREPARER_CRATE,
};
pub(crate) use resources::{complete_reports_in, copy_dir, prepared_at, reuse_prepared_for};
pub(crate) use versions::{
    auto_installed, in_use, installed_checked, installed_with, plain, remove, tool_safe,
    version_files_changed, versions_dir, COMPLETE,
};
pub use versions::{
    build_dir, compare_launcher_versions, compare_versions, data_dir, disk_use, gone,
    hold_agent_build, installed, installed_again, is_installed, mark_auto_installed,
    no_version_installed, prune_old_versions, release_order, remove_version, resolve_version,
    version_dir, version_gone, version_writes, AgentBuildGuard, Identifier, Prerelease,
    ReleaseOrder,
};
use versions::{installed_in, KEEP_NEWEST};

/// The asset a platform's launcher falls back to when a release has no build of its own.
const fn game_fallback_for(os: &str, arch: &str) -> Option<&'static str> {
    if same(os, "windows") && same(arch, "aarch64") {
        match platform_assets("windows", "x86_64") {
            Some((game, _)) => Some(game),
            None => None,
        }
    } else {
        None
    }
}

/// The launcher as an AppImage (`packaging/linux/appimage.sh`): the program and its libraries in
/// one file. A launcher running from one updates by replacing that file ([`appimage_path`]), so it
/// needs this archive rather than the platform's `.tar.gz`.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub const LAUNCHER_APPIMAGE_ASSET: Option<&str> = Some("horizon-launcher-linux-x86_64.AppImage");
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
pub const LAUNCHER_APPIMAGE_ASSET: Option<&str> = None;

pub(crate) const LAUNCHER_BINARY: &str = if cfg!(windows) {
    "horizon-launcher.exe"
} else {
    "horizon-launcher"
};

pub(crate) const CLIENT: &str = if cfg!(windows) {
    "horizon-client.exe"
} else {
    "horizon-client"
};

/// The agent `url` is fetched with: the launcher's own user agent, through the player's proxy when
/// one is set (`proxy`), over https only (plain http only on the loopback, for test fixtures).
pub(crate) fn agent(url: &str) -> ureq::Agent {
    crate::proxy::agent(
        ureq::AgentBuilder::new()
            .user_agent(&format!("horizon-launcher/{VERSION}"))
            .https_only(!crate::proxy::loopback(url))
            // A loopback agent must not follow redirects itself: `https_only` is off for its
            // plain-http hop, so ureq would follow on to a plain-http remote address unchecked.
            // `get_unless_missing` follows those hop by hop, judging each with `secure_url`.
            .redirects(if crate::proxy::loopback(url) { 0 } else { 5 })
            // A connection that goes quiet fails instead of waiting for ever.
            .timeout_connect(std::time::Duration::from_secs(15))
            .timeout_read(std::time::Duration::from_secs(60)),
        url,
    )
    .build()
}

/// A file's body, from the network as the launcher reaches it.
pub fn get_bytes(url: &str) -> Result<Vec<u8>, String> {
    let mut body = Vec::new();
    get(url)?
        .into_reader()
        .read_to_end(&mut body)
        .map_err(|e| e.to_string())?;
    Ok(body)
}

pub(crate) fn get(url: &str) -> Result<ureq::Response, String> {
    get_unless_missing(url)?.ok_or_else(|| format!("{url} answered 404"))
}

/// [`get`], with `None` when the server answers 404: a file that may not exist (a prebuilt game).
pub(crate) fn get_unless_missing(url: &str) -> Result<Option<ureq::Response>, DownloadFailure> {
    // Followed hop by hop, each hop judged by `secure_url` before it is asked for: a
    // loopback-initial agent does not follow redirects itself (see `agent`), and an https
    // agent's own following is https-only already, so a 3xx reaching here is one of ours to
    // judge or the end of a chain.
    let mut current = url.to_owned();
    for _ in 0..=5 {
        if !crate::proxy::secure_url(&current) {
            return Err(trf("{url} must use HTTPS", &[("url", current.as_str())]).into());
        }
        let mut request = agent(&current).get(&current);
        // CI runners share addresses and hit GitHub's anonymous rate limit; they pass their own token.
        if let Some(token) = std::env::var("HORIZON_GITHUB_TOKEN")
            .ok()
            .filter(|t| !t.is_empty())
        {
            if current.starts_with("https://api.github.com/") {
                request = request.set("Authorization", &format!("Bearer {token}"));
            }
        }
        let response = match crate::download_retry::get(&request).map_err(|e| *e) {
            Ok(response) => response,
            Err(ureq::Error::Status(404, _)) => return Ok(None),
            Err(e) => {
                return Err(match e {
                    ureq::Error::Status(code, r)
                        if current.starts_with("https://api.github.com/")
                            && rate_limited(code, |h| r.header(h).map(str::to_owned)) =>
                    {
                        DownloadFailure::GitHubRateLimit
                    }
                    ureq::Error::Status(code, _) => {
                        DownloadFailure::Http(code, format!("{current} answered {code}"))
                    }
                    ureq::Error::Transport(t) => {
                        DownloadFailure::Offline(format!("No connection: {t}"))
                    }
                });
            }
        };
        if (300..400).contains(&response.status()) {
            let Some(location) = response.header("Location").map(str::to_owned) else {
                return Err(format!("{current} answered {}", response.status()).into());
            };
            let Some(target) = crate::proxy::redirect_target(&current, &location) else {
                return Err(format!("{current} answered {}", response.status()).into());
            };
            current = target;
            continue;
        }
        return Ok(Some(response));
    }
    Err(format!("{url} redirected too many times").into())
}

/// Whether a status with these headers is GitHub's rate limit: always a 429; a 403 only with
/// `x-ratelimit-remaining: 0` (the hourly limit) or `retry-after` (the secondary one), since a 403
/// can also be a refusal.
pub(crate) fn rate_limited(code: u16, header: impl Fn(&str) -> Option<String>) -> bool {
    code == 429
        || (code == 403
            && (header("x-ratelimit-remaining").as_deref() == Some("0")
                || header("retry-after").is_some()))
}

/// A Horizon game tag: `v` then a digit (`v2026.10.13`). Launcher tags never match.
pub fn is_game_tag(tag: &str) -> bool {
    tag.strip_prefix('v')
        .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
}

/// The launcher version in a `launcher@X.Y.Z` (or `launcher-vX.Y.Z`) tag, or None for any other tag.
pub fn launcher_version(tag: &str) -> Option<&str> {
    tag.strip_prefix(LAUNCHER_TAG_PREFIX)
        .or_else(|| tag.strip_prefix(OLD_LAUNCHER_TAG_PREFIX))
        .filter(|v| v.starts_with(|c: char| c.is_ascii_digit()))
}

/// The tag this launcher was released as. launcher.yml gives it (`HORIZON_LAUNCHER_TAG`); a release
/// built before it did gave only the version, of a `launcher-v` tag; a build from source is
/// Cargo.toml's version on the 0.2 line.
pub fn own_tag() -> String {
    own_tag_of(
        option_env!("HORIZON_LAUNCHER_TAG"),
        option_env!("HORIZON_LAUNCHER_VERSION"),
    )
}

fn own_tag_of(tag: Option<&str>, injected: Option<&str>) -> String {
    match (
        tag.filter(|t| !t.is_empty()),
        injected.filter(|v| !v.is_empty()),
    ) {
        (Some(tag), _) => tag.to_string(),
        (None, Some(version)) => format!("{OLD_LAUNCHER_TAG_PREFIX}{version}"),
        (None, None) => format!("{LAUNCHER_TAG_PREFIX}{}", env!("CARGO_PKG_VERSION")),
    }
}
/// How long a refreshed list is used before the bases are asked again.
const FRESH: std::time::Duration = std::time::Duration::from_secs(5 * 60);

/// When the bases were last asked for the lists, answered or not, and the one request that runs.
struct ListAsks {
    last: Mutex<Option<std::time::Instant>>,
    running: Mutex<()>,
}

static LIST_ASKS: ListAsks = ListAsks::new();

impl ListAsks {
    const fn new() -> Self {
        Self {
            last: Mutex::new(None),
            running: Mutex::new(()),
        }
    }

    fn last(&self) -> std::sync::MutexGuard<'_, Option<std::time::Instant>> {
        self.last.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `request`, when one is due: none ended since `pressed`, when a person asked, else within
    /// [`FRESH`]. One that runs already is waited for, and its answer serves whoever waited.
    fn ask<T>(
        &self,
        pressed: Option<std::time::Instant>,
        request: impl FnOnce() -> T,
    ) -> Option<T> {
        let due = || {
            self.last().is_none_or(|last| match pressed {
                Some(pressed) => last <= pressed,
                None => last.elapsed() >= FRESH,
            })
        };
        if !due() {
            return None;
        }
        let _running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        if !due() {
            return None;
        }
        let answer = request();
        *self.last() = Some(std::time::Instant::now());
        Some(answer)
    }
}

/// A person pressed Try again on what reads the lists itself (a build, an update check): that
/// asks the bases, however recently they were asked.
pub fn ask_lists_again() {
    *LIST_ASKS.last() = None;
}

/// The signed lists for one operation ([`crate::dist::snapshot`]), refreshed first when the last
/// refresh is older than [`FRESH`] (`fresh`: a person asked, so always; see [`ListAsks::ask`]). A
/// refresh that fails keeps the record, so offline still works; without a record its error is said.
fn release_list_with(fresh: bool) -> Result<crate::dist::Snapshot, String> {
    let pressed = fresh.then(std::time::Instant::now);
    let Some(refreshed) = LIST_ASKS.ask(pressed, crate::dist::refresh) else {
        return crate::dist::snapshot();
    };
    match refreshed {
        // Keep the snapshot that was checked, not a later read of a possibly different record.
        Ok(r) => Ok(r.snapshot),
        // An invalid `HORIZON_DIST` fails both the same way: said once.
        Err(why) => {
            crate::launcher_log::outcome("Refresh signed lists", false);
            crate::dist::snapshot().map_err(|e| if why == e { e } else { format!("{e} ({why})") })
        }
    }
}

pub(crate) fn release_list() -> Result<crate::dist::Snapshot, String> {
    release_list_with(false)
}

/// The tags in `list` that pass `keep`, newest first, with the file named `asset`.
pub(crate) fn parse_releases(
    list: &horizon_release_sign::dist::Releases,
    asset: Option<&str>,
    keep: fn(&str) -> bool,
) -> Vec<Release> {
    let mut out: Vec<Release> = list
        .tags
        .iter()
        .filter(|t| keep(&t.tag))
        .map(|t| Release {
            tag: t.tag.clone(),
            name: t.title.clone(),
            body: String::new(),
            date: crate::nightly::date_of(&t.tag)
                .unwrap_or_default()
                .to_owned(),
            time: String::new(),
            asset: asset.and_then(|a| t.file(a)).and_then(|f| {
                let base = list.bases.first()?;
                Some((
                    horizon_release_sign::dist::fill(base, &t.tag, &f.name),
                    f.size,
                ))
            }),
            withdrawn: !PLATFORMS
                .iter()
                .any(|(_, _, game, launcher)| t.file(game).or(t.file(launcher)).is_some()),
            prerelease: false,
            nightly: None,
            minecraft: t.minecraft.clone(),
        })
        .collect();
    // Stable: tags that compare equal keep the list's order.
    out.sort_by(|a, b| compare_versions(&b.tag, &a.tag));
    out
}

fn is_launcher_tag(tag: &str) -> bool {
    launcher_version(tag).is_some()
}

/// Horizon builds the releases list offers, newest first: Nightlies, then releases.
/// The newest Nightly with a build for this platform is current. Launcher, SDK and tool tags
/// are left out.
pub fn releases() -> Result<Vec<Release>, String> {
    Ok(game_releases(release_list()?.releases()?))
}

/// The game's builds in `list`, newest first. A Nightly is listed under the version it installs as
/// ([`crate::nightly::version_of`]). Only the newest Nightly with a build here is an update.
pub(crate) fn game_releases(list: &horizon_release_sign::dist::Releases) -> Vec<Release> {
    // The app brings its own game, and Android runs no other.
    if cfg!(target_os = "android") {
        return Vec::new();
    }
    let settings = Settings::load();
    let assets = game_assets_for(
        std::env::consts::OS,
        native_windows_architecture(),
        std::env::consts::ARCH,
        settings.game_architecture,
    );
    let (asset, fallback) = assets.map_or((ASSET, GAME_FALLBACK), |(asset, fallback)| {
        (Some(asset), fallback)
    });
    game_releases_with(list, asset, fallback)
}

/// [`game_releases`] for one platform's asset, and the one it installs from a release that has
/// none of its own ([`GAME_FALLBACK`]).
fn game_releases_with(
    list: &horizon_release_sign::dist::Releases,
    asset: Option<&str>,
    fallback: Option<&str>,
) -> Vec<Release> {
    let keep = |tag: &str| {
        (is_game_tag(tag) || horizon_release_sign::is_nightly(tag))
            && crate::browser::safe_name(tag).is_some()
    };
    let mut out = parse_releases(list, asset, keep);
    if fallback.is_some() {
        // The same releases in the same order: only the asset looked for differs.
        for (r, other) in out.iter_mut().zip(parse_releases(list, fallback, keep)) {
            if r.asset.is_none() && r.tag == other.tag {
                r.asset = other.asset;
            }
        }
    }
    out.retain_mut(|r| {
        if horizon_release_sign::is_nightly(&r.tag) {
            let Some(version) = crate::nightly::version_of(r) else {
                return false;
            };
            if crate::browser::safe_name(&version).is_none() {
                return false;
            }
            r.nightly = Some(std::mem::replace(&mut r.tag, version));
        }
        true
    });
    // Nightlies of one day keep the list's order. `parse_releases` sorted the `nightly` alias by
    // its tag, which has no date, so ties go back to the list's order, not the stable one.
    let rank = |r: &Release| {
        let tag = r.nightly.as_deref().unwrap_or(&r.tag);
        list.tags.iter().position(|t| t.tag == tag)
    };
    out.sort_by(|a, b| compare_versions(&b.tag, &a.tag).then_with(|| rank(a).cmp(&rank(b))));
    let mut current = true;
    for r in out.iter_mut().filter(|r| r.nightly.is_some()) {
        r.prerelease = r.asset.is_none() || !std::mem::take(&mut current);
    }
    out
}

/// The launcher releases in `list`.
fn launcher_releases_in(list: &horizon_release_sign::dist::Releases) -> Vec<Release> {
    parse_releases(list, launcher_asset(), is_launcher_tag)
}

/// The newest Horizon release that has a build for this platform.
pub fn latest(releases: &[Release]) -> Option<&Release> {
    releases.iter().find(|r| r.asset.is_some())
}

/// The releases a launcher installs by itself: every one that is published as a release, so
/// GitHub's latest when it comes out. The pre-releases of the old Alpha channel are left out.
pub fn installable_updates(releases: &[Release]) -> Vec<Release> {
    releases.iter().filter(|r| !r.prerelease).cloned().collect()
}

/// How often a launcher left open looks for new releases: they come out several times a day.
pub const CHECK_EVERY: std::time::Duration = std::time::Duration::from_secs(30 * 60);

/// The community, sponsor and website links and the official server's address, from
/// `launcher/links.json` on main, so they can change without a launcher release. An empty address
/// hides its button (an empty `official_server`: no official server offered).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Links {
    pub discord: String,
    pub sponsor: String,
    pub website: String,
    /// The modding book.
    pub docs: String,
    /// The official server's address, as servers.dat lists it (`server_list::add_official`).
    pub official_server: String,
    /// The addresses it had before: a list holding one moves to `official_server`. A move appends
    /// the old address here.
    pub official_server_previous: Vec<String>,
    /// The oldest launcher that may stay in use; an older one updates at once (`min_launcher`).
    /// Unset unless a release is broken. Launchers from before it ignore the key. Read only through
    /// [`crate::min_launcher::version_in`], so a malformed value is no minimum, never a panic.
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub min_launcher: Option<String>,
}

impl Default for Links {
    /// What the launcher uses until (or unless) it can read links.json.
    fn default() -> Self {
        Self::defaults_from(include_str!("../links.json"))
    }
}

impl Links {
    fn defaults_from(text: &str) -> Self {
        let mut links: Self =
            serde_json::from_str(text).expect("embedded launcher links must match Links");
        let file = serde_json::from_str::<serde_json::Value>(text).ok();
        links.min_launcher = min_launcher_in(file.as_ref().and_then(|f| f.get("min_launcher")));
        links
    }

    /// Reads links.json. A key that is missing keeps its default, an empty one hides the link,
    /// and text that is not a JSON object gives the defaults.
    pub fn parse(text: &str) -> Self {
        let mut links = Self::default();
        if let Ok(serde_json::Value::Object(map)) = serde_json::from_str(text) {
            for (key, slot) in [
                ("discord", &mut links.discord),
                ("sponsor", &mut links.sponsor),
                ("website", &mut links.website),
                ("docs", &mut links.docs),
                ("official_server", &mut links.official_server),
            ] {
                if let Some(url) = map.get(key).and_then(|v| v.as_str()) {
                    let url = url.trim();
                    // The links are opened by the OS: only https (or empty, to hide) is taken.
                    // The official server is a host address, not a link.
                    if key == "official_server"
                        || url.is_empty()
                        || crate::browser::details::https(url).is_some()
                    {
                        *slot = if key == "official_server" {
                            url.to_string()
                        } else {
                            migrated_link(url)
                        };
                    }
                }
            }
            links.min_launcher = min_launcher_in(map.get("min_launcher"));
            // A list of addresses; anything else keeps the built-in one.
            if let Some(serde_json::Value::Array(previous)) = map.get("official_server_previous") {
                if previous.iter().all(serde_json::Value::is_string) {
                    links.official_server_previous = previous
                        .iter()
                        .filter_map(|a| a.as_str())
                        .map(|a| a.trim().to_string())
                        .filter(|a| !a.is_empty())
                        .collect();
                }
            }
        }
        links
    }
}

/// Moves a link off the pre-GitHub host: the signed list still carries the docs
/// address in its old form ([`GITLAB_REPO_PREFIX`]), and until it is republished
/// every launcher reading it would open the old host. Other projects' addresses
/// on that host are untouched.
fn migrated_link(url: &str) -> String {
    match url.strip_prefix(horizon_addresses::GITLAB_REPO_PREFIX) {
        Some(rest) => format!("{}{rest}", horizon_addresses::GITHUB_REPO_PREFIX),
        None => url.to_string(),
    }
}

fn min_launcher_in(value: Option<&serde_json::Value>) -> Option<String> {
    value?.as_str().and_then(crate::min_launcher::version_in)
}

/// The links the releases list carries, or the built-in ones without a list.
pub fn links() -> Links {
    release_list()
        .ok()
        .and_then(|s| s.releases().ok().map(list_links))
        .unwrap_or_default()
}

fn list_links(list: &horizon_release_sign::dist::Releases) -> Links {
    Links::parse(&list.links.to_string())
}

/// A retry on the Versions page asks the bases now, and also updates the links and minimum
/// launcher version.
pub fn releases_with_links() -> Result<(Vec<Release>, Links), String> {
    let snapshot = release_list_with(true)?;
    let list = snapshot.releases()?;
    Ok((game_releases(list), list_links(list)))
}
/// Saves `reader` as `to` once all of it has arrived and its SHA-256 is `sha256`: until then it
/// has a temporary name beside `to`, so `to` is never a partial or unchecked file. `stop` is asked
/// before each chunk it reads: its error ends the download at once, word for word, and the
/// temporary file is removed.
pub(crate) fn save_checked_until(
    reader: impl Read,
    size: u64,
    name: &str,
    sha256: &str,
    to: &Path,
    progress: &impl Fn(f32),
    stop: &dyn Fn() -> Result<(), String>,
) -> Result<(), String> {
    let mut temp = to.as_os_str().to_owned();
    temp.push(format!(".part-{}", std::process::id()));
    let temp = PathBuf::from(temp);
    let saved = write_checked(reader, size, name, sha256, &temp, progress, stop)
        .and_then(|()| fs::rename(&temp, to).map_err(|e| e.to_string()));
    if saved.is_err() {
        let _ = fs::remove_file(&temp);
    }
    saved
}

fn write_checked(
    mut reader: impl Read,
    size: u64,
    name: &str,
    sha256: &str,
    to: &Path,
    progress: &impl Fn(f32),
    stop: &dyn Fn() -> Result<(), String>,
) -> Result<(), String> {
    let mut file = fs::File::create(to).map_err(|e| e.to_string())?;
    let mut hash = horizon_release_sign::Sha256::default();
    let (mut done, mut buf) = (0u64, vec![0u8; 1 << 16]);
    loop {
        stop()?;
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("Download interrupted: {e}"))?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        progress((done as f32 / size.max(1) as f32).min(1.0) * 0.9);
    }
    horizon_release_sign::check(name, sha256, &hash.hex())
}

fn unpack(archive: &Path, url: &str, to: &Path) -> Result<(), String> {
    let file = fs::File::open(archive).map_err(|e| e.to_string())?;
    if url.ends_with(".tar.gz") {
        tar::Archive::new(flate2::read::GzDecoder::new(file))
            .unpack(to)
            .map_err(|e| e.to_string())
    } else {
        zip::ZipArchive::new(file)
            .and_then(|mut z| z.extract(to))
            .map_err(|e| e.to_string())
    }
}

/// Where a file to install comes from and what it must be: the bases, the tag that holds it, and
/// its name, SHA-256 and size (None: fetched by name, bounded by [`crate::dist::MAX_BY_NAME`]).
pub(crate) struct Pinned {
    pub bases: Vec<String>,
    pub tag: String,
    pub name: String,
    pub sha256: String,
    pub size: Option<u64>,
}

impl Pinned {
    /// Saves the file as `to` from the first base that has exactly these bytes.
    pub(crate) fn download(&self, to: &Path, progress: &impl Fn(f32)) -> Result<(), String> {
        self.download_until(to, progress, &|| Ok(()))
    }

    fn download_until(
        &self,
        to: &Path,
        progress: &impl Fn(f32),
        stop: &dyn Fn() -> Result<(), String>,
    ) -> Result<(), String> {
        crate::dist::download(
            &self.bases,
            &self.tag,
            (&self.name, &self.sha256, self.size),
            to,
            progress,
            stop,
        )
    }
}

/// `name` of the listed `tag`: its `SHA256SUMS` must be the one the list pins, and the file is
/// taken at the list's SHA-256 and size.
pub(crate) fn listed_file(
    bases: &[String],
    tag: &horizon_release_sign::dist::Tag,
    name: &str,
) -> Result<Pinned, String> {
    let sums = horizon_release_sign::SUMS;
    crate::dist::small_from(bases, &tag.tag, sums, crate::dist::MAX_SUMS, |b| {
        tag.check_sums(b)
    })?
    .ok_or_else(|| format!("{} has no {sums} on Horizon's download hosts.", tag.tag))?;
    pinned_file(bases, tag, name)
}

fn pinned_file(
    bases: &[String],
    tag: &horizon_release_sign::dist::Tag,
    name: &str,
) -> Result<Pinned, String> {
    let file = tag
        .file(name)
        .ok_or_else(|| crate::refusals::no_build(Some(&tag.tag)))?;
    Ok(Pinned {
        bases: bases.to_vec(),
        tag: tag.tag.clone(),
        name: file.name.clone(),
        sha256: file.sha256.clone(),
        size: Some(file.size),
    })
}

/// Downloads one build the operation's list offers (or a snapshot named by its tag, signed for
/// it by the current release keys), checks it and unpacks it; `progress` gets the fraction done.
pub fn install(release: &Release, progress: impl Fn(f32)) -> Result<(), String> {
    crate::launcher_log::info("Install: resolving the game build");
    let result = crate::held_update::before_install(&release.tag)
        .and_then(|()| install_release(release, progress));
    crate::launcher_log::outcome("Install game build", result.is_ok());
    result
}

fn install_release(release: &Release, progress: impl Fn(f32)) -> Result<(), String> {
    let (pinned, architecture) = install_pin(release, &crate::dist::snapshot()?)?;
    install_as(&release.tag, &pinned, architecture, progress)
}

fn install_pin(
    release: &Release,
    snapshot: &crate::dist::Snapshot,
) -> Result<(Pinned, Option<GameArchitecture>), String> {
    let releases = snapshot.releases()?;
    let tag = release.tag.as_str();
    let settings = Settings::load();
    let assets = game_assets_for(
        std::env::consts::OS,
        native_windows_architecture(),
        std::env::consts::ARCH,
        settings.game_architecture,
    );
    let (asset, fallback) = assets.map_or((ASSET, GAME_FALLBACK), |(asset, fallback)| {
        (Some(asset), fallback)
    });
    let no_build = || {
        crate::i18n::trf(
            "{tag} has no build for the selected game architecture.",
            &[("tag", tag)],
        )
        .to_string()
    };
    let listed = release.nightly.as_deref().unwrap_or(tag);
    let pinned = match releases.tag(listed) {
        Some(entry) => {
            let name = listed_asset(entry, asset, fallback).ok_or_else(no_build)?;
            listed_file(&releases.bases, entry, name)?
        }
        None if release_selection::is_snapshot(listed) => release_selection::by_name(
            &releases.bases,
            &snapshot.roles.releases,
            listed,
            (asset.ok_or_else(no_build)?, fallback),
        )?,
        None => return Err(format!("{tag} is not a Horizon release.")),
    };
    Ok((pinned, selected_game_architecture(&settings)))
}

/// The archive the listed `entry` installs from on this computer: `asset`, else `fallback` (the
/// x64 build on Windows ARM64), as the list's own pins name them.
fn listed_asset<'a>(
    entry: &horizon_release_sign::dist::Tag,
    asset: Option<&'a str>,
    fallback: Option<&'a str>,
) -> Option<&'a str> {
    [asset, fallback]
        .into_iter()
        .flatten()
        .find(|name| entry.file(name).is_some())
}

mod developer_play;
pub use developer_play::{client_as, client_as_with_recheck, client_leaving_unsaved};

/// Downloads `release`'s archive for this platform, checks it against `sha256` (its signed
/// checksum), and unpacks it as the installed version `tag`.
pub(crate) mod installation;
pub(crate) use installation::{install_as, version_lock, version_lock_in};

/// `reuse_prepared` for every installed version that is not prepared, oldest first, so a
/// version prepared this way can serve the next. Launchers before 0.1.4 installed new versions
/// without it; this catches those up. Returns each (version, where its resources came from).
/// Prepared versions also get the run-time reports (`complete_reports`) and the built-in packs,
/// panorama and sounds (`complete_assets`) they lack.
pub fn reuse_prepared_everywhere() -> Vec<(String, String)> {
    let versions = versions_dir();
    let reused = reuse_prepared_in(&versions);
    forget_prepared();
    for tag in installed_in(&versions) {
        // Here, on the start-up thread, and not in `complete_assets`, which Play also runs: a
        // download of thousands of files is not for the moment the game is waited for.
        refill_own_store(&tag);
        complete_assets(&tag);
    }
    // A version this catch-up just supplied with resources gets the same background
    // data-file and cache preparation as after an install, once its assets are complete.
    for (tag, _) in &reused {
        spawn_cache_preparation(tag);
    }
    reused
}

/// Adds what a prepared version lacks of `COMPLETIONS`: a new version reuses the resources of the
/// one before (`reuse_prepared`), which may come from a preparer that left them out. Without them
/// in any Minecraft folder, one line each in the log, once per launcher run, and the version plays
/// as before. Nothing is prepared again.
pub fn complete_assets(tag: &str) {
    complete_assets_in(&versions_dir(), tag, minecraft_folders, &|line| {
        eprintln!("{line}")
    });
}

fn should_refill_own_store(own: &Path, resources: &Path) -> bool {
    own.join("assets/indexes").is_dir() && !prepare::missing_extras(resources).is_empty()
}

/// Horizon's own download (an owner's) may have stopped before the extras (such as fonts, sounds,
/// or languages), and the copies of `complete_assets` read them from its store: asked again, once per
/// run, through the same owner gate as any download from Mojang (`download_for_owner`), which keeps
/// the files already whole. Called where a download is expected (`reuse_prepared_everywhere`), never
/// on Play.
fn refill_own_store(tag: &str) {
    static ASKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let own = data_dir().join("minecraft");
    let resources = resources_at(&versions_dir().join(tag));
    if !should_refill_own_store(&own, &resources)
        || ASKED.swap(true, std::sync::atomic::Ordering::Relaxed)
    {
        return;
    }
    let Some(pins) = read_json(&version_dir(tag).join("research-lock.json"))
        .and_then(|l| sources::Pins::read(&l))
    else {
        return;
    };
    let cancel = AtomicBool::new(false);
    let fetch = |url: &str| crate::downloads::install_metadata_with(url, &cancel);
    if let Err(e) =
        download_for_owner(&pins, &own, &fetch, &cancel, &|line| eprintln!("{line}")).into_result()
    {
        eprintln!("{tag}: the missing assets were not downloaded: {e}");
    }
}

/// Downloads the pinned version from Mojang into `dir` when an account in the launcher owns
/// Minecraft (asked again now), else says what signing in would do, as the last line of the
/// not-found error.
fn download_for_owner(
    pins: &sources::Pins,
    dir: &Path,
    fetch: sources::Fetch,
    cancel: &AtomicBool,
    log: &dyn Fn(String),
) -> OwnerDownload {
    let mut accounts = account::Accounts::load();
    // Any account that owns the game may download it, not only the one that plays; a kept
    // trusted answer lets Play start but does not authorize a download, so ask afresh.
    let pass = account::launch_fresh(
        &account::Endpoints::live(),
        account::client_id().as_deref(),
        account::store(),
        &mut accounts,
    );
    if let Err(e) = accounts.save_renewed() {
        log(format!("Horizon: the accounts are not saved: {e}"));
    }
    let verified = matches!(pass, Ok(account::Launch { owner: Some(_), .. }));
    let signed_in = !accounts.accounts.is_empty();
    match download_for(pins, dir, pass, signed_in, fetch, cancel, log) {
        Ok(()) => OwnerDownload::Ok,
        Err(e) if verified => OwnerDownload::Failed(e),
        Err(e) => OwnerDownload::Unavailable(e),
    }
}

/// Downloads Minecraft `id` (any version on Mojang's list, its version file's sha1 from it) into
/// Horizon's own game folder, in the official launcher's layout, for an account that owns the
/// game (asked again now). Returns that folder.
pub fn download_version_for_owner(
    id: &str,
    manifest_sha1: &str,
    log: &dyn Fn(String),
) -> Result<PathBuf, String> {
    let dir = data_dir().join("minecraft");
    let fetch = crate::downloads::install_metadata;
    let pins = sources::Pins::for_version(id, manifest_sha1);
    download_for_owner(&pins, &dir, &fetch, &mojang::CANCEL, log)
        .into_result()
        .map_err(|e| e.trim_start_matches("\n  • ").to_string())?;
    Ok(dir)
}

/// The command that starts a Java instance's Minecraft, for an account that owns the game: its
/// version downloaded from Mojang the first time (then it starts offline too), the Java it needs
/// (the instance's own, else one found here, else Mojang's, downloaded), and the game in the
/// instance's folder. The caller wraps it (`launch::wrap`) and never logs it: it holds the token.
/// A Java instance's game, ready to start; `server` (`host[:port]`) is joined once it has.
pub fn java_game(
    instance: &crate::instances::Instance,
    server: Option<&str>,
    log: &dyn Fn(String),
) -> Result<Command, String> {
    let game = instance.java.as_ref().ok_or_else(|| {
        format!(
            "{} plays Horizon, not Minecraft: Java Edition",
            instance.name
        )
    })?;
    let player = account::java_player()?;
    let minecraft = data_dir().join("minecraft");
    let id = mojang::relative(&game.minecraft)?;
    let natives = minecraft.join("natives").join(&id);
    // Each version and loader profile is fetched once; it then starts offline too.
    let downloaded = |id: &str| -> Result<PathBuf, String> {
        Ok(minecraft
            .join("versions")
            .join(mojang::relative(id)?)
            .join(".downloaded"))
    };
    let marker = downloaded(&game.minecraft)?;
    if !marker.is_file() {
        let listed = crate::minecraft_versions::load()?;
        let version = listed.find(&game.minecraft)?;
        download_version_for_owner(&version.id, &version.sha1, log)?;
        fs::write(&marker, "").map_err(|e| format!("{}: {e}", marker.display()))?;
    }
    // The Java the game needs, which also runs a loader's installer.
    let file = |id: &str| -> Result<PathBuf, String> {
        Ok(minecraft
            .join("versions")
            .join(mojang::relative(id)?)
            .join(format!("{id}.json")))
    };
    let vanilla = crate::java_launch::read(&file(&game.minecraft)?)?;
    let need = crate::java::Need::of(&crate::java_launch::resolve(vanilla, &minecraft)?);
    let found = crate::java::pick(
        &need,
        game.home.as_deref(),
        &crate::java::mojang_runtimes(&crate::java::runtimes_dir()),
        &crate::java::installed(),
    )?;
    let runtime = match found {
        Some(runtime) => runtime,
        None => {
            log(format!("Downloading Java {} from Mojang", need.major));
            crate::java::install(&need, log)?
        }
    };
    let mut start = game.minecraft.clone();
    if let Some(loader) = &game.loader {
        start = loader.kind.profile_id(&loader.version, &game.minecraft);
        let marker = downloaded(&start)?;
        if !marker.is_file() {
            start = crate::loaders::install(
                loader,
                &game.minecraft,
                &minecraft,
                &runtime.java(),
                &get_bytes,
                log,
            )?;
            fs::write(downloaded(&start)?, "").map_err(|e| e.to_string())?;
        }
    }
    let version =
        crate::java_launch::resolve(crate::java_launch::read(&file(&start)?)?, &minecraft)?;
    let jvm_args = split_args(&game.jvm_args);
    fs::create_dir_all(&instance.home).map_err(|e| format!("{}: {e}", instance.home.display()))?;
    crate::java_launch::command(
        &version,
        &crate::java_launch::Launch {
            minecraft: &minecraft,
            game_dir: &instance.home,
            natives: &natives,
            java: &runtime.java(),
            memory_mb: game
                .memory_mb
                .unwrap_or(crate::instances::DEFAULT_MEMORY_MB),
            jvm_args: &jvm_args,
            player: &player,
            os: crate::java_launch::os_name(),
            window: game.window,
            server,
        },
    )
}

/// What [`download_for_owner`] does with the owner gate's answer: Mojang's files only for its
/// `owner`, an account the services said owns the game just now.
fn download_for(
    pins: &sources::Pins,
    dir: &Path,
    pass: Result<account::Launch, account::NoOwner>,
    signed_in: bool,
    fetch: sources::Fetch,
    cancel: &AtomicBool,
    log: &dyn Fn(String),
) -> Result<(), String> {
    let v = &pins.version;
    match pass {
        Ok(account::Launch {
            owner: Some((owner, _)),
            ..
        }) => {
            let name = owner.name;
            log(format!(
                "{name} owns Minecraft: downloading {v} from Mojang"
            ));
            let os = match sources::Os::current() {
                sources::Os::Linux => "linux",
                sources::Os::MacOs => "osx",
                sources::Os::Windows => "windows",
            };
             mojang::download_http(pins, dir, os, mojang::JOBS, fetch, cancel, log).map_err(|e| {
                 format!("\n  • Horizon tried to download {v} from Mojang for {name}, but: {e}")
             })
        }
        // An owner by its last answer, who can't be asked now.
        Ok(pass) => Err(format!(
            "\n  • Downloading {v} from Mojang needs your Microsoft account, which could not be \
             checked: {}",
            pass.offline.unwrap_or_default()
        )),
        Err(_) if signed_in => Err(
            "\n  • No signed-in account owns Minecraft: Java Edition, so Horizon can't download it."
                .into(),
        ),
        Err(_) => Err(crate::i18n::trf(
            "\n  • Sign in with a Microsoft account that owns Minecraft: Java Edition to download \
             {version} from Mojang.",
            &[("version", v)],
        )),
    }
}

mod release_selection;

/// One release's notes: the tag given, or the newest.
pub fn release_notes(tag: Option<&str>) -> Result<Release, String> {
    let releases = releases()?;
    match tag {
        Some(tag) => release_selection::by_tag(&releases, tag)
            .cloned()
            .ok_or_else(|| format!("No Horizon release is tagged {tag}.")),
        None => releases
            .into_iter()
            .next()
            .ok_or_else(|| "No release is published yet.".into()),
    }
}
// ----- Updates -----------------------------------------------------------------------------------

/// What a check found: a Horizon build newer than every installed one, and a newer launcher.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct Updates {
    pub horizon: Option<Release>,
    pub launcher: Option<Release>,
}

/// The newest installable game release, skipping pre-releases.
fn latest_installable_update(releases: &[Release]) -> Option<&Release> {
    releases.iter().find(|r| r.asset.is_some() && !r.prerelease)
}

/// Nightlies of the same date keep their signed catalog order when both are listed.
fn compare_catalog_versions(a: &str, b: &str, releases: &[Release]) -> std::cmp::Ordering {
    let by_version = compare_versions(a, b);
    if !by_version.is_eq() || a == b {
        return by_version;
    }
    let rank = |tag: &str| {
        releases
            .iter()
            .position(|release| release.nightly.is_some() && release.tag == tag)
    };
    rank(a).zip(rank(b)).map_or(by_version, |(a, b)| b.cmp(&a))
}

/// The current installable Nightly or release, if it isn't installed and no installed version
/// is newer. Keep the full catalog here so an unavailable same-day build still orders updates.
pub fn horizon_update(releases: &[Release], installed: &[String]) -> Option<Release> {
    let newest = latest_installable_update(releases)?;
    let newer = !installed.contains(&newest.tag)
        && installed
            .iter()
            .all(|t| compare_catalog_versions(&newest.tag, t, releases).is_ge());
    newer.then(|| newest.clone())
}

/// The newest launcher release with an archive for this platform, if newer than this launcher
/// ([`own_tag`]: a launcher from before 0.2 takes any `launcher@` release).
pub fn launcher_update(releases: &[Release]) -> Option<Release> {
    launcher_update_from(releases, &own_tag())
}

fn launcher_update_from(releases: &[Release], own: &str) -> Option<Release> {
    releases
        .iter()
        .find(|r| r.asset.is_some())
        .filter(|r| compare_launcher_versions(&r.tag, own).is_gt())
        .cloned()
}

/// Load the game's release list and both update kinds from the same snapshot. A list error
/// reaches both.
/// `fresh`: the bases are asked now, never the list read in the last [`FRESH`] (the Versions
/// page's Refresh). Links and the minimum version follow every verified list.
pub fn releases_and_updates(
    fresh: bool,
    on_releases: impl FnOnce(Result<(Vec<Release>, Links), String>),
) -> Result<Updates, String> {
    releases_and_updates_with(
        || release_list_with(fresh),
        installed,
        launcher_releases_in,
        on_releases,
    )
}

fn releases_and_updates_with(
    load: impl FnOnce() -> Result<crate::dist::Snapshot, String>,
    installed: impl FnOnce() -> Vec<String>,
    launchers: impl FnOnce(&horizon_release_sign::dist::Releases) -> Vec<Release>,
    on_releases: impl FnOnce(Result<(Vec<Release>, Links), String>),
) -> Result<Updates, String> {
    let snapshot = load();
    let list = match snapshot
        .as_ref()
        .map_err(String::clone)
        .and_then(|s| s.releases())
    {
        Ok(found) => found,
        Err(e) => {
            on_releases(Err(e.clone()));
            return Err(e);
        }
    };
    let releases = game_releases(list);
    let installed_versions = installed();
    let horizon = horizon_update(&releases, &installed_versions)
        .or_else(|| architecture_update(&releases, &installed_versions));
    on_releases(Ok((releases, list_links(list))));
    Ok(Updates {
        horizon,
        launcher: launcher_update(&launchers(list)),
    })
}

/// If the selected installed game has the wrong architecture, offer the same release again so
/// the preference also applies when there is no newer game version.
fn architecture_update(releases: &[Release], installed: &[String]) -> Option<Release> {
    if !can_choose_game_architecture() {
        return None;
    }
    let settings = Settings::load();
    let tag = crate::instances::selected_with(&settings)
        .installed_version(installed, settings.selected.as_deref())?;
    if !is_game_tag(&tag) {
        return None;
    }
    let release = releases.iter().find(|release| release.tag == tag)?;
    needs_game_architecture_install(&tag, release).then(|| release.clone())
}

/// A release-list check for both kinds of update.
pub fn check_updates() -> Result<Updates, String> {
    releases_and_updates(false, |_| {})
}

mod update_selection;
pub use update_selection::{select_after_update, selection_after_install, InstallCause};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum InstallMode {
    Select,
    Update,
    DownloadOnly,
}

/// Installs `tag` (or with "latest" the newest release, pre-releases left out).
pub fn install_tag(tag: &str, mode: InstallMode, progress: impl Fn(f32)) -> Result<String, String> {
    install_tag_with(
        tag,
        mode,
        || Ok([releases()?, release_selection::snapshot(tag)?].concat()),
        |release| install(release, progress),
    )
}

fn install_tag_with(
    tag: &str,
    mode: InstallMode,
    releases: impl FnOnce() -> Result<Vec<Release>, String>,
    download: impl FnOnce(&Release) -> Result<(), String>,
) -> Result<String, String> {
    let as_update = mode == InstallMode::Update;
    let target = if mode != InstallMode::Select {
        None
    } else {
        let settings = Settings::load_checked()?;
        let id = settings
            .instance
            .clone()
            .unwrap_or_else(|| crate::instances::selected_with(&settings).id);
        Some(crate::instances::manual_install_target(id)?)
    };
    let releases = releases()?;
    let release = if tag == "latest" {
        latest_installable_update(&releases).ok_or_else(|| crate::refusals::no_build(None))?
    } else {
        release_selection::by_tag(&releases, tag)
            .ok_or_else(|| format!("No Horizon release is tagged {tag}."))?
    };
    if release.asset.is_none() {
        if release.withdrawn {
            return Err(crate::refusals::withdrawn());
        }
        return Err(crate::refusals::no_build(Some(&release.tag)));
    }
    let before = installed();
    let downgrade = nightly_downgrade(release, &releases, &before);
    if let Some(warning) = &downgrade {
        eprintln!("{warning}");
    }
    download(release)?;
    if mode == InstallMode::DownloadOnly {
        return Ok(release.tag.clone());
    }
    if as_update && release.nightly.is_some() {
        if let Err(e) = mark_auto_installed(&release.tag) {
            eprintln!("Could not mark updated Nightly {}: {e}", release.tag);
        }
    }
    if as_update {
        // A rollback keeps the selection, but still needs readable settings before cleanup.
        Settings::edit_selection(Some(&before), |settings| {
            downgrade.is_none()
                && settings.apply_install(
                    &release.tag,
                    &before,
                    &installed(),
                    InstallCause {
                        update: true,
                        instance: None,
                    },
                )
        })?;
    } else if let Some(target) = target {
        crate::instances::finish_manual_install(&target, &release.tag)?;
    }
    if as_update && release.nightly.is_some() {
        crate::nightly::after_update(&release.tag);
    }
    prune_old_versions(&release.tag);
    Ok(release.tag.clone())
}

/// A warning when `release` is a Nightly older than a Nightly already installed: a rollback, which is
/// allowed, but never what an update should do silently (an older build served as the current one
/// shows its own date, since that date is signed). None otherwise.
pub fn nightly_downgrade(
    release: &Release,
    releases: &[Release],
    installed: &[String],
) -> Option<String> {
    release.nightly.as_ref()?;
    let newest = installed
        .iter()
        .filter(|v| crate::nightly::date_of(v).is_some())
        .filter(|v| compare_catalog_versions(&release.tag, v, releases).is_lt())
        .max_by(|a, b| compare_catalog_versions(a, b, releases))?;
    Some(crate::i18n::trf(
        "{tag} is older than {newest}, which is installed: installing it as a rollback. The selection \
         only moves to it when you pick it.",
        &[("tag", &release.tag), ("newest", newest)],
    ))
}

/// The launcher's own path, read once at start: after a self-update the running file is gone.
pub fn exe_path() -> &'static Path {
    &started_from().0
}

/// [`exe_path`] and the file that was there at start ([`file_id`]).
fn started_from() -> &'static (PathBuf, Option<(u64, u64)>) {
    static EXE: std::sync::OnceLock<(PathBuf, Option<(u64, u64)>)> = std::sync::OnceLock::new();
    EXE.get_or_init(|| {
        #[cfg(target_os = "android")]
        let exe = crate::android::program();
        #[cfg(not(target_os = "android"))]
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from(LAUNCHER_BINARY));
        let id = file_id(&exe);
        (exe, id)
    })
}

/// A file's device and inode; None when it can't be read, and on Windows.
fn file_id(path: &Path) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        fs::metadata(path).ok().map(|m| (m.dev(), m.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

/// Whether another launcher was put in this one's place on macOS while it runs (an update from
/// another window or the terminal, or Horizon.app replaced by hand). Keychain then refuses this
/// process a new sign-in, because its code isn't what is on disk (#27130).
pub fn replaced_while_running() -> bool {
    let (exe, started) = started_from();
    cfg!(target_os = "macos") && replaced(exe, *started)
}

/// A file that is gone doesn't count: a restart couldn't start it.
fn replaced(exe: &Path, started: Option<(u64, u64)>) -> bool {
    matches!((started, file_id(exe)), (Some(then), Some(now)) if then != now)
}

/// The AppImage this launcher runs from, when it does: the runtime sets `$APPIMAGE` to the file it
/// mounted and `$APPDIR` to the mount, while [`exe_path`] then names a copy inside that read-only
/// mount, gone with it. Updating and restarting work on this file, and the menu entry, shortcuts and
/// agent configurations start it.
pub fn appimage_path() -> Option<PathBuf> {
    appimage_path_in(
        std::env::var_os("APPIMAGE").as_deref(),
        std::env::var_os("APPDIR").as_deref(),
        exe_path(),
    )
}

/// `$APPIMAGE`, if it names a file still there and this binary runs from inside `$APPDIR`. Both
/// variables reach every child of an AppImage: a launcher a different AppImage's program started
/// must never take that program's file for its own (an update would overwrite it).
fn appimage_path_in(
    appimage: Option<&std::ffi::OsStr>,
    appdir: Option<&std::ffi::OsStr>,
    exe: &Path,
) -> Option<PathBuf> {
    let appdir = Path::new(appdir?);
    if !appdir.is_absolute() || !exe.starts_with(appdir) {
        return None;
    }
    appimage
        .map(PathBuf::from)
        .filter(|path| path.is_absolute() && path.is_file())
}

/// The file a self-update replaces and a restart starts: the AppImage when the launcher runs from
/// one, the binary this process started from otherwise.
pub fn update_target() -> PathBuf {
    appimage_path().unwrap_or_else(|| exe_path().to_path_buf())
}

/// The launcher archive this build installs from: the AppImage's when it runs from one (a `.tar.gz`
/// binary would be written inside the read-only mount), this platform's otherwise.
pub fn launcher_asset() -> Option<&'static str> {
    launcher_asset_running_from(appimage_path().is_some())
}

fn launcher_asset_running_from(appimage: bool) -> Option<&'static str> {
    if appimage {
        LAUNCHER_APPIMAGE_ASSET
    } else {
        LAUNCHER_ASSET
    }
}

/// Development builds and `HORIZON_LAUNCHER_NO_SELF_UPDATE` never replace themselves.
pub fn self_update_allowed() -> bool {
    !cfg!(debug_assertions) && std::env::var_os("HORIZON_LAUNCHER_NO_SELF_UPDATE").is_none()
}

/// The version in `horizon-launcher --version`'s output (`horizon-launcher 0.1.5`).
fn parse_version_output(out: &str) -> Option<&str> {
    out.trim()
        .strip_prefix("horizon-launcher ")
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

/// The version of the launcher binary now at `path`, which is not this process's once another
/// update (the command line, another window) has replaced the file. It waits for the answer
/// however long it takes: an update that couldn't read a newer launcher in place would put an
/// older one over it.
pub(crate) fn installed_launcher_version(path: &Path) -> Option<String> {
    let mut cmd = crate::process::command(path);
    crate::update_handoff::handoff_env(&mut cmd, false)
        .arg("--version")
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    let out = cmd.output().ok()?;
    parse_version_output(&String::from_utf8_lossy(&out.stdout)).map(String::from)
}

/// [`installed_launcher_version`] for a file that must prove it is a launcher (the mirror bridge,
/// which refuses whatever doesn't answer). Only a run that ends within `limit` and succeeds
/// answers: one still running then is killed and reaped, and neither it nor a failed run counts,
/// whatever it printed. The limit covers that process only: a process it started may outlive
/// this call. A run that succeeded gets at least `grace` to hand its output over.
pub(crate) fn launcher_version_within(
    path: &Path,
    limit: std::time::Duration,
    grace: std::time::Duration,
) -> Option<String> {
    use std::time::{Duration, Instant};
    let mut cmd = crate::process::command(path);
    crate::update_handoff::handoff_env(&mut cmd, false)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().ok()?;
    let deadline = Instant::now() + limit;
    let stdout = child.stdout.take()?;
    // Read beside the wait: output larger than the pipe holds would otherwise keep it running.
    let (sent, read) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = stdout.take(4096).read_to_end(&mut out);
        let _ = sent.send(out);
    });
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    if !status.success() {
        return None;
    }
    // A run that ended just before the limit still gets a moment to hand its output over. A
    // process it started that holds the output doesn't hold this call any longer than that.
    let left = deadline.saturating_duration_since(Instant::now());
    let out = read.recv_timeout(left.max(grace)).ok()?;
    parse_version_output(&String::from_utf8_lossy(&out)).map(String::from)
}

/// Puts `new` at `exe`, the path this launcher started from. The running process keeps its
/// file (unlinked) and works on. Unix only: `self_replace` asks the system where the running
/// binary is, and Linux answers "<path> (deleted)" once the file has been replaced, so a second
/// update in the same run failed with "No such file or directory". `before_swap` sees the copy
/// that is about to take `exe`'s place, last thing before it does; an error stops the update there.
#[cfg(unix)]
fn replace_binary(new: &Path, exe: &Path, before_swap: SwapCheck) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = exe.parent().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::NotFound, "the launcher has no folder")
    })?;
    let name = exe.file_name().unwrap_or_default().to_string_lossy();
    let temp = dir.join(format!(".{}", copy_name(&name)));
    let mode = fs::metadata(exe).map_or(0o755, |m| m.permissions().mode() | 0o111);
    copy_to_new(new, &temp)?;
    let result = fs::set_permissions(&temp, fs::Permissions::from_mode(mode))
        .and_then(|_| before_swap(&temp))
        .and_then(|_| fs::rename(&temp, exe));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// Windows keeps a running binary from being written or deleted but lets it be renamed: the
/// running one steps aside to `<name>.old-<pid>-<n>` in its folder, the new one takes its path,
/// and a later start removes the old file (`remove_replaced_binaries`). The `self_replace` crate
/// did this by copying the launcher under a random hidden name and starting that copy to delete
/// the original through a hidden `cmd.exe`, which Microsoft Defender quarantines as
/// Trojan:Script/Wacatac (#3175). `before_swap` as on Unix: before the running one steps aside.
#[cfg(not(unix))]
fn replace_binary(new: &Path, exe: &Path, before_swap: SwapCheck) -> std::io::Result<()> {
    use std::sync::atomic::{AtomicU32, Ordering};
    // A second update in the same run moves the first one's binary aside too.
    static MOVED: AtomicU32 = AtomicU32::new(0);
    let dir = exe.parent().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::NotFound, "the launcher has no folder")
    })?;
    let name = exe.file_name().unwrap_or_default().to_string_lossy();
    let pid = std::process::id();
    let temp = dir.join(copy_name(&name));
    let old = dir.join(format!(
        "{name}.old-{pid}-{}",
        MOVED.fetch_add(1, Ordering::Relaxed)
    ));
    copy_to_new(new, &temp)?;
    if let Err(e) = before_swap(&temp) {
        let _ = fs::remove_file(&temp);
        return Err(e);
    }
    match fs::rename(exe, &old) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            let _ = fs::remove_file(&temp);
            return Err(e);
        }
        _ => {}
    }
    if let Err(e) = fs::rename(&temp, exe) {
        let _ = fs::remove_file(&temp);
        return Err(match fs::rename(&old, exe) {
            Ok(()) => e,
            Err(restore) => not_put_back(e, &old, exe, &restore),
        });
    }
    Ok(())
}

/// What [`replace_binary`] does with the copy about to take the launcher's place.
type SwapCheck<'a> = &'a dyn Fn(&Path) -> std::io::Result<()>;

/// The name of the copy that takes `name`'s place, new for each attempt: this process's id and
/// the time (`<name>.update-<pid>-<nanoseconds>`), so a copy a killed update left behind never
/// stands in the way.
fn copy_name(name: &str) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    format!("{name}.update-{}-{now}", std::process::id())
}

/// Copies `new` to `temp`, a new file: anything already at `temp`, a link included, is refused
/// and left as it is, never followed or written through.
fn copy_to_new(new: &Path, temp: &Path) -> std::io::Result<()> {
    let mut from = fs::File::open(new)?;
    let mut to = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(temp)?;
    if let Err(e) = std::io::copy(&mut from, &mut to) {
        drop(to);
        let _ = fs::remove_file(temp);
        return Err(e);
    }
    Ok(())
}

/// The new launcher didn't take `exe`'s place, and the old one, moved aside to `old`, couldn't be
/// put back either: both errors, and where the old launcher is, so a player or support can rename
/// it back. It stays there: nothing removes it while `exe` is missing.
#[cfg_attr(unix, allow(dead_code))]
fn not_put_back(
    e: std::io::Error,
    old: &Path,
    exe: &Path,
    restore: &std::io::Error,
) -> std::io::Error {
    std::io::Error::new(
        e.kind(),
        format!(
            "{e}. Putting the old launcher back also failed ({restore}): it is {}; rename it to \
             {} to use it again.",
            old.display(),
            exe.display()
        ),
    )
}

/// The file every launcher locks to replace the launcher at `target` ([`lock_update`]): beside
/// what is replaced (the `.app` bundle on macOS, else the file), so launchers of either version
/// lock the same one.
pub(crate) fn update_lock_file(target: &Path) -> PathBuf {
    let place = app_bundle(target).unwrap_or(target);
    let name = place.file_name().unwrap_or_default().to_string_lossy();
    place.with_file_name(format!("{name}.lock"))
}

/// Locks `lock` for one replacement, waiting while another launcher holds it. Reading the version
/// in place, replacing it and putting the old one back after a failure happen under it, and the
/// startup cleanup ([`remove_replaced_binaries`]) takes it too. Two windows that staged the same
/// release and closed then go one after the other: the second reads the version the first put in
/// and changes nothing. Released when the file is dropped.
pub(crate) fn lock_update(lock: &Path) -> Result<fs::File, String> {
    fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock)
        .and_then(|file| file.lock().map(|()| file))
        .map_err(|e| format!("Could not lock {}: {e}", lock.display()))
}

/// Deletes the binaries earlier self-updates moved aside (`replace_binary`), and the copies of an
/// update that stopped before its new binary took its place (`<name>.update-<pid>-<nanoseconds>`,
/// or `<name>.update-<pid>` from older launchers). The one the
/// launcher just restarted from is still exiting, so this keeps trying for a few seconds in the
/// background; one that stays in use (another launcher window) goes on a later start.
#[cfg(windows)]
pub fn remove_replaced_binaries() {
    let exe = exe_path();
    let (Some(dir), Some(name)) = (exe.parent(), exe.file_name()) else {
        return;
    };
    let dir = dir.to_path_buf();
    let name = name.to_string_lossy().into_owned();
    let lock = update_lock_file(exe);
    std::thread::spawn(move || {
        for _ in 0..10 {
            if remove_replaced_once(&dir, &name, std::process::id(), &lock) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    });
}

/// Suffixes written by Windows setup and self-update beside the launcher executable:
/// `.update-<pid>`, `.update-<pid>-<nanoseconds>` ([`copy_name`]) and `.old-<pid>-<n>`.
pub(crate) fn is_windows_update_copy(suffix: &str) -> bool {
    let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let pair = |s: &str| {
        s.split_once('-')
            .is_some_and(|(pid, n)| number(pid) && number(n))
    };
    suffix
        .strip_prefix(".update-")
        .is_some_and(|s| number(s) || pair(s))
        || suffix.strip_prefix(".old-").is_some_and(pair)
}

/// One pass of [`remove_replaced_binaries`]: true when nothing is left. Nothing goes while a
/// launcher holds the update lock, whose `.update-` copy and the `.old-` file it would put
/// back after a failure are in use.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn remove_replaced_once(dir: &Path, name: &str, own_pid: u32, lock: &Path) -> bool {
    let Ok(lock) = fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock)
    else {
        return false;
    };
    if lock.try_lock().is_err() {
        return false;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return true;
    };
    let own = format!("{name}.update-{own_pid}");
    // This process's copies: `<own>` and, one per attempt, `<own>-<nanoseconds>` ([`copy_name`]).
    let is_own = |file: &str| {
        file.strip_prefix(&own)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
    };
    let mut left = false;
    for entry in entries.flatten() {
        let file = entry.file_name();
        let file = file.to_string_lossy();
        if !is_own(&file) && file.strip_prefix(name).is_some_and(is_windows_update_copy) {
            left |= fs::remove_file(entry.path()).is_err();
        }
    }
    !left
}

/// The app bundle the launcher runs from (`…/Horizon.app` for `…/Horizon.app/Contents/MacOS/
/// horizon-launcher`), or None for a bare binary, as launchers before the .app shipped.
pub fn app_bundle(exe: &Path) -> Option<&Path> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let app = contents.parent()?;
    (macos.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && app.extension()? == "app")
        .then_some(app)
}

/// Finds the first `*.app` folder under `dir`.
fn find_app(dir: &Path) -> Option<PathBuf> {
    for entry in fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.extension().is_some_and(|e| e == "app") {
                return Some(path);
            }
            if let Some(found) = find_app(&path) {
                return Some(found);
            }
        }
    }
    None
}

/// Puts a verified app bundle in place, retaining old bundles until no process uses them.
#[cfg(target_os = "macos")]
fn replace_bundle(new: &Path, app: &Path) -> Result<(), String> {
    crate::mac_update::replace_bundle(new, app)
}

/// Retired macOS launchers are removed only once their executable is no longer in use.
/// The GUI runs this on a worker after its first frame; CLI and MCP run it before their command.
pub fn cleanup_launcher_updates() {
    #[cfg(target_os = "macos")]
    if let Some(app) = app_bundle(exe_path()) {
        crate::mac_update::cleanup(app);
    }
}

#[cfg(not(target_os = "macos"))]
fn replace_bundle(_new: &Path, _app: &Path) -> Result<(), String> {
    Err("App bundles are a macOS thing.".into())
}

/// A launcher release downloaded and checked against its signed SHA256SUMS, waiting to take this
/// launcher's place: the new AppImage, `.app` bundle or binary, in a stage folder of its own inside
/// [`update_work_dir`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Staged {
    pub tag: String,
    pub payload: PathBuf,
    /// The signed SHA-256 of the archive beside it, checked again just before it goes in
    /// ([`place_checked`]).
    pub sha256: String,
}

/// Where launcher updates are downloaded and unpacked before one takes this launcher's place. Each
/// has its own folder in here, `<pid>-<nonce>`, named after the process that made it, because a
/// stage waits there until its window closes and other launchers stage updates meanwhile.
pub fn update_work_dir() -> PathBuf {
    data_dir().join(".launcher-update")
}

/// How long a stage whose process has gone is kept: the installer may still be working from it.
/// The window marks it when it hands it over ([`PendingUpdate::hand_over`]), so this counts from there.
const STAGE_GRACE: std::time::Duration = std::time::Duration::from_secs(60 * 60);
const HANDED_OVER: &str = "handed-over";
const UNPACKED: &str = "unpacked";
/// The archive's name in a stage says how to open it, in the installer too.
static ARCHIVE_ENDINGS: [&str; 3] = [".tar.gz", ".AppImage", ".zip"];

fn archive_name(url: &str) -> String {
    let ending = ARCHIVE_ENDINGS
        .iter()
        .find(|ending| url.ends_with(**ending))
        .unwrap_or(&".zip");
    format!("download{ending}")
}

/// The process that made the stage folder called `name`; None for any other name.
fn stage_owner(name: &str) -> Option<u32> {
    let (pid, nonce) = name.split_once('-')?;
    if nonce.len() != 32 || !nonce.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    pid.parse().ok()
}

pub(crate) fn new_stage_folder(work: &Path) -> Result<PathBuf, String> {
    let mut random = [0u8; 16];
    getrandom::fill(&mut random).map_err(|e| e.to_string())?;
    let nonce: String = random.iter().map(|b| format!("{b:02x}")).collect();
    let stage = work.join(format!("{}-{nonce}", std::process::id()));
    fs::create_dir_all(work).map_err(|e| e.to_string())?;
    fs::create_dir(&stage).map_err(|e| e.to_string())?;
    Ok(stage)
}

/// The stage folder directly under `work` that holds `payload`. None for a path anywhere else,
/// which is not an update a launcher staged, and which nothing may delete or install.
pub fn stage_folder(work: &Path, payload: &Path) -> Option<PathBuf> {
    use std::path::Component;
    let mut inside = payload.strip_prefix(work).ok()?.components();
    let Component::Normal(name) = inside.next()? else {
        return None;
    };
    stage_owner(name.to_str()?)?;
    let rest: Vec<_> = inside.collect();
    (!rest.is_empty() && rest.iter().all(|c| matches!(c, Component::Normal(_))))
        .then(|| work.join(name))
}

/// Removes the stage holding `payload`, and only that one.
pub fn remove_stage(work: &Path, payload: &Path) {
    if let Some(stage) = stage_folder(work, payload) {
        let _ = fs::remove_dir_all(stage);
    }
}

/// Owns the exact directory created by this worker, even during download or a data move.
struct StageDirectory {
    path: PathBuf,
    handed_over: bool,
}

impl Drop for StageDirectory {
    fn drop(&mut self) {
        if !self.handed_over {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

/// The worker, its queued message and the window pass this single cleanup owner along.
pub struct PendingUpdate {
    directory: StageDirectory,
    staged: Staged,
}

impl PendingUpdate {
    pub(crate) fn prepare(
        work: &Path,
        fill: impl FnOnce(&Path) -> Result<Staged, String>,
    ) -> Result<Self, String> {
        let directory = StageDirectory {
            path: new_stage_folder(work)?,
            handed_over: false,
        };
        let staged = fill(&directory.path)?;
        Ok(Self { directory, staged })
    }

    pub(crate) fn hand_over(
        mut self,
        spawn: impl FnOnce(&Staged) -> Result<(), String>,
    ) -> Result<(), String> {
        // Other launchers cannot identify the installer by the worker's PID. Start the
        // grace period before spawning, but leave cleanup armed until the spawn succeeds.
        let _ = fs::write(self.directory.path.join(HANDED_OVER), b"");
        spawn(&self.staged)?;
        self.directory.handed_over = true;
        Ok(())
    }
}

/// Removes what a crash or a killed window left behind: stages whose process has gone and that
/// nothing touched for [`STAGE_GRACE`], and the files launchers before stage folders kept directly
/// in `work`. A stage whose process is alive stays however old it is; when its number has been
/// reused, it only stays longer.
fn remove_abandoned_stages(work: &Path, now: std::time::SystemTime, alive: impl Fn(u32) -> bool) {
    let Ok(entries) = fs::read_dir(work) else {
        return;
    };
    for entry in entries.flatten() {
        if entry
            .file_name()
            .to_str()
            .and_then(stage_owner)
            .is_some_and(&alive)
        {
            continue;
        }
        let path = entry.path();
        let touched = [path.clone(), path.join(HANDED_OVER)]
            .iter()
            .filter_map(|p| fs::metadata(p).and_then(|m| m.modified()).ok())
            .max();
        let abandoned =
            touched.is_some_and(|t| now.duration_since(t).is_ok_and(|age| age >= STAGE_GRACE));
        if abandoned {
            let _ = match entry.file_type() {
                Ok(kind) if kind.is_dir() => fs::remove_dir_all(&path),
                _ => fs::remove_file(&path),
            };
        }
    }
}

/// Whether process `pid` is running. One this user may not look at counts as running.
#[cfg(unix)]
pub(crate) fn process_alive(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    // SAFETY: signal 0 sends nothing, it only asks whether the process is there.
    pid > 0
        && (unsafe { libc::kill(pid, 0) } == 0
            || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM))
}

/// Whether process `pid` is running. One this user may not look at counts as running.
#[cfg(windows)]
pub(crate) fn process_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_ACCESS_DENIED, STILL_ACTIVE,
    };
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    // SAFETY: the handle is checked before use and closed once; `code` outlives the call.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        let mut code = 0u32;
        // An exited process stays openable while something holds a handle to it.
        let running = GetExitCodeProcess(handle, &mut code) != 0 && code as i32 == STILL_ACTIVE;
        CloseHandle(handle);
        running
    }
}

pub(crate) fn file_sha256(path: &Path) -> Result<String, String> {
    let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hash = horizon_release_sign::Sha256::default();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            return Ok(hash.hex());
        }
        hash.update(&buf[..n]);
    }
}

/// Checks the stage's archive against the signed SHA-256 again, then hands `place` the launcher
/// from those same bytes: an AppImage is the archive, anything else is unpacked afresh, whatever
/// has happened to the stage since it was downloaded. Nothing is placed when the bytes differ.
pub fn place_checked(
    work: &Path,
    staged: &Staged,
    place: impl FnOnce(&Staged) -> Result<(), String>,
) -> Result<(), String> {
    let not_staged = || {
        format!(
            "{} is not a launcher update this launcher downloaded.",
            staged.payload.display()
        )
    };
    let stage = stage_folder(work, &staged.payload).ok_or_else(not_staged)?;
    let archive = ARCHIVE_ENDINGS
        .iter()
        .map(|ending| stage.join(format!("download{ending}")))
        .find(|path| path.is_file())
        .ok_or_else(not_staged)?;
    horizon_release_sign::check(&staged.tag, &staged.sha256, &file_sha256(&archive)?)?;
    // What goes in is found in the checked bytes again; only whether it is the archive itself (an
    // AppImage) comes from the stage.
    let payload = if staged.payload == archive {
        archive
    } else {
        let fresh = stage.join("checked");
        let _ = fs::remove_dir_all(&fresh);
        unpack(&archive, &archive.to_string_lossy(), &fresh)?;
        launcher_in(&fresh)?
    };
    place(&Staged {
        payload,
        ..staged.clone()
    })
}

/// Whether `installed`, the launcher in place, is already the release `tag` or a newer one.
pub(crate) fn already_in_place(installed: Option<&str>, tag: &str) -> bool {
    match (installed, launcher_version(tag)) {
        (Some(installed), Some(target)) => compare_launcher_versions(installed, target).is_ge(),
        _ => false,
    }
}

/// Downloads a launcher release and puts it in place of this one. The running process keeps
/// working; `restart` starts the new one. When the file there already is that release or
/// a newer one (updated from the command line or another window), there is nothing to do.
pub fn self_update(release: &Release, progress: impl Fn(f32)) -> Result<(), String> {
    if let Some(pending) = stage_update(release, &progress)? {
        let target = update_target();
        let _lock = lock_update(&update_lock_file(&target))?;
        // An installer may have put this release in while this one downloaded.
        let staged = &pending.staged;
        if !already_in_place(installed_launcher_version(&target).as_deref(), &staged.tag) {
            let work = pending.directory.path.parent().expect("stage under work");
            place_checked(work, staged, place_staged)?;
        }
    }
    progress(1.0);
    Ok(())
}

/// Downloads and unpacks a launcher release next to this one without putting it in place yet
/// ([`place_checked`] does, in this process or in the installer `update_handoff` starts), in a new
/// stage folder that no other launcher writes to. None when the file there already is that release
/// or a newer one.
pub fn stage_update(
    release: &Release,
    progress: impl Fn(f32),
) -> Result<Option<PendingUpdate>, String> {
    let target = launcher_version(&release.tag).unwrap_or("0");
    if installed_launcher_version(&update_target())
        .is_some_and(|v| v != VERSION && compare_launcher_versions(&v, target).is_ge())
    {
        return Ok(None);
    }
    let asset = launcher_asset().unwrap_or_default();
    let (pinned, proof) =
        launcher_pinned(&crate::dist::snapshot()?, &release.tag, &own_tag(), asset)?;
    let work = update_work_dir();
    remove_abandoned_stages(&work, std::time::SystemTime::now(), process_alive);
    PendingUpdate::prepare(&work, |stage| {
        // The proof stays with the stage: the handoff checks it again with the roles of its day.
        for (name, bytes) in [horizon_release_sign::SUMS, horizon_release_sign::SIGNATURE]
            .into_iter()
            .zip(proof)
        {
            fs::write(stage.join(name), bytes).map_err(|e| e.to_string())?;
        }
        fill_stage(stage, &release.tag, &pinned, &progress)
    })
    .map(Some)
}

/// The launcher archive `asset` of `tag`, as the snapshot offers it ([`offered_launcher`]), with
/// the `SHA256SUMS` and signature that prove it. Each base's pair is checked together: a wrong
/// pair gives way to the next base.
pub(crate) fn launcher_pinned(
    snapshot: &crate::dist::Snapshot,
    tag: &str,
    own: &str,
    asset: &str,
) -> Result<(Pinned, [Vec<u8>; 2]), String> {
    let (entry, file) = offered_launcher(snapshot, tag, own, asset)?;
    let bases = &snapshot.releases()?.bases;
    let names = [horizon_release_sign::SUMS, horizon_release_sign::SIGNATURE];
    let proof = crate::dist::small_set_from(bases, tag, &names, crate::dist::MAX_SUMS, |files| {
        let [sums, signature] = [&files[0], &files[1]].map(|f| f.clone().unwrap_or_default());
        let text = String::from_utf8_lossy(&signature);
        entry.check_launcher_sums(file, &sums, &text, &snapshot.roles)?;
        Ok([sums, signature])
    })?
    .ok_or_else(|| format!("{tag} is on none of Horizon's download hosts."))?;
    Ok((pinned_file(bases, entry, asset)?, proof))
}

/// `tag` and its file `asset` when the snapshot offers them as an update for the launcher `own`:
/// only a strictly newer launcher the list names.
fn offered_launcher<'a>(
    snapshot: &'a crate::dist::Snapshot,
    tag: &str,
    own: &str,
    asset: &str,
) -> Result<
    (
        &'a horizon_release_sign::dist::Tag,
        &'a horizon_release_sign::dist::File,
    ),
    String,
> {
    let not_offered = || format!("{tag} is not a launcher update Horizon's releases list offers.");
    if launcher_version(tag).is_none() || compare_launcher_versions(tag, own).is_le() {
        return Err(not_offered());
    }
    let entry = snapshot.releases()?.tag(tag).ok_or_else(not_offered)?;
    Ok((entry, entry.file(asset).ok_or_else(not_offered)?))
}

/// `staged` as the handoff's own snapshot still offers it to the launcher `own`: the stage's
/// `SHA256SUMS` and signature checked again with today's roles, and the archive's SHA-256 taken
/// from the list's pin, never from whoever started the handoff.
pub(crate) fn offered_stage(
    snapshot: &crate::dist::Snapshot,
    work: &Path,
    staged: &Staged,
    own: &str,
) -> Result<Staged, String> {
    let stage = stage_folder(work, &staged.payload).ok_or_else(|| {
        format!(
            "{} is not a launcher update this launcher downloaded.",
            staged.payload.display()
        )
    })?;
    let asset = launcher_asset().unwrap_or_default();
    let (entry, file) = offered_launcher(snapshot, &staged.tag, own, asset)?;
    let read = |name| fs::read(stage.join(name)).map_err(|e| e.to_string());
    let signature = read(horizon_release_sign::SIGNATURE)?;
    let sums = read(horizon_release_sign::SUMS)?;
    entry.check_launcher_sums(
        file,
        &sums,
        &String::from_utf8_lossy(&signature),
        &snapshot.roles,
    )?;
    Ok(Staged {
        sha256: file.sha256.clone(),
        ..staged.clone()
    })
}

fn fill_stage(
    stage: &Path,
    tag: &str,
    pinned: &Pinned,
    progress: &impl Fn(f32),
) -> Result<Staged, String> {
    let url = pinned.name.as_str();
    let archive = stage.join(archive_name(url));
    pinned.download(&archive, progress)?;
    let staged = |payload| {
        Ok(Staged {
            tag: tag.to_owned(),
            payload,
            sha256: pinned.sha256.clone(),
        })
    };
    // An AppImage is the whole program: the new one takes the place of the file `$APPIMAGE` names
    // (the running mount keeps its copy until `restart` starts it). Its archive is not a `.tar.gz`
    // to unpack, so this comes before the unpacking below.
    if appimage_path().is_some() {
        if !url.ends_with(".AppImage") {
            return Err(format!(
                "{tag} is not an AppImage, and this launcher runs from one. Install it from its release page instead."
            ));
        }
        return staged(archive);
    }
    let unpacked = stage.join(UNPACKED);
    unpack(&archive, url, &unpacked)?;
    staged(launcher_in(&unpacked)?)
}

/// What takes this launcher's place from the unpacked archive `unpacked`. A launcher inside
/// Horizon.app replaces the whole bundle (its Info.plist, icon and signature belong with the
/// binary); a bare binary, as older launchers are, only the binary, which the macOS archive also
/// holds (Horizon.app/Contents/MacOS/horizon-launcher).
fn launcher_in(unpacked: &Path) -> Result<PathBuf, String> {
    if app_bundle(exe_path()).is_some() {
        if let Some(new) = find_app(unpacked) {
            return Ok(new);
        }
    }
    find_file(unpacked, LAUNCHER_BINARY)
        .ok_or_else(|| "The download has no launcher binary.".into())
}

/// Puts a [`stage_update`]d launcher where this one runs from: the AppImage, the `.app` bundle
/// or the binary. [`place_checked`] calls this with the bytes it has just checked.
pub fn place_staged(staged: &Staged) -> Result<(), String> {
    let new = &staged.payload;
    if let Some(appimage) = appimage_path() {
        replace_binary(new, &appimage, &|_| Ok(())).map_err(|e| {
            format!(
                "Could not replace the AppImage at {}: {e}",
                appimage.display()
            )
        })?;
        return Ok(());
    }
    match app_bundle(exe_path()) {
        Some(app) if new.extension().is_some_and(|e| e == "app") => replace_bundle(new, app),
        _ => place_staged_at(staged, exe_path(), &|_| Ok(())),
    }
}

/// Puts a staged launcher binary at `target`: this launcher's own file, or the one a mirror
/// launcher's window named ([`crate::update_handoff`]'s bridge, which checks the copy and the
/// file it replaces in `before_swap`).
pub(crate) fn place_staged_at(
    staged: &Staged,
    target: &Path,
    before_swap: SwapCheck,
) -> Result<(), String> {
    replace_binary(&staged.payload, target, before_swap).map_err(|e| {
        format!(
            "Could not replace the launcher at {}: {e}",
            target.display()
        )
    })?;
    // An installed launcher's Uninstall entry names the new version (installer.rs).
    #[cfg(windows)]
    crate::installer::after_update(target, launcher_version(&staged.tag).unwrap_or(VERSION));
    Ok(())
}

/// The website's install page, where a launcher that can't update itself sends the player.
pub fn download_page(website: &str) -> String {
    format!("{}/docs/install", website.trim_end_matches('/'))
}

/// Whether this copy of the launcher can't put a new one in its place: its folder is read-only (a
/// disk image, or the read-only copy macOS runs a downloaded app from until it is moved, its "App
/// Translocation"), or on Windows it runs from the temporary folder, where Explorer and archive
/// tools run a program opened inside a `.zip` (and delete it later). Such a copy is told to download
/// the launcher again (#9287). Elsewhere a launcher unpacked in /tmp replaces itself fine.
pub fn cannot_replace_itself() -> bool {
    let target = update_target();
    let place = app_bundle(&target).unwrap_or(&target);
    place.parent().is_none_or(|dir| {
        !writable(dir) || (cfg!(windows) && in_temp_folder(dir, &std::env::temp_dir()))
    })
}

/// Whether a package manager owns this launcher: the update target is classified, rather than
/// the executable inside an AppImage's mount. Asked while the sidebar is drawn, and the launcher
/// doesn't move while it runs, so the path is resolved once.
pub fn package_managed_launcher() -> bool {
    static MANAGED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *MANAGED.get_or_init(|| {
        let target = update_target();
        let target = target.canonicalize().unwrap_or(target);
        crate::update_recovery::package_managed(&target)
    })
}

fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".horizon-write-check-{}", std::process::id()));
    let made = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .is_ok();
    let _ = fs::remove_file(&probe);
    made
}

/// `dir` is the temporary folder or inside it, however either is spelled: %TEMP% can use an
/// account's short name (`C:\Users\USERNA~1\...`) while the launcher's own path has the long one.
fn in_temp_folder(dir: &Path, temp: &Path) -> bool {
    let resolved = |path: &Path| plain(path.canonicalize().unwrap_or_else(|_| path.to_path_buf()));
    resolved(dir).starts_with(resolved(temp))
}

fn find_file(dir: &Path, name: &str) -> Option<PathBuf> {
    for entry in fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_file(&path, name) {
                return Some(found);
            }
        } else if entry.file_name() == name {
            return Some(path);
        }
    }
    None
}

/// Starts the launcher again (the updated binary, or the replaced AppImage) with the same
/// arguments in place of this one: on Linux the process becomes the new binary (exec), on Windows
/// and macOS the new one starts and this one exits. On macOS because Keychain's server keeps what
/// it knows of a process, and exec keeps the process. Returns only when the new one could not
/// start.
pub fn restart() -> String {
    restart_with(false)
}

/// [`restart`], marked as the restart for links.json's `min_launcher` when `for_minimum`
/// (`update_handoff::MIN_RESTARTED_ENV`).
pub fn restart_with(for_minimum: bool) -> String {
    prepare_job::stop_on_quit();
    let target = update_target();
    let mut cmd = restart_command(&target, std::env::args_os().skip(1), for_minimum);
    #[cfg(all(unix, not(target_os = "macos")))]
    let error = {
        use std::os::unix::process::CommandExt;
        cmd.exec()
    };
    #[cfg(any(not(unix), target_os = "macos"))]
    let error = match cmd.spawn() {
        Ok(_) => std::process::exit(0),
        Err(e) => e,
    };
    format!(
        "Could not start {}: {error}. Close the launcher and open it again.",
        target.display()
    )
}

fn restart_command(
    target: &Path,
    args: impl IntoIterator<Item = std::ffi::OsString>,
    for_minimum: bool,
) -> Command {
    let mut cmd = Command::new(target);
    crate::update_handoff::handoff_env(&mut cmd, for_minimum)
        .env("HORIZON_LAUNCHER_RESTARTED", "1")
        .args(args);
    cmd
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Job {
    Prepare,
    Client,
    Server,
}

/// A running process; its output arrives as `Msg::Line`, its end as `Msg::Exit`.
pub struct Running {
    pub child: Arc<Mutex<Child>>,
    pub stdin: Option<ChildStdin>,
    pub told: Arc<Mutex<Told>>,
}

/// What of a process's output and end the window is told.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Told {
    /// Its lines, then its `Msg::Exit`.
    #[default]
    All,
    /// Only its `Msg::BehindExit`: it runs behind another game.
    Behind,
    /// Nothing more: its end was sent.
    Ended,
}

pub use crate::run_leases::control::startup_cleanup;
pub use play_log::{prepare_command, starting, RuntimeGuard};

/// Spawn a terminal-attached game through the same lifetime protocol as GUI launches.
pub fn spawn_attached(cmd: &mut Command) -> std::io::Result<std::process::Child> {
    crate::run_leases::spawn(cmd, false, None)
}

mod game_start;
pub use game_start::{
    hand_over, has_started, spawn, stage, start_game, stop_start, stop_unless_started,
    take_late_stop, Launched, RunFolder, Started,
};

mod settings;
pub use settings::{Appearance, Settings, WhilePlaying};

mod messages;
pub use messages::{Msg, PlayFound};

#[cfg(test)]
use architecture::{
    architecture_for_pe_machine, game_architecture_install_needed, installed_architecture_matches,
    native_mod_architecture_message, supports_game_architecture_choice,
};
#[cfg(test)]
use crash_recovery::{
    configured_api, crash_report_in_since, start_crash_action_with_env, tail_of, ConfiguredApi,
    SKIP_API_FILE,
};
#[cfg(test)]
use launch::{agree_eula_in, strip_launcher_render_env};
#[cfg(test)]
use prepare_run::{
    external_prepare_commands, java, run_sounds, with_java, MOJANG_OFFERED_TEST_LOCK,
};
#[cfg(test)]
use resources::{
    cached_prepared, checked_prepared, legacy_fingerprint, output_version_in, reuse_prepared,
    sounds_in, sweep_copy_partials, try_preparation_locks, write_data_file, PreparedCache,
    LEGACY_EXPORTERS, PREPARED_TTL, REQUIRED_RUNTIME_REPORTS, RESOURCES_MANIFEST, RUNTIME_REPORTS,
};
#[cfg(test)]
pub(crate) use versions::ascii;
#[cfg(test)]
use versions::{
    disk_use_of, gone_from, installed_again_in, newest_first, prune_versions, stale_versions,
    AUTO_INSTALLED,
};

#[cfg(test)]
#[path = "backend/java_tests.rs"]
mod java_tests;

#[cfg(test)]
mod tests;
