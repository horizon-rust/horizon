//! `horizon-server prepare`: downloads the pinned version's files from Mojang once the owner accepts the
//! EULA, and runs `horizon-prepare` on them, so a host needs nothing copied from another computer
//! (docs/server.md, "Game files").
//!
//! research-lock.json pins the version file's SHA-1, and the version file lists every other file's, so each
//! download is checked against that chain. They go to `.horizon/mojang/` in the server folder, laid out as
//! the official launcher's folder, and are deleted once the game files are prepared.

use crate::{engine, import_resources, init, process};
use horizon_platform::java_properties::now_millis;
use horizon_platform::prepare::java;
use horizon_platform::server_files::eula;
use horizon_server_launch::{self as launch, config::Config};
use serde_json::Value;
use sha1::{Digest, Sha1};
use std::{
    io::Read,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};

const VERSION_FILES: &str = "https://piston-meta.mojang.com/v1/packages";
const OBJECTS: &str = "https://resources.download.minecraft.net";
/// The index of Mojang's Java runtimes, the one the official launcher reads.
const JAVA_RUNTIMES: &str = "https://launchermeta.mojang.com/v1/products/java-runtime/2ec0cc96c44e5a76b9c8b7c39df7210883d12871/all.json";
/// Files downloaded at a time: most of a version is small assets.
const JOBS: usize = 16;
/// The most a file of no listed size may hold (the Java indexes).
const UNLISTED_CAP: u64 = 64 << 20;

/// What research-lock.json pins.
struct Pins {
    version: String,
    manifest_sha1: String,
}

/// One file to download: where from, what it must be, where to.
struct Item {
    url: String,
    sha1: String,
    size: Option<u64>,
    path: PathBuf,
}

type Fetch<'a> = &'a (dyn Fn(&str, u64) -> Result<Vec<u8>, String> + Sync);

