use super::*;
use crate::test_lock::poison_lock;

/// Try again asks the network even right after a failure, automatic checks still wait, and
/// presses while a request runs share its answer.
#[test]
fn try_again_asks_for_the_lists_at_once_and_never_twice_at_a_time() {
    use std::time::{Duration, Instant};
    let asks = ListAsks::new();
    let failed = || Err::<(), _>("No connection");
    assert!(asks.ask(None, failed).is_some());
    assert!(asks.ask(None, failed).is_none());
    assert!(asks.ask(Some(Instant::now()), failed).is_some());
    assert!(asks.ask(None, failed).is_none());

    let (sent, second) = std::sync::mpsc::channel();
    std::thread::scope(|threads| {
        let asked = asks.ask(Some(Instant::now()), || {
            let pressed = Some(Instant::now());
            for _ in 0..3 {
                let (asks, sent) = (&asks, sent.clone());
                threads.spawn(move || asks.ask(pressed, || sent.send(())));
            }
            second.recv_timeout(Duration::from_millis(100)).is_err()
        });
        assert_eq!(asked, Some(true), "a second request ran beside the first");
    });
    assert!(second.try_recv().is_err(), "a press asked once more");
}

#[test]
fn only_a_reused_mojang_manifest_is_passed_to_both_older_commands() {
    let scratch = tempfile::tempdir().unwrap();
    let dir = scratch.path();
    let source = dir.join(PREPARER_CRATE).join("src/main.rs");
    let manifest = dir.join(".local/minecraft/9.9/manifest.json");
    fs::create_dir_all(source.parent().unwrap()).unwrap();
    fs::create_dir_all(manifest.parent().unwrap()).unwrap();
    let mojang = br#"{"id":"9.9"}"#;
    let prism = br#"{"id":"9.9","mainJar":{}}"#;
    let mut pins = sources::Pins::for_version("9.9", "original");
    pins.manifests.push(sources::sha1_hex(mojang));
    for (bytes, import, supports, expected) in [
        (mojang.as_slice(), false, true, true),
        (prism.as_slice(), false, true, false),
        (mojang.as_slice(), true, true, false),
        (mojang.as_slice(), false, false, false),
    ] {
        fs::write(&source, if supports { "--version-json" } else { "" }).unwrap();
        fs::write(&manifest, bytes).unwrap();
        let jar = import.then_some(Path::new("server.jar"));
        let (prepare, sounds) =
            external_prepare_commands(Path::new("preparer"), dir, dir, &pins, jar);
        for command in [prepare, sounds] {
            let mut args = command.get_args();
            assert_eq!(
                args.any(|arg| arg == "--version-json"),
                expected,
                "{command:?}"
            );
            if expected {
                assert_eq!(args.next().map(Path::new), Some(manifest.as_path()));
            }
        }
    }
}

#[test]
fn disk_use_does_not_recurse_through_links() {
    let dir = std::env::temp_dir().join(format!("horizon-disk-use-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("sub")).unwrap();
    const SIZE: u64 = 1 << 20;
    fs::write(dir.join("sub/a.txt"), vec![1u8; SIZE as usize]).unwrap();
    #[cfg(windows)]
    let (dir_link, file_link) = (
        std::os::windows::fs::symlink_dir,
        std::os::windows::fs::symlink_file,
    );
    #[cfg(unix)]
    let (dir_link, file_link) = (std::os::unix::fs::symlink, std::os::unix::fs::symlink);
    // Windows refuses links without Developer Mode or admin rights.
    for made in [
        dir_link(dir.join("sub"), dir.join("dirlink")),
        file_link(dir.join("sub/a.txt"), dir.join("filelink")),
        file_link(dir.join("missing-target"), dir.join("brokenlink")),
        dir_link(dir.clone(), dir.join("cycle")),
    ] {
        assert!(cfg!(windows) || made.is_ok(), "{made:?}");
    }
    let name = dir.file_name().unwrap().to_str().unwrap().to_string();
    let (each, total) = disk_use_of(dir.parent().unwrap(), &[name]);
    assert!((SIZE..2 * SIZE).contains(&total), "{total}");
    assert_eq!(each[0].1, total);
    fs::remove_dir_all(&dir).unwrap();
}

/// A releases list as a test writes it, in the shape GitHub's release JSON had: a tag per
/// `tag_name`, its `name` as the title and each asset's name and size. Drafts were never public.
pub(crate) fn listed(json: &serde_json::Value) -> horizon_release_sign::dist::Releases {
    let zero = "0".repeat(64);
    let tags = json
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| !r["draft"].as_bool().unwrap_or(false))
        .map(|r| horizon_release_sign::dist::Tag {
            tag: r["tag_name"].as_str().unwrap_or_default().to_owned(),
            title: r["name"].as_str().unwrap_or_default().to_owned(),
            sums: zero.clone(),
            files: r["assets"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|a| horizon_release_sign::dist::File {
                    name: a["name"].as_str().unwrap_or_default().to_owned(),
                    sha256: zero.clone(),
                    size: a["size"].as_u64().unwrap_or(0),
                })
                .collect(),
            minecraft: r["minecraft"]
                .as_str()
                .or_else(|| r["minecraft_version"].as_str())
                .map(str::to_owned),
        })
        .collect();
    horizon_release_sign::dist::Releases {
        tags,
        objects: Default::default(),
        links: serde_json::Value::Null,
        bases: vec!["https://dl.example/{tag}/{file}".to_owned()],
    }
}

/// A plain-http address off the loopback is refused before any request: a loader profile
/// naming such a repository (for its jars and their `.sha1` files) gets no download.
#[test]
fn a_plain_http_fetch_off_the_loopback_is_refused() {
    for url in [
        "http://maven.fabricmc.net/org/ow2/asm/asm/9.7/asm-9.7.jar",
        "http://maven.fabricmc.net/org/ow2/asm/asm/9.7/asm-9.7.jar.sha1",
        "ftp://maven.example/x.jar",
    ] {
        let error = get_bytes(url).unwrap_err();
        assert!(error.contains("HTTPS"), "{url}: {error}");
    }
}

/// A loopback http address may redirect only to a secure address: a `302` on to a
/// plain-http remote host is refused before it is asked for, while a redirect staying
/// on the loopback is followed.
#[test]
fn a_loopback_redirect_is_judged_hop_by_hop() {
    fn serving(answers: &'static [&'static str]) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/start", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for (n, stream) in listener.incoming().enumerate() {
                let Ok(mut stream) = stream else { return };
                let _ = stream.read(&mut [0; 4096]);
                let answer = answers.get(n).copied().unwrap_or(
                    "HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nbody",
                );
                let _ = stream.write_all(answer.as_bytes());
            }
        });
        url
    }

    let remote = serving(&[
        "HTTP/1.1 302 Found\r\nLocation: http://evil.example/x.jar\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    ]);
    let error = get_bytes(&remote).unwrap_err();
    assert!(error.contains("HTTPS"), "{error}");

    let local = serving(&[
        "HTTP/1.1 302 Found\r\nLocation: /final\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    ]);
    assert_eq!(get_bytes(&local).unwrap(), b"body");
}

#[test]
fn refresh_returns_the_minimum_and_links_from_the_verified_list() {
    let keys = crate::dist::tests::Keys::new();
    let snapshot = keys.snapshot_of(serde_json::json!({
        "tags": [], "bases": ["https://dl.example/{tag}/{file}"],
        "links": {"website": "https://example.org", "min_launcher": "0.3.0"}
    }));
    let mut shown = None;
    releases_and_updates_with(
        || Ok(snapshot),
        Vec::new,
        launcher_releases_in,
        |catalog| shown = Some(catalog.unwrap().1),
    )
    .unwrap();
    let links = shown.unwrap();
    assert_eq!(links.website, "https://example.org");
    assert_eq!(links.min_launcher.as_deref(), Some("0.3.0"));
}

#[test]
fn offline_releases_stay_visible_after_an_online_refresh() {
    use horizon_release_sign::dist_store::{refresh, Anchor};
    let keys = crate::dist::tests::Keys::new();
    let roles = keys.roles(1);
    let anchor = Anchor {
        root: keys.root(),
        chain: &[&roles],
    };
    let dir = tempfile::tempdir().unwrap();
    let bases = ["https://dl.example/{tag}/{file}".to_owned()];
    let bytes = keys.releases_at(
        1,
        1,
        serde_json::json!([{
            "tag": "v0.3.0", "title": "Historical release", "sums": "0".repeat(64), "files": []
        }]),
    );
    let check = |online: bool| {
        let result = refresh(dir.path(), &anchor, &bases, |url, _| {
            if online && url.ends_with("/releases.json") {
                Ok(bytes.clone())
            } else {
                Err("offline".into())
            }
        })
        .unwrap();
        let mut shown = None;
        releases_and_updates_with(
            || Ok(result.snapshot),
            Vec::new,
            launcher_releases_in,
            |catalog| shown = Some(catalog.unwrap()),
        )
        .unwrap();
        let (rows, links) = shown.unwrap();
        assert_eq!(rows[0].tag, "v0.3.0");
        assert_eq!(links, Links::default());
    };
    check(true);
    check(false);
}

/// A launcher installs only when its `SHA256SUMS` is the one the list pins and is signed for
/// its tag by the launcher keys, and only when it is strictly newer.
#[test]
fn a_launcher_whose_signed_sums_and_list_pin_disagree_is_refused() {
    use horizon_release_sign::{sha256_hex, sums_file};
    const TAG: &str = "launcher@0.3.0";
    let keys = crate::dist::tests::Keys::new();
    let asset = "horizon-launcher-linux-x86_64.tar.gz";
    let sums = sums_file(&[(asset.into(), sha256_hex(b"launcher"))]);
    let other = sums_file(&[(asset.into(), sha256_hex(b"other"))]);
    let serve = |sums: &str, signature: String| {
        crate::dist::tests::serve(vec![
            (format!("{TAG}/SHA256SUMS"), sums.as_bytes().to_vec()),
            (format!("{TAG}/SHA256SUMS.sig"), signature.into_bytes()),
        ])
    };
    let snapshot = |pinned: &str, bases: Vec<String>| {
        let tags = serde_json::json!([{
            "tag": TAG, "title": TAG, "sums": sha256_hex(pinned.as_bytes()),
            "files": [{"name": asset, "sha256": sha256_hex(b"launcher"), "size": 8}]
        }]);
        keys.snapshot_at(tags, &bases.iter().collect::<Vec<_>>())
    };
    let pinned = |snapshot: &crate::dist::Snapshot, own: &str, tag: &str| {
        launcher_pinned(snapshot, tag, own, asset)
    };
    let good = serve(&sums, keys.launcher.sign(TAG, sums.as_bytes()));
    let listed = snapshot(&sums, vec![good.clone()]);
    let (ok, proof) = pinned(&listed, "launcher@0.2.0", TAG).unwrap();
    assert_eq!((ok.sha256, ok.size), (sha256_hex(b"launcher"), Some(8)));
    assert_eq!(proof[0], sums.as_bytes());
    // Signed by the launcher key, but not the SHA256SUMS the list pins.
    let unpinned = serve(&other, keys.launcher.sign(TAG, other.as_bytes()));
    let at = |pinned_sums: &str, base: &String| snapshot(pinned_sums, vec![base.clone()]);
    assert!(pinned(&at(&sums, &unpinned), "launcher@0.2.0", TAG).is_err());
    // The pinned, launcher-signed SHA256SUMS names other bytes for the file than the list.
    assert!(pinned(&at(&other, &unpinned), "launcher@0.2.0", TAG).is_err());
    // The pinned SHA256SUMS signed by a key that isn't a launcher key, or for another tag.
    for signature in [
        keys.releases.sign(TAG, sums.as_bytes()),
        keys.launcher.sign("launcher@0.3.1", sums.as_bytes()),
    ] {
        let base = serve(&sums, signature);
        assert!(pinned(&at(&sums, &base), "launcher@0.2.0", TAG).is_err());
    }
    // A base whose pair doesn't verify gives way to the next.
    let both = snapshot(&sums, vec![unpinned, good]);
    assert!(pinned(&both, "launcher@0.2.0", TAG).is_ok());
    // Only a strictly newer launcher, and only one the list offers.
    for own in ["launcher@0.3.0", "launcher@0.4.0"] {
        assert!(pinned(&listed, own, TAG).is_err(), "{own}");
    }
    assert!(pinned(&listed, "launcher@0.2.0", "launcher@0.3.1").is_err());
}

/// A listed build installs only from the `SHA256SUMS` the list pins, at the list's SHA-256
/// and size.
#[test]
fn an_install_takes_only_the_sums_the_list_pins() {
    use horizon_release_sign::sha256_hex;
    let sums = b"pinned sums".to_vec();
    let entry = |digest: String| horizon_release_sign::dist::Tag {
        tag: "nightly-2026-12-06-11cd443".into(),
        title: String::new(),
        sums: digest,
        files: vec![horizon_release_sign::dist::File {
            name: "horizon.zip".into(),
            sha256: "a".repeat(64),
            size: 7,
        }],
        minecraft: None,
    };
    let bases = [crate::dist::tests::serve(vec![(
        "nightly-2026-12-06-11cd443/SHA256SUMS".into(),
        sums.clone(),
    )])];
    let pinned = listed_file(&bases, &entry(sha256_hex(&sums)), "horizon.zip").unwrap();
    assert_eq!(pinned.sha256, "a".repeat(64));
    assert_eq!(pinned.size, Some(7));
    assert!(listed_file(&bases, &entry(sha256_hex(b"other")), "horizon.zip").is_err());
    assert!(listed_file(&bases, &entry(sha256_hex(&sums)), "other.zip").is_err());
}

/// A snapshot named by its tag installs only with `SHA256SUMS` signed for exactly that version
/// by the keys given (the current release keys).
#[test]
fn a_snapshot_by_name_needs_its_own_signature_by_a_current_key() {
    use horizon_release_sign::{sha256_hex, sums_file, SigningKey};
    const SNAPSHOT: &str = "snapshot-2026-11-13-bbbbbbb";
    let (key, other) = (
        SigningKey::generate().unwrap().0,
        SigningKey::generate().unwrap().0,
    );
    let sums = sums_file(&[("horizon.zip".into(), sha256_hex(b"game"))]);
    let served = |signature: String| {
        [crate::dist::tests::serve(vec![
            (format!("{SNAPSHOT}/SHA256SUMS"), sums.clone().into_bytes()),
            (
                format!("{SNAPSHOT}/SHA256SUMS.v2.sig"),
                signature.into_bytes(),
            ),
        ])]
    };
    let by_name = |bases: &[String], key: &SigningKey, names| {
        release_selection::by_name(bases, &[key.public()], SNAPSHOT, names)
    };
    let bases = served(key.sign(SNAPSHOT, sums.as_bytes()));
    let pinned = by_name(&bases, &key, ("horizon.zip", None)).unwrap();
    assert_eq!((pinned.sha256, pinned.size), (sha256_hex(b"game"), None));
    assert!(by_name(&bases, &other, ("horizon.zip", None)).is_err());
    let elsewhere = served(key.sign("snapshot-2026-11-12-aaaaaaa", sums.as_bytes()));
    assert!(by_name(&elsewhere, &key, ("horizon.zip", None)).is_err());
    // A base whose pair doesn't verify gives way to the next.
    let both = [elsewhere[0].clone(), bases[0].clone()];
    assert_eq!(
        by_name(&both, &key, ("horizon.zip", None)).unwrap().sha256,
        sha256_hex(b"game")
    );
    // On Windows ARM64, the x64 build from the same signed sums when there is no ARM64 one.
    let fallback = by_name(&bases, &key, ("horizon-arm64.zip", Some("horizon.zip"))).unwrap();
    assert_eq!(fallback.name, "horizon.zip");
    assert!(by_name(&bases, &key, ("horizon-arm64.zip", None)).is_err());
}

/// The newest Nightly the list offers is the current build; older ones are rollbacks.
#[test]
fn the_newest_listed_nightly_is_the_current_build() {
    let asset = "horizon-linux-x86_64.tar.gz";
    let tag = |tag: &str, title: &str| serde_json::json!({"tag_name": tag, "name": title, "assets": [{"name": asset, "size": 1}]});
    let list = serde_json::json!([
        tag("nightly-2026-12-03-8c40222", "Nightly 2026-12-03 · 8c40222"),
        tag("nightly-2026-12-06-11cd443", "Nightly 2026-12-06 · 11cd443"),
        tag("launcher@0.2.109", "launcher"),
        tag("sdk-11cd443", "sdk"),
    ]);
    let releases = game_releases_with(&listed(&list), Some(asset), None);
    let shown: Vec<_> = releases
        .iter()
        .map(|r| (r.tag.as_str(), r.prerelease, r.nightly.as_deref()))
        .collect();
    assert_eq!(
        shown,
        [
            (
                "nightly-2026-12-06-11cd443",
                false,
                Some("nightly-2026-12-06-11cd443")
            ),
            (
                "nightly-2026-12-03-8c40222",
                true,
                Some("nightly-2026-12-03-8c40222")
            ),
        ]
    );
    assert_eq!(
        releases[0].asset,
        Some((
            "https://dl.example/nightly-2026-12-06-11cd443/horizon-linux-x86_64.tar.gz".into(),
            1
        ))
    );
    assert_eq!(installable_updates(&releases).len(), 1);
}

#[test]
fn the_newest_installable_nightly_is_current_for_each_platform() {
    let newest = "nightly-2026-12-06-11cd443";
    let mac_nightly = "nightly-2026-12-06-f1bb66f";
    let older = "nightly-2026-11-21-0123456";
    let mac_arm = "horizon-macos-arm64.zip";
    let mac_intel = "horizon-macos-x64.zip";
    let windows_x64 = "horizon-windows-x64.zip";
    let windows_arm = "horizon-windows-arm64.zip";
    let tag = |tag: &str, title: &str, assets: &[&str]| {
        serde_json::json!({
            "tag_name": tag,
            "name": title,
            "assets": assets.iter().map(|name| serde_json::json!({
                "name": name, "size": 1,
            })).collect::<Vec<_>>(),
        })
    };
    let list = listed(&serde_json::json!([
        tag(older, "Nightly 2026-11-21 · 0123456", &[mac_arm, mac_intel]),
        tag(newest, "Nightly 2026-12-06 · 11cd443", &[windows_x64]),
        tag(
            mac_nightly,
            "Nightly 2026-12-06 · f1bb66f",
            &[mac_arm, mac_intel]
        ),
    ]));

    for mac_asset in [mac_arm, mac_intel] {
        let releases = game_releases_with(&list, Some(mac_asset), None);
        assert_eq!(releases.len(), 3);
        assert_eq!(releases[0].tag, newest);
        assert!(releases[0].asset.is_none());
        assert!(releases[0].prerelease);
        assert_eq!(releases[2].tag, older);
        assert!(releases[2].prerelease);

        let eligible = installable_updates(&releases);
        assert_eq!(eligible.len(), 1);
        let current = latest(&eligible).unwrap();
        assert_eq!(current.tag, mac_nightly);
        assert_eq!(
            current.asset,
            Some((format!("https://dl.example/{mac_nightly}/{mac_asset}"), 1))
        );
        assert_eq!(horizon_update(&releases, &[]).unwrap().tag, mac_nightly);
        assert!(horizon_update(&releases, &[newest.into()]).is_none());
        assert!(horizon_update(&releases, &["nightly-2026-12-07-0123456".into()]).is_none());
        assert!(nightly_downgrade(current, &releases, &[newest.into()]).is_some());
    }

    let windows = game_releases_with(&list, Some(windows_arm), Some(windows_x64));
    let eligible = installable_updates(&windows);
    let current = latest(&eligible).unwrap();
    assert_eq!(current.tag, newest);
    assert_eq!(
        current.asset,
        Some((format!("https://dl.example/{newest}/{windows_x64}"), 1))
    );

    let unavailable = game_releases_with(&list, Some("horizon-linux-x86_64.tar.gz"), None);
    assert_eq!(unavailable.len(), 3);
    assert!(unavailable.iter().all(|release| release.asset.is_none()));
    assert!(installable_updates(&unavailable).is_empty());
    // Another platform still has each of them.
    assert!(unavailable.iter().all(|release| !release.withdrawn));
}

/// An old Nightly whose game files were taken down keeps its SDK index in the list: it is gone
/// for every platform, not missing for this one.
#[test]
fn a_nightly_with_only_its_sdk_index_left_is_withdrawn() {
    let entry = |tag: &str, assets: &[&str]| {
        serde_json::json!({
            "tag_name": tag,
            "name": tag,
            "assets": assets.iter().map(|name| serde_json::json!({
                "name": name, "size": 1,
            })).collect::<Vec<_>>(),
        })
    };
    let list = listed(&serde_json::json!([
        entry(
            "nightly-2026-12-24-ee172b7",
            &["horizon-windows-x64.zip", "sdk.json"]
        ),
        entry(
            "nightly-2026-12-23-4d72ee1",
            &["horizon-macos-arm64.zip", "sdk.json"]
        ),
        entry("nightly-2026-12-20-c666da0", &["sdk.json"]),
    ]));
    let releases = game_releases_with(&list, Some("horizon-windows-x64.zip"), None);
    let state: Vec<_> = releases
        .iter()
        .map(|r| (r.asset.is_some(), r.withdrawn))
        .collect();
    assert_eq!(state, [(true, false), (false, false), (false, true)]);
}

/// The `nightly` alias tag keeps its catalog place among Nightlies of its day: installed
/// through the alias, its build is never "updated" to an older build of the same day.
#[test]
fn the_nightly_alias_keeps_its_catalog_order_within_a_day() {
    let asset = "horizon-linux-x86_64.tar.gz";
    let (alias, earlier) = ("nightly-2026-12-06-bbbbbbb", "nightly-2026-12-06-aaaaaaa");
    let tag = |tag: &str, title: &str| serde_json::json!({"tag_name": tag, "name": title, "assets": [{"name": asset, "size": 1}]});
    let list = listed(&serde_json::json!([
        tag("nightly", "Nightly 2026-12-06 · bbbbbbb"),
        tag(earlier, "Nightly 2026-12-06 · aaaaaaa"),
    ]));
    let releases = game_releases_with(&list, Some(asset), None);
    assert_eq!(
        releases.iter().map(|r| r.tag.as_str()).collect::<Vec<_>>(),
        [alias, earlier]
    );
    assert_eq!(
        release_selection::by_tag(&releases, "nightly").unwrap().tag,
        alias
    );
    assert_eq!(horizon_update(&releases, &[]).unwrap().tag, alias);
    assert!(horizon_update(&releases, &[alias.into()]).is_none());
    assert_eq!(
        horizon_update(&releases, &[earlier.into()]).unwrap().tag,
        alias
    );
    assert!(nightly_downgrade(&releases[1], &releases, &[alias.into()]).is_some());
    assert!(nightly_downgrade(&releases[0], &releases, &[earlier.into()]).is_none());
}

#[test]
fn the_downgrade_warning_names_the_catalog_newest_installed_build() {
    let asset = "horizon-linux-x86_64.tar.gz";
    let tag = |tag: &str, title: &str| serde_json::json!({"tag_name": tag, "name": title, "assets": [{"name": asset, "size": 1}]});
    let list = listed(&serde_json::json!([
        tag("nightly", "Nightly 2026-12-06 · bbbbbbb"),
        tag("nightly-2026-12-06-ccccccc", "Nightly 2026-12-06 · ccccccc"),
        tag("nightly-2026-12-06-aaaaaaa", "Nightly 2026-12-06 · aaaaaaa"),
    ]));
    let releases = game_releases_with(&list, Some(asset), None);
    // Installing the oldest build of the day while the catalog-newest
    // (listed first) and a middle build are installed: the warning names
    // the catalog-newest, not the last same-day build in the list.
    let warning = nightly_downgrade(
        &releases[2],
        &releases,
        &[
            "nightly-2026-12-06-bbbbbbb".into(),
            "nightly-2026-12-06-ccccccc".into(),
        ],
    )
    .unwrap();
    assert!(
        warning.contains("older than nightly-2026-12-06-bbbbbbb"),
        "{warning}"
    );
}

use std::cmp::Ordering::*;
use std::ffi::OsStr;

fn pe_architecture(bytes: &[u8]) -> Option<GameArchitecture> {
    if bytes.get(..2)? != b"MZ" {
        return None;
    }
    let pe = u32::from_le_bytes(bytes.get(0x3c..0x40)?.try_into().ok()?) as usize;
    if bytes.get(pe..pe.checked_add(4)?)? != b"PE\x00\x00" {
        return None;
    }
    architecture_for_pe_machine(u16::from_le_bytes(
        bytes
            .get(pe.checked_add(4)?..pe.checked_add(6)?)?
            .try_into()
            .ok()?,
    ))
}

/// Run each removal in a child with its own launcher directories. Only the child gets the root.
fn removal_test_root(key: &str, test: &str) -> Option<std::ffi::OsString> {
    if let Some(root) = std::env::var_os(key) {
        return Some(root);
    }
    let root = tempfile::tempdir().unwrap();
    assert!(Command::new(std::env::current_exe().unwrap())
        .args(["--include-ignored", "--exact", test])
        .env(key, root.path())
        .env("HORIZON_LAUNCHER_HOME", root.path())
        .env("HORIZON_HOME", root.path().join("home"))
        .env("XDG_DATA_HOME", root.path().join("xdg-data"))
        .env("XDG_CONFIG_HOME", root.path().join("xdg-config"))
        .env("HORIZON_LAUNCHER_TRASH", root.path().join("trash"))
        .env("HORIZON_LAUNCHER_CLIPBOARD", root.path().join("clipboard"))
        .env("HORIZON_LAUNCHER_DESKTOP", root.path().join("desktop"))
        .env("HORIZON_LAUNCHER_NO_SELF_UPDATE", "1")
        .env("HORIZON_NO_AUDIO", "1")
        .status()
        .unwrap()
        .success());
    None
}

#[test]
#[cfg(windows)]
fn failed_removal_is_incomplete_and_can_be_retried() {
    use std::os::windows::fs::OpenOptionsExt;
    let Some(root) = removal_test_root(
        "REMOVE_TEST_ROOT",
        "backend::tests::failed_removal_is_incomplete_and_can_be_retried",
    ) else {
        return;
    };
    let versions = PathBuf::from(root).join("versions");
    let dir = versions.join("v0.2.0");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(COMPLETE), b"").unwrap();
    fs::write(
        dir.join(CLIENT),
        horizon_platform::mod_package::holder::CAPABILITY,
    )
    .unwrap();
    crate::run_leases::publish(&dir).unwrap();
    let running = fs::File::options()
        .read(true)
        .share_mode(1)
        .open(dir.join(CLIENT))
        .unwrap();
    assert!(crate::cache_cleanup::delete_game_unit(&dir).is_err());
    assert!(installed_in(&versions).is_empty());
    assert!(!dir.join(COMPLETE).exists());
    drop(running);
    crate::cache_cleanup::delete_game_unit_observed(&dir, || {
        assert!(matches!(
            crate::run_leases::installation(),
            Err(crate::native_cache::Error::Busy)
        ));
    })
    .unwrap();
    assert!(!dir.exists());
}

/// [#18393](https://github.com/horizon-rust/horizon/issues/18393): a client from before the
/// capability marker takes no runtime lease and never can, so nothing but the process check
/// can prove its folder unused — and a shared cache, which any installed build reads without
/// a lease, stays refused.
#[test]
fn a_version_whose_client_predates_runtime_leases_is_removed() {
    let Some(root) = removal_test_root(
        "LEGACY_REMOVE_TEST_ROOT",
        "backend::tests::a_version_whose_client_predates_runtime_leases_is_removed",
    ) else {
        return;
    };
    let root = PathBuf::from(root);
    let versions = root.join("versions");
    let dir = versions.join("v0.1.0");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(COMPLETE), b"").unwrap();
    fs::write(dir.join(CLIENT), b"pre-holder game").unwrap();
    assert_eq!(installed_in(&versions), vec!["v0.1.0".to_owned()]);
    // Shared units are read by any installed build, this one included: no proof can free
    // one while a build without leases is installed.
    let cache = root.join("cache/github");
    fs::create_dir_all(&cache).unwrap();
    fs::write(cache.join("pack.hpack"), b"whole pack").unwrap();
    assert!(matches!(
        crate::cache_cleanup::delete_game_unit(&cache),
        Err(crate::native_cache::Error::UnprovenExclusion)
    ));
    assert_eq!(fs::read(cache.join("pack.hpack")).unwrap(), b"whole pack");
    // Latest now resolves to a different installation.
    let newer = versions.join("v0.2.0");
    fs::create_dir(&newer).unwrap();
    fs::write(newer.join(COMPLETE), b"").unwrap();
    remove_version("v0.1.0").unwrap();
    assert!(!dir.exists());
    assert_eq!(installed_in(&versions), ["v0.2.0"]);
}

/// The removal is irreversible, so it stands when the selection refresh
/// after it cannot load the settings: the call still succeeds and the
/// folder is gone (a stale pick resolves through the installed fallbacks).
#[test]
fn a_version_is_removed_even_when_the_selection_refresh_fails() {
    let Some(root) = removal_test_root(
        "REMOVE_SETTINGS_FAIL_ROOT",
        "backend::tests::a_version_is_removed_even_when_the_selection_refresh_fails",
    ) else {
        return;
    };
    let root = PathBuf::from(root);
    let versions = root.join("versions");
    let dir = versions.join("v0.1.0");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(COMPLETE), b"").unwrap();
    let newer = versions.join("v0.2.0");
    fs::create_dir(&newer).unwrap();
    fs::write(newer.join(COMPLETE), b"").unwrap();
    // Following the removed tag is what the refresh rewrites; the default
    // instance resolves through the newer installed build meanwhile.
    let settings = Settings {
        following: Some("v0.1.0".into()),
        ..Settings::default()
    };
    settings.save().unwrap();
    // The refresh's save writes `settings.{pid}.tmp` first: a directory
    // there makes it fail after the version is already removed.
    fs::create_dir(root.join(format!("settings.{}.tmp", std::process::id()))).unwrap();
    remove_version("v0.1.0").unwrap();
    assert!(!dir.exists(), "the version folder is removed");
}

