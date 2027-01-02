//! The glass look's frame: one sidebar beside every page, with the instance, Play, a row for each
//! thing the instance holds, then the player and Settings. Browse is the other half of those rows:
//! the open one drops down what is installed and what can be found. Hosting a server is with the
//! servers, data packs with the worlds. The lit row is the page's only title.
use super::*;
use crate::glass_ui::{self as ui, white, Tone};
use glass_sheet::SheetTab;
use gpui::deferred;
use home_tabs::HomeTab;
use horizon_launcher::browser::Kind as Find;
use horizon_launcher::instances::{Icon, Instance, Kind as InstanceKind};
use horizon_theme::glass::{fill, ink, radius};

/// What Play says of an instance's game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowPhase {
    Running,
    Starting,
}

/// The instances whose games run: the one `client_run` names, while its game (`client`) runs.
pub(crate) fn running_ids(client: bool, run: Option<&(String, Instant)>) -> Vec<&str> {
    run.filter(|_| client)
        .map(|(id, _)| id.as_str())
        .into_iter()
        .collect()
}

/// The room around the sidebar, and over every page.
pub const MARGIN: f32 = 14.;
/// The sidebar's width, and in a small window ([`Launcher::narrow`]).
const SIDEBAR: f32 = 264.;
const SIDEBAR_NARROW: f32 = 220.;
/// The sidebar's own padding.
const PADDING: f32 = 16.;
/// The height of one of a row's ways.
const WAY: f32 = 32.;

/// What drifting particles (Taiga's snow, Hypr Neon's streaks, leaves, petals) keep clear of in a
/// window of `w` by `h`. All Home has is on plates; every other page is text all over.
pub fn keep_clear(w: f32, h: f32, home: bool) -> rain::Keep {
    let mut keep = rain::Keep::default();
    if !home {
        keep.0[0] = [0., 0., w, h];
    }
    keep
}

/// The middle of what the sidebar leaves of a window `w` wide.
pub fn page_centre(w: f32, narrow: bool) -> f32 {
    let sidebar = if narrow { SIDEBAR_NARROW } else { SIDEBAR };
    (MARGIN + sidebar + w) / 2.
}

/// Where a press in the sidebar leads.
#[derive(Clone, Copy, PartialEq)]
enum To {
    /// A tab of the instance; Overview is Home.
    Tab(HomeTab),
    /// Browse, on a kind.
    Find(Find),
    Page(Page),
    /// A section of the instance's settings.
    Sheet(SheetTab),
}

/// The tab a kind of Browse belongs to.
fn tab_of(kind: Find) -> HomeTab {
    match kind {
        Find::Mod | Find::Modpack => HomeTab::Mods,
        Find::ResourcePack => HomeTab::Packs,
        Find::Shader => HomeTab::Shaders,
        Find::DataPack => HomeTab::Worlds,
    }
}

/// One of the picker's colours for an instance that has none: always the same one for its id.
fn colour_by_id(id: &str) -> u32 {
    let hash = id
        .bytes()
        .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)));
    let colours = crate::glass_instance::COLOURS;
    colours[hash as usize % colours.len()]
}

/// The colour an instance gives the launcher: the one picked for it, else one by its id; None for
/// Horizon's own instance.
pub(super) fn colour_of(i: &Instance) -> Option<u32> {
    match &i.icon {
        Some(Icon::Colour(hex)) => u32::from_str_radix(hex.trim_start_matches('#'), 16).ok(),
        _ if i.kind == InstanceKind::Default => None,
        _ => Some(colour_by_id(&i.id)),
    }
}

