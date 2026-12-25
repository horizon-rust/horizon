use super::*;
use horizon_launcher::browser::{
    horizon, installed, java_instance, Kind, Project, Query, Source, SourceId,
};
use horizon_launcher::modpacks;

pub(super) fn run(action: ModsCmd, as_json: bool) -> Result<(), String> {
    // What the browser installs goes into an instance's game folder; Java mods' checks are kept
    // in the default one, shared by all.
    let instance = match &action {
        ModsCmd::List { instance }
        | ModsCmd::Search { instance, .. }
        | ModsCmd::Install { instance, .. }
        | ModsCmd::Update { instance, .. }
        | ModsCmd::Remove { instance, .. }
        | ModsCmd::AddGithub { instance, .. }
        | ModsCmd::UpdateGithub { instance, .. }
        | ModsCmd::Enable { instance, .. }
        | ModsCmd::Disable { instance, .. } => Some(named_or_selected(instance.as_deref())?),
        ModsCmd::Check { .. } => None,
    };
    // A Java instance gets the source's own files, for its version and loader.
    let java = instance
        .as_ref()
        .and_then(|i| i.java.as_ref())
        .map(|j| j.target());
    let default_home;
    let home: &Path = match (&action, &instance) {
        (ModsCmd::Search { .. }, _) | (_, None) => {
            default_home = backend::game_home();
            &default_home
        }
        (_, Some(i)) => &i.home,
    };
    // What is found, installed and updated is for the game this instance plays.
    let _game = instance
        .as_ref()
        .map(|i| horizon_launcher::game_shader_api::for_home(&i.home));
    if !matches!(action, ModsCmd::Search { .. }) {
        check_revocations(home)?;
    }
    let java = java.as_ref();
    match action {
        ModsCmd::List { .. } => list(home, java.is_some(), as_json)?,
        ModsCmd::Search {
            text,
            kind,
            everything,
            source,
            ..
        } => {
            search(
                instance.as_ref(),
                java,
                &text,
                kind,
                everything,
                source,
                as_json,
            )?;
        }
        ModsCmd::Check {
            project,
            everything,
            source,
        } => {
            check(home, &*source.get()?, &project, everything, as_json)?;
        }
        ModsCmd::Install {
            project,
            everything,
            source,
            world,
            go_back,
            instance,
        } => {
            let target = Destination {
                home,
                java,
                instance: instance.as_deref(),
            };
            install(
                target,
                &*source.get()?,
                &project,
                world.as_deref(),
                everything,
                go_back,
                as_json,
            )?;
        }
        ModsCmd::Update {
            project,
            check,
            instance,
        } => {
            let target = Destination {
                home,
                java,
                instance: instance.as_deref(),
            };
            update(&target, project.as_deref(), check)?;
        }
        ModsCmd::AddGithub {
            url,
            mod_id,
            all,
            trust_native_code,
            ..
        } => {
            let link = github_mods::parse(&url)?;
            let found = github_mods::resolve(&link, &github_mods::api)?;
            github_native(
                home,
                java.is_some(),
                &found,
                mod_id.as_deref(),
                all,
                trust_native_code,
            )?;
        }
        ModsCmd::UpdateGithub {
            id,
            check,
            trust_native_code,
            ..
        } => {
            update_github(
                home,
                java.is_some(),
                id.as_deref(),
                check,
                trust_native_code,
            )?;
        }
        ModsCmd::Remove { project, .. }
            if java.is_none() && github_mods::origin(home, &project).is_some() =>
        {
            github_mods::remove(home, &project)?;
            println!("Removed {project} (installed from GitHub).");
        }
        ModsCmd::Remove { project, .. } => {
            let e = match java {
                Some(_) => java_instance::remove(home, &project)?,
                None => installed::remove(home, &project)?,
            };
            println!("Removed {} ({}).", e.title, e.file);
        }
        ModsCmd::Enable { project, .. } => set_enabled(home, java.is_some(), &project, true)?,
        ModsCmd::Disable { project, .. } => set_enabled(home, java.is_some(), &project, false)?,
    }
    Ok(())
}

// Search is read-only and looks at the default home: a malformed
// registry there must not stop it. The strict preflight (and the
// revocation it feeds) belongs to the commands that act on installs.
fn check_revocations(home: &Path) -> Result<(), String> {
    let from_registry = installed::Installed::load(home)?
        .entries
        .iter()
        .any(|e| e.source == SourceId::Horizon);
    if from_registry {
        if let Ok(index) = horizon::index() {
            for said in horizon::turn_off_revoked(&index, home) {
                eprintln!("{said}");
            }
        }
    }
    Ok(())
}

fn entry_json(e: &installed::Entry) -> serde_json::Value {
    serde_json::to_value(e).unwrap_or_default()
}

fn progress_line(label: &str, f: f32) {
    progress(label.to_string())(f);
}

