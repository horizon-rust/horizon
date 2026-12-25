use super::*;

pub(super) enum Task<'a> {
    Catalog(Option<&'a Path>),
    SyncInternals,
    Server {
        output: &'a Path,
        allow_jar_downloads: bool,
    },
    Client {
        instance: Option<&'a str>,
        back_up_worlds: bool,
    },
}

pub(super) fn run(
    task: Task<'_>,
    folder: Option<&Path>,
    version: Option<&str>,
    update: bool,
    profile: Option<native_mods::Profile>,
    diagnostics: native_mods::Diagnostics,
) -> Result<(), String> {
    // One refreshed snapshot of the lists for the whole command, as the app's builds.
    let _lists = native_mods::Operation::start();
    match task {
        Task::Catalog(output) => {
            let discovered =
                native_mods::pinned_catalog_with_modules(folder.expect("required by clap"))?;
            let destination = output.ok_or("--catalog requires --catalog-output")?;
            let destination = discovered.snapshot(destination)?;
            println!("{}", destination.display());
            Ok(())
        }
        Task::SyncInternals => {
            let entries = native_mods::sync_internals(folder.expect("required by clap"))?;
            println!(
                "{}",
                serde_json::to_string(&entries).map_err(|error| error.to_string())?
            );
            Ok(())
        }
        Task::Server {
            output,
            allow_jar_downloads,
        } => server(
            folder.unwrap(),
            output,
            version,
            update,
            profile,
            native_mods::ServerExport {
                allow_jar_downloads,
                diagnostics,
            },
            steps(),
        ),
        Task::Client {
            instance,
            back_up_worlds,
        } => client(
            instance,
            folder,
            version,
            update,
            profile,
            native_mods::Asked {
                caller: native_mods::Caller::CommandLine,
                back_up: if back_up_worlds {
                    native_mods::BackUp::All
                } else {
                    native_mods::BackUp::Ask
                },
                diagnostics,
            },
            steps(),
        ),
    }
}

fn steps() -> impl Fn(native_mods::Step) {
    let progress = native_progress(std::io::stderr().is_terminal());
    move |step| {
        if let Some(label) = progress(step) {
            eprintln!("{label}");
        }
    }
}

fn base(
    version: Option<&str>,
    target: Option<&instances::Instance>,
    update: bool,
) -> Result<String, String> {
    if let Some(version) = version {
        return backend::resolve_version(Some(version));
    }
    let plays = target.and_then(|instance| instance.resolve_version(None).ok());
    native_mods::base_for(plays.as_deref(), &backend::installed(), update)
        .ok_or_else(backend::no_version_installed)
}

// Server exports never read an instance's version or change its selection.
fn server(
    folder: &Path,
    output: &Path,
    version: Option<&str>,
    update: bool,
    profile: Option<native_mods::Profile>,
    options: native_mods::ServerExport,
    steps: impl Fn(native_mods::Step),
) -> Result<(), String> {
    let base = base(version, None, update)?;
    let built = native_mods::build_server(
        &base,
        folder,
        output,
        profile,
        options,
        steps,
        registry_consent,
    )?;
    let built = std::path::absolute(&built).unwrap_or(built);
    let path = built.display().to_string();
    println!(
        "{}",
        trf("Built the server engine: {path}", &[("path", &path)])
    );
    println!(
        "{}",
        tr(
            "Point the server at it: set engine.path to this file in the server's \
            server.toml (docs/hosting.md); the launcher writes nothing itself."
        )
    );
    Ok(())
}

fn client(
    instance: Option<&str>,
    folder: Option<&Path>,
    version: Option<&str>,
    update: bool,
    profile: Option<native_mods::Profile>,
    asked: native_mods::Asked,
    steps: impl Fn(native_mods::Step),
) -> Result<(), String> {
    let target = named_or_selected(instance)?;
    let target = match profile {
        Some(profile) => {
            instances::edit_id(&target.id, |meta| meta.native_profile = Some(profile))?
        }
        None => target,
    };
    let base = base(version, Some(&target), update)?;
    let explicit = folder.is_some() || profile.is_some();
    let profile = explicit.then_some(target.native_profile);
    // The installed mods are staged once this build has its turn: never before a wait.
    let built = match folder {
        Some(folder) => native_mods::build(
            &base,
            folder,
            &target,
            profile,
            asked,
            steps,
            registry_consent,
        ),
        None => {
            native_mods::build_installed(&base, &target, profile, asked, steps, registry_consent)
        }
    };
    let built = built.map_err(|error| build_error(error, &base))?;
    println!(
        "{}",
        trf(
            "{build} built and selected for its instance.",
            &[("build", &built)]
        )
    );
    Ok(())
}

fn build_error(error: native_mods::Failed, base: &str) -> String {
    if let native_mods::Failed::Worlds(stake) = &error {
        return trf(
            "{error}\n{stay}: nothing changed. Or run again with --back-up-worlds to back them up into {backups} and build without the mods named.",
            &[
                ("error", &stake.text),
                ("stay", &native_mods::fit::stay(&stake.stay)),
                ("backups", &stake.backups.display().to_string()),
            ],
        );
    }
    if let native_mods::Failed::Mismatch(_) = error {
        let error = error.to_string();
        trf("{error} Run `cargo horizon-mod update --horizon {commit}` in each mod's folder to pin it to this game, then build again.", &[("error", &error), ("commit", base)])
    } else {
        String::from(error)
    }
}
