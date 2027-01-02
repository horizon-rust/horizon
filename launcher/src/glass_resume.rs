//! Home in the glass look, over the open sky: one bar along the foot with the world or server played
//! last, the ones played before it over that, and what's new in the corner. Any other tab of the
//! instance is one plate.
use super::*;
use crate::glass_ui::{self as ui, white};
use chrono::{DateTime, Datelike, Local, NaiveDate, Weekday};
use gpui::{img, Image, ObjectFit};
use home_tabs::HomeTab;
use horizon_launcher::server_list::{same_address, Server};
use horizon_launcher::worlds::World;
use horizon_theme::glass::{ink, radius};
use multiplayer_page::Reach;
use std::sync::Arc;
use std::time::SystemTime;

/// The places over the bar, and in a small window ([`Launcher::narrow`]).
const CHIPS: usize = 4;
const CHIPS_NARROW: usize = 3;
const CHIP: f32 = 44.;
/// The widest a recent place's pill gets, however long its server's address.
const CHIP_MAX: f32 = 230.;
const BAR: f32 = 108.;
const BAR_RADIUS: f32 = 28.;
const NEWS: f32 = 290.;
/// How old news may be, and how long the player hides it for.
const NEWS_DAYS: i64 = 14;
const HIDDEN_DAYS: u64 = 7;
/// What the game calls a server the player gave no name.
const UNNAMED: &str = "Minecraft Server";

/// A world the player left off in, or a server they were in.
enum Left {
    World(World),
    Server(Server, Option<Arc<Image>>),
}

struct Entry {
    at: SystemTime,
    left: Left,
}

impl Entry {
    /// What it is called: a server without a name of its own by its address.
    fn name(&self) -> &str {
        match &self.left {
            Left::World(w) => &w.name,
            Left::Server(s, _) if unnamed(s) => &s.ip,
            Left::Server(s, _) => &s.name,
        }
    }

    fn key(&self) -> String {
        match &self.left {
            Left::World(w) => format!("world-{}", w.folder),
            Left::Server(s, _) => format!("server-{}", s.ip),
        }
    }
}

fn unnamed(server: &Server) -> bool {
    server.name.trim().is_empty() || server.name == UNNAMED
}