/// `prepare [--eula]`.
pub fn command(dir: &Path, args: &[String]) -> Result<(), String> {
    if let Some(other) = args.iter().find(|a| *a != "--eula") {
        return Err(format!("prepare: unknown option {other}"));
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    accept_eula(dir, !args.is_empty() || init::Answers::from_env()?.eula)?;

    let (preparer, root) = preparer()?;
    let output = import_resources::destination(dir);
    // Held to the end: another `prepare` must not delete the downloads this one is still using.
    let _lock = hold_lock(dir)?;
    if prepared(&preparer, &root, &output) {
        println!("The game files in {} are ready.", output.display());
        return Ok(());
    }

    let lock = root.join("research-lock.json");
    let lock: Value = read_json(&lock)?;
    let game = &lock["minecraft"];
    let pins = Pins {
        version: text(game, "version")?,
        manifest_sha1: text(game, "manifest_sha1")?,
    };
    let cache = dir.join(".horizon/mojang");
    keep_apart(&cache, &output)?;
    let agent = ureq::AgentBuilder::new()
        .https_only(true)
        .user_agent("horizon-server")
        .timeout_read(Duration::from_secs(60))
        .build();
    let fetch = |url: &str, cap: u64| -> Result<Vec<u8>, String> {
        let mut body = Vec::new();
        agent
            .get(url)
            .call()
            .map_err(|e| format!("{url}: {e}"))?
            .into_reader()
            .take(cap.saturating_add(1))
            .read_to_end(&mut body)
            .map_err(|e| format!("{url}: {e}"))?;
        Ok(body)
    };

    let manifest = download_game(&pins, &cache, std::env::consts::OS, &fetch)?;
    let major = game["java_major"]
        .as_i64()
        .ok_or("research-lock.json has no java_major")?;
    if java::find_runtime(major, &[]).is_err() {
        download_java(
            &text(&manifest["javaVersion"], "component")?,
            &cache,
            &fetch,
        )?;
    }

    println!("Preparing the game files (a few minutes)...");
    let status = process::command(&preparer)
        .arg("--prepare")
        .arg("--root")
        .arg(&root)
        .arg("--minecraft-dir")
        .arg(&cache)
        .arg("--server-jar")
        .arg(cache.join("server.jar"))
        .arg("--output")
        .arg(&output)
        .status()
        .map_err(|e| format!("{}: {e}", preparer.display()))?;
    if !status.success() {
        return Err(format!(
            "horizon-prepare failed ({status}); run `horizon-server prepare` again, which keeps what it downloaded"
        ));
    }
    if let Err(e) = std::fs::remove_dir_all(&cache) {
        println!("Couldn't delete {}: {e}", cache.display());
    }
    println!("Prepared the game files in {}.", output.display());
    Ok(())
}

/// What `run` and `start` do before looking for the game files: `prepare`, once the EULA is accepted, when there
/// are none or the ones it writes are out of date.
pub fn if_needed(dir: &Path, config: &Config) -> Result<(), String> {
    // A build from source has no horizon-prepare beside it: the missing files message says what to do.
    if !eula::agreed(&dir.join("eula.txt")).unwrap_or(false) || !available() {
        return Ok(());
    }
    let program = launch::program(config, dir).ok();
    let found = launch::resources(config, dir, program.as_deref()).ok();
    if owners_own(found.as_deref(), &import_resources::destination(dir)) {
        return Ok(());
    }
    command(dir, &[])
}

/// Whether this install can prepare the game files itself.
pub fn available() -> bool {
    preparer().is_ok()
}

/// Game files found somewhere `prepare` doesn't write are the owner's: it leaves them alone.
fn owners_own(found: Option<&Path>, destination: &Path) -> bool {
    // By where they lead: an installed release's .local is a link to the destination.
    let real = |path: &Path| dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    found.is_some_and(|found| real(found) != real(destination))
}

/// Nothing is downloaded until the owner accepts the EULA: here, or already in eula.txt.
fn accept_eula(dir: &Path, accept: bool) -> Result<(), String> {
    let path = dir.join("eula.txt");
    if eula::agreed(&path).unwrap_or(false) {
        return Ok(());
    }
    if !accept {
        return Err(format!(
            "preparing downloads Minecraft from Mojang, under its End User License Agreement: {}\n\
             If you agree to it, run `horizon-server prepare --eula` (or set HORIZON_EULA=true)",
            eula::EULA_LINK
        ));
    }
    std::fs::write(&path, eula::file(now_millis(), true))
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// One `prepare` at a time in a server folder, from the readiness check to deleting the downloads.
fn hold_lock(dir: &Path) -> Result<std::fs::File, String> {
    // Beside the downloads, not in them: they are deleted while it is held.
    let path = dir.join(".horizon/mojang.lock");
    let error = |e: std::io::Error| format!("{}: {e}", path.display());
    std::fs::create_dir_all(dir.join(".horizon")).map_err(error)?;
    let file = std::fs::File::create(&path).map_err(error)?;
    if file.try_lock().is_err() {
        println!("Waiting for another horizon-server to finish preparing...");
        file.lock().map_err(error)?;
    }
    Ok(file)
}

/// Refuses game files inside the download folder, which is deleted once they are prepared.
fn keep_apart(cache: &Path, output: &Path) -> Result<(), String> {
    // Created, so links and `..` are followed to where the folders really are.
    let real = |path: &Path| {
        std::fs::create_dir_all(path)
            .and_then(|()| dunce::canonicalize(path))
            .map_err(|e| format!("{}: {e}", path.display()))
    };
    if real(output)?.starts_with(real(cache)?) {
        return Err(format!(
            "[engine] resources ({}) is inside {}, which is deleted after preparing: choose another folder",
            output.display(),
            cache.display()
        ));
    }
    Ok(())
}

/// `horizon-prepare` beside this program, and the folder above it that holds research-lock.json.
fn preparer() -> Result<(PathBuf, PathBuf), String> {
    let exe = std::env::current_exe()
        .and_then(dunce::canonicalize)
        .map_err(|e| format!("this program's path: {e}"))?;
    let preparer = exe.with_file_name(format!("horizon-prepare{}", std::env::consts::EXE_SUFFIX));
    let root = preparer
        .ancestors()
        .skip(1)
        .find(|d| d.join("research-lock.json").is_file());
    match root {
        Some(root) if preparer.is_file() => Ok((preparer.clone(), root.to_path_buf())),
        _ => Err(format!(
            "{} and its research-lock.json are needed: install a Horizon release",
            preparer.display()
        )),
    }
}

/// Whether `output` holds what this release prepares and the server can start on it.
fn prepared(preparer: &Path, root: &Path, output: &Path) -> bool {
    process::command(preparer)
        .arg("--check")
        .arg("--root")
        .arg(root)
        .arg("--output")
        .arg(output)
        .output()
        .is_ok_and(|done| {
            let gaps = String::from_utf8_lossy(&done.stdout);
            usable(output, done.status.success(), &gaps)
        })
}

/// `--check` compares versions but reads none of the derived files, so the server's own start check does that.
/// What it lacks that only a client draws or plays doesn't count.
fn usable(output: &Path, complete: bool, gaps: &str) -> bool {
    (complete || only_client_extras_missing(gaps)) && engine::check_prepared(output).is_ok()
}

fn only_client_extras_missing(gaps: &str) -> bool {
    const EXTRAS: [&str; 5] = ["packs", "panorama", "fonts", "languages", "sounds"];
    !gaps.trim().is_empty()
        && gaps.lines().all(|gap| {
            gap.trim_end()
                .rsplit_once("horizon-prepare ")
                .is_some_and(|(_, command)| EXTRAS.contains(&command))
        })
}

/// The version file, both jars, this system's libraries and every asset but the sounds, into `cache`.
/// Returns the version file.
fn download_game(pins: &Pins, cache: &Path, os: &str, fetch: Fetch) -> Result<Value, String> {
    let version = &pins.version;
    let versions = cache.join("versions").join(version);
    let manifest = Item {
        url: format!("{VERSION_FILES}/{}/{version}.json", pins.manifest_sha1),
        sha1: pins.manifest_sha1.clone(),
        size: None,
        path: versions.join(format!("{version}.json")),
    };
    download(std::slice::from_ref(&manifest), fetch)?;
    let manifest = read_json(&manifest.path)?;

    let item = |listed: &Value, path: PathBuf| -> Result<Item, String> {
        Ok(Item {
            url: text(listed, "url")?,
            sha1: text(listed, "sha1")?,
            size: listed["size"].as_u64(),
            path,
        })
    };
    let downloads = &manifest["downloads"];
    let mut game = vec![
        item(
            &downloads["client"],
            versions.join(format!("{version}.jar")),
        )?,
        item(&downloads["server"], cache.join("server.jar"))?,
    ];
    let os = if os == "macos" { "osx" } else { os };
    let libraries = manifest["libraries"]
        .as_array()
        .ok_or("the version file has no libraries")?;
    for library in libraries.iter().filter(|l| allowed(l, os)) {
        let artifact = &library["downloads"]["artifact"];
        if !artifact.is_null() {
            let path = cache
                .join("libraries")
                .join(relative(&text(artifact, "path")?)?);
            game.push(item(artifact, path)?);
        }
    }
    let index = &manifest["assetIndex"];
    let index_path = cache
        .join("assets/indexes")
        .join(relative(&format!("{}.json", text(index, "id")?))?);
    game.push(item(index, index_path.clone())?);
    println!("Downloading Minecraft {version} from Mojang...");
    download(&game, fetch)?;

    let index = read_json(&index_path)?;
    let objects = index["objects"]
        .as_object()
        .ok_or("the asset index has no objects")?;
    let mut assets = std::collections::BTreeMap::new();
    for (_, object) in objects.iter().filter(|(name, _)| !name.ends_with(".ogg")) {
        let hash = text(object, "hash")?;
        if hash.len() != 40 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("bad asset hash {hash:?} in the asset index"));
        }
        let path = format!("{}/{hash}", &hash[..2]);
        assets.insert(
            hash.clone(),
            Item {
                url: format!("{OBJECTS}/{path}"),
                sha1: hash,
                size: object["size"].as_u64(),
                path: cache.join("assets/objects").join(path),
            },
        );
    }
    let assets: Vec<Item> = assets.into_values().collect();
    println!("Downloading {} assets...", assets.len());
    download(&assets, fetch)?;
    Ok(manifest)
}

