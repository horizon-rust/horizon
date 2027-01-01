//! Minecraft folder discovery, Java runtime setup, and preparer/sounds execution.
use super::*;

/// The Minecraft folders whose asset store can hold what a prepared version lacks: Horizon's own
/// download first, then the one chosen in the launcher, the official launcher's (or
/// HORIZON_MINECRAFT_DIR), the folder other launchers' files are linked into, then every
/// launcher's default folder.
pub(super) fn minecraft_folders() -> Vec<PathBuf> {
    let mut folders = vec![data_dir().join("minecraft")];
    folders.extend(Settings::load().minecraft_dir);
    folders.extend([
        prepare::artifacts::minecraft_dir(None),
        data_dir().join(sources::LINKED),
    ]);
    folders.extend(
        sources::Folders::current()
            .map(|f| sources::known_folders(sources::Os::current(), &f))
            .unwrap_or_default()
            .into_iter()
            .map(|(_, dir)| dir),
    );
    let mut found: Vec<PathBuf> = Vec::new();
    for folder in folders {
        if folder.is_dir() && !found.contains(&folder) {
            found.push(folder);
        }
    }
    found
}

/// The official launcher's game directory, else the first other launcher's found
/// (sources.rs); preparing looks in all of them anyway.
pub fn default_minecraft_dir() -> Option<PathBuf> {
    let folders = sources::Folders::current()?;
    sources::known_folders(sources::Os::current(), &folders)
        .into_iter()
        .map(|(_, dir)| dir)
        .find(|dir| dir.is_dir())
}

pub(super) fn python(stop: &prepare_job::Stop<'_>) -> Option<&'static str> {
    let candidates: &[&'static str] = if cfg!(windows) {
        &["py", "python"]
    } else {
        &["python3", "python"]
    };
    candidates.iter().copied().find(|p| {
        let mut cmd = crate::process::command(p);
        cmd.arg("--version");
        prepare_job::execute(cmd, Some(&mut |_, _| {}), stop).is_ok()
    })
}

/// The version's horizon-prepare binary, when it ships one.
pub(super) fn preparer_binary(dir: &Path) -> Option<PathBuf> {
    let binary = dir.join(if cfg!(windows) {
        "horizon-prepare.exe"
    } else {
        "horizon-prepare"
    });
    binary.is_file().then_some(binary)
}

/// The folder of the Microsoft Store's Minecraft Launcher (the one Windows offers, and the Xbox
/// app's) under `local`, `%LOCALAPPDATA%`. Its game files are in `%APPDATA%\.minecraft` like the
/// other launcher's, but the Java it downloads is in this folder's `runtime`, so a preparation
/// found none and downloaded the same runtime from Mojang again (411 files, 100 MB for 26.3).
pub(super) fn store_launcher_folder(local: &Path) -> PathBuf {
    local.join(r"Packages\Microsoft.4297127D64EC6_8wekyb3d8bbwe\LocalCache\Local")
}

/// The Java home for this version: a runtime for precompiled exporters, a JDK for older
/// preparers or changed sources. Forward the selection to external preparers too.
/// Else try the official launcher's Java in `games`, then download the runtime named by
/// `manifest` into Horizon's game folder (Mojang's runtimes are whole JDKs).
pub(super) fn java(
    major: i64,
    compiler: bool,
    games: &[PathBuf],
    manifest: &Path,
    log: &dyn Fn(String),
    stop: &prepare_job::Stop<'_>,
) -> Result<PathBuf, String> {
    let find = |homes: &[PathBuf]| {
        prepare::java::find_with_probe(major, homes, compiler, &|cmd| prepare_job::probe(cmd, stop))
    };
    if let Ok(jdk) = find(&[]) {
        return Ok(jdk.home());
    }
    let mut runtimes: Vec<PathBuf> = Vec::new();
    for home in games
        .iter()
        .flat_map(|game| prepare::java::minecraft_runtimes(&game.join("runtime")))
    {
        if !runtimes.contains(&home) {
            runtimes.push(home);
        }
    }
    let missing = match find(&runtimes) {
        Ok(jdk) => return Ok(jdk.home()),
        Err(e) => e,
    };
    if stop.requested() {
        return Err(prepare_job::cancelled());
    }
    let component = read_json(manifest)
        .and_then(|json| json["javaVersion"]["component"].as_str().map(String::from))
        .ok_or_else(|| missing.clone())?;
    // Mojang builds its Linux Java for glibc: without glibc's loader (NixOS without nix-ld,
    // musl distributions) it cannot start, so don't download it.
    if cfg!(all(target_os = "linux", target_arch = "x86_64")) && !Path::new(GLIBC_LOADER).exists() {
        return Err(format!(
            "{missing}\n  • Minecraft's own Java from Mojang needs glibc ({GLIBC_LOADER} is missing; on NixOS, enable programs.nix-ld), so install compatible Java instead."
        ));
    }
    let cancel = stop.downloads();
    let fetch = |url: &str| crate::downloads::install_metadata_with(url, cancel);
    let runtime = data_dir().join("minecraft").join("runtime");
    let home = mojang::java_runtime_http(&component, &runtime, mojang::JOBS, &fetch, cancel, log)
        .map_err(|e| {
        format!("{missing}\n  • Horizon also tried to download Minecraft's own Java from Mojang, but: {e}")
    })?;
    // On macOS the download's Java home is inside its jre.bundle (#17894).
    let home = prepare::java::runtime_home(&home).unwrap_or(home);
    find(&[home]).map(|jdk| jdk.home())
}

/// The dynamic loader glibc programs on x86-64 Linux start through.
pub(crate) const GLIBC_LOADER: &str = "/lib64/ld-linux-x86-64.so.2";

/// Runs `cmd` with Java at `home`: JAVA_HOME names it and its `bin` leads the PATH, as the
/// versions' own preparers look for Java.
pub(super) fn with_java(cmd: &mut Command, home: &Path) {
    let mut path = vec![home.join("bin")];
    path.extend(
        std::env::var_os("PATH")
            .iter()
            .flat_map(std::env::split_paths),
    );
    cmd.env("JAVA_HOME", home);
    if let Ok(path) = std::env::join_paths(path) {
        cmd.env("PATH", path);
    }
}

/// Why no Minecraft folder could be prepared from, after the download from Mojang failed with
/// `download` (a line starting with a bullet). Folders that have the game but lack `incomplete` (a
/// library's file name) get one short sentence, and the window offers the download again
/// ([`prepare_offers_mojang`]); otherwise every folder looked in, with what it lacks.
pub(super) fn incomplete_or_not_found(
    version: &str,
    checked: &[(PathBuf, String)],
    chosen: &Path,
    incomplete: Option<String>,
    download: &str,
) -> String {
    match incomplete {
        Some(file) => {
            MOJANG_OFFERED.store(true, std::sync::atomic::Ordering::Relaxed);
            let why = download.trim_start_matches("\n  • ");
            format!("{} {why}", sources::incomplete(version, &file))
        }
        None => sources::not_found(version, checked, chosen) + download,
    }
}

/// Where the preparation takes Minecraft's files from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MinecraftFrom {
    /// Horizon's own pinned store (downloaded/reused from Mojang) when a signed-in account
    /// verifiably owns the game; otherwise the player's own install (any launcher's).
    Install,
    /// Mojang, for the signed-in account that owns the game ("Download and prepare").
    Mojang,
}

