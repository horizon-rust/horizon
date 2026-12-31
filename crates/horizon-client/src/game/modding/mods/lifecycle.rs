// Included in modding/mods/mod.rs to preserve its existing module scope.

/// The embedded inventory, formatted for the crash report.
fn native_mods_detail(built: &[mod_api::__private::native::BuiltMod]) -> Option<String> {
    let list = built
        .iter()
        .map(|m| format!("{} {}", m.id, m.version))
        .collect::<Vec<_>>()
        .join(", ");
    (!list.is_empty()).then_some(list)
}

/// Whether a content mod's files can switch with a world open (`mod_content::live_switch`);
/// `None` when its content can't be read.
type Verdict = Option<std::result::Result<(), &'static str>>;

/// Each mod's [`Verdict`] by its path and modification time. Reading a mod's content walks and
/// checks every file (seconds for a large pack), and a start read each mod three times: the
/// content root, then the window's and the server thread's `start_mods`.
/// shortcut: a file edited inside an unpacked mod folder keeps the folder's time; `--dev-mod`
/// folders are never remembered, a player's are replaced whole by the launcher.
static VERDICTS: std::sync::Mutex<
    std::collections::BTreeMap<(PathBuf, std::time::SystemTime), Verdict>,
> = std::sync::Mutex::new(std::collections::BTreeMap::new());

fn verdict_key(path: &std::path::Path) -> Option<(PathBuf, std::time::SystemTime)> {
    let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok()?;
    Some((path.to_owned(), modified))
}

/// Remembers the verdict of `content`, read from `path` as [`horizon_mod_package::Content::read`] does.
fn remember_verdict(path: &std::path::Path, content: &horizon_mod_package::Content) {
    if let Some(key) = verdict_key(path) {
        let verdict = Some(horizon_client::mod_content::live_switch(content));
        VERDICTS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key, verdict);
    }
}

/// The mod at `path`'s [`Verdict`], read once per version of it (never remembered for `dev`).
fn verdict(path: &std::path::Path, manifest: &horizon_mod_package::Manifest, dev: bool) -> Verdict {
    let key = if dev { None } else { verdict_key(path) };
    if let Some(key) = &key
        && let Some(verdict) = VERDICTS.lock().unwrap_or_else(|e| e.into_inner()).get(key)
    {
        return *verdict;
    }
    let verdict = horizon_mod_package::Content::read(path, manifest)
        .ok()
        .map(|content| horizon_client::mod_content::live_switch(&content));
    if let Some(key) = key {
        VERDICTS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key, verdict);
    }
    verdict
}

/// Notes a content mod's id, and whether its files can switch with a world
/// open (`mod_content::live_switch`).
fn live_switch_of(
    path: &std::path::Path,
    package: &horizon_mod_package::Package,
    dev: bool,
    content_ids: &mut std::collections::BTreeSet<String>,
    live_ids: &mut std::collections::BTreeSet<String>,
) {
    if package.is_native() || package.manifest.wasm.is_some() {
        return;
    }
    let id = &package.manifest.id;
    content_ids.insert(id.clone());
    match verdict(path, &package.manifest, dev) {
        // Jar layers can declare worldgen that Content.files does not list.
        Some(Ok(())) if package.manifest.jar.is_empty() => {
            live_ids.insert(id.clone());
        }
        Some(Err(why)) => log::debug!("Horizon: mod {id} switches on a restart: {why}"),
        _ => {}
    }
}

/// The built-in version of a mod replaces its package row. Keep warnings for
/// that id, including dependency notices already added before a page refresh.
pub(super) fn list_package_info(
    info: &mut BTreeMap<String, mod_list::ModInfo>,
    manifest: &horizon_mod_package::Manifest,
    icon: Option<&horizon_mod_package::icon::Icon>,
) {
    let id = &manifest.id;
    let mut row = mod_list::ModInfo::of(manifest, icon);
    row.warnings = match info.get_mut(id) {
        Some(previous) => std::mem::take(&mut previous.warnings),
        None => mod_api::__private::registration_warnings(id)
            .into_iter()
            .map(|w| (w.key().to_owned(), w.args().to_vec()))
            .collect(),
    };
    info.insert(id.clone(), row);
}

