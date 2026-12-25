//! Home in the glass look: Resume, the worlds and servers played last as cards by day, or the open
//! tab of the instance.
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

/// How many worlds and servers there are to resume: the rest are in their own lists.
const RECENT: usize = 24;
/// A card's picture.
const PICTURE: f32 = 92.;

/// A world the player left off in, or a server they were in.
enum Left {
    World(World),
    Server(Server, Option<Arc<Image>>),
}

struct Entry {
    at: SystemTime,
    left: Left,
}

fn day_of(at: SystemTime) -> NaiveDate {
    DateTime::<Local>::from(at).date_naive()
}

fn day_name(day: NaiveDate) -> String {
    match (Local::now().date_naive() - day).num_days() {
        0 => tr("Today").into(),
        1 => tr("Yesterday").into(),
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
        || ip.contains("::1")
}

impl Launcher {
    /// Home: `notices`, then the open tab.
    pub(super) fn glass_home(&mut self, notices: Vec<AnyElement>, cx: &mut Context<Self>) -> Div {
        let body = match self.open_home_tab(cx) {
            HomeTab::Overview => self.resume(cx),
            tab => {
                let body = self.home_tab_body(tab, cx);
                crate::glass::plate(radius::PANEL)
                    .p(px(16.))
                    .min_h(px(320.))
                    .child(
                        div()
                            .relative()
                            .flex()
                            .flex_col()
                            .gap(px(12.))
                            .children(body),
                    )
            }
        };
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .children(notices)
            .child(body)
    }

    fn resume(&mut self, cx: &mut Context<Self>) -> Div {
        if let Some(home) = self.selected_instance().map(|i| i.home.clone()) {
            self.load_worlds(home.clone(), cx);
            self.load_servers(home, cx);
            self.ping_servers(cx);
        }
        let entries = self.left_off();
        if entries.is_empty() {
            // A new instance, before anything was played.
            return div().child(ui::text(16., FontWeight::NORMAL, ink::STRONG).child(tr(
                "The worlds you play and the servers you join appear here.",
            )));
        }
        let days = entries.chunk_by(|a, b| day_of(a.at) == day_of(b.at));
        let mut first = true;
        div()
            .flex()
            .flex_col()
            .gap(px(28.))
            .children(days.map(|day| {
                let mut cards = div().flex().flex_wrap().gap(px(14.));
                for entry in day {
                    cards = cards.child(self.resume_card(entry, std::mem::take(&mut first), cx));
                }
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(ui::title(28., 1.2).child(day_name(day_of(day[0].at))))
                    .child(cards)
            }))
    }

    /// The worlds and the servers played last, the newest first. A server no longer listed, or
    /// joined by its address, goes by that.
    fn left_off(&self) -> Vec<Entry> {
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
            let listed = (self.multiplayer.list.iter()).find(|(s, _)| same_address(&s.ip, ip));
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
        entries.truncate(RECENT);
        entries
    }

    /// An entry's card: a press goes back into the world, or joins the server again. The `first`,
    /// what was played last, has its button filled.
    fn resume_card(&self, entry: &Entry, first: bool, cx: &mut Context<Self>) -> Div {
        let reach = match &entry.left {
            Left::World(_) => None,
            Left::Server(s, _) => self.multiplayer.reach.get(&s.ip),
        };
        let (name, kind, state) = match &entry.left {
            Left::World(w) => (&w.name, tr("Singleplayer"), Some(tr(w.mode).to_string())),
            Left::Server(s, _) => (
                &s.name,
                tr("Multiplayer"),
                match reach {
                    Some(Reach::Online { players, max }) => Some(format!("{players} / {max}")),
                    Some(Reach::Offline) => Some(tr("Offline").into()),
                    _ => None,
                },
            ),
        };
        // "Singleplayer · Survival", "Multiplayer · 42 / 200".
        let line = match state {
            Some(state) => format!("{kind} · {state}"),
            None => kind.into(),
        };
        let clock = DateTime::<Local>::from(entry.at)
            .format("%H:%M")
            .to_string();
        let (key, start) = match &entry.left {
            Left::World(w) => (
                format!("resume-world-{}", w.folder),
                (self.can_start_selected() && self.worlds.busy.is_none())
                    .then(|| ("--world", w.folder.clone())),
            ),
            Left::Server(s, _) => (
                format!("resume-server-{}", s.ip),
                (self.can_join_selected() && reach != Some(&Reach::Offline))
                    .then(|| ("--server", s.ip.clone())),
            ),
        };
        let button = start.is_some().then(|| {
            let (ground, label) = if first {
                (ui::accent(), ui::color(self.look.on_accent))
            } else {
                (ui::accent().opacity(0.14), ui::accent_text())
            };
            div()
                .flex()
                .items_center()
                .h(px(36.))
                .px(px(17.))
                .rounded_full()
                .bg(ground)
                .child(
                    ui::text(14., FontWeight::SEMIBOLD, ink::FULL)
                        .text_color(label)
                        .child(tr("Resume")),
                )
        });
        let card = div()
            .id(SharedString::from(key))
            .relative()
            .flex()
            .flex_col()
            .justify_between()
            .w(px(286.))
            .h(px(196.))
            .p(px(16.))
            .rounded(px(24.))
            .child(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .child(self.resume_picture(&entry.left))
                    .children(button),
            )
            .child(
                div()
                    .child(ui::title(21., 1.25).truncate().child(name.clone()))
                    .child(
                        ui::tabular(ui::text(14., FontWeight::NORMAL, ink::STRONG))
                            .flex()
                            .justify_between()
                            .gap(px(8.))
                            .child(div().min_w_0().truncate().child(line))
                            .child(div().flex_none().text_color(white(ink::BODY)).child(clock)),
                    ),
            );
        let card = match start {
            Some((flag, of)) => keyboard(
                card.cursor_pointer()
                    .hover(|s| s.bg(white(0.07)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.quick_play(flag, of.clone());
                        cx.notify();
                    })),
                &self.theme,
            ),
            None => card,
        };
        crate::glass::plate(24.).child(card)
    }

    /// The world's or the server's picture, or an icon where it has none.
    fn resume_picture(&self, left: &Left) -> Div {
        let (picture, icon) = match left {
            Left::World(w) => (self.worlds.icons.get(&w.path), "earth"),
            Left::Server(_, icon) => (icon.as_ref(), "user-multiple-02"),
        };
        let round = px(radius::CONTROL);
        let frame = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(PICTURE))
            .rounded(round);
        match picture {
            Some(picture) => frame.child(
                img(picture.clone())
                    .size_full()
                    .rounded(round)
                    .object_fit(ObjectFit::Cover),
            ),
            None => frame.bg(ui::accent().opacity(0.18)).child(ui::icon(
                icon,
                PICTURE * 0.46,
                ui::accent_text(),
            )),
        }
    }
}
