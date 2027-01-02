use super::*;

impl Launcher {
    // ----- The page -------------------------------------------------------------------------

    pub(crate) fn servers_page(&mut self, cx: &mut Context<Self>) -> Div {
        if !self.servers.loaded {
            self.servers.list = servers::list();
            self.servers.modes.clear();
            self.servers.loaded = true;
            if self.servers.open.is_none() && self.servers.list.len() == 1 {
                let dir = self.servers.list[0].dir.clone();
                self.open_server(dir);
            }
        }
        self.glass_servers_page(cx)
    }

    pub(super) fn add_server_folder(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Add".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = paths.await {
                if let Some(dir) = paths.pop() {
                    let _ = this.update(cx, |this, cx| {
                        this.add_existing(dir);
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    /// A folder with a server.toml joins the list; a vanilla server folder is set up first (its
    /// server.properties becomes server.toml; its world, lists and EULA stay).
    pub(super) fn add_existing(&mut self, dir: PathBuf) {
        // A copy may have started while the folder picker was open.
        if self.servers.setup_busy() {
            return;
        }
        let name = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Server".into());
        let tag = self.selected().cloned();
        let tx = self.servers.tx.clone();
        self.servers.creating = true;
        self.servers.problem = None;
        std::thread::spawn(move || {
            let result = (|| {
                if servers::program().is_none() {
                    let tag =
                        tag.ok_or_else(|| Problem::plain("Install a Horizon version first."))?;
                    servers::set_up(&tag)?;
                }
                if !dir.join("server.toml").is_file() {
                    servers::run(&dir, &["init", "--yes"])?;
                }
                let entry = Entry {
                    name,
                    dir,
                    host: None,
                };
                servers::add(entry.clone()).map_err(Problem::plain)?;
                Ok(entry)
            })();
            let _ = tx.send(Event::Created(result));
        });
    }

    pub(super) fn players_tab(
        &mut self,
        dir: &Path,
        status: &Status,
        cx: &mut Context<Self>,
    ) -> Div {
        let t = self.theme;
        // The glass look draws no rules between rows, as the mockup.
        let running = status.running();
        let idle = self.servers.busy.is_none();
        let ops = servers::names(dir, "ops.json");
        let whitelist = servers::entries(dir, "whitelist.json");
        let banned = servers::names(dir, "banned-players.json");
        let is_op = |n: &str| ops.iter().any(|o| o.eq_ignore_ascii_case(n));
        let mut tab = div().flex().flex_col().gap(px(28.));
        // The glass look's rows are the mockup's: 28 px heads, the name in 14 px medium, its
        // note in 13 px.
        let head = 28.;
        let person = move |name: String| {
            text(theme::UI)
                .text_color(t.ink)
                .map(|d| d.font_weight(FontWeight::MEDIUM))
                .child(name)
        };
        let person_note = move |note: String| {
            text(theme::CAPTION)
                .text_color(t.muted)
                .map(|d| d.text_size(px(13.)))
                .child(note)
        };

        // Online now.
        let mut online = div().flex().flex_col();
        for (i, p) in status.players.clone().into_iter().enumerate() {
            let op = is_op(&p.name);
            let (n1, n2, n3) = (p.name.clone(), p.name.clone(), p.name.clone());
            let actions = div()
                .flex()
                .gap(px(2.))
                .child(self.small(
                    SharedString::from(format!("online-op-{i}")),
                    if op {
                        "Remove operator"
                    } else {
                        "Make operator"
                    },
                    idle,
                    cx,
                    move |this| {
                        let verb = if op { "deop" } else { "op" };
                        this.server_command("Changing operators", vec![verb.into(), n1.clone()]);
                    },
                ))
                .child(self.small(
                    SharedString::from(format!("online-kick-{i}")),
                    "Kick",
                    running,
                    cx,
                    move |this| this.api_command(format!("kick {n2}")),
                ))
                .child(self.small(
                    SharedString::from(format!("online-ban-{i}")),
                    "Ban",
                    running,
                    cx,
                    move |this| this.api_command(format!("ban {n3}")),
                ));
            let ping = p
                .ping
                .map(|ms| trf("{ms} ms ping", &[("ms", &ms.to_string())]));
            let about = match (op, ping) {
                (true, Some(ping)) => Some(trf("Operator · {ping}", &[("ping", &ping)])),
                (true, None) => Some(tr("Operator").to_string()),
                (false, ping) => ping,
            };
            online = online.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .min_h(px(theme::ROW))
                    .py(px(8.))
                    .map(|d| d.min_h(px(0.)).py(px(5.)))
                    .child(self.head(&p.uuid, head, self.head_radius(head)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .child(person(p.name.clone()))
                            .children(about.map(person_note)),
                    )
                    .child(actions),
            );
        }
        tab = tab.child(
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(self.tab_heading(trf(
                    "Online now ({count})",
                    &[("count", &status.players.len().to_string())],
                )))
                .child(if status.players.is_empty() {
                    text(theme::UI)
                        .text_color(t.muted)
                        .child(if running {
                            tr("Nobody is playing right now.")
                        } else {
                            tr("The server is stopped.")
                        })
                        .into_any_element()
                } else {
                    online.into_any_element()
                }),
        );

        // Who may join.
        let friends_only = self
            .servers
            .shown_bool("server", "whitelist")
            .unwrap_or(true);
        let toggle = switch("friends-only", friends_only, &t).on_click(cx.listener(
            move |this, _: &ClickEvent, _, cx| {
                this.set_setting("server.whitelist", (!friends_only).to_string());
                cx.notify();
            },
        ));
        let add = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(self.field(Field::AddPlayer, tr("A player's name"), 240., cx))
            .child({
                let b = button("player-add", "Let in", Kind::Secondary, &t);
                if idle {
                    b.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.add_player();
                        cx.notify();
                    }))
                } else {
                    disabled(b)
                }
            });
        let mut people: Vec<(String, String)> = whitelist.clone();
        for op in &ops {
            if !people.iter().any(|(n, _)| n.eq_ignore_ascii_case(op)) {
                people.push((op.clone(), String::new()));
            }
        }
        let mut allowed = div().flex().flex_col();
        for (i, (name, uuid)) in people.into_iter().enumerate() {
            let op = is_op(&name);
            let listed = whitelist.iter().any(|(n, _)| n == &name);
            let (n1, n2) = (name.clone(), name.clone());
            let mut actions = div().flex().gap(px(2.)).child(self.small(
                SharedString::from(format!("allowed-op-{i}")),
                if op {
                    "Remove operator"
                } else {
                    "Make operator"
                },
                idle,
                cx,
                move |this| {
                    let verb = if op { "deop" } else { "op" };
                    this.server_command("Changing operators", vec![verb.into(), n1.clone()]);
                },
            ));
            if listed {
                actions = actions.child(self.small(
                    SharedString::from(format!("allowed-remove-{i}")),
                    "Remove",
                    idle,
                    cx,
                    move |this| {
                        this.server_command(
                            "Updating the list",
                            vec!["whitelist".into(), "remove".into(), n2.clone()],
                        );
                    },
                ));
            }
            let face = if uuid.is_empty() {
                div().size(px(head)).flex_none()
            } else {
                self.head(&uuid, head, self.head_radius(head))
            };
            let about = match (op, listed) {
                (true, true) => Some(tr("Operator: can run every command")),
                (true, false) => Some(tr("Operator (not on the list: can join anyway)")),
                _ => None,
            };
            allowed = allowed.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .min_h(px(theme::ROW))
                    .py(px(8.))
                    .map(|d| d.min_h(px(0.)).py(px(5.)))
                    .child(face)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .child(person(name.clone()))
                            .children(about.map(|a| person_note(a.to_string()))),
                    )
                    .child(actions),
            );
        }
        tab = tab.child(
            div()
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(self.tab_heading(tr("Who may join")))
                .child(
                    self.toggle_row(
                        "Friends only",
                        if friends_only {
                            tr("On: only the players below can join.")
                        } else {
                            tr("Off: anyone who has the address can join.")
                        }
                        .into(),
                        toggle,
                    ),
                )
                .child(add)
                .children(self.servers.invalid.and_then(|(f, e)| {
                    (f == Field::AddPlayer).then(|| crate::glass_ui::error_line(tr(e)))
                }))
                .child(allowed),
        );

        // Banned.
        if !banned.is_empty() {
            let mut list = div().flex().flex_col();
            for (i, name) in banned.into_iter().enumerate() {
                let n = name.clone();
                list = list.child(
                    self.list_row(
                        None,
                        name,
                        None,
                        Some(
                            self.small(
                                SharedString::from(format!("unban-{i}")),
                                "Unban",
                                running,
                                cx,
                                move |this| this.api_command(format!("pardon {n}")),
                            )
                            .into_any_element(),
                        ),
                    ),
                );
            }
            tab = tab.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(self.tab_heading(tr("Banned")))
                    .when(!running, |d| {
                        d.child(
                            text(theme::CAPTION)
                                .text_color(t.muted)
                                .child(tr("Start the server to unban someone.")),
                        )
                    })
                    .child(list),
            );
        }
        tab
    }
}
