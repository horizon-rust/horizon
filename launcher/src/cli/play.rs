use super::*;
use horizon_launcher::{jars, launch};
use std::time::Instant;

pub(super) fn prepare(
    minecraft: Option<PathBuf>,
    download: bool,
    version: Option<&str>,
) -> Result<i32, String> {
    // What Play would start: the selected instance's version (a Java one has none).
    let selected = instances::selected();
    let tag = match selected.java {
        None => selected.resolve_version(version)?,
        Some(_) => backend::resolve_version(version)?,
    };
    let minecraft = backend::minecraft_dir(minecraft)?;
    let from = if download {
        backend::MinecraftFrom::Mojang
    } else {
        backend::MinecraftFrom::Install
    };
    let (tag, native) = backend::prepare_target(&tag);
    let code = backend::prepare_job::attached(&tag, &minecraft, from)?;
    if code != 0 {
        return Ok(code);
    }
    if !backend::check_prepared(&tag) {
        return Err(trf(
            "The preparation of {version} ended, but its files are still not ready, so the game can't start.",
            &[("version", native.as_deref().unwrap_or(tag.as_str()))],
        ));
    }
    match &native {
        Some(build) => println!(
            "{}",
            trf(
                "{build} is prepared: it reads the prepared files of {tag}.",
                &[("build", build.as_str()), ("tag", tag.as_str())],
            )
        ),
        None => println!("{tag} is prepared."),
    }
    Ok(0)
}

/// Overrides that apply only to a Horizon client, never to Java Edition.
pub(super) struct Horizon<'a> {
    pub(super) version: Option<&'a str>,
    pub(super) world: Option<&'a str>,
    pub(super) creative: bool,
    pub(super) join: Option<&'a str>,
    pub(super) account: Option<&'a str>,
}

pub(super) fn client(
    instance: &instances::Instance,
    server: Option<String>,
    args: Vec<String>,
    allow_jar_downloads: bool,
    horizon: Horizon<'_>,
) -> Result<i32, String> {
    if instance.java.is_some() {
        if horizon.version.is_some()
            || horizon.world.is_some()
            || horizon.join.is_some()
            || horizon.creative
            || horizon.account.is_some()
        {
            return Err(format!(
                "{} plays Minecraft: Java Edition: --version, --world, --creative, \
                 --join and --account are for Horizon instances.",
                instance.name
            ));
        }
        let server = server.map(|name| address(instance, name));
        let cmd = backend::java_game(instance, server.as_deref(), &|line| eprintln!("{line}"));
        if let Some(e) = account::take_unsaved() {
            eprintln!("{e}");
        }
        let mut cmd = cmd?;
        cmd.args(args);
        let vars = environment(&mut cmd, instance);
        return run_client(cmd, instance, &vars, Instant::now(), None);
    }
    let (mut cmd, recheck) = horizon_command(instance, horizon, server)?;
    cmd.args(args);
    // Horizon play time includes jar preparation. A failed preparation never starts a session.
    let started = Instant::now();
    let vars = environment(&mut cmd, instance);
    prepare_jars(&mut cmd, &instance.launch, allow_jar_downloads)?;
    run_client(cmd, instance, &vars, started, recheck)
}

fn address(instance: &instances::Instance, server: String) -> String {
    let list = server_list::List::load(&instance.home);
    server_list::find(&list, &server).map_or(server, |(_, s)| s.ip)
}

fn horizon_command(
    instance: &instances::Instance,
    options: Horizon<'_>,
    server: Option<String>,
) -> Result<(Command, Option<String>), String> {
    let Horizon {
        version,
        world,
        creative,
        join,
        account,
    } = options;
    // Who plays this launch only.
    let who = match account {
        Some(who) => Some(
            Accounts::load()
                .find(who)
                .ok_or_else(|| {
                    format!("No signed-in account {who}. See `horizon-launcher account`.")
                })?
                .uuid
                .clone(),
        ),
        None => None,
    };
    if version.is_none() {
        held_update::start_line(instance)
            .iter()
            .for_each(|line| eprintln!("{line}"));
    }
    let (mut cmd, recheck) =
        backend::client_as_with_recheck(&instance.resolve_version(version)?, who.as_deref())?;
    instances::apply(&mut cmd, instance)?;
    if let Some(code) = join {
        backend::join_friend(&mut cmd, code)?;
    }
    if let Some(world) = world {
        cmd.arg("--world").arg(world);
    }
    if let Some(server) = server {
        cmd.arg("--server").arg(address(instance, server));
    }
    if creative {
        cmd.arg("--creative");
    }
    Ok((cmd, recheck))
}

fn environment(cmd: &mut Command, instance: &instances::Instance) -> launch::Vars {
    let vars = instance.vars(cmd.get_program());
    cmd.envs(vars.iter().map(|(k, v)| (k, v)));
    vars
}

fn run_client(
    cmd: Command,
    instance: &instances::Instance,
    vars: &[(&'static str, std::ffi::OsString)],
    started: Instant,
    recheck: Option<String>,
) -> Result<i32, String> {
    let played =
        launch::wrap(cmd, &instance.launch).and_then(|cmd| attached_with_recheck(cmd, recheck));
    if let Err(e) = instances::record_play(&instance.id, started.elapsed()) {
        eprintln!("Play time not saved: {e}");
    }
    after_exit(instance, vars);
    played
}

/// Runs the instance's post-exit command in this terminal, if it has one, and waits for it.
fn after_exit(instance: &instances::Instance, vars: &[(&'static str, std::ffi::OsString)]) {
    let Some(mut cmd) =
        horizon_launcher::launch::after_exit(&instance.launch, &instance.home, vars)
    else {
        return;
    };
    match cmd.status() {
        Ok(s) if s.success() => {}
        Ok(s) => eprintln!("The post-exit command failed ({s})."),
        Err(e) => eprintln!("The post-exit command didn't run: {e}"),
    }
}

pub(super) fn server(
    dir: Option<PathBuf>,
    version: Option<&str>,
    accept_eula: bool,
    allow_jar_downloads: bool,
) -> Result<i32, String> {
    let tag = backend::resolve_version(version)?;
    let dir = backend::server_dir(dir);
    // The server inherits this terminal, so typed lines reach its console.
    let mut cmd = backend::server(&tag, &dir, accept_eula)?;
    prepare_jars(&mut cmd, &Default::default(), allow_jar_downloads)?;
    attached(cmd)
}

pub(super) fn prepare_jars(
    cmd: &mut Command,
    launch: &launch::Launch,
    allow_jar_downloads: bool,
) -> Result<(), String> {
    jars::prepare_launch(cmd, launch, jars::Permission::headless(allow_jar_downloads))
        .map_err(|error| error.to_string())
}
