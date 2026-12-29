//! What is the app's part on Android (docs/android.md). The game comes in the APK and runs as an
//! activity, so the launcher keeps a version folder that stands for it: a developer's own build,
//! which plays single-player worlds without an account. Setup and the launcher's commands are
//! programs among the APK's libraries; an app may run no others of its own.
use crate::{backend, instances};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, BufReader, Read, Seek};
use std::num::NonZeroUsize;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Set by the app: its APK, and the folder of its libraries.
const APK: &str = "HORIZON_ANDROID_APK";
const PROGRAMS: &str = "HORIZON_ANDROID_PROGRAMS";
/// In the APK: the game's commit, and with it the kit that native mods are compiled against.
const REVISION: &str = "assets/revision.txt";
const KIT: &str = "assets/mod-kit.tar.xz";
/// `xz -9`'s dictionary.
const DICTIONARY: usize = 64 << 20;
const PLAY: &str = "--horizon-android-play";
const GAME: &str = "dev.horizon.android:game";
/// `GameActivity` writes it into the played folder when the game ends by itself.
const ENDED: &str = "ended";
/// What the game is started with, one to a line, beside the links to its folders: the arguments
/// for the game (horizon-android), and `NAME=value` for `GameActivity`.
const ARGUMENTS: &str = "arguments";
const ENVIRONMENT: &str = "environment";
const STARTS_WITHIN: Duration = Duration::from_secs(30);
const LOOK: Duration = Duration::from_millis(500);

/// Opens the game's activity on a played folder, with the folder of a build of its own if any.
pub type Opens = fn(&Path, Option<&Path>) -> Result<(), String>;
static OPENS: OnceLock<Opens> = OnceLock::new();

/// Says how to open the game: only the app's window can.
pub fn opens(open: Opens) {
    let _ = OPENS.set(open);
}

fn variable(name: &str) -> Result<OsString, String> {
    std::env::var_os(name).ok_or_else(|| format!("{name} is not set."))
}

fn files() -> Result<PathBuf, String> {
    Ok(variable("HOME")?.into())
}

/// The launcher's commands, for what starts the launcher itself: the app's process is Android's.
pub fn program() -> PathBuf {
    let programs = std::env::var_os(PROGRAMS).unwrap_or_default();
    Path::new(&programs).join("libhorizon_launcher.so")
}

fn apk() -> Result<zip::ZipArchive<BufReader<fs::File>>, String> {
    let file = fs::File::open(variable(APK)?).map_err(|e| e.to_string())?;
    zip::ZipArchive::new(BufReader::new(file)).map_err(|e| e.to_string())
}

fn revision() -> Result<String, String> {
    let mut apk = apk()?;
    let entry = apk.by_name(REVISION).map_err(|e| e.to_string())?;
    let text = io::read_to_string(entry).map_err(|e| e.to_string())?;
    Ok(text.trim().to_owned())
}

/// Puts the APK's game among the versions, and has the launcher play it. For the window's start.
pub fn start() -> Result<(), String> {
    let tag = version()?;
    let mut settings = backend::Settings::load();
    let selected = settings.selected.as_deref();
    if selected.is_none_or(|tag| !backend::is_installed(tag))
        || settings.install_new_versions != Some(false)
    {
        settings.selected = Some(tag.clone());
        // Versions for other systems, whose programs don't run here.
        settings.install_new_versions = Some(false);
        settings.save()?;
    }
    // Those of the app's earlier versions, unless a build or an instance is of one.
    let installed = backend::installed();
    for old in installed.iter().filter(|old| **old != tag) {
        let used = installed
            .iter()
            .filter_map(|tag| crate::native_mods::about(tag))
            .any(|about| about.base == **old)
            || instances::list()
                .iter()
                .any(|i| i.version.as_deref() == Some(old));
        if stands_in(old) && !used {
            let _ = fs::remove_dir_all(backend::version_dir(old));
        }
    }
    Ok(())
}

/// Whether `tag` stands for a game in an APK: its program is empty.
fn stands_in(tag: &str) -> bool {
    crate::developer_install::is_developer(tag)
        && fs::metadata(backend::version_dir(tag).join(backend::CLIENT))
            .is_ok_and(|client| client.len() == 0)
}

