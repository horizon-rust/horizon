//! One native build attempt, under the caller's build lease.
use super::*;
use horizon_platform::mod_package::{manifest::Side, mod_list, selection};
use std::time::Instant;

/// The pipeline both targets build with ([`build`], [`build_server`]): `folder`'s mods on the
/// Horizon revision they pin (else `base`'s, the installed version whose game files the build
/// reuses: a native build's own revision when it is one, [`base_for`]), compiled as `target`
/// (the game, or the headless engine) and installed as its own version,
/// `native-<revision>-<key>` (the key hashes the revision, the mods' files, the tool's commit,
/// the profile and the target). A build already made is used again. A mod pinned to another
/// Horizon revision is refused: the error starts with [`MISMATCH`] and names the mismatched pins.
/// Building never changes a mod's Horizon pin to match the installed game. Isolation leaves out
/// only a mod blamed by mixin or compiler diagnostics and its required dependents; servers refuse
/// failures without leaving anything out.
/// Nothing of the player's outside the launcher's data is touched: no instance is edited and
/// no version selected here.
pub(super) fn pipeline(
    lease: &crate::native_cache::Cache,
    base: &str,
    folder: &Path,
    profile: Profile,
    target: Target,
    options: BuildOptions<'_>,
    progress: &impl Fn(Step),
) -> Result<Built, Failed> {
    let started = Instant::now();
    let _lists = Operation::start();
    let built_on = checked_about(base)?;
    backend::ready(base).map_err(|not| match not {
        backend::NotReady::Unprepared(tag) => Failed::NotPrepared(tag),
        not => Failed::Other(not.into()),
    })?;
    let platform = platform_for_game(base)?;
    fs::create_dir_all(root()).map_err(|e| e.to_string())?;
    timed("native.base", started)?;
    let snapshot = Snapshot::read(folder, target, options.check_consent)?;
    // A native build starts from the release or Nightly it was made from, on its own revision.
    let origin = built_on.as_ref().map_or(base, |a| a.base.as_str());
    snapshot.check_consent(options.check_consent)?;

    let resolving = Instant::now();
    let graph = NativeGraph::resolve(folder, &snapshot.requested, target, &options)?;
    let recovery = Recovery {
        graph: &graph,
        worlds: options.worlds,
        back_up: &options.back_up,
        progress,
    };
    let projects = recovery.projects(target, base, built_on.as_ref())?;
    timed("native.dependencies", resolving)?;

    let checking = Instant::now();
    let revision = build_revision(base, built_on.as_ref())?;
    let sdk = BuildSdk::check(origin, &revision, &graph.mods)?;
    timed("native.sdk", checking)?;
    let judging = Instant::now();
    let fit = recovery.check_fit(&projects, &sdk, target)?;
    timed("native.fit", judging)?;
    if target == Target::Server {
        prepare_server_jars(&graph.mods, options.allow_jar_downloads)?;
    }

    let pinning = Instant::now();
    let shown = sdk
        .index
        .as_ref()
        .map_or_else(|| sdk_cache::shown(&revision, None), |sdk| sdk.shown());
    let blame_on = |error, found| recovery.blame_on(error, found, &fit.fitted, &shown);
    let suspects = graph.suspects(&projects, &fit);
    let mixins = mixins_pin(&graph.mods, target, &blame_on)?;
    timed("native.pins", pinning)?;

    let lookup = Instant::now();
    let key = BuildKey {
        origin,
        revision: &revision,
        mixins: &mixins,
        profile,
        target,
        platform,
        external_source: options.external_source,
    };
    let (version, developer) = key.version(sdk.index.as_ref(), &snapshot.requested)?;
    if let Some(reason) = prebuilt::refusal(&projects, &graph.declared) {
        let refused = suspects
            .iter()
            .filter(|m| m.blameable && Some(m.id) == reason.mod_id())
            .map(|m| m.id.to_owned())
            .collect();
        let found = culprit::Found {
            mods: refused,
            error: None,
        };
        return Err(blame_on(reason.to_string().into(), found));
    }
    let kept = key.lookup(&version, &graph.left_out);
    timed("native.lookup", lookup)?;
    check_cancelled()?;
    let (plan, left_out) = if let Some(kept) = kept {
        if let Some(home) = options.worlds {
            guard_reused(
                home,
                &kept.left_out,
                &graph.left_out,
                &shown,
                &options.back_up,
                progress,
            )?;
        }
        kept.refresh(started, profile, options.diagnostics, progress)?;
        (Plan::UpToDate, kept.left_out)
    } else {
        timed("Planning the build", started)?;
        let fetching = Instant::now();
        let game = sdk.fetch(lease, &revision, developer, target, &projects, progress)?;
        timed("Checking the prebuilt game", fetching)?;
        check_cancelled()?;
        progress(Step::Plan(Plan::Prebuilt, profile));
        let rust = toolchain(target, progress)?;
        progress(Step::PrebuiltMods);
        let compiling = Instant::now();
        let compiler = Compiler {
            rust: &rust,
            game: &game,
            folder,
            route: prebuilt::Route::of(&projects),
            options: &options,
            progress,
        };
        let artifacts =
            compiler.build(&projects, &graph, target, &suspects, &blame_on, compiling)?;
        let publication = Publication {
            key: &key,
            base,
            version: &version,
            snapshot: &snapshot,
            started,
        };
        publication.install(&game, &graph, &artifacts, progress)?;
        (Plan::Prebuilt, graph.left_out)
    };
    let _ = fs::remove_dir_all(&snapshot.incoming);
    Ok(Built {
        version,
        plan,
        profile,
        secs: started.elapsed().as_secs(),
        left_out,
    })
}

