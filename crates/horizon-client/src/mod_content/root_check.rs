//! A content root counts as built only once everything in it reached the disk (#27703).
//!
//! The build syncs each file it wrote and only then publishes the stamp, by rename, with those
//! files and their lengths. A crash or a power cut can otherwise leave a finished-looking root
//! holding a file cut short or full of zeros, which every later start would reuse. A start checks
//! the list by size and by the ends of each file: nothing is read whole or hashed.
use super::*;
use std::io::{Read, Seek, SeekFrom, Write};

/// Marks `root`, just built for `stamp`, as finished.
pub(super) fn publish(root: &Path, stamp: &str) -> Result<()> {
    let mut names: BTreeSet<String> =
        serde_json::from_slice(&fs::read(root.join(GENERATED_FILES))?)?;
    names.insert(GENERATED_FILES.into());
    names.insert(horizon_mod_package::enabled::MARKER.into());
    let mut text = format!("{stamp}\n");
    for name in &names {
        // Windows flushes only through a handle that may write.
        let file = fs::OpenOptions::new().write(true).open(root.join(name))?;
        file.sync_all()?;
        text.push_str(&format!("{} {name}\n", file.metadata()?.len()));
    }
    let temporary = root.join(format!("{STAMP}.tmp"));
    let mut file = fs::File::create(&temporary)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temporary, root.join(STAMP))?;
    Ok(())
}

/// Whether `root` is finished for `stamp`: `Ok(false)` when it was never finished, `Err` with
/// what is wrong when it was and is damaged now.
pub(super) fn check(root: &Path, stamp: &str) -> std::result::Result<bool, String> {
    let text = match fs::read(root.join(STAMP)) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(format!("{STAMP}: {e}")),
    };
    let mut lines = text.lines();
    if lines.next() != Some(stamp) {
        return Err(format!("{STAMP} does not match"));
    }
    for line in lines {
        let Some((len, name)) = line
            .split_once(' ')
            .and_then(|(len, name)| Some((len.parse::<u64>().ok()?, name)))
        else {
            return Err(format!("{STAMP} is not a file list"));
        };
        check_file(&root.join(name), len).map_err(|why| format!("{name}: {why}"))?;
    }
    Ok(true)
}

fn check_file(path: &Path, len: u64) -> std::result::Result<(), String> {
    let text = |e: std::io::Error| e.to_string();
    let mut file = fs::File::open(path).map_err(text)?;
    let found = file.metadata().map_err(text)?.len();
    if found != len {
        return Err(format!("{found} bytes, not {len}"));
    }
    if len == 0 {
        return Ok(());
    }
    // No table starts with a zero byte, and no JSON ends with one: what a file the disk
    // only got part of reads as.
    let mut byte = [0];
    file.read_exact(&mut byte).map_err(text)?;
    if byte != [0] && path.extension().is_some_and(|e| e == "json") {
        file.seek(SeekFrom::End(-1)).map_err(text)?;
        file.read_exact(&mut byte).map_err(text)?;
    }
    if byte == [0] {
        return Err("holds zeros".into());
    }
    Ok(())
}

/// Held while one game builds under `cache`: another started at the same time waits, then
/// reuses the root. `None` (a filesystem without locks) builds unguarded.
pub(super) fn build_lock(cache: &Path) -> Option<fs::File> {
    let lock = || -> std::io::Result<fs::File> {
        let file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(cache.join("mod-content.lock"))?;
        file.lock()?;
        Ok(file)
    };
    lock()
        .inspect_err(|e| log::warn!("Horizon: mod content is built unlocked: {e}"))
        .ok()
}

