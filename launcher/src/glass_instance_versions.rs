//! The instance's Version section for Horizon (`glass_instance.rs`, `glass_sheet.rs`): the one
//! list of releases and their notes. Horizon ships Nightlies only, so the choice
//! is to follow each new one or to keep a build.
use super::*;
use crate::glass_ui::{self as ui, white};
use horizon_theme::glass::{ink, radius};

/// Releases listed before "Show older versions": in the settings sheet, and in the smaller dialog
/// that makes an instance.
const SHOWN_IN_SHEET: usize = 15;
const SHOWN_IN_DIALOG: usize = 3;

/// The builds to list, newest first: all of `all` but those of an earlier Minecraft version,
/// which show only when opted in, installed, or the instance's own.
fn listed_builds<'a>(
    all: Vec<String>,
    current: Option<&str>,
    show_outdated: bool,
    installed: &[String],
    pin: Option<&str>,
    minecraft_of: impl Fn(&str) -> Option<&'a str>,
) -> Vec<String> {
    let mut out: Vec<String> = all
        .into_iter()
        .filter(|tag| {
            show_outdated
                || pin == Some(tag.as_str())
                || installed.contains(tag)
                || minecraft_of(tag).is_none_or(|mc| Some(mc) == current || current.is_none())
        })
        .collect();
    if let Some(pin) = pin.filter(|p| !out.iter().any(|t| t == p)) {
        out.push(pin.to_owned());
    }
    out
}

/// Gives each Nightly in the signed list what that list leaves out, from GitHub's releases: its
/// notes and when it came out. GitHub's tags move on (`nightly`), so they are matched by the
/// title its notes open with.
pub(super) fn add_notes(releases: &mut [Release], notes: &[Release]) {
    use horizon_launcher::nightly::{commit_of, date_of};
    for release in releases {
        let (Some(date), Some(commit)) = (date_of(&release.tag), commit_of(&release.tag)) else {
            continue;
        };
        let title = format!("Nightly {date} · {commit}");
        if let Some(note) = notes.iter().find(|n| n.body.contains(&title)) {
            release.body.clone_from(&note.body);
            release.date.clone_from(&note.date);
            release.time.clone_from(&note.time);
        }
    }
}

/// A card's edge: the accent's on the one taken, else a faint one, which sets it off from the
/// sheet's own plate.
fn edge(card: Div, on: bool) -> Div {
    card.border_1()
        .border_color(if on { ui::accent() } else { white(0.1) })
}

/// The mark a choice carries: a button to take it, or that it is the one taken.
fn choose(id: String, on: bool, t: &Theme) -> Stateful<Div> {
    let id = SharedString::from(id);
    if on {
        ui::quiet_icon(id, Some("tick-02"), tr("Selected"), 36., t).bg(ui::accent().opacity(0.22))
    } else {
        ui::quiet(id, tr("Select"), 36., t)
    }
}

impl Launcher {
    /// Keeps the draft on `pin`, or, for None, on each new Nightly.
    fn pick_build(&mut self, pin: Option<String>) {
        if let Some(d) = &mut self.instances.dialog {
            d.pin = pin;
        }
    }

