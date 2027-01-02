//! The settings rows, the native build consent and the account parts.
use super::*;

impl Launcher {
    pub(crate) fn settings_page(&mut self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let toggle = switch("auto-install", self.settings.auto_install(), &t).on_click(
            cx.listener(|this, _: &ClickEvent, _, cx| {
                this.settings.install_new_versions = Some(!this.settings.auto_install());
                this.save_settings();
                if this.settings.auto_install() {
                    this.install_update();
                }
                cx.notify();
            }),
        );
        let prune = switch("auto-prune", self.settings.auto_prune(), &t).on_click(cx.listener(
            |this, _: &ClickEvent, _, cx| {
                this.settings.prune_old_versions = Some(!this.settings.auto_prune());
                this.save_settings();
                cx.notify();
            },
        ));
        let show_outdated = switch(
            "show-outdated-versions",
            self.settings.show_outdated_versions,
            &t,
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.settings.show_outdated_versions = !this.settings.show_outdated_versions;
            this.save_settings();
            cx.notify();
        }));
        // Linux: the launcher's entry in the applications menu (`horizon_launcher::desktop`).
        let menu_entry = switch("desktop-entry", self.settings.desktop_entry(), &t).on_click(
            cx.listener(|this, _: &ClickEvent, _, cx| {
                let on = !this.settings.desktop_entry();
                this.settings.desktop_entry = Some(on);
                this.save_settings();
                let _ = if on {
                    horizon_launcher::desktop::install(backend::exe_path()).map(|_| ())
                } else {
                    horizon_launcher::desktop::remove()
                };
                cx.notify();
            }),
        );
        // macOS: the launcher's command line tool on the PATH (`horizon_launcher::cli_path`).
        let cli_path = switch("cli-path", self.settings.cli_path(), &t).on_click(cx.listener(
            |this, _: &ClickEvent, _, cx| {
                let on = !this.settings.cli_path();
                this.settings.cli_path = Some(on);
                this.save_settings();
                let done = if on {
                    horizon_launcher::cli_path::install(backend::exe_path()).map(|_| ())
                } else {
                    horizon_launcher::cli_path::remove().map(|_| ())
                };
                if let Err(error) = done {
                    // The switch shows what happened, not what was asked: the old
                    // preference comes back and the error says why, so a click retries.
                    this.settings.cli_path = Some(!on);
                    this.save_settings();
                    crate::glass_toast::say(trf(
                        "Could not change the command line tool: {error}",
                        &[("error", &error)],
                    ));
                }
                cx.notify();
            },
        ));
        let horizon = horizon_row_status(
            self.updates.horizon.as_ref().map(update_name),
            self.update_error.as_deref(),
            self.checked.is_some(),
            self.checking_updates,
        );
        let horizon_action = self
            .updates
            .horizon
            .as_ref()
            .filter(|_| self.installing.is_none())
            .map(|_| {
                button("settings-install", "Install", Kind::Secondary, &t)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.install_update();
                        cx.notify();
                    }))
                    .into_any_element()
            });
        use launcher_update::UpdatePresentation::*;
        let update = self.launcher_update();
        let launcher = match update {
            Notice(UpdateNotice::Downloading(v, p)) => {
                let done = format!("{:.0}", p * 100.);
                let said = trf(
                    "downloading {version}, {percent}%",
                    &[("version", v), ("percent", &done)],
                );
                format!("{}  ·  {said}", backend::VERSION)
            }
            Notice(UpdateNotice::Ready { version: v, .. }) => format!(
                "{}  ·  {}",
                backend::VERSION,
                if horizon_launcher::update_handoff::installs_on_close() {
                    trf(
                        "{version} installs when you close Horizon",
                        &[("version", v)],
                    )
                } else {
                    trf("{version} available", &[("version", v)])
                }
            ),
            Notice(UpdateNotice::Recovery { error, .. }) => {
                format!(
                    "{}  ·  {}",
                    backend::VERSION,
                    self.launcher_update_help(error)
                )
            }
            Failed(e) => format!(
                "{}  ·  {}",
                backend::VERSION,
                trf("the update failed: {error}", &[("error", e)])
            ),
            Idle(_) => launcher_idle_status(
                self.updates
                    .launcher
                    .as_ref()
                    .map(|r| backend::launcher_version(&r.tag).unwrap_or_default()),
                self.checked.is_some(),
                self.checking_updates,
                self.update_error.is_some(),
            ),
        };
        let launcher_action = update.settings_action().map(|action| {
            let control = match action {
                UpdateAction::Apply => button("update-settings", "Update now", Kind::Secondary, &t),
                UpdateAction::DownloadAgain => {
                    button("download-settings", "Download again", Kind::Secondary, &t)
                }
                UpdateAction::Download | UpdateAction::Fetch => {
                    let version = self
                        .updates
                        .launcher
                        .as_ref()
                        .and_then(|r| backend::launcher_version(&r.tag))
                        .unwrap_or_default();
                    let label = trf("Update to {version}", &[("version", version)]);
                    button("update-launcher", label, Kind::Secondary, &t)
                }
                UpdateAction::Check => button(
                    "check",
                    if self.checking_updates {
                        "Checking…"
                    } else {
                        "Check now"
                    },
                    Kind::Secondary,
                    &t,
                ),
            };
            self.update_button(control, action, cx).into_any_element()
        });
        self.glass_settings(
            glass_settings::Built {
                install: toggle,
                prune,
                show_outdated,
                menu_entry,
                cli_path,
                horizon,
                horizon_action,
                launcher,
                launcher_action,
            },
            cx,
        )
    }

    pub(crate) fn native_mod_named(
        &self,
        mod_id: &str,
        manifest_name: Option<&str>,
    ) -> native_consent::NamedMod {
        if let Some(row) = self
            .instance_mods
            .list
            .iter()
            .find(|r| r.native_id() == Some(mod_id))
        {
            // Only a row the browser tracks (`entry`) may show the registry title as-is: a
            // hand-dropped `.hmod` reusing a registry id has no entry, so its manifest name
            // stays untracked (`Name (id)`) and cannot pass as the registry mod.
            if let Some(entry) = &row.entry {
                if !entry.title.trim().is_empty() {
                    return native_consent::NamedMod::new(mod_id, &entry.title);
                }
            }
            let name = row
                .native
                .as_ref()
                .map(|n| n.display_name())
                .unwrap_or(row.name.as_str());
            return native_consent::NamedMod::untracked(mod_id, name);
        }
        if let Some(name) = manifest_name.map(str::trim).filter(|n| !n.is_empty()) {
            return native_consent::NamedMod::untracked(mod_id, name);
        }
        native_consent::NamedMod::untracked(mod_id, mod_id)
    }

    pub(crate) fn request_native_build_consent(&mut self) {
        let Some(instance) = self.selected_instance() else {
            return;
        };
        let (id, home) = (instance.id.clone(), instance.home.clone());
        if self.refuse_unreadable(&id, &home) {
            return;
        }
        // Name the mods never consented to as they now stand; a build refused for having
        // no permission at all has every enabled mod in that set. None left (a stale call)
        // names them all, as before.
        let unconsented = native_status::unconsented_enabled(&self.settings, &home);
        let mods = native_status::enabled_names(&home)
            .into_iter()
            .filter(|(id, _)| unconsented.is_empty() || unconsented.contains(id))
            .map(|(id, manifest_name)| self.native_mod_named(&id, Some(&manifest_name)))
            .collect();
        self.pending_consent = Some(PendingConsent::build_for(
            mods,
            home.clone(),
            home,
            (id, None, native_mods::BackUp::Ask),
        ));
    }

    /// Cancel and Escape share the transition; neither can execute a pending action.
    pub(crate) fn cancel_native_consent(&mut self) {
        self.play_after_build = None;
        // Release any staged update, leaving the installed selection unchanged.
        let _along = self.native_along.take();
        if let Err(error) = native_consent::resolve(
            &mut self.pending_consent,
            false,
            true,
            &mut self.settings,
            &self.mods.home(),
        ) {
            self.mods.message = Some(Err(error));
        }
        self.consent_error = None;
        self.instance_mods_changed();
    }

    pub(crate) fn native_consent(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        // The mods asked about, when known (a build with none enabled names none).
        let name = self
            .pending_consent
            .as_ref()
            .map(|pending| match pending {
                // The Installed variant carries only (source, id), so its title cannot come
                // from `InstallRequest::display_name` (every other variant carries its
                // Project); it is looked up in the registry entries this sheet can see.
                PendingConsent::Install(crate::mods_page::InstallRequest::Installed(
                    source,
                    id,
                )) => self
                    .mods
                    .installed
                    .iter()
                    .find(|e| e.source == *source && e.project == *id && !e.title.trim().is_empty())
                    .map(|e| e.title.trim().to_owned())
                    .unwrap_or_else(|| pending.name()),
                _ => pending.name(),
            })
            .filter(|name| !name.is_empty());
        let build = matches!(self.pending_consent, Some(PendingConsent::Build(..)));
        // The ordinary buttons participate in Tab and controller navigation.
        // A mouse-only scroll region would hide part of the approved group.
        let pages = match &self.pending_consent {
            Some(PendingConsent::Build(group)) if group.pages() > 1 => {
                let page = group.page;
                let total = group.pages();
                let step = |id: &'static str, label: &'static str, next: Option<usize>| {
                    let button = button(id, label, Kind::Secondary, &t);
                    let Some(index) = next else {
                        return disabled(button);
                    };
                    button.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(PendingConsent::Build(group)) = &mut this.pending_consent {
                            if index < group.pages() {
                                group.page = index;
                                cx.notify();
                            }
                        }
                    }))
                };
                Some(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(step("native-previous", "Previous", page.checked_sub(1)))
                        .child(format!("{} / {total}", page + 1))
                        .child(step(
                            "native-next",
                            "Next",
                            (page + 1 < total).then_some(page + 1),
                        )),
                )
            }
            _ => None,
        };
        let bytes = horizon_launcher::rust_toolchain::host().map(|host| host.download_bytes());
        let size = bytes
            .map(storage::format_bytes)
            .unwrap_or_else(|| tr("Unavailable on this platform").into());
        div().absolute().inset_0().occlude().flex().items_center().justify_center().bg(crate::glass_ui::scrim())
            .child(plate().w(px(520.)).p(px(28.)).bg(t.surface).rounded(px(16.)).shadow_lg().flex().flex_col().gap(px(18.))
                .child(div().size(px(48.)).rounded(px(12.)).bg(t.warn.opacity(0.12)).flex().items_center().justify_center().child(crate::glass_ui::icon("information-circle", 26., t.warn)))
                .child(div().text_size(px(24.)).font_weight(FontWeight::BOLD).child(tr("Allow native mods?")))
                .children(name.map(|name| div().w_full().font_weight(FontWeight::BOLD).child(name)))
                .children(pages)
                .child(tr("These mods are programs that run inside your game. Like any program you install, they can read and change your files. Allow them only if you trust who made them."))
                .children(build.then(|| tr("Registry dependencies are native code. Their build scripts and proc macros run during compilation, before the game starts.")))
                .children(horizon_launcher::rust_toolchain::installed().is_none().then(|| trf("Horizon will first download a compiler ({size}) to build them.", &[("size", &size)])))
                .children(bytes.is_some().then(|| {
                    div().flex().flex_col().gap(px(4.))
                        .child(crate::location_page::data_path(tr("Build data"), &backend::build_dir()))
                        .children(crate::location_page::move_hint())
                }))
                .child(tr("You can take this permission back in Settings > Storage."))
                .children(self.consent_error.clone().map(crate::glass_ui::error_line))
                .children(bytes.is_none().then(|| div().text_color(t.danger).child(tr("Native mods can't be built on this computer, so they can't be allowed here."))))
                .child(div().flex().justify_end().gap(px(12.))
                    .child(button("native-cancel", "Cancel", Kind::Secondary, &t).w(px(120.)).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.cancel_native_consent();
                        cx.notify();
                    })))
                    .child({
                        let allow = button("native-allow", if build { tr("Allow and build") } else { tr("Allow") }, Kind::Primary, &t).w(px(160.));
                        if bytes.is_none() {
                            disabled(allow)
                        } else {
                            allow.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let target = match &this.pending_consent {
                            Some(PendingConsent::Build(build)) => Some(build.request.0.clone()),
                            _ => None,
                        };
                        match native_consent::resolve(&mut this.pending_consent, true, true, &mut this.settings, &this.mods.home()) {
                            Err(error) if this.pending_consent.is_none() => {
                                this.cancel_native_consent();
                                if let Some(id) = target {
                                    this.refuse_native_build(id, error);
                                }
                            }
                            Err(error) => this.consent_error = Some(error),
                            Ok(Some(action)) => { this.consent_error = None; this.storage_revoke_error = None; match action {
                                PendingConsent::Build(build) => this.build_native_allowed(*build),
                                PendingConsent::Toggle(entry) => this.mods_switch(&entry, true),
                                PendingConsent::Install(request) => this.mods_install(request),
                                PendingConsent::Github(found, only) => this.github_install(found, only),
                                PendingConsent::Local(m) => {
                                    this.mods.message = horizon_launcher::browser::java::set_enabled(&this.mods.home(), &m.id, true).err().map(Err);
                                    this.instance_mods_changed();
                                }
                            } }
                            Ok(None) => {},
                        }
                        cx.notify();
                    }))
                        }
                    })
                ))
    }

    /// Settings' game architecture row, where this computer can run either.
    pub(crate) fn game_architecture_row(&self, cx: &mut Context<Self>) -> Div {
        if !backend::can_choose_game_architecture() {
            return div();
        }
        let t = self.theme;
        let picker = segments(
            "game-architecture",
            &[
                (backend::GameArchitecture::Auto, "Automatic"),
                (backend::GameArchitecture::X64, "x64"),
                (backend::GameArchitecture::Arm64, "ARM64"),
            ],
            self.settings.game_architecture,
            &t,
            {
                let this = cx.entity().downgrade();
                move |choice, _, cx| {
                    let _ = this.update(cx, |this, cx| {
                        if this.settings.game_architecture == choice {
                            return;
                        }
                        this.settings.game_architecture = choice;
                        this.save_settings();
                        // The release and update lists contain the selected game's assets.
                        this.releases = Load::Loading;
                        this.updates = backend::Updates::default();
                        this.check_updates(ReleaseCheck::Load);
                        cx.notify();
                    });
                }
            },
        );
        index_row(
            0,
            tr("Game architecture"),
            Some(
                div()
                    .child(tr(
                        "Automatic follows this launcher's architecture. On Windows ARM, choose x64 or ARM64. Releases without ARM64 use the signed x64 build.",
                    ))
                    .into_any_element(),
            ),
            Some(picker.into_any_element()),
            &t,
        )
    }

    /// Settings' Proxy row: the proxy every download and sign-in goes through, kept in
    /// `settings.json` and read back by `proxy.rs` on each request.
    pub(crate) fn proxy_row(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let focused = self.proxy_focused;
        let placeholder = tr("For example http://127.0.0.1:7890");
        let field = div()
            .id("proxy")
            .track_focus(&self.proxy_focus)
            .child(crate::pad_nav::field(&self.proxy_focus))
            .flex()
            .items_center()
            .w(px(300.))
            .h(px(30.))
            .px(px(12.))
            .cut_straight()
            .bg(if focused {
                t.accent.opacity(0.12)
            } else {
                t.well
            })
            .font_family(theme::MONO)
            .text_size(px(12.))
            .cursor_text()
            .child(line_edit::content_in_width(
                &self.proxy_input,
                &t,
                focused,
                placeholder,
            ))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                window.focus(&this.proxy_focus, cx);
                cx.notify();
            }))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                match line_edit::handle(&mut this.proxy_input, ev, cx) {
                    line_edit::Key::Pass => return,
                    line_edit::Key::Escape => window.blur(cx),
                    line_edit::Key::Edited => this.save_proxy(),
                    _ => {}
                }
                cx.stop_propagation();
                cx.notify();
            }));
        let field = line_edit::mouse(field, cx, |this| &mut this.proxy_input);
        // A half-typed address is no reason to complain; one left behind is.
        let detail = match (
            focused,
            horizon_launcher::proxy::refuse(self.proxy_input.text()),
        ) {
            (false, Some(why)) => crate::glass_ui::error_line(why).into_any_element(),
            _ => div()
                .child(tr(
                    "Downloads, sign-ins and updates go through this proxy (http://host:port, \
                     socks5://host:port). Empty means none: HTTPS_PROXY is used instead when the \
                     launcher was started with one.",
                ))
                .into_any_element(),
        };
        glass_ui::setting_row_stacked(
            tr("Proxy"),
            Some(detail),
            glass_ui::wide_field(field, focused).into_any_element(),
        )
    }

    /// Settings' Custom Certificate row: the path to a self-signed cert.
    pub(crate) fn cert_row(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let focused = self.cert_focused;
        let placeholder = tr("Path to certificate (PEM/DER)");
        let field = div()
            .id("cert-path")
            .track_focus(&self.cert_focus)
            .flex()
            .items_center()
            .w(px(300.))
            .h(px(30.))
            .px(px(12.))
            .cut_straight()
            .bg(if focused {
                t.accent.opacity(0.12)
            } else {
                t.well
            })
            .font_family(theme::MONO)
            .text_size(px(12.))
            .cursor_text()
            .child(line_edit::content_in_width(
                &self.cert_input,
                &t,
                focused,
                placeholder,
            ))
            .child(crate::pad_nav::field(&self.cert_focus))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                window.focus(&this.cert_focus, cx);
                cx.notify();
            }))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                match line_edit::handle(&mut this.cert_input, ev, cx) {
                    line_edit::Key::Pass => return,
                    line_edit::Key::Escape => window.blur(cx),
                    line_edit::Key::Edited => this.save_cert(),
                    _ => {}
                }
                cx.stop_propagation();
                cx.notify();
            }));
        let field = line_edit::mouse(field, cx, |this| &mut this.cert_input);
        let detail = match (&self.cert_error, focused) {
            (Some(err), false) => crate::glass_ui::error_line(err.clone()).into_any_element(),
            _ => div()
                .child(tr(
                    "Path to a custom certificate file to trust (e.g. for a local proxy). \
     WARNING: This certificate will be trusted for ALL launcher HTTPS requests, including Microsoft sign-in. \
     Empty means none: SSL_CERT_FILE is used instead when the launcher was started with one.",
                ))
                .into_any_element(),
        };

        glass_ui::setting_row_stacked(
            tr("Custom certificate"),
            Some(detail),
            glass_ui::wide_field(field, focused).into_any_element(),
        )
    }

    /// Keeps the Proxy field in `settings.json`, and tells the parts that build their own agents
    /// (`horizon-port-pack`) which proxy to use.
    pub(crate) fn save_proxy(&mut self) {
        let value = self.proxy_input.text().trim().to_owned();
        self.settings.proxy = (!value.is_empty()).then_some(value);
        self.save_settings();
        horizon_launcher::proxy::announce(
            self.settings.proxy.clone(),
            self.settings.custom_cert_path.clone(),
        );
    }

    /// Keeps the Certificate field in `settings.json` and validates the path.
    pub(crate) fn save_cert(&mut self) {
        let value = self.cert_input.text().trim().to_owned();
        self.cert_error = None;

        if !value.is_empty() {
            if let Err(err) = horizon_launcher::proxy::validate_cert_file(&value) {
                self.cert_error = Some(tr(&err).to_string());
                return;
            }
        }

        self.settings.custom_cert_path = (!value.is_empty()).then_some(value);
        self.save_settings();
        horizon_launcher::proxy::announce(
            self.settings.proxy.clone(),
            self.settings.custom_cert_path.clone(),
        );
    }

    /// Keep a storage change separate from signing in and from adding a shortcut.
    #[cfg(target_os = "linux")]
    pub(crate) fn sign_in_storage(&self, player: &account::Account, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let pending = matches!(self.storage_note, Some((_, None)));
        let action = |id: &'static str, label: &'static str, keep: bool, cx: &mut Context<Self>| {
            let item = button(id, label, Kind::Secondary, &t);
            let uuid = player.uuid.clone();
            if pending || self.auth_busy.contains_key(&uuid) {
                return disabled(item);
            }
            item.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if matches!(this.storage_note, Some((_, None))) {
                    return;
                }
                let Some(generation) = this.begin_auth_job(&uuid) else {
                    return;
                };
                this.storage_note = Some((uuid.clone(), None));
                let (tx, uuid) = (this.tx.clone(), uuid.clone());
                std::thread::spawn(move || {
                    let store = account::store();
                    let message = match store.keep_for_game_mode(&uuid, keep) {
                        Err(error) => error,
                        Ok(()) if keep => tr("Saved for Game Mode.").into(),
                        Ok(()) => tr("Using the default keyring policy.").into(),
                    };
                    // A wallet deletion warning can also mean the file was saved.
                    let status = account::session::status(store, &uuid);
                    let _ = tx.send(Msg::AccountStorage(uuid, generation, message, status));
                });
                cx.notify();
            }))
        };
        let mut row = div().flex().flex_col().gap(px(8.)).py(px(8.))
            .child(text(theme::CAPTION).text_color(t.muted).child(trf(
                "Game Mode may not unlock your keyring. Save {name}’s sign-in to an encrypted file instead? Other apps you run could read it.",
                &[("name", &player.name)])))
            .child(div().flex().flex_wrap().gap(px(4.))
                .child(action("keep-sign-in", "Save for Game Mode", true, cx))
                .child(action("restore-sign-in", "Use keyring", false, cx)));
        if let Some((_, note)) = self
            .storage_note
            .as_ref()
            .filter(|(id, note)| id == &player.uuid || note.is_none())
        {
            row = row.child(
                text(theme::CAPTION)
                    .child(note.clone().unwrap_or_else(|| tr("Saving sign-in…").into())),
            );
        }
        row
    }

    /// Adding a Microsoft account, or signing one in again: what the row is called, what is
    /// happening (the code to enter, a problem), and its buttons.
    pub(crate) fn sign_in_parts(
        &self,
        cx: &mut Context<Self>,
    ) -> (String, Div, Option<AnyElement>) {
        use microsoft::CodeAction;
        let t = self.theme;
        let configured = account::client_id().is_some();
        let busy = matches!(
            self.sign_in_state,
            Some(SignInState::Starting | SignInState::Code(_) | SignInState::Working(_))
        );
        let detail = match &self.sign_in_state {
            _ if !configured => div().child(tr(account::NOT_CONFIGURED)),
            Some(SignInState::Starting) => div().child(tr("Asking Microsoft…")),
            Some(SignInState::Working(phase)) => div().child(tr(phase.label())),
            Some(SignInState::Code(code)) => div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(trf(
                    "Open {link} in your browser and enter this code:",
                    &[("link", &code.verification_uri)],
                ))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            text(theme::HEADING)
                                .font_family(theme::MONO)
                                .text_color(t.ink)
                                .child(code.user_code.clone()),
                        )
                        .child(
                            button("sign-in-copy", "Copy code", Kind::Secondary, &t)
                                .on_click(CodeAction::CopyCode.click(cx)),
                        ),
                )
                .child(microsoft::account_hint())
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(4.))
                        .when(microsoft::has_private_window(), |row| {
                            row.child(
                                button("sign-in-private", "Open in private window", Kind::Secondary, &t)
                                    .on_click(CodeAction::Private.click(cx)),
                            )
                        })
                        .child(
                            button("sign-in-copy-link", "Copy link", Kind::Secondary, &t)
                                .on_click(CodeAction::CopyLink.click(cx)),
                        ),
                ),
            Some(SignInState::Done(Ok(a))) => {
                div().child(trf("Signed in as {name}.", &[("name", &a.name)]))
            }
            Some(SignInState::Done(Err(e))) => crate::glass_ui::error_line(self.sign_in_error(e)),
            None if self.accounts.accounts.is_empty() => div().child(tr(
                "Horizon needs a Microsoft account that owns Minecraft: Java Edition, like other launchers. It also plays online servers with your name and skin.",
            )),
            None => div().child(tr("Add another account.")),
        };
        let detail = if let Some(target) = &self.sign_in_target {
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(trf(
                    "Use the Microsoft account for {name}.",
                    &[("name", &target.name)],
                ))
                .child(detail)
        } else {
            detail
        };
        let detail = match self.keychain.clone() {
            Some(said) if !self.accounts.accounts.is_empty() => div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(detail)
                .child(div().child(said)),
            _ => detail,
        };
        let action = if !configured {
            None
        } else if matches!(self.sign_in_state, Some(SignInState::Code(_))) {
            Some(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(4.))
                    .child(
                        button("sign-in-open", "Open link", Kind::Secondary, &t)
                            .on_click(CodeAction::Open.click(cx)),
                    )
                    .child(
                        button("sign-in-cancel", "Cancel", Kind::Ghost, &t).on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.cancel_sign_in();
                                cx.notify();
                            },
                        )),
                    )
                    .into_any_element(),
            )
        } else if busy {
            Some(
                button("sign-in-cancel-working", "Cancel", Kind::Ghost, &t)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.cancel_sign_in();
                        cx.notify();
                    }))
                    .into_any_element(),
            )
        } else if self.sign_in_needs_restart() {
            Some(
                button("sign-in-restart", "Restart now", Kind::Secondary, &t)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.restart_for_sign_in(cx);
                        cx.notify();
                    }))
                    .into_any_element(),
            )
        } else {
            let target = self.sign_in_target.as_ref().map(|a| a.uuid.clone());
            let targeted = target.is_some();
            // Re-signing one account names it; adding one is Microsoft's own button.
            let sign_in = if targeted {
                button("sign-in", "Sign in again", Kind::Secondary, &t)
            } else {
                microsoft::sign_in_button("sign-in", &t)
            };
            let mut actions = div().flex().gap(px(4.)).child(sign_in.on_click(cx.listener(
                move |this, _: &ClickEvent, _, cx| {
                    if let Some(uuid) = &target {
                        this.re_sign_in(uuid);
                    } else {
                        this.start_sign_in();
                    }
                    cx.notify();
                },
            )));
            if targeted {
                actions = actions.child(
                    button("sign-in-cancel-target", "Cancel", Kind::Ghost, &t).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.cancel_sign_in();
                            cx.notify();
                        }),
                    ),
                );
            }
            Some(actions.into_any_element())
        };
        let title = match &self.sign_in_target {
            Some(target) => trf("Sign in again as {name}", &[("name", &target.name)]),
            None if self.accounts.accounts.is_empty() => tr("Microsoft account").to_owned(),
            None => tr("Another account").to_owned(),
        };
        (title, detail, action)
    }
}