/// Lists the native mods installed in `dir` but not compiled into this executable, each with a
/// row saying so.
pub(super) fn not_built(
    dir: &std::path::Path,
    built: &[mod_api::__private::native::BuiltMod],
    mods: &mut mod_list::ModList,
) {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|d| d.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    paths.retain(|p| p.extension().is_some_and(|e| e == "hmod"));
    paths.sort();
    for path in paths {
        let Ok(package) = horizon_mod_package::Package::read(&path) else {
            continue;
        };
        let m = &package.manifest;
        let listed = mods.installed.iter().any(|row| row.id == m.id);
        if package.is_native() && !listed && !built.iter().any(|b| b.id == m.id) {
            mods.info.insert(
                m.id.clone(),
                mod_list::ModInfo::of(m, package.icon.as_ref()),
            );
            mods.installed.push(Installed {
                id: m.id.clone(),
                title: format!("{} {}", m.name, m.version),
                description: m.description.clone(),
                problem: Some(mod_list::NOT_BUILT.to_owned()),
                dev: false,
                native: None,
            });
        }
    }
}

pub(super) struct PreparedLoopContext {
    game: Arc<horizon_world::native_load_context::LoopContext>,
    audio: Option<horizon_world::native_load_context::LoopContext>,
    particles: Option<horizon_world::native_load_context::LoopContext>,
    /// A server's context for the features it generates (`alter_ground`).
    worldgen: Option<horizon_world::native_load_context::WorldgenContext>,
}

