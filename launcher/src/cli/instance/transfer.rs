use super::*;
use horizon_launcher::other_launchers;

/// The other launchers' instances in `folder`, else in their default folders.
fn other_instances(folder: Option<&Path>) -> Result<Vec<other_launchers::Found>, String> {
    use horizon_launcher::sources::{Folders, Os};
    Ok(match folder {
        Some(dir) if !dir.is_dir() => return Err(format!("{} isn't a folder.", dir.display())),
        Some(dir) => other_launchers::in_folder(dir, None),
        None => {
            let folders = Folders::current().ok_or("No home folder.")?;
            other_launchers::scan(Os::current(), &folders)
        }
    })
}
/// Where `instance others` looked when it found nothing, and what it looks for.
fn no_other_instances(folder: Option<&Path>) -> String {
    use horizon_launcher::sources::{Folders, Os};
    match folder {
        Some(dir) => format!(
            "No other launcher's instance found in {}. Name a launcher's own folder (the \
             official launcher's .minecraft, Prism Launcher, MultiMC, ATLauncher, the Modrinth \
             App, the CurseForge app's minecraft folder), a folder of instances (instances, or \
             the CurseForge app's Instances), or one instance's folder.",
            dir.display()
        ),
        None => {
            let looked: String = Folders::current()
                .map(|f| other_launchers::scanned_folders(Os::current(), &f))
                .unwrap_or_default()
                .iter()
                .map(|d| format!("\n    {}", d.display()))
                .collect();
            format!(
                "No other launcher's instance found. Looked in:{looked}\nKeep yours somewhere \
                 else? Name that folder with --folder."
            )
        }
    }
}
fn other_plays(f: &other_launchers::Found) -> String {
    match (&f.minecraft, &f.loader) {
        (None, _) => "Minecraft version not recorded: copy-from --minecraft <version>".into(),
        (Some(v), Some(l)) => format!("Minecraft {v} with {} {}", l.name, l.version),
        (Some(v), None) => format!("Minecraft {v}"),
    }
}
fn other_json(f: &other_launchers::Found) -> serde_json::Value {
    serde_json::json!({
        "launcher": f.launcher, "name": f.name, "minecraft": f.minecraft,
        "loader": f.loader.as_ref().map(|l| l.name),
        "loader_version": f.loader.as_ref().map(|l| &l.version),
        "game": f.game, "shared": f.shared,
    })
}

pub(super) fn others(folder: Option<&Path>, as_json: bool) -> Result<(), String> {
    let found = other_instances(folder)?;
    if as_json {
        json(found.iter().map(other_json).collect());
        return Ok(());
    }
    if found.is_empty() {
        println!("{}", no_other_instances(folder));
    }
    for f in &found {
        println!(
            "{}  ({}, {})\n    {}",
            f.name,
            f.launcher,
            other_plays(f),
            f.game.display()
        );
    }
    Ok(())
}

pub(super) fn copy_from(
    name: &str,
    folder: Option<&Path>,
    new_name: Option<&str>,
    minecraft: Option<&str>,
    as_json: bool,
) -> Result<instances::Instance, String> {
    let found = other_instances(folder)?;
    let mut matching = found.iter().filter(|f| f.name == name);
    let f = match (matching.next(), matching.next()) {
        (Some(one), None) => one,
        (None, _) => {
            return Err(format!(
                "No other launcher has an instance called {name}: \
                 horizon-launcher instance others"
            ));
        }
        _ => {
            return Err(format!(
                "More than one launcher has an instance called {name}: say which \
                 with --folder."
            ));
        }
    };
    let target = new_name.unwrap_or(&f.name);
    let made = other_launchers::import(f, target, minecraft).map_err(|e| {
        if e == instances::name_taken(target.trim()) {
            instances::name_taken_with_flag(target.trim())
        } else {
            e
        }
    })?;
    let unsupported = other_launchers::loader(f).is_none();
    if let Some(l) = f.loader.as_ref().filter(|_| unsupported && !as_json) {
        println!(
            "{} {} isn't installed for it yet: its mods are copied and wait for it.",
            l.name, l.version
        );
    }
    Ok(made)
}