/// Mojang's Java runtime `component` into `cache/runtime`, where `horizon-prepare` looks for it.
fn download_java(component: &str, cache: &Path, fetch: Fetch) -> Result<(), String> {
    use std::env::consts::{ARCH, OS};
    let needed = "install the Java that research-lock.json's java_major names, then prepare again";
    let platform = match (OS, ARCH) {
        ("linux", "x86_64") => "linux",
        ("macos", "aarch64") => "mac-os-arm64",
        ("macos", "x86_64") => "mac-os",
        ("windows", "x86_64") => "windows-x64",
        ("windows", "aarch64") => "windows-arm64",
        _ => return Err(format!("Mojang has no Java for this system: {needed}")),
    };
    // Mojang builds its Linux Java for glibc: without glibc's loader it cannot start.
    if OS == "linux" && !Path::new("/lib64/ld-linux-x86-64.so.2").exists() {
        return Err(format!("Mojang's Java needs glibc: {needed}"));
    }
    let index: Value = serde_json::from_slice(&fetch(JAVA_RUNTIMES, UNLISTED_CAP)?)
        .map_err(|e| format!("Mojang's Java index: {e}"))?;
    let listed = &index[platform][component][0]["manifest"];
    if listed.is_null() {
        return Err(format!(
            "Mojang has no {component} for {platform}: {needed}"
        ));
    }
    let manifest = Item {
        url: text(listed, "url")?,
        sha1: text(listed, "sha1")?,
        size: listed["size"].as_u64(),
        path: cache.join("runtime").join(format!("{component}.json")),
    };
    download(std::slice::from_ref(&manifest), fetch)?;
    let manifest = read_json(&manifest.path)?;
    let files = manifest["files"]
        .as_object()
        .ok_or("Mojang's Java manifest lists no files")?;
    let home = cache
        .join("runtime")
        .join(component)
        .join(platform)
        .join(component);
    let (mut downloads, mut executables, mut links) = (Vec::new(), Vec::new(), Vec::new());
    for (name, file) in files {
        let path = home.join(relative(name)?);
        match file["type"].as_str() {
            Some("file") => {
                let raw = &file["downloads"]["raw"];
                if file["executable"] == true {
                    executables.push(path.clone());
                }
                downloads.push(Item {
                    url: text(raw, "url")?,
                    sha1: text(raw, "sha1")?,
                    size: raw["size"].as_u64(),
                    path,
                });
            }
            Some("link") => {
                let target = text(file, "target")?;
                if !link_stays_inside(Path::new(name), &target) {
                    return Err(format!("unsafe link {target:?} in Mojang's Java manifest"));
                }
                links.push((path, target));
            }
            _ => {}
        }
    }
    println!(
        "Downloading Java from Mojang ({} files)...",
        downloads.len()
    );
    download(&downloads, fetch)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for path in &executables {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
                .map_err(|e| format!("{}: {e}", path.display()))?;
        }
        for (path, target) in &links {
            let _ = std::fs::remove_file(path);
            std::fs::create_dir_all(path.parent().unwrap_or(&home))
                .and_then(|()| std::os::unix::fs::symlink(target, path))
                .map_err(|e| format!("{}: {e}", path.display()))?;
        }
    }
    #[cfg(not(unix))]
    let _ = (executables, links);
    Ok(())
}

