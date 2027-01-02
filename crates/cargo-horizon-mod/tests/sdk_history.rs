//! Exercise both commands against a signed local mirror, then only their verified cache.
use horizon_mod_package::{manifest::MANIFEST, sdk};
use horizon_release_sign::{SDK_KEY_VAR, SIGNATURE, SUMS, SigningKey, sums_file};
use mod_surface::{Counterparts, Hook, HookContract, HookEngine, HookKind, Side, Surface};
use sha2::{Digest, Sha256};
use std::{fs, path::Path, process::Command};

const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const C: &str = "cccccccccccccccccccccccccccccccccccccccc";
const COMPATIBLE: &str = "dddddddddddddddddddddddddddddddddddddddd";

fn release(root: &Path, key: &SigningKey, build: &str, previous: Option<&str>, steps: &[&str]) {
    let hooks = if build == C {
        vec![]
    } else {
        vec![Hook::new(
            "hook:example_event",
            "Example",
            HookEngine::default(),
            Counterparts::default(),
            HookContract {
                version: if build == B { 2 } else { 1 },
                side: Side::Server,
                contract: HookKind::Listen,
                scope: None,
                cancellable: None,
                context: None,
                host: None,
                owner: None,
                answered_by_mod: false,
                arguments: vec![],
                output: None,
                refs: vec![],
            },
        )]
    };
    let surface = Surface::new(
        hooks,
        vec![],
        vec![],
        vec![],
        vec![],
        vec![],
        vec![],
        vec![],
    );
    release_surface(root, key, build, previous, steps, &surface);
}

fn release_surface(
    root: &Path,
    key: &SigningKey,
    build: &str,
    previous: Option<&str>,
    steps: &[&str],
    surface: &Surface,
) {
    let folder = root.join(format!("sdk-{build}"));
    fs::create_dir_all(&folder).unwrap();
    fs::write(
        folder.join("surface.json"),
        serde_json::to_vec(surface).unwrap(),
    )
    .unwrap();
    fs::write(
        folder.join("api-source.tar.xz"),
        include_bytes!("../../horizon-mod-package/src/sdk/fixture.tar.xz"),
    )
    .unwrap();
    let slice = folder.join("runtime-x86_64-unknown-linux-gnu.tar.xz");
    fs::write(&slice, b"compiled").unwrap();
    let info = sdk::Build {
        commit: build.into(),
        game: if build == COMPATIBLE {
            "28.1"
        } else {
            sdk::GAME
        }
        .into(),
        date: "2026-12-01".into(),
        nightly: None,
    };
    let mut index = sdk::Index::of_folder(&folder, info, "1.99.1".into()).unwrap();
    index.surface.previous = previous.map(str::to_owned);
    for step in steps {
        index.surface.notes.push(sdk::ChangeNote {
            ids: vec!["hook:example_event".into()],
            why: format!("Reason for {step}"),
            migrate: Some(step.to_string()),
        });
    }
    let bytes = index.to_json();
    fs::write(folder.join(sdk::INDEX), &bytes).unwrap();
    let sums = sums_file(&[(
        sdk::INDEX.into(),
        format!("{:x}", Sha256::digest(bytes.as_bytes())),
    )]);
    fs::write(folder.join(SUMS), &sums).unwrap();
    fs::write(
        folder.join(SIGNATURE),
        key.sign(&format!("sdk-{build}"), sums.as_bytes()),
    )
    .unwrap();
    fs::remove_file(slice).unwrap();
}

