//! The mod kit in the APK, which native mods are compiled against on the phone: the game as
//! libraries (`sdk`, as tools/prebuilt_game.py makes it) and what Rust's compiler needs there
//! (`tools`). The launcher takes it as a developer's own prebuilt game, for a version folder that
//! stands for the game in the APK.
use horizon_launcher::backend;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, BufReader, Read, Seek};
use std::num::NonZeroUsize;
use std::os::unix::fs::symlink;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const APK: &str = "HORIZON_ANDROID_APK";
/// The game's commit and the archive, in the APK. The archive is stored there as it is.
const REVISION: &str = "assets/mod-kit.txt";
const ARCHIVE: &str = "assets/mod-kit.tar.xz";
/// `xz -9`'s dictionary.
const DICTIONARY: usize = 64 << 20;

/// Turns `native-build` into the same command with the kit: unpacked once for each game, named in
/// the environment, and with the APK's game as the version to build from. This program is then
/// started again with that. Returns at once for any other command.
pub fn native_build() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().collect();
    let has = |name: &str| args.iter().any(|arg| arg == name);
    if !has("native-build") || has("--version") {
        return Ok(());
    }
    let path = std::env::var_os(APK).ok_or("The app didn't name its APK.")?;
    let file = fs::File::open(&path).map_err(|e| e.to_string())?;
    let mut apk = zip::ZipArchive::new(BufReader::new(file)).map_err(|e| e.to_string())?;
    let revision = match apk.by_name(REVISION) {
        Ok(entry) => io::read_to_string(entry).map_err(|e| e.to_string())?,
        Err(_) => return Err("This version of the app can't build native mods.".into()),
    };
    let revision = revision.trim();
    let kits = backend::data_dir().join("mod-kit");
    let kit = kits.join(revision);
    if !kit.is_dir() {
        eprintln!("Unpacking the mod kit");
        // Another game's kit is no use to this one, and they are large.
        let _ = fs::remove_dir_all(&kits);
        let partial = kits.join("partial");
        fs::create_dir_all(&partial).map_err(|e| e.to_string())?;
        archive(&path, &mut apk)
            .and_then(|archive| unpack(archive, &partial))
            .map_err(|e| format!("Could not unpack the mod kit: {e}"))?;
        fs::rename(&partial, &kit).map_err(|e| e.to_string())?;
    }
    let version = stand_in(revision, &kit.join("source.tar"))?;
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    Err(Command::new(program)
        .args(&args[1..])
        .args(["--version", &version])
        .env("HORIZON_LAUNCHER_DEVELOPER_SDK", kit.join("sdk"))
        .env("HORIZON_ANDROID_BUILD_TOOLS", kit.join("tools"))
        .exec()
        .to_string())
}

/// The archive in the APK, read from its place there: the decoder wants a reader of its own.
fn archive(
    path: &OsStr,
    apk: &mut zip::ZipArchive<BufReader<fs::File>>,
) -> io::Result<io::Take<BufReader<fs::File>>> {
    let entry = apk.by_name(ARCHIVE)?;
    if entry.compression() != zip::CompressionMethod::Stored {
        return Err(io::Error::other("it is compressed twice"));
    }
    let start = entry
        .data_start()
        .ok_or_else(|| io::Error::other("it has no place"))?;
    let mut file = fs::File::open(path)?;
    file.seek(io::SeekFrom::Start(start))?;
    Ok(BufReader::new(file).take(entry.size()))
}

fn unpack(archive: impl io::Read + 'static, into: &Path) -> io::Result<()> {
    let decoder = xz4rust::XzDecoder::in_heap_with_alloc_dict_size(1 << 20, DICTIONARY);
    let buffer = NonZeroUsize::new(1 << 16).expect("not zero");
    let tar = xz4rust::XzReader::new_with_buffer_size_and_decoder(archive, buffer, decoder);
    tar::Archive::new(tar).unpack(into)
}

/// The version folder of the APK's game. The game itself is not in it: only builds made from it
/// are started from their folder.
fn stand_in(revision: &str, source: &Path) -> Result<String, String> {
    let tag = format!("developer-{revision}");
    let dir: PathBuf = backend::version_dir(&tag);
    if !dir.join(".installed").is_file() {
        let write = |name: &str, text: String| {
            fs::write(dir.join(name), text).map_err(|e| format!("{}: {e}", dir.display()))
        };
        // What a stopped attempt left.
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        write("developer.json", format!("{{\"revision\":\"{revision}\"}}"))?;
        write("horizon-client", String::new())?;
        // Setup prepared Minecraft for the game in the APK, in the app's own folder.
        let home = std::env::var_os("HOME").ok_or("HOME is not set.")?;
        let resources = backend::resources(&tag);
        fs::create_dir_all(resources.parent().expect("a folder in the version's"))
            .and_then(|()| symlink(Path::new(&home).join("resources"), &resources))
            .and_then(|()| symlink(source, dir.join("developer-source.tar")))
            .map_err(|e| format!("{}: {e}", resources.display()))?;
        write(".installed", String::new())?;
    }
    Ok(tag)
}