/// Downloads the files not already there and whole, [`JOBS`] at a time; stops at the first failure.
fn download(items: &[Item], fetch: Fetch) -> Result<(), String> {
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..JOBS.min(items.len()))
            .map(|_| {
                scope.spawn(|| -> Result<(), String> {
                    while let Some(item) = items.get(next.fetch_add(1, Ordering::Relaxed)) {
                        if let Err(e) = download_one(item, fetch) {
                            next.store(items.len(), Ordering::Relaxed);
                            return Err(e);
                        }
                    }
                    Ok(())
                })
            })
            .collect();
        workers.into_iter().try_for_each(|worker| {
            worker
                .join()
                .unwrap_or_else(|p| std::panic::resume_unwind(p))
        })
    })
}

fn download_one(item: &Item, fetch: Fetch) -> Result<(), String> {
    let matches = |data: &[u8]| {
        Sha1::digest(data)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
            == item.sha1
    };
    if std::fs::read(&item.path).is_ok_and(|data| matches(&data)) {
        return Ok(());
    }
    let cap = item.size.unwrap_or(UNLISTED_CAP);
    let mut tries = 0;
    let body = loop {
        tries += 1;
        match fetch(&item.url, cap) {
            Ok(body) if matches(&body) => break body,
            Ok(_) if tries == 3 => {
                return Err(format!(
                    "{} is not the file Mojang lists (SHA-1 differs)",
                    item.url
                ));
            }
            Err(e) if tries == 3 => return Err(e),
            _ => std::thread::sleep(Duration::from_secs(tries)),
        }
    };
    let error = |e: std::io::Error| format!("{}: {e}", item.path.display());
    if let Some(parent) = item.path.parent() {
        std::fs::create_dir_all(parent).map_err(error)?;
    }
    // Written whole: a partial file never takes the name.
    let mut partial = item.path.clone().into_os_string();
    partial.push(format!(".partial-{}", std::process::id()));
    std::fs::write(&partial, body).map_err(error)?;
    std::fs::rename(&partial, &item.path).map_err(error)
}