impl Game<'_> {
    /// Observe the platform phase at construction, after bootstrapping the real test runtime.
    pub(super) fn mod_phase_for_construction() -> mod_api::__private::ModPhase {
        #[cfg(test)]
        Self::initialize_mod_runtime_for_tests();
        mod_api::__private::current_phase()
    }

    #[cfg(test)]
    pub(super) fn initialize_mod_runtime_for_tests() {
        static INITIALIZED: std::sync::Once = std::sync::Once::new();
        INITIALIZED.call_once(|| {
            super::api_values::install_test_platform();
            mod_platform::__private::initialize()
                .expect("engine test runtime initializes before mod dispatch");
        });
    }

    /// Publish the initial generation's captured settings to its loop readers.
    /// An integrated server has a distinct origin and captures its own inputs.
    pub(super) fn refresh_loop_context(&mut self) -> horizon_client::Result<()> {
        let role = self.options.execution_role;
        let load = self.res.core.item_data.context();
        let context = if load.origin() == role.data_load_origin() {
            self.loop_context_readers(load.captured_loop_context(role.loop_side()))
        } else {
            self.prepare_loop_context(&self.options.resources)?
        };
        self.install_loop_context(context);
        Ok(())
    }

    pub(super) fn prepare_loop_context(
        &self,
        resources: &std::path::Path,
    ) -> horizon_client::Result<PreparedLoopContext> {
        let side = self.options.execution_role.loop_side();
        let inventory = horizon_mod_package::enabled::EnabledMods::read(resources)?;
        let ids: Vec<_> = if self.is_logical_server() {
            inventory.server_ids().collect()
        } else {
            inventory.client_ids().collect()
        };
        let item_data = self.res.core.item_data.context();
        Ok(self.loop_context_readers(item_data.loop_context(side, ids.iter().copied())))
    }

    fn loop_context_readers(
        &self,
        context: horizon_world::native_load_context::LoopContext,
    ) -> PreparedLoopContext {
        let game = Arc::new(context.with_attributes(Arc::clone(&self.motion.attributes)));
        let audio = self
            .options
            .execution_role
            .is_client()
            .then(|| game.as_ref().clone());
        let particles = audio.clone();
        let worldgen = self.is_logical_server().then(|| game.worldgen_context());
        PreparedLoopContext {
            game,
            audio,
            particles,
            worldgen,
        }
    }

    pub(super) fn install_loop_context(&mut self, context: PreparedLoopContext) {
        self.protect_condition_root();
        self.loop_context = context.game;
        self.refresh_prediction_epoch();
        self.refresh_recipe_property_context();
        self.setting_overrides.borrow_mut().clear();
        if let Some(audio) = context.audio {
            self.audio.set_loop_context(audio);
        }
        if let Some(particles) = context.particles {
            self.particles.set_loop_context(particles);
        }
        if let Some(worldgen) = context.worldgen {
            horizon_world::native_worldgen_hooks::publish_context(Arc::new(worldgen));
        }
    }

    /// Lists the installed mods on the Mods page. Content mods load with the resources
    /// (`content_root`); native ones are built into the game (`native_hooks.rs`). Unsupported
    /// files get the same unreadable-file row as any other invalid package.
    pub(super) fn start_mods(&mut self) {
        let dir = Self::game_dir().join(mod_list::DIR);
        let mut paths = horizon_mod_package::find(&dir);
        paths.retain(|p| !self.mods.dev.contains(p));
        paths.extend(self.mods.dev.iter().cloned());
        let (mut content_ids, mut live_ids) = Default::default();
        let mut info = std::collections::BTreeMap::new();
        self.settings.mods.installed = paths
            .iter()
            .map(|path| {
                let file = path.file_name().unwrap_or_default().to_string_lossy();
                let package;
                let read = match self
                    .mods
                    .startup_packages
                    .as_ref()
                    .and_then(|reads| reads.get(path))
                {
                    Some(read) => read.map(Arc::as_ref),
                    None => {
                        package = horizon_mod_package::Package::read(path);
                        package.as_ref().map_err(String::as_str)
                    }
                };
                let package = match read {
                    Ok(package) => package,
                    Err(e) => {
                        return Installed {
                            id: String::new(),
                            title: file.into_owned(),
                            description: String::new(),
                            problem: Some(format!("Can't be read: {e}")),
                            dev: false,
                            native: None,
                        };
                    }
                };
                let m = &package.manifest;
                let refused = crate::entry::code_refusal(&m.id);
                live_switch_of(
                    path,
                    package,
                    self.mods.dev.contains(path),
                    &mut content_ids,
                    &mut live_ids,
                );
                list_package_info(&mut info, m, package.icon.as_ref());
                Installed {
                    id: m.id.clone(),
                    title: format!("{} {}", m.name, m.version),
                    description: m.description.clone(),
                    problem: refused.map(|why| lang::tr("horizon.mods.screen.not_loaded", &[&why])),
                    dev: self.mods.dev.contains(path),
                    native: None,
                }
            })
            .collect();
        self.settings.mods.info = info;
        (self.mods.content_ids, self.mods.live_ids) = (content_ids, live_ids);
        if self.mods.applied.is_none() {
            self.mods.applied = Some(self.settings.mods.enabled.clone());
        }
        // A mod with a native version built in says so instead, and isn't news.
        self.list_native_mods();
        self.sync_native_switches();
        let built = self.mods.native.built();
        let built_mods = native_mods_detail(built);
        if let Some(list) = built_mods {
            mod_api::content::crash::set_detail("Native Mods", list);
        }

        let native_dir = Self::game_dir().join(mod_list::NATIVE_DIR);
        not_built(&native_dir, built, &mut self.settings.mods);
        self.mods.report_refusals(&mut self.settings.mods.installed);
        self.settings
            .mods
            .apply_dependency_notices(&self.mods.load_notices.lock().unwrap());
    }
    /// The content mods the resources load with: the ones applied, which a
    /// switch that needs a restart doesn't change.
    pub(super) fn applied_mods(&self) -> std::collections::BTreeSet<String> {
        self.mods
            .applied
            .clone()
            .unwrap_or_else(|| self.settings.mods.enabled.clone())
    }
    /// The player turned content mods on or off (Options > Mods, or an
    /// install from Browse Mods): those with only assets and data apply now
    /// (docs/design/mod-hotload.md), through the resource reload and then the
    /// server's data reload (`mods_reloaded`); those that add blocks, items or
    /// worldgen wait for a restart, and the Mods page says so.
    pub(super) fn switch_mods(&mut self) {
        let Some(applied) = self.mods.applied.clone() else {
            return;
        };
        let wanted = self.settings.mods.enabled.clone();
        if applied == wanted {
            return;
        }
        // Native mods' `mod.<id>` lines follow the player's choice as they are
        // (`sync_native_switches`); a content mod with blocks, items or
        // worldgen keeps the state it loaded with until a restart.
        let content = &self.mods.content_ids;
        let mut next = wanted.clone();

        let mut waiting = Vec::new();
        for id in applied.symmetric_difference(&wanted) {
            if !content.contains(id) || self.mods.live_ids.contains(id) {
                continue;
            }
            log::info!("Horizon: mod {id} needs a restart to switch");
            waiting.push(id.clone());
            if applied.contains(id) {
                next.insert(id.clone());
            } else {
                next.remove(id);
            }
        }
        self.ui.options.mods_note = (!waiting.is_empty())
            .then(|| lang::tr("horizon.mods.switch.restart", &[&waiting.join(", ")]));
        let changed = applied
            .symmetric_difference(&next)
            .any(|id| content.contains(id));
        if !changed {
            self.mods.applied = Some(next);
            return;
        }
        log::info!(
            "Horizon: content mods switched live: {:?} -> {:?}",
            applied,
            next
        );
        self.mods.applied = Some(next);
        self.mods.live = Some(std::time::Instant::now());
        self.reload_packs();
    }
    /// A live switch's resources applied: the server reloads its data packs
    /// from the new root, as `/reload` does (recipes, tags, loot tables,
    /// advancements, functions), and sends them to its players.
    pub(super) fn mods_reloaded(&mut self, applied: bool) {
        let Some(started) = self.mods.live.take() else {
            return;
        };
        let resources_ms = started.elapsed().as_millis();
        if !applied {
            return;
        }
        let root = self.options.resources.clone();
        let root_feature_flags = self.mods.root_feature_flags.clone();
        let data_source = self.pack.data_source.clone();
        let data_changes = self.pack.data_changes.clone();
        let additional_data = self.pack.additional_data.clone();
        let enabled = self.applied_mods();
        let selected = self.mods.selected.clone();
        let refused = self.mods.refused.clone();
        let reload = move |g: &mut Game<'_>| {
            let at = std::time::Instant::now();
            g.options.resources = root;
            g.mods.root_feature_flags = root_feature_flags;
            g.pack.data_source = data_source;
            g.pack.data_changes = data_changes;
            g.pack.additional_data = additional_data;
            g.settings.mods.enabled = enabled.clone();
            g.mods.applied = Some(enabled);
            g.mods.selected = selected;
            g.mods.startup_packages = None;
            g.mods.refused = refused;
            g.mods.data_switched = true;
            if g.world_root.as_os_str().is_empty() {
                return;
            }
            if let Err(error) = g.reload_datapacks(true, &g.level.enabled_features.clone()) {
                log::warn!("Horizon: content mods data reload failed: {error}");
                return;
            }
            log::info!(
                "Horizon: content mods switched live: server data reloaded in {} ms",
                at.elapsed().as_millis()
            );
        };
        log::info!("Horizon: content mods switched live: resources reloaded in {resources_ms} ms");
        if let Some(server) = &self.integrated {
            server.post(reload);
        } else if self.remote.is_none() {
            reload(self);
        }
    }
    /// Apply the player's switches at the canonical native and wasm dispatch boundary.
    pub(super) fn sync_native_switches(&mut self) {
        let disabled = self.settings.mods.effective_disabled(&self.mods.native);
        let peeked = self.chat_peeked();
        for owner in &disabled {
            self.dynamic_textures.release_owner(owner);
        }
        self.gui
            .atlas
            .dynamic_sprites
            .retain(|name, _| self.dynamic_textures.lookup(name).is_some());
        self.instance_groups.borrow_mut().retire_disabled(&disabled);
        self.toast_holds.retire_disabled(&disabled);
        self.prepared_world_texts
            .borrow_mut()
            .retire_disabled(&disabled);
        self.audio.stop_disabled_mod_streams(&disabled);
        self.close_udp_sockets_of_disabled(&disabled);
        self.native_lifecycle.websocket.retire_disabled(&disabled);
        self.mods.apply_code_switches(&disabled);
        // The last peeking mod was switched off: back to the newest line.
        if peeked && !self.chat_focused() {
            self.ui.chat.reset_scroll();
        }
    }
}
