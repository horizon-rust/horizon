//! Before an instance that follows its channel's newest build moves to a new one, its mods are
//! checked against it. A new build is installed by the window on its own and by `update`, and a
//! follower plays the newest installed one: so each follower with mods is held on the build it
//! plays ([`instances::Held`]) before the new one is there, and let go once its mods are known to
//! load, or the player says to update anyway. Every way to start the game goes by the hold, so a
//! start never waits for the check. A check that can't be made (offline) keeps the hold.
use crate::browser::horizon::next_build;
pub use crate::browser::horizon::next_build::{Fitting, Mods, Unfit};
use crate::i18n::{tr, trf};
use crate::instances::{self, Instance};
use crate::{backend, nightly, worlds};
use std::path::Path;

/// What an instance's move to a newer build does to its mods.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Check {
    /// The build it plays, and the newer installed one.
    pub on: String,
    pub to: String,
    pub mods: Mods,
    /// The worlds saved with a mod that is left out, or whose other version drops content.
    pub worlds: Vec<String>,
}

/// Where an instance held back from a newer build stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// Some of its mods don't load on the newer build: the player is asked.
    Ask(Check),
    /// The player chose to stay.
    Stayed(Check),
    /// Its mods couldn't be checked, and why.
    Unknown(String),
}

/// An instance held back from a newer build.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Waiting {
    pub id: String,
    pub name: String,
    pub on: String,
    pub to: String,
    pub state: State,
}

/// Holds the followers with mods on the builds they play, before build `tag` is installed. When
/// that can't be saved, the build must not be installed: they would move to it unasked.
pub(crate) fn before_install(tag: &str) -> Result<(), String> {
    let has_mods = |i: &Instance| {
        let on = crate::browser::java::mods_list(&i.home);
        !next_build::files(&i.home).is_empty()
            && on.lines().any(|line| line.trim_end().ends_with("true"))
    };
    instances::hold_followers(tag, has_mods).map_err(|e| {
        trf(
            "The new build wasn't installed: which build your instances stay on couldn't be saved. {error}",
            &[("error", &e)],
        )
    })
}

/// The build `instance` stays on and the newer installed one it is held back from.
pub fn held_back(instance: &Instance) -> Option<(String, String)> {
    let settings = backend::Settings::load();
    instance.held_back(&backend::installed(), settings.selected.as_deref())
}

/// Checks every instance held back from a newer build and lets go of those whose mods all load
/// on it: the ones that stay, and why. Workers only.
pub fn settle() -> Vec<Waiting> {
    settle_with(next_build::check)
}

fn settle_with(check: impl Fn(&Path, &str) -> Result<Mods, String>) -> Vec<Waiting> {
    instances::list()
        .iter()
        .filter_map(|i| {
            let (on, to) = held_back(i)?;
            let checked = judge(i, &on, &to, &check).and_then(|check| {
                forget_fitting(i, &check.mods)?;
                Ok(check)
            });
            let state = match checked {
                Err(why) => State::Unknown(why),
                Ok(check) if nothing_new(i, &check.mods) => {
                    return match let_go(&i.id, &on, &to, None) {
                        Ok(()) => None,
                        Err(why) => Some(waiting(i, on, to, State::Unknown(why))),
                    };
                }
                Ok(check) if i.held.stayed.as_deref() == Some(to.as_str()) => State::Stayed(check),
                Ok(check) => State::Ask(check),
            };
            Some(waiting(i, on, to, state))
        })
        .collect()
}

fn waiting(i: &Instance, on: String, to: String, state: State) -> Waiting {
    Waiting {
        id: i.id.clone(),
        name: i.name.clone(),
        on,
        to,
        state,
    }
}

fn judge(
    i: &Instance,
    on: &str,
    to: &str,
    check: impl Fn(&Path, &str) -> Result<Mods, String>,
) -> Result<Check, String> {
    let mods = check(&i.home, to)?;
    let worlds = at_stake(&i.home, &mods);
    Ok(Check {
        on: on.to_owned(),
        to: to.to_owned(),
        mods,
        worlds,
    })
}

