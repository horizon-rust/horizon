use super::*;
use horizon_launcher::{launch, loaders};

mod transfer;

pub(super) fn run(action: InstanceCmd, as_json: bool) -> Result<(), String> {
    let changed = match action {
        InstanceCmd::List => {
            list(as_json);
            return Ok(());
        }
        InstanceCmd::Create {
            name,
            copy,
            minecraft: None,
            ..
        } => {
            let copy = copy.as_deref().map(instances::find).transpose()?;
            instances::create(&name, copy.as_ref())?
        }
        InstanceCmd::Create {
            name,
            minecraft: Some(version),
            loader,
            loader_version,
            ..
        } => create_java(
            &name,
            &version,
            loader.as_deref(),
            loader_version.as_deref(),
        )?,
        InstanceCmd::Loader {
            instance,
            loader,
            version,
            list,
        } => {
            return configure_loader(&instance, &loader, version.as_deref(), list, as_json);
        }
        InstanceCmd::Versions { snapshots, old } => return versions(snapshots, old, as_json),
        InstanceCmd::Java {
            instance,
            home,
            auto,
            memory,
            args,
            window,
        } => configure_java(
            &instance,
            home,
            auto,
            memory,
            args.as_deref(),
            window.as_deref(),
        )?,
        InstanceCmd::Delete { instance } => return delete(&instance, as_json),
        InstanceCmd::Restore => instances::restore_default()?,
        InstanceCmd::Rename { instance, name } => {
            instances::edit(&instance, |m| m.name = Some(name))?
        }
        InstanceCmd::Icon { instance, icon } => {
            let icon = (icon != "none")
                .then(|| instances::Icon::parse(&icon))
                .transpose()?;
            instances::edit(&instance, |m| m.icon = icon)?
        }
        InstanceCmd::Group { instance, group } => instances::edit(&instance, |m| m.group = group)?,
        InstanceCmd::Select { instance } => instances::select(&instance)?,
        InstanceCmd::Version {
            instance,
            version,
            without_failed,
        } => {
            let pin = (version != "latest").then_some(version.as_str());
            if pin.is_none() {
                let label = tr("Updating mods").to_string();
                let bar = progress(label);
                let said = held_update::update_named(&instance, without_failed, &|_, f| bar(f))?;
                said.into_iter()
                    .flatten()
                    .for_each(|line| eprintln!("{line}"));
            }
            instances::pin_installed_version(&instance, pin)?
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
            let (i, found) = configure_launch(
                &instance,
                pre_launch.as_deref(),
                wrapper.as_deref(),
                post_exit.as_deref(),
                env.as_deref(),
                [
                    gamemode.as_deref(),
                    mangohud.as_deref(),
                    dedicated_gpu.as_deref(),
                ],
            )?;
            show_launch(&i, found, as_json);
            return Ok(());
        }
        InstanceCmd::Shortcut { instance, remove } => {
            return shortcut(instance.as_deref(), remove, as_json);
        }
        InstanceCmd::Others { folder } => return transfer::others(folder.as_deref(), as_json),
        InstanceCmd::CopyFrom {
            name,
            folder,
            new_name,
            minecraft,
        } => transfer::copy_from(
            &name,
            folder.as_deref(),
            new_name.as_deref(),
            minecraft.as_deref(),
            as_json,
        )?,
        InstanceCmd::Import {
            file,
            instance,
            java,
        } => {
            return transfer::import(&file, instance.as_deref(), java, as_json);
        }
        InstanceCmd::Export {
            instance,
            format,
            world,
            out,
        } => {
            return transfer::export(instance.as_deref(), format, &world, out, as_json);
        }
    };
    show_changed(&changed, as_json);
    Ok(())
}

fn list(as_json: bool) {
    let selected = instances::selected().id;
    let all = instances::list();
    if as_json {
        json(
            all.iter()
                .map(|i| instance_json(i, i.id == selected))
                .collect(),
        );
    } else {
        for i in &all {
            println!("{}", instance_line(i, i.id == selected));
        }
        if let Some(total) = total_line(&all, instances::total_played()) {
            println!("{total}");
        }
    }
}

