//! `horizon-android-setup --files DIR --apk APK (--java-from URL | --check)`: everything the game
//! needs, made on the phone. The app (`launcher/src/android.rs`) runs it as a child process and reads
//! its standard output.
//!
//! 1. Minecraft's own files from Mojang: the version research-lock.json pins, each file checked
//!    against its SHA-1. None of them is in the APK.
//! 2. A Java 25 runtime for Android, checked against the SHA-256 pinned below.
//! 3. `horizon-prepare`, as on a desktop: it compiles Horizon's exporters, whose sources are in the
//!    APK, and runs them.
//!
//! Java and the downloads are deleted at the end: the game itself runs without them. A run that is
//! stopped keeps its finished files, and the next one goes on from there.
//!
//! Output lines: `step NAME`, `progress N` (0 to 1000), `log TEXT`; a failure is one `error TEXT`
//! line and exit code 1. `--check` prints nothing: 0 when the resources are ready, else 1.
#![forbid(unsafe_code)]

mod fetch;

use fetch::{Checksum, Download, Fetcher};
use horizon_platform::prepare as horizon_prepare;
use serde_json::Value;
use std::fs;
use std::io::{BufReader, Write};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

type Result<T> = std::result::Result<T, String>;

const PACKAGES: &str = "https://piston-meta.mojang.com/v1/packages";
const OBJECTS: &str = "https://resources.download.minecraft.net";
/// Where build.sh puts the version folder's files (the lock, the exporters' sources) in the APK.
const BUNDLE: &str = "assets/setup/";

/// This device's runtime below `--java-from`: its file and SHA-256. It is a program, so a file its
/// publisher replaced is refused until the new one is pinned here.
fn java_runtime(arch: &str) -> Option<(&'static str, &'static str)> {
    match arch {
        "aarch64" => Some((
            "jre25-android-arm64.tar.xz",
            "d3eb7afe2240c26728a1bb440502c5f18ac3883e932d202dd7f0c9bcbbce4c37",
        )),
        "x86_64" => Some((
            "jre25-android-x86_64.tar.xz",
            "7fca862ee1b2d5fe23cd9c9c3d9b7ad3c241947ad1a6cc9464ef2e674867105d",
        )),
        _ => None,
    }
}

fn say(kind: &str, text: &str) {
    // The app may be gone; the work goes on until the system ends it.
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{kind} {}", text.replace('\n', " "));
    let _ = out.flush();
}

/// Progress of a step that takes the thousandths `from..to` of the whole setup.
fn span(from: f32, to: f32) -> impl Fn(f32) + Sync {
    move |done| {
        let at = from + (to - from) * done.clamp(0.0, 1.0);
        say("progress", &format!("{}", at as u32));
    }
}

fn main() -> ExitCode {
    // The game runs this program to compile a WebAssembly mod, as a desktop game runs itself.
    if let Some(code) = horizon_mod_wasm::compile_child(std::env::args_os().skip(1)) {
        return ExitCode::from(code as u8);
    }
    let mut files = None;
    let mut apk = None;
    let mut java_from = None;
    let mut check = false;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--files") => files = args.next().map(PathBuf::from),
            Some("--apk") => apk = args.next().map(PathBuf::from),
            Some("--java-from") => java_from = args.next().and_then(|url| url.into_string().ok()),
            Some("--check") => check = true,
            _ => {
                say("error", &format!("unknown option {}", arg.display()));
                return ExitCode::from(2);
            }
        }
    }
    let (Some(files), Some(apk)) = (files, apk) else {
        say("error", "--files DIR and --apk APK are needed");
        return ExitCode::from(2);
    };
    let setup = Setup::new(files, apk);
    if check {
        return match setup.ready() {
            Ok(true) => ExitCode::SUCCESS,
            _ => ExitCode::FAILURE,
        };
    }
    let Some(java_from) = java_from else {
        say("error", "--java-from URL is needed");
        return ExitCode::from(2);
    };
    match setup.run(&java_from) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            say("error", &error);
            ExitCode::FAILURE
        }
    }
}