/// The version folder of the APK's game, made if there is none. Only builds made from it are
/// started from their folder.
pub fn version() -> Result<String, String> {
    let revision = revision()?;
    let tag = format!("developer-{revision}");
    let dir = backend::version_dir(&tag);
    if !dir.join(backend::COMPLETE).is_file() {
        let said = |e: io::Error| format!("{}: {e}", dir.display());
        // What a stopped attempt left.
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).map_err(said)?;
        let write = |name: &str, text: &str| fs::write(dir.join(name), text).map_err(said);
        write(
            "developer.json",
            &format!("{{\"revision\":\"{revision}\"}}"),
        )?;
        write(backend::CLIENT, "")?;
        // Setup prepares Minecraft for the game in the APK, in the app's own folder.
        let resources = backend::resources(&tag);
        fs::create_dir_all(resources.parent().unwrap_or(&dir)).map_err(said)?;
        symlink(files()?.join("resources"), &resources).map_err(said)?;
        let source = kits().join(&revision).join("source.tar");
        symlink(source, dir.join("developer-source.tar")).map_err(said)?;
        write(backend::COMPLETE, "")?;
    }
    Ok(tag)
}

// The mod kit: the game as libraries (`sdk`, as tools/prebuilt_game.py makes it) and what Rust's
// compiler needs on a phone (`tools`).

fn kits() -> PathBuf {
    backend::data_dir().join("mod-kit")
}

/// Whether this phone can build native mods, and this APK: older Androids end the compiler.
pub fn builds() -> bool {
    extern "C" {
        fn android_get_device_api_level() -> libc::c_int;
    }
    // SAFETY: a plain call that reads a system property.
    let level = unsafe { android_get_device_api_level() };
    level >= 31 && apk().is_ok_and(|mut apk| apk.by_name(KIT).is_ok())
}

/// The folder of the kit, unpacked once for each game.
pub(crate) fn kit() -> Result<PathBuf, String> {
    let kit = kits().join(revision()?);
    if !kit.is_dir() {
        crate::backend::play_step("unpacking the mod kit");
        // Another game's kit is no use to this one, and they are large.
        let _ = fs::remove_dir_all(kits());
        let partial = kits().join("partial");
        fs::create_dir_all(&partial).map_err(|e| e.to_string())?;
        archive()?
            .and_then(|archive| unpack(archive, &partial))
            .map_err(|e| format!("Could not unpack the mod kit: {e}"))?;
        fs::rename(&partial, &kit).map_err(|e| e.to_string())?;
    }
    Ok(kit)
}

/// The archive in the APK, read from its place there: the decoder wants a reader of its own.
fn archive() -> Result<io::Result<impl io::Read + 'static>, String> {
    let mut apk = apk()?;
    let entry = apk
        .by_name(KIT)
        .map_err(|_| "This version of the app can't build native mods.")?;
    // It is stored there as it is.
    let start = entry
        .data_start()
        .filter(|_| entry.compression() == zip::CompressionMethod::Stored);
    let (start, size) = (start.ok_or("The mod kit is packed twice.")?, entry.size());
    Ok(fs::File::open(variable(APK)?).and_then(|mut file| {
        file.seek(io::SeekFrom::Start(start))?;
        Ok(BufReader::new(file).take(size))
    }))
}

fn unpack(archive: impl io::Read + 'static, into: &Path) -> io::Result<()> {
    let decoder = xz4rust::XzDecoder::in_heap_with_alloc_dict_size(1 << 20, DICTIONARY);
    let buffer = NonZeroUsize::new(1 << 16).expect("not zero");
    let tar = xz4rust::XzReader::new_with_buffer_size_and_decoder(archive, buffer, decoder);
    tar::Archive::new(tar).unpack(into)
}

// Setup, which downloads and prepares Minecraft.

/// The program (android/rust/horizon-android-setup). It says what it does a line at a time.
pub(crate) fn setup() -> Result<Command, String> {
    let programs = variable(PROGRAMS)?;
    DONE.store(1, std::sync::atomic::Ordering::Relaxed);
    let mut cmd = Command::new(Path::new(&programs).join("libhorizon_setup.so"));
    cmd.arg("--files")
        .arg(files()?)
        .arg("--apk")
        .arg(variable(APK)?)
        // The Java runtime leaves the C++ library to the app; setup adds the runtime's own.
        .env("LD_LIBRARY_PATH", &programs)
        .env_remove("JAVA_HOME");
    Ok(cmd)
}

/// How much of setup is done, in thousandths; 0 when it doesn't run.
static DONE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub(crate) fn progress() -> Option<usize> {
    let done = DONE.load(std::sync::atomic::Ordering::Relaxed);
    (done > 0).then_some(done)
}

/// One of setup's lines as the launcher says it; none when it only tells how far it is.
pub(crate) fn said(line: &str) -> Option<String> {
    use backend::PrepareStep::{Files, Java, Prepare};
    let (kind, text) = line.split_once(' ').unwrap_or((line, ""));
    let step = |step, text: &str| {
        backend::set_prepare_step(step);
        Some(crate::i18n::tr(text).to_string())
    };
    match (kind, text) {
        ("step", "minecraft") => return step(Files, "Downloading Minecraft from Mojang"),
        ("step", "java") => return step(Java, "Downloading Java"),
        ("step", _) => return step(Prepare, "Preparing the game"),
        ("progress", done) => {
            let done = done.parse().unwrap_or(0).clamp(1, 1000);
            DONE.store(done, std::sync::atomic::Ordering::Relaxed);
        }
        ("log" | "error", text) => return Some(text.to_owned()),
        _ => return Some(line.to_owned()),
    }
    None
}