/// [#18393](https://github.com/horizon-rust/horizon/issues/18393): the proof is the check that
/// nothing runs from the version, so a version somebody still runs is refused whole — the
/// completion marker stays and the folder stays listed — and the same call removes it once
/// that program is gone.
#[test]
#[cfg(windows)]
fn a_running_legacy_version_is_refused_whole_and_removed_once_it_closes() {
    use std::os::windows::fs::OpenOptionsExt;
    let Some(root) = removal_test_root(
        "OPEN_LEGACY_TEST_ROOT",
        "backend::tests::a_running_legacy_version_is_refused_whole_and_removed_once_it_closes",
    ) else {
        return;
    };
    let root = PathBuf::from(root);
    let versions = root.join("versions");
    let dir = versions.join("v0.1.0");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(COMPLETE), b"").unwrap();
    fs::write(dir.join(CLIENT), b"pre-holder game").unwrap();
    let newer = versions.join("v0.2.0");
    fs::create_dir(&newer).unwrap();
    fs::write(newer.join(COMPLETE), b"").unwrap();
    // A running image refuses writes the way the loader's own handle does, which is what the
    // check standing in for the missing lease looks at.
    let running = fs::File::options()
        .read(true)
        .share_mode(0)
        .open(dir.join(CLIENT))
        .unwrap();
    assert!(remove_version("v0.1.0").is_err());
    assert!(
        dir.join(COMPLETE).exists(),
        "the version stays whole for the retry"
    );
    assert_eq!(installed_in(&versions), ["v0.2.0", "v0.1.0"]);
    drop(running);
    remove_version("v0.1.0").unwrap();
    assert!(!dir.exists());
    assert_eq!(installed_in(&versions), ["v0.2.0"]);
}

/// [#18393](https://github.com/horizon-rust/horizon/issues/18393): the dependency veto belongs
/// to the one removal path, so an automatic cleanup stops at a base an installed native build
/// takes its resources from as well — not only a removal a player asks for.
#[test]
fn a_version_a_native_build_takes_its_resources_from_is_kept() {
    let Some(root) = removal_test_root(
        "DEPENDENT_BASE_TEST_ROOT",
        "backend::tests::a_version_a_native_build_takes_its_resources_from_is_kept",
    ) else {
        return;
    };
    let root = PathBuf::from(root);
    let versions = root.join("versions");
    let base = versions.join("nightly-2026-11-13-9f42064");
    fs::create_dir_all(&base).unwrap();
    fs::write(base.join(COMPLETE), b"").unwrap();
    fs::write(base.join(CLIENT), b"pre-holder game").unwrap();
    let build = versions.join("native-phone");
    fs::create_dir_all(&build).unwrap();
    fs::write(build.join(COMPLETE), b"").unwrap();
    fs::write(
        build.join("native-mods.json"),
        format!(
            r#"{{"base":"nightly-2026-11-13-9f42064","horizon":"{}","target":"client","left_out":[]}}"#,
            "0".repeat(40)
        ),
    )
    .unwrap();
    let newer = versions.join("nightly-2026-11-14-aaaaaaa");
    fs::create_dir(&newer).unwrap();
    fs::write(newer.join(COMPLETE), b"").unwrap();
    let refused = remove_version("nightly-2026-11-13-9f42064").unwrap_err();
    assert!(refused.contains("native-phone"), "{refused}");
    assert!(
        base.join(CLIENT).exists(),
        "the base stays while it is needed"
    );
    remove_version("native-phone").unwrap();
    remove_version("nightly-2026-11-13-9f42064").unwrap();
    assert!(!base.exists());
}

/// A canonical path loses Windows' verbatim prefix on a drive (horizon-mixins' output
/// check stats `\\?\C:`, the volume itself, which Windows refuses, os error 1), and keeps
/// it where there is no drive form.
#[test]
fn a_canonical_windows_path_loses_only_a_drives_verbatim_prefix() {
    let plain = |p: &str| plain(PathBuf::from(p));
    assert_eq!(
        plain(r"\\?\C:\Users\me\AppData\Roaming\horizon-launcher\native"),
        PathBuf::from(r"C:\Users\me\AppData\Roaming\horizon-launcher\native")
    );
    // A share has no drive form to fall back to; other paths have no prefix.
    assert_eq!(
        plain(r"\\?\UNC\server\share\native"),
        PathBuf::from(r"\\?\UNC\server\share\native")
    );
    assert_eq!(
        plain("/home/me/.local/share/horizon-launcher/native"),
        PathBuf::from("/home/me/.local/share/horizon-launcher/native")
    );
}

/// [#5189](https://github.com/horizon-rust/horizon/issues/5189): MinGW-w64's tools can't
/// read a non-ASCII path, so the build root is the data folder's resolved ASCII spelling —
/// which a link's target or a short (8.3) name already is.
#[test]
fn the_build_dir_is_a_path_the_tools_can_read() {
    assert!(ascii(Path::new(
        r"C:\Users\me\AppData\Roaming\horizon-launcher"
    )));
    assert!(!ascii(Path::new(
        r"C:\Users\Кириченко Павло\AppData\Roaming\horizon-launcher"
    )));
    assert!(!ascii(Path::new("/høme/me/horizon-launcher")));
    // A space splits windres' include folders, which matters on Windows only.
    let spaced = Path::new(r"C:\Users\Jane Doe\AppData\Roaming\horizon-launcher");
    assert!(ascii(spaced));
    assert_eq!(tool_safe(spaced), !cfg!(windows));
    let built = build_dir();
    assert!(ascii(&built) || cfg!(windows), "{}", built.display());
    // Resolved: the build never sees a link in the path (where the answer is the data
    // folder itself, so already resolved — Windows' other spellings aren't its own).
    if ascii(&built) {
        assert_eq!(
            built,
            built
                .canonicalize()
                .map(plain)
                .unwrap_or_else(|_| built.clone())
        );
    }
}

/// The launcher downloads Mojang's game files (client jar, libraries, assets) only for an
/// account the services said owns the game: never without one, and never past the gate by
/// the developer option (`Settings::dev_offline`), whose pass has no owner.
#[test]
fn mojang_downloads_only_for_an_owner() {
    let dir = std::env::temp_dir().join(format!("horizon-owner-only-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let pins = sources::Pins::read(&serde_json::json!({ "minecraft": {
        "version": "26.3",
        "client_sha1": "00",
        "manifest_sha1": "00",
    }}))
    .unwrap();
    let asked = std::sync::Mutex::new(Vec::<String>::new());
    let fetch = |url: &str| -> Result<Vec<u8>, String> {
        asked.lock().unwrap().push(url.to_string());
        Err("no network in tests".into())
    };
    let log = |_: String| {};
    let cancel = AtomicBool::new(false);
    let refused = download_for(
        &pins,
        &dir,
        Err(account::NoOwner::default()),
        false,
        &fetch,
        &cancel,
        &log,
    )
    .unwrap_err();
    // Ordinary prepare appends the refusal to the missing-Minecraft diagnostic.
    let diagnostic = sources::not_found(&pins.version, &[], Path::new("chosen")) + &refused;
    let (_, remedies) = diagnostic.split_once("\nTo fix it:").unwrap();
    assert_eq!(
        remedies,
        "\n  • Play 26.3 once in the official Minecraft launcher, or in Prism Launcher, \
         MultiMC, the Modrinth App, ATLauncher, GDLauncher or Dawn Client, then prepare again.\
         \n  • Or choose the folder where your launcher keeps Minecraft 26.3 (Minecraft \
         folder › Choose… in the launcher, --minecraft on the command line).\
         \n  • Sign in with a Microsoft account that owns Minecraft: Java Edition to download \
         26.3 from Mojang."
    );
    let no_owner = || Ok(account::Launch::default());
    for (pass, signed_in) in [
        (Err(account::NoOwner::default()), true),
        (no_owner(), false),
        (no_owner(), true),
    ] {
        assert!(download_for(&pins, &dir, pass, signed_in, &fetch, &cancel, &log).is_err());
    }
    assert!(asked.lock().unwrap().is_empty());
    assert!(!dir.exists());
    // An owner: Mojang is asked (and the download fails here, without network).
    let owner = account::Account {
        uuid: "069a79f444e94726a5befca90e38aaf5".into(),
        name: "Notch".into(),
        skin: None,
        cape: None,
    };
    let secrets = serde_json::from_str(
        r#"{"refresh_token":"r","minecraft_token":"t","minecraft_expires_at":1,"owns":true}"#,
    )
    .unwrap();
    let pass = Ok(account::Launch {
        owner: Some((owner, secrets)),
        ..Default::default()
    });
    assert!(download_for(&pins, &dir, pass, true, &fetch, &cancel, &log).is_err());
    assert!(!asked.lock().unwrap().is_empty());
    let _ = fs::remove_dir_all(&dir);

    // A store that lacks assets is not filled for a non-owner either: nothing is asked.
    fs::create_dir_all(dir.join("assets/indexes")).unwrap();
    fs::write(
        dir.join("assets/indexes/34.json"),
        r#"{"objects":{"a":{"hash":"00","size":1}}}"#,
    )
    .unwrap();
    asked.lock().unwrap().clear();
    for (pass, signed_in) in [(Err(account::NoOwner::default()), true), (no_owner(), true)] {
        assert!(download_for(&pins, &dir, pass, signed_in, &fetch, &cancel, &log).is_err());
    }
    assert!(asked.lock().unwrap().is_empty());
    let _ = fs::remove_dir_all(&dir);

    // In the sources: one call downloads the game, in `download_for`, and the only caller
    // of that asks the strict gate. Game-file hosts appear nowhere else.
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = vec![src.clone()];
    let mut sources = Vec::new();
    while let Some(path) = files.pop() {
        if path.is_dir() {
            files.extend(fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
        } else if path.extension().is_some_and(|e| e == "rs") {
            let rel = path.strip_prefix(&src).unwrap();
            let name = rel.to_string_lossy().replace('\\', "/");
            let in_tests = rel.components().any(|c| {
                let s = c.as_os_str().to_string_lossy();
                s == "tests" || s == "tests.rs" || s.ends_with("_tests.rs")
            });
            // The code alone: test modules (this one included) come after it.
            // A Windows checkout has CRLF line ends: the searches below look for "\n".
            let mut text = fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
            text.truncate(text.find("#[cfg(test)]").unwrap_or(text.len()));
            sources.push((name, in_tests, text));
        }
    }
    let calls: Vec<_> = sources
        .iter()
        .filter(|(_, tests, _)| !tests)
        .flat_map(|(name, _, text)| {
            text.matches("mojang::download_http(")
                .map(move |_| name.as_str())
        })
        .collect();
    assert_eq!(calls, ["backend.rs"]);
    let backend = &sources.iter().find(|(n, ..)| n == "backend.rs").unwrap().2;
    let body = |f: &str| {
        let start = backend.find(&format!("\nfn {f}(")).unwrap();
        &backend[start..start + backend[start + 1..].find("\n}\n").unwrap()]
    };
    assert!(body("download_for").contains("mojang::download_http("));
    assert!(body("download_for_owner").contains("account::launch_fresh("));
    assert!(!body("download_for_owner").contains("launch_for_game("));
    // `download_for` is defined once and called once, by `download_for_owner`.
    assert_eq!(backend.matches("download_for(").count(), 2);
    assert!(body("download_for_owner").contains("download_for("));
    // Refilling an incomplete store asks the same gate and names no host or download itself.
    assert!(body("refill_own_store").contains("download_for_owner("));
    assert!(!body("refill_own_store").contains("mojang::"));
    // It runs at start-up, never on Play, which also runs `complete_assets`.
    let public = |f: &str| {
        let start = backend
            .find(&format!(
                "
pub fn {f}("
            ))
            .unwrap();
        &backend[start
            ..start
                + backend[start + 1..]
                    .find(
                        "
}
",
                    )
                    .unwrap()]
    };
    assert!(public("reuse_prepared_everywhere").contains("refill_own_store("));
    assert!(!public("complete_assets").contains("refill_own_store("));
    for host in [
        "piston-data",
        "libraries.minecraft.net",
        "resources.download.minecraft.net",
    ] {
        for (name, tests, text) in &sources {
            assert!(
                *tests || name == "mojang.rs" || !text.contains(host),
                "{name} names {host}"
            );
        }
    }
}