/// The ways to look at a tab: what is there, what can be found. None for one with only itself.
fn ways_of(tab: HomeTab) -> Vec<(&'static str, To)> {
    let find = |kind| (tr("Browse"), To::Find(kind));
    let manage = (tr("Manage"), To::Tab(tab));
    match tab {
        HomeTab::Mods => vec![
            manage,
            find(Find::Mod),
            (tr("Modpacks"), To::Find(Find::Modpack)),
        ],
        HomeTab::Packs => vec![manage, find(Find::ResourcePack)],
        HomeTab::Shaders => vec![manage, find(Find::Shader)],
        HomeTab::Worlds => vec![
            (tr("Worlds"), To::Tab(tab)),
            (tr("Data packs"), To::Find(Find::DataPack)),
        ],
        HomeTab::Multiplayer => vec![
            (tr("Join"), To::Tab(tab)),
            (tr("Host"), To::Page(Page::Servers)),
        ],
        HomeTab::Overview | HomeTab::Screenshots | HomeTab::Console => Vec::new(),
    }
}

/// A row of the sidebar, `lit` while what it leads to is shown. Its light fades over from the row
/// left to the one opened.
fn sidebar_row(id: String, name: &'static str, icon: &'static str, lit: bool) -> Stateful<Div> {
    let glow = motion::settle(&id, lit, horizon_theme::MOVE);
    div()
        .id(SharedString::from(id))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.))
        .h(px(38.))
        .pl(px(4.))
        .pr(px(8.))
        .rounded_full()
        .bg(ui::accent().opacity(0.34 * glow))
        .when(!lit, |d| d.hover(|s| s.bg(white(0.05))))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(30.))
                .rounded_full()
                .bg(ui::accent().opacity(if lit { 1. } else { 0.12 }))
                .child(ui::icon(
                    icon,
                    16.,
                    if lit {
                        gpui::rgb(ui::look().on_accent).into()
                    } else {
                        ui::accent_text()
                    },
                )),
        )
        .child(
            ui::text(14.5, FontWeight::SEMIBOLD, ink::FULL)
                .flex_1()
                .truncate()
                .child(name),
        )
}

/// The lines words of these widths take in `room`; a word wider than that breaks over more.
fn title_lines(words: &[f32], space: f32, room: f32) -> usize {
    let (mut lines, mut used) = (1, 0.);
    for &word in words {
        if used > 0. && used + space + word > room {
            lines += 1;
            used = 0.;
        }
        used += if used > 0. { space + word } else { word };
        while used > room {
            lines += 1;
            used -= room;
        }
    }
    lines
}

impl Launcher {
    /// Whether `event` is the press that just closed a menu from outside it (on the menu's
    /// own button): the button then leaves the menu closed instead of opening it again.
    pub(crate) fn closed_by_this_press(&mut self, event: &ClickEvent) -> bool {
        closed_by_press(self.menu_closed_at.take(), event)
    }

    /// The sidebar, and `page` beside it, or the instance's settings while they are open.
    pub(super) fn glass_frame(&mut self, page: Div, cx: &mut Context<Self>) -> Div {
        self.load_packs();
        let width = if self.narrow() {
            SIDEBAR_NARROW
        } else {
            SIDEBAR
        };
        let room = width - 2. * PADDING;
        let icon = (self.selected_instance().cloned()).map(|i| self.glass_instance_icon(&i, 48.));
        let head = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .children(icon)
            .child(
                self.sidebar_name(room - 90., cx)
                    .flex_1()
                    .min_w_0()
                    .children(self.sidebar_version(cx)),
            );
        let play = self.sidebar_play(cx);
        let rows = self.sidebar_rows(cx);
        let foot = self.sidebar_foot(room, cx);
        let sidebar = crate::glass::plate(28.).w(px(width)).h_full().child(
            div()
                .relative()
                .flex()
                .flex_col()
                .size_full()
                .p(px(PADDING))
                .child(head)
                .child(div().flex().mt(px(14.)).children(play))
                .child(crate::pad_nav::viewport_scope(rows))
                .child(foot.pt(px(8.))),
        );
        let page = match self.instance_sheet(cx) {
            Some(sheet) => crate::pad_nav::viewport_scope(sheet).into_any_element(),
            None => page.into_any_element(),
        };
        div()
            .relative()
            .flex()
            .size_full()
            .child(
                div()
                    .flex_none()
                    .h_full()
                    .p(px(MARGIN))
                    .pr_0()
                    .child(sidebar),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(page),
            )
    }