/// The Horizon row's status: an available update wins, then an in-flight
/// check, then the last error, then the last check's outcome.
fn horizon_row_status(
    available: Option<&str>,
    error: Option<&str>,
    checked: bool,
    checking: bool,
) -> String {
    match available {
        Some(version) => trf("{version} available", &[("version", version)]),
        None if checking => tr("Checking…").to_string(),
        None => match error {
            Some(e) => e.to_string(),
            None if checked => tr("Up to date").to_string(),
            None => tr("Checking…").to_string(),
        },
    }
}

/// The launcher row's status while no self-update is running: an available
/// update wins, then an in-flight check, then the last check's outcome.
fn launcher_idle_status(
    available_version: Option<&str>,
    checked: bool,
    checking: bool,
    has_error: bool,
) -> String {
    match available_version {
        Some(version) => format!(
            "{}  ·  {}",
            backend::VERSION,
            trf("{version} available", &[("version", version)])
        ),
        None if checking => format!("{}  ·  {}", backend::VERSION, tr("Checking…")),
        None if checked && !has_error => {
            format!("{}  ·  {}", backend::VERSION, tr("up to date"))
        }
        None => backend::VERSION.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::{horizon_row_status, launcher_idle_status};
    use crate::backend;

    #[test]
    fn an_in_flight_check_says_checking_not_the_last_outcome() {
        // #24102's shape: a check already completed once (checked), a new
        // one is running, and no update was found yet. The tiles must say
        // so instead of repeating the previous "up to date".
        assert_eq!(horizon_row_status(None, None, true, true), "Checking…");
        assert_eq!(
            launcher_idle_status(None, true, true, false),
            format!("{}  ·  Checking…", backend::VERSION)
        );
        // A stale error does not mask the in-flight check either.
        assert_eq!(
            horizon_row_status(None, Some("boom"), true, true),
            "Checking…"
        );
    }

    #[test]
    fn a_finished_check_says_its_outcome() {
        assert_eq!(horizon_row_status(None, None, true, false), "Up to date");
        assert_eq!(horizon_row_status(None, Some("boom"), false, false), "boom");
        assert_eq!(
            launcher_idle_status(Some("v0.2.110"), true, false, false),
            format!("{}  ·  v0.2.110 available", backend::VERSION)
        );
        assert_eq!(
            launcher_idle_status(None, true, false, true),
            backend::VERSION.to_string()
        );
    }
}
