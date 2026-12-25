//! The Settings page in the glass look: the mockup's `SettingsView`. A list of the sections on
//! the left, and the open one beside it, each a page of its own that scrolls only when it is
//! taller than the window. The rows inside are the mockup's `SettingRow`s
//! ([`glass_ui::flat_rows`]).
//!
//! Not in the mockup, kept in its patterns: the appearance, the Home background, the data and
//! logs folders and the applications menu (About's rows), the AI clients and the hidden developer options. The mockup's About tiles for Horizon and
//! the launcher open Updates here, beside the switches that decide how updates install. The mockup's Native mods switch is the
//! native mods' build profile here: they are always on.

use super::*;
use crate::glass_ui::{self as ui, white};
use horizon_theme::glass::{fill, ink, radius};

/// The index of Updates in [`SECTIONS`], for deep-linking straight to Settings → Updates.
pub(super) const UPDATES_SECTION: usize = 3;
/// The index of Accounts in [`SECTIONS`], for Manage accounts.
pub(super) const ACCOUNTS_SECTION: usize = 2;

/// The list's entries: name and icon. The settings sections, in the mockup's order.
const SECTIONS: [(&str, &str); 10] = [
    ("General", "sliders-horizontal"),
    ("Appearance", "color-picker"),
    ("Accounts", "user"),
    ("Updates", "refresh"),
    ("Game", "game-controller-01"),
    ("Network", "globe-02"),
    ("Storage", "package-01"),
    ("Data & privacy", "view"),
    ("AI", "ai-chat-02"),
    ("About", "information-circle"),
];

/// What the search finds in each section, in [`SECTIONS`]' order: its rows' names and words a
/// player may look for them by. English; a query matches them and their translation.
const INDEX: [&[&str]; 10] = [
    &["Language", "While playing"],
    &[
        "Theme",
        "Accent",
        "Glass",
        "Blur",
        "Performance mode",
        "Motion",
        "Glow",
        "Gradients",
        "Shine on hover",
        "Effects",
        "Home background",
        "Reset the launcher's look",
        "Dark",
        "Light",
    ],
    &[
        "Microsoft account",
        "Sign in with Microsoft",
        "Sign out",
        "Play as",
        "Skin",
    ],
    &[
        "Install new versions automatically",
        "Delete old versions automatically",
        "Show outdated Minecraft versions",
        "Outdated",
        "Check now",
        "Nightly",
    ],
    &[
        "Game architecture",
        "Arguments",
        "Update mods automatically",
        "Memory",
    ],
    &["Proxy", "Custom Certificate"],
    &["Storage", "Disk space", "Cache"],
    &["Data collection", "Telemetry", "Crash reports"],
    &["No AI", "Agents", "MCP"],
    &[
        "Credits",
        "GitHub",
        "Version",
        "Data folder",
        "Logs",
        "Applications menu",
        "Command line",
    ],
];

/// The settings `query` finds: (section, the row's name, or `None` when the section's own name
/// matched). Every word of the query must be in the name, in English or translated.
fn search(query: &str) -> Vec<(usize, Option<&'static str>)> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let finds = |en: &str| {
        let hay = format!("{en} {}", tr(en)).to_lowercase();
        words.iter().all(|w| hay.contains(w.as_str()))
    };
    let mut hits = Vec::new();
    for (i, &(label, _)) in SECTIONS.iter().enumerate() {
        if finds(label) {
            hits.push((i, None));
        }
        hits.extend(INDEX[i].iter().filter(|e| finds(e)).map(|&e| (i, Some(e))));
    }
    hits
}

/// What `settings_page` builds before it knows which look draws it.
pub(super) struct Built {
    pub install: Stateful<Div>,
    pub prune: Stateful<Div>,
    pub show_outdated: Stateful<Div>,
    pub menu_entry: Stateful<Div>,
    pub cli_path: Stateful<Div>,
    pub horizon: String,
    pub horizon_action: Option<AnyElement>,
    pub launcher: String,
    pub launcher_action: Option<AnyElement>,
}

/// A section's card (`hzl-glass rounded-[20px] p-2`).
fn card() -> Div {
    crate::glass::plate(radius::PANEL)
        .flex()
        .flex_col()
        .gap(px(2.))
        .p(px(6.))
}