fn show_changed(i: &instances::Instance, as_json: bool) {
    let selected = i.id == instances::selected().id;
    if as_json {
        json(instance_json(i, selected));
    } else {
        println!("{}", instance_line(i, selected));
    }
}

fn delete(instance: &str, as_json: bool) -> Result<(), String> {
    let gone = instances::delete(instance)?;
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
    Ok(())
}

fn versions(snapshots: bool, old: bool, as_json: bool) -> Result<(), String> {
    let versions = horizon_launcher::minecraft_versions::load()?;
    let shown: Vec<_> = versions.of(snapshots, old).collect();
    if as_json {
        json(serde_json::json!(shown));
    } else {
        for v in shown {
            let date = v.released.get(..10).unwrap_or("");
            println!("{}  {date}  {:?}", v.id, v.kind);
        }
    }
    Ok(())
}

fn create_java(
    name: &str,
    version: &str,
    loader: Option<&str>,
    loader_version: Option<&str>,
) -> Result<instances::Instance, String> {
    let versions = horizon_launcher::minecraft_versions::load()?;
    let id = &versions.find(version)?.id;
    // The loader first: a version it doesn't have makes no instance.
    let loader = loader
        .map(|kind| loaders::choose(kind, id, loader_version))
        .transpose()?;
    let made = instances::create_java(name, id)?;
    match loader {
        Some(loader) => instances::edit_id(&made.id, |m| {
            m.java.get_or_insert_default().loader = Some(loader)
        }),
        None => Ok(made),
    }
}

fn configure_loader(
    instance: &str,
    loader: &str,
    version: Option<&str>,
    list: bool,
    as_json: bool,
) -> Result<(), String> {
    let Some(java) = instances::find(instance)?.java else {
        return Err(format!(
            "{instance} is a Horizon instance: mod loaders are for Java instances."
        ));
    };
    if list {
        let kind = loaders::Kind::parse(loader)?;
        let listed = loaders::versions(kind, &java.minecraft, &backend::get_bytes)?;
        if as_json {
            json(serde_json::json!(listed));
        } else {
            for l in listed {
                println!("{}{}", l.version, if l.stable { "" } else { "  (beta)" });
            }
        }
        return Ok(());
    }
    let loader = match loader.trim() {
        "none" => None,
        kind => Some(loaders::choose(kind, &java.minecraft, version)?),
    };
    let changed = instances::edit(instance, |m| m.java.get_or_insert_default().loader = loader)?;
    show_changed(&changed, as_json);
    Ok(())
}

fn configure_java(
    instance: &str,
    home: Option<PathBuf>,
    auto: bool,
    memory: Option<u32>,
    args: Option<&str>,
    window: Option<&str>,
) -> Result<instances::Instance, String> {
    let window = window.map(parse_window).transpose()?;
    if instances::find(instance)?.java.is_none() {
        return Err(format!(
            "{instance} is a Horizon instance: Horizon is not a Java program."
        ));
    }
    instances::edit(instance, |m| {
        let java = m.java.get_or_insert_default();
        if auto {
            java.home = None;
        }
        java.home = home.or(java.home.take());
        java.memory_mb = memory.or(java.memory_mb);
        if let Some(args) = args {
            java.jvm_args = args.trim().to_string();
        }
        if let Some(window) = window {
            java.window = window;
        }
    })
}

fn configure_launch(
    instance: &str,
    pre_launch: Option<&str>,
    wrapper: Option<&str>,
    post_exit: Option<&str>,
    env: Option<&str>,
    switches: [Option<&str>; 3],
) -> Result<(instances::Instance, launch::Found), String> {
    let env = env.map(launch::parse_env).transpose()?;
    let [gamemode, mangohud, dedicated_gpu] = switches.map(|v| v.map(on_off));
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
            eprintln!("{name} isn't on this computer: the switch does nothing until it is.");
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
        false => instances::find(instance)?,
        true => instances::edit(instance, |m| {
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
    Ok((i, found))
}

fn show_launch(i: &instances::Instance, found: launch::Found, as_json: bool) {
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

fn shortcut(instance: Option<&str>, remove: bool, as_json: bool) -> Result<(), String> {
    use horizon_launcher::shortcut;
    let i = named_or_selected(instance)?;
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
    Ok(())
}