#[test]
#[ignore = "daily"]
fn compatible_only_preserves_pins_when_cargo_names_a_different_sdk_source() {
    let project = tempfile::tempdir().unwrap();
    for native in [true, false] {
        let root = project.path().join(if native { "native" } else { "wasm" });
        fs::create_dir_all(&root).unwrap();
        let mut manifest =
            "id='example'\nname='Example'\nversion='0.1.0'\napi='0.2'\ncapabilities=['registries']\n"
                .to_owned();
        let mut cargo = "[package]\nname='example'\nversion='0.1.0'\n\
            [dependencies]\nhorizon-mod-api={path='../other-sdk/crates/horizon-mod-api'}\n"
            .to_owned();
        if native {
            manifest.push_str(&format!(
                "[native]\ngame='{}'\nhorizon='{A}'\nmixins='{A}'\n",
                sdk::GAME
            ));
        } else {
            cargo.push_str(&format!("[package.metadata.horizon]\nsdk='{A}'\n"));
        }
        fs::write(root.join(MANIFEST), &manifest).unwrap();
        fs::write(root.join("Cargo.toml"), &cargo).unwrap();
        let refused = Command::new(env!("CARGO_BIN_EXE_cargo-horizon-mod"))
            .args(["update", "--compatible-only", "--horizon", COMPATIBLE])
            .current_dir(&root)
            .env("HORIZON_HOME", project.path().join("home"))
            .env("HORIZON_SDK_BASE", project.path().join("absent-mirror"))
            .output()
            .unwrap();
        assert!(!refused.status.success(), "{refused:?}");
        let stderr = String::from_utf8_lossy(&refused.stderr);
        assert!(
            stderr.contains("E_SDK_SOURCE") && stderr.contains("SDK pins unchanged"),
            "{refused:?}"
        );
        assert_eq!(fs::read_to_string(root.join(MANIFEST)).unwrap(), manifest);
        assert_eq!(fs::read_to_string(root.join("Cargo.toml")).unwrap(), cargo);
    }
}

#[test]
#[ignore = "daily"]
fn compatible_only_moves_source_pins_across_releases_and_stops_at_a_changed_hook() {
    let project = tempfile::tempdir().unwrap();
    let mirror = project.path().join("mirror");
    let key = SigningKey::generate().unwrap().0;
    release(&mirror, &key, A, None, &[]);
    release(&mirror, &key, B, Some(A), &["changed hook"]);
    release(&mirror, &key, COMPATIBLE, Some(A), &[]);
    let run = |cwd: &Path, args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_cargo-horizon-mod"))
            .args(args)
            .current_dir(cwd)
            .env("HORIZON_SDK_BASE", &mirror)
            .env("HORIZON_HOME", project.path().join("home"))
            .env(SDK_KEY_VAR, key.public_base64())
            .output()
            .unwrap()
    };
    for template in ["native", "wasm"] {
        let made = run(
            project.path(),
            &["new", template, "--template", template, "--horizon", A],
        );
        assert!(made.status.success(), "{made:?}");
        let root = project.path().join(template);
        let pin = root.join(if template == "native" {
            MANIFEST
        } else {
            "Cargo.toml"
        });
        let src = root.join("src/lib.rs");
        let source = "fn example_event() {}\n";
        fs::write(&src, source).unwrap();
        let original = fs::read(&pin).unwrap();
        let update = |to| run(&root, &["update", "--compatible-only", "--horizon", to]);

        let broken = update(B);
        assert!(!broken.status.success(), "{broken:?}");
        assert!(
            String::from_utf8_lossy(&broken.stdout).contains("example_event"),
            "{broken:?}"
        );
        assert_eq!(fs::read(&pin).unwrap(), original);
        let ok = update(COMPATIBLE);
        assert!(ok.status.success(), "{ok:?}");
        let moved = fs::read_to_string(&pin).unwrap();
        assert!(moved.contains(COMPATIBLE), "{moved}");
        if template == "native" {
            assert!(moved.contains("28.1"), "{moved}");
        }
        assert_eq!(fs::read_to_string(&src).unwrap(), source);
    }
}

