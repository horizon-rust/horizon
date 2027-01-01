//! DedicatedPlayerList's startup order and error handling.
use super::{BanList, Entry, IpBanList, LoadError, OpList, UserList, WhiteList};

/// Load the dedicated server's lists before making them available to logins.
/// A ban list that fails to parse aborts startup before its matching save.
/// The operator and whitelist loaders catch parse errors and keep what was loaded.
pub fn load_dedicated_lists(
    bans: &mut BanList,
    ip_bans: &mut IpBanList,
    ops: &mut OpList,
    white: &mut WhiteList,
    warn: impl Fn(&str),
) -> Result<(), String> {
    let bans_text = load(bans, "user banlist", &warn)?;
    let bans_json = pending_save(bans, bans_text.as_deref());
    let ip_bans_text = load(ip_bans, "ip banlist", &warn)?;
    let ip_bans_json = pending_save(ip_bans, ip_bans_text.as_deref());
    let operators = load(ops, "operators list", &warn);
    let ops_json = match &operators {
        Ok(text) => pending_save(ops, text.as_deref()),
        Err(e) => {
            // Keep the original file for repair instead of overwriting it with an empty or partial list.
            warn(&format!("{e}. Leaving the operators file unchanged."));
            None
        }
    };
    if let Err(e) = white.load() {
        warn(&format!("Failed to load white-list: {e}"));
    }
    let white_json = (!white.file.exists()).then(|| white.to_json());
    // Save any missing or reformatted list files in parallel so each durable
    // flush doesn't serialize behind the previous one on startup.
    let mut warnings: [Option<String>; 4] = [None, None, None, None];
    std::thread::scope(|scope| {
        let h_bans = bans_json.as_deref().map(|json| {
            let file = bans.file.as_path();
            scope.spawn(move || {
                BanList::write_file(file, json)
                    .err()
                    .map(|e| format!("Failed to save user banlist: {e}"))
            })
        });
        let h_ip = ip_bans_json.as_deref().map(|json| {
            let file = ip_bans.file.as_path();
            scope.spawn(move || {
                IpBanList::write_file(file, json)
                    .err()
                    .map(|e| format!("Failed to save ip banlist: {e}"))
            })
        });
        let h_ops = ops_json.as_deref().map(|json| {
            let file = ops.file.as_path();
            scope.spawn(move || {
                OpList::write_file(file, json)
                    .err()
                    .map(|e| format!("Failed to save operators list: {e}"))
            })
        });
        let h_white = white_json.as_deref().map(|json| {
            let file = white.file.as_path();
            scope.spawn(move || {
                WhiteList::write_file(file, json)
                    .err()
                    .map(|e| format!("Failed to save white-list: {e}"))
            })
        });
        warnings[0] = h_bans.and_then(|h| h.join().unwrap());
        warnings[1] = h_ip.and_then(|h| h.join().unwrap());
        warnings[2] = h_ops.and_then(|h| h.join().unwrap());
        warnings[3] = h_white.and_then(|h| h.join().unwrap());
    });
    for message in warnings.into_iter().flatten() {
        warn(&message);
    }
    Ok(())
}

fn pending_save<E: Entry>(list: &UserList<E>, loaded_text: Option<&str>) -> Option<String> {
    let json = list.to_json();
    (loaded_text != Some(json.as_str())).then_some(json)
}

fn load<E: Entry>(
    list: &mut UserList<E>,
    what: &str,
    warn: &impl Fn(&str),
) -> Result<Option<String>, String> {
    match list.load_detailed_with_text() {
        Ok(text) => Ok(text),
        Err(LoadError::Read(e)) => {
            warn(&format!(
                "Failed to load {what}: {}: {e}",
                list.file.display()
            ));
            Ok(None)
        }
        Err(LoadError::Parse(e)) => Err(format!(
            "Failed to load {what}: {}: {e}",
            list.file.display()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, fs, path::Path};

    fn start(dir: &Path) -> Result<(OpList, Vec<String>), String> {
        let warnings = RefCell::new(Vec::new());
        let mut ops = OpList::new(dir.join("ops.json"));
        load_dedicated_lists(
            &mut BanList::new(dir.join("banned-players.json")),
            &mut IpBanList::new(dir.join("banned-ips.json")),
            &mut ops,
            &mut WhiteList::new(dir.join("whitelist.json")),
            |line| warnings.borrow_mut().push(line.to_owned()),
        )?;
        Ok((ops, warnings.into_inner()))
    }

    #[test]
    fn a_malformed_ban_list_stops_startup_before_its_save() {
        for (file, entry) in [
            (
                "banned-players.json",
                r#"{"uuid":"069a79f4-44e9-4726-a5be-fca90e38aaf5","name":"Alex"}"#,
            ),
            ("banned-ips.json", r#"{"ip":"192.0.2.9"}"#),
        ] {
            let dir = crate::durable::scratch_dir("bad-ban-list");
            for rejected in [format!("[{entry}] []"), format!("[{entry},1]")] {
                fs::write(dir.join(file), &rejected).unwrap();
                let error = start(&dir).err().expect("malformed ban list admitted");
                assert!(error.contains(file), "{error}");
                assert_eq!(fs::read_to_string(dir.join(file)).unwrap(), rejected);
                assert!(!dir.join("ops.json").exists());
            }
            fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn malformed_ops_keep_the_entries_read_so_far_and_the_original_file() {
        let dir = crate::durable::scratch_dir("bad-ops");
        let entry = r#"{"uuid":"069a79f4-44e9-4726-a5be-fca90e38aaf5","name":"Alex","level":4}"#;
        for (rejected, loaded) in [
            (format!("[{entry}] []"), false),
            (format!("[{entry},1]"), true),
        ] {
            fs::write(dir.join("ops.json"), &rejected).unwrap();
            let (ops, warnings) = start(&dir).unwrap();
            assert!(
                warnings.iter().any(|w| w.contains("ops.json")),
                "{warnings:?}"
            );
            assert_eq!(
                ops.entries().first().map(|op| op.user.name.as_str()),
                loaded.then_some("Alex")
            );
            assert_eq!(fs::read_to_string(dir.join("ops.json")).unwrap(), rejected);
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_ban_list_read_error_warns_and_missing_lists_are_created() {
        let dir = crate::durable::scratch_dir("unreadable-bans");
        fs::create_dir(dir.join("banned-players.json")).unwrap();
        let (_, warnings) = start(&dir).unwrap();
        assert!(
            warnings.iter().any(|w| w.contains("banned-players.json")),
            "{warnings:?}"
        );
        for file in ["banned-ips.json", "ops.json", "whitelist.json"] {
            assert_eq!(fs::read_to_string(dir.join(file)).unwrap(), "[]");
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unchanged_lists_are_not_rewritten_on_reopen() {
        let dir = crate::durable::scratch_dir("unchanged-lists");
        start(&dir).unwrap();
        let before: Vec<_> = [
            "banned-players.json",
            "banned-ips.json",
            "ops.json",
            "whitelist.json",
        ]
        .into_iter()
        .map(|file| {
            let path = dir.join(file);
            (file, fs::metadata(&path).unwrap().modified().unwrap())
        })
        .collect();
        // Second startup should leave already-canonical list files untouched.
        start(&dir).unwrap();
        for (file, modified) in before {
            assert_eq!(
                fs::metadata(dir.join(file)).unwrap().modified().unwrap(),
                modified,
                "{file} should not be rewritten when unchanged"
            );
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
