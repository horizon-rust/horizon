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
    before_install(tag).unwrap();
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
    // A version that was promised can't be installed: nothing moves, and nothing was agreed to.
    let before = instances::find("modded").unwrap().held;
    let failing = |_: &Path, _: &[Fitting], _: Before<'_>| {
        Err(vec![("tools".to_owned(), "no space".to_owned())])
    };
    let failed = update_with("modded", &check, false, failing);
    let failed = failed.unwrap().unwrap();
    assert_eq!(failed.said, ["tools wasn't updated: no space"]);
    assert_eq!(plays("modded"), NOV_21);
    assert_eq!(instances::find("modded").unwrap().held, before);
    assert!(matches!(
        settle_with(|_, _| Ok(both()))[0].state,
        State::Ask(_)
    ));
    // Going on without it is the player's own choice, with the other version still installed.
    let left_out: Vec<_> = failed.mods.unfit.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(left_out, ["ores", "tools"]);
    let without = Check {
        mods: failed.mods,
        worlds: failed.worlds,
        ..check
    };
    let done = update_with("modded", &without, false, |_, mods, before| {
        assert_eq!(mods, [fitting("maps")]);
        before().unwrap();
        Ok(())
    });
    assert_eq!(done, Ok(None));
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

/// The release list says `tag` came out on Nov 21 at `time`.
fn came_out(tag: &str, time: &str) {
    nightly::note_published(&[backend::Release {
        tag: tag.into(),
        name: String::new(),
        body: String::new(),
        date: "2026-11-21".into(),
        time: time.into(),
        asset: None,
        prerelease: false,
        nightly: Some("nightly".into()),
        minecraft: None,
    }]);
}

#[test]
fn a_second_nightly_of_the_same_day_is_asked_about_too() {
    let Some(root) = own_home("a_second_nightly_of_the_same_day_is_asked_about_too") else {
        return;
    };
    // Later that day each, with a tag that sorts lower.
    let (evening, night) = ("nightly-2026-11-21-2222222", "nightly-2026-11-21-1111111");
    came_out(NOV_21, "08:00");
    two_instances(&root);
    came_out(evening, "18:00");
    publish(evening);
    assert_eq!(plays("plain"), evening);
    assert_eq!(plays("modded"), NOV_21);
    assert_eq!(settle_with(|_, _| Ok(Mods::default())), []);
    assert_eq!(plays("modded"), evening);

    // Its time is only known once it is installed.
    publish(night);
    assert_eq!(plays("plain"), evening);
    came_out(night, "23:00");
    assert_eq!(plays("plain"), night);
    assert_eq!(plays("modded"), evening);
}

#[test]
fn a_mod_that_fits_again_is_asked_about_when_it_breaks_later() {
    let Some(root) = own_home("a_mod_that_fits_again_is_asked_about_when_it_breaks_later") else {
        return;
    };
    two_instances(&root);
    publish(NOV_22);
    let broken = || Ok(mods(vec![], vec![unfit("ores")]));
    let Some(State::Ask(check)) = settle_with(|_, _| broken()).pop().map(|w| w.state) else {
        panic!("not asked");
    };
    update_with("modded", &check, false, |_, _, _| Ok(())).unwrap();
    publish(NOV_23);
    assert_eq!(settle_with(|_, _| Ok(Mods::default())), []);
    assert_eq!(plays("modded"), NOV_23);
    publish(NOV_24);
    let waiting = settle_with(|_, _| broken());
    assert!(matches!(waiting[0].state, State::Ask(_)));
    assert_eq!(plays("modded"), NOV_23);
}

#[test]
fn a_build_is_not_installed_when_the_hold_cannot_be_saved() {
    let Some(root) = own_home("a_build_is_not_installed_when_the_hold_cannot_be_saved") else {
        return;
    };
    two_instances(&root);
    let store = root.join("launcher/instances.json");
    fs::write(&store, "damaged").unwrap();
    let release = backend::Release {
        tag: NOV_22.into(),
        name: String::new(),
        body: String::new(),
        date: String::new(),
        time: String::new(),
        asset: None,
        prerelease: false,
        nightly: None,
        minecraft: None,
    };
    let refused = backend::install(&release, |_| {}).unwrap_err();
    assert!(refused.contains("wasn't installed"), "{refused}");
    // Once it can be, the next try holds the instance.
    fs::remove_file(&store).unwrap();
    publish(NOV_22);
    assert_eq!(plays("modded"), NOV_21);
}