/// For damage only a parser sees, which the start's check lets through: when a load of the
/// content root `root` failed with an `error` naming one of its files, the root's stamp is
/// removed, so the next start builds it again. Returns the message to end with.
pub fn discard_if_named(root: &Path, error: &str) -> Option<String> {
    let built = root
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|name| name == "mod-content");
    if !built || !error.contains(&*root.to_string_lossy()) {
        return None;
    }
    if let Err(e) = fs::remove_file(root.join(STAMP))
        && e.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("Horizon: the mod content cache stays: {e}");
        return None;
    }
    log::warn!(
        "Horizon: threw the mod content cache {} away: {error}",
        root.display()
    );
    let english = crate::lang::Language::load(&[], crate::lang::DEFAULT);
    let advice = english.get("horizon.mods.cache_discarded").unwrap();
    Some(format!("{advice}\n{error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &str = "gameplay-facts.json";

    /// A root holding one table, published for the stamp `s`.
    fn published(dir: &Path) -> PathBuf {
        let root = dir.join("mod-content").join("0123456789abcdef");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join(TABLE), br#"{"states":[1,2,3]}"#).unwrap();
        fs::write(root.join(GENERATED_FILES), format!(r#"["{TABLE}"]"#)).unwrap();
        fs::write(root.join(horizon_mod_package::enabled::MARKER), b"{}").unwrap();
        publish(&root, "s").unwrap();
        root
    }

    #[test]
    fn a_damaged_table_leaves_the_root_unfinished() {
        let scratch = tempfile::tempdir().unwrap();
        let root = published(scratch.path());
        assert_eq!(check(&root, "s"), Ok(true));
        let table = root.join(TABLE);
        for damaged in [
            &br#"{"states":[1,"#[..],
            // The length on disk, the data not.
            &[0; 18],
            b"{\"states\":\0\0\0\0\0\0\0\0",
        ] {
            fs::write(&table, damaged).unwrap();
            let why = check(&root, "s").unwrap_err();
            assert!(why.starts_with(TABLE), "{why}");
        }
        fs::remove_file(&table).unwrap();
        assert!(check(&root, "s").unwrap_err().starts_with(TABLE));
    }

    #[test]
    fn a_load_error_naming_a_cached_table_throws_the_cache_away() {
        let scratch = tempfile::tempdir().unwrap();
        let root = published(scratch.path());
        assert_eq!(discard_if_named(&root, "no registries"), None);
        assert_eq!(check(&root, "s"), Ok(true));
        let error = format!("{}: key must be a string", root.join(TABLE).display());
        let message = discard_if_named(&root, &error).unwrap();
        assert!(message.ends_with(&error), "{message}");
        assert_eq!(check(&root, "s"), Ok(false));
    }

    /// Code-only content: a root needs no prepared game data.
    fn code_only_root(base: &Path, cache: &Path) -> PathBuf {
        let inventory = horizon_mod_package::enabled::EnabledMods::new([(
            "code_only".into(),
            mod_api::Side::Both,
        )]);
        resource_root(base, Path::new(""), &[], cache, &inventory).unwrap()
    }

    fn base_and_cache(dir: &Path) -> (PathBuf, PathBuf) {
        let base = dir.join("base");
        fs::create_dir_all(&base).unwrap();
        fs::write(base.join("horizon-resources.json"), "{}").unwrap();
        (base, dir.join("cache"))
    }

    #[test]
    fn a_start_rebuilds_a_damaged_root() {
        let scratch = tempfile::tempdir().unwrap();
        let (base, cache) = base_and_cache(scratch.path());
        let root = code_only_root(&base, &cache);
        fs::write(root.join(GENERATED_FILES), b"[").unwrap();
        assert_eq!(code_only_root(&base, &cache), root);
        assert_eq!(fs::read(root.join(GENERATED_FILES)).unwrap(), b"[]");
    }

    #[test]
    fn two_games_starting_at_once_both_get_a_finished_root() {
        let scratch = tempfile::tempdir().unwrap();
        let (base, cache) = base_and_cache(scratch.path());
        for _ in 0..20 {
            let _ = fs::remove_dir_all(&cache);
            let start = std::sync::Barrier::new(2);
            let game = || {
                start.wait();
                code_only_root(&base, &cache)
            };
            let (first, second) = std::thread::scope(|scope| {
                let other = scope.spawn(game);
                (game(), other.join().unwrap())
            });
            assert_eq!(first, second);
            assert_eq!(fs::read(first.join(GENERATED_FILES)).unwrap(), b"[]");
        }
    }
}