/// The worlds saved with a mod `mods` leaves out, or whose other version drops content.
fn at_stake(home: &Path, mods: &Mods) -> Vec<String> {
    let mut ids: Vec<String> = mods.unfit.iter().map(|m| m.id.clone()).collect();
    ids.extend(
        mods.fitting
            .iter()
            .filter(|m| m.drops)
            .map(|m| m.id.clone()),
    );
    worlds::saved_with(&worlds::list(home), &ids)
        .into_iter()
        .map(|(world, _)| world.name.clone())
        .collect()
}

fn left(m: &Unfit) -> String {
    format!("{} {}", m.id, m.version)
}

/// The player's yes to going on without a mod ends once the mod loads again: when a later build
/// breaks it, that is asked.
fn forget_fitting(i: &Instance, mods: &Mods) -> Result<(), String> {
    let mut off: Vec<String> = mods.unfit.iter().map(left).collect();
    off.extend(mods.fitting.iter().map(|m| format!("{} {}", m.id, m.from)));
    if i.held.without.iter().all(|m| off.contains(m)) {
        return Ok(());
    }
    instances::edit(&i.id, |meta| meta.held.without.retain(|m| off.contains(m))).map(|_| ())
}

/// Nothing to ask: every mod loads, or the player already went on without those that don't.
fn nothing_new(i: &Instance, mods: &Mods) -> bool {
    mods.fitting.is_empty() && mods.unfit.iter().all(|m| i.held.without.contains(&left(m)))
}

/// Ends the hold for a move from `on` to `to`, `without` these mods. A build installed since the
/// check wasn't checked: the instance is then held on `to`.
fn let_go(id: &str, on: &str, to: &str, without: Option<Vec<String>>) -> Result<(), String> {
    let selected = backend::Settings::load().selected;
    let installed = backend::installed_checked()?;
    if !installed.iter().any(|t| t == to) {
        return Err(backend::version_gone(to));
    }
    let channel = instances::find(id)?.channel;
    let newest = nightly::latest_for(channel, &installed, selected.as_deref());
    instances::edit(id, |meta| {
        // Changed meanwhile: the player's own choice stands.
        if meta.held.on.as_deref() != Some(on) {
            return;
        }
        meta.held.on = newest.filter(|n| n != to).map(|_| to.to_owned());
        meta.held.stayed = None;
        if let Some(without) = without {
            meta.held.without = without;
        }
    })
    .map(|_| ())
}

/// The player stays on the build the instance plays: `to` isn't asked about again.
pub fn stay(id: &str, to: &str) -> Result<(), String> {
    instances::edit(id, |meta| meta.held.stayed = Some(to.to_owned())).map(|_| ())
}

/// Takes back [`stay`].
pub fn ask_again(id: &str) -> Result<(), String> {
    instances::edit(id, |meta| meta.held.stayed = None).map(|_| ())
}

/// An update that changed nothing, because a version a mod was promised couldn't be installed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failed {
    /// Which mods, and why, for the player.
    pub said: Vec<String>,
    /// How many of them.
    pub count: usize,
    /// What going on without them does to the mods, and the worlds then at stake.
    pub mods: Mods,
    pub worlds: Vec<String>,
}

impl Failed {
    fn of(home: &Path, mods: &Mods, failed: &[(String, String)]) -> Self {
        let said = failed.iter().map(|(id, why)| {
            let m = mods.fitting.iter().find(|m| m.id == *id);
            trf(
                "{title} wasn't updated: {error}",
                &[("title", m.map_or(id, |m| &m.name)), ("error", why)],
            )
        });
        let said = said.collect();
        let mods = next_build::without(home, mods, failed);
        Failed {
            said,
            count: failed.len(),
            worlds: at_stake(home, &mods),
            mods,
        }
    }
}

/// The button that goes on after `failed`: worlds at stake are backed up first.
pub fn go_on_without(failed: &Failed) -> &'static str {
    match (failed.worlds.is_empty(), failed.count) {
        (true, 1) => tr("Go on without it"),
        (true, _) => tr("Go on without them"),
        (false, 1) => tr("Back up worlds and go on without it"),
        (false, _) => tr("Back up worlds and go on without them"),
    }
}