/// Whether a library's rules let `os` use it: the last rule that matches decides.
fn allowed(library: &Value, os: &str) -> bool {
    let Some(rules) = library["rules"].as_array() else {
        return true;
    };
    rules
        .iter()
        .rfind(|rule| rule["os"]["name"].as_str().is_none_or(|name| name == os))
        .is_some_and(|rule| rule["action"] == "allow")
}

/// A path from a downloaded list, refused if it could leave its folder.
fn relative(path: &str) -> Result<PathBuf, String> {
    let safe = !path.contains('\\')
        && Path::new(path)
            .components()
            .all(|c| matches!(c, Component::Normal(_)));
    safe.then(|| PathBuf::from(path))
        .ok_or_else(|| format!("unsafe path {path:?} in Mojang's list"))
}

/// Whether a link at `link` (relative to the runtime's folder) pointing at `target` stays in it.
fn link_stays_inside(link: &Path, target: &str) -> bool {
    let mut depth = link.components().count().saturating_sub(1);
    Path::new(target).components().all(|c| match c {
        Component::Normal(_) => {
            depth += 1;
            true
        }
        Component::CurDir => true,
        Component::ParentDir if depth > 0 => {
            depth -= 1;
            true
        }
        _ => false,
    })
}

fn read_json(path: &Path) -> Result<Value, String> {
    let text = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_slice(&text).map_err(|e| format!("{}: {e}", path.display()))
}