#[test]
#[ignore = "daily"]
fn skipped_sdk_notes_survive_pruning_and_expiry_but_not_tampering() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path().join("demo");
    let mirror = project.path().join("mirror");
    let key = SigningKey::generate().unwrap().0;
    release(&mirror, &key, A, None, &[]);
    release(&mirror, &key, B, Some(A), &["first step", "second step"]);
    release(&mirror, &key, C, Some(B), &["second step", "last step"]);
    let run_in = |cwd: &Path, args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_cargo-horizon-mod"))
            .args(args)
            .current_dir(cwd)
            .env("HORIZON_SDK_BASE", &mirror)
            .env("HORIZON_HOME", project.path().join("home"))
            .env(SDK_KEY_VAR, key.public_base64())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    for name in ["demo", "missing"] {
        run_in(
            project.path(),
            &["new", name, "--template", "native", "--horizon", A],
        );
        fs::write(
            project.path().join(name).join("src/lib.rs"),
            "fn example_event() {}\n",
        )
        .unwrap();
    }
    let missing = project.path().join("missing");
    run_in(&missing, &["sdk", "diff", C, C]);
    let run = |args: &[&str]| run_in(&root, args);
    let diff = || run(&["sdk", "diff", A, C]);
    let online = diff();
    assert!(online.contains("hook:example_event (removed)"), "{online}");
    assert!(
        online.contains("why (bbbbbbb): Reason for first step"),
        "{online}"
    );
    assert!(
        online.contains("why (ccccccc): Reason for last step"),
        "{online}"
    );
    assert_eq!(online.matches("migrate: second step").count(), 1);
    fs::create_dir(mirror.join("nightly")).unwrap();
    fs::copy(
        mirror.join(format!("sdk-{C}/sdk.json")),
        mirror.join("nightly/sdk.json"),
    )
    .unwrap();
    assert_eq!(run(&["sdk", "diff", A, "nightly"]), online);
    let same = run(&["sdk", "diff", C, C]);
    assert!(
        same.contains("Surface: identical") && !same.contains("history gap"),
        "{same}"
    );
    assert!(online.find("first step").unwrap() < online.find("last step").unwrap());

    let cache = root.join(".horizon/cache/history");
    fs::remove_dir_all(&mirror).unwrap();
    let gap = run_in(&missing, &["update", "--horizon", C]);
    assert!(
        gap.contains("history gap") && gap.contains("example_event"),
        "{gap}"
    );
    assert!(
        fs::read_to_string(missing.join(MANIFEST))
            .unwrap()
            .contains(C)
    );
    assert_eq!(diff(), online);
    let update = run(&["update", "--horizon", C]);
    assert!(
        update.find("first step").unwrap() < update.find("second step").unwrap(),
        "{update}"
    );
    assert!(
        update.find("second step").unwrap() < update.find("last step").unwrap(),
        "{update}"
    );
    assert_eq!(update.matches("second step").count(), 1);
    assert!(fs::read_to_string(root.join(MANIFEST)).unwrap().contains(C));

    let file = cache.join(B).join(sdk::INDEX);
    let fake = fs::read_to_string(&file)
        .unwrap()
        .replace("first step", "bogus step");
    fs::write(&file, fake).unwrap();
    for report in [
        diff(),
        {
            fs::remove_dir_all(cache.join(B)).unwrap();
            diff()
        },
        run(&["sdk", "diff", C, A]),
    ] {
        assert!(report.contains("history gap"), "{report}");
        assert!(report.contains("hook:example_event"), "{report}");
        assert!(!report.contains("bogus step"), "{report}");
    }
    for (previous, reason) in [(C, "cycle"), ("../outside", "invalid predecessor")] {
        release(&mirror, &key, B, Some(previous), &["not connected"]);
        let report = diff();
        assert!(
            report.contains("history gap") && report.contains(reason),
            "{report}"
        );
        assert!(report.contains("hook:example_event (removed)"), "{report}");
        assert!(
            !report.contains("not connected") && !report.contains("last step"),
            "{report}"
        );
        fs::remove_dir_all(cache.join(B)).unwrap();
    }
}

