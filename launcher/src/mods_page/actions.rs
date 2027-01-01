use super::install::current_offers;
use super::*;

impl Launcher {
    /// Opens the Mods page on its Modpacks tab, with the pack `slug` open when given (the
    /// sidebar's packs and its + button).
    pub(crate) fn show_modpack(&mut self, slug: Option<String>) {
        self.go(Page::Mods);
        self.mods.browse.open = None;
        let library = slug.is_some();
        if slug.is_some() {
            self.pack_open = slug;
            self.mods.report_list.reset();
        }
        if self.mods.set_kind(PackKind::Modpack) && self.mods.loaded && !library {
            self.mods_search(0);
        }
        self.mods.library = library;
    }

    /// Called with the launcher's other work: what the background sent.
    pub(crate) fn mods_tick(
        &mut self,
        window: gpui::AnyWindowHandle,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut changed = false;
        let mut next_page = None;
        let mut described = None;
        let mut to_check = Vec::new();
        let mut loaded = Vec::new();
        let mut done = false;
        let mut installed_registry_pack = None;
        if self.mods.reload_pending {
            self.reload_installed_async(cx);
        }
        while let Ok(event) = self.mods.rx.try_recv() {
            changed = true;
            let m = &mut self.mods;
            match event {
                Event::Switched(home, result) => {
                    let count = m.saving.get_mut(&home).expect("pending mod switch");
                    *count -= 1;
                    let finished = *count == 0;
                    if finished {
                        m.saving.remove(&home);
                        if m.saving.is_empty() {
                            m.switches = None;
                        }
                    }
                    if m.home() == home {
                        if let Err(error) = result {
                            m.message = Some(Err(error));
                        }
                        if finished {
                            self.instance_mods.invalidate();
                        }
                    } else if let Err(error) = result {
                        glass_toast::say(error);
                    }
                    if finished {
                        self.recheck_held();
                    }
                }
                Event::Found(search, offset, result) if search == m.search => {
                    m.searching = false;
                    m.searched = true;
                    match result {
                        Ok(page) => {
                            let (next, found) = m.finish_page(offset, page);
                            next_page = next;
                            to_check.extend(found);
                        }
                        Err(e) => {
                            if offset == 0 {
                                m.results.clear();
                                m.next_offset = None;
                                m.total = None;
                                m.results_list.reset();
                            }
                            m.error = Some(e);
                        }
                    }
                }
                Event::Found(..) => {}
                Event::Described(search, offset) => {
                    if search == m.search && !m.searching {
                        described = Some(offset);
                    }
                }
                Event::Progress(line, f) => {
                    if let Some(busy) = &mut m.busy {
                        busy.1 = line;
                        busy.2 = f;
                    }
                }
                Event::Done(result, modpack, registry_pack) => {
                    done = true;
                    m.busy = None;
                    if result.is_ok() && registry_pack.is_some() {
                        installed_registry_pack = registry_pack;
                    }
                    m.message = Some(result);
                    m.reload_pending = true;
                    m.installed_list.reset();
                    if modpack {
                        // The Modpacks page reads its list again.
                        self.packs_loaded = None;
                    }
                }
                Event::ConfirmPack {
                    title,
                    reason,
                    action,
                    reply,
                } => {
                    match cx.update_window(window, |_, window, cx| {
                        window.prompt(
                            gpui::PromptLevel::Warning,
                            &title,
                            Some(&reason),
                            &[tr("Cancel"), action],
                            cx,
                        )
                    }) {
                        Ok(answer) => cx
                            .spawn(async move |_, _| {
                                let _ = reply.send(matches!(answer.await, Ok(1)));
                            })
                            .detach(),
                        Err(_) => {
                            let _ = reply.send(false);
                        }
                    }
                }
                Event::UpdateApplied(home, key) => {
                    if m.home() == home {
                        m.updates.remove(&key);
                    }
                }
                Event::Updates(check, found) if check == m.update_check => {
                    // The checked load waits for the home lock, which an
                    // install holds across its download: read it in the
                    // background and apply only if home and generation
                    // are still the ones this check was made for.
                    let home = m.home();
                    let task = cx.background_executor().spawn(async move {
                        let current = installed::Installed::load(&home).unwrap_or_else(|e| {
                            eprintln!("{e}");
                            installed::Installed::default()
                        });
                        (home, current)
                    });
                    cx.spawn(async move |this, cx| {
                        let (home, current) = task.await;
                        let _ = this.update(cx, |this, cx| {
                            if this.mods.update_check == check && this.mods.home() == home {
                                this.mods.updates = current_offers(found, &current);
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                }
                Event::Updates(..) => {}
                Event::Checked(key, result) => {
                    let state = match result {
                        Ok(c) => Checking::Done(c),
                        Err(e) => Checking::Failed(e),
                    };
                    m.checks.insert(key, state);
                    // A row may leave the list (`shown`): measure them again (`cull`).
                    m.results_list.reset();
                }
                Event::Loaded(l) => loaded.push(l),
                Event::About(search, id, about) => m.found_about(&search, id, about.map(|a| *a)),
                Event::AutoUpdated(lines) => {
                    if !lines.is_empty() {
                        done = true;
                        m.report = Some(lines.join("\n"));
                        m.message = m.report.clone().map(Ok);
                        m.reload_pending = true;
                        m.installed_list.reset();
                    }
                }
                Event::TakenDown(lines) => {
                    done = true;
                    m.report = Some(lines.join("\n"));
                    m.message = m.report.clone().map(Ok);
                    m.reload_pending = true;
                    m.installed_list.reset();
                }
            }
        }
        if let Some(work) = installed_registry_pack {
            self.reload_instances();
            self.open_registry_pack_home(&work);
        }
        // `HORIZON_LAUNCHER_PROJECT=<slug>` (with `HORIZON_LAUNCHER_PAGE=mods`): opens that
        // project's page once a search finds it, for screenshots. Once per run, kept in a flag
        // rather than by removing the variable: `remove_var` races `getenv` on the download, check
        // and keyring threads running by now (unsound, and `unsafe` from edition 2024).
        static PROJECT_OPENED: std::sync::atomic::AtomicBool =
            std::sync::atomic::AtomicBool::new(false);
        if self.mods.browse.open.is_none()
            && !PROJECT_OPENED.load(std::sync::atomic::Ordering::Relaxed)
        {
            if let Ok(want) = std::env::var("HORIZON_LAUNCHER_PROJECT") {
                if let Some(p) = self
                    .mods
                    .results
                    .iter()
                    .find(|p| p.id == want || p.slug == want)
                    .cloned()
                {
                    PROJECT_OPENED.store(true, std::sync::atomic::Ordering::Relaxed);
                    self.mods_open(p);
                }
            }
        }
        if let Some(offset) = next_page.or(described) {
            self.fetch_mods_page(offset);
        }
        self.mods_check(to_check);
        if done {
            self.recheck_held();
            // Home may already have read these lists before the browser installed a pack.
            self.world_packs.reread();
            self.game_packs.stale();
        }
        for l in loaded {
            self.mods_loaded(l);
        }
        if self.mods.reload_pending {
            self.reload_installed_async(cx);
        }
        changed
    }

    pub(crate) fn mods_search(&mut self, offset: usize) {
        self.mods_search_keeping(offset, false);
    }

    /// Searches; with `keep`, the rows already listed stay on screen until the new ones arrive,
    /// so the page doesn't shrink (and the scroll doesn't jump to the top) while it waits.
    pub(crate) fn mods_search_keeping(&mut self, offset: usize, keep: bool) {
        if offset == 0 {
            self.mods.start_search(keep);
        }
        self.fetch_mods_page(offset);
    }

    /// Switches to 0-indexed `page`, replacing the current results and resetting the scroll to top.
    pub(crate) fn mods_go_page(&mut self, page: usize) {
        let offset = self.mods.select_page(page);
        self.content_scroll
            .handle
            .set_offset(gpui::point(px(0.), px(0.)));
        self.fetch_mods_page(offset);
    }

    pub(super) fn retry_mods_page(&mut self) {
        if let Some(query) = &self.mods.submitted {
            self.fetch_mods_page(query.offset);
        }
    }

    pub(super) fn fetch_mods_page(&mut self, offset: usize) {
        let instance = self.selected_instance().cloned();
        let m = &mut self.mods;
        let source = m.source();
        let Some(mut query) = m.begin_page(offset) else {
            return;
        };
        let (tx, search) = (m.tx.clone(), m.search);
        let discovery = Arc::downgrade(&m.discovery);
        let retained = (source == SourceId::Horizon)
            .then(|| m.shown.as_ref().map(|p| p.id.clone()))
            .flatten();
        std::thread::spawn(move || {
            let instance = instance.or_else(|| {
                (source == SourceId::Horizon).then(horizon_launcher::instances::selected)
            });
            let _game = instance
                .as_ref()
                .filter(|_| source == SourceId::Horizon)
                .map(|i| horizon_launcher::game_shader_api::for_home(&i.home));
            if let Some(i) = &instance {
                query.for_instance(source, i);
            }
            let undescribed = (source == SourceId::Horizon)
                .then(horizon::wasm::undescribed)
                .flatten();
            let result = browser::source(source)
                .ok_or_else(|| trf("{source} isn't set up.", &[("source", source.label())]))
                .and_then(|s| s.search_page(&query));
            let ids: Vec<_> = match (&result, source) {
                (Ok(page), SourceId::Horizon) if page.projects.is_empty() => {
                    // picked_project keeps the last card. Its previous worker expired
                    // with the old query, so this search owns its check as well.
                    retained.into_iter().collect()
                }
                (Ok(page), SourceId::Horizon) => {
                    page.projects.iter().map(|p| p.id.clone()).collect()
                }
                _ => Vec::new(),
            };
            let sent = tx.send(Event::Found(search, offset, result)).is_ok();
            if let Some(version) = undescribed.filter(|_| sent) {
                // Beside the page, which neither waits for it nor fails with it.
                let tx = tx.clone();
                std::thread::spawn(move || {
                    if horizon::wasm::describe(&version) {
                        let _ = tx.send(Event::Described(search, offset));
                    }
                });
            }
            if !sent || ids.is_empty() || discovery.strong_count() == 0 {
                return;
            }
            let browser = horizon::fit::Browser::new(
                instance.as_ref().filter(|_| query.kind == PackKind::Mod),
            )
            .ok();
            let mut gaps = Vec::new();
            for id in ids {
                if discovery.strong_count() == 0 {
                    return;
                }
                let about = browser.as_ref().and_then(|b| b.about(&id, false));
                if about.as_ref().is_some_and(|a| a.checking) {
                    gaps.push(id.clone());
                }
                if tx
                    .send(Event::About(discovery.clone(), id, about.map(Box::new)))
                    .is_err()
                {
                    return;
                }
            }
            // Publish all the local answers before a slow download can hold up the page.
            if let Some(browser) = browser.as_ref().filter(|_| !gaps.is_empty()) {
                browser.prepare();
            }
            for id in gaps {
                if discovery.strong_count() == 0 {
                    break;
                }
                let about = browser.as_ref().and_then(|b| b.about(&id, true));
                if tx
                    .send(Event::About(discovery.clone(), id, about.map(Box::new)))
                    .is_err()
                {
                    break;
                }
            }
        });
    }

    /// Checks the registry mod `project`, opened from another one's page, as its search would
    /// have: without an answer its page offers nothing.
    pub(crate) fn check_opened(&self, project: &Project) {
        let m = &self.mods;
        let check = project.source == SourceId::Horizon && project.kind == PackKind::Mod;
        if !check || m.about.contains_key(&project.id) {
            return;
        }
        let (tx, id) = (m.tx.clone(), project.id.clone());
        let discovery = Arc::downgrade(&m.discovery);
        let instance = self.selected_instance().cloned();
        std::thread::spawn(move || {
            let instance = instance.unwrap_or_else(horizon_launcher::instances::selected);
            let _game = horizon_launcher::game_shader_api::for_home(&instance.home);
            let browser = horizon::fit::Browser::new(Some(&instance)).ok();
            let about = browser.as_ref().and_then(|b| b.about(&id, false));
            let gap = about.as_ref().is_some_and(|a| a.checking);
            let _ = tx.send(Event::About(
                discovery.clone(),
                id.clone(),
                about.map(Box::new),
            ));
            if let Some(browser) = browser.filter(|_| gap && discovery.strong_count() > 0) {
                browser.prepare();
                let _ = tx.send(Event::About(
                    discovery,
                    id.clone(),
                    browser.about(&id, true).map(Box::new),
                ));
            }
        });
    }

    /// Reads the registry's index again when something installed came from it, and turns off
    /// what it took down since (`horizon::turn_off_revoked`).
    pub(super) fn mods_taken_down(&mut self) {
        if !self
            .mods
            .installed
            .iter()
            .any(|e| e.source == SourceId::Horizon)
        {
            return;
        }
        let tx = self.mods.tx.clone();
        let home = self.mods.home();
        std::thread::spawn(move || {
            let Ok(index) = horizon::index() else {
                return;
            };
            let lines = horizon::turn_off_revoked(&index, &home);
            if !lines.is_empty() {
                let _ = tx.send(Event::TakenDown(lines));
            }
        });
    }

    /// At start: recover interrupted updates, then update every Horizon instance's registry
    /// content when enabled ([`auto_update`]), reading the selected instance's list again after.
    pub(crate) fn mods_auto_update(&mut self) {
        let enabled = self.settings.auto_updates_mods();
        let list: Vec<AutoTarget> = self
            .instances
            .list
            .iter()
            .map(|i| AutoTarget {
                instance: i.clone(),
            })
            .collect();
        let tx = self.mods.tx.clone();
        // Begun here, before the thread: a Play pressed at once finds it to stop.
        let batch = horizon::auto::Batch::start();
        std::thread::spawn(move || {
            let lines = auto_update(&list, enabled, &batch, &|_| {});
            if !lines.is_empty() {
                let _ = tx.send(Event::AutoUpdated(lines));
            }
        });
    }

    /// Apply the requested state even while the folder is being rescanned. Inverting
    /// the disk value could turn a mod back on when the visible row was stale.
    pub(crate) fn mods_switch(&mut self, e: &installed::Entry, on: bool) {
        self.mods.message = None;
        let home = self.mods.home();
        if on
            && native_status::is_native_file(&e.file)
            && self.settings.native_mods_allowed_at.is_none()
        {
            self.pending_consent = Some(PendingConsent::Toggle(e.clone()));
            return;
        }
        // A scan or update can own the folder for seconds. Serialize requests in
        // click order off the UI thread, keeping the target home with each write.
        let tx = self.mods.tx.clone();
        let writer = self.mods.switches.get_or_insert_with(|| Switch::writer(tx));
        if writer
            .send(Switch {
                home: home.clone(),
                entry: e.clone(),
                on,
            })
            .is_err()
        {
            self.mods.message = Some(Err(tr("Could not save mod changes.").into()));
            self.mods.switches = None;
            self.instance_mods.invalidate();
            return;
        }
        *self.mods.saving.entry(home).or_default() += 1;
        // A success notice above the list would move the next switch under the pointer.
        self.mark_switched(on, |row| row.file == e.file);
        self.instance_mods.invalidate();
    }

    pub(crate) fn waiting_for_switches(&self) -> bool {
        if self
            .selected_instance()
            .is_some_and(|i| self.mods.saving_switches(&i.home))
        {
            glass_toast::say(tr("Saving mod changes. Try again in a moment."));
            return true;
        }
        false
    }

    /// Checks the Java mods among `found` that aren't checked yet, a few at a time, on threads:
    /// a cached check answers at once, else the jar is downloaded and read.
    pub(crate) fn mods_check(&mut self, found: Vec<Project>) {
        let m = &mut self.mods;
        let todo: Vec<Project> = found
            .into_iter()
            .filter(|p| p.kind == PackKind::Mod && p.source != SourceId::Horizon)
            .filter(|p| p.support().installable())
            .filter(|p| !m.checks.contains_key(&(p.source, p.id.clone())))
            .collect();
        if todo.is_empty() {
            return;
        }
        for p in &todo {
            m.checks.insert((p.source, p.id.clone()), Checking::Running);
        }
        // A version other than 26.3 asked for: check the newest file for 1.21 and later.
        let everything = m.everything || m.browse.filters.other_version();
        let tx = m.tx.clone();
        let queue = std::sync::Mutex::new(todo.into_iter());
        std::thread::spawn(move || {
            // Checks are kept in the default game folder, shared by every instance.
            let home = backend::game_home();
            std::thread::scope(|s| {
                for _ in 0..CHECKING {
                    s.spawn(|| {
                        while let Some(p) = queue.lock().unwrap_or_else(|e| e.into_inner()).next() {
                            let result = browser::source(p.source)
                                .ok_or_else(|| {
                                    trf("{source} isn't set up.", &[("source", p.source.label())])
                                })
                                .and_then(|source| {
                                    java::check_project(&home, &*source, &p, everything, &|_| {})
                                });
                            // The project's page, if open, shows the verdict beside its version.
                            if let Ok((version, check)) = &result {
                                let key = (p.source, p.id.clone());
                                let _ =
                                    tx.send(Event::Loaded(super::mods_project::Loaded::Checked(
                                        key,
                                        version.id.clone(),
                                        check.verdict,
                                    )));
                            }
                            let result = result.map(|(_, check)| Box::new(check));
                            let _ = tx.send(Event::Checked((p.source, p.id), result));
                        }
                    });
                }
            });
        });
    }

    /// Reloads the installed list in the background: the checked load waits
    /// for the home lock there, not on the draw. The result applies only if
    /// the home and the reload generation are still current.
    pub(super) fn reload_installed_async(&mut self, cx: &mut Context<Self>) {
        let home = self.mods.home();
        self.mods.reload_pending = false;
        self.mods.reload_gen += 1;
        let gen = self.mods.reload_gen;
        let task = cx.background_executor().spawn(async move {
            let list = installed::Installed::load(&home);
            let chosen = horizon::chosen(&home);
            (home, list, chosen)
        });
        cx.spawn(async move |this, cx| {
            let (home, list, chosen) = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.mods.home() != home || this.mods.reload_gen != gen {
                    return;
                }
                match list {
                    Ok(list) => this.mods.installed = list.entries,
                    Err(e) => {
                        this.mods.installed.clear();
                        this.mods.message = Some(Err(e));
                    }
                }
                this.mods.chosen = chosen;
                cx.notify();
            });
        })
        .detach();
    }

    /// Reads what the browser installed in the selected instance (once per instance) and looks
    /// for updates: the Mods page and Home's Mods tab (`instance_mods.rs`) show it. Packs and mods
    /// go into the selected instance: picking another reads its list.
    pub(crate) fn mods_load(&mut self) {
        let instance = self.selected_instance();
        let id = instance.map(|i| i.id.clone());
        let home = instance.map(|i| i.home.clone());
        let target_changed = self.mods.set_target(id, home);
        // The instance moved to another Horizon (picked, or an update it follows): the versions
        // that fit change, so look for updates again.
        let plays = self.selected().cloned();
        let build_changed = self.mods.set_build(plays);
        if self.mods.loaded && !target_changed && build_changed {
            self.mods.updates.clear();
            self.mods_check_updates();
        }
        if !self.mods.loaded || target_changed {
            // Never wait on the draw's thread: hold a try-lock through the
            // (re-entrant) reload, or let the next tick reload in the
            // background if an install holds the lock.
            if let Some(_lock) = browser::try_lock_home(&self.mods.home()) {
                self.mods.reload_installed();
            } else {
                self.mods.reload_pending = true;
            }
            self.mods.installed_list.reset();
            self.mods.updates.clear();
            self.mods.confirm_remove = None;
            self.mods.read_worlds();
            self.mods_check_updates();
            self.mods_taken_down();
            self.mods.loaded = true;
        }
    }

    /// Opens a project's page from Home's installed list; Back returns to Home's Installed mods tab.
    pub(crate) fn mods_open_from_home(&mut self, project: Project) {
        self.mods_load();
        self.mods_open_page(project, false);
        self.go(Page::Mods);
        self.mods_back_home = true;
    }

    /// Reopens a project after an error without losing the page from which it was reached.
    pub(crate) fn mods_reopen(&mut self, project: Project) {
        let back_home = self.mods_back_home;
        // One the installed list opened, whose source never answered, is looked up again.
        let looked_up = self.mods.browse.looked_up();
        self.mods_open_page(project, looked_up);
        self.mods_back_home = back_home;
    }

    /// Whether Back from the open project page should return to Home.
    pub(crate) fn mods_back_to_home(&self) -> bool {
        self.mods_back_home
    }

    /// Closes the project page and returns to the page that opened it.
    pub(crate) fn mods_close_project(&mut self) {
        self.mods.browse.open = None;
        if self.mods_back_home {
            self.mods_back_home = false;
            self.home_tab = home_tabs::HomeTab::Mods;
            self.go(Page::Play);
        }
    }

    /// Opens a kind's tab: its first source, its own filters, a new search.
    pub(crate) fn mods_set_kind(&mut self, kind: PackKind) {
        self.mods.library = false;
        self.mods_sticky.reset();
        if self.mods.set_kind(kind) {
            self.mods_search(0);
        }
    }

    /// Remove, then Remove for good: an installed project leaves the instance on the second
    /// click.
    pub(crate) fn mods_remove_click(&mut self, id: String) {
        if self.mods.confirm_remove.as_ref() == Some(&id) {
            let _ = self.mods_remove(&id);
        } else {
            self.mods.confirm_remove = Some(id);
        }
    }

    /// The project `id` leaves the selected instance now; what happened, for the page's notice.
    pub(crate) fn mods_remove(&mut self, id: &str) -> Result<String, String> {
        let home = self.mods.home();
        let Some(_lock) = browser::try_lock_home(&home) else {
            let busy: Result<String, String> =
                Err(tr("Wait for the current operation to finish.").into());
            self.mods.message = Some(busy.clone());
            return busy;
        };
        let removed =
            installed::remove(&home, id).map(|e| trf("Removed {name}.", &[("name", &e.title)]));
        if removed.is_ok() {
            self.instance_mods_changed();
        }
        self.mods.message = Some(removed.clone());
        self.mods.reload_installed();
        self.mods.installed_list.reset();
        self.mods.confirm_remove = None;
        removed
    }

    /// From the drain: a short done line goes to the toast, which eases in and out over the
    /// page instead of pushing the list down. A report or a result the toast would cut short
    /// stays on the page ([`toasts`]).
    pub(crate) fn mods_message_tick(&mut self) -> bool {
        let m = &self.mods;
        if !matches!(&m.message, Some(Ok(done)) if toasts(done) && m.report.as_ref() != Some(done))
        {
            return false;
        }
        self.mods.message = None;
        true
    }
}

impl Switch {
    fn writer(tx: Sender<Event>) -> Sender<Self> {
        let (send, receive) = channel::<Self>();
        std::thread::spawn(move || {
            for request in receive {
                let result = request.save();
                let _ = tx.send(Event::Switched(request.home, result));
            }
        });
        send
    }

    fn save(&self) -> Result<(), String> {
        let home = &self.home;
        let e = &self.entry;
        let _lock = browser::lock_home(home).map_err(|error| error.to_string())?;
        // Never apply a queued click to a replacement installed under the same name.
        let current = installed::Installed::load(home)?;
        let id = horizon::mod_id(e)
            .filter(|_| current.entries.contains(e))
            .ok_or_else(|| {
                tr("The installed mod changed. Try again after the list refreshes.").to_string()
            })?;
        if self.on {
            if let Some(reason) = horizon::known_index().and_then(|index| {
                let hash = e.checksum.trim_start_matches("SHA-256:");
                index.revoked(&e.project, hash).map(|r| r.reason.clone())
            }) {
                return Err(format!("{} was taken down: {reason}", e.title));
            }
        }
        java::set_enabled(home, id, self.on)
    }
}

#[cfg(test)]
mod switch_tests {
    use super::*;

    #[test]
    fn switches_wait_for_a_locked_folder_and_apply_the_last_choice_for_each_mod() {
        let scratch = tempfile::tempdir().unwrap();
        let home = scratch.path();
        let lock = browser::lock_home(home).unwrap();
        let entries = ["first", "second"].map(|id| {
            serde_json::from_value::<installed::Entry>(serde_json::json!({
                "source":"horizon","project":id,"slug":id,"title":id,"kind":"mod",
                "version":"1","number":"1","file":format!("horizon-mods/{id}.hmod"),
                "checksum":"","page":""
            }))
            .unwrap()
        });
        installed::Installed {
            entries: entries.to_vec(),
        }
        .save(home)
        .unwrap();
        java::set_all_enabled(home, &["first", "second"], true).unwrap();
        let (tx, rx) = channel();
        let writer = Switch::writer(tx);
        let clicks = [(0, false), (1, false), (0, true), (1, false)];
        for (index, on) in clicks {
            writer
                .send(Switch {
                    home: home.to_owned(),
                    entry: entries[index].clone(),
                    on,
                })
                .unwrap();
        }
        drop(writer);
        drop(lock);
        for _ in clicks {
            let Event::Switched(_, result) =
                rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap()
            else {
                panic!("unexpected event")
            };
            result.unwrap();
        }
        assert!(java::is_enabled(home, "first"));
        assert!(!java::is_enabled(home, "second"));
    }
}