// Play.

/// The game of `tag` as the launcher starts any game: a program that lives as long as it does.
pub(crate) fn client(tag: &str) -> Command {
    let mut cmd = Command::new(program());
    cmd.arg(PLAY).arg(backend::version_dir(tag));
    cmd
}

/// Setup has ended.
pub(crate) fn setup_ended() {
    DONE.store(0, std::sync::atomic::Ordering::Relaxed);
}

/// Opens the game's activity if `cmd` is one of [`client`]'s. Its own process then only waits.
pub(crate) fn open(cmd: &Command) -> io::Result<()> {
    let args: Vec<&OsStr> = cmd.get_args().collect();
    let Some(at) = args.iter().position(|arg| *arg == PLAY) else {
        return Ok(());
    };
    let said = |e: String| io::Error::other(e);
    let (version, args) = args[at + 1..]
        .split_first()
        .ok_or_else(|| said("The game's version is missing.".into()))?;
    let version = Path::new(version);
    let value = |name: &str| {
        let at = args.iter().rposition(|arg| *arg == name)?;
        args.get(at + 1).map(PathBuf::from)
    };
    let set = |name: &str| {
        let (_, value) = cmd.get_envs().find(|(key, _)| *key == name)?;
        value.map(PathBuf::from)
    };
    let files = files().map_err(said)?;
    let game = value("--game-dir")
        .or_else(|| set("HORIZON_HOME"))
        .unwrap_or_else(|| files.join("game"));
    let folder = files.join("play");
    fs::create_dir_all(&folder)?;
    let _ = fs::remove_file(folder.join(ENDED));
    let link = |to: PathBuf, name: &str| {
        let at = folder.join(name);
        let _ = fs::remove_file(&at);
        symlink(to, at)
    };
    link(files.join("resources"), "resources")?;
    link(game, "game")?;
    link(files.join("home"), "home")?;
    // The game finds these three in the folder.
    let own = ["--resources", "--game-dir", "--home"];
    let mut lines = Vec::new();
    let mut all = args.iter().map(|arg| arg.to_string_lossy());
    while let Some(arg) = all.next() {
        if own.contains(&&*arg) {
            all.next();
        } else {
            lines.push(arg);
        }
    }
    fs::write(folder.join(ARGUMENTS), lines.join("\n"))?;
    let theirs = |(name, value): (&OsStr, Option<&OsStr>)| {
        let (name, value) = (name.to_str()?, value?.to_str()?);
        let one = name.starts_with("HORIZON_") && name != "HORIZON_HOME" && !value.contains('\n');
        one.then(|| format!("{name}={value}"))
    };
    let set: Vec<_> = cmd.get_envs().filter_map(theirs).collect();
    fs::write(folder.join(ENVIRONMENT), set.join("\n"))?;
    let built = version.join("native-mods.json").is_file();
    let open = OPENS
        .get()
        .ok_or_else(|| said("Only the app can start the game.".into()))?;
    open(&folder, built.then_some(version)).map_err(said)
}

/// The process that [`client`] names: waits for the game's to come and to end.
pub fn play() -> Option<i32> {
    std::env::args_os().find(|arg| arg == PLAY)?;
    let began = Instant::now();
    while running().is_none() {
        if began.elapsed() > STARTS_WITHIN {
            eprintln!("The game did not start.");
            return Some(1);
        }
        std::thread::sleep(LOOK);
    }
    while running().is_some() {
        std::thread::sleep(LOOK);
    }
    let ended = files().is_ok_and(|files| files.join("play").join(ENDED).is_file());
    if !ended {
        eprintln!("The game was ended while it ran.");
    }
    Some(i32::from(!ended))
}

/// The game's process: Android names it after its activity's.
fn running() -> Option<i32> {
    let of = |pid: &i32| fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    fs::read_dir("/proc")
        .ok()?
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
        .find(|pid| of(pid).starts_with(GAME.as_bytes()))
}

/// Stops the game that runs, as the player asked.
pub fn stop_game() {
    if let Some(pid) = running() {
        if let Ok(files) = files() {
            let _ = fs::write(files.join("play").join(ENDED), "");
        }
        // SAFETY: a plain call; the process is this app's, or the system refuses.
        unsafe { libc::kill(pid, libc::SIGKILL) };
    }
}