struct Setup {
    apk: PathBuf,
    /// The prepared resources: what is left when setup is done.
    resources: PathBuf,
    /// Everything below is deleted once the resources are ready.
    work: PathBuf,
    /// The version folder `horizon-prepare` works from.
    root: PathBuf,
    minecraft: PathBuf,
    java: PathBuf,
}

impl Setup {
    fn new(files: PathBuf, apk: PathBuf) -> Self {
        let work = files.join("setup");
        Self {
            apk,
            resources: files.join("resources"),
            root: work.join("root"),
            minecraft: work.join("minecraft"),
            java: work.join("java"),
            work,
        }
    }

    /// Whether the resources are complete and made for the version this app pins.
    fn ready(&self) -> Result<bool> {
        // The check reads only the lock.
        self.unpack(|name| name == "research-lock.json")?;
        Ok(horizon_prepare::check(&self.root, &self.resources)?.is_empty())
    }

    fn run(&self, java_from: &str) -> Result<()> {
        // The sources afresh: an older app's must not stay among them.
        remove(&self.root.join("mods"))?;
        self.unpack(|_| true)?;
        let fetcher = Fetcher::new()?;
        say("step", "minecraft");
        let version = self.minecraft_files(&fetcher)?;
        say("step", "java");
        self.java_files(&fetcher, java_from)?;
        say("step", "prepare");
        self.prepare(&version)?;
        say("step", "clean");
        remove(&self.work)?;
        say("progress", "1000");
        Ok(())
    }

    /// The APK's version folder files that `wanted` picks, into `root`.
    fn unpack(&self, wanted: impl Fn(&str) -> bool) -> Result<()> {
        let file = fs::File::open(&self.apk).map_err(|e| at(&self.apk, e))?;
        let mut apk = zip::ZipArchive::new(BufReader::new(file)).map_err(|e| at(&self.apk, e))?;
        for index in 0..apk.len() {
            let mut entry = apk.by_index(index).map_err(|e| at(&self.apk, e))?;
            let Some(path) = entry.enclosed_name() else {
                continue;
            };
            let Ok(name) = path.strip_prefix(BUNDLE) else {
                continue;
            };
            if entry.is_dir() || !name.to_str().is_some_and(&wanted) {
                continue;
            }
            let path = self.root.join(name);
            make_parent(&path)?;
            let mut out = fs::File::create(&path).map_err(|e| at(&path, e))?;
            std::io::copy(&mut entry, &mut out).map_err(|e| at(&path, e))?;
        }
        Ok(())
    }

    /// Mojang's files in the official launcher's layout, where `horizon-prepare` looks for them.
    /// Returns the version's name.
    fn minecraft_files(&self, fetcher: &Fetcher) -> Result<String> {
        let lock = read_json(&self.root.join("research-lock.json"))?;
        let version = text(&lock, "/minecraft/version")?;
        let folder = self.minecraft.join("versions").join(&version);
        let manifest_path = folder.join(format!("{version}.json"));
        let manifest_sha1 = text(&lock, "/minecraft/manifest_sha1")?;
        fetcher.get(&Download {
            url: format!("{PACKAGES}/{manifest_sha1}/{version}.json"),
            checksum: Checksum::Sha1(manifest_sha1),
            path: manifest_path.clone(),
            size: None,
        })?;
        let manifest = read_json(&manifest_path)?;
        let file = |pointer: &str, path: PathBuf| -> Result<Download> {
            Ok(Download {
                url: text(&manifest, &format!("{pointer}/url"))?,
                checksum: Checksum::Sha1(text(&manifest, &format!("{pointer}/sha1"))?),
                size: manifest
                    .pointer(&format!("{pointer}/size"))
                    .and_then(Value::as_u64),
                path,
            })
        };
        let assets = self.minecraft.join("assets");
        let index_id = text(&manifest, "/assetIndex/id")?;
        let index = file(
            "/assetIndex",
            assets.join("indexes").join(format!("{index_id}.json")),
        )?;
        fetcher.get(&index)?;

        let mut downloads = vec![
            file("/downloads/client", folder.join(format!("{version}.jar")))?,
            file("/downloads/server", self.server_jar())?,
        ];
        let bytes = fs::read(&manifest_path).map_err(|e| at(&manifest_path, e))?;
        let imported = self.root.join(".local/minecraft").join(&version);
        downloads.extend(
            horizon_prepare::artifacts::libraries_to_download(
                &self.minecraft.join("libraries"),
                &bytes,
                &imported,
            )
            .into_iter()
            .map(|library| Download {
                url: library.url,
                checksum: Checksum::Sha1(library.sha1),
                size: library.size,
                path: library.destination,
            }),
        );
        downloads.extend(objects(&read_json(&index.path)?, &assets.join("objects"))?);
        fetcher.get_all(&downloads, &span(0.0, 550.0))?;
        Ok(version)
    }