// Keep every requested input, even a mod isolated after a failure: changing its files must
// retry the mod rather than reuse a build that excluded the old copy.
struct Snapshot {
    incoming: PathBuf,
    requested: Vec<Bundle>,
    digests: std::collections::HashMap<String, String>,
}

impl Snapshot {
    fn read(folder: &Path, target: Target, check_consent: bool) -> Result<Self, Failed> {
        let scanning = Instant::now();
        // An installed build already unpacked a private snapshot under this lease. An explicit
        // folder (and every server export) still needs an isolated copy before it can be judged.
        let incoming = root().join("mods.incoming");
        let staged = target == Target::Client && check_consent && folder == incoming;
        if !staged {
            clear_incoming(&incoming)?;
        }
        let mut digests = std::collections::HashMap::new();
        let copy_to = (!staged).then_some(incoming.as_path());
        let requested = scan_with(folder, |dir| package::snapshot(dir, copy_to, &mut digests))?;
        if requested.is_empty() {
            return Err(Failed::Nothing);
        }
        timed("native.snapshot", scanning)?;
        Ok(Self {
            incoming,
            requested,
            digests,
        })
    }

    fn check_consent(&self, check_consent: bool) -> Result<(), Failed> {
        let consenting = Instant::now();
        // Consent binds to each native mod as it now stands, checked on the copy the build uses
        // before anything is compiled from it (a mod changed since the window asked is asked
        // about again, by name; a mod changed between the scan and the copy consents to the
        // bytes copied, never to bytes the check never saw).
        if check_consent {
            let mods: Vec<_> = self
                .requested
                .iter()
                .filter(|bundle| bundle.manifest.native.is_some())
                .map(|bundle| {
                    let id = &bundle.manifest.id;
                    (id.clone(), Some(self.digests[id].clone()))
                })
                .collect();
            check_mod_consents(&mods)?;
        }
        timed("native.consent", consenting)?;
        Ok(())
    }
}

struct EnabledPackages {
    all: Vec<selection::SelectedPackage>,
    local_count: usize,
}

impl EnabledPackages {
    fn load(instance: &Path, worlds: Option<&Path>) -> Self {
        let settings = mod_list::ModList::load(instance);
        let mut all: Vec<_> =
            selection::content_packages(instance, &settings.enabled, &[]).collect();
        let local_count = all.len();
        // The wasm mods a native mod may depend on are beside its folder or the instance's: a build of
        // installed mods stages them outside it, so its game folder is `worlds`, not the staging
        // folder's parent.
        if let Some(home) = worlds.filter(|home| *home != instance) {
            let enabled = mod_list::ModList::load(home).enabled;
            for source in selection::content_packages(home, &enabled, &[]) {
                let id = &source.package.manifest.id;
                if !all[..local_count]
                    .iter()
                    .any(|c| c.package.manifest.id == *id)
                {
                    all.push(source);
                }
            }
        }
        Self { all, local_count }
    }

