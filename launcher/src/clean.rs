use super::*;
use crate::glass_ui::{self as ui, BODY, HOVER, LINE, MUTED, PAPER, RAISED};
use clean_choices::Choices;
use clean_player::{Act, Plate, Player, Scene, Skin};
use clean_props::Props;
use gpui::{deferred, ExternalPaths, MouseButton};
use home_tabs::HomeTab;
use horizon_launcher::packs::Kind as PackKind;
use horizon_launcher::server_list::Server;
use horizon_launcher::worlds::World;
use multiplayer_page::Reach;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const COLUMN: f32 = 1120.;
const BROAD: f32 = 1400.;
const BROADEST: f32 = 1760.;
const PLAYER: f32 = 400.;
const PLATE_ROOM: f32 = 44.;
const LEAST: f32 = 280.;
const TITLE: f32 = 145.;
const PLATE_LOGO: f32 = 18.;
const ROW: f32 = 52.;
const ROWS_SHOWN: usize = 5;
const HEADER: f32 = 80.;
const SKIN_AGE: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Menu {
    #[default]
    None,
    Instance,
    Account,
    Version,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Filter {
    #[default]
    All,
    Worlds,
    Servers,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    World(String),
    Server { at: usize, name: String, ip: String },
}

impl Target {
    fn place(&self, servers: &[&Server]) -> Option<usize> {
        let Self::Server { at, name, ip } = self else {
            return None;
        };
        let same = |s: &&Server| s.ip == *ip && s.name == *name;
        if servers.get(*at).is_some_and(same) {
            return Some(*at);
        }
        servers.iter().position(same)
    }
}

#[derive(Clone)]
enum Entry {
    World(World),
    Server(usize, Server),
}

impl Entry {
    fn target(&self) -> Target {
        match self {
            Self::World(w) => Target::World(w.folder.clone()),
            Self::Server(at, s) => Target::Server {
                at: *at,
                name: s.name.clone(),
                ip: s.ip.clone(),
            },
        }
    }

    fn is_at(&self, address: Option<&str>) -> bool {
        match self {
            Self::World(_) => false,
            Self::Server(_, s) => address.is_some_and(|a| a.eq_ignore_ascii_case(s.ip.trim())),
        }
    }

    fn key(&self) -> SharedString {
        match self {
            Self::World(w) => format!("world-{}", w.folder).into(),
            Self::Server(i, _) => format!("server-{i}").into(),
        }
    }
}

#[derive(Default)]
pub(super) struct Clean {
    menu: Menu,
    filter: Filter,
    joining: bool,
    picked: Option<(PathBuf, Target)>,
    pub(super) title_screen: bool,
    pointer: Option<Point<Pixels>>,
    pub(super) act: Act,
    pub(super) update: bool,
    player: Option<gpui::Entity<Player>>,
    choices: Choices,
    unsaved: bool,
    skin: Option<(Instant, Option<String>, Skin)>,
    kit: Option<Kit>,
    pub(super) height: f32,
}

type Which = fn(&mut Choices) -> &mut bool;

const HOLIDAY: &str = "Holiday decorations";
const STORIES: &str = "Stories";
const SOUNDS: &str = "Story sounds";
const EFFECTS: &str = "Story effects";

fn hidden(setting: &str, clean: bool, stories: bool, season: bool) -> bool {
    match setting {
        HOLIDAY => !clean || !season,
        STORIES => !clean,
        SOUNDS | EFFECTS => !clean || !stories,
        _ => false,
    }
}

struct Kit {
    from: PathBuf,
    font: Option<Arc<image::RgbaImage>>,
    props: Option<Arc<Props>>,
}

impl Clean {
    pub(super) fn new() -> Self {
        Self {
            choices: Choices::load(),
            ..Self::default()
        }
    }

    pub(super) fn removed(&mut self, server: &Server) {
        self.picked.take_if(|(_, target)| {
            matches!(target, Target::Server { name, ip, .. } if *name == server.name && *ip == server.ip)
        });
    }
}

pub(super) fn gutter(width: f32) -> f32 {
    if width < 1000. {
        32.
    } else {
        48.
    }
}

pub(super) fn column(width: f32) -> f32 {
    (width * 0.72)
        .round()
        .clamp(COLUMN, BROADEST)
        .min(width - 2. * gutter(width))
}

fn name_size(column: f32) -> (f32, f32) {
    if column < BROAD {
        (34., 40.)
    } else {
        (44., 52.)
    }
}

fn stage_height(window: f32, rows: usize) -> f32 {
    let list = 62. + ROW * rows.clamp(1, ROWS_SHOWN) as f32;
    let room = window - 32. - HEADER - TITLE - list - 56.;
    room.clamp(LEAST, PLAYER + PLATE_ROOM).round()
}

fn smp_first(mut entries: Vec<Entry>, smp: Option<&str>) -> Vec<Entry> {
    if let Some(at) = entries.iter().position(|e| e.is_at(smp)) {
        entries[..=at].rotate_right(1);
    }
    entries
}

fn rule() -> Div {
    div().my(px(6.)).h(px(1.)).bg(ui::color(LINE))
}

fn item(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    note: impl Into<SharedString>,
    on: bool,
    t: &Theme,
) -> Stateful<Div> {
    let (id, label, note): (SharedString, SharedString, SharedString) =
        (id.into(), label.into(), note.into());
    let d = ui::words(15., if on { PAPER } else { BODY })
        .id(id.clone())
        .flex()
        .items_center()
        .justify_between()
        .gap(px(32.))
        .w_full()
        .px(px(16.))
        .py(px(7.))
        .cursor_pointer()
        .hover(|s| s.bg(ui::color(LINE)).text_color(ui::color(PAPER)))
        .child(div().min_w_0().truncate().child(label.clone()))
        .when(!note.is_empty(), |d| {
            d.child(ui::words(15., MUTED).flex_none().child(note))
        });
    crate::a11y::control(id, keyboard(d, t), gpui::Role::MenuItem, label)
}

impl Launcher {
    pub(super) fn clean_go(&mut self, page: Page, tab: HomeTab) {
        let same = self.page == page && self.home_tab != tab;
        self.clean.menu = Menu::None;
        self.clean.joining = false;
        self.home_tab = tab;
        self.go(page);
        if same {
            self.switches += 1;
            self.content_scroll = Scrollbar::default();
            self.rubber = glide::Rubber::default();
        }
    }

    fn clean_worlds(&self) -> &[World] {
        let home = self.selected_instance().map(|i| &i.home);
        if self.worlds.home.as_ref() == home {
            &self.worlds.list
        } else {
            &[]
        }
    }

    fn clean_servers(&self) -> &[(Server, Option<std::sync::Arc<gpui::Image>>)] {
        let home = self.selected_instance().map(|i| &i.home);
        if self.multiplayer.home.as_ref() == home {
            &self.multiplayer.list
        } else {
            &[]
        }
    }

    fn clean_entries(&self) -> Vec<Entry> {
        let filter = self.clean.filter;
        let worlds = (self.clean_worlds().iter())
            .filter(|_| filter != Filter::Servers)
            .map(|w| Entry::World(w.clone()));
        let servers = (self.clean_servers().iter().enumerate())
            .filter(|_| filter != Filter::Worlds)
            .map(|(i, (s, _))| Entry::Server(i, s.clone()));
        smp_first(worlds.chain(servers).collect(), self.official_smp_address())
    }

    fn clean_smp(&self, entry: &Entry) -> bool {
        entry.is_at(self.official_smp_address())
    }

    fn clean_name(&self, entry: &Entry) -> String {
        match entry {
            Entry::World(w) => w.name.clone(),
            Entry::Server(_, s)
                if s.name == horizon_launcher::server_list::OFFICIAL_NAME
                    && self.clean_smp(entry) =>
            {
                tr("Horizon SMP").to_owned()
            }
            Entry::Server(_, s) => s.name.clone(),
        }
    }

    fn clean_smp_join(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        use glass_smp::JoinAction;
        let address = self.official_smp_address()?.to_owned();
        let action = self.official_smp_action();
        let tip = self.smp_tooltip(action, &address, self.official_smp_players());
        let join = ui::word("clean-smp-join", tr("Join"), true).tooltip(ui::tip(tip));
        Some(if action.interactive() {
            join.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                match action {
                    JoinAction::SignIn => this.sign_in_to_play(),
                    _ => this.quick_play("--server", address.clone()),
                }
                cx.notify();
            }))
        } else {
            join.opacity(0.4)
                .cursor_default()
                .on_click(|_, _, cx| cx.stop_propagation())
        })
    }

    fn clean_played(&self, instance: &horizon_launcher::instances::Instance) -> Option<String> {
        if let SelectedGameState::SelectedRunning { since } = self.selected_game_state() {
            let time = horizon_launcher::instances::play_time(since.elapsed());
            return Some(trf("Playing for {time}", &[("time", &time)]));
        }
        let when = glass_home::last_played(instance.last_played?);
        let time = glass_home::played_for(instance.played);
        Some(trf(
            "Played {time}, last played {when}",
            &[("time", &time), ("when", &when)],
        ))
    }

    fn clean_entry(&self) -> Option<Entry> {
        let (home, target) = self.clean.picked.as_ref()?;
        if self.selected_instance().is_none_or(|i| i.home != *home) {
            return None;
        }
        if let Target::World(folder) = target {
            let world = self.clean_worlds().iter().find(|w| w.folder == *folder);
            return world.cloned().map(Entry::World);
        }
        let servers: Vec<&Server> = self.clean_servers().iter().map(|(s, _)| s).collect();
        let at = target.place(&servers)?;
        Some(Entry::Server(at, servers[at].clone()))
    }

    fn clean_pick(&mut self, target: Option<Target>) {
        let home = self.selected_instance().map(|i| i.home.clone());
        self.clean.picked = home.zip(target);
    }

    pub(super) fn clean_acts(&mut self, act: clean_player::Act) {
        use clean_player::Act;
        if self.clean.act == Act::Playing && act != Act::Playing {
            self.clean.picked = None;
        }
        self.clean.act = act;
    }

    fn clean_aimed(&self) -> Option<Entry> {
        if !self.theme.clean
            || self.clean.title_screen
            || self.quick_play.is_some()
            || self.joining.is_some()
        {
            return None;
        }
        let java = self.selected_instance().is_some_and(|i| i.java.is_some());
        (self.clean_entry()).filter(|e| !java || matches!(e, Entry::Server(..)))
    }

    pub(super) fn clean_aim(&mut self) -> bool {
        let Some(entry) = self.clean_aimed() else {
            return false;
        };
        self.quick_play = Some(match entry {
            Entry::World(w) => ("--world", w.folder),
            Entry::Server(_, s) => ("--server", s.ip),
        });
        true
    }

    pub(super) fn clean_allows_play(&mut self) -> bool {
        use glass_smp::JoinAction;
        match self.clean_aimed() {
            Some(Entry::World(_)) => self.worlds.busy.is_none(),
            Some(entry) if self.clean_smp(&entry) => match self.official_smp_action() {
                JoinAction::SignIn => {
                    self.sign_in_to_play();
                    false
                }
                action => action == JoinAction::Join,
            },
            _ => true,
        }
    }

    pub(super) fn clean_joins(&self) -> bool {
        matches!(self.clean_entry(), Some(Entry::Server(..)))
    }

    pub(super) fn clean_blocked(&self) -> Option<&'static str> {
        use horizon_launcher::developer_offline;
        let entry = self.clean_aimed()?;
        let (stopped, why) = match &entry {
            Entry::World(_) => (self.worlds.busy.is_some(), "Working…"),
            Entry::Server(_, s) => {
                let gone = self.multiplayer.reach.get(&s.ip) == Some(&Reach::Offline);
                let shut = self.clean_smp(&entry) && developer_offline::selected();
                (gone || shut, "Offline")
            }
        };
        stopped.then(|| tr(why))
    }

    pub(super) fn clean_step(&mut self, down: bool) -> bool {
        let home = self.theme.clean
            && self.page == Page::Play
            && self.home_tab == HomeTab::Overview
            && self.clean.menu == Menu::None
            && self.list_menu.is_none()
            && !self.friend_focused;
        if !home {
            return false;
        }
        let entries = self.clean_entries();
        let now = self.clean_entry().map(|e| e.target());
        let at = entries.iter().position(|e| Some(e.target()) == now);
        if (at, down) == (Some(0), false) {
            self.clean.picked = None;
            return true;
        }
        let next = match (at, down) {
            (Some(i), true) => i + 1,
            (Some(i), false) => i.wrapping_sub(1),
            (None, _) => 0,
        };
        if let Some(entry) = entries.get(next) {
            self.clean_pick(Some(entry.target()));
        }
        !entries.is_empty()
    }

    pub(super) fn clean_escape(&mut self) -> bool {
        let open = self.clean.menu != Menu::None || self.list_menu.is_some();
        self.clean.menu = Menu::None;
        self.list_menu = None;
        open || std::mem::take(&mut self.clean.joining) || self.clean.picked.take().is_some()
    }

    pub(super) fn clean_point(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let moved = !crate::pad_nav::moving_pointer()
            && self.clean.pointer.replace(at).is_some_and(|was| was != at);
        if moved && crate::KEYBOARD.swap(false, Ordering::Relaxed) {
            crate::pad_nav::cancel_pointer_follow();
            cx.notify();
        }
        if let Some(player) = &self.clean.player {
            player.update(cx, |p, _| p.look_at(at));
        }
    }

    fn clean_toggle(&mut self, menu: Menu, event: &ClickEvent) {
        let closed = self.closed_by_this_press(event);
        self.clean.menu = if closed || self.clean.menu == menu {
            Menu::None
        } else {
            menu
        };
    }

    fn clean_popover(&self, menu: Menu, width: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        ui::popover(width)
            .id(SharedString::from(format!("clean-menu-{menu:?}")))
            .occlude()
            .on_mouse_down_out(cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                if this.clean.menu == menu {
                    this.clean.menu = Menu::None;
                    this.menu_closed_at = Some(event.position);
                }
                cx.notify();
            }))
    }

    fn clean_act(
        &self,
        el: Stateful<Div>,
        cx: &mut Context<Self>,
        act: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        el.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            this.clean.menu = Menu::None;
            act(this, window, cx);
            cx.notify();
        }))
    }

    pub(super) fn clean_header(&mut self, cx: &mut Context<Self>) -> Div {
        let narrow = self.window_width < 1000.;
        let shown = if self.page == Page::Settings {
            self.behind
        } else {
            self.page
        };
        let tab = (shown == Page::Play).then_some(self.home_tab);
        let name = self
            .selected_instance()
            .map_or_else(|| "Horizon".to_owned(), |i| i.name.clone());
        let instance = div()
            .relative()
            .flex_none()
            .child(
                self.clean_opener("clean-instance", name, PAPER, Menu::Instance, cx)
                    .font_weight(FontWeight::MEDIUM),
            )
            .children(self.clean_instance_menu(cx));
        let has_mods = self.has_mods_tab();
        let wardrobe = !narrow && self.wardrobe_shown();
        let pages = [
            (tr("Home"), Page::Play, HomeTab::Overview),
            (
                tr("Mods"),
                if has_mods { Page::Play } else { Page::Mods },
                HomeTab::Mods,
            ),
            (tr("Packs"), Page::Play, HomeTab::Packs),
            (tr("Screenshots"), Page::Play, HomeTab::Screenshots),
        ];
        let nav = div()
            .flex()
            .flex_1()
            .gap(px(if narrow { 20. } else { 28. }))
            .children(pages.map(|(label, page, to)| {
                let on = match to {
                    HomeTab::Overview => matches!(
                        tab,
                        Some(HomeTab::Overview | HomeTab::Worlds | HomeTab::Multiplayer)
                    ),
                    HomeTab::Mods => shown == Page::Mods || tab == Some(HomeTab::Mods),
                    HomeTab::Packs => {
                        matches!(tab, Some(HomeTab::Packs | HomeTab::Shaders))
                    }
                    _ => tab == Some(to),
                };
                ui::word(format!("clean-nav-{to:?}"), label, on).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        this.clean_go(page, to);
                        cx.notify();
                    },
                ))
            }))
            .children(wardrobe.then(|| {
                let on = matches!(shown, Page::Wardrobe | Page::Shop);
                ui::word("clean-nav-Wardrobe", tr("Wardrobe"), on).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.clean.menu = Menu::None;
                        this.go(Page::Wardrobe);
                        cx.notify();
                    },
                ))
            }));
        let update = match &self.self_update {
            SelfUpdate::Downloading(version, f) => Some(
                ui::tabular(ui::words(15., MUTED))
                    .flex_none()
                    .child(format!(
                        "{} {:.0}%",
                        trf("Launcher {version}", &[("version", version)]),
                        f * 100.
                    ))
                    .into_any_element(),
            ),
            SelfUpdate::Ready(version) => Some(
                ui::word("clean-update", tr("Update launcher"), true)
                    .tooltip(ui::tip(self.launcher_ready_note(version)))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.apply_launcher_update(cx);
                        cx.notify();
                    }))
                    .into_any_element(),
            ),
            SelfUpdate::Stuck(error) if !self.self_update_hidden => Some(
                ui::word("clean-update", tr("Update launcher"), true)
                    .tooltip(ui::tip(self.launcher_update_help(error.as_deref())))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.self_update_hidden = true;
                        this.open_settings_updates(window, cx);
                        cx.notify();
                    }))
                    .into_any_element(),
            ),
            _ => None,
        };
        let key = if cfg!(target_os = "macos") {
            "⌘K"
        } else {
            tr("Ctrl K")
        };
        let search = ui::word("clean-search", tr("Search"), false)
            .flex()
            .items_center()
            .gap(px(8.))
            .when(!narrow, |d| {
                d.child(
                    div()
                        .font_family(theme::MONO)
                        .text_size(px(12.))
                        .child(key.to_string()),
                )
            })
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.clean.menu = Menu::None;
                this.palette_toggle(window, cx);
                cx.notify();
            }));
        let who = (self.accounts.selected())
            .map_or_else(|| tr("Not signed in").to_owned(), |a| a.name.clone());
        let account = div()
            .relative()
            .flex_none()
            .child(self.clean_opener("clean-account", who, MUTED, Menu::Account, cx))
            .children(self.clean_account_menu(cx));
        div()
            .relative()
            .flex()
            .flex_none()
            .justify_center()
            .px(px(gutter(self.window_width)))
            .h(px(HEADER))
            .child(
                div()
                    .flex()
                    .items_center()
                    .w_full()
                    .min_w_0()
                    .max_w(px(column(self.window_width)))
                    .gap(px(if narrow { 24. } else { 32. }))
                    .child(instance)
                    .child(nav)
                    .children(update)
                    .child(search)
                    .child(account),
            )
    }

    fn clean_opener(
        &self,
        id: &'static str,
        label: String,
        ink: u32,
        menu: Menu,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let name = label.clone();
        let d = ui::words(15., ink)
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .cursor_pointer()
            .hover(|s| s.text_color(ui::color(PAPER)))
            .child(div().max_w(px(240.)).truncate().child(label))
            .child(ui::chevron())
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                this.clean_toggle(menu, event);
                if menu == Menu::Account && this.clean.menu == menu {
                    this.accounts = Accounts::load();
                    this.load_profile_heads();
                }
                cx.notify();
            }));
        crate::a11y::control(id, keyboard(d, &self.theme), gpui::Role::Button, name)
    }

    fn clean_instance_menu(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.clean.menu != Menu::Instance {
            return None;
        }
        let t = self.theme;
        let now = self.selected_instance().map(|i| i.id.clone());
        let list = self.instances.list.clone();
        let mut rows = div()
            .id("clean-instances")
            .flex()
            .flex_col()
            .max_h(px(360.))
            .overflow_y_scroll();
        for i in list {
            let on = Some(&i.id) == now.as_ref();
            let note = match &i.java {
                Some(java) => java.minecraft.clone(),
                None if i.played.as_secs() >= 60 => {
                    horizon_launcher::instances::play_time(i.played)
                }
                None => String::new(),
            };
            let row = item(
                format!("clean-instance-{}", i.id),
                i.name.clone(),
                note,
                on,
                &t,
            );
            rows = rows.child(self.clean_act(row, cx, move |this, _, _| {
                this.select_instance(&i);
                this.clean.picked = None;
                this.clean.filter = Filter::All;
                this.clean_go(Page::Play, HomeTab::Overview);
            }));
        }
        let new = item("clean-new-instance", tr("New instance"), "", false, &t);
        let edit = item(
            "clean-edit-instance",
            tr("Instance settings"),
            "",
            false,
            &t,
        );
        let menu = self
            .clean_popover(Menu::Instance, 280., cx)
            .child(rows)
            .child(rule())
            .child(self.clean_act(new, cx, |this, _, _| this.open_instance_dialog(None)))
            .child(self.clean_act(edit, cx, |this, _, _| {
                if let Some(i) = this.selected_instance().cloned() {
                    this.open_instance_sheet(i, glass_sheet::SheetTab::General);
                }
            }));
        Some(under(menu, false))
    }

    fn clean_account_menu(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.clean.menu != Menu::Account {
            return None;
        }
        let t = self.theme;
        let mut menu = self.clean_popover(Menu::Account, 260., cx);
        let now = self.accounts.selected().map(|a| a.uuid.clone());
        let players = self.players();
        if players.len() > 1 || now.is_none() {
            for (i, row) in players.into_iter().enumerate() {
                let on = Some(&row.uuid) == now.as_ref();
                let note = if row.needs_sign_in { tr("Sign in") } else { "" };
                let line = item(format!("clean-player-{i}"), row.name, note, on, &t);
                menu =
                    menu.child(self.clean_act(line, cx, move |this, _, _| this.play_as(&row.uuid)));
            }
        }
        if now.is_none() {
            let line = item("clean-sign-in", tr("Sign in with Microsoft"), "", true, &t);
            menu = menu.child(self.clean_act(line, cx, |this, _, _| this.start_sign_in()));
        }
        let line = item("clean-accounts", tr("Manage accounts"), "", false, &t);
        menu = menu
            .child(self.clean_act(line, cx, |this, _, _| {
                this.go(Page::Settings);
            }))
            .child(rule());
        let mut pages = Vec::new();
        if self.window_width < 1000. && self.wardrobe_shown() {
            pages.push((tr("Wardrobe"), Page::Wardrobe));
            pages.push((tr("Shop"), Page::Shop));
        }
        pages.push((tr("Your servers"), Page::Servers));
        pages.push((tr("Settings"), Page::Settings));
        for (label, page) in pages {
            let line = item(format!("clean-page-{label}"), label, "", false, &t);
            menu = menu.child(self.clean_act(line, cx, move |this, _, _| this.go(page)));
        }
        let links = [
            ("discord", "Discord", self.links.discord.clone()),
            ("docs", tr("Documentation"), self.links.docs.clone()),
            ("roadmap", tr("Roadmap"), self.links.roadmap.clone()),
            ("website", tr("Website"), self.links.website.clone()),
            ("sponsor", tr("Sponsor"), self.links.sponsor.clone()),
        ];
        if links.iter().any(|(_, _, url)| !url.is_empty()) {
            menu = menu.child(rule());
        }
        for (key, label, url) in links {
            if !url.is_empty() {
                let line = item(format!("clean-link-{key}"), label, "", false, &t);
                menu = menu.child(self.clean_act(line, cx, move |_, _, cx| cx.open_url(&url)));
            }
        }
        Some(under(menu, true))
    }

    fn clean_version_menu(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.clean.menu != Menu::Version {
            return None;
        }
        let instance = self.selected_instance()?.clone();
        let t = self.theme;
        let mut menu = self.clean_popover(Menu::Version, 280., cx);
        let to = instance.clone();
        let line = item("clean-version", tr("Change version"), "", false, &t);
        menu = menu.child(self.clean_act(line, cx, move |this, _, _| {
            this.open_instance_sheet(to.clone(), glass_sheet::SheetTab::Installation);
        }));
        if let Some(tag) = self.whats_new_tag().filter(|_| instance.java.is_none()) {
            let line = item("clean-whats-new", tr("What's new"), "", false, &t);
            menu = menu.child(self.clean_act(line, cx, move |this, _, _| {
                this.whats_new_open = Some(std::iter::once(tag.clone()).collect());
                this.go(Page::Versions);
            }));
        }
        let to = instance.clone();
        let line = item("clean-settings", tr("Instance settings"), "", false, &t);
        menu = menu.child(self.clean_act(line, cx, move |this, _, _| {
            this.open_instance_sheet(to.clone(), glass_sheet::SheetTab::General);
        }));
        let folder = instance.home.clone();
        let line = item("clean-folder", tr("Open folder"), "", false, &t);
        menu = menu.child(self.clean_act(line, cx, move |_, _, cx| {
            if let Err(e) = std::fs::create_dir_all(&folder) {
                eprintln!("could not make {}: {e}", folder.display());
            }
            crate::glass_toast::open(cx, &folder);
        }));
        let line = item("clean-log", tr("Log"), "", false, &t);
        menu = menu.child(self.clean_act(line, cx, |this, _, _| {
            this.clean_go(Page::Play, HomeTab::Console);
        }));
        menu = menu.child(rule());
        let ready = match instance.java {
            Some(_) => self.can_join_selected(),
            None => self.can_start_selected(),
        };
        if ready && self.clean_entry().is_some() {
            let line = item("clean-title", tr("Open the title screen"), "", false, &t);
            menu = menu.child(self.clean_act(line, cx, |this, _, _| {
                this.clean.title_screen = true;
                this.play();
                this.clean.title_screen = false;
            }));
        }
        if ready && self.clean.update {
            let line = item("clean-skip", tr("Play without updating"), "", false, &t);
            menu = menu.child(self.clean_act(line, cx, |this, _, _| this.play()));
        }
        if instance.java.is_none() {
            if let Some(tag) = self.selected().cloned() {
                let idle = !self.preparing
                    && self.client.is_none()
                    && self.starting_client.is_none()
                    && self.pending_build_import.is_none();
                if idle {
                    let label = if backend::is_prepared(&tag) {
                        tr("Prepare again")
                    } else {
                        tr("Prepare")
                    };
                    let line = item("clean-prepare", label, "", false, &t);
                    menu = menu.child(self.clean_act(line, cx, |this, _, _| {
                        this.prepare(backend::MinecraftFrom::Install);
                    }));
                }
            }
            let line = item(
                "clean-minecraft",
                tr("Choose the Minecraft folder"),
                "",
                false,
                &t,
            );
            menu = menu.child(self.clean_act(line, cx, |this, _, cx| this.choose_folder(cx)));
        }
        let command = glass_home::launch_command(&instance.id);
        let line = item(
            "clean-command",
            tr("Copy the launch command"),
            "",
            false,
            &t,
        );
        menu = menu.child(self.clean_act(line, cx, move |_, _, cx| {
            copy_to_clipboard(cx, gpui::ClipboardItem::new_string(command.clone()));
        }));
        Some(under(menu, false))
    }

    pub(super) fn clean_home(
        &mut self,
        tag: &str,
        version: &str,
        prepared: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(instance) = self.selected_instance().cloned() else {
            return div();
        };
        self.load_worlds(instance.home.clone(), cx);
        self.load_servers(instance.home.clone(), cx);
        self.ping_servers(cx);
        let java = instance.java.is_some();
        let play = self.play_group(tag, prepared || java, cx);
        let entry = self.clean_entry();
        let stage = self.clean_stage(cx);
        let title = self.clean_title(&instance, entry.as_ref(), version, cx);
        div()
            .flex()
            .flex_col()
            .child(stage)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(24.))
                    .pt(px(28.))
                    .pb(px(28.))
                    .child(title)
                    .child(play.flex_none()),
            )
            .children(self.prepare_notice(cx).map(|n| n.mb(px(20.))))
            .children(self.held_notice(cx).map(|n| n.mb(px(20.))))
            .children(
                self.client_error
                    .clone()
                    .map(|error| glass_home::play_notice(error, &self.theme).mb(px(20.))),
            )
    }

    fn clean_title(
        &mut self,
        instance: &horizon_launcher::instances::Instance,
        entry: Option<&Entry>,
        version: &str,
        cx: &mut Context<Self>,
    ) -> Div {
        let (size, line_height) = name_size(column(self.window_width));
        let (name, kind) = match entry {
            Some(Entry::World(w)) => (w.name.clone(), tr(w.mode).to_owned()),
            Some(server @ Entry::Server(_, s)) => (self.clean_name(server), s.ip.clone()),
            None => (instance.name.clone(), String::new()),
        };
        let played = match entry {
            Some(_) => None,
            None => self.clean_played(instance),
        };
        let line = div().relative().flex().items_center().mt(px(6.)).h(px(23.));
        let line = if self.preparing {
            let now = home::Preparation::current();
            let label = now.label(version, self.prepare_log.back());
            line.child(
                ui::tabular(ui::words(15., MUTED))
                    .min_w_0()
                    .truncate()
                    .child(label),
            )
        } else {
            let (label, old) = match self.minecraft_chip(instance) {
                Some((label, old)) => (label, old.is_some()),
                None => (self.sheet_version(instance), false),
            };
            let pick = self
                .clean_opener("clean-pick", label, BODY, Menu::Version, cx)
                .when(old, |d| {
                    d.text_color(ui::warn())
                        .tooltip(ui::tip(tr("Change the version in instance settings")))
                });
            line.when(!kind.is_empty(), |d| {
                d.child(ui::words(15., MUTED).min_w_0().truncate().child(kind))
                    .child(ui::words(15., MUTED).flex_none().px(px(12.)).child("·"))
            })
            .child(
                div()
                    .relative()
                    .flex_none()
                    .child(pick)
                    .children(self.clean_version_menu(cx)),
            )
            .children(played.map(|played| {
                ui::tabular(ui::words(15., MUTED))
                    .min_w_0()
                    .truncate()
                    .child(format!("  ·  {played}"))
            }))
        };
        div()
            .flex_1()
            .min_w_0()
            .child(
                ui::words(size, PAPER)
                    .line_height(px(line_height))
                    .font_weight(FontWeight::MEDIUM)
                    .truncate()
                    .child(name),
            )
            .child(line)
    }

    fn clean_stage(&mut self, cx: &mut Context<Self>) -> Div {
        let width = column(self.window_width);
        let height = stage_height(self.clean.height, self.clean_entries().len());
        let logo = self.horizon_logo(PLATE_LOGO);
        let name = self.accounts.selected().map(|a| a.name.clone().into());
        self.load_kit();
        let choices = self.clean.choices;
        let kit = self.clean.kit.as_ref();
        let font = kit.and_then(|kit| kit.font.clone());
        let props = kit.and_then(|kit| kit.props.clone());
        let sounds = kit
            .filter(|_| choices.stories && choices.sounds)
            .map(|kit| kit.from.clone());
        let tall = height - PLATE_ROOM;
        let scene = Scene {
            skin: self.clean_skin(),
            act: self.clean.act,
            still: motion::still(),
            festive: self.clean_festive(),
            plate: name.map(|name| Plate { name, logo, font }),
            props,
            unit: tall / clean_player::UNITS / width,
            stories: choices.stories,
            effects: choices.effects,
            sounds,
        };
        let player = self
            .clean
            .player
            .get_or_insert_with(|| cx.new(|_| Player::new()))
            .clone();
        let handed = player.clone();
        cx.defer(move |cx| handed.update(cx, |p, cx| p.set(scene, cx)));
        let floor = div()
            .absolute()
            .bottom_0()
            .left_0()
            .w_full()
            .h(px(1.))
            .bg(ui::color(LINE));
        div().relative().w_full().h(px(height)).child(floor).child(
            div()
                .absolute()
                .bottom(px(-clean_player::sole(tall)))
                .left_0()
                .w_full()
                .h(px(tall))
                .child(player),
        )
    }

    fn load_kit(&mut self) {
        let from = self.game_resources();
        if self.clean.kit.as_ref().is_some_and(|kit| kit.from == from) {
            return;
        }
        let file = from.join("assets/minecraft/textures/font/ascii.png");
        let read = instances::read_capped(&file, 1 << 20).ok();
        let font = read.and_then(|png| image::load_from_memory(&png).ok());
        self.clean.kit = Some(Kit {
            font: font.map(|font| Arc::new(font.to_rgba8())),
            props: Props::load(&from).map(Arc::new),
            from,
        });
    }

    pub(super) fn clean_look_again(&mut self) {
        let whole = |kit: &Kit| kit.font.is_some() && kit.props.is_some();
        self.clean.kit = self.clean.kit.take().filter(whole);
    }

    pub(super) fn clean_save(&mut self) -> Result<(), String> {
        if self.clean.unsaved {
            self.clean.choices.save()?;
            self.clean.unsaved = false;
        }
        Ok(())
    }

    pub(super) fn clean_festive(&self) -> bool {
        let today = chrono::Local::now().date_naive();
        self.clean.choices.holiday && clean_festive::season(today)
    }

    pub(super) fn clean_snows(&self) -> bool {
        self.theme.clean && self.clean_festive() && !self.settings.performance() && !motion::still()
    }

    fn choice_row(
        &self,
        id: &'static str,
        [title, about]: [&'static str; 2],
        of: Which,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut choices = self.clean.choices;
        let switch = crate::switch(id, *of(&mut choices), &self.theme);
        ui::setting_row(
            tr(title),
            Some(div().child(tr(about)).into_any_element()),
            Some(
                switch
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let on = of(&mut this.clean.choices);
                        *on = !*on;
                        this.clean.unsaved = true;
                        this.save_settings();
                        cx.notify();
                    }))
                    .into_any_element(),
            ),
        )
    }

    pub(super) fn clean_rows(&self, cx: &mut Context<Self>) -> Vec<Div> {
        const HOLIDAY_ROW: [&str; 2] = [HOLIDAY, "Snow and a Santa hat, until 4 January."];
        const STORIES_ROW: [&str; 2] = [
            STORIES,
            "Now and then your character tames a wolf, fights a zombie or gets into other trouble.",
        ];
        const SOUNDS_ROW: [&str; 2] = [
            SOUNDS,
            "Minecraft's own sounds. Silent while another window is in front.",
        ];
        const EFFECTS_ROW: [&str; 2] = [EFFECTS, "Smoke, hearts, sparks and explosions."];
        let all: [(&'static str, [&'static str; 2], Which); 4] = [
            ("holiday", HOLIDAY_ROW, |c| &mut c.holiday),
            ("stories", STORIES_ROW, |c| &mut c.stories),
            ("story-sounds", SOUNDS_ROW, |c| &mut c.sounds),
            ("story-effects", EFFECTS_ROW, |c| &mut c.effects),
        ];
        all.into_iter()
            .filter(|(_, [title, _], _)| !self.clean_hides(title))
            .map(|(id, words, of)| self.choice_row(id, words, of, cx))
            .collect()
    }

    pub(super) fn clean_hides(&self, setting: &str) -> bool {
        let season = clean_festive::season(chrono::Local::now().date_naive());
        hidden(
            setting,
            self.theme.clean,
            self.clean.choices.stories,
            season,
        )
    }

    fn clean_skin(&mut self) -> Skin {
        let account = self.accounts.selected();
        let who = account.map(|a| a.uuid.clone());
        if let Some((read, whose, skin)) = &self.clean.skin {
            if read.elapsed() < SKIN_AGE && *whose == who {
                return skin.clone();
            }
        }
        let resources = self.game_resources();
        let own = account.and_then(|a| wardrobe_page::skin(a, &resources));
        let (texture, slim) = own.unwrap_or_else(|| (wardrobe_page::stand_in_skin(), true));
        let skin = match self.clean.skin.take() {
            Some((.., kept)) if kept.slim == slim && kept.texture.rgba == texture.rgba => kept,
            _ => Skin { texture, slim },
        };
        self.clean.skin = Some((Instant::now(), who, skin.clone()));
        skin
    }

    pub(super) fn clean_places(&mut self, cx: &mut Context<Self>) -> Div {
        let entries = self.clean_entries();
        let mut body = div().flex().flex_col().child(self.clean_bar(cx));
        match self.worlds.done.clone() {
            Some(Ok((message, zip))) => {
                let open = zip.map(|zip| {
                    let dir = zip.parent().map(Path::to_path_buf).unwrap_or(zip);
                    ui::quiet("world-backups", tr("Open backups"), 36., &self.theme)
                        .on_click(move |_, _, cx| crate::glass_toast::open(cx, &dir))
                });
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(20.))
                        .pb(px(14.))
                        .child(ui::words(15., MUTED).min_w_0().truncate().child(message))
                        .children(open),
                );
            }
            Some(Err(e)) => body = body.child(self.clean_problem(e)),
            None => {}
        }
        if let Some(e) = self.multiplayer.error.clone() {
            body = body.child(self.clean_problem(e));
        }
        if self.multiplayer.adding {
            body = body.child(self.clean_adding(cx));
        }
        let list = div().border_t_1().border_color(ui::color(LINE));
        if entries.is_empty() {
            let line = match self.clean.filter {
                Filter::Servers => tr("No servers saved in this instance."),
                _ => tr("No worlds yet. Make one in the game and it shows up here."),
            };
            return body.child(list.child(ui::empty().child(line)));
        }
        let now = self.clean_entry().map(|e| e.target());
        let kept: Vec<bool> = entries
            .iter()
            .map(|e| {
                let key = e.key();
                Some(e.target()) == now
                    || self.list_menu.as_ref().is_some_and(|(k, _)| *k == key)
                    || matches!(e, Entry::World(w) if self.worlds.busy.as_ref() == Some(&w.folder))
            })
            .collect();
        let (cull, scroll) = (self.worlds.cull.clone(), self.content_scroll.handle.clone());
        let rows = cull.column(
            &scroll,
            entries.len(),
            0.,
            |i| kept[i],
            |i| {
                let entry = &entries[i];
                let row = self.clean_row(entry, Some(entry.target()) == now, cx);
                let packs = match entry {
                    Entry::World(w) => self
                        .world_packs_panel(w, cx)
                        .map(IntoElement::into_any_element),
                    Entry::Server(..) => None,
                };
                div().flex().flex_col().child(row).children(packs)
            },
        );
        body.child(list.child(rows))
    }

    fn clean_problem(&self, text: String) -> Div {
        ui::words(15., MUTED)
            .text_color(ui::danger())
            .pb(px(14.))
            .child(text)
    }

    fn clean_adding(&mut self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .items_center()
            .gap(px(24.))
            .pb(px(20.))
            .child(self.field(
                servers_page::Field::ServerName,
                "Minecraft Server",
                220.,
                cx,
            ))
            .child(self.field(
                servers_page::Field::ServerAddress,
                "play.example.com",
                300.,
                cx,
            ))
            .child(
                ui::word("server-save", tr("Add"), true).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.add_server();
                        cx.notify();
                    },
                )),
            )
            .child(
                ui::word("server-add-cancel", tr("Cancel"), false).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.multiplayer.adding = false;
                        this.multiplayer.error = None;
                        cx.notify();
                    },
                )),
            )
    }

    fn clean_bar(&mut self, cx: &mut Context<Self>) -> Div {
        let filter = self.clean.filter;
        let filters = [
            (tr("All"), Filter::All, 0),
            (tr("Worlds"), Filter::Worlds, self.clean_worlds().len()),
            (tr("Servers"), Filter::Servers, self.clean_servers().len()),
        ]
        .map(|(label, to, count)| {
            ui::word(format!("clean-filter-{to:?}"), label, filter == to)
                .flex()
                .gap(px(7.))
                .when(count > 0, |d| {
                    d.child(ui::tabular(ui::words(15., MUTED)).child(count.to_string()))
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if this.clean.filter != to {
                        this.clean.filter = to;
                        this.worlds.cull.reset();
                    }
                    cx.notify();
                }))
        });
        let bar = div()
            .flex()
            .items_center()
            .gap(px(24.))
            .h(px(46.))
            .pb(px(14.))
            .child(div().flex().flex_1().gap(px(24.)).children(filters));
        if self.clean.joining {
            return bar.child(self.clean_join(cx));
        }
        bar.child(
            ui::word("server-add", tr("Add server"), false).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    this.multiplayer.adding = !this.multiplayer.adding;
                    this.multiplayer.error = None;
                    if this.multiplayer.adding {
                        this.servers.focus_soon = Some(servers_page::Field::ServerAddress);
                    }
                    cx.notify();
                },
            )),
        )
        .child(
            ui::word("clean-join-open", tr("Join with a code or address"), false).on_click(
                cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.clean.joining = true;
                    window.focus(&this.friend_focus, cx);
                    cx.notify();
                }),
            ),
        )
    }

    fn clean_join(&mut self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let focused = self.friend_focused;
        let field = div()
            .id("friend-code")
            .track_focus(&self.friend_focus)
            .child(crate::pad_nav::field(&self.friend_focus))
            .flex()
            .items_center()
            .w(px(260.))
            .h(px(32.))
            .overflow_hidden()
            .border_b_1()
            .border_color(ui::color(if focused { PAPER } else { ui::EDGE }))
            .font_family(horizon_theme::glass::FONT)
            .text_size(px(15.))
            .text_color(ui::color(PAPER))
            .cursor_text()
            .child(line_edit::content(
                &self.friend_code,
                &t,
                focused,
                false,
                false,
                "Invite code or address",
            ))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                window.focus(&this.friend_focus, cx);
                cx.notify();
            }))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                match line_edit::handle(&mut this.friend_code, ev, cx) {
                    line_edit::Key::Pass => return,
                    line_edit::Key::Enter => this.clean_join_now(),
                    line_edit::Key::Escape => {
                        this.clean.joining = false;
                        window.blur(cx);
                    }
                    _ => {}
                }
                cx.stop_propagation();
                cx.notify();
            }));
        let field = crate::a11y::text_input(
            "friend-code",
            field,
            tr("Invite code or address"),
            self.friend_code.text().to_string(),
        );
        let field = line_edit::mouse(field, cx, |this| &mut this.friend_code);
        let can = self.can_join_selected() && !self.friend_code.text().trim().is_empty();
        let join = ui::word("join-friend", tr("Join"), can);
        let join = if can {
            join.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.clean_join_now();
                cx.notify();
            }))
        } else {
            join.cursor_default()
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(24.))
            .child(field)
            .child(join)
            .child(
                ui::word("clean-join-cancel", tr("Cancel"), false).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.clean.joining = false;
                        cx.notify();
                    },
                )),
            )
    }

    fn clean_join_now(&mut self) {
        let text = self.friend_code.text().trim().to_owned();
        if text.is_empty() || !self.can_join_selected() {
            return;
        }
        if horizon_friends::invite::parse(&text).is_some() {
            self.join_friend();
        } else if text.contains(['.', ':']) && !text.contains(char::is_whitespace) {
            self.quick_play("--server", text);
        } else {
            self.client_error =
                Some(tr("That isn't an invite code or a server address.").to_owned());
            return;
        }
        self.clean.joining = false;
    }

    fn clean_row(&mut self, entry: &Entry, on: bool, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let key = entry.key();
        let hovered = self.list_hover.as_ref() == Some(&key);
        let open = self.list_menu.as_ref().is_some_and(|(k, _)| *k == key);
        let (name, about, when) = match entry {
            Entry::World(w) => {
                let mut about = vec![tr(w.mode).to_owned()];
                about.extend(w.version.clone());
                let when = if self.worlds.busy.as_ref() == Some(&w.folder) {
                    tr("Working…").to_owned()
                } else {
                    glass_home::last_played(w.last_played)
                };
                (w.name.clone(), about.join(", "), when)
            }
            Entry::Server(_, s) => {
                let when = match self.multiplayer.reach.get(&s.ip) {
                    Some(Reach::Online { players, max }) => trf(
                        "{online} of {max}",
                        &[("online", &players.to_string()), ("max", &max.to_string())],
                    ),
                    Some(Reach::Offline) => tr("Offline").to_owned(),
                    _ => String::new(),
                };
                (self.clean_name(entry), s.ip.clone(), when)
            }
        };
        let join = (self.clean_smp(entry).then(|| self.clean_smp_join(cx))).flatten();
        let cell = |c: u32| ui::words(15., c).flex_1().min_w_0().truncate();
        let target = entry.target();
        let hover = self.list_hover_listener(key.clone(), cx);
        let row = div()
            .id(key.clone())
            .flex()
            .items_center()
            .gap(px(24.))
            .w_full()
            .h(px(51.))
            .pr(px(32.))
            .cursor_pointer()
            .on_hover(hover)
            .child(cell(PAPER).child(name.clone()))
            .child(cell(MUTED).child(about))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_end()
                    .gap(px(20.))
                    .w(px(180.))
                    .child(
                        ui::tabular(ui::words(15., MUTED))
                            .min_w_0()
                            .truncate()
                            .child(when),
                    )
                    .children(join),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener({
                    let key = key.clone();
                    move |this, _: &MouseDownEvent, _, cx| {
                        this.list_menu = Some((key.clone(), false));
                        cx.stop_propagation();
                        cx.notify();
                    }
                }),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                let again = this.clean_entry().map(|e| e.target()) == Some(target.clone());
                let open = event.click_count() == 2 || (event.is_keyboard() && again);
                this.clean_pick((open || !again).then(|| target.clone()));
                if open {
                    this.clean_open();
                }
                cx.notify();
            }));
        let row = match entry {
            Entry::World(w) => {
                let path = w.path.clone();
                row.drag_over::<ExternalPaths>(|s, _, _, _| s.bg(ui::color(LINE)))
                    .on_drop(cx.listener(move |this, paths: &ExternalPaths, _, cx| {
                        this.add_world_packs(path.clone(), paths.paths().to_vec());
                        cx.stop_propagation();
                        cx.notify();
                    }))
            }
            Entry::Server(..) => row,
        };
        let row = crate::a11y::role(key.clone(), keyboard(row, &t), gpui::Role::ListItem);
        let row = crate::a11y::A11yName::a11y_name(row, name).aria_selected(on);
        let more = self.clean_more(entry, key, on || hovered || open, cx);
        div()
            .relative()
            .border_b_1()
            .border_color(ui::color(LINE))
            .children((on || hovered || open).then(|| {
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(-16.))
                    .right(px(-16.))
                    .bg(ui::color(if on { RAISED } else { HOVER }))
            }))
            .child(div().relative().child(row))
            .child(more)
    }

    fn clean_open(&mut self) {
        let ready = match self.selected_instance().map(|i| i.java.is_some()) {
            Some(true) => self.can_join_selected(),
            _ => self.can_start_selected(),
        };
        if ready && self.clean_blocked().is_none() {
            self.play();
        }
    }

    fn clean_more(
        &mut self,
        entry: &Entry,
        key: SharedString,
        shown: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let t = self.theme;
        let open = self.list_menu.as_ref().is_some_and(|(k, _)| *k == key);
        let id = SharedString::from(format!("{key}-more"));
        let hover = self.list_hover_listener(key.clone(), cx);
        let button = div()
            .id(id.clone())
            .flex()
            .items_center()
            .justify_center()
            .w(px(24.))
            .h(px(51.))
            .cursor_pointer()
            .child(ui::icon(
                "more-vertical",
                16.,
                ui::color(if shown { PAPER } else { ui::EDGE }),
            ))
            .on_hover(hover)
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if !this.closed_by_this_press(event) {
                    this.list_menu = match this.list_menu.take() {
                        Some((k, _)) if k == key => None,
                        _ => Some((key.clone(), false)),
                    };
                }
                cx.stop_propagation();
                cx.notify();
            }));
        let button = crate::a11y::control(
            id,
            keyboard(button, &t),
            gpui::Role::Button,
            tr("More for this world"),
        );
        let mut more = div().absolute().top_0().right(px(-11.)).child(button);
        if open {
            let menu = match entry {
                Entry::World(w) => self.world_menu(w, cx).into_any_element(),
                Entry::Server(i, s) => self.clean_server_menu(*i, s, cx).into_any_element(),
            };
            more = more.child(glass_home_lists::world_menu_overlay(menu));
        }
        more
    }

    fn clean_server_menu(
        &mut self,
        i: usize,
        server: &Server,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let t = self.theme;
        let confirm = self.list_menu.as_ref().is_some_and(|(_, c)| *c);
        let (ip, gone) = (server.ip.clone(), server.clone());
        let current = self.multiplayer.current();
        ui::popover(230.)
            .id("server-menu")
            .occlude()
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                this.list_menu = None;
                this.menu_closed_at = Some(event.position);
                cx.notify();
            }))
            .child(
                item("server-menu-copy", tr("Copy address"), "", false, &t).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        this.list_menu = None;
                        copy_to_clipboard(cx, gpui::ClipboardItem::new_string(ip.clone()));
                        cx.notify();
                    },
                )),
            )
            .children(current.then(|| {
                let label = if confirm {
                    tr("Click again to remove")
                } else {
                    tr("Remove")
                };
                item("server-menu-remove", label, "", false, &t)
                    .text_color(ui::danger())
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if confirm {
                            this.list_menu = None;
                            this.remove_server(i, &gone);
                        } else if let Some((_, asked)) = this.list_menu.as_mut() {
                            *asked = true;
                        }
                        cx.notify();
                    }))
            }))
    }

    pub(super) fn clean_settle_tab(&mut self) {
        let filter = match self.home_tab {
            HomeTab::Worlds => Filter::Worlds,
            HomeTab::Multiplayer => Filter::Servers,
            _ => return,
        };
        self.home_tab = HomeTab::Overview;
        self.clean.filter = filter;
        self.worlds.cull.reset();
    }

    pub(super) fn clean_tab(&mut self, cx: &mut Context<Self>) -> Div {
        self.instance_mods_count(cx);
        if self.home_tab == HomeTab::Screenshots {
            if let Some(home) = self.selected_instance().map(|i| i.home.clone()) {
                self.load_worlds(home, cx);
            }
        }
        let words = match self.home_tab {
            HomeTab::Mods => Some(self.clean_mods_words(false, cx)),
            HomeTab::Packs | HomeTab::Shaders => Some(self.clean_words(
                [
                    (tr("Resource packs"), Page::Play, HomeTab::Packs),
                    (tr("Shaders"), Page::Play, HomeTab::Shaders),
                ],
                usize::from(self.home_tab == HomeTab::Shaders),
                cx,
            )),
            _ => None,
        };
        let body = match self.home_tab {
            HomeTab::Mods => Some(self.glass_instance_mods(cx).into_any_element()),
            HomeTab::Packs => self
                .glass_packs(PackKind::Resource, cx)
                .map(IntoElement::into_any_element),
            HomeTab::Shaders => self
                .glass_packs(PackKind::Shader, cx)
                .map(IntoElement::into_any_element),
            HomeTab::Screenshots => self
                .glass_screenshots(cx)
                .map(IntoElement::into_any_element),
            HomeTab::Console => self.glass_console(cx).map(IntoElement::into_any_element),
            HomeTab::Overview | HomeTab::Worlds | HomeTab::Multiplayer => None,
        };
        let title =
            (self.home_tab == HomeTab::Console).then(|| ui::page_head(tr("Log"), "").pt_0());
        div()
            .flex()
            .flex_col()
            .pt(px(20.))
            .children(title)
            .children(words)
            .children(body)
    }

    pub(super) fn clean_mods_words(&self, browsing: bool, cx: &mut Context<Self>) -> Div {
        self.clean_words(
            [
                (tr("Installed"), Page::Play, HomeTab::Mods),
                (tr("Browse"), Page::Mods, HomeTab::Mods),
            ],
            usize::from(browsing),
            cx,
        )
    }

    fn clean_words(
        &self,
        words: [(&'static str, Page, HomeTab); 2],
        on: usize,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex()
            .gap(px(24.))
            .pb(px(20.))
            .children(
                words
                    .into_iter()
                    .enumerate()
                    .map(|(i, (label, page, tab))| {
                        ui::word(format!("clean-word-{i}"), label, i == on).on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                this.clean_go(page, tab);
                                cx.notify();
                            },
                        ))
                    }),
            )
    }
}