/// `word` as it reads on its own, not inside a sentence: "Today".
fn capitalized(word: String) -> String {
    let mut chars = word.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// A day in a line of text: "today", "yesterday", "Friday" within the week, then "Oct 31".
fn day_word(day: NaiveDate) -> String {
    match (Local::now().date_naive() - day).num_days() {
        ..=0 => tr("today").into(),
        1 => tr("yesterday").into(),
        2..=6 => tr(match day.weekday() {
            Weekday::Mon => "Monday",
            Weekday::Tue => "Tuesday",
            Weekday::Wed => "Wednesday",
            Weekday::Thu => "Thursday",
            Weekday::Fri => "Friday",
            Weekday::Sat => "Saturday",
            Weekday::Sun => "Sunday",
        })
        .into(),
        _ => glass_versions::published(&day.to_string(), ""),
    }
}

fn is_local(ip: &str) -> bool {
    ip == "localhost"
        || ip.starts_with("localhost:")
        || ip.starts_with("127.")
        || ip == "::1"
        || ip.starts_with("[::1]")
}

/// One update in What's new.
#[derive(Debug, PartialEq)]
struct News {
    title: String,
    day: NaiveDate,
    line: String,
}

/// The newest of `releases` that has something to tell a player, unless that is old by `today`:
/// the first line written for players, else the first thing new in it.
fn news_of(
    releases: &[&Release],
    today: NaiveDate,
    title: impl Fn(&Release) -> String,
) -> Option<News> {
    releases.iter().filter(|r| !r.withdrawn).find_map(|r| {
        let day = NaiveDate::parse_from_str(&r.date, "%Y-%m-%d").ok()?;
        if (today - day).num_days() > NEWS_DAYS {
            return None;
        }
        let sections = glass_home_tabs::patch_sections(&r.body);
        let line = ["For players", "New"].into_iter().find_map(|wanted| {
            let (_, lines) =
                (sections.iter()).find(|(name, _)| name.eq_ignore_ascii_case(wanted))?;
            lines.iter().find(|line| !is_commit_title(line))
        })?;
        Some(News {
            title: title(r),
            day,
            line: line.clone(),
        })
    })
}

/// "test(launcher): share the setup": a commit's own title, for developers.
fn is_commit_title(line: &str) -> bool {
    line.split_once(": ")
        .is_some_and(|(kind, _)| kind.ends_with(')') && kind.contains('(') && !kind.contains(' '))
}

impl Launcher {
    /// Whether Home itself is drawn, not a tab of the instance or its settings.
    pub(super) fn on_open_sky(&mut self, cx: &mut Context<Self>) -> bool {
        let shown = if self.page == Page::Settings {
            self.behind
        } else {
            self.page
        };
        shown == Page::Play && !self.sheet_open() && self.open_home_tab(cx) == HomeTab::Overview
    }

    /// Whether the page is as tall as the window: the open sky, and the log.
    pub(super) fn fills_window(&mut self, cx: &mut Context<Self>) -> bool {
        self.on_open_sky(cx)
            || (self.page == Page::Play
                && !self.sheet_open()
                && self.open_home_tab(cx) == HomeTab::Console)
    }

    /// Home: `notices`, then the open tab.
    pub(super) fn glass_home(&mut self, notices: Vec<AnyElement>, cx: &mut Context<Self>) -> Div {
        let tab = self.open_home_tab(cx);
        let page = div()
            .flex()
            .flex_col()
            .flex_1()
            .gap(px(16.))
            .children(notices);
        if tab == HomeTab::Overview {
            return page.child(self.open_sky(cx));
        }
        let body = self.home_tab_body(tab, cx);
        // The log takes the rest of the window; other tabs are as long as what they hold.
        let fills = tab == HomeTab::Console;
        page.when(fills, |d| d.min_h_0()).child(
            crate::glass::plate(radius::PANEL)
                .p(px(16.))
                .min_h(px(320.))
                .when(fills, |d| d.flex().flex_col().flex_1())
                .child(
                    div()
                        .relative()
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .when(fills, |d| d.flex_1().min_h_0())
                        .children(body),
                ),
        )
    }

    /// The bar and the places over it along the foot, what's new in the corner. What is between
    /// them stays empty: the sunset is there.
    fn open_sky(&mut self, cx: &mut Context<Self>) -> Div {
        let narrow = self.narrow();
        let chips = if narrow { CHIPS_NARROW } else { CHIPS };
        // Both lists are read in the background: until then nothing is said to be missing.
        let read = self.worlds_count(cx).is_some() & self.servers_count(cx).is_some();
        if read {
            self.ping_servers(cx);
        }
        let mut entries = if read {
            self.left_off(chips + 1)
        } else {
            Vec::new()
        };
        let before = entries.split_off(entries.len().min(1));
        let bar = entries.first().map(|entry| self.last_place(entry, cx));
        let news = self.news();
        let news = match news.first() {
            Some(first) if narrow => Some(self.news_link(first, cx)),
            Some(_) => Some(self.news_panel(news, cx)),
            None => None,
        };
        let before = (!before.is_empty()).then(|| {
            div()
                .flex()
                .gap(px(10.))
                .children(before.iter().map(|entry| self.recent_chip(entry, cx)))
        });
        div()
            .flex()
            .flex_col()
            .flex_1()
            .justify_between()
            .gap(px(28.))
            .child(div().flex().justify_end().children(news))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .children(before)
                    .children(bar),
            )
    }

    /// The `most` worlds and servers played last, the newest first. A server no longer listed, or
    /// joined by its address, goes by that.
    fn left_off(&self, most: usize) -> Vec<Entry> {
        let mut entries: Vec<Entry> = (self.worlds.list.iter().cloned())
            .map(|w| Entry {
                at: w.last_played,
                left: Left::World(w),
            })
            .collect();
        let mut seen: Vec<&str> = Vec::new();
        for joined in &self.multiplayer.joined {
            // The official server moved: a join of an old address is one of it.
            let moved =
                (self.links.official_server_previous.iter()).any(|a| same_address(a, &joined.ip));
            let ip = if moved {
                &self.links.official_server
            } else {
                &joined.ip
            };
            if seen.iter().any(|s| same_address(s, ip)) {
                continue;
            }
            seen.push(ip);
            // The log has only where the game connected: the saved address may add a
            // `user@` id, which Resume has to pass again.
            let listed = (self.multiplayer.list.iter())
                .find(|(s, _)| same_address(&s.ip, ip))
                .or_else(|| {
                    let to = horizon_platform::servers::parse_address(ip)?;
                    (self.multiplayer.list.iter()).find(|(s, _)| {
                        horizon_platform::servers::parse_address(&s.ip).is_some_and(
                            |(host, port)| port == to.1 && host.eq_ignore_ascii_case(&to.0),
                        )
                    })
                });
            let (server, icon) = match listed {
                Some((s, icon)) => (s.clone(), icon.clone()),
                // A world opened to this computer, gone with its game.
                None if is_local(ip) => continue,
                None => (
                    Server {
                        name: ip.clone(),
                        ip: ip.clone(),
                        icon: None,
                    },
                    None,
                ),
            };
            entries.push(Entry {
                at: joined.at,
                left: Left::Server(server, icon),
            });
        }
        entries.sort_by_key(|e| std::cmp::Reverse(e.at));
        entries.truncate(most);
        // Worlds may share a name; their folders differ.
        let names: Vec<String> = entries.iter().map(|e| e.name().to_string()).collect();
        for entry in &mut entries {
            if let Left::World(w) = &mut entry.left {
                if names.iter().filter(|name| **name == w.name).count() > 1 {
                    w.name = w.folder.clone();
                }
            }
        }
        entries
    }

    fn reach_of(&self, entry: &Entry) -> Option<Reach> {
        match &entry.left {
            Left::World(_) => None,
            Left::Server(s, _) => self.multiplayer.reach.get(&s.ip).copied(),
        }
    }

    /// What starts the game straight in `entry`; None while that can't be done.
    fn way_back(&self, entry: &Entry) -> Option<(&'static str, String)> {
        match &entry.left {
            Left::World(w) => (self.can_start_selected() && self.worlds.busy.is_none())
                .then(|| ("--world", w.folder.clone())),
            Left::Server(s, _) => (self.can_start_selected()
                && self.reach_of(entry) != Some(Reach::Offline))
            .then(|| ("--server", s.ip.clone())),
        }
    }

    /// The bar's plate, what is on it beside each other.
    fn bar(&self) -> (Div, Div) {
        let inner = div()
            .relative()
            .flex()
            .items_center()
            .gap(px(20.))
            .size_full()
            .px(px(24.));
        (
            crate::glass::plate(BAR_RADIUS)
                .flex_none()
                .w_full()
                .h(px(BAR)),
            inner,
        )
    }

    /// The place played last: its picture and name, what tells it from others of that name, when
    /// it was, and the way back in.
    fn last_place(&self, entry: &Entry, cx: &mut Context<Self>) -> Div {
        let name = entry.name().to_string();
        let (what, label) = match &entry.left {
            Left::World(w) => (
                Some(match &w.version {
                    Some(version) => format!("{} · {version}", tr(w.mode)),
                    None => tr(w.mode).to_string(),
                }),
                tr("Continue world"),
            ),
            Left::Server(s, _) => ((s.ip != name).then(|| s.ip.clone()), tr("Join server")),
        };
        let local = DateTime::<Local>::from(entry.at);
        let day = day_word(local.date_naive());
        let clock = local.format("%H:%M").to_string();
        // The hour says something of today and yesterday; of a Friday it doesn't.
        let near = (Local::now().date_naive() - local.date_naive()).num_days() < 2;
        let args = [("when", day.as_str()), ("time", clock.as_str())];
        let when = match (&entry.left, near) {
            (Left::World(_), true) => trf("Played {when} at {time}", &args),
            (Left::World(_), false) => trf("Played {when}", &args[..1]),
            (Left::Server(..), true) => trf("Joined {when} at {time}", &args),
            (Left::Server(..), false) => trf("Joined {when}", &args[..1]),
        };
        let line: Vec<String> = (what.into_iter())
            .chain([when])
            .chain(self.playing(entry))
            .collect();
        let button = self.sky_button("last-place", label, Some("arrow-right-01"));
        let button = match self.way_back(entry) {
            Some((flag, of)) => keyboard(
                button
                    .cursor_pointer()
                    .hover(|s| s.bg(white(0.16)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.quick_play(flag, of.clone());
                        cx.notify();
                    })),
                &self.theme,
            ),
            None => button.opacity(0.45).cursor_default(),
        };
        let (plate, inner) = self.bar();
        plate.child(
            inner
                .child(self.place_picture(entry, 60., 16.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(
                            ui::text(14., FontWeight::NORMAL, ink::STRONG).child(tr("Last played")),
                        )
                        .child(
                            ui::title(if self.narrow() { 26. } else { 30. }, 1.2)
                                .id("last-place-name")
                                .max_w_full()
                                .truncate()
                                .tooltip(ui::tip(name.clone()))
                                .child(name),
                        )
                        .child(
                            ui::tabular(ui::text(15., FontWeight::NORMAL, ink::STRONG))
                                .mt(px(2.))
                                .truncate()
                                .child(line.join(" · ")),
                        ),
                )
                .child(button),
        )
    }

    /// Who is on a server now: nothing for an empty one, or before it answered.
    fn playing(&self, entry: &Entry) -> Option<String> {
        match self.reach_of(entry)? {
            Reach::Online { players, .. } => (players > 0).then(|| {
                let players = crate::widgets::thousands(players);
                trf("{players} playing", &[("players", &players)])
            }),
            Reach::Offline => Some(tr("Offline").to_string()),
            _ => None,
        }
    }

    /// A button on the bar, quiet: Play in the sidebar is the one that stands out.
    fn sky_button(
        &self,
        id: &'static str,
        label: &str,
        icon: Option<&'static str>,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(46.))
            .pl(px(22.))
            .pr(px(if icon.is_some() { 14. } else { 22. }))
            .rounded_full()
            .bg(white(0.08))
            .border_1()
            .border_color(white(0.18))
            .child(
                ui::text(16., FontWeight::SEMIBOLD, ink::FULL)
                    .whitespace_nowrap()
                    .child(label.to_string()),
            )
            .children(icon.map(|icon| ui::icon(icon, 20., white(ink::FULL))))
    }

    /// A place played before the last one: a press goes straight back in.
    fn recent_chip(&self, entry: &Entry, cx: &mut Context<Self>) -> Div {
        let name = entry.name().to_string();
        let mode = match &entry.left {
            Left::World(w) => Some(tr(w.mode).to_string()),
            Left::Server(..) => None,
        };
        let day = day_word(DateTime::<Local>::from(entry.at).date_naive());
        let about: Vec<String> = [name.clone()]
            .into_iter()
            .chain(mode)
            .chain([day])
            .chain(self.playing(entry))
            .collect();
        let chip = div()
            .id(SharedString::from(format!("recent-{}", entry.key())))
            .relative()
            .flex()
            .items_center()
            .gap(px(10.))
            .size_full()
            .pl(px(6.))
            .pr(px(18.))
            .rounded(px(CHIP / 2.))
            .tooltip(ui::tip(about.join(" · ")))
            .child(self.place_picture(entry, 32., 16.))
            .child(
                ui::text(15., FontWeight::SEMIBOLD, ink::FULL)
                    .min_w_0()
                    .truncate()
                    .child(name),
            );
        let chip = match self.way_back(entry) {
            Some((flag, of)) => keyboard(
                chip.cursor_pointer()
                    .hover(|s| s.bg(white(0.07)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.quick_play(flag, of.clone());
                        cx.notify();
                    })),
                &self.theme,
            ),
            None => chip,
        };
        crate::glass::plate(CHIP / 2.)
            .min_w_0()
            .max_w(px(CHIP_MAX))
            .h(px(CHIP))
            .child(chip)
    }

    /// The world's or the server's picture, or its name's first letter where it has none.
    fn place_picture(&self, entry: &Entry, size: f32, round: f32) -> Div {
        let frame = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(size))
            .rounded(px(round));
        let picture = match &entry.left {
            Left::World(w) => self.worlds.icons.get(&w.path),
            Left::Server(_, icon) => icon.as_ref(),
        };
        match picture {
            Some(picture) => frame.child(
                img(picture.clone())
                    .size_full()
                    .rounded(px(round))
                    .object_fit(ObjectFit::Cover),
            ),
            None => {
                let letter = entry.name().chars().find(|c| c.is_alphanumeric());
                let letter: String = letter.unwrap_or('?').to_uppercase().collect();
                frame
                    .bg(ui::accent().opacity(0.27))
                    .child(ui::title(size * 0.5, 1.).child(letter))
            }
        }
    }

    /// What's new in the game and in the launcher; nothing while the player hid it.
    fn news(&self) -> Vec<News> {
        let today = Local::now().date_naive();
        // Both days are written `2026-12-29`, which sorts by date.
        if (self.settings.news_hidden_until.as_ref()).is_some_and(|day| *day > today.to_string()) {
            return Vec::new();
        }
        let (launcher, game): (Vec<_>, Vec<_>) =
            (self.release_notes.iter()).partition(|r| backend::launcher_version(&r.tag).is_some());
        let game = news_of(&game, today, |r| match r.nightly {
            Some(_) => tr("Nightly").to_string(),
            None => format!("Horizon {}", r.tag.trim_start_matches('v')),
        });
        let launcher = news_of(&launcher, today, |r| {
            let version = backend::launcher_version(&r.tag).unwrap_or(&r.tag);
            trf("Launcher {version}", &[("version", version)])
        });
        game.into_iter().chain(launcher).collect()
    }

    /// What's new, in the corner.
    fn news_panel(&self, news: Vec<News>, cx: &mut Context<Self>) -> AnyElement {
        let hide = ui::icon_button(
            "news-hide",
            tr("Hide for a week"),
            "cancel-01",
            28.,
            14.,
            radius::SMALL,
            false,
            &self.theme,
        )
        .tooltip(ui::tip(tr("Hide for a week")))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            let until = Local::now().date_naive() + chrono::Days::new(HIDDEN_DAYS);
            this.settings.news_hidden_until = Some(until.to_string());
            this.save_settings();
            cx.notify();
        }));
        let all = ui::link("news-all", tr("All release notes"), &self.theme)
            .text_size(px(14.))
            .text_color(ui::accent_text())
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.open_version_list();
                cx.notify();
            }));
        crate::glass::plate(24.)
            .flex_none()
            .w(px(NEWS))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(14.))
                    .px(px(20.))
                    .pt(px(14.))
                    .pb(px(18.))
                    .child(
                        div()
                            .flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .child(ui::title(18., 1.3).child(tr("What's new")))
                            .child(hide.mr(px(-8.))),
                    )
                    .children(news.into_iter().map(|one| {
                        div()
                            .flex()
                            .flex_col()
                            .w_full()
                            .gap(px(3.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(10.))
                                    .child(
                                        ui::text(15., FontWeight::SEMIBOLD, ink::FULL)
                                            .min_w_0()
                                            .truncate()
                                            .child(one.title),
                                    )
                                    .child(
                                        ui::text(14., FontWeight::NORMAL, ink::BODY)
                                            .flex_none()
                                            .child(capitalized(day_word(one.day))),
                                    ),
                            )
                            .child(
                                ui::text(14., FontWeight::NORMAL, ink::STRONG)
                                    .line_clamp(2)
                                    .child(one.line),
                            )
                    }))
                    .child(all),
            )
            .into_any_element()
    }

    /// What's new in a small window: its newest entry's name, leading to the release notes.
    fn news_link(&self, first: &News, cx: &mut Context<Self>) -> AnyElement {
        let link = div()
            .id("news-link")
            .relative()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(40.))
            .px(px(16.))
            .rounded(px(20.))
            .cursor_pointer()
            .hover(|s| s.bg(white(0.07)))
            .child(
                ui::text(14., FontWeight::SEMIBOLD, ink::FULL)
                    .whitespace_nowrap()
                    .child(trf(
                        "What's new in {version}",
                        &[("version", first.title.as_str())],
                    )),
            )
            .child(ui::icon("arrow-right-01", 15., white(ink::BODY)))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.open_version_list();
                cx.notify();
            }));
        crate::glass::plate(20.)
            .flex_none()
            .child(keyboard(link, &self.theme))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_loopback_addresses_are_local() {
        assert!(is_local("[::1]:25565") && is_local("::1"));
        assert!(!is_local("[2001:db8::1]:25565") && !is_local("[fe80::1]:25565"));
    }

    fn release(date: &str, body: &str) -> Release {
        Release {
            tag: format!("launcher@{date}"),
            name: String::new(),
            body: body.into(),
            date: date.into(),
            time: String::new(),
            asset: None,
            withdrawn: false,
            prerelease: false,
            nightly: None,
            minecraft: None,
        }
    }

    #[test]
    fn news_is_the_newest_release_with_a_line_for_players() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
        let line = |releases: &[&Release]| {
            news_of(releases, today, |r| r.tag.clone()).map(|n| (n.day.to_string(), n.line))
        };
        let said = |day: &str, line: &str| Some((day.to_string(), line.to_string()));
        let fixes = release("2026-12-29", "### Fixed\n- Bound what JSON nests (#1)");
        let new = release(
            "2026-12-28",
            "### New\n- test(launcher): share the setup (#2)\n- Add instances to Steam (#3)",
        );
        let players = release(
            "2026-12-28",
            "### New\n- Export an index (#4)\n\n### For players\n- Mods load faster",
        );
        assert_eq!(
            line(&[&fixes, &new]),
            said("2026-12-28", "Add instances to Steam")
        );
        assert_eq!(
            line(&[&players, &new]),
            said("2026-12-28", "Mods load faster")
        );
        assert_eq!(line(&[&fixes]), None);
        assert_eq!(
            line(&[&release("2026-12-01", "### New\n- Something old")]),
            None
        );
    }
}