    fn check_manifests(
        &self,
        instance: &Path,
        side: Side,
        requested: &[Bundle],
        left_out: &[LeftOut],
    ) -> Result<(), String> {
        let content = &self.all[..self.local_count];
        // Native sources live beside the instance's horizon-mods directory. Read
        // its policy before compiling, but never use dispatch overrides to stage
        // an incomplete or reversed Cargo library graph.
        let overrides = dependencies::Overrides::read(&instance.join(mod_list::DIR))?;
        let requested_ids: std::collections::HashSet<_> = requested
            .iter()
            .map(|bundle| bundle.manifest.id.as_str())
            .collect();
        let applicable: Vec<_> = requested
            .iter()
            .filter(|bundle| !left_out.iter().any(|left| left.id == bundle.manifest.id))
            .map(|bundle| &bundle.manifest)
            .chain(
                content
                    .iter()
                    .filter(|source| {
                        let manifest = &source.package.manifest;
                        let code = manifest.native.is_some() || manifest.wasm.is_some();
                        !code || !requested_ids.contains(manifest.id.as_str())
                    })
                    .map(|source| &source.package.manifest),
            )
            .chain(
                // The instance's wasm mods, when it isn't the staging folder's parent: a native
                // mod's wasm dependency is checked against them.
                self.all
                    .iter()
                    .map(|source| &source.package.manifest)
                    .filter(|manifest| {
                        manifest.wasm.is_some()
                            && !requested_ids.contains(manifest.id.as_str())
                            && !content.iter().any(|c| c.package.manifest.id == manifest.id)
                    }),
            )
            .collect();
        dependencies::resolve_manifests(&applicable, side, &overrides)
            .map_err(|error| error.to_string())?;
        Ok(())
    }
}

struct NativeGraph {
    mods: Vec<Bundle>,
    declared: Vec<Vec<dependencies::Dependency>>,
    resolution: dependencies::Resolution,
    left_out: Vec<LeftOut>,
}

fn with_dependents(
    left: &[LeftOut],
    mods: &[Bundle],
    declared: &[Vec<dependencies::Dependency>],
) -> Vec<LeftOut> {
    let pairs: Vec<(&Bundle, &[dependencies::Dependency])> = mods
        .iter()
        .zip(declared)
        .map(|(b, d)| (b, d.as_slice()))
        .collect();
    isolate::with_dependents(left, &pairs)
}

impl NativeGraph {
    fn resolve(
        folder: &Path,
        requested: &[Bundle],
        target: Target,
        options: &BuildOptions<'_>,
    ) -> Result<Self, Failed> {
        let mods: Vec<Bundle> = requested
            .iter()
            .filter(|b| b.manifest.native.is_some())
            .cloned()
            .collect();
        let side = match target {
            Target::Client => Side::Client,
            Target::Server => Side::Server,
        };
        let instance = folder.parent().unwrap_or_else(|| Path::new("."));
        let enabled = EnabledPackages::load(instance, options.worlds);
        let declared: Vec<Vec<dependencies::Dependency>> = mods
            .iter()
            .map(|bundle| {
                let mut declared = dependencies::from_manifest(&bundle.manifest.dependencies, side);
                declared
                    .retain(|dependency| !across_targets(&dependency.id, requested, &enabled.all));
                declared
            })
            .collect();
        let left_out = with_dependents(options.skip, &mods, &declared);
        let (mods, declared): (Vec<Bundle>, Vec<Vec<dependencies::Dependency>>) = mods
            .into_iter()
            .zip(declared)
            .filter(|(b, _)| !left_out.iter().any(|l| l.id == b.manifest.id))
            .unzip();
        // A retry that left every native mod out (the player chose to build
        // without what doesn't fit) still builds the stock game, recording
        // them as left out; only a build that never had native mods to begin
        // with has nothing to do (#24310).
        if mods.is_empty()
            && options.skip.is_empty()
            && requested.iter().all(|b| b.manifest.wasm.is_none())
        {
            return Err(Failed::Nothing);
        }
        let inputs: Vec<_> = mods
            .iter()
            .zip(&declared)
            .map(|(bundle, deps)| dependencies::Mod {
                id: &bundle.manifest.id,
                version: &bundle.manifest.version,
                has_api: true,
                code: true,
                dependencies: deps,
            })
            .collect();
        enabled.check_manifests(instance, side, requested, &left_out)?;
        let resolution = dependencies::resolve_links(&inputs)
            .map_err(|error| format!("code link requirements refused: {error}"))?;
        Ok(Self {
            mods,
            declared,
            resolution,
            left_out,
        })
    }

    // Mods in the order they compile, for telling which one stopped it.
    fn suspects<'a>(
        &'a self,
        projects: &'a [api::Project<'_>],
        fit: &Compatibility,
    ) -> Vec<culprit::Mod<'a>> {
        let Self {
            mods,
            declared,
            resolution,
            ..
        } = self;
        resolution
            .order
            .iter()
            .map(|&index| {
                let id = mods[index].manifest.id.as_str();
                let place = |id: &str| {
                    let mut order = resolution.order.iter();
                    order.position(|&other| mods[other].manifest.id == id)
                };
                let untested = fit.untested.iter().any(|m| m == id);
                culprit::Mod {
                    id,
                    package: &projects[index].package,
                    blameable: untested || fit.fitted.iter().any(|m| m == id),
                    untested,
                    needs: declared[index]
                        .iter()
                        .filter(|dependency| !dependency.optional)
                        .filter_map(|dependency| place(&dependency.id))
                        .collect(),
                }
            })
            .collect()
    }
}

