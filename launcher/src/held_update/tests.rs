use super::*;
use std::fs;
use std::path::PathBuf;

const NOV_21: &str = "nightly-2026-11-21-aaaaaaa";
const NOV_22: &str = "nightly-2026-11-22-bbbbbbb";
const NOV_23: &str = "nightly-2026-11-23-ccccccc";
const NOV_24: &str = "nightly-2026-11-24-ddddddd";

/// Runs `test` again in its own process with its own homes; None in the process that started it.
fn own_home(test: &str) -> Option<PathBuf> {
    if let Some(root) = std::env::var_os("HORIZON_TEST_HELD") {
        return Some(root.into());
    }
    let root = tempfile::tempdir().unwrap();
    assert!(std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--include-ignored",
            "--exact",
            &format!("held_update::tests::{test}")
        ])
        .env("HORIZON_TEST_HELD", root.path())
        .env("HORIZON_LAUNCHER_HOME", root.path().join("launcher"))
        .env("HORIZON_HOME", root.path().join("game"))
        .env(
            "HORIZON_LAUNCHER_LOCATION_FILE",
            root.path().join("location.json")
        )
        .status()
        .unwrap()
        .success());
    None
}

fn publish(tag: &str) {
    before_install(tag);
    let dir = backend::version_dir(tag);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(backend::COMPLETE), "").unwrap();
}

/// `NOV_21` installed, and two own instances: `modded`, with the mod `ores` on, and `plain`.
fn two_instances(root: &Path) -> PathBuf {
    let own = root.join("game").join("instances");
    let modded = own.join("modded");
    fs::create_dir_all(modded.join("horizon-mods")).unwrap();
    fs::create_dir_all(own.join("plain")).unwrap();
    fs::write(modded.join("horizon-mods/ores.hmod"), "ores").unwrap();
    fs::write(modded.join("horizon-mods.txt"), "mod.ores:true\n").unwrap();
    publish(NOV_21);
    modded
}

fn plays(id: &str) -> String {
    instances::find(id).unwrap().resolve_version(None).unwrap()
}

fn unfit(id: &str) -> Unfit {
    Unfit {
        id: id.into(),
        name: id.into(),
        version: "1.0".into(),
        why: "it uses the game's internals".into(),
    }
}

fn fitting(id: &str) -> Fitting {
    Fitting {
        id: id.into(),
        name: id.into(),
        from: "1.0".into(),
        to: "1.1".into(),
        drops: false,
    }
}

fn mods(fitting: Vec<Fitting>, unfit: Vec<Unfit>) -> Mods {
    Mods {
        total: 3,
        fitting,
        unfit,
    }
}

#[test]
fn an_instance_with_mods_moves_only_once_they_are_known_to_load() {
    let Some(root) = own_home("an_instance_with_mods_moves_only_once_they_are_known_to_load")
    else {
        return;
    };
    two_instances(&root);
    publish(NOV_22);
    assert_eq!(plays("plain"), NOV_22);
    assert_eq!(plays("modded"), NOV_21);
    // Cleaning up old builds spares the one it stays on.
    let kept = instances::protected_versions(&backend::installed(), &backend::Settings::load());
    assert!(kept.unwrap().contains(&NOV_21.to_owned()));

    // Offline: it stays, and why is said.
    let waiting = settle_with(|_, _| Err("no connection".into()));
    assert_eq!(waiting[0].state, State::Unknown("no connection".into()));
    assert!(lines(&waiting[0]).join("\n").contains("no connection"));
    assert_eq!(plays("modded"), NOV_21);

    // Everything loads: it moves without a question.
    assert_eq!(settle_with(|_, _| Ok(Mods::default())), []);
    assert_eq!(plays("modded"), NOV_22);
}

#[test]
fn staying_is_remembered_for_that_build_and_a_newer_one_asks_again() {
    let Some(root) = own_home("staying_is_remembered_for_that_build_and_a_newer_one_asks_again")
    else {
        return;
    };
    two_instances(&root);
    publish(NOV_22);
    let check = |_: &Path, _: &str| Ok(mods(vec![], vec![unfit("ores")]));
    let state = |check: &dyn Fn(&Path, &str) -> Result<Mods, String>| {
        settle_with(check).pop().map(|w| (w.to, w.state))
    };
    assert!(matches!(state(&check), Some((to, State::Ask(_))) if to == NOV_22));
    stay("modded", NOV_22).unwrap();
    assert!(matches!(state(&check), Some((_, State::Stayed(_)))));
    assert_eq!(plays("modded"), NOV_21);

    publish(NOV_23);
    assert!(matches!(state(&check), Some((to, State::Ask(_))) if to == NOV_23));
    assert_eq!(plays("modded"), NOV_21);
    // An author's update that fits ends the wait, whatever was answered.
    stay("modded", NOV_23).unwrap();
    assert_eq!(state(&|_, _| Ok(Mods::default())), None);
    assert_eq!(plays("modded"), NOV_23);
}

#[test]
fn updating_anyway_keeps_the_mods_and_asks_only_about_new_ones_later() {
    let Some(root) = own_home("updating_anyway_keeps_the_mods_and_asks_only_about_new_ones_later")
    else {
        return;
    };
    let modded = two_instances(&root);
    publish(NOV_22);
    let both = || mods(vec![fitting("maps"), fitting("tools")], vec![unfit("ores")]);
    let Some(State::Ask(check)) = settle_with(|_, _| Ok(both())).pop().map(|w| w.state) else {
        panic!("not asked");
    };
    let failed = update_with("modded", &check, false, |_, m| match m.id.as_str() {
        "tools" => Err("no space".into()),
        _ => Ok(()),
    });
    assert_eq!(failed.unwrap(), ["tools wasn't updated: no space"]);
    assert_eq!(plays("modded"), NOV_22);
    assert!(modded.join("horizon-mods/ores.hmod").is_file());

    // The same mods still don't load on the next build: that was answered.
    publish(NOV_23);
    let known = || Ok(mods(vec![], vec![unfit("ores"), unfit("tools")]));
    assert_eq!(settle_with(|_, _| known()), []);
    assert_eq!(plays("modded"), NOV_23);
    // Another one that stops loading wasn't.
    publish(NOV_24);
    let waiting = settle_with(|_, _| Ok(mods(vec![], vec![unfit("ores"), unfit("maps")])));
    assert!(matches!(waiting[0].state, State::Ask(_)));
    assert_eq!(plays("modded"), NOV_23);
    // Choosing the newest build by hand ends the hold.
    instances::use_version_for("modded", NOV_24).unwrap();
    assert_eq!(plays("modded"), NOV_24);
}