/// Section `i`'s card, under its heading: the section's icon in the accent and its name.
fn section(i: usize) -> Div {
    let (label, icon) = SECTIONS[i];
    card().child(
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(14.))
            .pt(px(12.))
            .pb(px(4.))
            .child(ui::icon(icon, 18., ui::color(ui::look().accent)))
            .child(
                ui::text(17., FontWeight::SEMIBOLD, ink::FULL)
                    .font_family(horizon_theme::glass::DISPLAY_FONT)
                    .child(tr(label).to_string()),
            ),
    )
}

/// A tile (the mockup's `AboutTile`, `rounded-[14px] bg-white/[0.045] p-5`): its lead, name, a
/// line under it and what it does.
fn tile(lead: AnyElement, title: String, note: String, action: AnyElement) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w(px(140.))
        .rounded(px(radius::LARGE))
        .bg(white(0.045))
        .p(px(20.))
        .child(div().child(lead))
        .child(
            ui::text(15., FontWeight::SEMIBOLD, ink::FULL)
                .mt(px(16.))
                .child(title),
        )
        .child(
            ui::tabular(ui::text(13., FontWeight::NORMAL, 0.6))
                .mt(px(2.))
                .truncate()
                .child(note),
        )
        .child(div().mt(px(16.)).flex().items_start().child(action))
}

fn note(s: &str) -> Option<AnyElement> {
    Some(div().child(tr(s).to_string()).into_any_element())
}

impl Launcher {
    /// Discord and the project's links: one quiet row of buttons.
    fn about_links(&self) -> Div {
        let l = &self.links;
        let links = [
            ("about-discord", tr("Discord"), "discord", &l.discord),
            ("about-roadmap", tr("Roadmap"), "map", &l.roadmap),
            ("about-docs", tr("Documentation"), "book", &l.docs),
            ("about-website", tr("Website"), "globe-02", &l.website),
        ];
        let mut row = div().flex().flex_wrap().gap(px(8.)).p(px(12.));
        for (id, name, icon, url) in links {
            if !url.is_empty() {
                let url = url.clone();
                row = row.child(
                    ui::quiet_icon(id, Some(icon), name, 36., &self.theme)
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                );
            }
        }
        row
    }