struct Compatibility {
    fitted: Vec<String>,
    untested: Vec<String>,
}

/// The same world protection applies to an unreadable project, an SDK refusal and a
/// compiler failure. Only the latter two have compatibility information available.
struct Recovery<'a, F> {
    graph: &'a NativeGraph,
    worlds: Option<&'a Path>,
    back_up: &'a BackUp,
    progress: &'a F,
}

impl<'a, F: Fn(Step)> Recovery<'a, F> {
    fn projects(
        &self,
        target: Target,
        base: &str,
        built_on: Option<&About>,
    ) -> Result<Vec<api::Project<'a>>, Failed> {
        let NativeGraph {
            mods, resolution, ..
        } = self.graph;
        let mut projects = Vec::with_capacity(mods.len());
        for bundle in mods {
            match api::Project::read(bundle) {
                Ok(project) => projects.push(project),
                Err(error) if target == Target::Server => return Err(error.to_string().into()),
                Err(error) => {
                    let error = error.to_string();
                    let build = sdk_cache::shown(&build_revision(base, built_on)?, None);
                    let why = isolate::Why::DidNotBuild(Some(error.clone()));
                    let left = vec![LeftOut::new(bundle, why)];
                    return Err(self.leave_out(left, &error, false, &build));
                }
            }
        }
        for &index in &resolution.order {
            let bundle = &mods[index];
            if !bundle.manifest.internals.is_empty() {
                let paths = bundle
                    .manifest
                    .internals
                    .iter()
                    .map(|internal| internal.path.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                append_log(&trf(
                    "{mod} uses {count} game internals: {paths}",
                    &[
                        ("mod", &bundle.manifest.id),
                        ("count", &bundle.manifest.internals.len().to_string()),
                        ("paths", &paths),
                    ],
                ))?;
            }
        }
        Ok(projects)
    }