    /// Horizon's version: "Latest" (which follows each new one), then every release with its
    /// notes. Any pick is kept, and installed on Save or Create when it isn't yet.
    pub(super) fn horizon_versions(&mut self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        if self.instances.dialog.is_none() {
            return div();
        }
        // Measured again when the installed versions change.
        if let Some(tags) = self.disk.request(&self.installed) {
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let (disk, total) = backend::disk_use(&tags);
                let _ = tx.send(Msg::DiskUse(tags, disk, total));
            });
        }
        let Some(d) = self.instances.dialog.as_ref() else {
            return div();
        };
        let pin = d.pin.clone();
        let on_disk = |tag: &String| self.disk.size(tag);
        let releases: &[Release] = match &self.releases {
            Load::Ready(r) => r,
            _ => &[],
        };
        let groups = horizon_launcher::version_groups::groups(releases);
        let current = groups.as_ref().map(|g| g.current.minecraft.as_str());
        // Every release, the ones no longer downloadable too for their notes, then what is
        // installed from elsewhere.
        let mut all: Vec<String> = releases
            .iter()
            .filter(|r| r.nightly.is_some())
            .map(|r| r.tag.clone())
            .collect();
        for tag in self.horizon_choices() {
            if !all.contains(&tag) {
                all.push(tag);
            }
        }
        let builds = listed_builds(
            all,
            current,
            self.settings.show_outdated_versions,
            &self.installed,
            pin.as_deref(),
            |tag| self.minecraft_of_tag(tag),
        );
        let published: Vec<String> = builds
            .into_iter()
            .filter(|tag| releases.iter().any(|r| &r.tag == tag))
            .collect();
        let outdated = |tag: &str| {
            current.is_some()
                && self
                    .minecraft_of_tag(tag)
                    .is_some_and(|mc| Some(mc) != current)
        };
        let followed = horizon_launcher::nightly::latest_for(
            &self.installed,
            self.settings.selected.as_deref(),
        );

        let follows = pin.is_none();
        let note = match &followed {
            Some(tag) => {
                let version = releases.iter().find(|r| &r.tag == tag).map(|r| {
                    let (title, line) = glass_versions::release_card_text(r);
                    format!("{title} · {line}")
                });
                trf(
                    "Now {version}. Moves to each new one.",
                    &[(
                        "version",
                        &version.unwrap_or_else(|| self.version_label(tag)),
                    )],
                )
            }
            None => tr("No version installed").to_string(),
        };
        let latest = crate::glass::plate(radius::PANEL)
            .flex()
            .items_center()
            .gap(px(16.))
            .p(px(20.))
            .map(|d| edge(d, follows))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        ui::text(16., FontWeight::SEMIBOLD, ink::FULL).child(tr("Always latest")),
                    )
                    .child(ui::text(13., FontWeight::NORMAL, ink::QUIET).child(note)),
            )
            .child(
                choose("horizon-version-latest".into(), follows, &t)
                    .relative()
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.pick_build(None);
                        cx.notify();
                    })),
            );

        let cap = if self.sheet_open() {
            SHOWN_IN_SHEET
        } else {
            SHOWN_IN_DIALOG
        };
        let mut cards = Vec::new();
        // A pin neither listed nor on disk still says what this instance is set to.
        if let Some(tag) = (pin.as_deref())
            .filter(|tag| !published.iter().any(|t| t == tag))
            .filter(|tag| !self.installed.iter().any(|t| t == tag))
        {
            let card = crate::glass::plate(radius::PANEL)
                .flex()
                .items_center()
                .justify_between()
                .gap(px(16.))
                .p(px(20.))
                .child(
                    ui::text(16., FontWeight::SEMIBOLD, ink::FULL).child(self.version_label(tag)),
                )
                .child(choose(format!("horizon-version-{tag}"), true, &t));
            cards.push(edge(card, true));
        }
        for (i, tag) in published.iter().enumerate() {
            let on = pin.as_deref() == Some(tag.as_str());
            // A failed install stays in sight, with its Try again.
            let failed = (self.install_error.as_ref()).is_some_and(|(t, _)| t == tag);
            if i >= cap && !on && !failed && !self.older_versions {
                continue;
            }
            let Some(release) = releases.iter().find(|r| &r.tag == tag) else {
                continue;
            };
            let (title, mut line) = glass_versions::release_card_text(release);
            let newest = releases.first().is_some_and(|r| &r.tag == tag);
            let pick = tag.clone();
            let right = div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(self.glass_release_action(release, cx))
                // A build with nothing to download here can't be taken.
                .when(
                    release.asset.is_some() || self.installed.contains(tag),
                    |d| {
                        d.child(choose(format!("horizon-version-{tag}"), on, &t).on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.pick_build(Some(pick.clone()));
                                cx.notify();
                            }),
                        ))
                    },
                );
            let card = self
                .glass_version_card(
                    tag,
                    title,
                    &mut line,
                    glass_versions::CardBadges {
                        latest: newest,
                        outdated: outdated(tag),
                    },
                    &on_disk,
                    right.into_any_element(),
                )
                .children(self.glass_whats_new(release, newest, cx));
            cards.push(edge(card, on));
        }
        let older = (published.len() > cap && !self.older_versions).then(|| {
            div().flex().child(
                ui::quiet("older-versions", tr("Show older versions"), 36., &t).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.older_versions = true;
                        cx.notify();
                    }),
                ),
            )
        });
        // Native, imported and unlisted builds: picked or removed here too.
        let pick_local = |tag: &str, cx: &mut Context<Self>| {
            let pick = tag.to_owned();
            let on = pin.as_deref() == Some(tag);
            choose(format!("horizon-version-{tag}"), on, &t).on_click(cx.listener(
                move |this, _: &ClickEvent, _, cx| {
                    this.pick_build(Some(pick.clone()));
                    cx.notify();
                },
            ))
        };
        let local = self.local_build_sections(&on_disk, &pick_local, cx);
        let kept = pin.clone().or(followed);
        let warning = kept
            .as_deref()
            .filter(|tag| outdated(tag))
            .and_then(|tag| self.minecraft_of_tag(tag))
            .map(glass_versions::outdated_banner);

        let used = self.disk.total;
        let settings = self.sheet_open().then(|| {
            let auto = switch("versions-auto-install", self.settings.auto_install(), &t).on_click(
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.settings.install_new_versions = Some(!this.settings.auto_install());
                    this.save_settings();
                    if this.settings.auto_install() {
                        this.install_update();
                    }
                    cx.notify();
                }),
            );
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .child(
                    ui::text(14., FontWeight::NORMAL, ink::STRONG)
                        .child(tr("Install new versions automatically")),
                )
                .child(auto)
        });
        let head = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(ui::card_heading(tr("Version")))
            .child(self.version_list_tools(cx));
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(head)
            .children(settings)
            .children((used > 0).then(|| {
                ui::text(13., FontWeight::NORMAL, ink::QUIET)
                    .child(trf("Versions use {size}.", &[("size", &megabytes(used))]))
            }))
            .children(self.import_error.clone().map(|e| notice(e, &t)))
            .children(warning)
            .child(latest)
            .children(self.releases_state(cx))
            .children(cards)
            .children(older)
            .children(local)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nightly_takes_the_notes_and_time_of_its_own_commit() {
        let release = |tag: &str, body: &str, time: &str| Release {
            tag: tag.into(),
            name: String::new(),
            body: body.into(),
            date: "2026-12-28".into(),
            time: time.into(),
            asset: None,
            withdrawn: false,
            prerelease: false,
            nightly: Some("nightly".into()),
            minecraft: None,
        };
        let mut list = [
            release("nightly-2026-12-28-a397cae", "", ""),
            release("nightly-2026-12-28-0ee5716", "", ""),
        ];
        let note = "Nightly 2026-12-28 · a397cae: main.\n\n### Fixed\n- A crash";
        add_notes(&mut list, &[release("nightly", note, "14:21")]);
        assert_eq!(
            (list[0].body.as_str(), list[0].time.as_str()),
            (note, "14:21")
        );
        assert_eq!((list[1].body.as_str(), list[1].time.as_str()), ("", ""));
    }

    #[test]
    fn earlier_minecraft_builds_are_listed_only_when_opted_in_installed_or_kept() {
        let mc_of = |tag: &str| {
            Some(if tag.starts_with("new") {
                "26.4"
            } else {
                "26.3"
            })
        };
        let all: Vec<String> = ["new", "old", "old-installed", "old-kept"]
            .map(String::from)
            .into();
        let installed = ["old-installed".to_string()];
        let listed = |show| {
            listed_builds(
                all.clone(),
                Some("26.4"),
                show,
                &installed,
                Some("old-kept"),
                mc_of,
            )
        };
        assert_eq!(listed(false), ["new", "old-installed", "old-kept"]);
        assert_eq!(listed(true), all);
    }
}