fn list(home: &Path, java: bool, as_json: bool) -> Result<(), String> {
    let list = installed::Installed::load(home)?.entries;
    if as_json {
        json(list.iter().map(entry_json).collect());
    } else if list.is_empty() && github_mods::origins(home).is_empty() {
        println!("Nothing installed from the browser yet: horizon-launcher mods search <text>");
    }
    for o in github_mods::origins(home)
        .iter()
        .filter(|_| !as_json && !java)
    {
        println!(
            "{} {}  (native mod, from GitHub: {})\n  {}",
            o.id,
            o.version,
            o.label(),
            o.source_url()
        );
    }
    if as_json {
        return Ok(());
    }
    for e in &list {
        let off = java && !java_instance::is_on(home, e);
        println!(
            "{}{}  {}  ({}, {})\n  {}  {}",
            e.title,
            if off { " (off)" } else { "" },
            e.number,
            e.source.label(),
            e.slug,
            e.file,
            e.checksum
        );
    }
    Ok(())
}

fn search(
    instance: Option<&instances::Instance>,
    java: Option<&java_instance::Target>,
    text: &[String],
    kind: KindArg,
    everything: bool,
    source: SourceArg,
    as_json: bool,
) -> Result<(), String> {
    let kind = match kind {
        KindArg::Resource => Kind::ResourcePack,
        KindArg::Modpack => Kind::Modpack,
        KindArg::Mod => Kind::Mod,
        KindArg::Shader => Kind::Shader,
        KindArg::Datapack => Kind::DataPack,
    };
    if let Some(target) = java {
        let (source, text) = (source.get()?, text.join(" "));
        let mut found = source.search(&target.query(&text, kind))?;
        if source.id().named(&text).is_some() {
            target.mark(&mut found, |p| source.versions(p));
        }
        show_java(&found, as_json);
        return Ok(());
    }
    let mut query = Query {
        everything,
        ..Query::new(&text.join(" "), kind)
    };
    let source = source.get()?;
    if let Some(i) = instance {
        query.for_instance(source.id(), i);
    }
    let found = source.search(&query)?;
    let datapack = kind == Kind::DataPack;
    if as_json {
        json(found.iter().map(|p| project_json(p, instance)).collect());
        return Ok(());
    }
    if datapack && !found.is_empty() {
        println!("{}\n", horizon_launcher::browser::datapack_support());
    }
    for p in &found {
        print_project(p, instance, datapack);
    }
    Ok(())
}

fn show_java(found: &[Project], as_json: bool) {
    if as_json {
        json(
            found
                .iter()
                .map(|p| {
                    serde_json::json!({
                        "id": p.id, "slug": p.slug, "title": p.title, "summary": p.summary,
                        "author": p.author, "downloads": p.downloads, "page": p.page,
                        "license": p.license, "blocked": p.blocked,
                    })
                })
                .collect(),
        );
        return;
    }
    for p in found {
        println!(
            "{}  ({})  {} downloads\n  {}",
            p.title, p.slug, p.downloads, p.summary
        );
        if let Some(why) = &p.blocked {
            println!("  {why}");
        }
    }
}

fn project_json(p: &Project, instance: Option<&instances::Instance>) -> serde_json::Value {
    let support = p.support();
    serde_json::json!({
        "id": p.id, "slug": p.slug, "title": p.title, "summary": p.summary,
        "author": p.author, "downloads": p.downloads, "page": p.page,
        "license": p.license, "support": support.label(), "reason": support.reason(),
        "built_for": p.built_for,
        "about": if p.source == SourceId::Horizon { horizon::trust_and_capabilities(&p.id, instance) } else { Vec::new() },
    })
}

fn print_project(p: &Project, instance: Option<&instances::Instance>, datapack: bool) {
    let support = p.support();
    if p.source == SourceId::Horizon {
        println!("{}  ({})  {}\n  {}", p.title, p.slug, p.author, p.summary);
        if let Some(target) = &p.built_for {
            println!("  {target}");
        }
        for line in horizon::trust_and_capabilities(&p.id, instance) {
            println!("  {line}");
        }
        if let Some(why) = support.reason() {
            println!("  {} · {why}", support.label());
        }
        return;
    }
    let unchecked = p.kind == Kind::Mod && support.installable();
    println!(
        "{}  ({})  {} · {} downloads\n  {}",
        p.title,
        p.slug,
        if unchecked {
            "Not checked"
        } else {
            support.label()
        },
        p.downloads,
        p.summary
    );
    if unchecked {
        println!("  horizon-launcher mods check {}", p.slug);
    } else if datapack {
        println!("  horizon-launcher mods install {} --world <world>", p.slug);
    } else if let Some(why) = support.reason() {
        println!("  {why}");
    }
}