    fn server_jar(&self) -> PathBuf {
        self.minecraft.join("server.jar")
    }

    fn java_files(&self, fetcher: &Fetcher, from: &str) -> Result<()> {
        let progress = span(550.0, 620.0);
        let done = self.java.join("unpacked");
        // The first test build renamed the program; give it its name back.
        let renamed = self.java.join("bin/java-android");
        if renamed.is_file() {
            let java = self.java.join("bin/java");
            fs::rename(&renamed, &java).map_err(|e| at(&java, e))?;
        }
        if done.is_file() {
            return Ok(());
        }
        let arch = std::env::consts::ARCH;
        let (name, sha256) =
            java_runtime(arch).ok_or_else(|| format!("no Java runtime for {arch} devices"))?;
        let archive = Download {
            url: format!("{from}/{name}"),
            checksum: Checksum::Sha256(sha256.into()),
            path: self.work.join(name),
            size: None,
        };
        fetcher.get(&archive)?;
        progress(0.5);
        remove(&self.java)?;
        unpack_tar_xz(&archive.path, &self.java)?;
        fs::write(&done, "").map_err(|e| at(&done, e))?;
        remove(&archive.path)?;
        progress(1.0);
        Ok(())
    }

    /// The Java home `horizon-prepare` is given: scripts that start the runtime's `java` and
    /// `javac` with what they need on Android. It has no `/tmp` and an app no home folder, and
    /// `horizon-prepare` clears the variables a JVM reads options from.
    ///
    /// The runtime finds its files by its program name: only one called `java` uses its own path,
    /// any other takes `JAVA_HOME`. It starts itself again, as `bin/java`, unless its folders come
    /// first in `LD_LIBRARY_PATH` in just this order.
    fn java_home(&self) -> Result<PathBuf> {
        if !cfg!(target_os = "android") {
            return Ok(self.java.clone());
        }
        let home = self.work.join("java-home");
        let (bin, tmp) = (home.join("bin"), home.join("tmp"));
        for dir in [&bin, &tmp] {
            fs::create_dir_all(dir).map_err(|e| at(dir, e))?;
        }
        let (java, tmp) = (self.java.display(), tmp.display());
        for (name, options) in [
            (
                "java",
                format!("-XX:-UsePerfData '-Djava.io.tmpdir={tmp}' '-Duser.home={tmp}'"),
            ),
            (
                "javac",
                format!("-J-XX:-UsePerfData '-J-Djava.io.tmpdir={tmp}' '-J-Duser.home={tmp}'"),
            ),
        ] {
            let script = format!(
                "#!/system/bin/sh\n\
                 export JAVA_HOME='{java}'\n\
                 export LD_LIBRARY_PATH='{java}/lib/server:{java}/lib':\"$LD_LIBRARY_PATH\"\n\
                 exec '{java}/bin/{name}' {options} \"$@\"\n"
            );
            let path = bin.join(name);
            fs::write(&path, script).map_err(|e| at(&path, e))?;
            #[cfg(unix)]
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700))
                .map_err(|e| at(&path, e))?;
        }
        Ok(home)
    }

    fn prepare(&self, version: &str) -> Result<()> {
        let progress = span(620.0, 990.0);
        let log = |line: &str| say("log", line);
        let inputs = horizon_prepare::artifacts::Inputs::default();
        let options = horizon_prepare::Options {
            root: self.root.clone(),
            import: true,
            minecraft_dir: Some(self.minecraft.clone()),
            server_jar: Some(self.server_jar()),
            java_home: Some(self.java_home()?),
            inputs: inputs.clone(),
            output: Some(self.resources.clone()),
        };
        // The sounds come after the stamp that says the resources are ready, one at a time. So a
        // setup stopped among them isn't taken for a finished one, the stamp waits for the last.
        remove(&self.resources.join("assets/minecraft/sounds.json"))?;
        horizon_prepare::prepare_with_progress(&options, &log, &progress)?;
        let stamp = self.resources.join(horizon_prepare::STAMP);
        let made_by = fs::read(&stamp).map_err(|e| at(&stamp, e))?;
        remove(&stamp)?;
        horizon_prepare::add_assets(
            "sounds",
            &self.root,
            Some(&self.resources),
            Some(&self.minecraft),
            &inputs,
            &log,
        )?;
        fs::write(&stamp, made_by).map_err(|e| at(&stamp, e))?;
        let lacking = horizon_prepare::check(&self.root, &self.resources)?;
        if lacking.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "Minecraft {version} is not complete: {}",
                lacking.join("; ")
            ))
        }
    }
}

