use super::*;

pub(super) fn run(action: InstanceCmd, as_json: bool) -> Result<(), String> {
    use instances::Icon;
    let value = instance_json;
    let line = |i: &instances::Instance, selected: bool| {
        println!("{}", instance_line(i, selected));
    };
    let changed = |i: instances::Instance| {
        let selected = i.matches_home_id(&instances::selected().id);
        match as_json {
            true => json(value(&i, selected)),
            false => line(&i, selected),
        }
    };
    match action {
        InstanceCmd::List => {
            let (all, total, _) = instances::listing();
            let selected = &instances::selected_in(&all, &backend::Settings::load()).id;
            if as_json {
                json(
                    all.iter()
                        .map(|i| value(i, i.matches_home_id(selected)))
                        .collect(),
                );
            } else {
                all.iter()
                    .for_each(|i| line(i, i.matches_home_id(selected)));
                if let Some(total) = total_line(&all, total) {
                    println!("{total}");
                }
            }
        }
        InstanceCmd::Create { name, copy } => {
            let copy = copy.as_deref().map(instances::find).transpose()?;
            changed(instances::create(&name, copy.as_ref())?)
        }
        InstanceCmd::Delete { instance } => {
            let gone = instances::delete(&instance)?;
            let trashed = (gone.kind != instances::Kind::Default).then_some(&gone.work);
            match as_json {
                true => json(serde_json::json!({"deleted": gone.id, "trashed": trashed})),
                false if gone.kind == instances::Kind::Default => {
                    println!(
                        "{}",
                        trf(
                            "{name} was removed from the launcher. Its worlds stay on disk; bring it back with {command}.",
                            &[
                                ("name", &gone.name),
                                ("command", "horizon-launcher instance restore"),
                            ],
                        )
                    );
                }
                false => println!("{} is in the Trash.", gone.name),
            }
        }
        InstanceCmd::Restore => changed(instances::restore_default()?),
        InstanceCmd::Rename { instance, name } => {
            changed(instances::edit(&instance, |m| m.name = Some(name))?)
        }
        InstanceCmd::Icon { instance, icon } => {
            let icon = (icon != "none").then(|| Icon::parse(&icon)).transpose()?;
            changed(instances::edit(&instance, |m| m.icon = icon)?)
        }
        InstanceCmd::Group { instance, group } => {
            changed(instances::edit(&instance, |m| m.group = group)?)
        }
        InstanceCmd::Select { instance } => changed(instances::select(&instance)?),
        InstanceCmd::Version {
            instance,
            version,
            without_failed,
            skip_mod_check,
        } => {
            let pin = (version != "latest").then_some(version.as_str());
            if skip_mod_check {
                let i = instances::find(&instance)?;
                if pin.is_some() {
                    return Err(held_update::recovery_hint(&i.id));
                }
                let (on, to) = held_update::held_back(&i)
                    .ok_or_else(|| tr("Already up to date.").to_owned())?;
                eprintln!("{}", held_update::recovery_cli(&i.home, &on, &to));
                held_update::recover_missing(&i.id, &on, &to)?;
                changed(instances::find_id(&i.id)?);
                return Ok(());
            }
            if pin.is_none() {
                let label = tr("Updating mods").to_string();
                let bar = progress(label);
                let said = held_update::update_named(&instance, without_failed, &|_, f| bar(f))?;
                said.into_iter()
                    .flatten()
                    .for_each(|line| eprintln!("{line}"));
            }
            changed(instances::pin_installed_version(&instance, pin)?)
        }
        InstanceCmd::Launch {
            instance,
            pre_launch,
            wrapper,
            env,
            gamemode,
            mangohud,
            dedicated_gpu,
            post_exit,
        } => {
            use horizon_launcher::launch;
            let env = env.as_deref().map(launch::parse_env).transpose()?;
            let [gamemode, mangohud, dedicated_gpu] =
                [gamemode, mangohud, dedicated_gpu].map(|v| v.as_deref().map(on_off));
            let [gamemode, mangohud, dedicated_gpu] = [
                gamemode.transpose()?,
                mangohud.transpose()?,
                dedicated_gpu.transpose()?,
            ];
            let found = launch::Found::here();
            for (on, has, name) in [
                (gamemode, found.gamemode, "GameMode (gamemoderun)"),
                (mangohud, found.mangohud, "MangoHud"),
                (dedicated_gpu, found.two_gpus, "A second graphics card"),
            ] {
                if on == Some(true) && !has {
                    eprintln!(
                        "{name} isn't on this computer: the switch does nothing until it is."
                    );
                }
            }
            let changing = pre_launch.is_some()
                || wrapper.is_some()
                || post_exit.is_some()
                || env.is_some()
                || gamemode.is_some()
                || mangohud.is_some()
                || dedicated_gpu.is_some();
            let i = match changing {
                false => instances::find(&instance)?,
                true => instances::edit(&instance, |m| {
                    if let Some(p) = pre_launch {
                        m.launch.pre_launch = p.trim().to_string();
                    }
                    if let Some(w) = wrapper {
                        m.launch.wrapper = w.trim().to_string();
                    }
                    if let Some(p) = post_exit {
                        m.launch.post_exit = p.trim().to_string();
                    }
                    if let Some(e) = env {
                        m.launch.env = e;
                    }
                    if let Some(on) = gamemode {
                        m.launch.gamemode = on;
                    }
                    if let Some(on) = mangohud {
                        m.launch.mangohud = on;
                    }
                    if let Some(on) = dedicated_gpu {
                        m.launch.dedicated_gpu = on;
                    }
                })?,
            };
            let l = &i.launch;
            if as_json {
                json(serde_json::json!({
                    "instance": i.id, "pre_launch": l.pre_launch, "wrapper": l.wrapper, "env": l.env,
                    "post_exit": l.post_exit,
                    "gamemode": l.gamemode, "mangohud": l.mangohud, "dedicated_gpu": l.dedicated_gpu,
                    "found": {
                        "gamemode": found.gamemode, "mangohud": found.mangohud,
                        "two_gpus": found.two_gpus, "nvidia": found.nvidia,
                    },
                }));
            } else {
                println!(
                    "{}: {}",
                    i.name,
                    l.summary().unwrap_or("nothing around the game".into())
                );
                println!("  pre-launch: {}", l.pre_launch);
                println!("  wrapper:    {}", l.wrapper);
                println!("  env:        {}", launch::env_line(&l.env));
                println!("  post-exit:  {}", l.post_exit);
                let yes = |b: bool| if b { "on" } else { "off" };
                for (name, on, has) in [
                    ("gamemode:", l.gamemode, found.gamemode),
                    ("mangohud:", l.mangohud, found.mangohud),
                    ("gpu:", l.dedicated_gpu, found.two_gpus),
                ] {
                    let note = if has { "" } else { " (not on this computer)" };
                    println!("  {name:<11} {}{note}", yes(on));
                }
            }
        }
        InstanceCmd::Shortcut { instance, remove } => {
            use horizon_launcher::shortcut;
            let i = match instance {
                Some(name) => instances::find(&name)?,
                None => instances::selected(),
            };
            let paths = match remove {
                false => shortcut::make(&backend::update_target(), &i.id, &i.name)?,
                true => shortcut::remove(&i.id)?,
            };
            if as_json {
                json(serde_json::json!({ "instance": i.id, "paths": paths }));
            } else if remove && paths.is_empty() {
                println!("{} has no shortcut.", i.name);
            } else {
                let did = if remove { "Moved to the trash" } else { "Made" };
                for path in paths {
                    println!("{did}: {}", path.display());
                }
            }
        }
        InstanceCmd::Import { file, instance } => {
            use horizon_launcher::import::{self, Dropped};
            use horizon_launcher::modpacks;
            match import::what(&file)? {
                Dropped::Instance => {
                    let i = import::import_instance(&file, &|line, _| eprintln!("{line}"))?;
                    if as_json {
                        json(value(&i, false));
                    } else {
                        println!(
                            "Made the instance {} in {}: horizon-launcher instance select \"{}\"",
                            i.name,
                            i.home.display(),
                            i.name
                        );
                        println!("{}", instance_line(&i, false));
                    }
                }
                Dropped::Modpack => {
                    let pack = modpacks::import(&file, &|line: String| eprintln!("{line}"))?;
                    if as_json {
                        json(content::modpack_json(&pack));
                    } else {
                        println!("{} ({})", modpacks::outcome(&pack), pack.summary());
                        println!(
                            "Port and play it: horizon-launcher modpack port {}",
                            pack.slug
                        );
                    }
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
                    let i = match instance {
                        Some(name) => instances::find(&name)?,
                        None => instances::selected(),
                    };
                    let p = horizon_launcher::packs::add(&i.home, &file)?;
                    match as_json {
                        true => json(content::pack_json(&p)),
                        false => println!(
                            "Added {} to {}: turn it on with horizon-launcher packs on",
                            p.title, i.name
                        ),
                    }
                }
                Dropped::DataPack => {
                    return Err(format!(
                        "{} is a data pack: put it into a world with horizon-launcher worlds \
                         datapack-add <world> <file>",
                        file.display()
                    ));
                }
            }
        }
        InstanceCmd::Export {
            instance,
            format,
            world,
            out,
        } => {
            use horizon_launcher::export::{self, Format};
            let i = match instance {
                Some(name) => instances::find(&name)?,
                None => instances::selected(),
            };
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
        }
    }
    Ok(())
}
