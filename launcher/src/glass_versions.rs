//! The parts of the release list (`glass_instance_versions.rs`): a card per release headed by its
//! commit, when it came out, which instances play it, Install or a bin, and what changed in it.

use super::*;
use crate::glass_home_tabs::PatchNotes;
use crate::glass_ui::{self as ui, Tone};
use horizon_theme::glass::{ink, radius};

/// Changes a release's notes show before "Show all".
const NOTES_SHOWN: usize = 12;

/// A release's day as the mockup writes it ("Nov 1"), with its time in UTC when known.
pub(super) fn published(date: &str, time: &str) -> String {
    let day = horizon_launcher::nightly::day(date);
    if time.is_empty() {
        day
    } else {
        trf("{day}, {time} UTC", &[("day", &day), ("time", time)])
    }
}

/// A version's state beside its name: a dot and a word, 13 px at 70 % (`Latest`).
fn badge(tone: Tone, label: &str) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .child(ui::dot(tone))
        .child(ui::text(13., FontWeight::NORMAL, ink::BODY).child(tr(label).to_string()))
}

/// Compact high-contrast warning tag for an individual outdated build row or Home version chip.
pub(super) fn outdated_tag() -> Div {
    let warn = ui::warn();
    let danger = ui::danger();
    div()
        .flex()
        .flex_none()
        .items_center()
        .px(px(8.))
        .py(px(2.))
        .rounded_full()
        .bg(danger.opacity(0.24))
        .border_1()
        .border_color(warn.opacity(0.85))
        .child(
            ui::text(11.5, FontWeight::BOLD, ink::FULL)
                .text_color(warn)
                .child(tr("Outdated")),
        )
}

/// Shared warning text for any outdated Minecraft version banner or callout.
pub(super) fn outdated_warning_text(minecraft: &str) -> String {
    trf(
        "Minecraft {version} is outdated and no longer supported. It does not receive security or bug fixes, and worlds from newer versions may not open.",
        &[("version", minecraft)],
    )
}

/// Unmistakable warning banner shown inside outdated Minecraft version groups and Instance Settings.
pub(super) fn outdated_banner(minecraft: &str) -> Div {
    let warn = ui::warn();
    let danger = ui::danger();
    div()
        .flex()
        .items_start()
        .gap(px(12.))
        .px(px(14.))
        .py(px(12.))
        .rounded(px(radius::ROW))
        .bg(danger.opacity(0.14))
        .border_1()
        .border_color(warn.opacity(0.65))
        .child(ui::icon("information-circle", 18., warn).mt(px(1.)))
        .child(
            ui::text(13., FontWeight::MEDIUM, ink::FULL)
                .flex_1()
                .min_w_0()
                .line_height(px(19.))
                .text_color(warn)
                .child(outdated_warning_text(minecraft)),
        )
}

/// The compact title and commit line for a published Nightly.
///
/// A Nightly's short commit; empty for any other version.
fn commit_of(tag: &str) -> String {
    horizon_launcher::nightly::label(tag)
        .and_then(|label| {
            label
                .split_once(" · ")
                .map(|(_, commit)| commit.chars().take(7).collect())
        })
        .unwrap_or_default()
}

/// A Nightly's card: its commit, which tells two apart, over when it came out.
fn nightly_card_text(release: &Release) -> Option<(String, String)> {
    release.nightly.as_ref()?;
    let commit = commit_of(&release.tag);
    let out = published(&release.date, &release.time);
    Some(match commit.is_empty() {
        true => (trf("{date} update", &[("date", &out)]), String::new()),
        false => (commit, out),
    })
}

/// A release card's title and line.
pub(super) fn release_card_text(release: &Release) -> (String, String) {
    nightly_card_text(release).unwrap_or_else(|| {
        let title = release
            .name
            .split_once(": ")
            .map(|(_, rest)| rest.to_string())
            .unwrap_or_else(|| release.name.clone());
        let title = if title.is_empty() {
            release.tag.clone()
        } else {
            title
        };
        (title, published(&release.date, &release.time))
    })
}