/// A preparation's steps, in the order they run, as Home names them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PrepareStep {
    /// Minecraft's files: found in an install, or downloaded from Mojang.
    Files,
    Java,
    Sounds,
    /// horizon-prepare's own work on those files.
    Prepare,
}

impl PrepareStep {
    pub const ALL: [PrepareStep; 4] = [Self::Files, Self::Java, Self::Sounds, Self::Prepare];

    pub fn name(self) -> &'static str {
        match self {
            Self::Files => "Game files",
            Self::Java => "Java",
            Self::Sounds => "Sounds",
            Self::Prepare => "Prepare",
        }
    }
}

/// The step the preparation under way is at (`PrepareStep::ALL`'s index).
pub(super) static PREPARE_STEP: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

pub fn prepare_step() -> PrepareStep {
    PrepareStep::ALL[PREPARE_STEP.load(std::sync::atomic::Ordering::Relaxed)]
}

pub fn set_prepare_step(step: PrepareStep) {
    PREPARE_STEP.store(step as usize, std::sync::atomic::Ordering::Relaxed);
}

/// Set when the last [`preparer`] failed because the only Minecraft folders with the game lack a
/// library and the download from Mojang didn't happen: the window then offers that download.
pub(super) static MOJANG_OFFERED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[cfg(test)]
pub(super) static MOJANG_OFFERED_TEST_LOCK: Mutex<()> = Mutex::new(());

/// Whether the last failed preparation offers Download from Mojang ([`MOJANG_OFFERED`]).
pub fn prepare_offers_mojang() -> bool {
    MOJANG_OFFERED.load(std::sync::atomic::Ordering::Relaxed)
}

