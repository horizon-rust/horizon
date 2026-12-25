use super::*;
use horizon_launcher::backend::Release;

fn release_json(r: &Release) -> serde_json::Value {
    serde_json::json!({
        "tag": r.tag, "name": r.name, "date": r.date, "prerelease": r.prerelease,
        "available_here": r.asset.is_some(), "installed": backend::installed().contains(&r.tag),
    })
}

pub(super) fn list(installed: bool, as_json: bool) -> Result<(), String> {
    if installed {
        show_installed(as_json);
        return Ok(());
    }
    let releases = backend::releases()?;
    if as_json {
        json(releases.iter().map(release_json).collect());
        return Ok(());
    }
    let installed = backend::installed();
    for r in &releases {
        let state = match (installed.contains(&r.tag), r.asset.is_some()) {
            (true, _) => tr("installed"),
            (false, true) => "",
            (false, false) if r.withdrawn => tr("This version can no longer be downloaded."),
            (false, false) => tr("No build for this platform"),
        };
        println!("{:<15} {}  {}", r.tag, r.date, state);
    }
    Ok(())
}

fn show_installed(as_json: bool) {
    let installed = backend::installed();
    let selected = instances::selected().resolve_version(None).ok();
    if as_json {
        json(serde_json::json!({ "installed": installed, "selected": selected }));
        return;
    }
    if installed.is_empty() {
        println!("No version is installed.");
    }
    for tag in &installed {
        let mark = if selected.as_ref() == Some(tag) {
            "*"
        } else {
            " "
        };
        let state = if !backend::check_prepared(tag) {
            "not prepared"
        } else if backend::has_sounds(tag) {
            "prepared"
        } else {
            "prepared, no sounds (prepare again)"
        };
        let label = horizon_launcher::developer_install::label(tag);
        let label = label.as_deref().unwrap_or(tag);
        println!("{mark} {label}  {state}");
    }
}

pub(super) fn install(tag: &str, as_json: bool) -> Result<(), String> {
    let label = format!("Installing {tag}");
    let tag = backend::install_tag(tag, false, progress(label))?;
    say_held();
    if as_json {
        json(serde_json::json!({ "installed": tag, "prepared": backend::check_prepared(&tag) }));
    } else if backend::check_prepared(&tag) {
        println!("Installed {tag}. It is prepared already, from another installed version.");
    } else {
        println!("Installed {tag}. Prepare it next: horizon-launcher prepare --version {tag}");
    }
    Ok(())
}

pub(super) fn notes(tag: Option<&str>, as_json: bool) -> Result<(), String> {
    let r = backend::release_notes(tag)?;
    if as_json {
        json(serde_json::json!({ "tag": r.tag, "name": r.name, "date": r.date, "notes": r.body }));
    } else {
        let title = if r.name.is_empty() { &r.tag } else { &r.name };
        println!(
            "{title}\n{}  {}\n\n{}",
            r.tag,
            r.date,
            backend::markdown_to_text(&r.body)
        );
    }
    Ok(())
}

pub(super) fn update(check: bool, as_json: bool) -> Result<(), String> {
    let updates = backend::check_updates()?;
    if as_json && check {
        json(serde_json::json!({
            "horizon": updates.horizon.as_ref().map(|r| &r.tag),
            "launcher": updates.launcher.as_ref().and_then(|r| backend::launcher_version(&r.tag)),
            "launcher_current": backend::VERSION,
        }));
        return Ok(());
    }
    match &updates.horizon {
        None => println!("Horizon: up to date."),
        Some(r) if check => println!("Horizon: {} is available.", r.tag),
        Some(r) => {
            let tag =
                backend::install_tag(&r.tag, true, progress(format!("Installing {}", r.tag)))?;
            println!("Horizon: installed {tag}.");
        }
    }
    if !check {
        say_held();
    }
    match &updates.launcher {
        None => println!("Launcher: {} is up to date.", backend::VERSION),
        Some(r) => {
            let version = backend::launcher_version(&r.tag).unwrap_or_default();
            if check {
                println!(
                    "Launcher: {version} is available (this is {}).",
                    backend::VERSION
                );
            } else if !backend::self_update_allowed() {
                println!("Launcher: {version} is available; this build does not replace itself.");
            } else {
                backend::self_update(r, progress(format!("Updating the launcher to {version}")))?;
                println!("Launcher: updated to {version}. Restart the launcher to use it.");
            }
        }
    }
    Ok(())
}

/// Checks the instances held back from a newer build and says which stay where they are and why.
fn say_held() {
    for waiting in held_update::settle() {
        eprintln!("{}", held_update::lines(&waiting).join("\n"));
    }
}