/// Flags controlling badges on a glass version card.
/// Flags controlling badges on a glass version card.
#[derive(Clone, Copy, Default)]
pub(super) struct CardBadges {
    pub(super) latest: bool,
    pub(super) outdated: bool,
}

impl Launcher {
    /// Version `tag` as the Versions page titles it ("Nov 11 update", with its time when another
    /// update came out the same day, [`horizon_launcher::nightly::same_day_time`]), for any screen
    /// that names it; the tag itself otherwise.
    pub(crate) fn version_name(&self, tag: &str) -> String {
        match horizon_launcher::nightly::published(tag) {
            Some((date, time)) => trf(
                "{date} update",
                &[("date", &published(&date, &time.unwrap_or_default()))],
            ),
            None => tag.to_owned(),
        }
    }

    /// The names of the Horizon instances that play `tag`.
    pub(crate) fn instances_using(&self, tag: &str) -> Vec<&str> {
        self.instances
            .list
            .iter()
            .filter(|i| self.version_of(i).map(String::as_str) == Some(tag))
            .map(|i| i.name.as_str())
            .collect()
    }

    /// Refresh and Import a game build, over a list of versions.
    pub(super) fn version_list_tools(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let import: AnyElement = if self.importing_build {
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .w(px(180.))
                .child(progress_bar(None, &t))
                .child(ui::text(13., FontWeight::NORMAL, ink::QUIET).child(tr("Importing…")))
                .into_any_element()
        } else {
            ui::quiet("import-build", tr("Import a game build…"), 36., &t)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.import_build(cx)))
                .into_any_element()
        };
        // Asks the bases for the list now, instead of at the next half-hourly check: a Nightly
        // published minutes after the last one shows (and installs, with the switch on) at once.
        let refresh = ui::quiet_icon(
            "versions-refresh",
            Some("refresh"),
            if self.checking_updates {
                tr("Checking…")
            } else {
                tr("Refresh")
            },
            36.,
            &t,
        )
        .map(|b| {
            if self.checking_updates {
                // Dimmed and inert, as the other busy buttons (glass_servers.rs, glass_mods.rs).
                b.opacity(0.4).cursor_default()
            } else {
                b.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.check_updates(ReleaseCheck::Refresh);
                    this.fetch_release_notes();
                    cx.notify();
                }))
            }
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .child(refresh)
            .child(import)
    }

    /// What stands in for the release list while it loads, failed or came back empty.
    pub(super) fn releases_state(&self, cx: &mut Context<Self>) -> Option<Div> {
        let t = self.theme;
        let retry = |cx: &mut Context<Self>| {
            div()
                .flex()
                .child(
                    button("retry", "Try again", Kind::Secondary, &t).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            this.fetch_releases();
                            cx.notify();
                        },
                    )),
                )
        };
        // Readable on any sky.
        let card = |text_: String| {
            crate::glass::plate(radius::PANEL)
                .flex()
                .flex_col()
                .items_start()
                .gap(px(12.))
                .p(px(20.))
                .child(ui::text(14., FontWeight::NORMAL, ink::NOTE).child(text_))
        };
        match &self.releases {
            Load::Loading => Some(card(tr("Loading versions…").into())),
            Load::Failed(e) => {
                let said = list_error(e, |why| {
                    trf(
                        "Couldn't load Horizon's versions. {error}",
                        &[("error", why)],
                    )
                });
                Some(notice(said, &t).child(retry(cx)))
            }
            Load::Ready(r) if r.is_empty() => {
                Some(card(tr("Horizon's version list came back empty.").into()).child(retry(cx)))
            }
            Load::Ready(_) => None,
        }
    }

    /// One version's card: its name (Latest on the first, Outdated on earlier Minecraft versions,
    /// In use on the one in use), `line` with who plays it, and `right`.
    pub(super) fn glass_version_card(
        &self,
        tag: &str,
        title: String,
        line: &mut String,
        badges: CardBadges,
        on_disk: &dyn Fn(&String) -> Option<u64>,
        right: AnyElement,
    ) -> Div {
        let t = self.theme;
        let look = ui::look();
        let installed = self.installed.iter().any(|v| v == tag);
        let in_use = self.selected().map(String::as_str) == Some(tag);
        let players = self.instances_using(tag);
        let mut add = |part: String| {
            if !line.is_empty() {
                line.push_str(" · ");
            }
            line.push_str(&part);
        };
        if !players.is_empty() {
            // Two names read at a glance; more become a count, so the line stays one line.
            add(match players.as_slice() {
                [first, _, _, ..] => trf(
                    "Used by {name} and {count} other instances",
                    &[("name", first), ("count", &(players.len() - 1).to_string())],
                ),
                _ => trf("Used by {names}", &[("names", &players.join(", "))]),
            });
        } else if installed {
            // The Installed badge says it is here; the line says nothing plays it yet.
            add(tr("No instance plays it").to_string());
        }
        if let Some(n) = on_disk(&tag.to_string()) {
            add(trf("{size} on disk", &[("size", &megabytes(n))]));
        }
        let error = self
            .install_error
            .as_ref()
            .filter(|(e, _)| e == tag)
            .map(|(_, e)| download_error(e));
        crate::glass::plate(radius::PANEL)
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(20.))
            .when(badges.outdated, |d| {
                d.border_1().border_color(ui::warn().opacity(0.35))
            })
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(10.))
                                    .child(
                                        ui::text(16., FontWeight::SEMIBOLD, ink::FULL)
                                            .line_height(px(24.))
                                            .truncate()
                                            .child(title),
                                    )
                                    .when(badges.latest, |d| {
                                        d.child(badge(Tone::Accent(look.accent_soft), "Latest"))
                                    })
                                    .when(badges.outdated, |d| d.child(outdated_tag()))
                                    .when(in_use, |d| d.child(badge(Tone::Live, "In use")))
                                    .when(installed && !in_use, |d| {
                                        d.child(badge(Tone::Off, "Installed"))
                                    }),
                            )
                            // No empty line under a title that already says it all.
                            .children((!line.is_empty()).then(|| {
                                let commit = commit_of(tag);
                                ui::text(13., FontWeight::NORMAL, 0.6)
                                    .id(SharedString::from(format!("version-line-{tag}")))
                                    .line_height(px(19.5))
                                    .truncate()
                                    .when(!commit.is_empty(), |d| {
                                        d.tooltip(ui::tip(trf(
                                            "Build {commit}",
                                            &[("commit", &commit)],
                                        )))
                                    })
                                    .child(line.clone())
                            })),
                    )
                    .child(div().relative().flex().flex_none().child(right)),
            )
            .children(error.map(|e| notice(e, &t)))
    }

    /// What a release's card offers on its right: its install's progress, Install, or Use and
    /// the bin once installed.
    pub(super) fn glass_release_action(
        &self,
        release: &Release,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.theme;
        let tag = release.tag.clone();
        if let Some((_, p)) = self.installing.as_ref().filter(|(t, _)| *t == tag) {
            return self
                .glass_progress(Some(*p), tr("Installing"))
                .into_any_element();
        }
        if self.removing.contains(&tag) {
            return self
                .glass_progress(None, tr("Removing…"))
                .into_any_element();
        }
        if self.installed.contains(&tag) {
            if backend::needs_game_architecture_install(&tag, release) {
                let b = ui::quiet(
                    SharedString::from(format!("install-selected-architecture-{tag}")),
                    tr("Install selected build"),
                    36.,
                    &t,
                );
                if self.installing.is_some() {
                    return b.opacity(0.4).cursor_default().into_any_element();
                }
                let release = release.clone();
                return b
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.install(&release);
                        cx.notify();
                    }))
                    .into_any_element();
            }
            return self.glass_version_actions(&tag, cx).into_any_element();
        }
        if release.asset.is_none() {
            let (line, download) = horizon_launcher::refusals::no_build_card(release.withdrawn);
            let line = ui::text(13., FontWeight::NORMAL, ink::QUIET).child(line);
            return match download {
                Some(url) => line
                    .id(SharedString::from(format!("no-build-{tag}")))
                    .cursor_pointer()
                    .on_click(move |_: &ClickEvent, _, cx| cx.open_url(&url))
                    .into_any_element(),
                None => line.into_any_element(),
            };
        }
        // After a failed attempt the card says to try again: the button says so too.
        let failed = self.install_error.as_ref().is_some_and(|(t, _)| *t == tag);
        let b = ui::quiet(
            SharedString::from(format!("install-{tag}")),
            if failed {
                tr("Try again")
            } else {
                tr("Install")
            },
            36.,
            &t,
        );
        if self.installing.is_some() {
            b.opacity(0.4).cursor_default().into_any_element()
        } else {
            let release = release.clone();
            b.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.install(&release);
                cx.notify();
            }))
            .into_any_element()
        }
    }

    /// A bar with its word, 180 px: an install's progress, or a removal's.
    fn glass_progress(&self, fraction: Option<f32>, label: &str) -> Div {
        let t = self.theme;
        let word = match fraction {
            Some(p) => format!("{:.0}%", p * 100.),
            None => label.to_string(),
        };
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .w(px(180.))
            .child(progress_bar(fraction.map(|_| self.bar), &t))
            .child(
                ui::tabular(ui::text(13., FontWeight::NORMAL, ink::QUIET))
                    .flex_none()
                    .child(word),
            )
    }

    /// An installed version's bin, which asks again before it removes.
    fn glass_version_actions(&self, tag: &str, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let confirming = self.confirm_remove.as_deref() == Some(tag);
        let (t2, t3) = (tag.to_string(), tag.to_string());
        let d = div().flex().items_center().gap(px(8.));
        if confirming {
            return d
                .child(
                    button(format!("remove-cancel-{tag}"), "Cancel", Kind::Ghost, &t).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.confirm_remove = None;
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    ui::quiet(
                        SharedString::from(format!("remove-{tag}")),
                        tr("Remove for good"),
                        36.,
                        &t,
                    )
                    .text_color(ui::danger())
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.remove(&t2);
                            cx.notify();
                        },
                    )),
                );
        }
        let bin = ui::icon_button(
            SharedString::from(format!("bin-{tag}")),
            trf("Delete {name}", &[("name", tag)]),
            "delete-02",
            36.,
            17.,
            radius::CONTROL,
            false,
            &t,
        );
        let users = self.instances_using(tag);
        d.child(if users.is_empty() {
            bin.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.confirm_remove = Some(t3.clone());
                cx.notify();
            }))
        } else {
            disabled(bin).tooltip(ui::tip(trf(
                if users.len() > 1 {
                    "In use by {names}. Pick another version for them first."
                } else {
                    "In use by {names}. Pick another version for it first."
                },
                &[(
                    "names",
                    &match users.as_slice() {
                        [first, _, _, ..] => trf(
                            "{name} and {count} other instances",
                            &[("name", first), ("count", &(users.len() - 1).to_string())],
                        ),
                        _ => users.join(", "),
                    },
                )],
            )))
        })
    }

    /// The installed builds of one kind, as cards under a small heading.
    pub(super) fn glass_local_builds(
        &self,
        title: &str,
        is: &dyn Fn(&str) -> bool,
        notice_: Option<&str>,
        on_disk: &dyn Fn(&String) -> Option<u64>,
        pick: &dyn Fn(&str, &mut Context<Self>) -> Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let tags: Vec<String> = self
            .installed
            .iter()
            .chain(&self.removing)
            .filter(|v| is(v))
            .cloned()
            .collect();
        (!tags.is_empty()).then(|| {
            let mut d = div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .mt(px(8.))
                .child(ui::card_heading(title.to_string()))
                .children(notice_.map(|n| notice(n.to_string(), &self.theme)));
            for tag in tags {
                let mut line = Vec::new();
                if let Some(about) = native_mods::about(&tag) {
                    line.push(trf(
                        "Built on {base}",
                        &[("base", &self.version_label(&about.base))],
                    ));
                    // The build's own name stays in the details, for reports.
                    line.push(tag.clone());
                }
                if let Some(about) = build_import::about(&tag) {
                    let base = horizon_launcher::nightly::label(&about.base).unwrap_or(about.base);
                    line.push(trf("Game files from {base}", &[("base", &base)]));
                    line.push(about.file);
                }
                let mut line = line.join(" · ");
                let right = if self.removing.contains(&tag) {
                    self.glass_progress(None, tr("Removing…"))
                        .into_any_element()
                } else {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(self.glass_version_actions(&tag, cx))
                        .child(pick(&tag, cx))
                        .into_any_element()
                };
                let title = if native_mods::is_native(&tag) {
                    self.version_label(&tag)
                } else {
                    horizon_launcher::nightly::label(&tag)
                        .or_else(|| build_import::label(&tag))
                        .unwrap_or_else(|| tag.trim_start_matches('v').to_string())
                };
                d = d.child(self.glass_version_card(
                    &tag,
                    title,
                    &mut line,
                    CardBadges::default(),
                    on_disk,
                    right,
                ));
            }
            d
        })
    }
}