#[test]
#[ignore = "daily"]
fn build_and_check_distinguish_an_unreadable_scan_from_an_exact_build() {
    let project = tempfile::tempdir().unwrap();
    let mirror = project.path().join("mirror");
    let key = SigningKey::generate().unwrap().0;
    const NEXT: &str = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
    release(&mirror, &key, A, None, &[]);
    release(&mirror, &key, NEXT, Some(A), &[]);
    let run = |cwd: &Path, args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_cargo-horizon-mod"))
            .args(args)
            .current_dir(cwd)
            .env("HORIZON_SDK_BASE", &mirror)
            .env("HORIZON_HOME", project.path().join("home"))
            .env(SDK_KEY_VAR, key.public_base64())
            .output()
            .unwrap()
    };
    let made = run(
        project.path(),
        &["new", "demo", "--template", "native", "--horizon", A],
    );
    assert!(made.status.success(), "{made:?}");
    let root = project.path().join("demo");
    let file = "target/horizon-mod/demo.hmod";
    let manifest = fs::read_to_string(root.join(MANIFEST)).unwrap();
    let cargo = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    fs::write(
        project.path().join("Cargo.toml"),
        "[workspace]\nmembers=['crates/horizon-mod-api']",
    )
    .unwrap();
    fs::create_dir_all(project.path().join("crates/horizon-mod-api")).unwrap();
    fs::write(root.join("src/extra.rs"), "").unwrap();
    for (case, expected) in [
        ("computed path", "unknown"),
        ("game checkout", "unknown"),
        ("native.module", "may try"),
        ("horizon-internals", "exact-build-only"),
    ] {
        let mut deps = cargo.clone();
        let mut text = manifest.clone();
        let mut source = "fn example_event() {}";
        match case {
            "computed path" => source = r#"include!(concat!("extra", ".rs"));"#,
            "game checkout" => deps = cargo.replace(".horizon/sdk/api/crates", "../crates"),
            "native.module" => text.push_str(
                "[[native.module]]\nid='extra'\nfile='game.rs'\nname='extra'\nsource='src/extra.rs'\n",
            ),
            "horizon-internals" => deps.push_str(
                "\nhorizon-internals={path='.horizon/sdk/api/crates/horizon-internals'}\n",
            ),
            _ => unreachable!(),
        }
        fs::write(root.join("src/lib.rs"), source).unwrap();
        fs::write(root.join("Cargo.toml"), deps).unwrap();
        fs::write(root.join(MANIFEST), text).unwrap();
        // Packaging precedes local compilation, for which the mirror has no native slices.
        let built = run(&root, &["build"]);
        let hint = String::from_utf8_lossy(&built.stderr);
        assert_eq!(
            hint.lines().filter(|l| !l.starts_with("error:")).count(),
            1,
            "{hint}"
        );
        assert!(hint.contains(case) && hint.contains(expected), "{hint}");
        let checked = run(&root, &["check", file]);
        assert!(checked.status.success(), "{built:?} {checked:?}");
        if case == "horizon-internals" {
            let bytes = horizon_mod_package::Package::entry(&root.join(file), "uses.json", 1 << 20)
                .unwrap()
                .unwrap();
            let table = mod_surface::uses::UsesTable::read(&bytes).unwrap();
            assert_eq!(table.made_for, A);
            assert!(!table.entries.is_empty());
            let folder = run(&root, &["fits", "--build", NEXT]);
            assert_eq!(folder.status.code(), Some(2), "{folder:?}");
        }
        let fits = run(&root, &["fits", file, "--build", NEXT]);
        assert_eq!(fits.status.code(), Some(2), "{fits:?}");
        for message in [&checked.stderr, &fits.stdout] {
            let message = String::from_utf8_lossy(message);
            assert!(message.contains(expected), "{message}");
        }
    }

    // A converter can ship just a manifest and a module. A known mismatch is still
    // different from a missing record, but neither can be fixed with a Cargo build.
    let module = wat::parse_str(r#"(module (@custom "dylink.0" "\01\04\00\00\00\00")
        (import "horizon" "ClientHost::clipboard_text#1" (func))
        (func (export "horizon_layout")) (func (export "horizon_in")) (func (export "horizon_hook")))"#).unwrap();
    let converted = format!(
        "id='m'\nname='M'\nversion='1'\napi='0.2'\ncapabilities=['registries']\n\
         [wasm]\nsha512='{}'\ntoolchain='1.99.1'\nbuilt_with='example-converter@abc123'\n",
        horizon_mod_package::manifest::sha512_of(&module)
    );
    let record = serde_json::json!({
        "schema": 1, "made_for": A,
        "entries": [{"id": "method:ClientHost::clipboard_text", "hash": "1".repeat(32)}]
    })
    .to_string();
    for (table, status, reason) in [
        (None, 2, "unknown"),
        (Some(record.as_bytes()), 1, "does not fit"),
    ] {
        let mut files = vec![("mod.wasm", module.as_slice())];
        if let Some(table) = table {
            files.push(("uses.json", table));
        }
        let bytes = horizon_mod_package::Package::write_files(&converted, &files).unwrap();
        fs::write(root.join("converted.hmod"), bytes).unwrap();
        let fits = run(&root, &["fits", "converted.hmod", "--build", NEXT]);
        assert_eq!(fits.status.code(), Some(status), "{fits:?}");
        let text = String::from_utf8_lossy(&fits.stdout);
        assert!(
            text.contains(reason) && text.contains("example-converter@abc123"),
            "{text}"
        );
        assert!(
            !text.contains("Rebuild") && !text.contains("pinned SDK"),
            "{text}"
        );
    }
}