    pub(super) fn glass_settings(&mut self, b: Built, cx: &mut Context<Self>) -> Div {
        if crate::glass_storage::count_now(
            self.storage_report.is_some(),
            self.storage_pending,
            self.storage_error.is_some(),
            self.storage_tried == self.storage_visit,
        ) {
            self.refresh_storage(None, false);
        }
        let t = self.theme;
        let sections = ui::flat_rows(|| self.glass_settings_sections(b, cx));
        let query = self.settings_query.text().trim().to_string();
        let searching = !query.is_empty();
        let hits = search(&query);
        // While searching, the list shows what was found, and the page is one it was found on.
        let found = !searching || !hits.is_empty();
        if searching && found && !hits.iter().any(|h| h.0 == self.settings_marked) {
            self.settings_open(hits[0].0);
        }
        let active = self.settings_marked;
        let page = sections.into_iter().nth(active);
        let items: Vec<Stateful<Div>> = if searching {
            hits.iter()
                .enumerate()
                .map(|(k, &(i, row))| {
                    let (label, icon) = SECTIONS[i];
                    let (title, sub) = match row {
                        Some(row) => (tr(row).to_string(), Some(tr(label).to_string())),
                        None => (tr(label).to_string(), None),
                    };
                    nav_item(format!("settings-hit-{k}"), icon, title, sub, false, &t).on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.settings_open(i);
                            cx.notify();
                        }),
                    )
                })
                .collect()
        } else {
            SECTIONS
                .iter()
                .enumerate()
                .map(|(i, &(label, icon))| {
                    let title = tr(label).to_string();
                    nav_item(
                        format!("settings-nav-{i}"),
                        icon,
                        title,
                        None,
                        i == active,
                        &t,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.settings_open(i);
                            cx.notify();
                        },
                    ))
                })
                .collect()
        };
        let field = self.settings_search_field(&query, cx);
        // The list floats beside the cards, with no card of its own.
        let nav = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(220.))
            .gap(px(4.))
            .child(field.mb(px(6.)))
            .when(!found, |d| {
                d.child(
                    ui::text(13., FontWeight::NORMAL, ink::QUIET)
                        .px(px(12.))
                        .py(px(8.))
                        .child(tr("No setting has that name.")),
                )
            })
            .children(items);
        let page = if found {
            page
        } else {
            Some(
                card()
                    .items_center()
                    .gap(px(10.))
                    .py(px(48.))
                    .child(ui::icon("search-01", 28., white(ink::DIM)))
                    .child(ui::text(15., FontWeight::MEDIUM, ink::FULL).child(trf(
                        "Nothing in Settings matches “{query}”",
                        &[("query", &query)],
                    )))
                    .child(
                        ui::text(13., FontWeight::NORMAL, ink::QUIET)
                            .child(tr("Try another word, or clear the search.")),
                    ),
            )
        };
        let pane = crate::pad_nav::viewport_scope(
            div()
                .id("settings-pane")
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_y_scroll()
                .track_scroll(&self.settings_pane)
                .rounded(px(radius::PANEL))
                .flex()
                .flex_col()
                .pb(px(8.))
                .children(page),
        );
        let content = div()
            .flex()
            .items_start()
            .gap(px(12.))
            .flex_1()
            .min_h_0()
            .child(nav)
            .child(pane);
        div()
            .flex()
            .flex_col()
            .w_full()
            .h_full()
            .child(
                // The dialog's head: its name, with room on the right for its close button.
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(64.))
                    .pr(px(48.))
                    .child(
                        ui::text(22., FontWeight::SEMIBOLD, ink::FULL)
                            .font_family(horizon_theme::glass::DISPLAY_FONT)
                            .child(tr("Settings").to_string()),
                    ),
            )
            .child(content)
    }

    /// Escape closes the Settings dialog, back to the page under it.
    pub(super) fn settings_escape(&mut self) -> bool {
        if self.theme.glass && self.page == Page::Settings {
            self.go(self.behind);
            return true;
        }
        false
    }

    /// Settings as a dialog over the page the player was on (the glass look): the list and
    /// pane of [`Self::glass_settings`] on a plate, closed by its ✕, a press outside or Escape.
    /// Settings over the dimmed page, `p` of the way in (0 to 1). `leaving`: it is easing out,
    /// already closed, and takes no presses.
    pub(super) fn settings_dialog(
        &mut self,
        p: f32,
        leaving: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let t = self.theme;
        let body = self.settings_page(cx);
        let close = ui::icon_button(
            "settings-close",
            tr("Close"),
            "cancel-01",
            36.,
            18.,
            radius::CONTROL,
            false,
            &t,
        )
        .tooltip(ui::tip(tr("Close")))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.go(this.behind);
            cx.notify();
        }));
        // The dimming fades in and the page rises into place as Settings opens, and the other
        // way as it closes.
        let shown = p.clamp(0., 1.);
        // The whole window, the content in a centred column.
        let card = div()
            .id("settings-card")
            .occlude()
            .relative()
            .top(px(motion::PAGE_RISE * 2. * (1. - p)))
            .opacity(shown)
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(1120.))
            .h_full()
            .px(px(32.))
            .pb(px(24.))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(body),
            )
            .child(div().absolute().top(px(14.)).right(px(32.)).child(close));
        div()
            .id("settings-dialog")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .justify_center()
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            // The blurred sky covers the page the player was on, then the dimming.
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .bg(self.theme.page)
                    .opacity(shown)
                    .child(ui::scrim_backdrop()),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .bg(ui::scrim().opacity(if ui::light() { 0.3 } else { 0.55 }))
                    .opacity(shown),
            )
            .child(card)
            // Easing out, it is already closed: a cover takes the presses meant for it.
            .when(leaving, |d| {
                d.child(div().absolute().top_0().left_0().size_full().occlude())
            })
    }

    /// Turns the open Settings to a page of [`SECTIONS`], from its top.
    pub(super) fn settings_open(&mut self, section: usize) {
        self.settings_marked = section;
        self.settings_pane.set_offset(gpui::Point::default());
    }

    /// The Game card's switch for registry mods' automatic updates (`horizon::auto`).
    fn mods_auto_update_row(&mut self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let on = self.settings.auto_updates_mods();
        ui::setting_row(
            tr("Update registry mods automatically"),
            Some(
                div()
                    .child(tr(
                        "At start and before you play, content installed from Horizon's registry moves to its newest version for this game. Never inside a modpack. Code mods and updates that would remove blocks or items wait for you.",
                    ))
                    .into_any_element(),
            ),
            Some(
                crate::switch("mods-auto-update", on, &t)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.settings.mods_auto_update = Some(!this.settings.auto_updates_mods());
                        this.save_settings();
                        cx.notify();
                    }))
                    .into_any_element(),
            ),
        )
    }

    /// Updates' two tiles (the mockup's `AboutTile`s): Horizon and its update, the launcher and its
    /// own.
    fn update_tiles(
        &mut self,
        horizon: String,
        horizon_action: Option<AnyElement>,
        launcher: String,
        launcher_action: Option<AnyElement>,
    ) -> Div {
        // Named as the Versions page names it; the exact build is on About.
        let installed = self
            .settings
            .selected
            .as_deref()
            .map(|tag| self.version_name(tag));
        let tone = if self.updates.horizon.is_some() {
            ui::Tone::Accent(ui::look().accent_soft)
        } else if self.checking_updates {
            // An in-flight check outranks a stale error from the last one.
            ui::Tone::Busy
        } else if self.update_error.is_some() {
            ui::Tone::Warn
        } else if self.checked.is_some() {
            ui::Tone::Live
        } else {
            ui::Tone::Busy
        };
        let ink = match tone {
            ui::Tone::Live => ui::live(),
            ui::Tone::Warn => ui::warn(),
            _ => white(0.7),
        };
        let status = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(13.))
            .text_color(ink)
            .child(ui::dot(tone))
            .child(div().min_w_0().truncate().child(horizon));
        let launcher_mark = div()
            .flex()
            .items_center()
            .justify_center()
            .size(px(42.))
            .rounded(px(11.))
            .bg(white(0.08))
            .child(ui::icon("computer", 21., white(0.8)))
            .into_any_element();
        div()
            .flex()
            .gap(px(8.))
            .child(tile(
                self.horizon_mark(42.),
                "Horizon".into(),
                installed.unwrap_or_else(|| tr("Nightly").to_string()),
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(12.))
                    .child(status)
                    .children(horizon_action)
                    .into_any_element(),
            ))
            .child(tile(
                launcher_mark,
                tr("Launcher").to_string(),
                launcher,
                div().children(launcher_action).into_any_element(),
            ))
    }

    /// The cards, one per entry of [`SECTIONS`], in its order.
    fn glass_settings_sections(&mut self, b: Built, cx: &mut Context<Self>) -> Vec<Div> {
        let t = self.theme;
        let n = 0;
        // The pages the sidebar has no row for.
        let page_row = |id: &'static str, name: &'static str, page: Page| {
            let open = button(id, "Open", Kind::Secondary, &t).on_click(cx.listener(
                move |this, _: &ClickEvent, _, cx| {
                    this.go(page);
                    cx.notify();
                },
            ));
            index_row(0, name, None, Some(open.into_any_element()), &t)
        };
        let wardrobe = (self.wardrobe_shown())
            .then(|| page_row("settings-wardrobe", tr("Wardrobe"), Page::Wardrobe));
        let versions = page_row("settings-versions", tr("Versions"), Page::Versions);
        let account = section(ACCOUNTS_SECTION)
            .child(self.glass_account(cx))
            .children(wardrobe);
        let updates = section(3)
            .child(self.update_tiles(b.horizon, b.horizon_action, b.launcher, b.launcher_action))
            .child(versions)
            .child(index_row(
                0,
                tr("Install new versions automatically"),
                note("Your selected version only changes if you were playing the newest one."),
                Some(b.install.into_any_element()),
                &t,
            ))
            .child(index_row(
                0,
                tr("Delete old versions automatically"),
                Some(
                    div()
                        .child(trf(
                            "Keeps the {count} newest, the one in use and the ones your instances use. Deleted versions install again from the Versions page.",
                            &[("count", &self.settings.keep_newest().to_string())],
                        ))
                        .into_any_element(),
                ),
                Some(b.prune.into_any_element()),
                &t,
            ))
            .child(index_row(
                0,
                tr("Show outdated Minecraft versions"),
                Some(
                    div()
                        .child(tr(
                            "Show older Minecraft versions in Versions and Instance Settings. Older versions are unsupported and do not receive security or bug fixes.",
                        ))
                        .into_any_element(),
                ),
                Some(b.show_outdated.into_any_element()),
                &t,
            ));
        // No light or dark to pick: each theme is one look.
        let appearance = section(1)
            .child(self.launcher_theme_row(cx))
            .child(self.glass_accent_row(cx))
            .child(self.look_slider_row(themes_page::LookKnob::Glass, cx))
            .child(self.look_slider_row(themes_page::LookKnob::Blur, cx))
            .child(self.performance_row(cx))
            .child(self.motion_row(cx))
            .children(self.effects_rows(cx))
            .child(self.home_background_row(cx))
            .child(self.reset_look_row(cx));
        let launcher = section(0)
            .child(self.language_row(cx))
            .child(self.while_playing_row(n, cx));
        let network = section(5)
            .child(self.proxy_row(n, cx))
            .child(self.cert_row(n + 1, cx));
        let game = section(4)
            .child(self.game_architecture_row(n, cx))
            .child(self.game_args_row(n + 1, cx))
            .child(self.mods_auto_update_row(cx));
        let ai = section(8)
            .child(self.no_ai_row(n, cx))
            .children(self.agents_section(cx));
        let mono = |s: String| {
            div()
                .font_family(theme::MONO)
                .text_size(px(12.))
                .child(s)
                .into_any_element()
        };
        let about = section(9)
            .child(self.version_row(&t))
            .child(self.location_row(0, cx).mb(px(0.)))
            .child(index_row(
                0,
                tr("Logs"),
                Some(mono(format!(
                    "{}  ·  {}",
                    short(&backend::logs_dir()),
                    tr("crash reports beside it")
                ))),
                Some(
                    button("open-logs", "Open", Kind::Secondary, &t)
                        .on_click(|_, _, cx| {
                            let dir = backend::logs_dir();
                            let _ = std::fs::create_dir_all(&dir);
                            crate::glass_toast::open(cx, &dir);
                        })
                        .into_any_element(),
                ),
                &t,
            ))
            .when(cfg!(target_os = "linux"), |d| {
                d.child(index_row(
                    0,
                    tr("Applications menu"),
                    note(if self.settings.desktop_entry() {
                        "Horizon and its icon are in your desktop's menu."
                    } else {
                        "Not in your desktop's menu."
                    }),
                    Some(b.menu_entry.into_any_element()),
                    &t,
                ))
            })
            .when(cfg!(target_os = "macos"), |d| {
                d.child(index_row(
                    0,
                    tr("Command line"),
                    note(if self.settings.cli_path() {
                        "Horizon sets up the command line tool automatically."
                    } else {
                        "Horizon does not set up the command line tool."
                    }),
                    Some(b.cli_path.into_any_element()),
                    &t,
                ))
            })
            .child(self.about_links());
        vec![
            launcher,
            appearance,
            account,
            updates,
            game,
            network,
            section(6).child(self.glass_storage(cx)),
            section(7).child(self.collection_section(cx)),
            ai,
            about,
        ]
    }

    /// About's version line, with a button that copies it (for a bug report).
    fn version_row(&self, t: &Theme) -> Div {
        let nightly = tr("Nightly").to_string();
        let line = trf(
            "Launcher {launcher}, game {game}",
            &[
                ("launcher", backend::VERSION),
                (
                    "game",
                    self.selected().map_or(nightly.as_str(), String::as_str),
                ),
            ],
        )
        .to_string();
        let copied = line.clone();
        index_row(
            0,
            tr("Version"),
            Some(div().child(line).into_any_element()),
            Some(
                button("copy-version", "Copy", Kind::Secondary, t)
                    .on_click(move |_, _, cx| {
                        copy_to_clipboard(cx, gpui::ClipboardItem::new_string(copied.clone()))
                    })
                    .into_any_element(),
            ),
            t,
        )
    }
}