fn text(value: &Value, key: &str) -> Result<String, String> {
    value[key]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("no {key} in {value}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::HashMap;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "horizon-server-prepare-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn nothing_is_accepted_for_the_owner() {
        let dir = scratch("eula");
        assert!(accept_eula(&dir, false).unwrap_err().contains("--eula"));
        assert!(!eula::agreed(&dir.join("eula.txt")).unwrap_or(false));
        accept_eula(&dir, true).unwrap();
        // Once in eula.txt, it is not asked again.
        accept_eula(&dir, false).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_folder_the_server_can_start_on_is_not_prepared_again() {
        let out = scratch("usable");
        for name in [
            "facts.json",
            "block-tags.json",
            "registries.json",
            "commands.json",
            "assets/minecraft/font/default.json",
            "assets/minecraft/textures/a.png",
        ] {
            let path = out.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "{}").unwrap();
        }
        std::fs::write(out.join("horizon-resources.json"), "{}").unwrap();

        let client_only = "the title panorama missing: horizon-prepare panorama\n\
                           the sounds missing: horizon-prepare sounds\n";
        assert!(usable(&out, false, client_only));
        assert!(usable(&out, true, ""));
        // A failed check that names no gap, or an outdated folder.
        assert!(!usable(&out, false, ""));
        let outdated =
            "made by output version 1, this preparer makes 2: horizon-prepare --prepare\n";
        assert!(!usable(&out, false, &format!("{client_only}{outdated}")));
        // `--check` passes without reading the derived files.
        std::fs::remove_file(out.join("registries.json")).unwrap();
        assert!(!usable(&out, true, ""));
        std::fs::remove_dir_all(out).unwrap();
    }

    #[test]
    fn game_files_are_never_prepared_into_the_downloads() {
        let dir = scratch("apart");
        let cache = dir.join(".horizon/mojang");
        assert!(keep_apart(&cache, &cache).is_err());
        assert!(keep_apart(&cache, &cache.join("prepared")).is_err());
        assert!(keep_apart(&cache, &dir.join("resources/../.horizon/mojang/x")).is_err());
        keep_apart(&cache, &dir.join("resources")).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn downloads_what_the_pinned_version_file_lists_and_refuses_anything_else() {
        let hash = |data: &str| {
            Sha1::digest(data.as_bytes())
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        };
        let listed =
            |url: &str, data: &str| json!({ "url": url, "sha1": hash(data), "size": data.len() });
        let index = json!({ "objects": {
            "minecraft/textures/a.png": { "hash": hash("texture"), "size": 7 },
            "minecraft/sounds/a.ogg": { "hash": hash("sound"), "size": 5 },
        }})
        .to_string();
        let library = |name: &str, os: &str| {
            let mut entry = json!({ "downloads": { "artifact": listed("lib", "library") } });
            entry["downloads"]["artifact"]["path"] = name.into();
            entry["rules"] = json!([{ "action": "allow", "os": { "name": os } }]);
            entry
        };
        let manifest = |library_path: &str| {
            let mut asset_index = listed("index", &index);
            asset_index["id"] = "30".into();
            json!({
                "downloads": { "client": listed("client", "client"), "server": listed("server", "server") },
                "libraries": [library(library_path, "linux"), library("mac.jar", "osx")],
                "assetIndex": asset_index,
            })
            .to_string()
        };
        let run = |name: &str, manifest: String, server: &str| {
            let cache = scratch(name);
            let pins = Pins {
                version: "1.0".into(),
                manifest_sha1: hash(&manifest),
            };
            let texture = hash("texture");
            let files = HashMap::from([
                (
                    format!("{VERSION_FILES}/{}/1.0.json", pins.manifest_sha1),
                    manifest,
                ),
                ("client".into(), "client".into()),
                ("server".into(), server.to_owned()),
                ("lib".into(), "library".into()),
                ("index".into(), index.clone()),
                (
                    format!("{OBJECTS}/{}/{texture}", &texture[..2]),
                    "texture".into(),
                ),
            ]);
            let done = download_game(&pins, &cache, "linux", &|url, _| {
                files
                    .get(url)
                    .map(|body| body.clone().into_bytes())
                    .ok_or_else(|| format!("unexpected download {url}"))
            });
            (cache, done)
        };

        let (cache, done) = run("good", manifest("org/a.jar"), "server");
        done.unwrap();
        let read = |path: &str| std::fs::read_to_string(cache.join(path)).ok();
        assert_eq!(read("versions/1.0/1.0.jar").as_deref(), Some("client"));
        assert_eq!(read("server.jar").as_deref(), Some("server"));
        assert_eq!(read("libraries/org/a.jar").as_deref(), Some("library"));
        assert_eq!(read("libraries/mac.jar"), None);
        std::fs::remove_dir_all(cache).unwrap();

        let (cache, done) = run("tampered", manifest("org/a.jar"), "tampered");
        assert!(done.unwrap_err().contains("SHA-1 differs"));
        assert!(!cache.join("server.jar").exists());
        std::fs::remove_dir_all(cache).unwrap();

        let (cache, done) = run("unsafe", manifest("../../escape.jar"), "server");
        assert!(done.unwrap_err().contains("unsafe path"));
        std::fs::remove_dir_all(cache).unwrap();
    }

    #[test]
    fn starting_leaves_game_files_from_elsewhere_alone() {
        let ours = Path::new("server/resources");
        assert!(!owners_own(None, ours));
        assert!(!owners_own(Some(ours), ours));
        assert!(owners_own(Some(Path::new("release/.local/26.4.1")), ours));
    }

    #[test]
    fn a_runtime_link_cannot_leave_the_runtime() {
        assert!(link_stays_inside(
            Path::new("legal/a/LICENSE"),
            "../b/LICENSE"
        ));
        assert!(!link_stays_inside(Path::new("legal/LICENSE"), "../../x"));
        assert!(!link_stays_inside(Path::new("a"), "/etc/passwd"));
    }
}