#[test]
#[ignore = "daily"]
fn deprecated_but_fitting_source_warns_before_normal_update_and_still_repins() {
    const TARGET: &str = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
    let temp = tempfile::tempdir().unwrap();
    let mirror = temp.path().join("mirror");
    let home = temp.path().join("home");
    let key = SigningKey::generate().unwrap().0;
    release(&mirror, &key, A, None, &[]);
    release(&mirror, &key, TARGET, Some(A), &[]);
    let run = |dir: &Path, args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_cargo-horizon-mod"))
            .current_dir(dir)
            .args(args)
            .env("HORIZON_SDK_BASE", &mirror)
            .env("HORIZON_HOME", &home)
            .env(SDK_KEY_VAR, key.public_base64())
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        out
    };
    let cache = home.join("cargo-horizon-mod/lifecycle");
    fs::create_dir_all(&cache).unwrap();
    let group = serde_json::json!({"name":"Fixture callback","owner":"Fixture","design":1,"level":"preview",
        "deprecated_since":"2027-01-01","replacement":"Use example_event_v2","items":["hook:example_event"]});
    let catalog = serde_json::json!({"schema":1,"groups":[group]});
    fs::write(
        cache.join(format!("{TARGET}.catalog")),
        format!("{TARGET}\n{catalog}"),
    )
    .unwrap();
    for template in ["native", "wasm"] {
        run(
            temp.path(),
            &["new", template, "--template", template, "--horizon", A],
        );
        let root = temp.path().join(template);
        let src = root.join("src/lib.rs");
        fs::write(&src, "fn example_event() {}\n").unwrap();
        let out = run(&root, &["update", "--horizon", TARGET]);
        assert!(
            String::from_utf8_lossy(&out.stdout).contains("none of the"),
            "{out:?}"
        );
        let err = String::from_utf8(out.stderr).unwrap();
        assert_eq!(err.matches("Fixture callback").count(), 1, "{err}");
        assert!(
            err.contains("src/lib.rs:1") && err.contains("Use example_event_v2"),
            "{err}"
        );
        assert!(
            fs::read_to_string(root.join(if template == "native" {
                MANIFEST
            } else {
                "Cargo.toml"
            }))
            .unwrap()
            .contains(TARGET)
        );
        // The unchanged manifest/code can move back with missing advisory evidence.
        let back = run(&root, &["update", "--fetch-deprecations", "--horizon", A]);
        assert!(String::from_utf8_lossy(&back.stderr).contains("SDK deprecation status unknown"));
        assert_eq!(fs::read_to_string(src).unwrap(), "fn example_event() {}\n");
        // A real deprecation also does not veto an otherwise valid compatibility-only repin.
        let guarded = run(&root, &["update", "--compatible-only", "--horizon", TARGET]);
        assert_eq!(
            String::from_utf8_lossy(&guarded.stderr)
                .matches("Fixture callback")
                .count(),
            1
        );
    }
}