/// An entry of the settings list: a section, or while searching a setting found (its section
/// under it). A soft fill marks the open one.
pub(super) fn nav_item(
    id: String,
    icon: &'static str,
    title: String,
    sub: Option<String>,
    on: bool,
    t: &Theme,
) -> Stateful<Div> {
    let id = SharedString::from(id);
    let soft = ui::look().accent_soft;
    let d = div()
        .id(id.clone())
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(12.))
        .min_h(px(40.))
        .py(px(if sub.is_some() { 6. } else { 0. }))
        .px(px(12.))
        .rounded(px(radius::ROW))
        .cursor_pointer()
        .font_family(horizon_theme::glass::FONT)
        .text_size(px(14.))
        .active(|s| s.bg(white(0.1)));
    let d = if on {
        d.bg(white(0.08))
            .font_weight(FontWeight::MEDIUM)
            .text_color(white(ink::FULL))
    } else {
        d.text_color(white(0.7))
            .hover(|s| s.text_color(white(ink::FULL)))
            .child(ui::hover_edge(&id, radius::ROW, 0.06))
    };
    let d = d
        .child(
            ui::icon(icon, 17., if on { ui::color(soft) } else { white(0.65) })
                .relative()
                .flex_none(),
        )
        .child(
            div()
                .relative()
                .flex()
                .flex_col()
                .min_w_0()
                .child(div().truncate().child(title))
                .children(sub.map(|s| {
                    ui::text(12., FontWeight::NORMAL, ink::QUIET)
                        .truncate()
                        .child(s)
                })),
        );
    keyboard(track_hover(d, id), t)
}