/// Checks what the preparation needs and picks how to run it. PLAY.txt describes the same
/// steps: the player's own launcher install, the server jar from that version's own json, and
/// Java (and Python, for versions before horizon-prepare). Also returns the Minecraft folder
/// to prepare from: `minecraft`, or the files another launcher keeps, linked into the official
/// launcher's layout (sources.rs).
pub(super) fn preparer(
    tag: &str,
    minecraft: &Path,
    from: MinecraftFrom,
    log: &dyn Fn(String),
    stop: &prepare_job::Stop<'_>,
) -> Result<(Command, PathBuf, Option<Command>), String> {
    set_prepare_step(PrepareStep::Files);
    // Deleted while the window was open: never the folder's OS error from the steps below.
    if !is_installed(tag) && !matches!(stop, prepare_job::Stop::Pending(_)) {
        return Err(version_gone(tag));
    }
    MOJANG_OFFERED.store(false, std::sync::atomic::Ordering::Relaxed);
    let version = game_version(tag);
    let dir = version_dir(tag);
    let reused = prepare::artifacts::reuse_imported_with(
        &dir,
        &|line| log(line.to_string()),
        Some(&|| stop.pause()),
    )?;
    let chosen = minecraft.to_path_buf();
    // Resolved even when the game files are reused: the assets still come from the install.
    let pins = read_json(&dir.join("research-lock.json"))
        .and_then(|lock| sources::Pins::read(&lock))
        .ok_or("The version's research-lock.json doesn't pin the Minecraft files")?;
    let cancel = stop.downloads();
    let minecraft = {
        let own = data_dir().join("minecraft");
        let mut known = vec![("Horizon's own download", own.clone())];
        known.extend(
            sources::Folders::current()
                .map(|f| sources::known_folders(sources::Os::current(), &f))
                .unwrap_or_default(),
        );
        let fetch = |url: &str| crate::downloads::install_metadata_with(url, cancel);
        let linked = data_dir().join(sources::LINKED);
        // Reused game files need only the assets: a folder missing libraries still has them.
        // Otherwise a library this version already imported needn't be in the folder.
        let imported = prepare::artifacts::Lock::read(&dir).map(|lock| lock.directory);
        let whole = imported.as_ref().ok().filter(|_| !reused);
        prepare_minecraft_dir(
            &PrepareMinecraft {
                chosen: minecraft,
                own: &own,
                known: &known,
                linked: &linked,
                pins: &pins,
                whole: whole.map(PathBuf::as_path),
                reused,
                from,
            },
            &fetch,
            &|pins, dir, fetch, log| download_for_owner(pins, dir, fetch, cancel, log),
            log,
        )?
    };
    let manifest = minecraft
        .join("versions")
        .join(&version)
        .join(format!("{version}.json"));
    let binary = preparer_binary(&dir);
    let python = match binary {
        Some(_) => None,
        None => Some(python(stop).ok_or(
            "This version prepares with Python: Python 3.10 or newer is needed. Install it, or pick a newer version.",
        )?),
    };
    // The Java the version pins, found as horizon-prepare finds it, so a missing one is
    // reported (or downloaded) before the server jar is downloaded. Versions from before
    // java_major ran Java 25.
    let major = read_json(&dir.join("research-lock.json"))
        .and_then(|lock| lock["minecraft"]["java_major"].as_i64())
        .unwrap_or(25);
    let mut games = vec![chosen, minecraft.clone(), data_dir().join("minecraft")];
    games.extend(
        sources::Folders::current()
            .map(|f| sources::known_folders(sources::Os::current(), &f))
            .unwrap_or_default()
            .into_iter()
            .map(|(_, dir)| dir),
    );
    if cfg!(windows) {
        games.extend(dirs::data_local_dir().map(|local| store_launcher_folder(&local)));
    }
    set_prepare_step(PrepareStep::Java);
    let java_home = java(
        major,
        !prepare::exporters::available(&dir),
        &games,
        &manifest,
        log,
        stop,
    )?;
    let jar = data_dir()
        .join("server-jars")
        .join(format!("{version}.jar"));
    if !reused {
        // The server's URL and sha1 come from the version file's bytes read once and checked
        // against the pins, not from a later read of the path.
        let bytes = fs::read(&manifest).map_err(|e| format!("{}: {e}", manifest.display()))?;
        if !pins.manifests.contains(&sources::sha1_hex(&bytes)) {
            return Err(format!(
                "{} is not the pinned {version} version file",
                manifest.display()
            ));
        }
        let json: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", manifest.display()))?;
        let server = &json["downloads"]["server"];
        let artifact = crate::downloads::Artifact {
            url: server["url"]
                .as_str()
                .ok_or_else(|| format!("{} has no server download", manifest.display()))?
                .into(),
            sha1: server["sha1"]
                .as_str()
                .ok_or("The server download has no SHA-1")?
                .into(),
            size: server["size"].as_u64(),
            path: jar.clone(),
        };
        log(format!(
            "Checking and downloading the {version} server jar from Mojang"
        ));
        let http = crate::downloads::shared()?.session();
        crate::downloads::run(http.download(&artifact, cancel))?;
    }

    if let Some(binary) = binary {
        if prepare::sources_sha256(&dir.join(PREPARER_CRATE)).as_deref()
            == Some(prepare::SOURCES_SHA256)
        {
            let mut cmd = prepare_job::linked(&dir, &minecraft)?;
            cmd.arg(java_home);
            if !reused {
                cmd.arg(jar);
            }
            return Ok((cmd, minecraft, None));
        }
        let (mut cmd, sounds) = external_prepare_commands(
            &binary,
            &dir,
            &minecraft,
            &pins,
            (!reused).then_some(jar.as_path()),
        );
        with_java(&mut cmd, &java_home);
        return Ok((cmd, minecraft, Some(sounds)));
    }
    let mut cmd = Command::new(python.unwrap());
    with_java(&mut cmd, &java_home);
    cmd.current_dir(&dir)
        .args(["-u", "tools/prepare_native_client.py"]);
    if !reused {
        cmd.args(["--prepare", "--server-jar"]).arg(&jar);
    }
    cmd.arg("--minecraft-dir").arg(&minecraft);
    Ok((cmd, minecraft, None))
}