#[test]
#[ignore = "daily"]
fn ambiguous_wasm_source_does_not_warn_for_another_owners_call() {
    use mod_surface::{Method, MethodContract, Role, Trait, TraitContract};
    let temp = tempfile::tempdir().unwrap();
    let mirror = temp.path().join("mirror");
    let home = temp.path().join("home");
    let key = SigningKey::generate().unwrap().0;
    let owner = |name: &str| {
        let owner = format!("trait:{name}");
        Trait::new(
            &owner,
            "",
            TraitContract {
                role: Role::Call,
                side: Side::Both,
                generics: String::new(),
                bounds: vec![],
                required: vec![],
                refs: vec![],
            },
            vec![Method::new(
                format!("method:{name}::tell"),
                "",
                MethodContract {
                    signature: "fn tell(&self, _: u32)".into(),
                    required: false,
                    wasm: true,
                    refs: vec![owner.clone()],
                },
            )],
            vec![],
        )
    };
    let surface = Surface::new(
        vec![],
        vec![owner("PlayerRef"), owner("Particles")],
        vec![],
        vec![],
        vec![],
        vec![],
        vec![],
        vec![],
    );
    release_surface(&mirror, &key, A, None, &[], &surface);
    release_surface(&mirror, &key, B, Some(A), &[], &surface);
    let run = |dir: &Path, args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_cargo-horizon-mod"))
            .current_dir(dir)
            .args(args)
            .env("HORIZON_SDK_BASE", &mirror)
            .env("HORIZON_HOME", &home)
            .env(SDK_KEY_VAR, key.public_base64())
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        out
    };
    let cache = home.join("cargo-horizon-mod/lifecycle");
    fs::create_dir_all(&cache).unwrap();
    let catalog = serde_json::json!({"schema":1,"groups":[
        {"name":"Ambiguous callback","owner":"Fixture","design":1,"level":"preview",
        "deprecated_since":"2027-01-01","replacement":"Use tell_v2","calls":["Particles::tell"]}]});
    fs::write(
        cache.join(format!("{B}.catalog")),
        format!("{B}\n{catalog}"),
    )
    .unwrap();
    run(
        temp.path(),
        &["new", "example", "--template", "wasm", "--horizon", A],
    );
    let root = temp.path().join("example");
    let src = root.join("src/lib.rs");
    fs::write(&src, "use horizon_mod_api::{PlayerRef, Particles};\nfn only_player(p: &dyn PlayerRef, _other: &dyn Particles) { p.tell(1); }\n").unwrap();
    let out = run(&root, &["update", "--horizon", B]);
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("none of the"),
        "{out:?}"
    );
    assert!(
        !String::from_utf8_lossy(&out.stderr).contains("Ambiguous callback"),
        "{out:?}"
    );
    run(&root, &["update", "--horizon", A]);
    // On a genuinely unique use the Wasm-only advisory must still be emitted.
    fs::write(
        src,
        "use horizon_mod_api::Particles;\nfn only_particle(p: &dyn Particles) { p.tell(1); }\n",
    )
    .unwrap();
    let out = run(&root, &["update", "--horizon", B]);
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("Ambiguous callback"),
        "{out:?}"
    );
}