    fn check_fit(
        &self,
        projects: &[api::Project<'_>],
        sdk: &BuildSdk,
        target: Target,
    ) -> Result<Compatibility, Failed> {
        let mut fitted: Vec<String> = Vec::new();
        let mut untested: Vec<String> = Vec::new();
        if let Some(index) = &sdk.index {
            (self.progress)(Step::Checking(projects.len()));
            let verdicts = judge_all(projects, index, &sdk.source).map_err(|r| r.to_string())?;
            let mut unusable = Vec::new();
            for (id, verdict) in verdicts {
                match verdict {
                    fit::Verdict::MadeFor => {}
                    fit::Verdict::Fits { .. } => fitted.push(id),
                    fit::Verdict::Untested { ref misfits, .. } => {
                        append_log(&format!(
                            "{id}: {}",
                            fit::line(&id, &verdict, &index.shown())
                        ))?;
                        for misfit in misfits {
                            append_log(&format!("{id}: {}", fit::change(misfit)))?;
                        }
                        untested.push(id);
                    }
                    unfit => unusable.push((id, unfit)),
                }
            }
            self.guard_fit(target, &unusable, index)?;
        }
        Ok(Compatibility { fitted, untested })
    }

    fn guard_fit(
        &self,
        target: Target,
        unusable: &[(String, fit::Verdict)],
        index: &sdk_cache::Sdk,
    ) -> Result<(), Failed> {
        if unusable.is_empty() {
            return Ok(());
        }
        let shown = &index.shown();
        let texts: Vec<String> = unusable
            .iter()
            .map(|(id, verdict)| fit::refusal(id, verdict, shown))
            .collect();
        for (id, verdict) in unusable {
            // The log has every changed item; messages name at most a few.
            if let fit::Verdict::DoesNotFit { misfits, .. } = verdict {
                for misfit in misfits {
                    append_log(&format!("{id}: {}", fit::change(misfit)))?;
                }
            }
        }
        for text in &texts {
            append_log(text)?;
        }
        // A server has no Mods page: the refusal and what to do are printed, and nothing is
        // switched off for it.
        if target == Target::Server {
            return Err(texts.join("\n\n").into());
        }
        let NativeGraph { mods, declared, .. } = self.graph;
        let unfit: Vec<LeftOut> = unusable
            .iter()
            .filter_map(|(id, verdict)| {
                let bundle = mods.iter().find(|b| &b.manifest.id == id)?;
                let line = fit::line(id, verdict, shown);
                let why = if verdict.newer_build().is_some() {
                    isolate::Why::Newer(line)
                } else {
                    isolate::Why::Unfit(line)
                };
                Some(LeftOut::new(bundle, why))
            })
            .collect();
        let left = with_dependents(&unfit, mods, declared);
        if let Some(home) = self.worlds {
            guard_worlds(home, &left, unusable, shown, self.back_up, self.progress)?;
        }
        // Several mods that don't fit read as one refusal, not one
        // paragraph per mod (#24312); mixed verdicts keep theirs.
        let (error, grouped) = if unusable.len() > 1
            && unusable
                .iter()
                .all(|(_, verdict)| matches!(verdict, fit::Verdict::DoesNotFit { .. }))
        {
            (fit::refusal_grouped(unusable, shown), true)
        } else {
            (texts.join("\n\n"), false)
        };
        Err(Failed::Mods {
            left,
            error,
            compiling: false,
            grouped,
        })
    }

    // A mod made for another build that doesn't compile on this one is switched off here, and the
    // others build: the compile is the final check.
    // Switching it off follows the world rules like any other switch-off: when worlds were saved
    // with it (or with a mod that needs it), the build stops unless the player chose to back
    // them up.
    fn blame_on(
        &self,
        e: Stopped,
        found: culprit::Found,
        fitted: &[String],
        shown: &str,
    ) -> Failed {
        let failed = found.mods;
        let left: Vec<LeftOut> = self
            .graph
            .mods
            .iter()
            .filter(|b| failed.contains(&b.manifest.id))
            .map(|b| {
                let own = found.error.as_ref().unwrap_or(&e);
                let why = culprit::reason(own, &b.manifest.id);
                LeftOut::new(b, isolate::Why::DidNotBuild(Some(why)))
            })
            .collect();
        if left.is_empty() {
            return e.into();
        }
        // Every mod that is only tried may fail; one that fits failing is the exception,
        // unless the launcher itself refused it or gave it other versions of its crates.
        let compiling = !e.is_refusal()
            && left
                .iter()
                .any(|l| fitted.contains(&l.id) && !e.moved.contains(&l.id));
        self.leave_out(left, &e, compiling, shown)
    }

    // The build goes on without the mods `left`, which stopped it with `error`: nothing after this
    // says so.
    fn leave_out(&self, left: Vec<LeftOut>, error: &str, compiling: bool, build: &str) -> Failed {
        let ids: Vec<&str> = left.iter().map(|l| l.id.as_str()).collect();
        let _ = append_log(&format!("[{}] stopped the build: {error}", ids.join(", ")));
        if let Some(home) = self.worlds {
            let going = with_dependents(&left, &self.graph.mods, &self.graph.declared);
            let guarded = guard_worlds(home, &going, &[], build, self.back_up, self.progress);
            if let Err(stop) = guarded {
                return stop;
            }
        }
        let labels: Vec<String> = left.iter().map(LeftOut::label).collect();
        Failed::Mods {
            error: format!("{}\n\n{error}", labels.join("\n")),
            compiling,
            left,
            grouped: false,
        }
    }
}

struct BuildSdk {
    source: sdk_cache::Base,
    index: Option<sdk_cache::Sdk>,
}

impl BuildSdk {
    fn check(origin: &str, revision: &str, mods: &[Bundle]) -> Result<Self, Failed> {
        let developer = crate::developer_install::is_developer(origin);
        let sdk_base = sdk_cache::reader();
        // A developer install's checkout has no published surface to test against: its mods are
        // made for it exactly. Any other build tests each mod made for another build (SDK design §10).
        let sdk = if developer {
            if let Some(list) = mismatch(mods, revision) {
                return Err(mismatch_error(&list).into());
            }
            None
        } else {
            check_cancelled()?;
            Some(sdk_cache::index(&sdk_base, revision).map_err(refused_unless_stopped)?)
        };
        Ok(Self {
            source: sdk_base,
            index: sdk,
        })
    }

