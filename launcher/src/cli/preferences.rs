use super::*;
use horizon_launcher::{agents, storage::Storage};

pub(super) fn settings(
    key: Option<&str>,
    value: Option<&str>,
    as_json: bool,
) -> Result<(), String> {
    let mut settings = backend::Settings::load();
    if let Some(key) = key {
        let value = value.ok_or("settings KEY VALUE: the value is missing")?;
        if key == "selected-version" {
            instances::use_version(value)?;
        } else {
            set_setting(&mut settings, key, value)?;
            settings.save()?;
            horizon_launcher::proxy::announce(
                settings.proxy.clone(),
                settings.custom_cert_path.clone(),
            );
        }
    }
    let all = settings_json(&settings);
    if as_json {
        json(all);
    } else {
        for (key, value) in all.as_object().into_iter().flatten() {
            println!("{key}: {value}");
        }
    }
    Ok(())
}

pub(super) fn game_args(args: Option<String>, as_json: bool) -> Result<(), String> {
    let mut settings = backend::Settings::load();
    if let Some(line) = args {
        settings.game_args = line;
        settings.save()?;
    }
    let line = settings.game_args;
    if as_json {
        json(serde_json::json!({
            "game_args": line,
            "parsed": backend::split_args(&line),
        }));
    } else if line.is_empty() {
        println!("No extra game arguments.");
    } else {
        println!("Game arguments: {line}");
    }
    Ok(())
}

pub(super) fn no_ai(state: Option<&str>, as_json: bool) -> Result<(), String> {
    if let Some(state) = state {
        backend::set_no_ai(state == "on")?;
    }
    let on = backend::no_ai();
    if as_json {
        json(serde_json::json!({ "no_ai": on }));
    } else if on {
        println!("No AI is on: every AI feature is hidden and off.");
    } else {
        println!("No AI is off: AI features are available.");
    }
    Ok(())
}

pub(super) fn agent_config(client: Option<&str>, test: bool, as_json: bool) -> Result<(), String> {
    if test {
        let tools = agents::self_test(&backend::update_target())?;
        if as_json {
            json(serde_json::json!({ "answered": true, "tools": tools }));
        } else {
            println!("The MCP server answered with {tools} tools.");
        }
        return Ok(());
    }
    let exe = &backend::update_target();
    if as_json {
        let mut all = agents::json(exe);
        if let Some(id) = client {
            all["clients"] = all["clients"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|c| c["id"] == id)
                .cloned()
                .collect();
        }
        json(all);
        return Ok(());
    }
    for c in agents::clients(exe)
        .iter()
        .filter(|c| client.is_none_or(|id| id == c.id))
    {
        println!("{}", c.name);
        if let Some(line) = c.add_line() {
            println!("  Add it with:  {line}");
        }
        println!("  Or put this in {}:", c.file);
        for line in c.config.lines() {
            println!("    {line}");
        }
        println!();
    }
    println!("Then ask your agent to say hello: it can call the links tool, or play.");
    Ok(())
}

pub(super) enum Integration {
    DesktopEntry,
    CliPath,
}

pub(super) fn integration(target: Integration, remove: bool) -> Result<(), String> {
    use Integration::{CliPath, DesktopEntry};
    let mut settings = backend::Settings::load();
    match target {
        DesktopEntry => settings.desktop_entry = Some(!remove),
        CliPath => settings.cli_path = Some(!remove),
    }
    settings.save()?;
    match (target, remove) {
        (DesktopEntry, true) => {
            horizon_launcher::desktop::remove()?;
            println!("Removed Horizon from the applications menu.");
        }
        (DesktopEntry, false) => {
            horizon_launcher::desktop::install(backend::exe_path())?;
            println!("Horizon is in the applications menu.");
        }
        (CliPath, true) => {
            horizon_launcher::cli_path::remove()?;
            println!("{}", tr("Removed Horizon's command line tool."));
        }
        (CliPath, false) => {
            let installed = horizon_launcher::cli_path::install(backend::exe_path())?;
            println!(
                "{}",
                trf(
                    "Linked {path}.",
                    &[("path", &installed.link.display().to_string())]
                )
            );
            if installed.startup.is_some() {
                println!("{}", tr("Open a new Terminal to use it."));
            }
        }
    }
    Ok(())
}

pub(super) fn storage(clear: Option<ClearStorage>) -> Result<(), String> {
    let storage = Storage::open().map_err(native_mods::cache_error)?;
    let (row, all) = match clear {
        Some(ClearStorage::Row(row)) => (Some(row), false),
        Some(ClearStorage::All) => (None, true),
        None => (None, false),
    };
    let report = storage.report(row, all).map_err(native_mods::cache_error)?;
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
    if row.is_some() || all {
        if let Some(kept) = report.rows.iter().flat_map(|row| &row.kept).next() {
            return Err(kept.reason.clone());
        }
    }
    Ok(())
}