fn under(menu: impl IntoElement, right: bool) -> AnyElement {
    deferred(
        div()
            .absolute()
            .top(px(33.))
            .when(right, |d| d.right_0())
            .when(!right, |d| d.left(px(-16.)))
            .child(
                gpui::anchored()
                    .anchor(if right {
                        gpui::Anchor::TopRight
                    } else {
                        gpui::Anchor::TopLeft
                    })
                    .snap_to_window_with_margin(px(8.))
                    .child(menu),
            ),
    )
    .with_priority(2)
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_smp_is_first_and_the_rest_keep_their_order_and_places() {
        let server = |i: usize, ip: &str| {
            let (name, ip) = (ip.to_owned(), ip.to_owned());
            Entry::Server(
                i,
                Server {
                    name,
                    ip,
                    icon: None,
                },
            )
        };
        let list = vec![server(0, "a"), server(1, " Play.Example "), server(2, "b")];
        let places = |list: Vec<Entry>| -> Vec<usize> {
            list.iter()
                .map(|e| match e {
                    Entry::Server(i, _) => *i,
                    Entry::World(_) => usize::MAX,
                })
                .collect()
        };
        assert_eq!(
            places(smp_first(list.clone(), Some("play.example"))),
            [1, 0, 2]
        );
        assert_eq!(
            places(smp_first(list.clone(), Some("gone.example"))),
            [0, 1, 2]
        );
        assert_eq!(places(smp_first(list, None)), [0, 1, 2]);
    }

    #[test]
    fn two_names_for_one_address_stay_two_rows() {
        let server = |name: &str, ip: &str| Server {
            name: name.into(),
            ip: ip.into(),
            icon: None,
        };
        let place =
            |target: &Target, list: &[Server]| target.place(&list.iter().collect::<Vec<_>>());
        let list = [
            server("Survival", "play.example"),
            server("Creative", "play.example"),
            server("Other", "other.example"),
            server("Other", "other.example"),
        ];
        let targets: Vec<Target> = (list.iter().enumerate())
            .map(|(i, s)| Entry::Server(i, s.clone()).target())
            .collect();
        for (i, target) in targets.iter().enumerate() {
            assert_eq!(place(target, &list), Some(i));
            assert_eq!(targets.iter().filter(|t| *t == target).count(), 1);
        }

        let creative = &targets[1];
        let mut moved = list.to_vec();
        moved.swap(0, 1);
        assert_eq!(place(creative, &moved), Some(0));
        let mut renamed = list.to_vec();
        renamed[1].name = "Building".into();
        assert_eq!(place(creative, &renamed), None);
        for gone in 0..2 {
            let mut removed = list.to_vec();
            removed.remove(gone);
            assert_eq!(place(&targets[gone], &removed), None);
            assert_eq!(place(&targets[1 - gone], &removed), Some(0));
        }
    }

    #[test]
    fn a_removed_server_is_not_selected_when_it_is_added_again() {
        let server = |name: &str| Server {
            name: name.into(),
            ip: "play.example".into(),
            icon: None,
        };
        let (survival, creative) = (server("Survival"), server("Creative"));
        let target = Entry::Server(0, survival.clone()).target();
        let mut clean = Clean {
            picked: Some((PathBuf::new(), target)),
            ..Clean::default()
        };
        clean.removed(&creative);
        assert!(clean.picked.is_some());
        clean.removed(&survival);
        assert!(clean.picked.is_none());
    }

    #[test]
    fn a_setting_is_found_only_where_it_is_shown() {
        let all = [HOLIDAY, STORIES, SOUNDS, EFFECTS];
        let shown =
            |clean, stories, season| all.map(|setting| !hidden(setting, clean, stories, season));
        assert_eq!(shown(false, true, true), [false; 4]);
        assert_eq!(shown(true, true, true), [true; 4]);
        assert_eq!(shown(true, false, true), [true, true, false, false]);
        assert_eq!(shown(true, true, false), [false, true, true, true]);
        assert!(!hidden("Blur", false, false, false));
    }

    #[test]
    fn the_stage_takes_the_room_the_list_leaves() {
        assert_eq!(column(1280.), 1120.);
        assert_eq!(column(900.), 836.);
        assert_eq!(column(2560.), 1760.);
        assert_eq!(stage_height(700., 5), LEAST);
        assert_eq!(stage_height(900., 3) - stage_height(900., 4), ROW);
        assert_eq!(stage_height(900., 5), stage_height(900., 40));
        assert_eq!(stage_height(1392., 5), PLAYER + PLATE_ROOM);
    }
}