impl Launcher {
    /// The search over the settings list: what it holds filters the list and the pane. Escape
    /// clears it, then leaves it.
    fn settings_search_field(&mut self, query: &str, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let focused = self.settings_query_focused;
        let soft = ui::look().accent_soft;
        let field = div()
            .id("settings-search")
            .track_focus(&self.settings_query_focus)
            .child(crate::pad_nav::field(&self.settings_query_focus))
            .relative()
            .flex()
            .items_center()
            .gap(px(10.))
            .w_full()
            .h(px(ui::CONTROL_HEIGHT))
            .pl(px(12.))
            .pr(px(6.))
            .cut_straight()
            .rounded(px(radius::CONTROL))
            .bg(white(if focused {
                fill::FIELD_FOCUS
            } else {
                fill::FIELD
            }))
            .child(ui::back_edge(radius::CONTROL, 0.))
            .cursor_text()
            .font_family(horizon_theme::glass::FONT)
            .text_size(px(14.))
            .child(ui::icon(
                "search-01",
                16.,
                if focused {
                    ui::color(soft)
                } else {
                    white(ink::QUIET)
                },
            ))
            .child(div().flex_1().min_w_0().child(line_edit::content_with(
                &self.settings_query,
                &t,
                focused,
                false,
                false,
                tr("Search settings").into(),
            )))
            .when(!query.is_empty(), |d| {
                d.child(
                    ui::icon_button(
                        "settings-search-clear",
                        tr("Clear the search"),
                        "cancel-01",
                        26.,
                        14.,
                        8.,
                        false,
                        &t,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.settings_query.set(String::new());
                        cx.stop_propagation();
                        cx.notify();
                    })),
                )
            })
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                window.focus(&this.settings_query_focus, cx);
                cx.notify();
            }))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                match line_edit::handle(&mut this.settings_query, ev, cx) {
                    line_edit::Key::Pass => return,
                    line_edit::Key::Escape => {
                        if this.settings_query.text().is_empty() {
                            window.blur(cx);
                        } else {
                            this.settings_query.set(String::new());
                        }
                    }
                    line_edit::Key::Edited => this.settings_pane.set_offset(gpui::Point::default()),
                    _ => {}
                }
                cx.stop_propagation();
                cx.notify();
            }));
        let field = crate::a11y::text_input(
            "settings-search",
            field,
            tr("Search settings"),
            self.settings_query.text().to_string(),
        );
        line_edit::mouse(field, cx, |this| &mut this.settings_query)
    }
}

#[cfg(test)]
mod search_tests {
    use super::{search, SECTIONS};

    #[test]
    fn section_constants_match_their_entries() {
        assert_eq!(SECTIONS[super::UPDATES_SECTION].0, "Updates");
        assert_eq!(SECTIONS[super::ACCOUNTS_SECTION].0, "Accounts");
    }

    #[test]
    fn search_finds_rows_and_sections_by_every_word() {
        let look = SECTIONS.iter().position(|s| s.0 == "Appearance").unwrap();
        assert!(search("blur").contains(&(look, Some("Blur"))));
        assert!(search("APPEAR").contains(&(look, None)));
        assert!(search("old delete")
            .iter()
            .any(|h| h.1 == Some("Delete old versions automatically")));
        assert!(search("zzzz nothing").is_empty());
        assert!(search("   ").is_empty());
    }
}
