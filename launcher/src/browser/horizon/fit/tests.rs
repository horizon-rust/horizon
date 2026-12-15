use super::*;
use crate::browser::horizon::tests::sample;
use horizon_platform::mod_package::mod_surface::uses;
use std::io::Write;

const ID: &str = "coords_hud";
const PLAYED: &str = "1111111111111111111111111111111111111111";
const OTHER: &str = "2222222222222222222222222222222222222222";
const PIN: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const MIXINS: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn browser(index: Index, build: LocalFit) -> Browser {
    Browser {
        loaded: Loaded {
            index: Arc::new(index),
            files: Files::LOCAL,
            at: Instant::now(),
        },
        build: Some(build),
        others: std::cell::OnceCell::from(BTreeMap::new()),
    }
}

fn native(dir: &Path, version: &str, hash: &str) -> Index {
    let mut index = sample();
    let p = &mut index.projects[0];
    p.kind = index::Kind::NativeMod;
    p.key = None;
    let v = &mut p.versions[0];
    let path = dir.join(format!("{version}.hmod"));
    let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
    for (name, text) in [
        ("Cargo.toml", format!("[package]\nname='{ID}'\nversion='{version}'\n[dependencies]\nhorizon-mod-api={{ path = '.horizon/sdk/api/crates/horizon-mod-api' }}\n")),
        ("src/lib.rs", "compile_error!(\"the browser must not compile me\");".into()),
        ("horizon-mod.toml", format!("id='{ID}'\nname='HUD'\nversion='{version}'\napi='0.2'\ncapabilities=['registries']\n[native]\ngame='{GAME}'\nhorizon='{PIN}'\nmixins='{MIXINS}'\n")),
        (uses::USES_FILE, serde_json::json!({"schema":uses::USES_SCHEMA, "made_for":PIN, "entries":[{"id":"fn:give", "hash":hash}]}).to_string()),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
    v.api = format!("native-1/{PIN}/{MIXINS}");
    v.version = version.into();
    v.game = GAME.into();
    v.side = None;
    v.capabilities = Default::default();
    v.requires.clear();
    v.file.name = "hud.hmod".into();
    v.file.url = format!("file://{}", path.display());
    v.file.size = fs::metadata(&path).unwrap().len();
    v.file.sha256 = index::sha256_file(&path).unwrap();
    v.file.signature = None;
    index::check_file(
        &index,
        &index.projects[0],
        &index.projects[0].versions[0],
        &path,
    )
    .unwrap();
    index
}

#[test]
fn a_verified_gap_becomes_offerable_without_installing_and_the_cache_tracks_file_build_and_sdk() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut page = browser(
        native(root, "1.0.0", "match"),
        LocalFit::for_registry_test(root, PLAYED, "match"),
    );
    let initial = page.about(ID, false).unwrap();
    assert!(initial.checking && initial.offer.is_none());
    assert_eq!(initial.verdict, Verdict::Unchecked);
    assert!(page.offer(ID).is_none());
    let checked = page.about(ID, true).unwrap();
    assert_eq!(checked.verdict, Verdict::Fits);
    let offer = checked.offer.unwrap();
    assert!(offer.native());
    assert!(!root.join("horizon-native-mods").exists());
    fs::remove_file(root.join("1.0.0.hmod")).unwrap();
    assert_eq!(page.offer(ID).as_ref(), Some(&offer));
    assert_eq!(page.about(ID, true).unwrap().verdict, Verdict::Fits);
    let original = page.build.replace(LocalFit::for_registry_test(
        &root.join("new"),
        OTHER,
        "match",
    ));
    assert!(page.offer(ID).is_none());
    assert_eq!(page.about(ID, true).unwrap().verdict, Verdict::Unchecked);
    page.build = Some(LocalFit::for_registry_test(
        &root.join("replacement"),
        PLAYED,
        "other",
    ));
    assert!(page.offer(ID).is_none());
    page.build = original;
    assert_eq!(page.offer(ID).as_ref(), Some(&offer));
    page.loaded.index = Arc::new(native(root, "1.0.0", "changed"));
    assert!(page.offer(ID).is_none());
    assert_eq!(page.about(ID, true).unwrap().verdict, Verdict::Incompatible);
    fs::remove_file(root.join("1.0.0.hmod")).unwrap();
    assert_eq!(
        page.about(ID, false).unwrap().verdict,
        Verdict::Incompatible
    );
}