/// Older preparers import the asset folder's version JSON in both commands. Keep
/// a reused Mojang manifest paired with its libraries. A normalized Prism manifest
/// isn't a pinned version JSON and those preparers reject it as such (#32453).
pub(super) fn external_prepare_commands(
    binary: &Path,
    dir: &Path,
    minecraft: &Path,
    pins: &sources::Pins,
    server_jar: Option<&Path>,
) -> (Command, Command) {
    let mut prepare = Command::new(binary);
    let mut sounds = crate::process::command(binary);
    sounds.arg("sounds");
    for cmd in [&mut prepare, &mut sounds] {
        cmd.current_dir(dir)
            .arg("--root")
            .arg(dir)
            .arg("--minecraft-dir")
            .arg(minecraft);
    }
    if let Some(jar) = server_jar {
        prepare.args(["--prepare", "--server-jar"]).arg(jar);
    } else if fs::read_to_string(dir.join(PREPARER_CRATE).join("src/main.rs"))
        .is_ok_and(|source| source.contains("--version-json"))
    {
        let path = dir
            .join(".local/minecraft")
            .join(&pins.version)
            .join("manifest.json");
        if pins.manifest_accepted(&path) {
            prepare.arg("--version-json").arg(&path);
            sounds.arg("--version-json").arg(&path);
        }
    }
    (prepare, sounds)
}

/// Copies the pinned version's sounds from the player's own launcher install into the version's
/// resources (`horizon-prepare sounds`), each line to `log`. Sound is optional, so a launcher
/// install without them is a line in the log, never a failed preparation. The version's own
/// preparer does it when it is not the launcher's and knows how; versions from before it read
/// the sounds where the launcher's preparer puts them.
pub(super) fn sounds(
    tag: &str,
    minecraft: &Path,
    external: Option<Command>,
    log: &dyn Fn(String),
    stop: &prepare_job::Stop<'_>,
) {
    let dir = version_dir(tag);
    let external = external.filter(|sounds| {
        let mut cmd = crate::process::command(sounds.get_program());
        cmd.arg("--help");
        let mut supported = false;
        let mut check = |stderr: bool, line: String| {
            supported |= !stderr && line.contains("horizon-prepare sounds");
        };
        prepare_job::execute(cmd, Some(&mut check), stop).is_ok() && supported
    });
    if stop.requested() {
        return;
    }
    set_prepare_step(PrepareStep::Sounds);
    log("Copying the sounds from your Minecraft install".into());
    let command = match external {
        Some(cmd) => Ok(cmd),
        None => prepare_job::linked(&dir, minecraft),
    };
    let result = command.and_then(|cmd| run_sounds(cmd, log, stop));
    if let Err(e) = result {
        if !stop.requested() {
            log(format!("No sound (the game will be silent): {e}"));
        }
    }
}

pub(super) fn run_sounds(
    cmd: Command,
    log: &dyn Fn(String),
    stop: &prepare_job::Stop<'_>,
) -> Result<(), String> {
    let mut errors = Vec::new();
    let mut error_bytes = 0usize;
    let mut read = |stderr, line: String| {
        if stderr {
            if error_bytes < 64 * 1024 {
                error_bytes += line.len() + 1;
                errors.push(line);
            }
        } else {
            log(line);
        }
    };
    let status = prepare_job::execute(cmd, Some(&mut read), stop)?;
    if status.success() {
        Ok(())
    } else {
        let text = errors.join("\n");
        Err(text.trim().trim_start_matches("error: ").to_string())
    }
}