    fn fetch(
        &self,
        lease: &crate::native_cache::Cache,
        revision: &str,
        developer: bool,
        target: Target,
        projects: &[api::Project<'_>],
        progress: &impl Fn(Step),
    ) -> Result<prebuilt::Package, String> {
        let local = developer
            .then(|| std::env::var_os(prebuilt::DEVELOPER_SDK))
            .flatten()
            .map(PathBuf::from);
        if let Some(local) = local {
            return prebuilt::developer(revision, target, &local);
        }
        // A developer install without its own prebuilt game uses its commit's SDK
        // release, when one is published.
        let fetched;
        let sdk = match &self.index {
            Some(sdk) => sdk,
            None => {
                check_cancelled()?;
                fetched =
                    sdk_cache::index(&self.source, revision).map_err(refused_unless_stopped)?;
                &fetched
            }
        };
        let shown = sdk.shown();
        sdk_cache::slices(
            lease,
            sdk,
            &self.source,
            prebuilt::Route::of(projects),
            target,
            // Nothing to fetch (every slice kept from an earlier build) is said as such,
            // never as a download of nothing.
            &|got: sdk_cache::Fetched| {
                progress(match got.total {
                    0 => Step::ToolsKept {
                        build: shown.clone(),
                    },
                    total => Step::Tools {
                        build: shown.clone(),
                        done: got.done,
                        total,
                    },
                })
            },
            &check_cancelled,
        )
        .map_err(refused)
    }
}

fn prepare_server_jars(mods: &[Bundle], allow_jar_downloads: bool) -> Result<(), String> {
    let preparing = Instant::now();
    // The server export never carries a jar that takes no `data/`: no server opens it.
    let jars = horizon_platform::mod_package::manifest::jar_requirements_for(
        Side::Server,
        mods.iter()
            .map(|bundle| (bundle.manifest.id.as_str(), bundle.manifest.jar.as_slice())),
    )
    .map_err(|error| crate::jars::LaunchError::Conflict(error).to_string())?;
    crate::jars::prepare(
        &backend::game_home(),
        &jars,
        crate::jars::Permission::headless(allow_jar_downloads),
    )
    .map_err(|error| error.to_string())?;
    timed("native.jars", preparing)
}

fn mixins_pin(
    mods: &[Bundle],
    target: Target,
    blame_on: &impl Fn(Stopped, culprit::Found) -> Failed,
) -> Result<String, Failed> {
    // A server export leaves nothing out.
    if target == Target::Client {
        // Without the list nothing is known about a revision, and the build says so below.
        let known = |revision: &str| {
            let key = format!("horizon-mixins@{revision}");
            let has = listed(|lists| Ok(lists.releases()?.objects.contains_key(&key)));
            revision == MIXINS_REV || has.unwrap_or(true)
        };
        if let Some(bundle) = unlisted_mixins(mods, known) {
            let id = &bundle.manifest.id;
            let why = trf(
                "{mod} is switched off here: it was made with mod tools that Horizon doesn't know, so it can't be built together with your other mods. Its author has to build it again with the current ones.",
                &[("mod", id)],
            );
            let found = culprit::Found {
                mods: vec![id.clone()],
                error: None,
            };
            return Err(blame_on(Stopped::because(id, why), found));
        }
    }
    newest(
        mods,
        "horizon-mixins",
        |b| Some(&b.native().mixins),
        || Ok(MIXINS_REV.into()),
        Some(MIXINS_REV),
        |r| committed(&format!("horizon-mixins@{r}")),
    )
    .map_err(Failed::from)
}

struct BuildKey<'a> {
    origin: &'a str,
    revision: &'a str,
    mixins: &'a str,
    profile: Profile,
    target: Target,
    platform: BuildPlatform,
    external_source: bool,
}

impl BuildKey<'_> {
    fn version(
        &self,
        sdk: Option<&sdk_cache::Sdk>,
        requested: &[Bundle],
    ) -> Result<(String, bool), String> {
        let Self {
            origin,
            revision,
            mixins,
            profile,
            target,
            platform,
            external_source,
        } = *self;
        // Keep developer provenance distinct from a signed base at the same source commit.
        let developer_key = crate::developer_install::is_developer(origin)
            .then(|| format!("{}:{origin}", platform.cache_key().unwrap_or_default()));
        let version = version_by(
            RULES,
            revision,
            mixins,
            profile,
            target,
            developer_key.as_deref().or(platform.cache_key()),
            sdk.map(|sdk| sdk.sha256()),
            external_source,
            requested,
        )?;
        Ok((version, developer_key.is_some()))
    }

    // Reuse only after the current policy, fit and consent checks. The version covers every
    // requested mod, but isolation can change which of them the executable actually contains.
    fn lookup(&self, version: &str, left_out: &[LeftOut]) -> Option<CacheHit> {
        let target = self.target;
        let directory = target.directory(version);
        let marker = directory.join(".installed");
        let kept = (marker.is_file() && directory.join(target.binary()).is_file())
            .then(|| about_in(&directory))
            .flatten()
            .filter(|record| {
                record.target == target
                    && record.horizon == self.revision
                    && left_out
                        .iter()
                        .all(|left| record.left_out.iter().any(|old| old.id == left.id))
                    // A failed compile is remembered until the inputs change. Fit exclusions,
                    // on the other hand, must still be warranted by today's SDK check.
                    && record.left_out.iter().all(|old| {
                        // One without its reason is from a launcher that refused more mods.
                        !matches!(old.why, Why::Unfit(_) | Why::Newer(_) | Why::DidNotBuild(None))
                            || left_out.iter().any(|left| left.id == old.id)
                    })
            });
        kept.map(|record| CacheHit {
            marker,
            left_out: record.left_out,
        })
    }
}