#[test]
fn only_the_newest_eligible_release_is_checked_and_rows_distinguish_all_three_outcomes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut index = native(root, "2.0.0", "changed");
    let mut old = native(root, "1.2.0", "right")
        .projects
        .remove(0)
        .versions
        .remove(0);
    let mut revoked = old.clone();
    revoked.version = "3.0.0".into();
    revoked.file.sha256 = "f".repeat(64);
    index.revoked.push(index::Revoked {
        id: ID.into(),
        sha256: Some(revoked.file.sha256.clone()),
        reason: "withdrawn".into(),
        date: "2026-10-10".into(),
    });
    let versions = &mut index.projects[0].versions;
    versions.insert(0, revoked);
    versions.push(old.clone());
    old.api = format!("native-1/{OTHER}/{MIXINS}");
    old.version = "0.9.0".into();
    versions.push(old);
    let page = browser(index, LocalFit::for_registry_test(root, PLAYED, "right"));
    let result = page.about(ID, true).unwrap();
    assert_eq!(result.verdict, Verdict::Incompatible);
    assert!(result.offer.is_none());
    let index = &page.loaded.index;
    let p = index.project(ID).unwrap();
    let row = |i| version_of(index, p, &p.versions[i]);
    let report = result.report(&row(1)).unwrap();
    assert_eq!(report.target, "Built for aaaaaaa");
    let details = report.details();
    assert!(details.contains("Fits: aaaaaaa"), "{details}");
    assert!(
        details.contains("Doesn't fit: 1111111 (selected)"),
        "{details}"
    );
    assert!(details.contains("Unchecked: 2222222"), "{details}");
    assert_eq!(result.report(&row(2)).unwrap().verdict, Verdict::Unchecked);
    assert_eq!(result.report(&row(0)).unwrap().verdict, Verdict::Unchecked);
}

#[test]
fn failed_verification_is_not_a_verdict_and_revocation_overrides_a_cached_fit() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut page = browser(
        native(root, "3.1.0", "same"),
        LocalFit::for_registry_test(root, PLAYED, "same"),
    );
    let path = root.join("3.1.0.hmod");
    let bytes = fs::read(&path).unwrap();
    fs::write(&path, vec![0; bytes.len()]).unwrap();
    assert_eq!(page.about(ID, true).unwrap().verdict, Verdict::Unchecked);
    fs::write(&path, bytes).unwrap();
    assert!(page.about(ID, true).unwrap().offer.is_some());
    Arc::make_mut(&mut page.loaded.index).projects[0].key = sample().projects[0].key.clone();
    assert!(page.offer(ID).is_none());
    assert_eq!(page.about(ID, true).unwrap().verdict, Verdict::Unchecked);
    let index = Arc::make_mut(&mut page.loaded.index);
    index.projects[0].key = None;
    index.revoked.push(index::Revoked {
        id: ID.into(),
        sha256: None,
        reason: "withdrawn".into(),
        date: "2026-10-10".into(),
    });
    assert!(page.offer(ID).is_none());
}

#[test]
fn an_exact_pin_needs_no_download_but_an_unverified_source_or_damaged_surface_cannot_fill_a_gap() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut page = browser(
        native(root, "1.5.0", "valid"),
        LocalFit::for_registry_test(root, PLAYED, "valid"),
    );
    page.loaded.files = Files::default();
    assert!(!page.about(ID, false).unwrap().checking);
    assert_eq!(page.about(ID, true).unwrap().verdict, Verdict::Unchecked);
    page.loaded.files = Files::LOCAL;
    fs::write(
        root.join("kept").join(PLAYED).join("surface.json"),
        "invalid",
    )
    .unwrap();
    assert_eq!(page.about(ID, true).unwrap().verdict, Verdict::Unchecked);
    fs::remove_file(root.join("1.5.0.hmod")).unwrap();
    page.build = Some(LocalFit::for_registry_test(root, PIN, "different"));
    let about = page.about(ID, false).unwrap();
    assert!(!about.checking);
    assert!(about.offer.unwrap().native());
}

#[test]
fn a_content_mod_needs_the_selected_builds_api_not_a_package_or_a_registry_build_listing() {
    let dir = tempfile::tempdir().unwrap();
    let mut index = sample();
    index.projects[0].versions[0].file.url = "file:///not-downloaded.hmod".into();
    let mut page = browser(
        index,
        LocalFit::for_registry_test(dir.path(), PLAYED, "same"),
    );
    let result = page.about(ID, true).unwrap();
    assert_eq!(result.verdict, Verdict::Fits);
    assert!(!result.offer.unwrap().native());
    assert!(result
        .lines
        .iter()
        .any(|line| line == "Built for content API 0.2"));
    page.build.as_mut().unwrap().content_api = Some("0.1".into());
    assert_eq!(page.about(ID, true).unwrap().verdict, Verdict::Incompatible);
    assert!(page.offer(ID).is_none());
    page.build = None;
    assert_eq!(page.about(ID, true).unwrap().verdict, Verdict::Unchecked);
}
