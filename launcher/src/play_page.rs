//! Home's notices (preparing, errors, the crash card) over the page `glass_home.rs` draws.
use super::*;

impl Launcher {
    pub(crate) fn play_page(&mut self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        self.refresh_suggestion();
        let Some(tag) = self.selected().cloned() else {
            // The first version, downloading since an instance was made to play it; or why it
            // could not be, with a way to try again.
            let failed = match (&self.installing, &self.install_error, &self.releases) {
                (Some(_), _, _) => None,
                (None, Some((tag, e)), _) => Some((
                    tr("Couldn't download Horizon.").to_string(),
                    e.clone(),
                    Some(tag.clone()),
                )),
                (None, None, Load::Failed(e)) => Some((
                    tr("Couldn't get the list of Horizon versions.").to_string(),
                    list_error(e, str::to_owned),
                    None,
                )),
                _ => None,
            };
            let waiting = match (&self.installing, &failed) {
                (Some((_, p)), _) => format!("{} {:.0}%", tr("Installing"), p * 100.),
                (None, Some((what, _, _))) => what.clone(),
                (None, None) => tr("No version installed yet.").to_string(),
            };
            let mut actions = div().flex().gap(px(8.));
            if let Some((_, _, tag)) = &failed {
                let tag = tag.clone();
                actions = actions.child(
                    button("retry-first", "Try again", Kind::Primary, &t).on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.install_error = None;
                            let release = match (&tag, &this.releases) {
                                (Some(tag), Load::Ready(list)) => {
                                    list.iter().find(|r| &r.tag == tag).cloned()
                                }
                                _ => None,
                            };
                            match release {
                                Some(release) => this.install(&release),
                                None => this.fetch_releases(),
                            }
                            cx.notify();
                        },
                    )),
                );
            }
            actions = actions.child(
                button("go-versions", "Choose a version", Kind::Secondary, &t).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.open_version_list();
                        cx.notify();
                    }),
                ),
            );
            // A failure is a card: what happened as its title, the plain reason, the actions.
            let middle = match &failed {
                Some((what, why, _)) => div().pt(px(24.)).child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .max_w(px(560.))
                        .p(px(20.))
                        .rounded(px(16.))
                        .bg(t.danger.opacity(0.08))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .child(parts::icon("info-box", 18., t.danger))
                                .child(text(theme::UI).text_color(t.ink).child(what.clone())),
                        )
                        .child(
                            text(theme::CAPTION)
                                .text_color(t.muted)
                                .child(download_error(why)),
                        )
                        .child(actions),
                ),
                None => {
                    let mid = if self.installing.is_none()
                        && self
                            .selected_instance()
                            .is_some_and(|i| i.held.on.is_some())
                    {
                        div()
                    } else {
                        centered(&waiting, &t)
                    };
                    if self.installing.is_some() {
                        crate::glass_ui::tabular(mid)
                    } else {
                        mid
                    }
                    .child(actions)
                }
            };
            return div()
                .flex()
                .flex_col()
                .gap(px(24.))
                .pt(px(28.))
                // A version deleted while the window was open leaves none selected: why, here too.
                .children(self.prepare_notice(cx))
                .children(self.picker_notice(cx))
                .children(self.held_notice(cx))
                // A failed Steam launch can open Home before any version is installed.
                .children(self.client_error.clone().map(|message| {
                    crate::glass_home::play_notice(message, &t).child(glass_home::dismiss_notice(
                        "dismiss-client-error",
                        &t,
                        cx,
                        |this| this.client_error = None,
                    ))
                }))
                .child(middle);
        };
        let version = backend::game_version(&tag);
        let left = self.download_left();
        let steps = self.preparing.then(|| self.steps(&version, left));

        // The sidebar has the instance and Play, and the instance sheet the rest.
        fn any(el: impl IntoElement) -> AnyElement {
            el.into_any_element()
        }
        // A build that failed already says why on its own card: once is enough. Only while
        // that card is up, which is for the instance it built for.
        let on_card = self.selected_instance().is_some_and(|i| {
            self.native_for.as_deref() == Some(i.id.as_str())
                && self.native_state_shown(i, cx).is_some()
        });
        let failed = self
            .client_error
            .clone()
            .filter(|e| !on_card || self.native_error.as_ref() != Some(e));
        let notices = [
            self.prepare_notice(cx).map(any),
            self.held_notice(cx).map(any),
            self.picker_notice(cx).map(any),
            failed.map(|e| {
                any(
                    glass_home::play_notice(e, &t).child(glass_home::dismiss_notice(
                        "dismiss-client-error",
                        &t,
                        cx,
                        |this| this.client_error = None,
                    )),
                )
            }),
            steps.map(any),
            self.glass_build_notice(cx).map(any),
            (self.crash.clone()).map(|crash| any(self.crash_notice(crash, cx))),
            self.api_notice(cx).map(any),
            (self.stale_list.clone()).map(|text| any(notice(text, &t))),
        ];
        self.glass_home(notices.into_iter().flatten().collect(), cx)
    }

    /// The last preparation's error, with what can be done about it: Reinstall a version deleted
    /// while the window was open, or Download from Mojang when the Minecraft folders lack a
    /// library of the game. An instance whose pinned version isn't installed (and isn't
    /// installing) gets the same notice without a press first: it never plays another version.
    pub(super) fn prepare_notice(&self, cx: &mut Context<Self>) -> Option<Div> {
        let t = self.theme;
        let installing = self.installing.as_ref().map(|(tag, _)| tag.as_str());
        let pin = self
            .selected_instance()
            .and_then(|i| i.missing_pin(&self.installed))
            .filter(|pin| Some(*pin) != installing);
        let (error, fix) = crate::launcher_messages::prepare_notice_choice(
            pin,
            self.prepare_error.clone(),
            self.prepare_fix.clone(),
            |pin| {
                let gone = backend::version_gone(&self.version_name(pin));
                let Load::Ready(list) = &self.releases else {
                    return gone;
                };
                if !self
                    .selected_instance()
                    .is_some_and(|i| i.held.on.as_deref() == Some(pin))
                {
                    return gone;
                }
                match list.iter().find(|r| r.tag == pin) {
                    Some(r) if r.asset.is_some() => gone,
                    Some(r) if !r.withdrawn => {
                        format!("{gone} {}", tr("No build for this platform"))
                    }
                    _ => format!("{gone} {}", horizon_launcher::refusals::withdrawn()),
                }
            },
        )?;
        let busy = self.preparing || installing.is_some();
        let action = match fix.filter(|_| !busy) {
            Some(PrepareFix::Reinstall(tag)) => self.release_to_install(&tag).map(|release| {
                button(
                    "prepare-reinstall",
                    trf("Install {name}", &[("name", &self.version_name(&tag))]),
                    Kind::Secondary,
                    &t,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.prepare_error = None;
                    this.prepare_fix = None;
                    this.reinstall(&release);
                    cx.notify();
                }))
            }),
            Some(PrepareFix::Mojang(tag)) => Some(
                button(
                    "prepare-mojang",
                    "Download from Mojang",
                    Kind::Secondary,
                    &t,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.prepare_version(tag.clone(), backend::MinecraftFrom::Mojang);
                    cx.notify();
                })),
            ),
            None => None,
        };
        // A missing pinned version is how things stand, not an error to wave away.
        let dismiss = (pin.is_none()).then(|| {
            glass_home::dismiss_notice("dismiss-prepare-error", &t, cx, |this| {
                this.prepare_error = None;
                this.prepare_fix = None;
            })
        });
        Some(
            glass_home::play_notice(error, &t)
                .children(action.map(|a| div().child(a)))
                .children(dismiss),
        )
    }

    /// The selected instance's graphics API notice (`backend::api_fallback`): the launcher switched
    /// it after a start crash, or (Windows) its settings name DirectX 12 and nothing says who
    /// chose it. It stays until the player answers: "Try Automatic again" writes the earlier
    /// setting back, "Keep" dismisses it for good. Not while a game runs, whose settings it
    /// would write under.
    fn api_notice(&self, cx: &mut Context<Self>) -> Option<Div> {
        use backend::api_fallback::{self, Notice};
        let t = self.theme;
        if self.game_running() || self.starting_client.is_some() {
            return None;
        }
        let instance = self.selected_instance();
        let home = instance.map_or_else(backend::game_home, |i| i.home.clone());
        let cached = self
            .api_notice
            .borrow()
            .as_ref()
            .filter(|(of, _)| *of == home)
            .map(|(_, notice)| notice.clone());
        let found = match cached {
            Some(found) => found,
            None => {
                let found = api_fallback::notice(&home, std::env::consts::OS);
                self.api_notice.replace(Some((home.clone(), found.clone())));
                found
            }
        }?;
        let (words, from, to) = match &found {
            Notice::Switched(switch) => (
                trf(
                    "The game crashed in the graphics driver while starting, so the launcher \
                     switched this instance from {from} to {to}. {to} can be slower on some \
                     graphics cards. You can change this later in the game's graphics options.",
                    &[
                        ("from", tr(api_fallback::label(&switch.from))),
                        ("to", api_fallback::label(&switch.to)),
                    ],
                ),
                api_fallback::label(&switch.from),
                api_fallback::label(&switch.to),
            ),
            Notice::FoundDx12 => (
                tr(
                    "This game is set to DirectX 12. An older launcher version could set this by \
                     itself after a start problem. If you did not choose it, Automatic is usually \
                     faster. You can change this later in the game's graphics options.",
                )
                .to_owned(),
                "Automatic",
                "DirectX 12",
            ),
        };
        let (try_home, keep_home) = (home.clone(), home);
        let try_again = button(
            "api-notice-try",
            trf("Try {api} again", &[("api", tr(from))]),
            Kind::Secondary,
            &t,
        )
        .bg(t.plate)
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.answer_api_notice(&try_home, false);
            cx.notify();
        }));
        let keep = button(
            "api-notice-keep",
            trf("Keep {api}", &[("api", to)]),
            Kind::Secondary,
            &t,
        )
        .bg(t.plate)
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.answer_api_notice(&keep_home, true);
            cx.notify();
        }));
        let actions = div()
            .flex()
            .flex_wrap()
            .gap(px(8.))
            .mt(px(8.))
            .child(try_again)
            .child(keep);
        let body = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(words)
            .child(actions);
        Some(
            plate()
                .flex()
                .gap(px(14.))
                .p(px(24.))
                .text_size(px(theme::UI.px))
                .line_height(px(21.))
                .text_color(t.ink)
                .child(div().flex_none().mt(px(11.)).size(px(6.)).bg(t.danger))
                .child(body),
        )
    }

    /// The player answered the graphics API notice of the game folder `home`: "Keep", or "Try
    /// Automatic again". An answer that could not be written says why and asks again.
    fn answer_api_notice(&mut self, home: &std::path::Path, keep: bool) {
        use backend::api_fallback;
        let answered = if keep {
            api_fallback::keep(home)
        } else {
            api_fallback::try_previous(home).map(|_| ())
        };
        let line = match &answered {
            Ok(()) if keep => format!(
                "Horizon launcher: graphics API notice in {}: kept",
                home.display()
            ),
            Ok(()) => format!(
                "Horizon launcher: graphics API notice in {}: the earlier setting is back",
                home.display()
            ),
            Err(e) => format!("Horizon launcher: graphics API notice not answered: {e}"),
        };
        eprintln!("{line}");
        crate::console_page::keep_line(&mut self.prepare_log, &mut self.log_revision, line);
        self.client_error = answered.err();
        self.api_notice.replace(None);
    }

    /// "Horizon crashed": the report and the logs, and where to report it.
    pub(crate) fn crash_notice(&self, crash: Crash, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let mut actions = div().flex().flex_wrap().gap(px(8.)).mt(px(8.));
        let retry = crash
            .recovery
            .as_ref()
            .zip(self.selected_instance())
            .filter(|(r, i)| r.applies(i));
        if let Some((retry, instance)) = retry {
            let action = |id, label, previous| {
                let retry = retry.clone();
                button(id, label, Kind::Secondary, &t)
                    .bg(t.plate)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if !this.retry_start(retry.clone(), previous) {
                            this.client_error =
                                Some(horizon_launcher::held_update::changed().into());
                        }
                        cx.notify();
                    }))
            };
            let label = if retry.automatic() {
                tr("Retry without the refused mod")
            } else {
                tr("Start without the tried mods")
            };
            actions = actions.child(action("crash-retry", label.to_owned(), false));
            if let Some(old) = retry
                .previous(instance)
                .filter(|tag| self.installed.contains(tag))
            {
                actions = actions.child(action(
                    "crash-previous",
                    trf("Go back to {build}", &[("build", &old)]),
                    true,
                ));
            }
        }
        // The game refused its prepared resources: the fix is one press, never a command.
        if let Some((tag, instance)) = crash.prepare.clone() {
            actions = actions.child(
                button("crash-prepare", "Prepare again", Kind::Primary, &t).on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if !this.prepare_again(tag.clone(), instance.clone()) && this.preparing {
                            this.client_error = Some(
                                tr("Wait for the preparation under way to finish, then press Prepare again.").into(),
                            );
                        }
                        cx.notify();
                    }),
                ),
            );
        }
        let logs = crash.home.join("logs");
        if let Some(report) = crash.report.clone() {
            let open = report.clone();
            let home = crash.home;
            actions = actions
                .child(
                    button("crash-open", "Open report", Kind::Secondary, &t)
                        .bg(t.plate)
                        .on_click(move |_, _, cx| crate::glass_toast::open(cx, &open)),
                )
                .child(
                    button(
                        "crash-copy",
                        if crash.copied {
                            "Copied"
                        } else {
                            "Copy report"
                        },
                        Kind::Secondary,
                        &t,
                    )
                    .bg(t.plate)
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            if let Ok(text) = std::fs::read_to_string(&report) {
                                let text =
                                    crate::telemetry::scrub_crash_report_for_home(&text, &home);
                                copy_to_clipboard(cx, gpui::ClipboardItem::new_string(text));
                                if let Some(c) = &mut this.crash {
                                    c.copied = true;
                                }
                            }
                            cx.notify();
                        },
                    )),
                );
        }
        actions = actions.child(
            button("crash-logs", "Open logs folder", Kind::Secondary, &t)
                .bg(t.plate)
                .on_click(move |_, _, cx| {
                    let dir = logs.clone();
                    let _ = std::fs::create_dir_all(&dir);
                    crate::glass_toast::open(cx, &dir);
                }),
        );
        let discord = self.links.discord.clone();
        if !discord.is_empty() {
            actions = actions.child(
                button("crash-discord", "Report on Discord", Kind::Secondary, &t)
                    .bg(t.plate)
                    .on_click(move |_, _, cx| cx.open_url(&discord)),
            );
        }
        actions = actions.child(
            button("crash-dismiss", "Dismiss", Kind::Ghost, &t).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    this.crash = None;
                    cx.notify();
                },
            )),
        );
        let help =
            horizon_launcher::refusals::crash_help(crash.report.is_some(), crash.leases_refused);
        let mut body = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                text(theme::HEADING)
                    .text_color(t.ink)
                    .child(tr("Horizon crashed")),
            );
        if let Some((retry, _)) = retry.filter(|(r, _)| !r.automatic()) {
            body = body.child(div().text_color(t.warn).child(retry.summary()));
        }
        if !crash.summary.is_empty() {
            body = body.child(div().text_color(t.ink_soft).child(crash.summary));
        }
        if let Some(report) = &crash.report {
            body = body.child(
                text(theme::MICRO)
                    .text_color(t.muted)
                    .truncate()
                    .child(short(report)),
            );
        }
        body = body.child(actions).child(
            text(theme::CAPTION)
                .mt(px(4.))
                .text_color(t.muted)
                .child(help),
        );
        plate()
            .flex()
            .gap(px(14.))
            .p(px(24.))
            .text_size(px(theme::UI.px))
            .line_height(px(21.))
            .text_color(t.ink)
            .child(div().flex_none().mt(px(11.)).size(px(6.)).bg(t.danger))
            .child(body)
    }
}
