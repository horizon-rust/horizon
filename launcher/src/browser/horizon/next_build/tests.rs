use super::super::wasm::tests::{on_build, registry, NEW, OLD};
use super::super::{install_version, Files};
use super::*;
use std::fs;

/// Writes content mod `id`, which needs `on`, and turns it on.
fn needs(home: &Path, id: &str, on: &str) {
    let manifest = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"0.2\"\ncapabilities = [\"registries\"]\n[dependencies]\n{on} = \"*\"\n"
    );
    let bytes = Package::write_files(&manifest, &[]).unwrap();
    fs::write(home.join(format!("horizon-mods/{id}.hmod")), bytes).unwrap();
    crate::browser::java::set_enabled(home, id, true).unwrap();
}

#[test]
fn a_build_that_refuses_an_installed_mod_names_the_version_that_fits_or_leaves_it_out() {
    let dir = tempfile::tempdir().unwrap();
    let mut index = registry(dir.path());
    let home = dir.path().join("profile");
    fs::create_dir_all(&home).unwrap();
    let loaded = |index: &index::Index| {
        let index = index.clone();
        move || {
            Ok(Loaded {
                index: std::sync::Arc::new(index.clone()),
                files: Files::LOCAL,
                at: std::time::Instant::now(),
            })
        }
    };
    let check = |index: &index::Index| check_from(&home, true, loaded(index)).unwrap();
    on_build(dir.path(), OLD, || {
        let p = &index.projects[0];
        install_version(&index, &Files::LOCAL, p, &p.versions[1], &home, &|_, _| {}).unwrap();
        needs(&home, "addon", "coords_hud");
        let mods = check(&index);
        assert_eq!((mods.total, mods.fitting, mods.unfit), (2, vec![], vec![]));
    });
    let file = home.join("horizon-mods/coords_hud.hmod");
    let ours = fs::read(&file).unwrap();
    on_build(dir.path(), NEW, || {
        let mods = check(&index);
        assert_eq!(mods.unfit, []);
        let fitting = &mods.fitting[0];
        assert_eq!(
            (fitting.from.as_str(), fitting.to.as_str(), fitting.drops),
            ("1.0.0", "2.0.0", false)
        );
    });
    // Without a version that fits, the mod is left out, and with it the one that needs it.
    index.projects[0].versions.remove(0);
    on_build(dir.path(), NEW, || {
        let mods = check(&index);
        assert_eq!(mods.fitting, []);
        let ids: Vec<_> = mods.unfit.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["coords_hud", "addon"]);
        assert!(mods.unfit[1].why.contains("doesn't fit"));
        // One that is turned off isn't asked about.
        crate::browser::java::set_enabled(&home, "coords_hud", false).unwrap();
        assert_eq!(check(&index).unfit, []);
    });
    assert_eq!(fs::read(&file).unwrap(), ours);
}

#[test]
fn an_older_version_is_never_taken_along_with_the_game() {
    let dir = tempfile::tempdir().unwrap();
    let index = registry(dir.path());
    let home = dir.path().join("profile");
    fs::create_dir_all(&home).unwrap();
    let p = &index.projects[0];
    on_build(dir.path(), NEW, || {
        install_version(&index, &Files::LOCAL, p, &p.versions[0], &home, &|_, _| {}).unwrap();
    });
    on_build(dir.path(), OLD, || {
        let mods = check_from(&home, true, || {
            Ok(Loaded {
                index: std::sync::Arc::new(index.clone()),
                files: Files::LOCAL,
                at: std::time::Instant::now(),
            })
        })
        .unwrap();
        assert_eq!(mods.fitting, []);
        assert_eq!(mods.unfit[0].id, "coords_hud");
    });
}