/// A preparation that reuses the imported game files still reads the assets from the
/// launcher that has them: a Prism Launcher instance's are in the launcher root, linked into
/// the official layout (jan.sonki on Discord: silent, grey title screen since 0.2.48).
#[test]
fn reused_imports_take_the_assets_from_the_launcher_that_has_them() {
    let dir = std::env::temp_dir().join(format!("horizon-reused-assets-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let client = b"fake client jar";
    let manifest = br#"{"id": "26.3"}"#;
    let write = |path: &str, data: &[u8]| {
        let path = dir.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    };
    let prism = "PrismLauncher";
    write(
        &format!("{prism}/libraries/com/mojang/minecraft/26.3/minecraft-26.3-client.jar"),
        client,
    );
    write(&format!("{prism}/assets/indexes/34.json"), b"{}");
    let instance = dir.join(prism).join("instances/26.3/minecraft");
    fs::create_dir_all(&instance).unwrap();
    let pins = sources::Pins::read(&serde_json::json!({ "minecraft": {
        "version": "26.3",
        "client_sha1": sources::sha1_hex(client),
        "manifest_sha1": sources::sha1_hex(manifest),
    }}))
    .unwrap();
    let linked = dir.join("linked");
    let fetch = |_: &str| Ok(manifest.to_vec());
    let lines = std::cell::RefCell::new(Vec::new());
    let log = |line: String| lines.borrow_mut().push(line);
    let resolved = sources::resolve(&instance, &pins, &[], &linked, None, &fetch, &log);
    let folder = prepare_store::assets_folder(resolved, &instance, "26.3", &log);
    assert_eq!(folder, linked);
    assert!(folder.join("assets/indexes/34.json").is_file());

    // Nothing found: the chosen folder, and a line saying what the game will lack.
    let empty = dir.join("empty");
    fs::create_dir_all(&empty).unwrap();
    let resolved = sources::resolve(&empty, &pins, &[], &linked, None, &fetch, &log);
    assert_eq!(
        prepare_store::assets_folder(resolved, &empty, "26.3", &log),
        empty
    );
    assert!(lines.borrow().last().unwrap().contains("will be silent"));
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn native_resources_resolve_to_the_base_and_prevent_its_removal() {
    const ACTOR: &str = "HORIZON_RESOURCE_TEST_ACTOR";
    if std::env::var_os(ACTOR).is_none() {
        let home = tempfile::tempdir().unwrap();
        assert!(Command::new(std::env::current_exe().unwrap())
            .args([
                "--include-ignored",
                "--exact",
                "backend::tests::native_resources_resolve_to_the_base_and_prevent_its_removal",
                "--nocapture"
            ])
            .env(ACTOR, "1")
            .env("HORIZON_LAUNCHER_HOME", home.path())
            .status()
            .unwrap()
            .success());
        return;
    }
    let base = format!("resource-test-{}", std::process::id());
    let native = format!("native-resource-test-{}", std::process::id());
    let base_dir = version_dir(&base);
    let native_dir = version_dir(&native);
    fs::create_dir_all(&base_dir).unwrap();
    fs::create_dir_all(&native_dir).unwrap();
    fs::write(base_dir.join(COMPLETE), "").unwrap();
    fs::write(native_dir.join(COMPLETE), "").unwrap();
    fs::write(
        native_dir.join("native-mods.json"),
        serde_json::json!({
            "base": base, "horizon": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "target": "client"
        })
        .to_string(),
    )
    .unwrap();
    assert_eq!(resources(&native), resources(&base));
    assert_eq!(
        prepared_in(&native),
        base,
        "preparing the build prepares its base"
    );
    assert_eq!(prepared_in(&base), base);
    // What `prepare --version` resolves to: the base it prepares, and the build it names.
    assert_eq!(
        prepare_target(&native),
        (base.clone(), Some(native.clone()))
    );
    assert_eq!(prepare_target(&base), (base.clone(), None));
    assert!(crate::native_mods::resource_dependents(&base));
    assert!(remove_version(&base).is_err());
    assert!(base_dir.join(COMPLETE).exists());
    fs::remove_dir_all(&base_dir).unwrap();
    let error = need_prepared(&native).unwrap_err();
    assert!(error.contains(&base), "{error}");
    fs::remove_dir_all(&native_dir).unwrap();
    assert!(!crate::native_mods::resource_dependents(&base));
}

#[test]
fn resources_without_sounds_are_reported() {
    let dir = std::env::temp_dir().join(format!("horizon-no-sounds-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("assets/minecraft/textures")).unwrap();
    fs::write(dir.join(RESOURCES_MANIFEST), "{}").unwrap();
    assert!(!sounds_in(&dir));
    fs::write(dir.join("assets/minecraft/sounds.json"), "{}").unwrap();
    assert!(sounds_in(&dir));
    fs::remove_dir_all(&dir).unwrap();

    assert_eq!(
        resources_summary(true, true, "26.3"),
        "Prepared for Minecraft 26.3"
    );
    let silent = resources_summary(true, false, "26.3");
    assert!(silent.contains("without its sounds") && silent.contains("Prepare again"));
    // Not prepared says only that, sounds or not.
    assert_eq!(
        resources_summary(false, false, "26.3"),
        resources_summary(false, true, "26.3")
    );
}

#[test]
fn each_mac_picks_the_build_for_its_processor() {
    assert_eq!(
        platform_assets("macos", "aarch64"),
        Some((
            "horizon-macos-arm64.zip",
            "horizon-launcher-macos-arm64.zip"
        ))
    );
    assert_eq!(
        platform_assets("macos", "x86_64"),
        Some(("horizon-macos-x64.zip", "horizon-launcher-macos-x64.zip"))
    );
    assert_eq!(
        platform_assets("windows", "x86_64"),
        Some((
            "horizon-windows-x64.zip",
            "horizon-launcher-windows-x64.zip"
        ))
    );
    assert_eq!(
        platform_assets("windows", "aarch64"),
        Some((
            "horizon-windows-arm64.zip",
            "horizon-launcher-windows-arm64.zip"
        ))
    );
    assert_eq!(platform_assets("linux", "aarch64"), None);
    assert_eq!(platform_assets("macos", "x86"), None);
    assert_eq!(
        ASSET,
        platform_assets(std::env::consts::OS, std::env::consts::ARCH).map(|(game, _)| game)
    );
    assert_eq!(
        game_fallback_for("windows", "aarch64"),
        Some("horizon-windows-x64.zip")
    );
    assert_eq!(game_fallback_for("windows", "x86_64"), None);
    assert_eq!(game_fallback_for("macos", "aarch64"), None);
}

/// A snapshot is never listed, so no update or version list offers it, even once one is
/// installed (`release_selection::snapshot` finds one by its tag alone).
#[test]
fn a_snapshot_is_never_offered_or_picked_as_an_update() {
    const SNAPSHOT: &str = "snapshot-2026-11-13-bbbbbbb";
    let zip = "horizon-windows-x64.zip";
    let asset = |tag: &str| serde_json::json!([{"name": zip, "browser_download_url": format!("https://example.test/{tag}/{zip}"), "size": 1}]);
    let list = serde_json::json!([
        {"tag_name": SNAPSHOT, "name": "Snapshot 2026-11-13 · bbbbbbb", "prerelease": true,
         "published_at": "2026-11-13T10:00:00Z", "assets": asset(SNAPSHOT)},
        {"tag_name": "nightly", "name": "Nightly 2026-11-12 · aaaaaaa", "prerelease": true,
         "published_at": "2026-11-12T10:00:00Z", "assets": asset("nightly")},
        {"tag_name": "v0.2.81", "name": "v0.2.81", "published_at": "2026-10-01T10:00:00Z",
         "assets": asset("v0.2.81")},
    ]);
    let releases = game_releases_with(&listed(&list), Some(zip), None);
    assert_eq!(
        releases.iter().map(|r| r.tag.as_str()).collect::<Vec<_>>(),
        ["nightly-2026-11-12-aaaaaaa", "v0.2.81"]
    );
    for installed in [vec![], vec![SNAPSHOT.to_owned()]] {
        let update = horizon_update(&releases, &installed).unwrap();
        assert_eq!(update.tag, "nightly-2026-11-12-aaaaaaa", "{installed:?}");
    }
    // A snapshot the developer selected stays selected when that Nightly installs as an
    // update, whether it is the only version installed or beside a release.
    for installed in [
        vec![SNAPSHOT.to_owned()],
        vec![SNAPSHOT.to_owned(), "v0.2.81".into()],
    ] {
        assert!(
            !select_after_update(Some(SNAPSHOT), &installed),
            "{installed:?}"
        );
    }
}

/// The ARM64 Windows launcher installs the ARM64 build where a release has one, and the x64
/// build (under emulation) from the releases that have only that, checked against that file's
/// signed checksum.
#[test]
fn an_arm64_windows_launcher_falls_back_to_the_x64_game() {
    let (arm, x64) = ("horizon-windows-arm64.zip", "horizon-windows-x64.zip");
    let asset = |name: &str, url: &str| serde_json::json!({"name": name, "browser_download_url": url, "size": 1});
    let list = serde_json::json!([
        {"tag_name": "v2026.11.05", "assets": [
            asset(x64, "https://example.test/v2026.11.05/horizon-windows-x64.zip"),
            asset(arm, "https://example.test/v2026.11.05/horizon-windows-arm64.zip")]},
        {"tag_name": "v2026.11.04", "assets": [
            asset(x64, "https://example.test/v2026.11.04/horizon-windows-x64.zip")]},
        {"tag_name": "v2026.11.03", "assets": []},
    ]);
    let releases = game_releases_with(&listed(&list), Some(arm), Some(x64));
    let urls: Vec<_> = releases
        .iter()
        .map(|r| {
            r.asset
                .as_ref()
                .map(|(url, _)| url.rsplit('/').next().unwrap())
        })
        .collect();
    assert_eq!(urls, [Some(arm), Some(x64), None]);
    let tags = listed(&list);
    let installs: Vec<_> = releases
        .iter()
        .map(|r| listed_asset(tags.tag(&r.tag).unwrap(), Some(arm), Some(x64)))
        .collect();
    assert_eq!(installs, [Some(arm), Some(x64), None]);

    // An x64 launcher, on any Windows, never looks at the ARM64 build.
    let x64_only = game_releases_with(&listed(&list), Some(x64), None);
    assert!(x64_only[..2]
        .iter()
        .all(|r| r.asset.as_ref().unwrap().0.ends_with(x64)));
}

#[test]
fn a_game_architecture_choice_is_independent_of_the_launcher_process() {
    let (arm, x64) = ("horizon-windows-arm64.zip", "horizon-windows-x64.zip");
    // GetNativeSystemInfo reports ARM64 even when std::env::consts::ARCH is x86_64.
    assert!(supports_game_architecture_choice(
        "windows",
        Some("aarch64")
    ));
    assert!(!supports_game_architecture_choice(
        "windows",
        Some("x86_64")
    ));
    assert!(!supports_game_architecture_choice("linux", Some("aarch64")));

    // An x64 launcher keeps the legacy x64 default, but can opt into ARM64.
    assert_eq!(
        game_assets_for("windows", Some("aarch64"), "x86_64", GameArchitecture::Auto),
        Some((x64, None))
    );
    assert_eq!(
        game_assets_for(
            "windows",
            Some("aarch64"),
            "x86_64",
            GameArchitecture::Arm64
        ),
        Some((arm, Some(x64)))
    );

    // The ARM64 launcher defaults to ARM64 and can choose x64 for compatibility.
    assert_eq!(
        game_assets_for(
            "windows",
            Some("aarch64"),
            "aarch64",
            GameArchitecture::Auto
        ),
        Some((arm, Some(x64)))
    );
    assert_eq!(
        game_assets_for("windows", Some("aarch64"), "aarch64", GameArchitecture::X64),
        Some((x64, None))
    );

    // Native x64 Windows and the other platforms keep their old process-based selection.
    assert_eq!(
        game_assets_for("windows", Some("x86_64"), "x86_64", GameArchitecture::Arm64),
        Some((x64, None))
    );
    assert_eq!(
        game_assets_for("linux", None, "x86_64", GameArchitecture::Arm64),
        Some(("horizon-linux-x86_64.tar.gz", None))
    );
}

#[cfg(windows)]
#[test]
fn windows_native_architecture_detection_sees_the_host_under_emulation() {
    let native = native_windows_architecture().expect("supported Windows machine");
    assert!(matches!(native, "x86_64" | "aarch64"));
    if std::env::var_os("HORIZON_TEST_EXPECT_NATIVE_ARM64").is_some() {
        assert_eq!(std::env::consts::ARCH, "x86_64");
        assert_eq!(native, "aarch64");
    }
    if native == "aarch64" {
        assert!(supports_game_architecture_choice("windows", Some(native)));
        let (asset, fallback) = game_assets_for(
            "windows",
            Some(native),
            std::env::consts::ARCH,
            GameArchitecture::Auto,
        )
        .unwrap();
        if std::env::consts::ARCH == "x86_64" {
            assert_eq!((asset, fallback), ("horizon-windows-x64.zip", None));
        } else {
            assert_eq!(
                (asset, fallback),
                ("horizon-windows-arm64.zip", Some("horizon-windows-x64.zip"))
            );
        }
    }
}

#[test]
fn selected_architecture_uses_available_assets_and_only_the_safe_fallback() {
    let arm = "horizon-windows-arm64.zip";
    let x64 = "horizon-windows-x64.zip";
    let asset = |name: &str| serde_json::json!({"name": name, "browser_download_url": format!("https://example.test/{name}"), "size": 1});
    let list = serde_json::json!([
        {"tag_name": "v2026.11.05", "assets": [asset(x64), asset(arm)]},
        {"tag_name": "v2026.11.04", "assets": [asset(x64)]},
        {"tag_name": "v2026.11.03", "assets": []}
    ]);

    let arm_choice = game_releases_with(&listed(&list), Some(arm), Some(x64));
    assert_eq!(
        arm_choice
            .iter()
            .map(|release| release
                .asset
                .as_ref()
                .and_then(|(url, _)| url.rsplit('/').next()))
            .collect::<Vec<_>>(),
        [Some(arm), Some(x64), None]
    );
    let tags = listed(&list);
    let installed = |release: &Release, asset, fallback| {
        listed_asset(tags.tag(&release.tag).unwrap(), asset, fallback)
    };
    assert_eq!(installed(&arm_choice[0], Some(arm), Some(x64)), Some(arm));
    assert_eq!(installed(&arm_choice[1], Some(arm), Some(x64)), Some(x64));
    assert_eq!(installed(&arm_choice[2], Some(arm), Some(x64)), None);

    let x64_choice = game_releases_with(&listed(&list), Some(x64), None);
    assert!(x64_choice.iter().take(2).all(|release| release
        .asset
        .as_ref()
        .unwrap()
        .0
        .ends_with(x64)));
    assert_eq!(
        installed(&arm_choice[0], Some(x64), None),
        Some(x64),
        "the choice at install time picks the file, never the release's shown address"
    );
    assert_eq!(installed(&arm_choice[1], Some(arm), None), None);
}

/// The file installed is chosen from the list's pins, whatever the bases' addresses look like.
#[test]
fn a_base_with_the_file_in_its_query_still_installs() {
    let name = "horizon-linux-x86_64.tar.gz";
    let mut releases = listed(&serde_json::json!([
        {"tag_name": "v2026.11.05", "assets": [{"name": name, "size": 1}]}
    ]));
    releases.bases = vec!["https://m.example/download/{tag}?file={file}".into()];
    let shown = game_releases_with(&releases, Some(name), None);
    assert_eq!(
        shown[0].asset.as_ref().unwrap().0,
        format!("https://m.example/download/v2026.11.05?file={name}")
    );
    let entry = releases.tag("v2026.11.05").unwrap();
    assert_eq!(listed_asset(entry, Some(name), None), Some(name));
}

#[test]
fn selected_game_build_and_safe_fallback_satisfy_the_saved_choice() {
    let fallback = InstalledGameArchitecture {
        requested: GameArchitecture::Arm64,
        binary: GameArchitecture::X64,
    };
    assert!(installed_architecture_matches(
        GameArchitecture::Arm64,
        fallback
    ));
    assert!(installed_architecture_matches(
        GameArchitecture::X64,
        fallback
    ));
    assert!(!installed_architecture_matches(
        GameArchitecture::Arm64,
        InstalledGameArchitecture {
            requested: GameArchitecture::X64,
            binary: GameArchitecture::X64,
        }
    ));
}

#[test]
fn updates_reinstall_only_when_the_selected_game_architecture_needs_a_new_build() {
    let arm_fallback = InstalledGameArchitecture {
        requested: GameArchitecture::Arm64,
        binary: GameArchitecture::X64,
    };
    let old_x64 = InstalledGameArchitecture {
        requested: GameArchitecture::X64,
        binary: GameArchitecture::X64,
    };
    let arm = InstalledGameArchitecture {
        requested: GameArchitecture::Arm64,
        binary: GameArchitecture::Arm64,
    };

    assert!(!game_architecture_install_needed(
        GameArchitecture::Arm64,
        GameArchitecture::X64,
        Some(arm_fallback),
    ));
    assert!(game_architecture_install_needed(
        GameArchitecture::Arm64,
        GameArchitecture::X64,
        Some(old_x64),
    ));
    assert!(game_architecture_install_needed(
        GameArchitecture::Arm64,
        GameArchitecture::Arm64,
        Some(arm_fallback),
    ));
    assert!(!game_architecture_install_needed(
        GameArchitecture::Arm64,
        GameArchitecture::Arm64,
        Some(arm),
    ));
}

#[test]
fn native_mod_builds_report_when_the_selected_game_has_no_matching_compiler() {
    assert_eq!(
        native_mod_architecture_message(GameArchitecture::X64, GameArchitecture::Arm64),
        Some(
            "Native mods cannot build for the selected ARM64 game yet. The available compiler builds x64 only."
        )
    );
    assert_eq!(
        native_mod_architecture_message(GameArchitecture::Arm64, GameArchitecture::X64),
        Some(
            "Native mods cannot build for the selected x64 game yet. This ARM64 launcher has no matching compiler."
        )
    );
    assert_eq!(
        native_mod_architecture_message(GameArchitecture::Arm64, GameArchitecture::Arm64),
        None
    );
}

#[test]
fn windows_pe_machine_types_identify_the_installed_game_architecture() {
    let pe = |machine: u16| {
        let mut bytes = vec![0; 0x86];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        bytes[0x80..0x84].copy_from_slice(b"PE\x00\x00");
        bytes[0x84..0x86].copy_from_slice(&machine.to_le_bytes());
        bytes
    };
    assert_eq!(pe_architecture(&pe(0x8664)), Some(GameArchitecture::X64));
    assert_eq!(pe_architecture(&pe(0xaa64)), Some(GameArchitecture::Arm64));
    assert_eq!(pe_architecture(b"not a PE executable"), None);
}

/// launcher.yml publishes a release even when its ARM64 build failed. An ARM64 launcher then
/// stays on its version until a release has its own zip: it never takes the x64 one.
#[test]
fn an_arm64_launcher_skips_a_release_without_its_zip() {
    let (arm, x64) = (
        "horizon-launcher-windows-arm64.zip",
        "horizon-launcher-windows-x64.zip",
    );
    let asset = |name: &str| serde_json::json!({"name": name, "browser_download_url": format!("https://example.test/{name}"), "size": 1});
    let list = serde_json::json!([
        {"tag_name": "launcher@0.30.0", "assets": [asset(x64)]},
        {"tag_name": "launcher@0.29.0", "assets": [asset(x64), asset(arm)]},
    ]);
    let releases = parse_releases(&listed(&list), Some(arm), is_launcher_tag);
    assert!(launcher_update_from(&releases, "launcher@0.29.0").is_none());
    let update = launcher_update_from(&releases, "launcher@0.28.0").unwrap();
    assert_eq!(update.tag, "launcher@0.29.0");
    assert!(update.asset.unwrap().0.ends_with(arm));
}

/// Every asset a launcher looks for is one the release workflows build, sign and publish.
#[test]
fn game_platform_assets_are_published() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let read = |path: &str| fs::read_to_string(repo.join(path)).unwrap();
    let build = read(".github/workflows/game-build.yml");
    let nightly = read(".github/workflows/nightly-build.yml");
    for (os, arch, game, _launcher_asset) in PLATFORMS {
        assert!(
            build.contains(&format!("asset: {game}")),
            "game-build.yml builds no {game}"
        );
        // Signed (SHA256SUMS), then published. Windows ARM64's and, for a snapshot, Intel
        // macOS's build may fail without holding the release, so both steps name them again.
        let named = nightly.matches(&format!("dist/{game}")).count();
        let optional = matches!((os, arch), ("windows", "aarch64") | ("macos", "x86_64"));
        assert!(
            named == 2 || (optional && named > 2),
            "nightly-build.yml must sign and publish {game} ({os} {arch})"
        );
    }
}

#[test]
fn game_launch_omits_the_launcher_path() {
    let cmd = client_command("v2026.10.13");
    assert!(cmd
        .get_envs()
        .any(|(key, value)| key == "HORIZON_LAUNCHER_EXE" && value.is_none()));
}

#[test]
fn the_game_plays_under_its_own_audio_stream_name() {
    if std::env::var_os("PIPEWIRE_PROPS").is_some() {
        return;
    }
    let cmd = client_command("v2026.10.13");
    let props = cmd
        .get_envs()
        .find(|(k, _)| *k == "PIPEWIRE_PROPS")
        .and_then(|(_, v)| v);
    assert!(props.is_some_and(|v| {
        v.to_string_lossy()
            .contains("application.name = \"Horizon\"")
    }));
}

#[test]
fn a_crash_after_the_vulkan_adapter_line_and_before_the_first_frame_is_a_start_crash() {
    let start = [
        "Horizon: resources loaded in 11.3s; 35723 block states, 1658 items, 67 biomes",
        "Horizon renderer: Intel(R) HD Graphics 530 (Vulkan, IntegratedGpu)",
    ];
    let vulkan = Some((StartCrash::Vulkan, false));
    assert_eq!(renderer_start_crash(start), vulkan);
    // Step lines after the adapter, one ending in a parenthesis, keep it a start crash.
    let step = [
        start[1],
        "Horizon renderer: device ready; configuring the surface (1920x1080 Bgra8Unorm, Fifo)",
        "Horizon renderer: creating the pipelines",
    ];
    assert_eq!(renderer_start_crash(step), vulkan);
    // A crash after the first frame is the game's, not the renderer start's.
    let later = [start[1], "Horizon: first frame after 812 ms"];
    assert_eq!(renderer_start_crash(later), None);
    // Already on DirectX 12, or no renderer yet: nothing to switch.
    let dx12 = ["Horizon renderer: Intel(R) HD Graphics 530 (Dx12, IntegratedGpu)"];
    assert_eq!(renderer_start_crash(dx12), None);
    assert_eq!(renderer_start_crash(&start[..1]), None);
    // Vulkan failed to open and DirectX 12 took over: its line is the last adapter.
    assert_eq!(renderer_start_crash([start[1], dx12[0]]), None);
}

/// #18291, #18518: Intel's OpenGL 4.0 driver for Ivy Bridge dies building the pipelines; the
/// game's output, as #18518 reported it, from its first renderer line to its last.
#[test]
fn a_crash_after_the_opengl_adapter_line_and_before_the_first_frame_is_an_opengl_start_crash() {
    let log = [
        "Horizon renderer: asking Vulkan for a graphics device",
        "Horizon renderer: trying DirectX 12 (Vulkan surface: Failed to create surface for any enabled backend: {})",
        "Horizon renderer: DirectX 12 has no conformant adapter (DirectX 12: only a software adapter (Microsoft Basic Render Driver)); asking again for the ones wgpu hides as non-conformant",
        "Horizon renderer: trying OpenGL (Vulkan surface: Failed to create surface for any enabled backend: {}; DirectX 12: only a software adapter (Microsoft Basic Render Driver))",
        "Horizon renderer: Intel(R) HD Graphics (Gl, IntegratedGpu)",
        "Horizon renderer: requesting the device (driver 4.0.0 - Build 10.18.10.5161) with features [CLEAR_TEXTURE | TIMESTAMP_QUERY] and the adapter's limits (buffers up to 2147483647 bytes)",
        "Horizon renderer: device ready; configuring the surface (1280x720 Bgra8Unorm, Fifo)",
        "Horizon renderer: HDR output not offered by this display",
        "Horizon renderer: creating the pipelines",
    ];
    assert_eq!(renderer_start_crash(log), Some((StartCrash::OpenGl, false)));
    let framed = [log[4], log[8], "Horizon: first frame after 2310 ms"];
    assert_eq!(renderer_start_crash(framed), None);
    // Vulkan had a device but OpenGL took over later: OpenGL's crash, not Vulkan's.
    let vulkan = "Horizon renderer: Intel(R) HD Graphics 4000 (Vulkan, IntegratedGpu)";
    assert_eq!(
        renderer_start_crash([vulkan, log[4], log[8]]),
        Some((StartCrash::OpenGl, false))
    );
    // #32817: Vulkan's driver dies while it is asked for a GPU, and other threads go on. Once
    // another API was asked, the crash is not that one.
    let asking = |lines: &[&str]| renderer_start_crash(lines);
    let loading = "Horizon: UI bundle ready after 610 ms";
    assert_eq!(asking(&[log[0], loading]), Some((StartCrash::Vulkan, true)));
    assert_eq!(asking(&log[..2]), None);
    assert_eq!(asking(&log[..4]), None);
    assert_eq!(
        asking(&[log[0], vulkan, log[1]]),
        Some((StartCrash::Vulkan, false))
    );
}

/// #32817: on Auto the next start skips Vulkan after it crashed while it was asked for a GPU; a
/// game too old to take the note gets the API switch instead. The player's own choice and the
/// environment's stay.
#[test]
fn a_vulkan_crash_while_asking_for_a_gpu_skips_vulkan_on_auto_only() {
    let home = tempfile::tempdir().unwrap();
    let (note, settings) = (
        home.path().join(SKIP_API_FILE),
        home.path().join(GRAPHICS_FILE),
    );
    let crash = |env| {
        let (home, log) = (
            home.path(),
            ["Horizon renderer: asking Vulkan for a graphics device"],
        );
        start_crash_action_with_env(log, "windows", home, home, "", env, false)
    };

    fs::write(&settings, "graphicsApi:vulkan\n").unwrap();
    assert!(matches!(
        crash(None),
        Some(StartCrashAction::Manual {
            crashed: "Vulkan",
            fallback: Some(("dx12", _)),
            ..
        })
    ));
    fs::write(&settings, "graphicsApi:auto\n").unwrap();
    assert!(matches!(
        crash(Some("vulkan")),
        Some(StartCrashAction::EnvOverride { .. })
    ));
    assert!(!note.exists());

    assert_eq!(
        crash(None),
        Some(StartCrashAction::Skipped { crashed: "Vulkan" })
    );
    assert_eq!(fs::read_to_string(&note).unwrap(), "api:vulkan\n");
    assert_eq!(fs::read_to_string(&settings).unwrap(), "graphicsApi:auto\n");

    // The next start left the note: an older game.
    assert!(matches!(
        crash(None),
        Some(StartCrashAction::Switched { .. })
    ));
    assert_eq!(fs::read_to_string(&settings).unwrap(), "graphicsApi:dx12\n");
    assert!(!note.exists());
}

/// A game that skips Vulkan already and crashes in it as its last resort drops another note:
/// nothing is written or promised.
#[test]
fn a_vulkan_crash_behind_a_hold_changes_nothing() {
    let home = tempfile::tempdir().unwrap();
    let settings = home.path().join(GRAPHICS_FILE);
    let held = "graphicsApi:auto\nwatchdogApi:opengl\n";
    fs::write(&settings, held).unwrap();
    let log = [
        "Horizon renderer: asking OpenGL for a graphics device",
        "Horizon renderer: asking Vulkan for a graphics device",
    ];
    assert_eq!(
        start_crash_action_with_env(log, "linux", home.path(), home.path(), "", None, false),
        None
    );
    assert!(!home.path().join(SKIP_API_FILE).exists());
    assert_eq!(fs::read_to_string(&settings).unwrap(), held);
}

/// Where each start crash sends Auto: DirectX 12 on Windows after either (#746, #18291);
/// on Linux OpenGL after Vulkan (#4293) and nothing after OpenGL; nothing on macOS.
#[test]
fn a_start_crash_falls_back_by_api_and_system() {
    let (vulkan, gl) = (StartCrash::Vulkan, StartCrash::OpenGl);
    let api = |crashed, os| start_crash_fallback(crashed, os).map(|(api, _)| api);
    assert_eq!(api(vulkan, "windows"), Some("dx12"));
    assert_eq!(api(gl, "windows"), Some("dx12"));
    assert_eq!(api(vulkan, "linux"), Some("opengl"));
    assert_eq!(api(gl, "linux"), None);
    assert_eq!(api(vulkan, "macos"), None);
    assert_eq!(api(gl, "macos"), None);
}

#[test]
fn a_renderer_start_crash_switches_auto_to_dx12_once() {
    let home = std::env::temp_dir().join(format!("horizon-dx12-switch-{}", std::process::id()));
    let _ = fs::remove_dir_all(&home);
    // No settings file yet: one with the API alone.
    assert_eq!(switch_from_auto(&home, "dx12"), Ok(true));
    assert_eq!(
        fs::read_to_string(home.join(GRAPHICS_FILE)).unwrap(),
        "graphicsApi:dx12\n"
    );
    // Already DirectX 12, or the player's own Vulkan: left alone.
    assert_eq!(switch_from_auto(&home, "dx12"), Ok(false));
    fs::write(home.join(GRAPHICS_FILE), "sky:false\ngraphicsApi:vulkan\n").unwrap();
    assert_eq!(switch_from_auto(&home, "dx12"), Ok(false));
    // Auto becomes DirectX 12 and the other settings stay.
    fs::write(
        home.join(GRAPHICS_FILE),
        "sky:false\ngraphicsApi:auto\nfog:true\n",
    )
    .unwrap();
    #[cfg(unix)]
    let mut open = fs::File::open(home.join(GRAPHICS_FILE)).unwrap();
    assert_eq!(switch_from_auto(&home, "dx12"), Ok(true));
    #[cfg(unix)]
    {
        let mut old = String::new();
        std::io::Read::read_to_string(&mut open, &mut old).unwrap();
        assert_eq!(old, "sky:false\ngraphicsApi:auto\nfog:true\n");
    }
    assert_eq!(
        fs::read_to_string(home.join(GRAPHICS_FILE)).unwrap(),
        "sky:false\ngraphicsApi:dx12\nfog:true\n"
    );
    // Duplicate lines: the last one is the effective value, as everywhere else.
    fs::write(
        home.join(GRAPHICS_FILE),
        "graphicsApi:vulkan\ngraphicsApi:auto\n",
    )
    .unwrap();
    assert_eq!(switch_from_auto(&home, "dx12"), Ok(true));
    assert_eq!(
        fs::read_to_string(home.join(GRAPHICS_FILE)).unwrap(),
        "graphicsApi:dx12\n"
    );
    fs::write(
        home.join(GRAPHICS_FILE),
        "graphicsApi:auto\ngraphicsApi:vulkan\n",
    )
    .unwrap();
    assert_eq!(switch_from_auto(&home, "dx12"), Ok(false));
    assert_eq!(
        fs::read_to_string(home.join(GRAPHICS_FILE)).unwrap(),
        "graphicsApi:auto\ngraphicsApi:vulkan\n"
    );
    let _ = fs::remove_dir_all(&home);
}

/// Stop ends a starting game too, without a report: only a driver's crash switches the API.
#[test]
fn stop_is_not_a_native_crash() {
    #[cfg(windows)]
    {
        use std::os::windows::process::ExitStatusExt;
        let exit = |code: u32| native_crash_exit(std::process::ExitStatus::from_raw(code));
        assert!(exit(0xC000_0005), "access violation");
        assert!(exit(0xC000_0409), "fail fast");
        assert!(!exit(1), "Stop's TerminateProcess");
        assert!(!exit(0));
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        // Raw wait statuses: a signal number alone, or an exit code shifted by 8.
        let exit = |raw: i32| native_crash_exit(std::process::ExitStatus::from_raw(raw));
        for signal in [libc::SIGSEGV, libc::SIGABRT, libc::SIGBUS] {
            assert!(exit(signal));
            assert!(exit((128 + signal) << 8));
        }
        for signal in [libc::SIGKILL, libc::SIGTERM, libc::SIGINT] {
            assert!(!exit(signal));
            assert!(!exit((128 + signal) << 8));
        }
        assert!(exit(1 << 8), "older run holders");
        assert!(!exit(101 << 8), "Rust panic");
        assert!(!exit(2 << 8));
    }
}

/// Video Settings' Graphics API (options.txt) is the player's own choice under `graphicsApi:auto`.
#[test]
fn an_api_chosen_in_options_txt_is_not_switched() {
    let home = std::env::temp_dir().join(format!("horizon-options-api-{}", std::process::id()));
    let _ = fs::remove_dir_all(&home);
    fs::create_dir_all(&home).unwrap();
    fs::write(home.join(GRAPHICS_FILE), "graphicsApi:auto\n").unwrap();
    fs::write(
        home.join("options.txt"),
        "version:4790\npreferredGraphicsBackend:\"opengl\"\n",
    )
    .unwrap();
    assert_eq!(switch_from_auto(&home, "dx12"), Ok(false));
    assert_eq!(
        fs::read_to_string(home.join(GRAPHICS_FILE)).unwrap(),
        "graphicsApi:auto\n"
    );
    fs::write(
        home.join("options.txt"),
        "version:4790\npreferredGraphicsBackend:\"default\"\n",
    )
    .unwrap();
    assert_eq!(switch_from_auto(&home, "dx12"), Ok(true));
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn linux_opengl_start_crash_releases_deferred_vulkan_only_on_auto() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join(GRAPHICS_FILE);
    let crash = || {
        start_crash_action_with_env(
            ["Horizon renderer: GPU (Gl, IntegratedGpu)"],
            "linux",
            home.path(),
            home.path(),
            "",
            None,
            false,
        )
    };
    fs::write(
        &file,
        "graphicsApi:auto\nlostDriver:Vulkan GPU\nvsync:true\n",
    )
    .unwrap();
    assert_eq!(
        crash(),
        Some(StartCrashAction::Switched {
            crashed: "OpenGL",
            api_label: "Auto"
        })
    );
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "graphicsApi:auto\nvsync:true\n"
    );
    assert_eq!(crash(), None);
    let manual = "graphicsApi:opengl\nlostDriver:Vulkan GPU\n";
    fs::write(&file, manual).unwrap();
    assert!(matches!(crash(), Some(StartCrashAction::Manual { .. })));
    assert_eq!(fs::read_to_string(file).unwrap(), manual);
}

#[test]
fn launcher_switch_after_an_opengl_crash_replaces_the_games_api_holds() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join(GRAPHICS_FILE);
    fs::write(
        &file,
        "graphicsApi:auto\nwatchdogApi:opengl\nwatchdogDriver:Gl gpu\nlostDriver:Dx12 gpu\nsafeStart:Dx12 gpu\n",
    )
    .unwrap();
    assert_eq!(
        switch_after_start_crash(home.path(), home.path(), "dx12", "nightly-1"),
        Ok(true)
    );
    assert_eq!(
        fs::read_to_string(file).unwrap(),
        "graphicsApi:dx12\nsafeStart:Dx12 gpu\n"
    );
    assert_eq!(switch_from_auto(home.path(), "vulkan"), Ok(false));
}

/// An instance that chose its own API crashes: neither its home nor the game home switches.
#[test]
fn a_start_crash_switches_the_game_home_only_after_the_crashed_runs_own() {
    let root = std::env::temp_dir().join(format!("horizon-run-switch-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let (run, game) = (root.join("instance"), root.join("game"));
    fs::create_dir_all(&run).unwrap();
    fs::create_dir_all(&game).unwrap();
    fs::write(run.join(GRAPHICS_FILE), "graphicsApi:opengl\n").unwrap();
    fs::write(game.join(GRAPHICS_FILE), "graphicsApi:auto\n").unwrap();
    assert_eq!(
        switch_after_start_crash(&run, &game, "dx12", "nightly-1"),
        Ok(false)
    );
    assert_eq!(
        fs::read_to_string(game.join(GRAPHICS_FILE)).unwrap(),
        "graphicsApi:auto\n"
    );
    assert!(!run.join(api_fallback::FILE).exists());
    assert!(!game.join(api_fallback::FILE).exists());
    // On Auto, the run's home and the game home both switch.
    fs::write(run.join(GRAPHICS_FILE), "graphicsApi:auto\n").unwrap();
    assert_eq!(
        switch_after_start_crash(&run, &game, "dx12", "nightly-1"),
        Ok(true)
    );
    for home in [&run, &game] {
        assert_eq!(
            fs::read_to_string(home.join(GRAPHICS_FILE)).unwrap(),
            "graphicsApi:dx12\n"
        );
        // Each home that switched says so, and asks its instance's player about it.
        let switch = api_fallback::read(home).switch.unwrap();
        assert_eq!(
            (
                switch.from.as_str(),
                switch.to.as_str(),
                switch.build.as_str()
            ),
            ("auto", "dx12", "nightly-1")
        );
        assert!(api_fallback::notice(home, "windows").is_some());
    }
    // Linux's switch to OpenGL stays as it was: no record and no notice.
    for home in [&run, &game] {
        fs::write(
            home.join(GRAPHICS_FILE),
            "graphicsApi:auto
",
        )
        .unwrap();
        fs::remove_file(home.join(api_fallback::FILE)).unwrap();
    }
    assert_eq!(
        switch_after_start_crash(&run, &game, "opengl", "nightly-1"),
        Ok(true)
    );
    for home in [&run, &game] {
        assert!(!home.join(api_fallback::FILE).exists());
        assert_eq!(api_fallback::notice(home, "linux"), None);
    }
    let _ = fs::remove_dir_all(&root);
}

/// #4293: an Ivy Bridge on Linux whose Vulkan driver (Mesa's hasvk) crashes at the renderer's
/// start plays on OpenGL next time.
#[test]
fn a_vulkan_start_crash_on_linux_switches_auto_to_opengl() {
    let (api, _) = start_crash_fallback(StartCrash::Vulkan, "linux").unwrap();
    let home = std::env::temp_dir().join(format!("horizon-gl-switch-{}", std::process::id()));
    let _ = fs::remove_dir_all(&home);
    fs::create_dir_all(&home).unwrap();
    fs::write(home.join(GRAPHICS_FILE), "graphicsApi:auto\nvsync:true\n").unwrap();
    assert_eq!(switch_from_auto(&home, api), Ok(true));
    assert_eq!(
        fs::read_to_string(home.join(GRAPHICS_FILE)).unwrap(),
        "graphicsApi:opengl\nvsync:true\n"
    );
    // The next crash (OpenGL had no GPU either and Vulkan ran again) leaves it: no loop.
    assert_eq!(switch_from_auto(&home, api), Ok(false));
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn start_crash_action_guides_players_who_chose_their_own_api() {
    let root = std::env::temp_dir().join(format!("horizon-manual-crash-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let gl_log = [
        "Horizon renderer: Intel(R) HD Graphics 4000 (Gl, IntegratedGpu)",
        "Horizon renderer: creating the pipelines",
    ];
    let vk_log = [
        "Horizon renderer: Intel(R) HD Graphics 4000 (Vulkan, IntegratedGpu)",
        "Horizon renderer: creating the pipelines",
    ];

    // Manual graphicsApi:opengl keeps the setting and returns Manual guidance.
    fs::write(root.join(GRAPHICS_FILE), "graphicsApi:opengl\n").unwrap();
    assert_eq!(
        start_crash_action_with_env(gl_log, "windows", &root, &root, "", None, false),
        Some(StartCrashAction::Manual {
            crashed: "OpenGL",
            chosen: "OpenGL",
            source: ManualApiSource::HorizonGraphics,
            fallback: Some(("dx12", "DirectX 12")),
        })
    );
    assert_eq!(
        fs::read_to_string(root.join(GRAPHICS_FILE)).unwrap(),
        "graphicsApi:opengl\n"
    );

    // Chosen API differs from crashed adapter: graphicsApi:opengl on Linux, OpenGL fails cleanly,
    // fallback Vulkan crashes -> reports OpenGL as chosen, Vulkan as crashed, no OpenGL loop.
    assert_eq!(
        start_crash_action_with_env(vk_log, "linux", &root, &root, "", None, false),
        Some(StartCrashAction::Manual {
            crashed: "Vulkan",
            chosen: "OpenGL",
            source: ManualApiSource::HorizonGraphics,
            fallback: None,
        })
    );

    // Manual OpenGL on Linux guides the player to Vulkan, while Auto OpenGL stays None.
    assert_eq!(
        start_crash_action_with_env(gl_log, "linux", &root, &root, "", None, false),
        Some(StartCrashAction::Manual {
            crashed: "OpenGL",
            chosen: "OpenGL",
            source: ManualApiSource::HorizonGraphics,
            fallback: Some(("vulkan", "Vulkan")),
        })
    );

    // options.txt guidance when graphicsApi is Auto (case-insensitive) and last preferredGraphicsBackend is manual.
    fs::write(root.join(GRAPHICS_FILE), "graphicsApi:AUTO\n").unwrap();
    fs::write(
        root.join("options.txt"),
        "version:4790\npreferredGraphicsBackend:\"default\"\npreferredGraphicsBackend:\"opengl\"\n",
    )
    .unwrap();
    assert_eq!(
        start_crash_action_with_env(gl_log, "windows", &root, &root, "", None, false),
        Some(StartCrashAction::Manual {
            crashed: "OpenGL",
            chosen: "OpenGL",
            source: ManualApiSource::OptionsTxt,
            fallback: Some(("dx12", "DirectX 12")),
        })
    );
    // Last options.txt entry wins when it returns to "default".
    fs::write(
        root.join("options.txt"),
        "version:4790\npreferredGraphicsBackend:\"opengl\"\npreferredGraphicsBackend:\"default\"\n",
    )
    .unwrap();
    assert_eq!(configured_api(&root), ConfiguredApi::Auto);
    assert_eq!(
        fs::read_to_string(root.join(GRAPHICS_FILE)).unwrap(),
        "graphicsApi:AUTO\n"
    );

    // Inherited environment override (single and both variables) leaves files untouched and names them.
    fs::remove_file(root.join("options.txt")).unwrap();
    assert_eq!(
        start_crash_action_with_env(gl_log, "windows", &root, &root, "", Some("opengl"), false),
        Some(StartCrashAction::EnvOverride {
            crashed: "OpenGL",
            var_name: "HORIZON_GRAPHICS_API",
        })
    );
    assert_eq!(
        start_crash_action_with_env(gl_log, "windows", &root, &root, "", None, true),
        Some(StartCrashAction::EnvOverride {
            crashed: "OpenGL",
            var_name: "WGPU_BACKEND",
        })
    );
    assert_eq!(
        start_crash_action_with_env(gl_log, "windows", &root, &root, "", Some("vulkan"), true),
        Some(StartCrashAction::EnvOverride {
            crashed: "OpenGL",
            var_name: "WGPU_BACKEND and HORIZON_GRAPHICS_API",
        })
    );
    assert_eq!(
        fs::read_to_string(root.join(GRAPHICS_FILE)).unwrap(),
        "graphicsApi:AUTO\n"
    );

    // Auto (case-insensitive) switches to DirectX 12 on Windows and returns Switched.
    assert_eq!(
        start_crash_action_with_env(gl_log, "windows", &root, &root, "", None, false),
        Some(StartCrashAction::Switched {
            crashed: "OpenGL",
            api_label: "DirectX 12",
        })
    );
    assert_eq!(
        fs::read_to_string(root.join(GRAPHICS_FILE)).unwrap(),
        "graphicsApi:dx12\n"
    );

    // Auto OpenGL on Linux keeps one-way fallback (None).
    fs::write(root.join(GRAPHICS_FILE), "graphicsApi:auto\n").unwrap();
    assert_eq!(
        start_crash_action_with_env(gl_log, "linux", &root, &root, "", None, false),
        None
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn extra_game_arguments_split_like_a_shell() {
    assert!(split_args("").is_empty());
    assert!(split_args("   ").is_empty());
    assert_eq!(split_args("--server-thread"), ["--server-thread"]);
    assert_eq!(
        split_args("--render-distance 32 --server-thread"),
        ["--render-distance", "32", "--server-thread"]
    );
    // Quotes keep a word with spaces together; either kind works.
    assert_eq!(
        split_args("--name 'Two Words' --world \"My World\""),
        ["--name", "Two Words", "--world", "My World"]
    );
    assert_eq!(
        split_args("-javaagent:\"C:\\Program Files\\Agent\\agent.jar\" -Dfoo=\"bar baz\""),
        [
            "-javaagent:C:\\Program Files\\Agent\\agent.jar",
            "-Dfoo=bar baz"
        ]
    );
    assert_eq!(
        split_args(
            "-javaagent:C:\\Games\\agent.jar -Duser.name=O'Brien -Xmx2G -Dunc=\"\\\\server\\share\""
        ),
        [
            "-javaagent:C:\\Games\\agent.jar",
            "-Duser.name=O'Brien",
            "-Xmx2G",
            "-Dunc=\\\\server\\share",
        ]
    );
    // An empty quoted word is still a word.
    assert_eq!(split_args("--name \"\""), ["--name", ""]);
    // Unquoted backslashes stay literal; `\"` escapes inside double quotes.
    assert_eq!(split_args("\"a\\\"b\" 'c\\d'"), ["a\"b", "c\\d"]);
}

#[test]
fn the_game_arguments_setting_round_trips_and_reaches_the_command() {
    let settings = Settings::parse(r#"{"game_args":"--server-thread"}"#);
    assert_eq!(settings.game_args, "--server-thread");
    // Unset in an older settings.json: no arguments, and nothing is written for them.
    let old = Settings::parse(r#"{"installed":true}"#);
    assert_eq!(old.game_args, "");
    assert!(!serde_json::to_string(&old).unwrap().contains("game_args"));

    let mut cmd = Command::new("true");
    cmd.args(split_args("--server-thread --render-distance 40"));
    let args: Vec<_> = cmd
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert_eq!(args, ["--server-thread", "--render-distance", "40"]);
}

#[test]
fn tags_never_mix() {
    assert!(is_game_tag("v2026.10.13"));
    assert!(!is_game_tag("launcher-v0.2.0"));
    assert!(!is_game_tag("vnext"));
    assert_eq!(launcher_version("launcher-v0.2.0"), Some("0.2.0"));
    assert_eq!(launcher_version("launcher@0.2.0"), Some("0.2.0"));
    assert!(!is_game_tag("launcher@0.2.0"));
    assert!(is_game_tag("v0.2.0"));
    assert!(is_launcher_tag("launcher@0.2.0"));
    assert_eq!(launcher_version("v2026.10.13"), None);
    assert_eq!(launcher_version("launcher-vx"), None);
    let list = serde_json::json!([
        {"tag_name": "v2026.10.12", "assets": [{"name": "horizon-linux-x86_64.tar.gz", "browser_download_url": "u", "size": 1}]},
        {"tag_name": "launcher-v9.0.0", "assets": [{"name": "horizon-launcher-linux-x86_64.tar.gz", "browser_download_url": "u", "size": 1}]},
        {"tag_name": "v2026.10.13", "assets": []},
        {"tag_name": "launcher-v0.0.1", "draft": true, "assets": []},
    ]);
    let game: Vec<_> = parse_releases(&listed(&list), ASSET, is_game_tag)
        .into_iter()
        .map(|r| r.tag)
        .collect();
    assert_eq!(game, ["v2026.10.13", "v2026.10.12"]);
    let launcher: Vec<_> = parse_releases(&listed(&list), LAUNCHER_ASSET, is_launcher_tag)
        .into_iter()
        .map(|r| r.tag)
        .collect();
    assert_eq!(launcher, ["launcher-v9.0.0"]);
}

/// Rolling a release back (`gh release edit <tag> --draft`, docs/release-flow.md) makes the
/// previous one the newest again: it is what `install latest` and the update check offer.
#[test]
fn withdrawn_release_is_never_offered() {
    let asset = ASSET.unwrap_or("horizon-linux-x86_64.tar.gz");
    let list = serde_json::json!([
        {"tag_name": "v2026.10.15.1", "draft": true, "assets": [{"name": asset, "browser_download_url": "bad", "size": 1}]},
        {"tag_name": "v2026.10.15", "assets": [{"name": asset, "browser_download_url": "good", "size": 1}]},
        {"tag_name": "v2026.10.14", "assets": [{"name": asset, "browser_download_url": "old", "size": 1}]},
    ]);
    let releases = parse_releases(&listed(&list), Some(asset), is_game_tag);
    assert!(releases.iter().all(|r| r.tag != "v2026.10.15.1"));
    assert_eq!(
        latest(&releases).map(|r| r.tag.as_str()),
        Some("v2026.10.15")
    );
    let offered = |installed: &[&str]| {
        let installed: Vec<String> = installed.iter().map(|t| t.to_string()).collect();
        horizon_update(&releases, &installed).map(|r| r.tag)
    };
    assert_eq!(offered(&["v2026.10.14"]), Some("v2026.10.15".into()));
    assert_eq!(offered(&[]), Some("v2026.10.15".into()));
    // Who installed the withdrawn one is not told to "update" to an older version.
    assert_eq!(offered(&["v2026.10.15.1", "v2026.10.14"]), None);
}

#[test]
fn the_window_stays_while_playing_unless_picked() {
    assert_eq!(Settings::parse("{}").while_playing, WhilePlaying::Stay);
    let hide = Settings::parse(r#"{"while_playing": "hide", "game_args": "--x"}"#);
    assert_eq!(hide.while_playing, WhilePlaying::Hide);
    let future = Settings::parse(r#"{"while_playing": "fade", "game_args": "--x"}"#);
    assert_eq!(
        (future.while_playing, future.game_args.as_str()),
        (WhilePlaying::Stay, "--x")
    );
    assert_eq!(
        WhilePlaying::parse("Minimise"),
        Some(WhilePlaying::Minimize)
    );
    assert_eq!(WhilePlaying::parse("off"), Some(WhilePlaying::Stay));
    assert_eq!(WhilePlaying::parse("close"), None);
    for w in WhilePlaying::ALL {
        let text = serde_json::to_string(&w).unwrap();
        assert_eq!(text, format!("\"{}\"", w.name()));
    }
    let here = WhilePlaying::Hide.here();
    assert_eq!(here == WhilePlaying::Hide, cfg!(target_os = "macos"));
}

#[test]
fn the_game_architecture_defaults_to_auto_and_persists_manual_choices() {
    assert_eq!(
        Settings::parse("{}").game_architecture,
        GameArchitecture::Auto
    );
    let arm = Settings::parse(r#"{"game_architecture":"arm64","game_args":"--x"}"#);
    assert_eq!(
        (arm.game_architecture, arm.game_args.as_str()),
        (GameArchitecture::Arm64, "--x")
    );
    let saved = serde_json::to_value(&arm).unwrap();
    assert_eq!(saved["game_architecture"], "arm64");

    let unknown = Settings::parse(r#"{"game_architecture":"future","game_args":"--x"}"#);
    assert_eq!(
        (unknown.game_architecture, unknown.game_args.as_str()),
        (GameArchitecture::Auto, "--x")
    );
    assert_eq!(GameArchitecture::parse("X64"), Some(GameArchitecture::X64));
    assert_eq!(GameArchitecture::parse("other"), None);
}

#[test]
fn the_language_follows_the_system_unless_picked() {
    use crate::i18n::Language;
    assert_eq!(Settings::parse("{}").language, None);
    let fr = Settings::parse(r#"{"language": "fr"}"#);
    assert_eq!(fr.language(), Language::French);
    let future = Settings::parse(r#"{"language": "tlh", "game_args": "--x"}"#);
    assert_eq!((future.language, future.game_args.as_str()), (None, "--x"));
    let saved = serde_json::to_value(Settings::default()).unwrap();
    assert!(saved.get("language").is_none(), "unset is left out");
}

#[test]
fn glass_and_blur_default_to_the_mockups_and_stay_in_range() {
    let unset = Settings::parse("{}");
    assert_eq!((unset.glass_tint(), unset.glass_blur()), (0.06, 24.));
    let set = Settings::parse(r#"{"glass": 12, "blur": 8.5}"#);
    assert_eq!((set.glass_tint(), set.glass_blur()), (0.12, 8.5));
    let wild = Settings::parse(r#"{"glass": 90, "blur": -3}"#);
    assert_eq!((wild.glass_tint(), wild.glass_blur()), (0.16, 0.));
    // Not a number: the default, and the other settings survive.
    let wrong = Settings::parse(r#"{"glass": "frosty", "blur": null, "game_args": "--x"}"#);
    assert_eq!(
        (
            wrong.glass_tint(),
            wrong.glass_blur(),
            wrong.game_args.as_str()
        ),
        (0.06, 24., "--x")
    );
}

#[test]
fn the_accent_is_violet_unless_picked_and_an_unknown_one_keeps_the_rest() {
    use crate::themes::Accent;
    assert_eq!(Settings::parse("{}").accent, Accent::VIOLET);
    let teal =
        Settings::parse(r#"{"accent": "teal", "background": "background-0123456789ab.png"}"#);
    assert_eq!(
        (teal.accent, teal.background.as_deref()),
        (Accent::TEAL, Some("background-0123456789ab.png"))
    );
    let future = Settings::parse(r#"{"accent": "plaid", "game_args": "--x"}"#);
    assert_eq!(
        (future.accent, future.game_args.as_str()),
        (Accent::VIOLET, "--x")
    );
}

#[test]
fn an_old_appearance_moves_to_a_theme_and_an_unknown_one_keeps_the_rest() {
    assert_eq!(Settings::parse("{}").appearance, Appearance::Dark);
    assert_eq!(Settings::parse("{}").theme, None);
    // Light, alone or under a theme, opens on Taiga and keeps the rest.
    for text in [
        r#"{"appearance": "light", "game_args": "--x"}"#,
        r#"{"appearance": "light", "theme": "deep_ocean", "game_args": "--x"}"#,
    ] {
        let light = Settings::parse(text);
        assert_eq!(
            (
                light.appearance,
                light.theme.as_deref(),
                light.game_args.as_str()
            ),
            (Appearance::Dark, Some("taiga"), "--x"),
            "{text}"
        );
    }
    // Dark and the system's keep the saved theme's look.
    for appearance in ["dark", "system"] {
        let text = format!(r#"{{"appearance": "{appearance}", "theme": "nord"}}"#);
        let kept = Settings::parse(&text);
        assert_eq!(
            (kept.appearance, kept.theme.as_deref()),
            (Appearance::Dark, Some("nord"))
        );
    }
    let future = Settings::parse(r#"{"appearance": "sepia", "theme": "nord", "game_args": "--x"}"#);
    assert_eq!(
        (
            future.appearance,
            future.theme.as_deref(),
            future.game_args.as_str()
        ),
        (Appearance::Dark, Some("nord"), "--x")
    );
    // Saved back as dark, so a migrated light stays on Taiga only until the player picks.
    let text = serde_json::to_string(&Settings::parse(r#"{"appearance": "light"}"#)).unwrap();
    assert!(text.contains(r#""appearance":"dark""#), "{text}");
}

#[test]
fn the_old_update_channel_settings_are_dropped_and_the_rest_kept() {
    for old in [
        r#"{"update_channel": "alpha", "game_args": "--x", "selected": "v0.2.0"}"#,
        r#"{"update_channel": "stable", "game_args": "--x", "selected": "v0.2.0"}"#,
        r#"{"beta_builds": true, "game_args": "--x", "selected": "v0.2.0"}"#,
        r#"{"beta_builds": false, "update_channel": "nightly", "game_args": "--x", "selected": "v0.2.0"}"#,
    ] {
        let settings = Settings::parse(old);
        assert_eq!(settings.game_args, "--x", "{old}");
        assert_eq!(settings.selected.as_deref(), Some("v0.2.0"), "{old}");
        let saved = serde_json::to_value(&settings).unwrap();
        assert!(saved.get("update_channel").is_none(), "{old}");
        assert!(saved.get("beta_builds").is_none(), "{old}");
    }
}

#[test]
fn the_version_is_the_one_the_release_workflow_injects() {
    assert_eq!(version_or(Some("0.4.2")), "0.4.2");
    assert_eq!(version_or(Some("")), env!("CARGO_PKG_VERSION"));
    assert_eq!(version_or(None), env!("CARGO_PKG_VERSION"));
    assert_eq!(
        VERSION,
        option_env!("HORIZON_LAUNCHER_VERSION")
            .filter(|v| !v.is_empty())
            .unwrap_or(env!("CARGO_PKG_VERSION"))
    );
    // Self-update compares releases with that version: this launcher's own release is no update.
    let r = |tag: String| Release {
        tag,
        name: String::new(),
        body: String::new(),
        date: String::new(),
        time: String::new(),
        asset: Some(("u".into(), 1)),
        withdrawn: false,
        prerelease: false,
        nightly: None,
        minecraft: None,
    };
    assert!(launcher_update(&[r(own_tag())]).is_none());
    assert_eq!(launcher_version(&own_tag()), Some(VERSION));
    assert_eq!(
        parse_version_output(&format!("horizon-launcher {VERSION}\n")),
        Some(VERSION)
    );
}

#[test]
fn an_older_nightly_installs_as_a_rollback_with_a_warning() {
    let nightly = |tag: &str| Release {
        tag: tag.into(),
        name: String::new(),
        body: String::new(),
        date: String::new(),
        time: String::new(),
        asset: Some(("u".into(), 1)),
        withdrawn: false,
        prerelease: false,
        nightly: Some("nightly".into()),
        minecraft: None,
    };
    let installed = [
        "v0.2.81".to_owned(),
        "nightly-2026-10-28-0c02067".to_owned(),
    ];
    let warning =
        nightly_downgrade(&nightly("nightly-2026-10-21-aaaaaaa"), &[], &installed).unwrap();
    assert!(
        warning.contains("older than nightly-2026-10-28-0c02067"),
        "{warning}"
    );
    assert!(nightly_downgrade(&nightly("nightly-2026-10-29-bbbbbbb"), &[], &installed).is_none());
    assert!(nightly_downgrade(&nightly("nightly-2026-10-28-0c02067"), &[], &installed).is_none());
    // No Nightly installed, or a release: nothing to warn about.
    assert!(
        nightly_downgrade(&nightly("nightly-2026-10-21-aaaaaaa"), &[], &installed[..1]).is_none()
    );
    let mut release = nightly("v0.2.80");
    release.nightly = None;
    assert!(nightly_downgrade(&release, &[], &installed).is_none());
}

#[test]
fn a_launcher_knows_which_line_it_was_released_on() {
    // launcher.yml gives the tag; before it did, a release had only its `launcher-v` version.
    assert_eq!(
        own_tag_of(Some("launcher@0.2.3"), Some("0.2.3")),
        "launcher@0.2.3"
    );
    assert_eq!(
        own_tag_of(Some("launcher-v0.17.0"), Some("0.17.0")),
        "launcher-v0.17.0"
    );
    assert_eq!(own_tag_of(None, Some("0.16.0")), "launcher-v0.16.0");
    assert_eq!(own_tag_of(Some(""), Some("0.16.0")), "launcher-v0.16.0");
    // A build from source is on the 0.2 line.
    assert_eq!(
        own_tag_of(None, None),
        format!("launcher@{}", env!("CARGO_PKG_VERSION"))
    );
}

/// The update path to 0.2 (docs/versioning.md): launchers from before it take the last
/// `launcher-v` release, which takes every `launcher@` one.
#[test]
fn launchers_from_before_0_2_update_to_it() {
    let r = |tag: &str| Release {
        tag: tag.into(),
        name: String::new(),
        body: String::new(),
        date: String::new(),
        time: String::new(),
        asset: Some(("u".into(), 1)),
        withdrawn: false,
        prerelease: false,
        nightly: None,
        minecraft: None,
    };
    let mut list = vec![
        r("launcher-v0.16.0"),
        r("launcher@0.2.0"),
        r("launcher-v0.17.0"),
        r("launcher@0.2.1"),
    ];
    list.sort_by(|a, b| compare_versions(&b.tag, &a.tag));
    let tags: Vec<_> = list.iter().map(|r| r.tag.as_str()).collect();
    assert_eq!(
        tags,
        [
            "launcher@0.2.1",
            "launcher@0.2.0",
            "launcher-v0.17.0",
            "launcher-v0.16.0"
        ]
    );
    let offered = |own: &str| launcher_update_from(&list, own).map(|r| r.tag);
    assert_eq!(offered("launcher-v0.16.0"), Some("launcher@0.2.1".into()));
    assert_eq!(offered("launcher-v0.17.0"), Some("launcher@0.2.1".into()));
    assert_eq!(offered("launcher@0.2.0"), Some("launcher@0.2.1".into()));
    assert_eq!(offered("launcher@0.2.1"), None);
    assert_eq!(offered("launcher@0.3.0-rc.1"), None);
    // The old launchers' own check only sees `launcher-v` tags: 0.17.0 is their way over.
    let old_scheme: Vec<_> = list
        .iter()
        .filter(|r| r.tag.starts_with(OLD_LAUNCHER_TAG_PREFIX))
        .cloned()
        .collect();
    assert_eq!(
        launcher_update_from(&old_scheme, "launcher-v0.16.0").map(|r| r.tag),
        Some("launcher-v0.17.0".into())
    );
}

/// A launcher in an AppImage updates with the AppImage's own file: the `.tar.gz` binary would
/// be written inside the AppImage's read-only mount.
#[test]
fn an_appimage_updates_with_the_appimage() {
    assert_eq!(launcher_asset_running_from(false), LAUNCHER_ASSET);
    assert_eq!(launcher_asset_running_from(true), LAUNCHER_APPIMAGE_ASSET);
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    assert_eq!(
        launcher_asset_running_from(true),
        Some("horizon-launcher-linux-x86_64.AppImage")
    );
}

/// A program opened inside a `.zip` runs from the temporary folder, under a name that depends on
/// the tool, and is deleted later: an update written there is lost, so such a copy is told to
/// download the launcher again (#9287). A folder of the same look elsewhere is a real install.
#[test]
fn a_launcher_run_from_the_temp_folder_is_a_temporary_copy() {
    let temp = Path::new("/tmp/t");
    let inside = |dir: &str| in_temp_folder(Path::new(dir), temp);
    assert!(inside("/tmp/t"));
    assert!(inside(
        "/tmp/t/Temp12_horizon-launcher-windows-x64.zip/inner"
    ));
    assert!(inside("/tmp/t/7zO8A1B2C3D"));
    assert!(!inside("/tmp/tools"));
    assert!(!inside("/home/me/Temp1_horizon.zip"));
}

/// The same folder spelled two ways, as %TEMP% and the launcher's own path can be on an account
/// with a short name: `temp_dir()` as the system gives it against its resolved form, and a
/// spelling through `..`, which a literal comparison misses on every system.
#[test]
fn the_temp_folder_is_recognized_however_it_is_spelled() {
    let root = scratch("temp-spelling");
    let temp = root.join("temp");
    let app = temp.join("Temp1_horizon.zip");
    let outside = root.join("installed");
    fs::create_dir_all(&app).unwrap();
    fs::create_dir_all(&outside).unwrap();

    assert!(in_temp_folder(
        &app,
        &root.join("installed").join("..").join("temp")
    ));
    assert!(!in_temp_folder(&outside, &temp));

    let system = std::env::temp_dir();
    let long = system.canonicalize().unwrap();
    let copy = long.join(format!("horizon-temp-copy-{}", std::process::id()));
    fs::create_dir_all(&copy).unwrap();
    let found = in_temp_folder(&copy, &system);
    let _ = fs::remove_dir_all(&copy);
    assert!(found);
    let _ = fs::remove_dir_all(root);
}

/// A fresh folder for one test, under the temporary folder.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("horizon-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn stage_named(work: &Path, pid: u32) -> PathBuf {
    let stage = work.join(format!("{pid}-0123456789abcdef0123456789abcdef"));
    fs::create_dir_all(&stage).unwrap();
    fs::write(stage.join("download.zip"), b"archive").unwrap();
    stage
}

/// A crashed launcher's stage goes, and nothing another process may still use does: a live
/// process's however old, a recent one whose process has gone, and one handed to an installer
/// after sitting in a long-lived window, though its folder is old.
#[test]
fn only_abandoned_stages_are_cleaned_up() {
    let work = scratch("stage-cleanup");
    let live = stage_named(&work, 100);
    let crashed = stage_named(&work, 200);
    let handed_over = stage_named(&work, 300);
    let old_launcher_file = work.join("download");
    fs::write(&old_launcher_file, b"partial").unwrap();
    let is_alive = |pid: u32| pid == 100;
    let later = std::time::SystemTime::now() + 2 * STAGE_GRACE;
    let marker = fs::File::create(handed_over.join(HANDED_OVER)).unwrap();
    marker.set_modified(later).unwrap();
    drop(marker);

    remove_abandoned_stages(&work, std::time::SystemTime::now(), is_alive);
    assert!(
        crashed.exists(),
        "gone only just now: its installer may be working"
    );

    remove_abandoned_stages(&work, later, is_alive);
    assert_eq!(fs::read(live.join("download.zip")).unwrap(), b"archive");
    assert!(handed_over.join("download.zip").exists());
    assert!(!crashed.exists());
    assert!(!old_launcher_file.exists());
    let _ = fs::remove_dir_all(work);
}

/// Each stage is its own folder, and removing one leaves another process's as it was. Only a
/// path inside a stage folder removes anything.
#[test]
fn removing_a_stage_leaves_the_others_alone() {
    let work = scratch("stage-remove");
    let mine = new_stage_folder(&work).unwrap();
    let theirs = new_stage_folder(&work).unwrap();
    assert_ne!(mine, theirs);
    fs::write(theirs.join("download.zip"), b"their download").unwrap();
    fs::write(mine.join("download.zip"), b"mine").unwrap();

    remove_stage(&work, &work.join("unpacked").join("horizon-launcher"));
    remove_stage(&work, &mine.join("..").join("horizon-launcher"));
    remove_stage(&work, &work);
    assert!(mine.exists() && theirs.exists());

    remove_stage(&work, &mine.join("download.zip"));
    assert!(!mine.exists());
    assert_eq!(
        fs::read(theirs.join("download.zip")).unwrap(),
        b"their download"
    );
    let _ = fs::remove_dir_all(work);
}

/// A download that doesn't match keeps nothing, not even a temporary file, and doesn't touch a
/// finished file already there. One that matches appears under its name only.
#[test]
fn a_download_takes_its_name_only_after_the_hash_check() {
    let dir = scratch("save-checked");
    let to = dir.join("download.zip");
    let bytes: &[u8] = b"the launcher";
    let right = horizon_release_sign::sha256_hex(bytes);
    let wrong = horizon_release_sign::sha256_hex(b"something else");
    fs::write(&to, b"finished earlier").unwrap();

    assert!(save_checked_until(bytes, 0, "asset", &wrong, &to, &|_: f32| {}, &|| Ok(())).is_err());
    assert_eq!(fs::read(&to).unwrap(), b"finished earlier");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);

    save_checked_until(bytes, 0, "asset", &right, &to, &|_: f32| {}, &|| Ok(())).unwrap();
    assert_eq!(fs::read(&to).unwrap(), bytes);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    let _ = fs::remove_dir_all(dir);
}

/// A stopped download reads nothing after the stop, ends with the stop's words and keeps
/// no temporary file (#19300).
#[test]
fn a_stopped_download_reads_no_further_and_keeps_nothing() {
    struct Endless<'a>(&'a std::cell::Cell<u32>);
    impl Read for Endless<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.0.set(self.0.get() + 1);
            buf.fill(7);
            Ok(buf.len())
        }
    }
    let dir = scratch("save-stopped");
    let to = dir.join("download.zip");
    let reads = std::cell::Cell::new(0);
    let stop = || match reads.get() >= 3 {
        true => Err("stopped".to_string()),
        false => Ok(()),
    };
    let result = save_checked_until(
        Endless(&reads),
        1 << 30,
        "asset",
        &horizon_release_sign::sha256_hex(b""),
        &to,
        &|_: f32| {},
        &stop,
    );
    assert_eq!(result.unwrap_err(), "stopped");
    assert_eq!(reads.get(), 3);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_process_that_has_exited_is_not_alive() {
    assert!(process_alive(std::process::id()));
    // The test binary itself, which exits at once on an option it doesn't know.
    let mut child = Command::new(std::env::current_exe().unwrap())
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let pid = child.id();
    child.wait().unwrap();
    drop(child);
    assert!(!process_alive(pid));
}

/// A launcher whose folder takes no new file (a disk image, macOS's translocated copy of an
/// app it was not moved from) can't put the new one in place.
#[cfg(unix)]
#[test]
fn a_read_only_folder_takes_no_update() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("horizon-read-only-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    assert!(writable(&dir));
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
    // root writes anywhere.
    if unsafe { libc::geteuid() } != 0 {
        assert!(!writable(&dir));
    }
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        fs::read_dir(&dir).unwrap().count(),
        0,
        "the probe is removed"
    );
    fs::remove_dir_all(&dir).unwrap();
}

/// `$APPIMAGE` names the file the runtime mounted; a path that is not there (moved or deleted
/// since the launcher started) is no AppImage, and the launcher updates its own binary again.
/// Nor is one inherited from another AppImage's program: the binary has to run from `$APPDIR`.
// AppImages are Linux's, and the paths below are absolute only on Unix.
#[cfg(unix)]
#[test]
fn only_an_appimage_file_counts() {
    let mount = OsStr::new("/tmp/.mount_Horizon123");
    let exe = Path::new("/tmp/.mount_Horizon123/usr/bin/horizon-launcher");
    assert_eq!(appimage_path_in(None, Some(mount), exe), None);
    assert_eq!(
        appimage_path_in(Some(OsStr::new("Horizon.AppImage")), Some(mount), exe),
        None,
        "a relative path is no $APPIMAGE"
    );
    assert_eq!(
        appimage_path_in(
            Some(OsStr::new("/nonexistent/Horizon.AppImage")),
            Some(mount),
            exe
        ),
        None
    );
    let file = std::env::temp_dir().join(format!("horizon-appimage-{}", std::process::id()));
    std::fs::write(&file, b"#!AppImage").unwrap();
    assert_eq!(
        appimage_path_in(Some(file.as_os_str()), Some(mount), exe),
        Some(file.clone())
    );
    // Inherited from another AppImage: this launcher is installed elsewhere.
    let elsewhere = Path::new("/home/a/.local/bin/horizon-launcher");
    assert_eq!(
        appimage_path_in(Some(file.as_os_str()), Some(mount), elsewhere),
        None
    );
    assert_eq!(appimage_path_in(Some(file.as_os_str()), None, exe), None);
    let _ = std::fs::remove_file(&file);
}

#[test]
fn game_0_2_follows_every_date_release() {
    assert_eq!(compare_versions("v0.2.0", "v2026.10.19.15"), Greater);
    assert_eq!(compare_versions("v0.2.0", "v2026.10.21"), Greater);
    assert_eq!(compare_versions("v2099.12.31.9", "v0.2.0"), Less);
    assert_eq!(compare_versions("v0.2.1", "v0.2.0"), Greater);
    assert_eq!(compare_versions("v0.2.10", "v0.2.9"), Greater);
    assert_eq!(compare_versions("v0.3.0", "v0.2.57"), Greater);
    assert_eq!(compare_versions("v0.2.0", "v0.2.0"), Equal);
    // Pre-releases come before their release and after the one before.
    assert_eq!(compare_versions("v0.3.0-rc.1", "v0.3.0"), Less);
    assert_eq!(compare_versions("v0.3.0-rc.1", "v0.2.9"), Greater);
    assert_eq!(compare_versions("v0.3.0-beta.11", "v0.3.0-beta.2"), Greater);
    assert_eq!(compare_versions("v0.3.0-rc.1", "v0.3.0-beta.9"), Greater);
    assert_eq!(compare_versions("v0.3.0-beta.1", "v0.3.0-beta"), Greater);
    assert_eq!(compare_versions("v0.3.0-alpha", "v0.3.0-1"), Greater);
    assert_eq!(compare_versions("v0.2.1-beta.1", "v2026.10.21"), Greater);
    // Launcher and game tags of 0.2 compare alike; old launcher tags stay below.
    assert_eq!(
        compare_versions("launcher@0.2.0", "launcher-v0.16.0"),
        Greater
    );
    assert_eq!(compare_versions("launcher@0.2.0", "v0.2.0"), Equal);

    let mut sorted = vec![
        "v2026.10.19.15".to_string(),
        "v0.2.1".into(),
        "v0.2.0".into(),
        "v2026.10.21".into(),
    ];
    sorted.sort_by(|a, b| compare_versions(b, a));
    assert_eq!(
        sorted,
        ["v0.2.1", "v0.2.0", "v2026.10.21", "v2026.10.19.15"]
    );
}

#[test]
fn versions_compare_by_number() {
    assert_eq!(compare_versions("v2026.10.13", "v2026.10.12"), Greater);
    assert_eq!(compare_versions("v2026.9.30", "v2026.10.1"), Less);
    assert_eq!(compare_versions("v2026.10.13.1", "v2026.10.13"), Greater);
    assert_eq!(compare_versions("0.10.0", "0.9.9"), Greater);
    assert_eq!(compare_versions("launcher-v1.2", "1.2.0"), Equal);
    assert_eq!(compare_versions("1.0.0-rc1", "1.0.0"), Equal);
}

#[test]
fn updates() {
    let r = |tag: &str| Release {
        tag: tag.into(),
        name: String::new(),
        body: String::new(),
        date: String::new(),
        time: String::new(),
        asset: Some(("u".into(), 1)),
        withdrawn: false,
        prerelease: false,
        nightly: None,
        minecraft: None,
    };
    let releases = [r("v2026.10.13"), r("v2026.10.12")];
    assert_eq!(
        horizon_update(&releases, &["v2026.10.12".into()]).map(|r| r.tag),
        Some("v2026.10.13".into())
    );
    assert!(horizon_update(&releases, &["v2026.10.13".into()]).is_none());
    assert!(launcher_update(&[r("launcher-v0.0.1")]).is_none());
    assert!(launcher_update(&[r("launcher@99.0.0")]).is_some());
    assert!(launcher_update_from(&[r("launcher-v99.0.0")], "launcher-v0.16.0").is_some());
    let installed = ["v2026.10.12".to_string(), "v2026.10.1".to_string()];
    assert!(select_after_update(Some("v2026.10.12"), &installed));
    assert!(!select_after_update(Some("v2026.10.1"), &installed));
    assert!(select_after_update(None, &installed));
    // A Nightly follows updates only from the newest one: an older pick is a rollback.
    let nightlies = [
        "nightly-2026-11-11-bbbbbbb".to_string(),
        "nightly-2026-11-10-aaaaaaa".to_string(),
    ];
    assert!(select_after_update(
        Some("nightly-2026-11-11-bbbbbbb"),
        &nightlies
    ));
    assert!(!select_after_update(
        Some("nightly-2026-11-10-aaaaaaa"),
        &nightlies
    ));
    assert!(!select_after_update(Some("developer-abc"), &[]));
    assert!(!select_after_update(Some("developer-abc"), &installed));
    assert!(!select_after_update(
        Some("imported-2026-11-01-abcdef0"),
        &["imported-2026-11-01-abcdef0".to_string()]
    ));
}

#[test]
fn an_instance_install_of_a_newer_nightly_moves_a_following_selection_not_a_pick() {
    let (n18, n19, n20) = (
        "nightly-2026-11-18-dd67b76",
        "nightly-2026-11-19-f00125f",
        "nightly-2026-11-20-0a875da",
    );
    let list = |tags: &[&str]| tags.iter().map(|t| t.to_string()).collect::<Vec<_>>();
    let pinned = |nightly| InstallCause {
        update: false,
        instance: Some(nightly),
    };
    let update = InstallCause {
        update: true,
        instance: None,
    };
    // A follower on n18; an instance pinned to n19 on Nightly installs it: the selection
    // follows, and the next update moves it on again.
    let (before, now) = (list(&[n18]), list(&[n19, n18]));
    assert_eq!(
        selection_after_install(Some(n18), Some(n18), n19, &before, &now, pinned(true)),
        Some(true)
    );
    let (before, now) = (list(&[n19, n18]), list(&[n20, n19, n18]));
    assert_eq!(
        selection_after_install(Some(n19), Some(n19), n20, &before, &now, update),
        Some(true)
    );
    // Use on the older n18 over n19: neither an instance's n20 nor the update moves it.
    assert_eq!(
        selection_after_install(Some(n18), Some(n19), n20, &before, &now, pinned(true)),
        None
    );
    assert_eq!(
        selection_after_install(Some(n18), Some(n19), n20, &before, &now, update),
        None
    );
    // n19 installed by hand while it was the newest (or a settings file from before
    // `following`): a pick, which an instance's n20 leaves. An update still moves it, as
    // before, and from then on it follows.
    assert_eq!(
        selection_after_install(Some(n19), None, n20, &before, &now, pinned(true)),
        None
    );
    assert_eq!(
        selection_after_install(Some(n19), None, n20, &before, &now, update),
        Some(true)
    );
    // Use on the newest, the way back the picker names: the next update follows on.
    assert_eq!(
        selection_after_install(Some(n19), Some(n18), n20, &before, &now, update),
        Some(true)
    );
    // An instance download without a matching pin leaves an existing selection alone.
    assert_eq!(
        selection_after_install(Some(n19), Some(n19), n20, &before, &now, pinned(false)),
        None
    );
    // An older build for an instance never moves the selection back.
    let (before, now) = (list(&[n20, n19]), list(&[n20, n19, n18]));
    assert_eq!(
        selection_after_install(Some(n20), Some(n20), n18, &before, &now, pinned(true)),
        None
    );
    // Installed by hand: selected as a pick, never followed.
    let by_hand = InstallCause {
        update: false,
        instance: None,
    };
    assert_eq!(
        selection_after_install(Some(n20), Some(n20), n18, &before, &now, by_hand),
        Some(false)
    );
    // A launcher without a selection takes what an instance installed, as before.
    assert_eq!(
        selection_after_install(None, None, n18, &[], &list(&[n18]), pinned(false)),
        Some(true)
    );
}

#[test]
fn an_older_launchers_selection_changed_during_a_download_stays() {
    let (n17, n18, n19) = (
        "nightly-2026-11-17-1234567",
        "nightly-2026-11-18-dd67b76",
        "nightly-2026-11-19-f00125f",
    );
    // The window saw a follower on n18. While n19 downloaded for a pinned instance, an older
    // launcher saved n17 in the compatibility fields.
    let window = Settings {
        selected: Some(n18.into()),
        following: Some(n18.into()),
        ..Settings::default()
    };
    let mut saved = Settings::parse(&serde_json::to_string(&window).unwrap());
    saved.selected = Some(n17.into());
    let mut window = window;
    window.selection_from(&saved);
    let installed = [n19.to_string(), n18.to_string(), n17.to_string()];
    let cause = InstallCause {
        update: false,
        instance: Some(true),
    };
    assert_eq!(
        selection_after_install(
            window.selected.as_deref(),
            window.following.as_deref(),
            n19,
            &installed[1..],
            &installed,
            cause
        ),
        None
    );
    assert_eq!(window.selected.as_deref(), Some(n17));
}

#[test]
fn a_legacy_follower_on_the_newest_follows_an_instance_install() {
    let (n19, n20) = ("nightly-2026-11-19-f00125f", "nightly-2026-11-20-0a875da");
    let n18 = "nightly-2026-11-18-dd67b76";
    // A settings file from before `following`, on the newest installed Nightly.
    let legacy = format!(r#"{{"selected": "{n19}"}}"#);
    let mut settings = Settings::parse(&legacy);
    settings.adopt_legacy_selection(&[n19.into(), n18.into()]);
    assert_eq!(settings.following.as_deref(), Some(n19));
    // n20 installed for a pinned instance before the next update: the selection follows.
    let now = [n20, n19, n18].map(String::from);
    let pinned = InstallCause {
        update: false,
        instance: Some(true),
    };
    let after = |s: &Settings| {
        selection_after_install(
            s.selected.as_deref(),
            s.following.as_deref(),
            n20,
            &now[1..],
            &now,
            pinned,
        )
    };
    assert_eq!(after(&settings), Some(true));
    // On an older one, it stays a pick.
    let mut older = Settings::parse(&format!(r#"{{"selected": "{n18}"}}"#));
    older.adopt_legacy_selection(&[n19.into(), n18.into()]);
    assert_eq!(older.following, None);
    assert_eq!(after(&older), None);
    // An explicit null distinguishes a legacy pick from a file from before `following`.
    let text = serde_json::to_string(&older).unwrap();
    assert!(text.contains(r#""following":null"#), "{text}");
}

#[test]
fn a_legacy_selection_is_judged_at_install_completion_against_the_list_before_it() {
    let (n18, n19, n20) = (
        "nightly-2026-11-18-dd67b76",
        "nightly-2026-11-19-f00125f",
        "nightly-2026-11-20-0a875da",
    );
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    let before = [n19, n18].map(String::from);
    let now = [n20, n19, n18].map(String::from);
    let unpinned = InstallCause {
        update: false,
        instance: Some(false),
    };
    // A file from before `following` on f00125f, the newest; an unpinned instance installs
    // 0a875da and its completion reads the file. The selection stays and follows, and the
    // completion's save writes that.
    fs::write(&file, format!(r#"{{"selected": "{n19}"}}"#)).unwrap();
    let mut settings = Settings::load_for_install_from(&file, &before);
    assert!(!settings.apply_install(n20, &before, &now, unpinned));
    assert_eq!(settings.selected.as_deref(), Some(n19));
    assert_eq!(settings.following.as_deref(), Some(n19));
    let saved = serde_json::to_string(&settings).unwrap();
    assert!(
        saved.contains(&format!(r#""following":"{n19}""#)),
        "{saved}"
    );
    // The next update moves it on.
    let next = "nightly-2026-11-21-1111111";
    let later = [next, n20, n19, n18].map(String::from);
    let update = InstallCause {
        update: true,
        instance: None,
    };
    let mut reloaded = Settings::parse(&saved);
    assert!(reloaded.apply_install(next, &now, &later, update));
    assert_eq!(reloaded.following.as_deref(), Some(next));
    // A legacy pick of an older build stays a pick through the same completion.
    fs::write(&file, format!(r#"{{"selected": "{n18}"}}"#)).unwrap();
    let mut picked = Settings::load_for_install_from(&file, &before);
    assert!(!picked.apply_install(n20, &before, &now, unpinned));
    assert_eq!(
        (picked.selected.as_deref(), picked.following.as_deref()),
        (Some(n18), None)
    );
    assert!(serde_json::to_string(&picked)
        .unwrap()
        .contains(r#""following":null"#));
}

#[test]
fn loading_a_legacy_settings_file_never_writes_it() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    let text = r#"{"selected": "nightly-2026-11-19-f00125f", "a_newer_key": 1}"#;
    fs::write(&file, text).unwrap();
    let modified = fs::metadata(&file).unwrap().modified().unwrap();
    let _ = Settings::load_from(&file);
    let _ = Settings::load_for_install_from(&file, &[]);
    assert_eq!(fs::read_to_string(&file).unwrap(), text);
    assert_eq!(fs::metadata(&file).unwrap().modified().unwrap(), modified);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn a_removed_selection_moves_to_the_newest_left_which_follows() {
    let left = ["v0.2.49".to_string(), "v0.2.48".to_string()];
    let mut kept = Settings {
        selected: Some("v0.2.48".into()),
        ..Settings::default()
    };
    kept.keep_installed_selection(&left);
    assert_eq!(
        (kept.selected.as_deref(), kept.following.as_deref()),
        (Some("v0.2.48"), None)
    );
    let mut gone = Settings {
        selected: Some("v0.2.47".into()),
        ..Settings::default()
    };
    gone.keep_installed_selection(&left);
    assert_eq!(
        (gone.selected.as_deref(), gone.following.as_deref()),
        (Some("v0.2.49"), Some("v0.2.49"))
    );
    let mut none = Settings::default();
    none.keep_installed_selection(&left);
    assert_eq!(none.selected.as_deref(), Some("v0.2.49"));
    let mut empty = Settings {
        selected: Some("v0.2.47".into()),
        ..Settings::default()
    };
    empty.keep_installed_selection(&[]);
    assert_eq!((empty.selected, empty.following), (None, None));
}

#[test]
fn nightlies_of_one_day_are_ordered_by_when_they_came_out() {
    let (a, b, c) = (
        "nightly-2026-11-19-5ef7734",
        "nightly-2026-11-19-f00125f",
        "nightly-2026-11-20-0a875da",
    );
    let published = |t: &str| {
        match t {
            "nightly-2026-11-19-5ef7734" => Some("2026-11-20 02:32"),
            "nightly-2026-11-19-f00125f" => Some("2026-11-19 15:33"),
            "nightly-2026-11-20-0a875da" => Some("2026-11-20 11:18"),
            _ => None,
        }
        .map(str::to_owned)
    };
    for listing in [[a, b, c], [b, a, c], [c, b, a]] {
        let mut tags: Vec<String> = listing.iter().map(|t| t.to_string()).collect();
        assert!(newest_first(&mut tags, published));
        assert_eq!(tags, [c, a, b]);
    }
    // Not known yet: still one order whatever the folder listing, and said so.
    for listing in [[a, b], [b, a]] {
        let mut tags: Vec<String> = listing.iter().map(|t| t.to_string()).collect();
        assert!(!newest_first(&mut tags, |_| None));
        assert_eq!(tags, [b, a]);
    }
}

#[test]
fn game_releases_require_safe_install_names_and_valid_nightly_dates() {
    let list = serde_json::json!([
        {"tag_name":"nightly","name":"Nightly 2026-02-30 · abc","assets":[]},
        {"tag_name":"v1./bad","assets":[]},
        {"tag_name":"v1.2","assets":[]}
    ]);
    let releases = game_releases_with(&listed(&list), None, None);
    assert_eq!(releases.len(), 1);
    assert_eq!(releases[0].tag, "v1.2");
}

/// The Nightly is the only build Horizon ships (docs/release-flow.md): every launcher takes the
/// current one as its update, over every release; the last week's are listed, never offered.
#[test]
fn every_launcher_updates_to_the_current_nightly() {
    let asset = ASSET.unwrap_or("horizon-linux-x86_64.tar.gz");
    let build =
        |url: &str| serde_json::json!([{"name": asset, "browser_download_url": url, "size": 1}]);
    let list = serde_json::json!([
        {"tag_name": "nightly-2026-10-28-9b772b2", "name": "Nightly 2026-10-28 · 9b772b2", "prerelease": true,
         "published_at": "2026-10-28T09:58:01Z", "assets": build("n")},
        {"tag_name": "launcher@0.2.21", "assets": []},
        {"tag_name": "v0.2.95", "assets": build("r")},
        {"tag_name": "nightly-2026-10-28-83f15fa", "name": "Nightly 2026-10-28 · 83f15fa", "prerelease": true,
         "published_at": "2026-10-28T07:54:57Z", "assets": build("d")},
        {"tag_name": "nightly-2026-10-27-7954902", "name": "Nightly 2026-10-27 · 7954902", "prerelease": true,
         "published_at": "2026-10-28T00:15:40Z", "assets": build("e")},
    ]);
    let releases = game_releases(&listed(&list));
    let listed: Vec<_> = releases
        .iter()
        .map(|r| (r.tag.as_str(), r.nightly.as_deref(), r.prerelease))
        .collect();
    assert_eq!(
        listed,
        [
            (
                "nightly-2026-10-28-9b772b2",
                Some("nightly-2026-10-28-9b772b2"),
                false
            ),
            (
                "nightly-2026-10-28-83f15fa",
                Some("nightly-2026-10-28-83f15fa"),
                true
            ),
            (
                "nightly-2026-10-27-7954902",
                Some("nightly-2026-10-27-7954902"),
                true
            ),
            ("v0.2.95", None, false),
        ]
    );
    let offered = |installed: &[&str]| {
        let installed: Vec<String> = installed.iter().map(|t| t.to_string()).collect();
        horizon_update(&releases, &installed).map(|r| r.tag)
    };
    let current = Some("nightly-2026-10-28-9b772b2".to_string());
    // A player of the release channel, a new player, one on an older Nightly of the same day.
    assert_eq!(offered(&["v0.2.95", "v0.2.94"]), current);
    assert_eq!(offered(&[]), current);
    assert_eq!(offered(&["nightly-2026-10-28-83f15fa", "v0.2.95"]), current);
    assert_eq!(offered(&["nightly-2026-10-28-9b772b2"]), None);
    // Nightlies come after every release in every list.
    assert!(compare_versions("nightly-2026-10-27-7954902", "v0.2.95").is_gt());
    assert!(compare_versions("nightly-2026-10-28-9b772b2", "nightly-2026-10-27-7954902").is_gt());
}

/// Players move to the Nightly at their next check: whoever was on the newest release, on a
/// Nightly, or on nothing. A release picked by hand stays picked.
#[test]
fn players_of_the_newest_release_move_to_the_nightly() {
    let installed = [
        "nightly-2026-10-27-7954902".to_string(),
        "v0.2.95".into(),
        "v0.2.90".into(),
    ];
    assert!(select_after_update(Some("v0.2.95"), &installed));
    assert!(select_after_update(
        Some("nightly-2026-10-27-7954902"),
        &installed
    ));
    assert!(select_after_update(None, &installed));
    assert!(!select_after_update(Some("v0.2.90"), &installed));
    assert!(select_after_update(
        Some("v0.2.95"),
        &["v0.2.95".to_string()]
    ));
}

#[test]
fn new_versions_install_automatically_unless_turned_off() {
    // No settings file, an old one that never mentioned it, and 0.1.1's default `false`.
    assert!(Settings::parse("").auto_install());
    assert!(Settings::parse("{}").auto_install());
    assert!(
        Settings::parse(r#"{"selected": "v2026.10.13", "auto_install": false}"#).auto_install()
    );
    assert!(Settings::parse(r#"{"install_new_versions": true}"#).auto_install());
    assert!(!Settings::parse(r#"{"install_new_versions": false}"#).auto_install());
    // Saving after the player turned it off keeps it off.
    let off = Settings {
        install_new_versions: Some(false),
        ..Settings::default()
    };
    assert!(!Settings::parse(&serde_json::to_string(&off).unwrap()).auto_install());
    // The selection rule is unchanged: the new version is selected only from the newest.
    let installed = ["v2026.10.12".to_string(), "v2026.10.1".to_string()];
    assert!(select_after_update(Some("v2026.10.12"), &installed));
    assert!(!select_after_update(Some("v2026.10.1"), &installed));
}

/// A launcher on `0.2.80-rc.1` updates to `0.2.80`: the installer doesn't take the
/// prerelease in place for the release (it restarted the same prerelease forever), and the
/// update check and the download agree.
#[test]
fn a_prerelease_launcher_is_below_its_release_everywhere() {
    assert!(!already_in_place(Some("0.2.80-rc.1"), "launcher@0.2.80"));
    assert!(already_in_place(Some("0.2.80"), "launcher@0.2.80"));
    assert!(already_in_place(Some("0.2.81"), "launcher@0.2.80"));
    assert!(compare_launcher_versions("0.2.80-rc.1", "launcher@0.2.80").is_lt());
    let release = Release {
        tag: "launcher@0.2.80".into(),
        name: String::new(),
        body: String::new(),
        date: String::new(),
        time: String::new(),
        asset: Some(("u".into(), 1)),
        withdrawn: false,
        prerelease: false,
        nightly: None,
        minecraft: None,
    };
    assert!(launcher_update_from(std::slice::from_ref(&release), "launcher@0.2.80-rc.1").is_some());
    assert!(launcher_update_from(&[release], "launcher@0.2.80").is_none());
}

/// The restart when the new launcher is already in place carries the minimum's mark too.
#[test]
fn a_restart_for_the_minimum_is_marked() {
    let marked = |cmd: &Command| {
        cmd.get_envs().any(|(key, value)| {
            key == crate::update_handoff::MIN_RESTARTED_ENV && value == Some("1".as_ref())
        })
    };
    let command =
        |for_minimum| restart_command(Path::new("l"), ["play"].map(Into::into), for_minimum);
    assert!(marked(&command(true)));
    assert!(!marked(&command(false)));
}

/// What an update does: the running file moves aside and a new one takes its path.
#[cfg(unix)]
#[test]
fn a_launcher_replaced_while_it_runs_is_noticed() {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("horizon-launcher");
    fs::write(&exe, "old").unwrap();
    let started = file_id(&exe);
    assert!(!replaced(&exe, started), "the same file");
    fs::rename(&exe, dir.path().join("old")).unwrap();
    assert!(!replaced(&exe, started), "nothing there to restart into");
    fs::write(&exe, "new").unwrap();
    assert!(replaced(&exe, started));
}

/// The restart after an update never passes on the handoff's variables this launcher was given.
#[test]
fn a_restart_drops_the_handoff_variables() {
    let cmd = restart_command(Path::new("l"), ["play"].map(Into::into), false);
    for name in [
        "HORIZON_LAUNCHER_UPDATE_TARGET",
        "HORIZON_LAUNCHER_UPDATE_SHA256",
    ] {
        assert!(cmd
            .get_envs()
            .any(|(key, value)| key == name && value.is_none()));
    }
}

/// When the old launcher can't be put back either, both errors are said, with where it is.
#[test]
fn a_failed_put_back_says_where_the_old_launcher_is() {
    let e = not_put_back(
        std::io::Error::other("rename failed"),
        Path::new("/l/horizon-launcher.exe.old-7-0"),
        Path::new("/l/horizon-launcher.exe"),
        &std::io::Error::other("denied"),
    )
    .to_string();
    for part in [
        "rename failed",
        "denied",
        "horizon-launcher.exe.old-7-0",
        "rename it to /l/horizon-launcher.exe",
    ] {
        assert!(e.contains(part), "{e}");
    }
}

#[test]
fn links_fall_back_to_the_built_in_ones() {
    let defaults = Links::default();
    assert_eq!(defaults.discord, "https://discord.gg/playhorizon");
    assert_eq!(defaults.sponsor, "https://opencollective.com/horizonrust");
    assert_eq!(defaults.website, "https://playhorizon.dev");
    assert_eq!(
        Links::parse(r#"{"website":"https://example.org","docs":" "}"#),
        Links {
            website: "https://example.org".into(),
            docs: String::new(),
            ..defaults.clone()
        }
    );
    // The signed list still carries the pre-GitHub docs address; it moves to the
    // GitHub spelling (any other project's address on the old host is untouched).
    let stale = format!(
        "{}{}",
        horizon_addresses::GITLAB_REPO_PREFIX,
        "blob/main/docs/modding/src/introduction.md"
    );
    assert_eq!(
        Links::parse(&format!(r#"{{"docs":"{stale}"}}"#)).docs,
        format!(
            "{}{}",
            horizon_addresses::GITHUB_REPO_PREFIX,
            "blob/main/docs/modding/src/introduction.md"
        )
    );
    let other = format!(
        "{}blob/main/README.md",
        horizon_addresses::GITLAB_REPO_PREFIX
            .replace("horizon-rust/horizon", "someone-else/project")
    );
    assert_eq!(
        Links::parse(&format!(r#"{{"docs":"{other}"}}"#)).docs,
        other
    );
    // The file on main says the same thing as the defaults.
    assert_eq!(Links::parse(include_str!("../../../links.json")), defaults);
    // Unreadable or missing, offline included: the defaults.
    assert_eq!(Links::parse(""), defaults);
    assert_eq!(Links::parse("<html>404</html>"), defaults);
    assert_eq!(Links::parse("[1]"), defaults);
    assert_eq!(Links::parse(r#"{"discord": 5}"#), defaults);
    // No minimum launcher unless the file names a version; a malformed one is none, in the
    // built-in file too, where it must not stop the launcher.
    assert_eq!(defaults.min_launcher, None);
    for unset in ["\"\"", "80", r#""0.2.8O""#, "null", "[]"] {
        let key = format!(r#""min_launcher": {unset}"#);
        assert_eq!(Links::parse(&format!("{{{key}}}")), defaults);
        let file = include_str!("../../../links.json").replacen('{', &format!("{{{key}, "), 1);
        assert_eq!(Links::defaults_from(&file).min_launcher, None, "{file}");
    }
    assert_eq!(
        Links::parse(r#"{"min_launcher": "0.2.80"}"#)
            .min_launcher
            .as_deref(),
        Some("0.2.80")
    );
    // A link the OS would open as another scheme keeps the built-in one.
    for bad in [
        "file:///etc/passwd",
        "smb://host/share",
        "javascript:alert(1)",
        "http://x.y",
        "x://y",
    ] {
        assert_eq!(
            Links::parse(&format!(
                r#"{{"discord": "{bad}", "sponsor": "{bad}", "website": "{bad}", "docs": "{bad}"}}"#
            )),
            defaults
        );
    }
    // A key that is missing keeps its default; a new address replaces it; empty hides it.
    assert_eq!(
        Links::parse(r#"{"discord": "https://x.y/z"}"#),
        Links {
            discord: "https://x.y/z".into(),
            ..defaults.clone()
        }
    );
    assert_eq!(
        Links::parse(r#"{"discord": "", "sponsor": " "}"#),
        Links {
            discord: String::new(),
            sponsor: String::new(),
            ..defaults.clone()
        }
    );
    // A key this launcher does not know is ignored.
    assert_eq!(Links::parse(r#"{"mastodon": "https://x.y/z"}"#), defaults);
}

#[test]
fn a_drawn_page_asks_the_disk_once_and_the_launch_check_asks_again() {
    use std::time::{Duration, Instant};
    let dir = std::env::temp_dir().join(format!("horizon-launcher-cached-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(RESOURCES_MANIFEST), "{}").unwrap();
    for name in REQUIRED_RUNTIME_REPORTS {
        fs::write(dir.join(name), "{}").unwrap();
    }
    fs::write(dir.join("items.json"), "{}").unwrap();
    let version = dir.join("version-folder");
    let cache = Mutex::new(PreparedCache::default());
    let t0 = Instant::now();
    // The page's question: without the cache each of these would run the check.
    let disk_reads = std::cell::Cell::new(0);
    let draw = |now| {
        cached_prepared(&cache, &version, now, || {
            disk_reads.set(disk_reads.get() + 1);
            prepared_at(&dir)
        })
    };
    assert!(draw(t0), "a complete folder is prepared");

    // A table is emptied behind the cache (a killed export): a frame still answers from
    // memory, without touching the disk, for hundreds of frames.
    fs::write(dir.join("items.json"), "").unwrap();
    for frame in 1..=500 {
        assert!(draw(t0 + Duration::from_millis(frame)), "frame {frame}");
    }
    assert_eq!(disk_reads.get(), 1, "500 frames read the disk once");

    // Before a launch the folder is checked on the disk, and finds the empty table.
    assert!(
        !checked_prepared(&cache, &version, &dir, t0),
        "an empty table is caught"
    );
    // ... and the pages then show it without checking again.
    assert!(!draw(t0 + Duration::from_secs(1)));
    assert_eq!(disk_reads.get(), 1);

    // Repaired, the folder is believed prepared again once the answer is dropped or old.
    fs::write(dir.join("items.json"), "{}").unwrap();
    assert!(!draw(t0 + Duration::from_secs(2)), "still the old answer");
    cache.lock().unwrap().0.clear();
    assert!(draw(t0 + Duration::from_secs(2)));
    assert_eq!(disk_reads.get(), 2);
    fs::write(dir.join("items.json"), "").unwrap();
    assert!(draw(t0 + Duration::from_secs(3)), "answer is a second old");
    assert!(
        !draw(t0 + Duration::from_secs(2) + PREPARED_TTL),
        "past the time limit a change made by another process shows"
    );
    assert_eq!(disk_reads.get(), 3);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn each_version_keeps_its_own_prepared_answer() {
    let now = std::time::Instant::now();
    let cache = Mutex::new(PreparedCache::default());
    let (a, b) = (Path::new("versions/a"), Path::new("versions/b"));
    assert!(cached_prepared(&cache, a, now, || true));
    assert!(!cached_prepared(&cache, b, now, || false));
    assert!(cached_prepared(&cache, a, now, || unreachable!(
        "a is known"
    )));
    assert!(!cached_prepared(&cache, b, now, || unreachable!(
        "b is known"
    )));
}

#[test]
fn a_prepared_folder_with_an_empty_table_is_not_prepared() {
    let dir = std::env::temp_dir().join(format!("horizon-launcher-empty-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    assert!(!prepared_at(&dir), "no manifest is not prepared");

    fs::write(dir.join(RESOURCES_MANIFEST), "{}").unwrap();
    for name in REQUIRED_RUNTIME_REPORTS {
        fs::write(dir.join(name), "{}").unwrap();
    }
    assert!(prepared_at(&dir));

    fs::write(dir.join(RESOURCES_MANIFEST), r#"{"resource_files":22000}"#).unwrap();
    assert!(!prepared_at(&dir));
    let grass = dir.join("assets/minecraft/textures/colormap/grass.png");
    fs::create_dir_all(grass.parent().unwrap()).unwrap();
    fs::write(grass, b"grass").unwrap();
    assert!(prepared_at(&dir));

    // A missing command report is accepted so an older installation can be repaired from a
    // matching source, while a killed export that left an empty one needs preparation again.
    fs::write(dir.join("commands.json"), "").unwrap();
    assert!(
        !prepared_at(&dir),
        "an empty command report is not prepared"
    );
    fs::write(dir.join("commands.json"), "{}\n").unwrap();
    assert!(prepared_at(&dir));

    // A killed export left the biggest table empty: Play must prepare
    // again instead of starting a game that crashes on it.
    fs::write(dir.join("gameplay-facts.json"), "").unwrap();
    assert!(!prepared_at(&dir));

    fs::write(dir.join("gameplay-facts.json"), "{}").unwrap();
    assert!(prepared_at(&dir));

    fs::write(dir.join(RESOURCES_MANIFEST), "").unwrap();
    assert!(!prepared_at(&dir), "an empty manifest is not prepared");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn ready_rejects_a_version_without_runtime_reports() {
    const ROOT: &str = "READY_MISSING_RUNTIME_REPORTS_ROOT";
    if std::env::var_os(ROOT).is_none() {
        let root = tempfile::tempdir().unwrap();
        assert!(Command::new(std::env::current_exe().unwrap())
            .args([
                "--include-ignored",
                "--exact",
                "backend::tests::ready_rejects_a_version_without_runtime_reports",
            ])
            .env(ROOT, root.path())
            .env("HORIZON_LAUNCHER_HOME", root.path())
            .env("HORIZON_HOME", root.path().join("home"))
            .status()
            .unwrap()
            .success());
        return;
    }
    let tag = "nightly-missing-runtime-reports";
    let version = version_dir(tag);
    fs::create_dir_all(version.join(".local/horizon-client/26.4")).unwrap();
    fs::write(version.join(COMPLETE), "").unwrap();
    fs::write(
        version.join("research-lock.json"),
        r#"{"minecraft":{"version":"26.4","server_sha1":"server"}}"#,
    )
    .unwrap();
    fs::write(resources(tag).join(RESOURCES_MANIFEST), "{}").unwrap();
    assert_eq!(
        ready(tag),
        Err(NotReady::Unprepared(tag.to_owned())),
        "a manifest without registries.json must be prepared again"
    );

    // The launcher page's cached preparation check repairs an older folder from its own
    // generator output before deciding whether Play needs preparation.
    let scratch_tag = "nightly-scratch-runtime-reports";
    let scratch = version_dir(scratch_tag);
    fs::create_dir_all(scratch.join(".local/horizon-client/26.4")).unwrap();
    fs::write(scratch.join(COMPLETE), "").unwrap();
    fs::write(
        scratch.join("research-lock.json"),
        r#"{"minecraft":{"version":"26.4","server_sha1":"scratch"}}"#,
    )
    .unwrap();
    fs::write(resources(scratch_tag).join(RESOURCES_MANIFEST), "{}").unwrap();
    fs::create_dir_all(scratch.join(".local/datagen/out/reports")).unwrap();
    fs::write(
        scratch.join(".local/datagen/out/reports/registries.json"),
        "{}",
    )
    .unwrap();
    assert!(!resources(scratch_tag).join("registries.json").exists());
    assert!(is_prepared(scratch_tag));
    assert!(resources(scratch_tag).join("registries.json").is_file());

    // A report-less donor is what older `reuse_prepared` could copy before readiness checked
    // runtime reports. The current copy refuses that donor, and the new version remains
    // unprepared instead of starting with a manifest that cannot load its registries.
    let source = version_dir("nightly-report-donor");
    fs::create_dir_all(source.join(".local/horizon-client/26.4.1")).unwrap();
    fs::write(source.join(COMPLETE), "").unwrap();
    fs::write(
        source.join("research-lock.json"),
        r#"{"minecraft":{"version":"26.4.1","client_sha1":"client","server_sha1":"donor"}}"#,
    )
    .unwrap();
    fs::create_dir_all(source.join("mods/horizon/src/test/java/dev/horizonlab/parity")).unwrap();
    fs::write(
        source.join("mods/horizon/src/test/java/dev/horizonlab/parity/VanillaHeightmapOracle.java"),
        "",
    )
    .unwrap();
    fs::create_dir_all(source.join(PREPARER_CRATE).join("src")).unwrap();
    fs::write(
        source.join(PREPARER_CRATE).join("src/lib.rs"),
        include_str!("../../../../crates/horizon-prepare/src/lib.rs"),
    )
    .unwrap();
    fs::write(
        resources("nightly-report-donor").join(RESOURCES_MANIFEST),
        r#"{"schema":7}"#,
    )
    .unwrap();
    fs::create_dir_all(resources("nightly-report-donor").join("worldgen")).unwrap();
    fs::write(
        resources("nightly-report-donor").join("worldgen/biomes.json"),
        "{}",
    )
    .unwrap();
    let target = "nightly-report-copy";
    let target_dir = version_dir(target);
    fs::create_dir_all(target_dir.join(".local/horizon-client/26.4.1")).unwrap();
    fs::write(target_dir.join(COMPLETE), "").unwrap();
    fs::write(
        target_dir.join("research-lock.json"),
        r#"{"minecraft":{"version":"26.4.1","client_sha1":"client","server_sha1":"target"}}"#,
    )
    .unwrap();
    fs::create_dir_all(target_dir.join("mods/horizon/src/test/java/dev/horizonlab/parity"))
        .unwrap();
    fs::write(
        target_dir
            .join("mods/horizon/src/test/java/dev/horizonlab/parity/VanillaHeightmapOracle.java"),
        "",
    )
    .unwrap();
    fs::create_dir_all(target_dir.join(PREPARER_CRATE).join("src")).unwrap();
    fs::write(
        target_dir.join(PREPARER_CRATE).join("src/lib.rs"),
        include_str!("../../../../crates/horizon-prepare/src/lib.rs"),
    )
    .unwrap();
    assert_eq!(reuse_prepared(&versions_dir(), target), None);
    // Different server pins correctly prevent a report copy, so this is the no-source case.
    fs::write(
        target_dir.join("research-lock.json"),
        r#"{"minecraft":{"version":"26.4.1","client_sha1":"client","server_sha1":"donor"}}"#,
    )
    .unwrap();
    assert_eq!(reuse_prepared(&versions_dir(), target), None);
    assert!(!resources(target).join(RESOURCES_MANIFEST).exists());
    fs::remove_dir_all(source).unwrap();
    assert_eq!(
        ready(target),
        Err(NotReady::Unprepared(target.to_owned())),
        "reuse without a same-jar report source must still ask for preparation"
    );
}

#[test]
fn a_prepared_version_gets_a_data_file_that_holds_its_files() {
    use horizon_platform::prepared_files::FILE_NAME;
    let resources =
        std::env::temp_dir().join(format!("horizon-launcher-data-file-{}", std::process::id()));
    let _ = fs::remove_dir_all(&resources);
    let recipe = resources.join("data/minecraft/recipe/stick.json");
    fs::create_dir_all(recipe.parent().unwrap()).unwrap();
    fs::write(&recipe, "{\"stick\":1}").unwrap();

    // Not prepared yet: nothing to hold.
    write_data_file(&resources).unwrap();
    assert!(!resources.join(FILE_NAME).exists());

    fs::write(resources.join(RESOURCES_MANIFEST), "{}").unwrap();
    for name in REQUIRED_RUNTIME_REPORTS {
        fs::write(resources.join(name), "{}").unwrap();
    }
    write_data_file(&resources).unwrap();
    let written = fs::read(resources.join(FILE_NAME)).unwrap();
    let held = b"{\"stick\":1}";
    assert!(written.windows(held.len()).any(|w| w == held));

    // One already there stays: the game judges whether it can use it.
    fs::write(resources.join(FILE_NAME), "kept").unwrap();
    write_data_file(&resources).unwrap();
    assert_eq!(fs::read(resources.join(FILE_NAME)).unwrap(), b"kept");
    fs::remove_dir_all(&resources).unwrap();
}

fn fresh_versions(name: &str) -> PathBuf {
    let versions =
        std::env::temp_dir().join(format!("horizon-launcher-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&versions);
    versions
}

fn version_writer(versions: &Path) -> impl Fn(&str, &str, &str) + '_ {
    move |tag: &str, path: &str, text: &str| {
        let path = versions.join(tag).join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
}

#[test]
fn a_new_version_reuses_resources_prepared_by_a_compatible_one() {
    let versions = fresh_versions("test");
    let oracle = "mods/horizon/src/test/java/dev/horizonlab/parity/VanillaHeightmapOracle.java";
    let camera = "mods/horizon/src/test/java/dev/horizonlab/parity/VanillaCameraOracle.java";
    let collision = "mods/horizon/src/test/java/dev/horizonlab/parity/VanillaCollisionOracle.java";
    let write = version_writer(&versions);
    let release = |tag: &str, minecraft: &str| {
        write(tag, COMPLETE, "");
        let lock = serde_json::json!({"minecraft": {"version": minecraft, "client_sha1": "c", "server_sha1": "s"}});
        write(tag, "research-lock.json", &lock.to_string());
        write(tag, "tools/prepare_native_client.py", "schema 7");
        write(tag, oracle, "heightmap");
        write(tag, collision, "collision");
        write(tag, camera, tag); // Not an exporter: it may change freely.
    };
    let prepared = |tag: &str, minecraft: &str| {
        let manifest =
            serde_json::json!({"schema": 7, "collision_exporters_sha256": {collision: "x"}});
        write(
            tag,
            &format!(".local/horizon-client/{minecraft}/{RESOURCES_MANIFEST}"),
            &manifest.to_string(),
        );
        for name in REQUIRED_RUNTIME_REPORTS {
            write(
                tag,
                &format!(".local/horizon-client/{minecraft}/{name}"),
                "{}",
            );
        }
        write(
            tag,
            &format!(".local/horizon-client/{minecraft}/worldgen/biomes.json"),
            "{}",
        );
    };
    let is_prepared = |tag: &str| prepared_at(&resources_at(&versions.join(tag)));

    release("v2026.10.13", "26.3");
    prepared("v2026.10.13", "26.3");
    release("v2026.10.12", "26.2");
    prepared("v2026.10.12", "26.2");
    // A data file names its own root: the new version writes its own.
    let data_file = horizon_platform::prepared_files::FILE_NAME;
    write(
        "v2026.10.13",
        &format!(".local/horizon-client/26.3/{data_file}"),
        "written for v2026.10.13",
    );
    release("v2026.10.13.1", "26.3");
    // Not while an install swaps the folder it would copy from.
    let swapping = version_lock_in(&versions, "v2026.10.13", true).unwrap();
    assert_eq!(reuse_prepared(&versions, "v2026.10.13.1"), None);
    drop(swapping);
    let donor = versions.join("v2026.10.13");
    let held = try_preparation_locks(&donor, &resources_at(&donor)).unwrap();
    assert_eq!(reuse_prepared(&versions, "v2026.10.13.1"), None);
    drop(held);
    let repairing = resources_at(&versions.join("v2026.10.13.1")).join(prepare::PREPARING);
    fs::create_dir_all(repairing.parent().unwrap()).unwrap();
    fs::write(&repairing, b"").unwrap();
    assert_eq!(reuse_prepared(&versions, "v2026.10.13.1"), None);
    fs::remove_file(repairing).unwrap();
    assert_eq!(
        reuse_prepared(&versions, "v2026.10.13.1"),
        Some("v2026.10.13".into())
    );
    assert!(is_prepared("v2026.10.13.1"));
    assert!(resources_at(&versions.join("v2026.10.13.1"))
        .join("worldgen/biomes.json")
        .exists());
    assert!(!resources_at(&versions.join("v2026.10.13.1"))
        .join(data_file)
        .exists());
    assert!(resources_at(&versions.join("v2026.10.13"))
        .join(data_file)
        .exists());
    let left: Vec<_> = fs::read_dir(versions.join("v2026.10.13.1/.local/horizon-client"))
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(left, ["26.3"]);
    // Already prepared: nothing to do.
    assert_eq!(reuse_prepared(&versions, "v2026.10.13.1"), None);

    // Another Minecraft version, a changed exporter or a changed prepare script: prepare again.
    release("v2026.10.14", "26.4");
    assert_eq!(reuse_prepared(&versions, "v2026.10.14"), None);
    release("v2026.10.15", "26.3");
    write("v2026.10.15", collision, "collision, fixed");
    assert_eq!(reuse_prepared(&versions, "v2026.10.15"), None);
    release("v2026.10.16", "26.3");
    write("v2026.10.16", "tools/prepare_native_client.py", "schema 8");
    assert_eq!(reuse_prepared(&versions, "v2026.10.16"), None);
    assert!(!is_prepared("v2026.10.15") && !is_prepared("v2026.10.16"));

    // A version an older launcher installed without preparing it is caught up by the sweep
    // that starting the window, `versions` and `update` run; the incompatible ones stay as
    // they are, and a second sweep has nothing to do.
    release("v2026.10.17", "26.3");
    assert_eq!(
        reuse_prepared_in(&versions),
        [("v2026.10.17".to_string(), "v2026.10.13.1".to_string())]
    );
    assert!(is_prepared("v2026.10.17"));
    assert!(!is_prepared("v2026.10.15") && !is_prepared("v2026.10.16"));
    assert!(reuse_prepared_in(&versions).is_empty());

    // Versions with horizon-prepare: its sources are the preparer, so the same sources
    // reuse each other's resources, and a change or a version without them prepares again.
    let crate_file = "crates/horizon-prepare/src/lib.rs";
    release("v2026.10.18", "26.3");
    write("v2026.10.18", crate_file, "rust preparer");
    assert_eq!(reuse_prepared(&versions, "v2026.10.18"), None);
    prepared("v2026.10.18", "26.3");
    release("v2026.10.19", "26.3");
    write("v2026.10.19", crate_file, "rust preparer");
    assert_eq!(
        reuse_prepared(&versions, "v2026.10.19"),
        Some("v2026.10.18".into())
    );
    release("v2026.10.20", "26.3");
    write("v2026.10.20", crate_file, "rust preparer, changed");
    assert_eq!(reuse_prepared(&versions, "v2026.10.20"), None);
    let _ = fs::remove_dir_all(&versions);
}

#[test]
fn prepared_resources_follow_the_preparers_output_version() {
    let versions = fresh_versions("output-test");
    let write = version_writer(&versions);
    let lib = "crates/horizon-prepare/src/lib.rs";
    // A preparer with its sources (as releases ship them) and the exporters it runs.
    let release = |tag: &str, code: &str| {
        write(tag, COMPLETE, "");
        let lock = serde_json::json!({"minecraft": {"version": "26.3", "client_sha1": "c", "server_sha1": "s"}});
        write(tag, "research-lock.json", &lock.to_string());
        write(tag, "crates/horizon-prepare/Cargo.toml", "[package]");
        write(tag, "crates/horizon-prepare/build.rs", "fn main() {}");
        write(tag, lib, code);
        for name in LEGACY_EXPORTERS {
            write(
                tag,
                &format!("mods/horizon/src/test/java/dev/horizonlab/parity/{name}"),
                name,
            );
        }
    };
    let prepared = |tag: &str| {
        write(
            tag,
            &format!(".local/horizon-client/26.3/{RESOURCES_MANIFEST}"),
            r#"{"schema": 7}"#,
        );
        for name in REQUIRED_RUNTIME_REPORTS {
            write(tag, &format!(".local/horizon-client/26.3/{name}"), "{}");
        }
        write(tag, ".local/horizon-client/26.3/facts.json", tag);
    };
    let facts =
        |tag: &str| fs::read_to_string(resources_at(&versions.join(tag)).join("facts.json")).ok();

    // The preparer's code changed, not what it makes: the resources are kept.
    release(
        "v0.3.0",
        "pub const OUTPUT_VERSION: u32 = 1;\nfn prepare() {}",
    );
    prepared("v0.3.0");
    release(
        "v0.3.1",
        "pub const OUTPUT_VERSION: u32 = 1;\nfn prepare() { faster() }",
    );
    assert_eq!(reuse_prepared(&versions, "v0.3.1"), Some("v0.3.0".into()));
    assert_eq!(facts("v0.3.1").as_deref(), Some("v0.3.0"));
    // Its output changed, so the number did: prepare again.
    release(
        "v0.3.2",
        "pub const OUTPUT_VERSION: u32 = 2;\nfn prepare() {}",
    );
    assert_eq!(reuse_prepared(&versions, "v0.3.2"), None);
    assert_eq!(facts("v0.3.2"), None);
    // Another Minecraft jar, same number: prepare again.
    release(
        "v0.3.3",
        "pub const OUTPUT_VERSION: u32 = 1;\nfn prepare() {}",
    );
    let lock = serde_json::json!({"minecraft": {"version": "26.3", "client_sha1": "other", "server_sha1": "s"}});
    write("v0.3.3", "research-lock.json", &lock.to_string());
    assert_eq!(reuse_prepared(&versions, "v0.3.3"), None);

    // A preparer from before the number is known by its fingerprint.
    release("v0.2.64", "fn prepare() {}");
    let fingerprint = legacy_fingerprint(&versions.join("v0.2.64")).unwrap();
    let legacy = [(fingerprint.as_str(), 1)];
    let at = |tag: &str| output_version_in(&versions.join(tag), &legacy);
    assert_eq!(at("v0.2.64"), Some(1));
    assert_eq!(at("v0.3.2"), Some(2));
    // Line endings as checked out don't count; an exporter's or the sources' change does.
    write(
        "v0.2.64",
        "mods/horizon/src/test/java/dev/horizonlab/parity/ParityData.java",
        "ParityData.java\r",
    );
    assert_eq!(at("v0.2.64"), Some(1));
    write(
        "v0.2.64",
        "mods/horizon/src/test/java/dev/horizonlab/parity/VanillaCollisionOracle.java",
        "changed",
    );
    assert_eq!(at("v0.2.64"), None);
    release("v0.2.65", "fn prepare() { changed() }");
    assert_eq!(at("v0.2.65"), None);
    // A folder without the preparer's sources has no number.
    assert_eq!(output_version_in(&versions.join("missing"), &legacy), None);
    let _ = fs::remove_dir_all(&versions);
}

#[test]
fn an_interrupted_copy_is_swept_and_the_next_one_completes() {
    let versions = fresh_versions("sweep-test");
    let write = version_writer(&versions);
    let release = |tag: &str| {
        write(tag, COMPLETE, "");
        let lock = serde_json::json!({
            "minecraft": {"version": "26.3", "client_sha1": "c", "server_sha1": "s"}
        });
        write(tag, "research-lock.json", &lock.to_string());
    };
    let oracle = "mods/horizon/src/test/java/dev/horizonlab/parity/VanillaHeightmapOracle.java";
    release("v1");
    write("v1", oracle, "heightmap");
    write(
        "v1",
        &format!(".local/horizon-client/26.3/{RESOURCES_MANIFEST}"),
        r#"{"schema": 7}"#,
    );
    for name in REQUIRED_RUNTIME_REPORTS {
        write("v1", &format!(".local/horizon-client/26.3/{name}"), "{}");
    }
    write(
        "v1",
        ".local/horizon-client/26.3/worldgen/biomes.json",
        "{}",
    );
    release("v2");
    write("v2", oracle, "heightmap");
    // Copies killed before they renamed their folder, from earlier starts.
    let parent = versions.join("v2/.local/horizon-client");
    fs::create_dir_all(&parent).unwrap();
    // A copy of a running process is left alone.
    let live = parent.join(format!(".26.3.partial-{}-9", std::process::id()));
    fs::create_dir_all(&live).unwrap();
    assert!(sweep_copy_partials(&parent, "26.3", process_alive));
    assert!(live.exists());
    fs::remove_dir_all(&live).unwrap();
    for partial in [
        format!(".26.3.partial-{}-0", u32::MAX),
        format!(".26.3.partial-{}-1", u32::MAX - 1),
    ] {
        fs::create_dir_all(parent.join(&partial)).unwrap();
        fs::write(parent.join(&partial).join("half"), b"half").unwrap();
    }
    assert_eq!(reuse_prepared(&versions, "v2"), Some("v1".into()));
    assert!(resources_at(&versions.join("v2"))
        .join("worldgen/biomes.json")
        .is_file());
    let left: Vec<_> = fs::read_dir(&parent)
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(left, ["26.3"]);
    // One left beside an already prepared version goes too, and nothing is copied again.
    fs::create_dir_all(parent.join(format!(".26.3.partial-{}-0", u32::MAX))).unwrap();
    assert_eq!(reuse_prepared(&versions, "v2"), None);
    assert_eq!(fs::read_dir(&parent).unwrap().count(), 1);
    let _ = fs::remove_dir_all(&versions);
}

#[test]
fn a_native_build_never_copies_resources_into_its_own_folder() {
    let versions = fresh_versions("native-copy-test");
    let write = version_writer(&versions);
    let lock = serde_json::json!({
        "minecraft": {"version": "26.3", "client_sha1": "c", "server_sha1": "s"}
    });
    for tag in ["v1", "native-test"] {
        write(tag, COMPLETE, "");
        write(tag, "research-lock.json", &lock.to_string());
        // A donor the preparer sources match, or it is rejected for another reason and the
        // test can't tell the native guard from that.
        write(
            tag,
            "mods/horizon/src/test/java/dev/horizonlab/parity/VanillaHeightmapOracle.java",
            "",
        );
    }
    write(
        "v1",
        &format!(".local/horizon-client/26.3/{RESOURCES_MANIFEST}"),
        r#"{"schema": 7}"#,
    );
    for name in REQUIRED_RUNTIME_REPORTS {
        write("v1", &format!(".local/horizon-client/26.3/{name}"), "{}");
    }
    write(
        "v1",
        ".local/horizon-client/26.3/worldgen/biomes.json",
        "{}",
    );
    // A native build reads its base's files: its own folder is neither filled nor kept.
    let parent = versions.join("native-test/.local/horizon-client");
    fs::create_dir_all(parent.join(format!(".26.3.partial-{}-0", u32::MAX))).unwrap();
    assert_eq!(reuse_prepared(&versions, "native-test"), None);
    assert!(!parent.join("26.3").exists());
    assert_eq!(fs::read_dir(&parent).unwrap().count(), 0);
    assert!(resources_at(&versions.join("v1"))
        .join("worldgen/biomes.json")
        .is_file());
    // The control: the same donor is compatible with an ordinary version, so the None above
    // is the native guard, not a rejected donor.
    write("ordinary", COMPLETE, "");
    write("ordinary", "research-lock.json", &lock.to_string());
    write(
        "ordinary",
        "mods/horizon/src/test/java/dev/horizonlab/parity/VanillaHeightmapOracle.java",
        "",
    );
    assert_eq!(reuse_prepared(&versions, "ordinary"), Some("v1".into()));
    assert!(resources_at(&versions.join("ordinary"))
        .join("worldgen/biomes.json")
        .is_file());
    let _ = fs::remove_dir_all(&versions);
}

#[test]
fn a_recycled_pid_does_not_block_resource_reuse() {
    let versions = fresh_versions("copy-lock-test");
    let parent = versions.join("v2/.local/horizon-client");
    fs::create_dir_all(&parent).unwrap();
    let lock_of = |partial: &Path| {
        partial.with_file_name(format!(
            "{}.lock",
            partial.file_name().unwrap().to_string_lossy()
        ))
    };
    // A killed copy leaves its folder behind, and a live process may have reused its pid.
    let stale = parent.join(format!(".26.3.partial-{}-0", std::process::id()));
    fs::create_dir_all(&stale).unwrap();
    fs::write(stale.join("half"), b"half").unwrap();
    // Its lock is free, so it is not a running copy: swept despite the live pid.
    fs::File::create(lock_of(&stale)).unwrap();
    assert!(!sweep_copy_partials(&parent, "26.3", process_alive));
    assert!(!stale.exists());
    assert!(!lock_of(&stale).exists());
    // A copy that is really running holds its lock.
    let running = parent.join(format!(".26.3.partial-{}-1", std::process::id()));
    fs::create_dir_all(&running).unwrap();
    let lock = fs::File::create(lock_of(&running)).unwrap();
    lock.try_lock().unwrap();
    assert!(sweep_copy_partials(&parent, "26.3", process_alive));
    assert!(running.exists());
    // A parallel fork may still hold its pre-exec copy of the descriptor, and so the lock.
    lock.unlock().unwrap();
    drop(lock);
    assert!(!sweep_copy_partials(&parent, "26.3", process_alive));
    assert!(!running.exists());
    assert!(!lock_of(&running).exists());
    // An orphaned lock whose staging folder was never created is swept once unlocked, and
    // treated as a live copy while held.
    let orphan_lock = parent.join(format!(".26.3.partial-{}-2.lock", std::process::id()));
    let held_orphan = fs::File::create(&orphan_lock).unwrap();
    held_orphan.try_lock().unwrap();
    assert!(sweep_copy_partials(&parent, "26.3", process_alive));
    assert!(orphan_lock.exists());
    held_orphan.unlock().unwrap();
    drop(held_orphan);
    assert!(!sweep_copy_partials(&parent, "26.3", process_alive));
    assert!(!orphan_lock.exists());
    let _ = fs::remove_dir_all(&versions);
}

#[test]
fn reuse_prepared_creates_missing_parent_before_locking() {
    let versions = fresh_versions("missing-parent-test");
    let write = version_writer(&versions);
    let lock = serde_json::json!({
        "minecraft": {"version": "26.3", "client_sha1": "c", "server_sha1": "s"}
    });
    let oracle = "mods/horizon/src/test/java/dev/horizonlab/parity/VanillaHeightmapOracle.java";
    for tag in ["v1", "fresh"] {
        write(tag, COMPLETE, "");
        write(tag, "research-lock.json", &lock.to_string());
        write(tag, oracle, "heightmap");
    }
    write(
        "v1",
        &format!(".local/horizon-client/26.3/{RESOURCES_MANIFEST}"),
        r#"{"schema": 7}"#,
    );
    for name in REQUIRED_RUNTIME_REPORTS {
        write("v1", &format!(".local/horizon-client/26.3/{name}"), "{}");
    }
    write(
        "v1",
        ".local/horizon-client/26.3/worldgen/biomes.json",
        "{}",
    );
    // Fresh target has no `.local/horizon-client` parent yet.
    let parent = versions.join("fresh/.local/horizon-client");
    assert!(!parent.exists());
    assert_eq!(reuse_prepared(&versions, "fresh"), Some("v1".into()));
    assert!(resources_at(&versions.join("fresh"))
        .join("worldgen/biomes.json")
        .is_file());
    let left: Vec<_> = fs::read_dir(&parent)
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(left, ["26.3"]);
    // When the parent cannot be created (blocked by a file), the copy is skipped rather than
    // proceeding unlocked.
    write("blocked", COMPLETE, "");
    write("blocked", "research-lock.json", &lock.to_string());
    write("blocked", oracle, "heightmap");
    write("blocked", ".local", "not a dir");
    assert_eq!(reuse_prepared(&versions, "blocked"), None);
    let _ = fs::remove_dir_all(&versions);
}

/// Where the filesystem has hard links and no clones (NTFS, ext4), a version that takes over
/// another's resources adds no second copy of the jar's files, and neither version can
/// change the other: not by writing what an exporter wrote, not by being deleted.
#[test]
fn versions_share_the_jars_files_and_nothing_that_is_rewritten() {
    let versions = tempfile::tempdir().unwrap();
    let versions = versions.path();
    let write = |tag: &str, path: &str, data: &[u8]| {
        let path = versions.join(tag).join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    };
    let oracle = "mods/horizon/src/test/java/dev/horizonlab/parity/VanillaHeightmapOracle.java";
    let lock = serde_json::json!({"minecraft": {"version": "26.3", "client_sha1": "c", "server_sha1": "s"}});
    // The real preparer's line, which the launcher reads from the version folder.
    let preparer = include_str!("../../../../crates/horizon-prepare/src/lib.rs");
    for tag in ["v1", "v2", "old"] {
        write(tag, COMPLETE, b"");
        write(tag, "research-lock.json", lock.to_string().as_bytes());
        write(tag, oracle, b"heightmap");
        let preparer = match tag {
            "old" => preparer.replace("pub const REPLACES_SHARED_FILES", "// "),
            _ => preparer.to_string(),
        };
        write(
            tag,
            &format!("{PREPARER_CRATE}/src/lib.rs"),
            preparer.as_bytes(),
        );
    }
    let root = ".local/horizon-client/26.3";
    let (sound, tag_file) = (
        "assets/minecraft/sounds/a.ogg",
        "data/minecraft/tags/a.json",
    );
    let texture = vec![7u8; 3 << 20];
    write(
        "v1",
        &format!("{root}/{RESOURCES_MANIFEST}"),
        b"{\"schema\": 7}",
    );
    for name in REQUIRED_RUNTIME_REPORTS {
        write("v1", &format!("{root}/{name}"), b"{}");
    }
    write("v1", &format!("{root}/worldgen/biomes.json"), b"{}");
    write("v1", &format!("{root}/{sound}"), &texture);
    write("v1", &format!("{root}/{tag_file}"), b"[1]");
    let big = "assets/minecraft/textures/a.png";
    write("v1", &format!("{root}/{big}"), &texture);
    write_data_file(&versions.join("v1").join(root)).unwrap();
    assert_eq!(reuse_prepared(versions, "v2"), Some("v1".into()));
    assert!(prepared_files::usable(&versions.join("v2").join(root)));
    let at = |tag: &str, name: &str| versions.join(tag).join(root).join(name);
    for name in [sound, tag_file, "worldgen/biomes.json", RESOURCES_MANIFEST] {
        assert_eq!(
            fs::read(at("v2", name)).unwrap(),
            fs::read(at("v1", name)).unwrap(),
            "{name}"
        );
    }

    // Each version is measured whole, the shared file once in the total. A filesystem that
    // clones gives the copy an identity of its own, so only NTFS is certain here.
    let tags = ["v1".to_string(), "v2".to_string()];
    let (each, total) = disk_use_of(versions, &tags);
    let size = texture.len() as u64;
    // The sound, the texture and the data file's copy of the texture.
    assert!(each.iter().all(|(_, bytes)| *bytes >= 3 * size), "{each:?}");
    if cfg!(windows) {
        assert!(total < 4 * size, "{total} for {each:?}");
    }

    // A version whose preparer writes into the files gets its own copies.
    assert!(reuse_prepared(versions, "old").is_some());
    assert!(!at("old", prepared_files::FILE_NAME).exists());
    fs::write(at("old", sound), b"written in place").unwrap();
    for tag in ["v1", "v2"] {
        assert_eq!(fs::read(at(tag, sound)).unwrap(), texture, "{tag}");
    }

    // What preparing again rewrites in place stays each version's own.
    fs::write(at("v2", "worldgen/biomes.json"), b"{\"new\": 1}").unwrap();
    assert_eq!(fs::read(at("v1", "worldgen/biomes.json")).unwrap(), b"{}");
    fs::remove_dir_all(versions.join("v1")).unwrap();
    assert_eq!(fs::read(at("v2", sound)).unwrap(), texture);
    assert_eq!(fs::read(at("v2", tag_file)).unwrap(), b"[1]");
    assert!(prepared_files::usable(&versions.join("v2").join(root)));
}

#[test]
fn prepared_versions_get_the_run_time_reports_without_preparing_again() {
    let versions = fresh_versions("reports-test");
    let write = version_writer(&versions);
    let release = |tag: &str, server: &str| {
        write(tag, COMPLETE, "");
        let lock = serde_json::json!({"minecraft": {"version": "26.3", "client_sha1": "c", "server_sha1": server}});
        write(tag, "research-lock.json", &lock.to_string());
        write(
            tag,
            &format!(".local/horizon-client/26.3/{RESOURCES_MANIFEST}"),
            "{}",
        );
    };
    let resources = |tag: &str| resources_at(&versions.join(tag));
    let datagen = |tag: &str, name: &str| {
        write(
            tag,
            &format!(".local/datagen/out/reports/{name}"),
            &format!(r#"{{"from":"{tag}"}}"#),
        );
    };

    // Prepared before the reports shipped with the resources: its own scratch output.
    release("v2026.10.13", "s");
    datagen("v2026.10.13", "registries.json");
    datagen("v2026.10.13", "commands.json");
    // Resources copied from it: the reports come from the version that ran the generator.
    release("v2026.10.14", "s");
    // Another server jar: the reports of the others would be wrong, and it has none.
    release("v2026.10.15", "other");
    assert!(reuse_prepared_in(&versions).is_empty());
    for tag in ["v2026.10.13", "v2026.10.14"] {
        for name in RUNTIME_REPORTS {
            assert_eq!(
                fs::read_to_string(resources(tag).join(name)).unwrap(),
                r#"{"from":"v2026.10.13"}"#
            );
        }
    }
    assert!(!resources("v2026.10.15").join("registries.json").exists());
    assert!(!complete_reports(&versions, "v2026.10.15"));
    // Once there they stay as they are, even when the scratch output is gone.
    fs::remove_dir_all(versions.join("v2026.10.13/.local/datagen")).unwrap();
    assert!(complete_reports(&versions, "v2026.10.13"));
    let left = fs::read_dir(resources("v2026.10.14"))
        .unwrap()
        .flatten()
        .map(|e| e.file_name().into_string().unwrap())
        .filter(|n| n.contains("partial"))
        .count();
    assert_eq!(left, 0);
    let _ = fs::remove_dir_all(&versions);
}

#[test]
fn a_damaged_report_is_never_copied_and_is_repaired_or_asks_for_prepare() {
    let versions = fresh_versions("damaged-report-test");
    let write = version_writer(&versions);
    let lock = serde_json::json!({"minecraft": {"version": "26.3", "client_sha1": "c", "server_sha1": "s"}});
    let release = |tag: &str| {
        write(tag, COMPLETE, "");
        write(tag, "research-lock.json", &lock.to_string());
        write(
            tag,
            "mods/horizon/src/test/java/dev/horizonlab/parity/VanillaHeightmapOracle.java",
            "",
        );
    };
    let resources = |tag: &str| resources_at(&versions.join(tag));
    let prepared = |tag: &str, registries: &str| {
        release(tag);
        let file = |name: &str| format!(".local/horizon-client/26.3/{name}");
        write(tag, &file(RESOURCES_MANIFEST), "{}");
        write(tag, &file("registries.json"), registries);
        write(tag, &file("commands.json"), "{}\n");
    };
    let registries = |tag: &str| fs::read_to_string(resources(tag).join("registries.json"));
    let zeros = "\0\0\0\0";

    // The first donor in line is cut off: the next one serves, and it repairs the first.
    prepared("v1", "{\"good\": {}}\n");
    // Older preparers skip damaged files that are still present.
    let commands = resources("v1").join("commands.json");
    fs::write(&commands, zeros).unwrap();
    write("v1", ".local/datagen/out/reports/commands.json", zeros);
    assert!(!complete_reports(&versions, "v1"));
    assert!(!commands.exists());
    assert!(!versions
        .join("v1/.local/datagen/out/reports/commands.json")
        .exists());
    assert!(!prepared_at(&resources("v1")));
    fs::write(&commands, "{}").unwrap();
    assert!(prepared_at(&resources("v1")));

    // Cut off where its ends still look whole.
    prepared("v2", "{\"cut\": {}");
    release("v3");
    assert_eq!(reuse_prepared(&versions, "v3"), Some("v1".into()));
    fs::write(resources("v2").join("registries.json"), "{\"cut\": ").unwrap();
    // Not while a preparation holds its lock.
    let lock_file = resources("v2").join(prepare::LOCK);
    let preparing = fs::File::create(lock_file).unwrap();
    preparing.lock().unwrap();
    assert!(!complete_reports(&versions, "v2"));
    assert_eq!(registries("v2").unwrap(), "{\"cut\": ");
    drop(preparing);
    assert!(complete_reports(&versions, "v2"));
    assert_eq!(registries("v2").unwrap(), registries("v1").unwrap());

    // Damaged everywhere, the generator's own output too: removed, and Prepare is asked for.
    for tag in ["v1", "v2", "v3"] {
        fs::write(resources(tag).join("registries.json"), zeros).unwrap();
    }
    write("v1", ".local/datagen/out/reports/registries.json", zeros);
    write("v1", ".local/datagen/out/.cache/reports", "");
    release("v4");
    assert!(reuse_prepared_in(&versions).is_empty());
    for tag in ["v1", "v2", "v3"] {
        assert!(registries(tag).is_err());
        assert!(!prepared_at(&resources(tag)));
    }
    assert!(!versions
        .join("v1/.local/datagen/out/reports/registries.json")
        .exists());
    assert!(!versions.join("v1/.local/datagen/out/.cache").exists());

    // One prepared again serves the others at the next start.
    fs::write(resources("v2").join("registries.json"), "{}").unwrap();
    reuse_prepared_in(&versions);
    for tag in ["v1", "v3", "v4"] {
        assert!(prepared_at(&resources(tag)), "{tag}");
        assert_eq!(registries(tag).unwrap(), "{}");
    }
    let _ = fs::remove_dir_all(&versions);
}

#[test]
fn prepared_versions_get_what_the_asset_store_adds_without_preparing_again() {
    let dir = std::env::temp_dir().join(format!(
        "horizon-launcher-packs-test-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    let (versions, store, empty) = (dir.join("versions"), dir.join("store"), dir.join("none"));
    let write = |path: PathBuf, data: &[u8]| {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    };
    // An official launcher folder whose asset store holds the two packs, a panorama (fake
    // 2x2 PNG headers), Unifont, a language and the sound list.
    let background = "minecraft/textures/gui/title/background";
    let png = |n: u8| {
        let mut data = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x02\0\0\0\x02".to_vec();
        data.push(n);
        data
    };
    let mut assets: Vec<(String, Vec<u8>)> = prepare::BUILT_IN_PACKS
        .iter()
        .map(|name| (name.to_string(), name.as_bytes().to_vec()))
        .collect();
    for face in ["0", "1", "2", "3", "4", "5", "overlay"] {
        assets.push((
            format!("{background}/panorama_{face}.png"),
            png(face.as_bytes()[0]),
        ));
    }
    for name in [
        "minecraft/font/include/unifont.json",
        "minecraft/font/unifont.zip",
        "pack.mcmeta",
        "minecraft/lang/fr_fr.json",
        "minecraft/sounds.json",
    ] {
        assets.push((name.into(), format!("{{\"{name}\": 1}}").into_bytes()));
    }
    let mut index = serde_json::Map::new();
    for (name, data) in &assets {
        let hash = sources::sha1_hex(data);
        write(
            store.join("assets/objects").join(&hash[..2]).join(&hash),
            data,
        );
        index.insert(
            name.clone(),
            serde_json::json!({"hash": hash, "size": data.len()}),
        );
    }
    let index = serde_json::json!({ "objects": index }).to_string();
    write(store.join("assets/indexes/7.json"), index.as_bytes());
    let manifest = serde_json::json!({
        "id": "9.9",
        "assetIndex": {"id": "7", "sha1": sources::sha1_hex(index.as_bytes())},
        "downloads": {"client": {"sha1": "c"}, "server": {"sha1": "s"}},
        "javaVersion": {"majorVersion": 25},
    })
    .to_string();
    write(store.join("versions/9.9/9.9.json"), manifest.as_bytes());
    fs::create_dir_all(&empty).unwrap();
    // The client jar's 1x1 placeholder.
    let placeholder = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x01\0\0\0\x01";
    let release = |tag: &str, prepared: bool| {
        let root = versions.join(tag);
        write(root.join(COMPLETE), b"");
        let lock = serde_json::json!({"minecraft": {"version": "9.9", "java_major": 25,
            "client_sha1": "c", "server_sha1": "s", "manifest_sha1": sources::sha1_hex(manifest.as_bytes())}});
        write(root.join("research-lock.json"), lock.to_string().as_bytes());
        if prepared {
            let resources = resources_at(&root);
            write(resources.join(RESOURCES_MANIFEST), b"{}");
            write(resources.join("assets/minecraft/lang/en_us.json"), b"{}");
            write(
                resources.join("assets/minecraft/lang/deprecated.json"),
                b"{}",
            );
            write(
                resources
                    .join("assets")
                    .join(background)
                    .join("panorama_0.png"),
                placeholder,
            );
        }
    };
    let lines = std::cell::RefCell::new(Vec::new());
    let log = |line: String| lines.borrow_mut().push(line);
    let asset = |tag: &str, name: &str| {
        fs::read(resources_at(&versions.join(tag)).join("assets").join(name)).ok()
    };

    // Resources prepared without any of them: a folder without an asset store is skipped.
    release("v0.2.1", true);
    let data_file = horizon_platform::prepared_files::FILE_NAME;
    write(
        resources_at(&versions.join("v0.2.1")).join(data_file),
        b"older",
    );
    complete_assets_in(
        &versions,
        "v0.2.1",
        || vec![empty.clone(), store.clone()],
        &log,
    );
    // Written before them, it would answer "missing" for what was just added.
    assert!(!resources_at(&versions.join("v0.2.1"))
        .join(data_file)
        .exists());
    assert_eq!(
        *lines.borrow(),
        [
            "Built-in pack assets ready: 2 files, 0.0 MB",
            "Panorama assets ready: 7 files, 0.0 MB",
            "Font assets ready: 2 files, 0.0 MB",
            "Language assets ready: 2 files, 0.0 MB",
            "Sound assets ready: 1 files, 0.0 MB",
        ]
    );
    for (name, data) in &assets {
        assert_eq!(asset("v0.2.1", name).as_ref(), Some(data), "{name}");
    }
    // Nothing else is prepared again.
    let resources = resources_at(&versions.join("v0.2.1"));
    assert_eq!(fs::read(resources.join(RESOURCES_MANIFEST)).unwrap(), b"{}");

    // No asset store anywhere: one line each, the version stays prepared, and no second try.
    lines.borrow_mut().clear();
    release("v0.2.2", true);
    write(
        resources_at(&versions.join("v0.2.2")).join(data_file),
        b"kept",
    );
    complete_assets_in(&versions, "v0.2.2", || vec![empty.clone()], &log);
    complete_assets_in(&versions, "v0.2.2", || vec![empty.clone()], &log);
    // Nothing was added: its data file is still good.
    assert!(resources_at(&versions.join("v0.2.2"))
        .join(data_file)
        .exists());
    let what = lines
        .borrow()
        .iter()
        .map(|line| line.split(" not added: ").next().unwrap().to_string())
        .collect::<Vec<_>>();
    assert_eq!(
        what,
        [
            "v0.2.2: Programmer Art and High Contrast",
            "v0.2.2: The title panorama",
            "v0.2.2: The Unifont glyphs",
            "v0.2.2: The languages",
            "v0.2.2: The sounds",
        ]
    );
    assert!(resources_at(&versions.join("v0.2.2"))
        .join(RESOURCES_MANIFEST)
        .exists());
    assert_eq!(
        asset("v0.2.2", &format!("{background}/panorama_0.png")).as_deref(),
        Some(&placeholder[..])
    );

    // Only fonts missing: should_refill_own_store is true, complete_assets_in fills only fonts.
    lines.borrow_mut().clear();
    release("v0.2.4", true);
    for (name, data) in &assets {
        let path = resources_at(&versions.join("v0.2.4"))
            .join("assets")
            .join(name);
        write(path, data);
    }
    let font_json =
        resources_at(&versions.join("v0.2.4")).join("assets/minecraft/font/include/unifont.json");
    let font_zip = resources_at(&versions.join("v0.2.4")).join("assets/minecraft/font/unifont.zip");
    let _ = fs::remove_file(&font_json);
    let _ = fs::remove_file(&font_zip);
    let res_v4 = resources_at(&versions.join("v0.2.4"));
    assert_eq!(
        prepare::missing_extras(&res_v4),
        [("fonts", "the Unifont glyphs")]
    );
    assert!(should_refill_own_store(&store, &res_v4));
    complete_assets_in(
        &versions,
        "v0.2.4",
        || vec![empty.clone(), store.clone()],
        &log,
    );
    assert_eq!(*lines.borrow(), ["Font assets ready: 2 files, 0.0 MB"]);
    assert!(prepare::missing_extras(&res_v4).is_empty());
    assert!(!should_refill_own_store(&store, &res_v4));
    assert!(font_zip.is_file());

    // Not prepared, or complete: nothing to do, without even looking for a Minecraft folder.
    lines.borrow_mut().clear();
    release("v0.2.3", false);
    let unasked = || -> Vec<PathBuf> { unreachable!("no folder is needed") };
    complete_assets_in(&versions, "v0.2.3", unasked, &log);
    complete_assets_in(&versions, "v0.2.1", unasked, &log);
    assert!(lines.borrow().is_empty());
    assert!(!resources_at(&versions.join("v0.2.3")).exists());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn finds_the_app_bundle_around_the_binary() {
    let exe = Path::new("/Applications/Horizon.app/Contents/MacOS/horizon-launcher");
    assert_eq!(
        app_bundle(exe),
        Some(Path::new("/Applications/Horizon.app"))
    );
    assert_eq!(app_bundle(Path::new("/Users/me/horizon-launcher")), None);
    assert_eq!(
        app_bundle(Path::new("/x/Contents/MacOS/horizon-launcher")),
        None
    );
    let work = std::env::temp_dir().join(format!("horizon-find-app-{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(work.join("dist/Horizon.app/Contents/MacOS")).unwrap();
    assert_eq!(find_app(&work), Some(work.join("dist/Horizon.app")));
    let _ = fs::remove_dir_all(&work);
}

/// The whole update of an app bundle, as the release ships it: signed, zipped with `ditto`,
/// unpacked by the launcher, swapped in place of the installed one, still valid.
#[cfg(target_os = "macos")]
#[test]
fn an_app_bundle_updates_in_place() {
    use std::os::unix::fs::PermissionsExt;
    let work = std::env::temp_dir().join(format!("horizon-bundle-{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    let make = |dir: &Path, version: &str| {
        let app = dir.join("Horizon.app");
        fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        fs::create_dir_all(app.join("Contents/Resources")).unwrap();
        let bin = app.join("Contents/MacOS/horizon-launcher");
        // This test binary, not a system one: an ad-hoc re-signed arm64e system binary is killed on
        // GitHub's macOS 15 runners.
        fs::copy(std::env::current_exe().unwrap(), &bin).unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(app.join("Contents/Resources/version"), version).unwrap();
        fs::write(
            app.join("Contents/Info.plist"),
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict>\
             <key>CFBundleExecutable</key><string>horizon-launcher</string>\
             <key>CFBundleIdentifier</key><string>dev.horizon.test</string>\
             <key>CFBundlePackageType</key><string>APPL</string></dict></plist>\n",
        )
        .unwrap();
        let signed = Command::new("codesign")
            .args(["--force", "--sign", "-"])
            .arg(&app)
            .status()
            .unwrap();
        assert!(signed.success());
        app
    };
    let installed = make(&work.join("Applications"), "1.0.0");
    let release = make(&work.join("release"), "2.0.0");
    let zip = work.join("release.zip");
    let zipped = Command::new("ditto")
        .args(["-c", "-k", "--norsrc", "--noextattr", "--keepParent"])
        .arg(&release)
        .arg(&zip)
        .status()
        .unwrap();
    assert!(zipped.success());
    unpack(&zip, "release.zip", &work.join("unpacked")).unwrap();
    let new = find_app(&work.join("unpacked")).unwrap();
    replace_bundle(&new, &installed).unwrap();
    let version = fs::read_to_string(installed.join("Contents/Resources/version")).unwrap();
    assert_eq!(version, "2.0.0");
    let bin = installed.join("Contents/MacOS/horizon-launcher");
    assert!(
        // Lists no test and runs none.
        Command::new(&bin)
            // reexec_include_ignored: skip, `--list` names no real test and runs none
            .args(["--list", "--exact", "no test has this name"])
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap()
            .success(),
        "still executable"
    );
    let valid = Command::new("codesign")
        .args(["--verify", "--strict"])
        .arg(&installed)
        .status()
        .unwrap();
    assert!(valid.success(), "the updated bundle's signature holds");
    let left: Vec<_> = fs::read_dir(work.join("Applications"))
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(
        left,
        ["Horizon.app"],
        "nothing staged or moved aside is left"
    );

    // A bundle changed after it was signed is refused, and the installed one stays.
    let tampered = make(&work.join("tampered"), "3.0.0");
    fs::write(tampered.join("Contents/Resources/version"), "3.0.1").unwrap();
    assert!(replace_bundle(&tampered, &installed).is_err());
    let version = fs::read_to_string(installed.join("Contents/Resources/version")).unwrap();
    assert_eq!(version, "2.0.0");
    let left = fs::read_dir(work.join("Applications")).unwrap().count();
    assert_eq!(left, 1, "nothing staged is left");
    let _ = fs::remove_dir_all(&work);
}

#[test]
fn launcher_versions_read_from_the_binary() {
    assert_eq!(
        parse_version_output("horizon-launcher 0.1.5\n"),
        Some("0.1.5")
    );
    assert_eq!(parse_version_output("something else"), None);
    assert_eq!(parse_version_output(""), None);
    // This test binary is not a launcher: no version, so an update goes ahead.
    assert_eq!(
        installed_launcher_version(&std::env::current_exe().unwrap()),
        None
    );
    assert_eq!(
        installed_launcher_version(Path::new("/nonexistent/horizon-launcher")),
        None
    );
}

/// The launcher's file was replaced while it ran (an update from the command line, or an
/// earlier one): the next replacement still lands at the path it started from.
#[cfg(unix)]
#[test]
fn a_replaced_binary_is_replaced_again_at_its_path() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("horizon-launcher-replace-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("horizon-launcher");
    fs::write(&exe, "old").unwrap();
    // Another update swaps the file under the running launcher.
    fs::write(dir.join("other"), "other update").unwrap();
    // Set, not left to the umask: under 0002 the write makes it 0664 (#19730).
    fs::set_permissions(dir.join("other"), fs::Permissions::from_mode(0o644)).unwrap();
    fs::rename(dir.join("other"), &exe).unwrap();
    fs::write(dir.join("new"), "new").unwrap();
    replace_binary(&dir.join("new"), &exe, &|_| Ok(())).unwrap();
    assert_eq!(fs::read_to_string(&exe).unwrap(), "new");
    // The file there keeps its mode, made executable (the swapped-in one was 0644).
    assert_eq!(
        fs::metadata(&exe).unwrap().permissions().mode() & 0o777,
        0o755
    );
    // Gone altogether: it is put back, executable.
    fs::remove_file(&exe).unwrap();
    replace_binary(&dir.join("new"), &exe, &|_| Ok(())).unwrap();
    assert_eq!(fs::read_to_string(&exe).unwrap(), "new");
    assert_eq!(
        fs::metadata(&exe).unwrap().permissions().mode() & 0o777,
        0o755
    );
    // No temporary file is left beside it.
    let mut names: Vec<String> = fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["horizon-launcher", "new"]);
    let _ = fs::remove_dir_all(&dir);
}

/// A link already where the new launcher's copy goes is refused, not followed: the file it
/// points to stays as it is, and so does the link.
#[cfg(unix)]
#[test]
fn a_link_where_the_copy_goes_is_not_followed() {
    let dir = std::env::temp_dir().join(format!("horizon-launcher-link-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("elsewhere"), "kept").unwrap();
    let link = dir.join(format!(".{}", copy_name("horizon-launcher")));
    std::os::unix::fs::symlink(dir.join("elsewhere"), &link).unwrap();
    fs::write(dir.join("new"), "new").unwrap();
    let refused = copy_to_new(&dir.join("new"), &link).unwrap_err();
    assert_eq!(refused.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read_to_string(dir.join("elsewhere")).unwrap(), "kept");
    assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
    let _ = fs::remove_dir_all(&dir);
}

/// A version run that ends just before its limit still answers, though a process it left
/// behind holds its output a moment longer; one holding it for long doesn't hold the call.
#[cfg(unix)]
#[test]
fn a_version_run_that_ends_in_time_is_heard_out() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};
    let dir = std::env::temp_dir().join(format!("horizon-launcher-grace-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let script = dir.join("horizon-launcher");
    let holds = dir.join("holds");
    let body = "#!/bin/sh\necho 'horizon-launcher 0.2.109-mirror.4'\nsleep $(cat \"${0%/*}/holds\") &\nexit 0\n";
    // A parallel fork can inherit our writable descriptor until exec and
    // leave the new script busy. Open it only in the writer child.
    assert!(std::process::Command::new("sh")
        .args(["-c", r#"printf %s "$1" > "$2""#, "write-probe", body])
        .arg(&script)
        .status()
        .unwrap()
        .success());
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    // Started once without a limit: macOS checks a new script before its first start, which
    // takes half a second, or many when other new programs start too.
    fs::write(&holds, "0").unwrap();
    assert!(std::process::Command::new(&script)
        .output()
        .unwrap()
        .status
        .success());
    let run = |time: &str| {
        fs::write(&holds, time).unwrap();
        let started = Instant::now();
        let version =
            launcher_version_within(&script, Duration::from_millis(500), Duration::from_secs(3));
        (version, started.elapsed())
    };
    // Ends at once; its output closes 1 s later, after the 0.5 s limit but well within the
    // 3 s grace.
    let (version, _) = run("1");
    assert_eq!(version.as_deref(), Some("0.2.109-mirror.4"));
    // Its output stays open for 10 s: given up after the grace.
    let (version, took) = run("10");
    assert_eq!(version, None);
    assert!(took < Duration::from_secs(6), "{took:?}");
    let _ = fs::remove_dir_all(&dir);
}

/// A copy an earlier update left under its process's name (one that was killed, whose id this
/// process now has) doesn't stop the next replacement, and is left as it is.
#[test]
fn a_left_over_copy_does_not_stop_the_next_update() {
    let dir =
        std::env::temp_dir().join(format!("horizon-launcher-leftover-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("horizon-launcher");
    fs::write(&exe, "old").unwrap();
    let name = format!("horizon-launcher.update-{}", std::process::id());
    let left = dir.join(if cfg!(unix) { format!(".{name}") } else { name });
    fs::write(&left, "left over").unwrap();
    fs::write(dir.join("new"), "new").unwrap();
    replace_binary(&dir.join("new"), &exe, &|_| Ok(())).unwrap();
    assert_eq!(fs::read_to_string(&exe).unwrap(), "new");
    assert_eq!(fs::read_to_string(&left).unwrap(), "left over");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn pruning_keeps_the_newest_and_the_protected() {
    let tags = |t: &[&str]| t.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let installed = tags(&[
        "v0.2.91", "v0.2.90", "v0.2.88", "v0.2.85", "v0.2.80", "nightly",
    ]);
    assert_eq!(
        stale_versions(&installed, 2, &tags(&["v0.2.85"]), |_| false),
        tags(&["v0.2.88", "v0.2.80"])
    );
    // A protected version among the newest still leaves the newest `keep` in place.
    assert_eq!(
        stale_versions(&installed, 2, &tags(&["v0.2.91"]), |_| false),
        tags(&["v0.2.88", "v0.2.85", "v0.2.80"])
    );
    assert!(stale_versions(&installed, 9, &[], |_| false).is_empty());
}

fn in_cli_settings_home(test: &str) -> bool {
    if std::env::var_os("HORIZON_TEST_CLI_SETTINGS").is_some() {
        return true;
    }
    let root = tempfile::tempdir().unwrap();
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--include-ignored", "--exact", test])
        .env("HORIZON_TEST_CLI_SETTINGS", "1")
        .env("HORIZON_LAUNCHER_HOME", root.path().join("launcher"))
        .env("HORIZON_HOME", root.path().join("game"))
        .env(
            "HORIZON_LAUNCHER_LOCATION_FILE",
            root.path().join("location.json"),
        )
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "{stdout} {}",
        String::from_utf8_lossy(&output.stderr)
    );
    false
}

fn cli_release(tag: &str) -> Release {
    Release {
        tag: tag.into(),
        name: tag.into(),
        body: String::new(),
        date: String::new(),
        time: String::new(),
        asset: Some(("fixture".into(), 1)),
        withdrawn: false,
        prerelease: false,
        nightly: crate::nightly::date_of(tag).map(|_| "nightly".into()),
        minecraft: None,
    }
}

#[test]
fn reinstalling_a_held_build_leaves_the_selected_instance_alone() {
    use crate::instances;
    if !in_cli_settings_home(
        "backend::tests::reinstalling_a_held_build_leaves_the_selected_instance_alone",
    ) {
        return;
    }
    let old = "nightly-2026-11-21-aaaaaaa";
    let latest = "nightly-2026-11-22-bbbbbbb";
    let publish = |tag: &str| {
        fs::create_dir_all(version_dir(tag)).unwrap();
        fs::write(version_dir(tag).join(COMPLETE), "").unwrap();
    };
    publish(latest);
    let held = instances::create("Modded", None).unwrap();
    instances::edit_id(&held.id, |m| m.held.on = Some(old.into())).unwrap();
    let other = instances::create("Other", None).unwrap();
    instances::pin_installed_version(&other.id, Some(latest)).unwrap();
    instances::select(&other.id).unwrap();
    let install = |release: Release, fetch: fn(&Release) -> Result<(), String>| {
        install_tag_with(old, InstallMode::DownloadOnly, || Ok(vec![release]), fetch)
    };
    let mut withdrawn = cli_release(old);
    withdrawn.withdrawn = true;
    withdrawn.asset = None;
    assert!(install(withdrawn, |_| panic!("withdrawn")).is_err());
    assert!(install(cli_release(old), |_| Err("offline".into())).is_err());
    let target = || instances::find_id(&held.id).unwrap();
    assert_eq!(target().missing_pin(&installed()), Some(old));
    assert_eq!(instances::selected().version.as_deref(), Some(latest));
    install_tag_with(
        old,
        InstallMode::DownloadOnly,
        || Ok(vec![cli_release(old)]),
        |_| {
            publish(old);
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(target().resolve_version(None).unwrap(), old);
    assert!(target().follows_horizon());
    assert_eq!(instances::selected().id, other.id);
    assert_eq!(instances::selected().version.as_deref(), Some(latest));
}

fn update_with_settings(tag: &str, during: &[u8]) -> Result<String, String> {
    let path = data_dir().join("settings.json");
    let release = cli_release(tag);
    install_tag_with(
        tag,
        InstallMode::Update,
        || Ok(vec![release]),
        |_| {
            let dir = version_dir(tag);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join(COMPLETE), "").unwrap();
            fs::write(&path, during).unwrap();
            Ok(())
        },
    )
}

#[test]
fn cli_switches_preserve_unrelated_preferences() {
    if !in_cli_settings_home("backend::tests::cli_switches_preserve_unrelated_preferences") {
        return;
    }
    let path = data_dir().join("settings.json");
    fs::create_dir_all(data_dir()).unwrap();
    let mut expected = serde_json::json!({
        "selected": "v0.2.96", "following": null, "game_args": "--keep",
        "future_preference": {"enabled": true}, "cli_path": true
    });
    fs::write(&path, expected.to_string()).unwrap();
    let read = || serde_json::from_slice::<serde_json::Value>(&fs::read(&path).unwrap()).unwrap();

    Settings::set_cli_path(false).unwrap();
    expected["cli_path"] = false.into();
    assert_eq!(read(), expected);

    Settings::set_desktop_entry(true).unwrap();
    expected["desktop_entry"] = true.into();
    assert_eq!(read(), expected);
}

#[test]
fn cli_update_keeps_the_settings_saved_during_download() {
    if !in_cli_settings_home("backend::tests::cli_update_keeps_the_settings_saved_during_download")
    {
        return;
    }
    let path = data_dir().join("settings.json");
    let result = update_with_settings("v0.2.96", b"{");
    assert_eq!(fs::read_to_string(&path).unwrap(), "{");
    assert!(result.unwrap_err().contains("settings.json"));

    let mut latest = serde_json::json!({
        "selected": "v0.2.96", "prune_old_versions": false,
        "game_args": "--changed", "future_preference": {"enabled": true}
    });
    update_with_settings("v0.2.97", latest.to_string().as_bytes()).unwrap();
    latest["selected"] = "v0.2.97".into();
    latest["following"] = "v0.2.97".into();
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved, latest);

    let pick = r#"{"selected":"v0.2.96","following":null,"prune_old_versions":false}"#;
    update_with_settings("v0.2.98", pick.as_bytes()).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), pick);
}

#[test]
fn cli_rollback_rejects_malformed_settings_before_pruning() {
    if !in_cli_settings_home(
        "backend::tests::cli_rollback_rejects_malformed_settings_before_pruning",
    ) {
        return;
    }
    let older = "nightly-2026-11-18-dd67b76";
    let rollback = "nightly-2026-11-19-f00125f";
    let newest = "nightly-2026-11-20-0a875da";
    // The automatic Nightly is eligible for Nightly cleanup, the third release for pruning.
    let previous = [older, newest, "v0.2.96", "v0.2.97", "v0.2.98"];
    for tag in previous {
        let dir = version_dir(tag);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(CLIENT), b"pre-holder game").unwrap();
        fs::write(dir.join(COMPLETE), "").unwrap();
    }
    mark_auto_installed(older).unwrap();
    let path = data_dir().join("settings.json");
    let broken = br#"{"prune_old_versions":false,"#;
    let result = update_with_settings(rollback, broken);
    assert_eq!(fs::read(&path).unwrap(), broken);
    for tag in previous {
        assert!(is_installed(tag), "{tag} was removed after a failed read");
        assert_eq!(
            fs::read(version_dir(tag).join(CLIENT)).unwrap(),
            b"pre-holder game"
        );
    }
    assert!(result.unwrap_err().contains("settings.json"));

    // The valid rollback still leaves a follower on the newer Nightly.
    let pick =
        format!(r#"{{"selected":"{newest}","following":"{newest}","prune_old_versions":false}}"#);
    update_with_settings(rollback, pick.as_bytes()).unwrap();
    assert_eq!(fs::read_to_string(path).unwrap(), pick);
}

#[test]
fn manual_install_changes_only_the_instance_selected_when_it_started() {
    use crate::instances;
    if std::env::var_os("HORIZON_TEST_MANUAL_INSTALL").is_none() {
        let root = tempfile::tempdir().unwrap();
        assert!(Command::new(std::env::current_exe().unwrap())
            .args([
                "--include-ignored",
                "--exact",
                "backend::tests::manual_install_changes_only_the_instance_selected_when_it_started"
            ])
            .env("HORIZON_TEST_MANUAL_INSTALL", "1")
            .env("HORIZON_LAUNCHER_HOME", root.path().join("launcher"))
            .env("HORIZON_HOME", root.path().join("game"))
            .env(
                "HORIZON_LAUNCHER_LOCATION_FILE",
                root.path().join("location.json")
            )
            .status()
            .unwrap()
            .success());
        return;
    }
    let (old, newer, newest) = ("v0.2.90", "v0.2.97", "v0.3.0");
    let marker = |tag: &str| -> std::io::Result<()> {
        let dir = version_dir(tag);
        fs::create_dir_all(&dir)?;
        fs::write(dir.join(CLIENT), b"pre-holder game")?;
        fs::write(dir.join(COMPLETE), "")
    };
    marker(newer).unwrap();
    marker(newest).unwrap();
    let first = instances::create("First", None).unwrap();
    let second = instances::create("Second", None).unwrap();
    instances::pin_installed_version(&second.id, Some(newest)).unwrap();
    let install = |tag: &str, while_downloading: &dyn Fn()| {
        instances::select(&first.id).unwrap();
        let release = Release {
            tag: tag.into(),
            name: tag.into(),
            body: String::new(),
            date: String::new(),
            time: String::new(),
            asset: Some(("fixture".into(), 1)),
            withdrawn: false,
            prerelease: false,
            nightly: None,
            minecraft: None,
        };
        install_tag_with(
            tag,
            InstallMode::Select,
            || Ok(vec![release]),
            |release| {
                instances::select(&second.id)?;
                while_downloading();
                marker(&release.tag).map_err(|e| e.to_string())
            },
        )
        .unwrap()
    };
    assert_eq!(install(old, &|| {}), old);
    assert_eq!(
        instances::find(&first.id).unwrap().version.as_deref(),
        Some(old)
    );
    assert_eq!(instances::selected().version.as_deref(), Some(newest));
    assert_eq!(install(newest, &|| {}), newest);
    assert_eq!(instances::find(&first.id).unwrap().version, None);
    assert_eq!(instances::selected().version.as_deref(), Some(newest));

    // The old build was eligible for pruning once the original instance stopped playing it.
    assert!(!is_installed(old));
    let delete_first = || fs::remove_dir_all(&first.home).unwrap();
    let replace_first = || {
        delete_first();
        let replacement = instances::create("First", None).unwrap();
        assert_eq!(replacement.id, first.id);
        instances::manual_install_target(replacement.id).unwrap();
    };
    assert_eq!(install(old, &replace_first), old);
    assert_eq!(instances::find(&first.id).unwrap().version, None);
    assert_eq!(instances::selected().version.as_deref(), Some(newest));
    assert!(is_installed(old));

    assert_eq!(install(old, &delete_first), old);
    assert!(instances::find(&first.id).is_err());
    assert_eq!(instances::selected().version.as_deref(), Some(newest));
    assert!(is_installed(old));
}

#[test]
fn pruning_rechecks_candidates_after_an_instance_pins_one() {
    let Some(root) = std::env::var_os("PRUNE_INSTANCE_TEST_ROOT") else {
        let root = tempfile::tempdir().unwrap();
        assert!(Command::new(std::env::current_exe().unwrap())
            .args([
                "--include-ignored",
                "--exact",
                "backend::tests::pruning_rechecks_candidates_after_an_instance_pins_one"
            ])
            .env("PRUNE_INSTANCE_TEST_ROOT", root.path())
            .env("HORIZON_LAUNCHER_HOME", root.path())
            .env("HORIZON_HOME", root.path().join("game"))
            .env(
                "HORIZON_LAUNCHER_LOCATION_FILE",
                root.path().join("location.json")
            )
            .status()
            .unwrap()
            .success());
        return;
    };
    let latest = "nightly-2026-11-22-aaaaaaa";
    let newly_pinned = "nightly-2026-11-21-bbbbbbb";
    let unused = "nightly-2026-11-20-ccccccc";
    for tag in [latest, newly_pinned, unused] {
        let dir = version_dir(tag);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(COMPLETE), b"").unwrap();
        fs::write(dir.join(CLIENT), b"pre-holder game").unwrap();
        mark_auto_installed(tag).unwrap();
    }
    let installed = installed();
    let protected = crate::instances::protected_versions(&installed, &Settings::default()).unwrap();
    let candidates = stale_versions(&installed, 1, &protected, auto_installed);
    assert_eq!(candidates, [newly_pinned, unused]);

    crate::instances::use_version_for(crate::instances::DEFAULT, newly_pinned).unwrap();
    assert_eq!(prune_versions(candidates), [unused]);
    assert!(version_dir(newly_pinned).join(COMPLETE).is_file());
    assert!(!PathBuf::from(root).join("versions").join(unused).exists());
}

#[test]
fn pruning_removes_unused_nightlies_when_the_instance_follows_updates() {
    let installed = [
        "nightly-2026-11-05-f319701",
        "nightly-2026-11-04-6475f62",
        "nightly-2026-11-03-f42ef42",
        "nightly-2026-10-31-d91cab6",
    ]
    .map(String::from);
    // The default instance follows the selected version, so it adds no pin.
    let protected = [installed[0].clone()];
    assert_eq!(
        stale_versions(&installed, 2, &protected, |_| true),
        ["nightly-2026-11-03-f42ef42", "nightly-2026-10-31-d91cab6"]
    );
}

#[test]
fn pruning_keeps_selected_and_instance_pinned_nightlies() {
    let installed = [
        "nightly-2026-11-05-f319701",
        "nightly-2026-11-04-6475f62",
        "nightly-2026-11-03-f42ef42",
        "nightly-2026-11-01-c9d474d",
        "nightly-2026-10-31-d91cab6",
    ]
    .map(String::from);
    // A manual selection and a different instance's pin both survive the keep limit.
    let protected = [installed[2].clone(), installed[4].clone()];
    assert_eq!(
        stale_versions(&installed, 1, &protected, |_| true),
        ["nightly-2026-11-04-6475f62", "nightly-2026-11-01-c9d474d"]
    );
    assert!(stale_versions(&installed, 5, &protected, |_| true).is_empty());
}

#[test]
fn pruning_keeps_releases_separate_from_nightlies_and_local_builds() {
    let installed = [
        "native-local-build",
        "imported-2026-11-05-abcdef0",
        "nightly-2026-11-05-f319701",
        "nightly-2026-11-04-6475f62",
        "v0.2.91",
        "v0.2.90",
    ]
    .map(String::from);
    assert!(stale_versions(&installed, 2, &[], |_| true).is_empty());
    assert_eq!(
        stale_versions(&installed, 1, &[], |_| true),
        ["nightly-2026-11-04-6475f62", "v0.2.90"]
    );
}

#[test]
fn pruning_preserves_manual_and_legacy_nightlies() {
    let root = std::env::temp_dir().join(format!("horizon-prune-origin-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let installed = [
        "nightly-2026-11-05-aaaaaaa", // automatically updated, selected
        "nightly-2026-11-04-bbbbbbb", // installed manually
        "nightly-2026-11-03-ccccccc", // automatically updated
        "nightly-2026-11-02-ddddddd", // from an older launcher; origin unknown
        "nightly-2026-11-01-eeeeeee", // automatically updated
    ]
    .map(String::from);
    for tag in [&installed[0], &installed[2], &installed[4]] {
        let dir = root.join(tag);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(AUTO_INSTALLED), "").unwrap();
    }
    let auto = |tag: &str| root.join(tag).join(AUTO_INSTALLED).is_file();
    assert_eq!(
        stale_versions(&installed, 2, &[installed[0].clone()], auto),
        [installed[4].clone()]
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn crash_reports_are_found_and_summarised() {
    let dir = std::env::temp_dir().join(format!("horizon-launcher-crash-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let start = std::time::SystemTime::now() - std::time::Duration::from_secs(2);
    assert!(crash_report_in_since(&dir, start).is_none());
    fs::create_dir_all(&dir).unwrap();
    let report = "---- Horizon Crash Report ----\n// Details below.\n\nTime: 2026-10-14 09:05:07\nDescription: Unexpected error\n\npanicked at src/game.rs:10:5:\nboom\n\t0: horizon_client::game::frame\n";
    fs::write(dir.join("crash-2026-10-14_09.05.07-client.txt"), report).unwrap();
    fs::write(dir.join("notes.txt"), "x").unwrap();
    assert_eq!(
        crash_report_in_since(&dir, start).unwrap(),
        dir.join("crash-2026-10-14_09.05.07-client.txt")
    );
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
    assert!(crash_report_in_since(&dir, later).is_none());
    assert_eq!(
        crash_summary(report).as_deref(),
        Some("panicked at src/game.rs:10:5: boom")
    );
    assert_eq!(crash_summary("no report"), None);
    let stale = "Description: Horizon crashed\n\nresources do not match Horizon's pinned data version\nPrepare resources with the launcher, or: horizon-prepare --prepare\n\n\tat main\n";
    assert!(crash_needs_prepare(&crash_summary(stale).unwrap()));
    assert!(crash_needs_prepare("Run horizon-prepare again"));
    assert!(crash_needs_prepare(
        "assets/minecraft/textures/colormap/grass.png: entity not found"
    ));
    assert!(!crash_needs_prepare("panicked at src/game.rs:10:5: boom"));
    let log = dir.join("latest.log");
    fs::write(&log, "a\nb\nc\n").unwrap();
    assert_eq!(tail_of(&log, 2).unwrap(), "b\nc\n");
    assert_eq!(tail_of(&log, 100).unwrap(), "a\nb\nc\n");
    assert!(tail_of(&dir.join("missing.log"), 5).is_err());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn plain_notes() {
    let text =
        markdown_to_text("# Title\n\nSome *words* and [a link](https://x.y).\n\n- one\n- two\n");
    assert_eq!(
        text,
        "Title\n\nSome words and a link (https://x.y).\n\n- one\n- two\n"
    );
}

#[test]
fn the_game_does_not_inherit_the_launchers_renderer_workarounds() {
    let mut cmd = Command::new("true");
    cmd.env("GALLIUM_DRIVER", "llvmpipe")
        .env("LIBGL_ALWAYS_SOFTWARE", "1")
        .env("WEBKIT_DISABLE_DMABUF_RENDERER", "1")
        .env("WEBKIT_DISABLE_COMPOSITING_MODE", "1")
        .env("PIPEWIRE_PROPS", "kept");
    strip_launcher_render_env(&mut cmd);
    let envs = cmd.get_envs().collect::<std::collections::HashMap<_, _>>();
    for key in LAUNCHER_RENDER_ENV {
        assert_eq!(envs.get(OsStr::new(key)), Some(&None), "{key} is removed");
    }
    // Only the launcher's own workarounds go: the rest of the environment still reaches the game.
    assert_eq!(
        envs.get(OsStr::new("PIPEWIRE_PROPS")),
        Some(&Some(OsStr::new("kept")))
    );
}

/// A player deleted a version's folder while the window was open: Prepare and Play refuse
/// with one sentence, never the folder's OS error, and the window's list and selection are
/// read again from the disk.
#[test]
fn a_version_deleted_while_the_window_is_open_is_refused_and_the_list_refreshed() {
    let scratch = tempfile::tempdir().unwrap();
    let versions = scratch.path().join("versions");
    for tag in ["scratch-a", "scratch-b"] {
        fs::create_dir_all(versions.join(tag)).unwrap();
        fs::write(versions.join(tag).join(COMPLETE), b"").unwrap();
    }
    let mut settings = Settings {
        selected: Some("scratch-a".into()),
        ..Settings::default()
    };
    assert_eq!(gone_from(&versions, &["scratch-a"]), None);

    fs::remove_dir_all(versions.join("scratch-a")).unwrap();
    let (gone, installed) = gone_from(&versions, &["scratch-a", "scratch-b"]).unwrap();
    assert_eq!(gone, "scratch-a");
    assert_eq!(installed, ["scratch-b"]);
    settings.keep_installed_selection(&installed);
    assert_eq!(settings.selected.as_deref(), Some("scratch-b"));

    // Back before Reinstall was pressed (another process replacing it): the list again.
    assert_eq!(installed_again_in(&versions, "scratch-a"), None);
    fs::create_dir_all(versions.join("scratch-a")).unwrap();
    fs::write(versions.join("scratch-a").join(COMPLETE), b"").unwrap();
    let mut again = installed_again_in(&versions, "scratch-a").unwrap();
    again.sort();
    assert_eq!(again, ["scratch-a", "scratch-b"]);

    // The whole `versions` folder gone: nothing left to select.
    fs::remove_dir_all(&versions).unwrap();
    let (gone, installed) = gone_from(&versions, &["scratch-b"]).unwrap();
    assert_eq!((gone.as_str(), installed.len()), ("scratch-b", 0));

    // Prepare itself, for a version not on the disk (the command line, or a delete while
    // the window's check was already past): the sentence, not `canonicalize`'s error.
    let error = preparer(
        "deleted-scratch-version",
        scratch.path(),
        MinecraftFrom::Install,
        &|_| {},
        &prepare_job::Stop::Window(&std::sync::atomic::AtomicBool::new(false)),
    )
    .err()
    .unwrap();
    assert_eq!(
        error,
        "deleted-scratch-version is no longer on this computer."
    );
}

/// The only folders with the game lack one of its libraries and the download from Mojang
/// failed: one sentence naming the library, and the window offers the download again.
#[test]
fn incomplete_minecraft_files_name_the_library_and_offer_the_download() {
    let _guard = MOJANG_OFFERED_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let download = "\n  • Downloading 26.3 from Mojang needs your Microsoft account";
    let chosen = Path::new("chosen");
    let checked = vec![(chosen.to_path_buf(), "no Minecraft 26.3 client jar".into())];
    let error = incomplete_or_not_found(
        "26.3",
        &checked,
        chosen,
        Some("azure-json-1.4.0.jar".into()),
        download,
    );
    assert_eq!(
        error,
        "Your Minecraft 26.3 files are incomplete (azure-json-1.4.0.jar is missing). \
         Downloading 26.3 from Mojang needs your Microsoft account"
    );
    assert!(prepare_offers_mojang());
    // Nothing found at all: every folder looked in, as before.
    let error = incomplete_or_not_found("26.3", &checked, chosen, None, download);
    assert!(
        error.starts_with("Minecraft 26.3 was not found."),
        "{error}"
    );
    assert!(error.ends_with(download), "{error}");
}

#[test]
fn a_full_log_still_gives_the_lines_after_a_command() {
    let mut log = KeptLog::default();
    log.push("Starting".into());
    let before = log.seen();
    log.push("Done".into());
    assert_eq!(log.since(before), ["Done"]);
    for line in 0..LOG_KEEP * 2 {
        log.push(line.to_string());
    }
    assert_eq!(log.tail(usize::MAX).len(), LOG_KEEP);
    let before = log.seen();
    assert!(log.since(before).is_empty());
    log.push("There are 0 of a max of 20 players online:".into());
    assert_eq!(
        log.since(before),
        ["There are 0 of a max of 20 players online:"]
    );
    assert_eq!(log.since(0).len(), LOG_KEEP);
}

#[test]
fn a_poisoned_log_and_exit_slots_recover() {
    let child = Command::new(std::env::current_exe().unwrap())
        .arg("--list")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let logged = Logged {
        running: Running {
            child: Arc::new(Mutex::new(child)),
            stdin: None,
            told: Arc::default(),
        },
        log: Arc::new(Mutex::new(KeptLog {
            lines: ["one".to_owned()].into(),
            seen: 1,
        })),
        exit: Arc::new(Mutex::new(Some(Ok(())))),
    };
    poison_lock(&logged.log);
    assert_eq!(logged.tail(10), ["one".to_owned()]);
    poison_lock(&logged.exit);
    assert_eq!(logged.finished(), Some(Ok(())));
    poison_lock(&logged.running.child);
    assert!(logged
        .running
        .child
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .try_wait()
        .is_ok());
    // Reaped above, so killing it signals nothing.
    logged.running.kill();
}

#[test]
fn eula_agreed_follows_java_properties_semantics() {
    let dir = std::env::temp_dir().join(format!("horizon-eula-parse-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let check = |text: &[u8]| {
        fs::write(dir.join("eula.txt"), text).unwrap();
        eula_agreed(&dir)
    };
    assert!(check(b"eula=true\n"));
    assert!(check(b"eula = true\n"));
    assert!(check(b"eula:true\n"));
    assert!(check(b"eula TRUE\n"));
    assert!(check(b"# comment\neula=true\n"));
    // A comment ending in a backslash does not continue: the next line still counts.
    assert!(check(b"# comment\\\neula=true\n"), "comment continuation");
    assert!(
        check(b"! comment\\\neula=true\n"),
        "bang comment continuation"
    );
    assert!(
        !check(b"eula=true\neula=false\n"),
        "the last occurrence wins"
    );
    assert!(!check(b"eula=false\n"));
    assert!(!check(b"#eula=true\n"));
    assert!(!check(b"eula=yes\n"));
    assert!(!check(b"other=true\n"));
    // A continued line joins: the eula on the next physical line is part of `other`.
    assert!(!check(b"other=x\\\neula:true\n"));
    assert!(
        check(b"eula=tr\\\n u\\\n e\n"),
        "multi-segment continuation"
    );
    // CRLF line endings: a continuation before CRLF still joins, and plain CRLF
    // entries parse like LF ones.
    assert!(
        !check(b"other=x\\\r\neula:true\r\n"),
        "CRLF continuation joins"
    );
    assert!(check(b"eula=true\r\n"), "CRLF entry");
    assert!(check(b"# comment\\\r\neula=true\r\n"), "CRLF comment");
    // A bare key overrides with an empty value.
    assert!(!check(b"eula:true\neula\n"));
    assert!(check(b"eula\neula=true\n"));
    // Escaped keys decode before comparing.
    assert!(!check(b"eula:true\neul\\u0061=false\n"));
    // Trailing space is part of the value.
    assert!(!check(b"eula:true \n"));
    assert!(check(b"eula:true\n"));
    // Latin-1 bytes the UTF-8 reader refused are fine here.
    assert!(check(b"eula=true\n# caf\xe9\n"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn agreeing_to_the_eula_never_writes_into_an_instance() {
    let root = std::env::temp_dir().join(format!("horizon-eula-instance-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let (game, data) = (root.join("horizon"), root.join("launcher"));
    let alpha = game.join("instances/alpha");
    fs::create_dir_all(&alpha).unwrap();
    fs::write(alpha.join("options.txt"), "fov:90\n").unwrap();
    let refused = agree_eula_in(&alpha, &game, &data).unwrap_err();
    assert!(refused.contains("alpha"), "{refused}");
    assert!(!alpha.join("eula.txt").exists());
    assert_eq!(
        fs::read_to_string(alpha.join("options.txt")).unwrap(),
        "fov:90\n"
    );
    // The default instance's folder itself is refused the same way.
    let refused = agree_eula_in(&game, &game, &data).unwrap_err();
    assert!(refused.contains("Horizon"), "{refused}");
    assert!(!game.join("eula.txt").exists());
    #[cfg(unix)]
    {
        // `missing/../alias`: making `missing` would traverse `..` onto the link and
        // write into alpha. Refused before anything is created.
        let safe = root.join("safe");
        fs::create_dir_all(&safe).unwrap();
        std::os::unix::fs::symlink(&alpha, safe.join("alias")).unwrap();
        let via = safe.join("missing/../alias");
        let refused = agree_eula_in(&via, &game, &data).unwrap_err();
        assert!(refused.contains("alpha"), "{refused}");
        assert!(!safe.join("missing").exists());
        assert!(!alpha.join("eula.txt").exists());
    }
    // An ordinary server folder outside the instances still agrees and writes.
    let server = root.join("servers/mine");
    agree_eula_in(&server, &game, &data).unwrap();
    assert!(eula_agreed(&server));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_server_command_refuses_the_game_home_and_builds_elsewhere() {
    let refused = server_command("nightly", &game_home()).unwrap_err();
    assert!(refused.contains("Horizon"), "{refused}");
    let folder = std::env::temp_dir().join(format!("horizon-server-folder-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    assert!(server_command("nightly", &folder).is_ok());
    let _ = fs::remove_dir_all(&folder);
}