type Before<'a> = &'a dyn Fn() -> Result<(), String>;

/// Installs the versions of `mods` that load on installed build `to`, all of them or none.
pub fn install_fitting(home: &Path, to: &str, mods: &[Fitting]) -> Option<Failed> {
    let failed = next_build::install_fitting(home, to, mods, &|| Ok(()), &|_, _| {}).err()?;
    let mods = Mods {
        total: mods.len(),
        fitting: mods.to_vec(),
        unfit: Vec::new(),
    };
    Some(Failed::of(home, &mods, &failed))
}

/// Updates anyway: installs the versions that fit, with the worlds at stake backed up right
/// before when asked, then lets the instance go. A mod with none stays installed, and the game or
/// the build leaves it out. When a promised version can't be installed, nothing changes, and what
/// failed is returned: the player was told that mod comes along. Workers only.
pub fn update(
    id: &str,
    check: &Check,
    back_up: bool,
    progress: &dyn Fn(&str, f32),
) -> Result<Option<Failed>, String> {
    update_with(id, check, back_up, |home, mods, before| {
        next_build::install_fitting(home, &check.to, mods, before, progress)
    })
}

fn update_with(
    id: &str,
    check: &Check,
    back_up: bool,
    install: impl Fn(&Path, &[Fitting], Before<'_>) -> Result<(), Vec<(String, String)>>,
) -> Result<Option<Failed>, String> {
    let instance = instances::find(id)?;
    let unsaved = std::cell::RefCell::new(None);
    let before = || {
        let all = worlds::list(&instance.home);
        for world in all
            .iter()
            .filter(|w| back_up && check.worlds.contains(&w.name))
        {
            if let Err(why) = worlds::backup(&instance.home, world) {
                unsaved.replace(Some(why.clone()));
                return Err(why);
            }
        }
        Ok(())
    };
    if check.mods.fitting.is_empty() {
        before()?;
    } else if let Err(failed) = install(&instance.home, &check.mods.fitting, &before) {
        // A world that can't be backed up is no mod's failure.
        return match unsaved.take() {
            Some(why) => Err(why),
            None => Ok(Some(Failed::of(&instance.home, &check.mods, &failed))),
        };
    }
    let without = check.mods.unfit.iter().map(left).collect();
    let_go(id, &check.on, &check.to, Some(without))?;
    Ok(None)
}

/// A build as players read it.
pub fn build_name(tag: &str) -> String {
    nightly::update_name(tag).unwrap_or_else(|| tag.to_owned())
}

/// The builds of one move, by name. Two builds of one day share a name: then by their own.
pub fn names(on: &str, to: &str) -> (String, String) {
    let (on_name, to_name) = (build_name(on), build_name(to));
    if on_name == to_name {
        let own = |tag: &str| nightly::label(tag).unwrap_or_else(|| tag.to_owned());
        return (own(on), own(to));
    }
    (on_name, to_name)
}

/// What the dialog and the command line say first.
pub fn headline(check: &Check) -> String {
    let (_, to) = names(&check.on, &check.to);
    let off = check.mods.unfit.len();
    let args = [
        ("build", to.as_str()),
        ("off", &off.to_string()),
        ("count", &check.mods.total.to_string()),
    ];
    match off {
        0 => trf(
            "Some of your mods need another version for {build}. Each has one that fits.",
            &args,
        ),
        1 => trf(
            "1 of your {count} mods doesn't work with {build} yet.",
            &args,
        ),
        _ => trf(
            "{off} of your {count} mods don't work with {build} yet.",
            &args,
        ),
    }
}

/// What a start or an update without a window says about an instance that stays where it is.
pub fn lines(w: &Waiting) -> Vec<String> {
    let (on, to) = names(&w.on, &w.to);
    let args = [
        ("instance", w.name.as_str()),
        ("on", on.as_str()),
        ("to", to.as_str()),
    ];
    let mut out = vec![trf("{instance} stays on {on}.", &args)];
    match &w.state {
        State::Unknown(why) => out.push(unknown(&to, why)),
        State::Ask(check) | State::Stayed(check) => {
            out.push(headline(check));
            out.extend(check.mods.fitting.iter().map(|m| {
                trf(
                    "{mod}: {from} is replaced with {to}, which fits",
                    &[("mod", &m.name), ("from", &m.from), ("to", &m.to)],
                )
            }));
            out.extend(check.mods.unfit.iter().map(|m| {
                trf(
                    "{mod}: left out. {why}",
                    &[("mod", &m.name), ("why", &sentence(&m.why))],
                )
            }));
        }
    }
    out.push(how(&w.name));
    out
}

/// A reason on its own: elsewhere it follows a mod's name.
pub fn sentence(why: &str) -> String {
    let mut rest = why.chars();
    let first = rest.next().map(char::to_uppercase);
    first.into_iter().flatten().chain(rest).collect()
}

/// Why nothing is known about the mods on `build`.
pub fn unknown(build: &str, why: &str) -> String {
    trf(
        "Your mods couldn't be checked against {build}. {why}",
        &[("build", build), ("why", why)],
    )
}

/// How to update without a window.
pub fn how(name: &str) -> String {
    trf(
        "To update it anyway: horizon-launcher instance version \"{instance}\" latest",
        &[("instance", name)],
    )
}

/// The start of an instance held back, said without a check: it must not wait for one.
pub fn start_line(instance: &Instance) -> Option<String> {
    let (on, to) = held_back(instance)?;
    let (on, to) = names(&on, &to);
    Some(format!(
        "{} {}",
        trf(
            "{instance} plays {on}: some of its mods may not work with {to}, which is installed.",
            &[("instance", &instance.name), ("on", &on), ("to", &to)],
        ),
        how(&instance.name)
    ))
}

/// `instance version NAME latest`: what the window's Update anyway does. Worlds at stake are
/// backed up. Returns what to say; None when the instance isn't held back. When a mod's fitting
/// version can't be installed nothing changes, unless the player goes on `without_failed`.
pub fn update_named(
    query: &str,
    without_failed: bool,
    progress: &dyn Fn(&str, f32),
) -> Result<Option<Vec<String>>, String> {
    let i = instances::find(query)?;
    let Some((on, to)) = held_back(&i) else {
        return Ok(None);
    };
    let mut check = match judge(&i, &on, &to, next_build::check) {
        Ok(check) => check,
        // The player asked for the newest build by name: an unknown fit doesn't refuse it.
        Err(why) => {
            let (_, name) = names(&on, &to);
            let_go(&i.id, &on, &to, None)?;
            return Ok(Some(vec![unknown(&name, &why)]));
        }
    };
    let mut said = Vec::new();
    while let Some(failed) = update(&i.id, &check, !check.worlds.is_empty(), progress)? {
        said.extend(failed.said);
        if !without_failed {
            let (on, _) = names(&on, &to);
            said.push(trf(
                "{instance} stays on {on}.",
                &[("instance", &i.name), ("on", &on)],
            ));
            said.push(trf(
                "Try again, or go on without what failed: horizon-launcher instance version \"{instance}\" latest --without-failed",
                &[("instance", &i.name)],
            ));
            return Err(said.join("\n"));
        }
        (check.mods, check.worlds) = (failed.mods, failed.worlds);
    }
    if !check.mods.unfit.is_empty() {
        let names: Vec<&str> = check.mods.unfit.iter().map(|m| m.name.as_str()).collect();
        said.push(trf(
            "Left out until they have a version that fits: {mods}. They stay installed.",
            &[("mods", &names.join(", "))],
        ));
    }
    if !check.worlds.is_empty() {
        said.push(trf(
            "Backed up first: {worlds}.",
            &[("worlds", &check.worlds.join(", "))],
        ));
    }
    Ok(Some(said))
}

#[cfg(test)]
mod tests;