struct CacheHit {
    marker: PathBuf,
    left_out: Vec<LeftOut>,
}

impl CacheHit {
    fn refresh(
        &self,
        started: Instant,
        profile: Profile,
        diagnostics: Diagnostics,
        progress: &impl Fn(Step),
    ) -> Result<(), String> {
        timed("native.reuse", started)?;
        progress(Step::Plan(Plan::UpToDate, profile));
        // Used again: it counts as the newest of the builds kept (`prune`).
        let _ = fs::write(&self.marker, "");
        if diagnostics.timings {
            let step = Step::Timings(None);
            let _ = append_log(&step.label());
            progress(step);
        }
        Ok(())
    }
}

fn toolchain(target: Target, progress: &impl Fn(Step)) -> Result<Toolchain, String> {
    let checking = Instant::now();
    match target {
        // The headless build links none of the sound or controller libraries: it needs
        // only a C compiler and the C library's headers ([`rust_toolchain::linker_server`]).
        Target::Client => rust_toolchain::linker(),
        Target::Server => rust_toolchain::linker_server(),
    }?;
    let rust = rust_toolchain::install_until(|f| progress(Step::Rust(f)), &check_cancelled)?;
    timed("Checking the Rust toolchain", checking)?;
    Ok(rust)
}

/// The full build and every isolation probe keep the original route and build folders.
struct Compiler<'a, F> {
    rust: &'a Toolchain,
    game: &'a prebuilt::Package,
    folder: &'a Path,
    route: prebuilt::Route,
    options: &'a BuildOptions<'a>,
    progress: &'a F,
}