/// An outage leaves open whether a mod that doesn't load has a version that does: that is no
/// "left out", and the registry's next answer decides.
#[test]
fn a_registry_outage_is_not_a_mod_without_a_version_that_fits() {
    use horizon_release_sign::dist;
    let dir = tempfile::tempdir().unwrap();
    let mut index = registry(dir.path());
    let home = dir.path().join("profile");
    fs::create_dir_all(&home).unwrap();
    on_build(dir.path(), OLD, || {
        let p = &index.projects[0];
        install_version(&index, &Files::LOCAL, p, &p.versions[1], &home, &|_, _| {}).unwrap();
    });
    let check = |index: &index::Index, files: Files| {
        check_from(&home, true, || {
            Ok(Loaded {
                index: std::sync::Arc::new(index.clone()),
                files: files.clone(),
                at: std::time::Instant::now(),
            })
        })
    };
    on_build(dir.path(), NEW, || {
        let refused = check_from(&home, true, || Err("no connection".into())).unwrap_err();
        assert!(refused.contains("no connection"), "{refused}");
        assert_eq!(check(&index, Files::LOCAL).unwrap().fitting.len(), 1);
        // The registry answers, but nothing answers for the version's file.
        index.projects[0].versions[0].file.url = "https://127.0.0.1:1/coords_hud.hmod".into();
        let list = dist::List {
            epoch: 1,
            seq: 1,
            digest: String::new(),
            issued_at: None,
            body: dist::Body::Registry(dist::Registry {
                index: dist::Pin {
                    sha256: String::new(),
                    size: 0,
                },
                bases: vec!["https://127.0.0.1:1/{file}".into()],
            }),
            bytes: Vec::new(),
        };
        let files = Files {
            local: false,
            list: Some(super::super::list::Verified::of(&list).unwrap()),
        };
        let refused = check(&index, files).unwrap_err();
        assert!(refused.contains("No connection"), "{refused}");
        // An answer without such a version decides: it is left out.
        index.projects[0].versions.remove(0);
        let mods = check(&index, Files::LOCAL).unwrap();
        assert_eq!(mods.unfit[0].id, "coords_hud");
        assert_eq!(mods.fitting, []);
    });
}

/// The versions that come along with a game update are installed all together or not at all, and a
/// mod that needs one that failed is left out with it.
#[test]
fn a_failed_version_leaves_every_file_as_it_was() {
    let dir = tempfile::tempdir().unwrap();
    let mut index = registry(dir.path());
    let home = dir.path().join("profile");
    fs::create_dir_all(&home).unwrap();
    on_build(dir.path(), OLD, || {
        let p = &index.projects[0];
        install_version(&index, &Files::LOCAL, p, &p.versions[1], &home, &|_, _| {}).unwrap();
        needs(&home, "addon", "coords_hud");
    });
    let file = home.join("horizon-mods/coords_hud.hmod");
    let ours = fs::read(&file).unwrap();
    let load = |index: &index::Index| {
        Ok(Loaded {
            index: std::sync::Arc::new(index.clone()),
            files: Files::LOCAL,
            at: std::time::Instant::now(),
        })
    };
    on_build(dir.path(), NEW, || {
        let mods = check_from(&home, true, || load(&index)).unwrap();
        let install = |index: &index::Index, before: &dyn Fn() -> Result<(), String>| {
            install_all(&home, &mods.fitting, || load(index), before, &|_, _| {})
        };
        // The worlds' backup fails, after the download and before any change.
        let NotInstalled::Failed(failed) = install(&index, &|| Err("no space".into())).unwrap_err()
        else {
            panic!("changed");
        };
        assert_eq!(failed, [("coords_hud".to_owned(), "no space".to_owned())]);
        assert_eq!(fs::read(&file).unwrap(), ours);
        // The file is gone: no backup is made for nothing.
        let url = index.projects[0].versions[0].file.url.clone();
        index.projects[0].versions[0].file.url = "file:///nowhere/coords_hud.hmod".into();
        let NotInstalled::Failed(failed) =
            install(&index, &|| panic!("nothing to install")).unwrap_err()
        else {
            panic!("changed");
        };
        assert_eq!(failed[0].0, "coords_hud");
        assert_eq!(fs::read(&file).unwrap(), ours);
        let left = without(&home, &mods, &failed);
        assert_eq!(left.fitting, []);
        let ids: Vec<_> = left.unfit.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["coords_hud", "addon"]);

        index.projects[0].versions[0].file.url = url;
        // Only what the player was shown is installed, over what it was shown for.
        let shown = &mods.fitting[0];
        let other = |from: &str, to: &str| Fitting {
            from: from.into(),
            to: to.into(),
            ..shown.clone()
        };
        for other in [other(&shown.from, "1.9.0"), other("0.9.0", &shown.to)] {
            let before = || panic!("nothing to install");
            let done = install_all(&home, &[other], || load(&index), &before, &|_, _| {});
            assert_eq!(done, Err(NotInstalled::Changed));
        }
        assert_eq!(fs::read(&file).unwrap(), ours);
        install(&index, &|| Ok(())).unwrap();
        assert_ne!(fs::read(&file).unwrap(), ours);
    });
}