fn check(
    home: &Path,
    source: &dyn Source,
    project: &str,
    everything: bool,
    as_json: bool,
) -> Result<(), String> {
    let p = source.project(project)?;
    if p.kind != Kind::Mod {
        return Err(format!("{} isn't a Java mod.", p.title));
    }
    let (version, c) = horizon_launcher::browser::java::check_project(
        home,
        source,
        &p,
        everything,
        &progress(p.title.clone()),
    )?;
    if as_json {
        let mut v = serde_json::to_value(&c).unwrap_or_default();
        v["version"] = version.number.into();
        v["label"] = c.verdict.label().into();
        println!("{v}");
        return Ok(());
    }
    println!(
        "{} {} ({} {}): {}. {}",
        p.title,
        version.number,
        c.loader,
        c.mod_id,
        c.verdict.label(),
        c.summary
    );
    for line in &c.ports {
        println!("  ports: {line}");
    }
    for line in &c.skipped {
        println!("  doesn't: {line}");
    }
    Ok(())
}

/// The name as typed is needed for the command offered when an update would go backwards.
struct Destination<'a> {
    home: &'a Path,
    java: Option<&'a java_instance::Target>,
    instance: Option<&'a str>,
}

fn install(
    target: Destination<'_>,
    source: &dyn Source,
    project: &str,
    world: Option<&str>,
    everything: bool,
    go_back: bool,
    as_json: bool,
) -> Result<(), String> {
    let Destination {
        home,
        java,
        instance,
    } = target;
    let p = source.project(project)?;
    if let Some(world) = world {
        return install_datapack(home, source, &p, world, everything, as_json);
    }
    if p.kind == Kind::DataPack {
        return Err(format!(
            "{} is a data pack: say which world with --world.",
            p.title
        ));
    }
    if p.kind == Kind::Modpack {
        return install_pack(source, &p, as_json);
    }
    let done = match java {
        Some(target) => java_instance::install(source, target, &p, home, &progress_line)?,
        None if go_back => installed::install(source, &p, everything, home, &progress_line)?,
        None => {
            let command = horizon::go_back_command(&p.id, instance);
            let refusal = |old: &installed::Entry, number: &str| {
                Some(horizon::asks_to_go_back(old, number, &command))
            };
            installed::install_forward(source, &p, everything, home, &refusal, &progress_line)?
        }
    };
    if as_json {
        json(done.iter().map(entry_json).collect());
        return Ok(());
    }
    for e in &done {
        println!("{} {}: {} ({})", e.title, e.number, e.file, e.checksum);
        for s in &e.skipped {
            println!("  not ported: {s}");
        }
    }
    Ok(())
}

fn install_datapack(
    home: &Path,
    source: &dyn Source,
    p: &Project,
    world: &str,
    everything: bool,
    as_json: bool,
) -> Result<(), String> {
    let world = horizon_launcher::worlds::find(home, world)?;
    let done = installed::install_datapack(
        source,
        p,
        everything,
        &world.path,
        &progress(p.title.clone()),
    )?;
    if as_json {
        json(serde_json::json!({
            "world": world.folder, "file": done.pack.file, "version": done.number,
            "runs": done.coverage.read, "not_read": done.coverage.unread,
        }));
    } else {
        println!(
            "{} {} is in {}'s data packs as {}: the game turns it on when the world \
             opens. {}",
            p.title,
            done.number,
            world.name,
            done.pack.file,
            done.coverage.summary()
        );
    }
    Ok(())
}

fn install_pack(source: &dyn Source, p: &Project, as_json: bool) -> Result<(), String> {
    if p.source == SourceId::Horizon {
        let pack = horizon::pack::install(&p.id, &progress_line)?;
        if as_json {
            json(
                serde_json::json!({"pack": pack.id, "version": pack.version, "mods": pack.mods, "home": horizon::pack::home(&pack.work)}),
            );
        } else {
            println!(
                "{} {} is installed as its own profile, with {}.",
                pack.name,
                pack.version,
                pack.mods.join(", ")
            );
            if !pack.held_off.is_empty() {
                println!(
                    "{}",
                    trf(
                        "Native mods left off until you allow them: {mods}.",
                        &[("mods", &pack.held_off.join(", "))]
                    )
                );
            }
            println!("Play it: horizon-launcher modpack play {}", pack.id);
        }
        return Ok(());
    }
    let folder = modpacks::downloads()?;
    let file = installed::fetch_modpack(source, p, folder.path(), &progress(p.title.clone()))?;
    let log = &|line: String| eprintln!("{line}");
    let resources = backend::resolve_version(None)
        .ok()
        .filter(|t| backend::check_prepared(t))
        .map(|t| backend::resources(&t));
    let pack = modpacks::import_and_port(&file, resources.as_deref(), log)?;
    println!("{} ({})", modpacks::outcome(&pack), pack.summary());
    println!("Play it: horizon-launcher modpack play {}", pack.slug);
    Ok(())
}