    /// Whether the window is too small for the whole layout: the sidebar is narrower, and Browse
    /// has no room for a project's details beside the list.
    pub(super) fn narrow(&self) -> bool {
        self.window_width < 1180.
    }

    /// The instance's name, at the largest size it fits `room` in; it opens the menu
    /// of instances under it.
    fn sidebar_name(&mut self, room: f32, cx: &mut Context<Self>) -> Div {
        let name = (self.selected_instance())
            .map_or_else(|| tr("Horizon").to_string(), |i| i.name.clone());
        let font = horizon_theme::glass::DISPLAY_FONT;
        let room = room * 0.97;
        let width = |text: &str| ui::text_width(cx, text, font, 1., FontWeight::BOLD).max(0.1);
        // One line where that is large enough to read as the title, else two.
        let whole = room / width(&name);
        let size = if whole >= 20. {
            whole.min(34.)
        } else {
            let words: Vec<f32> = name.split_whitespace().map(width).collect();
            let fits = |size: f32| title_lines(&words, width(" "), room / size) <= 2;
            (20..=34)
                .rev()
                .map(|s| s as f32)
                .find(|s| fits(*s))
                .unwrap_or(20.)
        };
        let el = div()
            .id("sidebar-name")
            .flex()
            .items_center()
            .gap(px(8.))
            .cursor_pointer()
            .child(ui::title(size, 1.04).min_w_0().line_clamp(2).child(name))
            .child(ui::icon("arrow-down-01", 20., white(ink::BODY)))
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                if this.closed_by_this_press(event) {
                    return;
                }
                this.instance_menu = !this.instance_menu;
                cx.notify();
            }));
        div()
            .child(keyboard(el, &self.theme))
            .child(div().relative().children(self.glass_instance_menu(cx)))
    }

    /// Horizon's build of the selected instance and the Minecraft it plays.
    fn sidebar_plays(&self) -> Option<String> {
        let instance = self.selected_instance()?;
        let Some(tag) = self.version_of(instance) else {
            return Some(tr("No version installed").to_string());
        };
        let build = horizon_launcher::nightly::commit_of(tag)
            .map_or_else(|| self.version_label(tag), str::to_owned);
        Some(match self.minecraft_of_tag(tag) {
            Some(minecraft) => format!("Horizon {build} · {minecraft}"),
            None => format!("Horizon {build}"),
        })
    }

    /// The line under the name, which opens the version menu.
    fn sidebar_version(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let line = self.sidebar_plays()?;
        let text = ui::text(13., FontWeight::NORMAL, ink::QUIET)
            .min_w_0()
            .truncate();
        let trigger = div()
            .id("sidebar-version")
            .flex()
            .items_center()
            .gap(px(4.))
            .cursor_pointer()
            .hover(|s| s.opacity(0.8))
            .child(text.child(line))
            .child(ui::icon("arrow-down-01", 14., white(ink::QUIET)))
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                if !this.closed_by_this_press(event) {
                    this.picker.open = !this.picker.open;
                }
                cx.notify();
            }));
        Some(
            div()
                .relative()
                .mt(px(2.))
                .child(keyboard(trigger, &self.theme))
                .children(self.version_menu(20., cx)),
        )
    }

    /// Play for the selected instance, on any page; None while no version is installed.
    fn sidebar_play(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let tag = self.selected().cloned()?;
        let ready = backend::is_prepared(&tag);
        Some(self.play_group(&tag, ready, cx))
    }

    /// Home, then the instance's tabs and its settings, the open one with its ways under it.
    fn sidebar_rows(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let shown = if self.page == Page::Settings {
            self.behind
        } else {
            self.page
        };
        let tab = self.open_home_tab(cx);
        // The row what is drawn belongs to, and what of that row it is.
        let sheet = self.sheet_open();
        let (open, now) = match shown {
            _ if sheet => (None, To::Sheet(self.sheet_tab)),
            Page::Play => (Some(tab), To::Tab(tab)),
            Page::Mods => (Some(tab_of(self.mods.kind)), To::Find(self.mods.kind)),
            Page::Servers => (Some(HomeTab::Multiplayer), To::Page(shown)),
            _ => (None, To::Page(shown)),
        };
        let mut rows = div()
            .id("sidebar-rows")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap(px(2.))
            .mt(px(14.));
        for (tab, _) in self.home_tab_list(cx) {
            let (name, icon) = glass_home_tabs::tab_label(tab);
            let lit = open == Some(tab);
            let row = sidebar_row(format!("sidebar-{tab:?}"), name, icon, lit);
            rows = rows.child(self.leads(row, To::Tab(tab), cx));
            let ways = ways_of(tab);
            if !ways.is_empty() {
                rows =
                    rows.children(self.sidebar_ways(format!("ways-{tab:?}"), lit, ways, now, cx));
            }
        }
        if self.selected_instance().is_none() {
            return rows;
        }
        let row = sidebar_row(
            "sidebar-instance-settings".into(),
            tr("Instance settings"),
            "pencil-edit-02",
            sheet,
        );
        rows = rows.child(self.leads(row, To::Sheet(SheetTab::General), cx));
        let ways = SheetTab::shown()
            .map(|tab| (tr(tab.about().0), To::Sheet(tab)))
            .collect();
        rows.children(self.sidebar_ways("ways-settings".into(), sheet, ways, now, cx))
    }

    /// The `ways` to look at a row, dropped down under it and in line with it while it is
    /// `open`; they fold away again after.
    fn sidebar_ways(
        &self,
        key: String,
        open: bool,
        ways: Vec<(&'static str, To)>,
        now: To,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let shown = motion::settle(&key, open, horizon_theme::MOVE);
        if shown <= 0. {
            return None;
        }
        let unsaved = self.sheet_changes();
        let high = ways.len() as f32 * (WAY + 2.) + 6.;
        let list = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .pt(px(4.))
            .children(ways.into_iter().map(|(way, to)| {
                let lit = to == now;
                let unsaved = matches!(to, To::Sheet(tab) if unsaved.contains(&tab));
                let el = div()
                    .id(SharedString::from(format!("way-{way}")))
                    .flex()
                    .flex_none()
                    .items_center()
                    .relative()
                    .h(px(WAY))
                    // In line with the row's name, the dot with the middle of its icon.
                    .pl(px(44.))
                    .pr(px(10.))
                    .rounded(px(9.))
                    .bg(white(
                        0.08 * motion::settle(&format!("{key}-{way}"), lit, horizon_theme::MOVE),
                    ))
                    .when(!lit, |d| d.hover(|s| s.bg(white(0.05))))
                    .child(
                        div()
                            .absolute()
                            .left(px(16.))
                            .size(px(6.))
                            .rounded_full()
                            .bg(if lit { ui::accent_text() } else { white(0.25) }),
                    )
                    .child(
                        ui::text(
                            14.,
                            FontWeight::MEDIUM,
                            if lit { ink::FULL } else { ink::BODY },
                        )
                        .flex_1()
                        .truncate()
                        .child(way),
                    )
                    // A section with edits Save has not kept.
                    .when(unsaved, |d| {
                        d.child(
                            div()
                                .flex_none()
                                .size(px(7.))
                                .rounded_full()
                                .bg(ui::accent()),
                        )
                        .tooltip(ui::tip(tr("Not saved yet")))
                    });
                self.leads(el, to, cx)
            }));
        Some(
            div()
                .flex_none()
                .cut_straight()
                .h(px(high * shown))
                .opacity(shown)
                .child(list),
        )
    }

    /// `el`, leading to `to` when pressed.
    fn leads(&self, el: Stateful<Div>, to: To, cx: &mut Context<Self>) -> Stateful<Div> {
        let el = el
            .cursor_pointer()
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if let To::Sheet(tab) = to {
                    if this.sheet_open() {
                        this.sheet_tab = tab;
                    } else if let Some(instance) = this.selected_instance().cloned() {
                        this.open_instance_sheet(instance, tab);
                    }
                    cx.notify();
                    return;
                }
                if !this.leave_sheet() {
                    cx.notify();
                    return;
                }
                this.content_scroll = Scrollbar::default();
                match to {
                    To::Sheet(_) => {}
                    To::Tab(tab) => {
                        // Home's tabs share a page: fade the new one in, as between pages.
                        if this.home_tab != tab && this.page == Page::Play {
                            this.switches += 1;
                        }
                        this.github.open = false;
                        this.home_tab = tab;
                        this.go(Page::Play);
                    }
                    To::Find(kind) => {
                        // A project's page left open gives way to the list.
                        this.mods.browse.open = None;
                        this.mods_set_kind(kind);
                        this.go(Page::Mods);
                    }
                    To::Page(page) => {
                        this.go(page);
                    }
                }
                cx.notify();
            }));
        keyboard(el, &self.theme)
    }

    /// The sidebar's foot, `room` px wide: the player at its left, by name where that fits,
    /// Settings at its right, and the launcher's version under them.
    fn sidebar_foot(&mut self, room: f32, cx: &mut Context<Self>) -> Div {
        // The face, the arrow and Settings, with the space around them.
        const REST: f32 = 134.;
        let name = self.who_plays().0;
        let font = horizon_theme::glass::FONT;
        let wide = ui::text_width(cx, &name, font, 14., FontWeight::SEMIBOLD);
        let account = if self.accounts.selected().is_none() {
            self.sidebar_sign_in(cx)
        } else {
            self.sidebar_account(wide > room - REST, cx)
        };
        let row = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(account)
            .child(div().flex_1())
            .child(self.sidebar_settings(cx));
        let version = trf("Launcher {version}", &[("version", backend::VERSION)]);
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(4.))
            .child(row)
            .child(
                ui::text(11.5, FontWeight::NORMAL, ink::QUIET)
                    .px(px(8.))
                    .truncate()
                    .child(version),
            )
    }

    /// The player, with the menu to switch over it. `tight`: only the face.
    fn sidebar_account(&mut self, tight: bool, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let (name, _) = self.who_plays();
        let face = self.accounts.selected().map(|a| a.uuid.clone());
        let open = self.account_menu;
        let signed_in = !tight;
        let label: SharedString = match &face {
            Some(_) => trf("Switch player: {name}", &[("name", &name)]).into(),
            None => tr("Account menu").into(),
        };
        let chip =
            div()
                .id("account")
                .relative()
                .when(tight, |d| d.tooltip(ui::tip(name.clone())))
                .flex()
                .items_center()
                .gap(px(10.))
                .h(px(40.))
                .pl(px(8.))
                .pr(px(12.))
                .rounded(px(radius::ROW))
                .when(open, |d| d.bg(white(fill::ACTIVE)))
                .when(!open, |d| d.hover(|s| s.bg(white(fill::ROW_HOVER))))
                .cursor_pointer()
                .child(
                    self.profile_heads
                        .draw(face.as_deref(), 26., 7., self.scale, &t),
                )
                .children(signed_in.then(|| {
                    div().flex().flex_col().max_w(px(150.)).child(
                        ui::text(14., FontWeight::SEMIBOLD, ink::FULL)
                            .line_height(px(17.))
                            .truncate()
                            .child(name),
                    )
                }))
                .child(
                    ui::icon("arrow-down-01", 16., white(ink::FAINT))
                        .ml(px(4.))
                        .with_transformation(gpui::Transformation::rotate(gpui::radians(
                            if open { std::f32::consts::PI } else { 0. },
                        ))),
                )
                .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                    this.toggle_account_menu(event, cx);
                }));
        div()
            .relative()
            .child(crate::a11y::control(
                "account",
                keyboard(chip, &t),
                gpui::Role::Button,
                label,
            ))
            .children(self.glass_account_menu(cx))
    }

    /// Signed out, one chip for the player: Sign in with Microsoft, and the arrow to the menu.
    fn sidebar_sign_in(&mut self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let open = self.account_menu;
        let sign_in = div()
            .id("sidebar-sign-in")
            .flex()
            .items_center()
            .gap(px(8.))
            .h_full()
            .pl(px(12.))
            .pr(px(8.))
            .rounded_l(px(radius::ROW))
            .hover(|s| s.bg(white(fill::BUTTON_HOVER)))
            .cursor_pointer()
            .child(microsoft::logo(16.))
            .child(ui::text(14., FontWeight::SEMIBOLD, ink::FULL).child(tr("Sign in")))
            .tooltip(ui::tip(tr("Sign in with Microsoft")))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.start_sign_in();
                cx.notify();
            }));
        let menu = div()
            .id("account")
            .flex()
            .items_center()
            .h_full()
            .px(px(8.))
            .rounded_r(px(radius::ROW))
            .hover(|s| s.bg(white(fill::BUTTON_HOVER)))
            .cursor_pointer()
            .child(
                ui::icon("arrow-down-01", 16., white(ink::FAINT)).with_transformation(
                    gpui::Transformation::rotate(gpui::radians(if open {
                        std::f32::consts::PI
                    } else {
                        0.
                    })),
                ),
            )
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                this.toggle_account_menu(event, cx);
            }));
        div()
            .relative()
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(40.))
                    .rounded(px(radius::ROW))
                    .bg(white(fill::BUTTON))
                    .child(keyboard(sign_in, &t))
                    .child(keyboard(menu, &t)),
            )
            .children(self.glass_account_menu(cx))
    }

    fn toggle_account_menu(&mut self, event: &ClickEvent, cx: &mut Context<Self>) {
        if self.closed_by_this_press(event) {
            return;
        }
        self.account_menu = !self.account_menu;
        if self.account_menu {
            self.accounts = Accounts::load();
            self.load_profile_heads();
        }
        cx.notify();
    }

    /// Settings, with a dot while the launcher's own update waits.
    fn sidebar_settings(&self, cx: &mut Context<Self>) -> Div {
        let updating = self.launcher_update().sidebar().is_some();
        div()
            .relative()
            .child(
                ui::icon_button(
                    "sidebar-settings",
                    tr("Settings"),
                    "settings-02",
                    40.,
                    19.,
                    radius::ROW,
                    false,
                    &self.theme,
                )
                .tooltip(ui::tip(tr("Settings")))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.go(Page::Settings);
                    cx.notify();
                })),
            )
            .when(updating, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(8.))
                        .right(px(8.))
                        .child(ui::dot(Tone::Accent(self.look.accent_soft))),
                )
            })
    }

    /// The menu over the player (`Switch player`): everyone who can play, then Manage accounts and
    /// the wardrobe.
    fn glass_account_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if !self.account_menu {
            return None;
        }
        let t = self.theme;
        let soft = self.look.accent_soft;
        let now = self.accounts.selected().map(|a| a.uuid.clone());
        let mut menu = ui::drop_in("account-menu", ui::popover(250.))
            .id("account-menu")
            .occlude()
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                this.account_menu = false;
                this.menu_closed_at = Some(event.position);
                cx.notify();
            }));
        for (i, row) in self.players().into_iter().enumerate() {
            let chosen = Some(&row.uuid) == now.as_ref();
            let who = row.uuid;
            let id = SharedString::from(format!("account-pick-{i}"));
            menu = menu.child(keyboard(
                track_hover(
                    div()
                        .id(id.clone())
                        .relative()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .h(px(48.))
                        .px(px(10.))
                        .rounded(px(radius::CONTROL))
                        .cursor_pointer()
                        .child(hover_layer(&id, white(0.07), radius::CONTROL, 0.))
                        .child(
                            div()
                                .relative()
                                .size(px(30.))
                                .child(self.profile_heads.draw(
                                    Some(who.as_str()),
                                    30.,
                                    8.,
                                    self.scale,
                                    &t,
                                )),
                        )
                        .child(
                            div()
                                .relative()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    ui::text(14., FontWeight::MEDIUM, ink::FULL)
                                        .truncate()
                                        .child(row.name),
                                )
                                .child(
                                    ui::text(12., FontWeight::NORMAL, ink::FAINT)
                                        .when(row.needs_sign_in, |d| d.text_color(ui::warn()))
                                        .truncate()
                                        .child(row.subtitle),
                                ),
                        )
                        .when(chosen, |d| {
                            d.child(ui::icon("tick-02", 16., ui::color(soft)).relative())
                        })
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.play_as(&who);
                            cx.notify();
                        })),
                    id,
                ),
                &t,
            ));
        }
        menu = menu.child(div().mt(px(4.)).child(
            ui::menu_row("account-manage", "user", tr("Manage accounts"), false, &t).on_click(
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.open_settings(glass_settings::ACCOUNTS_SECTION);
                    cx.notify();
                }),
            ),
        ));
        if self.wardrobe_shown() {
            menu = menu.child(
                ui::menu_row("account-wardrobe", "sparkles", tr("Wardrobe"), false, &t).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        if this.leave_sheet() {
                            this.go(Page::Wardrobe);
                        }
                        cx.notify();
                    }),
                ),
            );
        }
        // Sponsoring lives here, not in the bar: it is rarely used and the widest quiet item.
        if !self.links.sponsor.is_empty() {
            let url = self.links.sponsor.clone();
            menu = menu.child(
                ui::menu_row("account-sponsor", "favourite", tr("Sponsor"), false, &t)
                    .on_click(move |_, _, cx| cx.open_url(&url)),
            );
        }
        Some(deferred(
            div().absolute().bottom(px(48.)).left_0().child(menu),
        ))
    }

    /// An instance's icon (`InstanceIcon`), `size` square with no frame: Horizon's mark tile for
    /// Horizon's own instance; else its picture or the block chosen for it, round at 26 %; else
    /// its loader's or Minecraft's mark; else its initial on its colour (the accent when none was
    /// chosen), as `ColorTile` draws it.
    pub(super) fn glass_instance_icon(&mut self, i: &Instance, size: f32) -> AnyElement {
        if i.kind == InstanceKind::Default && i.icon.is_none() {
            return self.horizon_mark(size);
        }
        if let Some(picture) = self.instance_picture(i, size) {
            return instance_icons::centred(picture, size, self.scale).into_any_element();
        }
        let r = px((size * 0.26).round());
        let mut colour = self.look.accent;
        match &i.icon {
            Some(Icon::Colour(hex)) => {
                colour = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(colour);
            }
            Some(Icon::Texture(name)) => {
                if let Some(image) = self.texture_image(name, size) {
                    return gpui::img(image)
                        .flex_none()
                        .size(px(size))
                        .rounded(r)
                        .into_any_element();
                }
            }
            // A Horizon instance with no icon of its own: its initial on a colour of the
            // picker's, the same each time for the same instance, so several read apart in
            // the menu. Ported modpacks keep their loader's mark.
            None if i.kind != InstanceKind::Port => {
                colour = colour_by_id(&i.id);
            }
            None => {
                if let Some(mark) = self.instance_mark(i, size) {
                    return instance_icons::centred(mark, size, self.scale).into_any_element();
                }
            }
        }
        // Bricolage at the optical size a browser would pick for the letter.
        let letter = (size * 0.46).round();
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(size))
            .rounded(r)
            .bg(ui::color(colour))
            .font_family(if letter >= 40. {
                horizon_theme::glass::DISPLAY_FONT
            } else {
                horizon_theme::glass::HEADING_FONT
            })
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(letter))
            .line_height(px(letter))
            .text_color(gpui::white())
            .child(instances_page::initial(&i.name))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With no Browse page to go to, every kind of it belongs to a row.
    #[test]
    fn browse_is_in_the_rows() {
        assert!(tab_of(Find::Modpack) == HomeTab::Mods);
        assert!(tab_of(Find::DataPack) == HomeTab::Worlds);
        assert!(tab_of(Find::ResourcePack) == HomeTab::Packs);
        assert!(tab_of(Find::Shader) == HomeTab::Shaders);
    }
}