impl Launcher {
    /// A card's "What's new" toggle and, opened, its notes by section. None without notes.
    pub(super) fn glass_whats_new(
        &self,
        release: &Release,
        newest: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let notes = crate::glass_home_tabs::patch_notes(&release.body)?;
        let open = match &self.whats_new_open {
            Some(set) => set.contains(&release.tag),
            None => newest,
        };
        let tag = release.tag.clone();
        let turn = ui::icon("arrow-down-01", 16., ui::white(ink::NOTE)).with_transformation(
            gpui::Transformation::rotate(gpui::radians(if open {
                std::f32::consts::PI
            } else {
                0.
            })),
        );
        let toggle = div()
            .id(SharedString::from(format!("whats-new-{tag}")))
            .flex()
            .items_center()
            .gap(px(8.))
            .cursor_pointer()
            .child(ui::text(14., FontWeight::MEDIUM, ink::BODY).child(tr("What's new")))
            .child(turn)
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                let was_newest = matches!(&this.releases, Load::Ready(l) if l.first().is_some_and(|r| r.tag == tag));
                let set = this.whats_new_open.get_or_insert_with(|| {
                    if was_newest { std::iter::once(tag.clone()).collect() } else { Default::default() }
                });
                if !set.remove(&tag) {
                    set.insert(tag.clone());
                }
                cx.notify();
            }));
        let toggle = keyboard(toggle, &self.theme);
        let bullets = |items: Vec<String>| {
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .children(items.into_iter().map(|item| {
                    div()
                        .flex()
                        .gap(px(10.))
                        .child(
                            div()
                                .flex_none()
                                .mt(px(9.))
                                .size(px(5.))
                                .rounded_full()
                                .bg(ui::white(0.4)),
                        )
                        .child(
                            ui::text(14., FontWeight::NORMAL, ink::STRONG)
                                .line_height(px(21.))
                                .min_w_0()
                                .child(item),
                        )
                }))
        };
        let list = open.then(|| {
            let column = div().flex().flex_col().gap(px(14.)).max_w(px(640.));
            match notes {
                PatchNotes::ForPlayers(items) => column.child(bullets(items)),
                PatchNotes::Technical(sections) => {
                    let count: usize = sections.iter().map(|(_, items)| items.len()).sum();
                    let all = self.all_notes.contains(&release.tag);
                    let all_tag = release.tag.clone();
                    // A day's list runs to hundreds of lines: the first ones, then all on request.
                    let mut left = if all { count } else { NOTES_SHOWN };
                    let shown = sections.into_iter().filter_map(|(section, mut items)| {
                        items.truncate(left);
                        left -= items.len();
                        (!items.is_empty()).then(|| {
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .child(ui::text(13., FontWeight::MEDIUM, ink::QUIET).child(section))
                                .child(bullets(items))
                        })
                    });
                    column
                        .children(shown)
                        .children((!all && count > NOTES_SHOWN).then(|| {
                            let more = ui::link(
                                SharedString::from(format!("all-notes-{all_tag}")),
                                trf("Show all {count} changes", &[("count", &count.to_string())]),
                                &self.theme,
                            )
                            .on_click(cx.listener(
                                move |this, _: &ClickEvent, _, cx| {
                                    this.all_notes.insert(all_tag.clone());
                                    cx.notify();
                                },
                            ));
                            div().flex().child(more)
                        }))
                }
            }
        });
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(toggle)
                .children(list),
        )
    }
}

#[cfg(test)]
mod tests;