fn not_installed(project: &str) -> String {
    format!("{project} wasn't installed by the browser.")
}

fn update(target: &Destination<'_>, project: Option<&str>, check: bool) -> Result<(), String> {
    let list = installed::Installed::load(target.home)?.entries;
    let mut chosen = list
        .iter()
        .filter(|e| project.is_none_or(|n| e.project == n || e.slug == n))
        .peekable();
    if chosen.peek().is_none() {
        return Err(match project {
            Some(n) => not_installed(n),
            None => "Nothing installed from the browser yet.".into(),
        });
    }
    // One mod that can't be updated doesn't hold up the others.
    let failed: Vec<_> = chosen
        .filter_map(|e| update_entry(target, e, check).err())
        .collect();
    if !failed.is_empty() {
        return Err(failed.join("\n"));
    }
    Ok(())
}

fn update_entry(target: &Destination<'_>, e: &installed::Entry, check: bool) -> Result<(), String> {
    let home = target.home;
    let Some(source) = horizon_launcher::browser::source(e.source) else {
        println!("{}: {} isn't available here.", e.title, e.source.label());
        return Ok(());
    };
    let newer = match target.java {
        Some(target) => java_instance::update_for(&*source, target, home, e)?,
        None => installed::update_for(&*source, home, e)?,
    };
    match newer {
        None if e.source == SourceId::Horizon && horizon::newer_listed(home, e) => {
            println!(
                "{}",
                trf(
                    "{mod} {version}: the newest version for this build is installed.",
                    &[("mod", &e.title), ("version", &e.number)],
                )
            )
        }
        None => println!("{} {}: up to date.", e.title, e.number),
        // Going back is for the player to ask for, by its own command.
        Some(v) if installed::Offer::new(e, &v).back => println!(
            "{} {}: no newer version works here. To go back to {}: {}",
            e.title,
            e.number,
            v.number,
            horizon::go_back_command(&e.project, target.instance)
        ),
        Some(v) if check => {
            println!("{} {}: {} is available.", e.title, e.number, v.number)
        }
        Some(_) => {
            let p = source.project(&e.project)?;
            let done = match target.java {
                Some(target) => java_instance::install(&*source, target, &p, home, &progress_line)?,
                None => installed::update(&*source, &p, home, &progress_line)?,
            };
            for done in done {
                println!("{} {}: {}", done.title, done.number, done.file);
            }
        }
    }
    Ok(())
}

fn update_github(
    home: &Path,
    java: bool,
    id: Option<&str>,
    check: bool,
    trust_native_code: bool,
) -> Result<(), String> {
    if java {
        return Err("Native mods from GitHub are for Horizon instances.".into());
    }
    let mut origins = github_mods::origins(home);
    origins.retain(|o| id.is_none_or(|i| o.id == i));
    if origins.is_empty() {
        return Err(match id {
            Some(i) => format!("{i} wasn't installed from GitHub."),
            None => {
                "No native mod was installed from GitHub: horizon-launcher mods add-github <url>"
                    .into()
            }
        });
    }
    for o in origins {
        let latest = github_mods::resolve(&o.follows(), &github_mods::api)?;
        if !github_mods::is_update(&o, &latest) {
            println!("{} {}: up to date ({}).", o.id, o.version, o.label());
            continue;
        }
        println!(
            "{}",
            trf(
                "Found {source}. Availability for {id} is unverified (installed {installed}).",
                &[
                    ("source", &latest.label()),
                    ("id", &o.id),
                    ("installed", &o.label())
                ],
            )
        );
        if !check {
            github_native(home, false, &latest, Some(&o.id), false, trust_native_code)?;
        }
    }
    Ok(())
}

fn set_enabled(home: &Path, java: bool, project: &str, on: bool) -> Result<(), String> {
    let installed = installed::Installed::load(home)?;
    let e = installed
        .lookup(project)
        .ok_or_else(|| not_installed(project))?;
    if java {
        java_instance::set_on(home, e, on)?;
    } else {
        let id = horizon::mod_id(e)
            .filter(|_| e.kind == Kind::Mod)
            .ok_or_else(|| format!("{} isn't a mod: only mods turn on and off.", e.title))?;
        if on {
            if let Some(r) = horizon::index()
                .ok()
                .filter(|_| e.source == SourceId::Horizon)
                .and_then(|i| {
                    i.revoked(&e.project, e.checksum.trim_start_matches("SHA-256:"))
                        .cloned()
                })
            {
                return Err(format!("{} was taken down: {}", e.title, r.reason));
            }
        }
        horizon_launcher::browser::java::set_enabled(home, id, on)?;
    }
    println!("{} is {}.", e.title, if on { "on" } else { "off" });
    Ok(())
}