impl<F: Fn(Step)> Compiler<'_, F> {
    fn sources(&self, projects: &[api::Project<'_>]) -> Result<renames::Sources, String> {
        append_log(&trf(
            "Native mods route: {route}.",
            &[("route", self.route.name())],
        ))?;
        // What compiles: the mods, those with new names in this SDK as the renamed copies.
        let sources = renames::sources(projects, &self.game.api, &root().join("renamed-mods"))?;
        for (id, name, called) in &sources.held {
            append_log(&format!(
                "{id}: {}",
                trf(
                    "The name {name} inside the macro {macro} stays as written.",
                    &[("name", name), ("macro", called)]
                )
            ))?;
        }
        for (id, name) in &sources.as_written {
            append_log(&format!(
                "{id}: {}",
                trf(
                    "Not adjusted to this Nightly: it uses the name {name} for something of its own.",
                    &[("name", name)]
                )
            ))?;
        }
        for id in &sources.renamed {
            append_log(&format!(
                "{id}: {}",
                tr("Made for an earlier Nightly, adjusted to this one.")
            ))?;
        }
        Ok(sources)
    }

    fn build(
        &self,
        originals: &[api::Project<'_>],
        graph: &NativeGraph,
        target: Target,
        suspects: &[culprit::Mod<'_>],
        blame_on: &impl Fn(Stopped, culprit::Found) -> Failed,
        compiling: Instant,
    ) -> Result<Artifacts, Failed> {
        let sources = self.sources(originals)?;
        let mods = &sources.bundles;
        let projects = mods
            .iter()
            .map(api::Project::read)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?;
        let (binary, libraries) = match self.compile(&projects, &graph.declared, &graph.resolution)
        {
            Ok(built) => built,
            // A server export leaves nothing out.
            Err(error) if target == Target::Server => return Err(error.into()),
            Err(error) => {
                let found = culprit::find(&error, suspects, |places| {
                    self.compile_some(places, mods, graph)
                });
                check_cancelled()?;
                return Err(blame_on(error, found));
            }
        };
        // The whole step; the tool's own build and the function replacement have their lines.
        append_log(&trf(
            "Mods compiled against the prebuilt game in {seconds} s",
            &[(
                "seconds",
                &format!("{:.1}", compiling.elapsed().as_secs_f64()),
            )],
        ))?;
        Ok(Artifacts {
            sources,
            route: self.route,
            binary,
            libraries,
        })
    }

    fn compile(
        &self,
        projects: &[api::Project<'_>],
        declared: &[Vec<dependencies::Dependency>],
        resolution: &dependencies::Resolution,
    ) -> Result<(PathBuf, Vec<PathBuf>), Stopped> {
        let progress = self.progress;
        prebuilt::compile(
            self.rust,
            self.game,
            &root().join("prebuilt-build"),
            self.folder,
            self.route,
            projects,
            declared,
            resolution,
            self.options.registry_consent,
            self.options.diagnostics,
            &|report| {
                let step = Step::Timings(report);
                let _ = append_log(&step.label());
                progress(step);
            },
            &|id, done, total| {
                progress(Step::Mod {
                    id: id.to_owned(),
                    done,
                    total,
                })
            },
        )
    }

    // Some of the mods, given as places in `resolution.order`, on the same route and into
    // the same folders, so that only what changed compiles again.
    fn compile_some(
        &self,
        places: &[usize],
        mods: &[Bundle],
        graph: &NativeGraph,
    ) -> Result<(), Stopped> {
        check_cancelled()?;
        let chosen: Vec<usize> = places
            .iter()
            .map(|&at| graph.resolution.order[at])
            .collect();
        let names: Vec<&str> = chosen
            .iter()
            .map(|&index| mods[index].manifest.id.as_str())
            .collect();
        append_log(&format!(
            "Finding the mod that stops the build: trying [{}]",
            names.join(", ")
        ))?;
        let projects = chosen
            .iter()
            .map(|&index| api::Project::read(&mods[index]))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?;
        let declared: Vec<_> = chosen.iter().map(|&i| graph.declared[i].clone()).collect();
        let resolution = dependencies::Resolution {
            order: (0..chosen.len()).collect(),
            warnings: Vec::new(),
        };
        let built = self.compile(&projects, &declared, &resolution).map(drop);
        if let Err(error) = &built {
            append_log(&format!("That build failed too: {error}"))?;
        }
        built
    }
}

struct Artifacts {
    sources: renames::Sources,
    route: prebuilt::Route,
    binary: PathBuf,
    libraries: Vec<PathBuf>,
}

/// Only a successful compilation can produce the record passed to the installer.
struct Publication<'a> {
    key: &'a BuildKey<'a>,
    base: &'a str,
    version: &'a str,
    snapshot: &'a Snapshot,
    started: Instant,
}

impl Publication<'_> {
    fn install(
        &self,
        game: &prebuilt::Package,
        graph: &NativeGraph,
        artifacts: &Artifacts,
        progress: &impl Fn(Step),
    ) -> Result<(), String> {
        check_cancelled()?;
        progress(Step::Install);
        let installing = Instant::now();
        let ordered: Vec<_> = graph
            .resolution
            .order
            .iter()
            .map(|&i| artifacts.sources.bundles[i].clone())
            .collect();
        install(
            self.base,
            self.version,
            self.key.target,
            &artifacts.binary,
            &artifacts.libraries,
            &self.record(
                &graph.left_out,
                artifacts.route,
                &internals::Catalog::read(&game.api)?,
                &artifacts.sources.renamed,
            ),
            &ordered,
            progress,
        )?;
        timed("Installing the build", installing)
    }

    // The record carries each declaration's hash as the build checked it: an absent one from
    // the pinned catalog (`internals::Catalog::pinned`).
    fn record(
        &self,
        left_out: &[LeftOut],
        route: prebuilt::Route,
        catalog: &internals::Catalog,
        renamed: &[String],
    ) -> serde_json::Value {
        let BuildKey {
            origin,
            revision,
            mixins,
            profile,
            target,
            platform,
            external_source,
        } = *self.key;
        let Snapshot {
            requested, digests, ..
        } = self.snapshot;
        serde_json::json!({
            "base": origin,
            "horizon": revision,
            "horizon_mixins": mixins,
            "rust": rust_toolchain::VERSION,
            "profile": profile.name(),
            "route": route.name(),
            "external_source": external_source,
            "rules": RULES,
            "left_out": left_out.iter().map(|left| {
                let mut json = left.to_json();
                json["sha256"] = serde_json::json!(digests.get(&left.id));
                json
            }).collect::<Vec<_>>(),
            "target": target.name(),
            "rust_target": platform.target,
            "secs": self.started.elapsed().as_secs(),
            "mods": requested.iter().filter(|m| !left_out.iter().any(|l| l.id == m.manifest.id)).map(|m| {
                let pinned = catalog.pinned(&m.manifest);
                serde_json::json!({
                    "id": m.manifest.id,
                    "version": m.manifest.version,
                    "sha256": digests.get(&m.manifest.id),
                    "internals": pinned.internals,
                    "renamed": renamed.contains(&m.manifest.id),
                })
            }).collect::<Vec<_>>(),
        })
    }
}