/// The asset index's files, each once (several names can share one object).
fn objects(index: &Value, store: &Path) -> Result<Vec<Download>> {
    let listed = index
        .get("objects")
        .and_then(Value::as_object)
        .ok_or("the asset index has no objects")?;
    let mut hashes = std::collections::BTreeMap::new();
    for (name, object) in listed {
        let hash = text(object, "/hash")?;
        if hash.len() != 40 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("{name} has a bad hash in the asset index"));
        }
        hashes.insert(hash, object.get("size").and_then(Value::as_u64));
    }
    Ok(hashes
        .into_iter()
        .map(|(hash, size)| Download {
            url: format!("{OBJECTS}/{}/{hash}", &hash[..2]),
            path: store.join(&hash[..2]).join(&hash),
            checksum: Checksum::Sha1(hash),
            size,
        })
        .collect())
}

fn unpack_tar_xz(archive: &Path, into: &Path) -> Result<()> {
    // Through a file: unpacked, the runtime is 160 MB, a lot of a phone's memory.
    let plain = archive.with_extension("");
    let mut input = BufReader::new(fs::File::open(archive).map_err(|e| at(archive, e))?);
    let mut output = std::io::BufWriter::new(fs::File::create(&plain).map_err(|e| at(&plain, e))?);
    lzma_rs::xz_decompress(&mut input, &mut output).map_err(|e| at(archive, format!("{e:?}")))?;
    output.flush().map_err(|e| at(&plain, e))?;
    drop(output);
    fs::create_dir_all(into).map_err(|e| at(into, e))?;
    let file = BufReader::new(fs::File::open(&plain).map_err(|e| at(&plain, e))?);
    // `unpack` refuses entries outside `into`.
    tar::Archive::new(file)
        .unpack(into)
        .map_err(|e| at(&plain, e))?;
    remove(&plain)
}

fn at(path: &Path, error: impl std::fmt::Display) -> String {
    format!("{}: {error}", path.display())
}

fn make_parent(path: &Path) -> Result<()> {
    match path.parent() {
        Some(parent) => fs::create_dir_all(parent).map_err(|e| at(parent, e)),
        None => Ok(()),
    }
}

/// Deletes a file or folder; one that isn't there is fine.
fn remove(path: &Path) -> Result<()> {
    let removed = if path.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    };
    match removed {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(at(path, e)),
        _ => Ok(()),
    }
}

fn read_json(path: &Path) -> Result<Value> {
    let bytes = fs::read(path).map_err(|e| at(path, e))?;
    serde_json::from_slice(&bytes).map_err(|e| at(path, e))
}

fn text(json: &Value, pointer: &str) -> Result<String> {
    json.pointer(pointer)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("{pointer} is missing from Mojang's version files"))
}