pub(super) fn import(
    file: &Path,
    instance: Option<&str>,
    java: bool,
    as_json: bool,
) -> Result<(), String> {
    use horizon_launcher::import::{self, Dropped};
    use horizon_launcher::modpacks;
    if java {
        let i = horizon_launcher::instances_mrpack::import(file, &|line, _| eprintln!("{line}"))?;
        show_import(&i, true, as_json);
        return Ok(());
    }
    match import::what(file)? {
        Dropped::Instance => {
            let i = import::import_instance(file, &|line, _| eprintln!("{line}"))?;
            show_import(&i, false, as_json);
        }
        Dropped::Modpack => {
            let pack = modpacks::import(file, &|line: String| eprintln!("{line}"))?;
            println!("{} ({})", modpacks::outcome(&pack), pack.summary());
            println!(
                "Port and play it: horizon-launcher modpack port {}",
                pack.slug
            );
        }
        // A game build is its own command: nothing signed it, so only
        // `import-build --trust-unsigned` installs one. This command is
        // also the agents' `instance_import` tool, which must never
        // trust a program for the player.
        Dropped::Build => {
            return Err(trf(
                "{file} is an unsigned game build: if you trust it, import it with horizon-launcher import-build --trust-unsigned.",
                &[("file", &file.display().to_string())],
            ));
        }
        Dropped::Pack(_) => {
            let i = named_or_selected(instance)?;
            let p = horizon_launcher::packs::add(&i.home, file)?;
            println!(
                "Added {} to {}: turn it on with horizon-launcher packs on",
                p.title, i.name
            );
        }
        Dropped::DataPack => {
            return Err(format!(
                "{} is a data pack: put it into a world with horizon-launcher worlds \
                 datapack-add <world> <file>",
                file.display()
            ));
        }
    }
    Ok(())
}

fn show_import(i: &instances::Instance, java: bool, as_json: bool) {
    if as_json {
        json(instance_json(i, false));
    } else if java {
        println!(
            "Made the Java instance {} in {}: horizon-launcher play --instance \"{}\"",
            i.name,
            i.home.display(),
            i.name
        );
    } else {
        println!(
            "Made the instance {} in {}: horizon-launcher instance select \"{}\"",
            i.name,
            i.home.display(),
            i.name
        );
        println!("{}", instance_line(i, false));
    }
}

pub(super) fn export(
    instance: Option<&str>,
    format: ExportFormat,
    world: &[String],
    out: Option<PathBuf>,
    as_json: bool,
) -> Result<(), String> {
    use horizon_launcher::export::{self, Format};
    let i = named_or_selected(instance)?;
    let format = match format {
        ExportFormat::Mrpack => Format::Mrpack,
        ExportFormat::Zip => Format::Zip,
    };
    let worlds = world
        .iter()
        .map(|w| horizon_launcher::worlds::find(&i.home, w).map(|w| w.folder))
        .collect::<Result<Vec<_>, _>>()?;
    let linked = match format {
        Format::Mrpack => export::linkable(&i.home, &export::from_modrinth),
        Format::Zip => Vec::new(),
    };
    let out = match out {
        Some(out) => out,
        None => export::free_path(
            &std::env::current_dir().map_err(|e| e.to_string())?,
            &i.name,
            format,
        ),
    };
    let done = export::export(&i.home, &i.name, format, &worlds, &linked, &out)?;
    if as_json {
        json(serde_json::json!({
            "path": done.path, "copied": done.copied, "linked": done.linked,
            "worlds": done.worlds,
        }));
    } else {
        println!(
            "Exported {} to {}: {} files, {} listed by their Modrinth download{}.",
            i.name,
            done.path.display(),
            done.copied,
            done.linked,
            match done.worlds.is_empty() {
                true => String::new(),
                false => format!(", worlds: {}", done.worlds.join(", ")),
            }
        );
    }
    Ok(())
}
