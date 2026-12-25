//! The glass look's frame: one sidebar beside every page, with the instance, Play, a row for each
//! thing the instance holds, then the player and Settings. Browse is the other half of those rows:
//! the open one drops down what is installed and what can be found. Hosting a server is with the
//! servers, data packs with the worlds. The lit row is the page's only title.
use super::*;
use crate::glass_ui::{self as ui, white, Tone};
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

/// The room around the sidebar, and over every page.
pub const MARGIN: f32 = 14.;
/// The sidebar's width, and in a small window ([`Launcher::narrow`]).
const SIDEBAR: f32 = 296.;
const SIDEBAR_NARROW: f32 = 250.;
/// The sidebar's own padding.
const PADDING: f32 = 16.;
/// The height of one of a row's ways.
const WAY: f32 = 32.;

/// What drifting particles (Taiga's snow, Hypr Neon's streaks, leaves, petals) keep clear of in a
/// window of `w` by `h`. Home has only its days' names on the sky, down its left: the rest is on
/// plates. Every other page is text all over.
pub fn keep_clear(w: f32, h: f32, home: bool) -> rain::Keep {
    const DAY_NAMES: f32 = 260.;
    let text = if home {
        MARGIN + SIDEBAR + DAY_NAMES
    } else {
        w
    };
    let mut keep = rain::Keep::default();
    keep.0[0] = [0., 0., text, h];
    keep
}

/// Where a press in the sidebar leads.
#[derive(Clone, Copy, PartialEq)]
enum To {
    /// A tab of the instance; Overview is Resume.
    Tab(HomeTab),
    /// Browse, on a kind.
    Find(Find),
    Page(Page),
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

impl Launcher {
    /// The sidebar, and `page` beside it.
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
            .child(self.sidebar_name(room - 90., cx).flex_1().min_w_0());
        let played = (self.selected_instance())
            .map(instances_page::played_line)
            .unwrap_or_default();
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
                .child(
                    ui::text(13.5, FontWeight::NORMAL, ink::STRONG)
                        .mt(px(10.))
                        .child(played),
                )
                .child(div().flex().mt(px(14.)).children(play))
                .child(crate::pad_nav::viewport_scope(rows))
                .child(foot.pt(px(8.))),
        );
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

    /// The instance's name, at the largest size its longest word fits `room` in; it opens the menu
    /// of instances under it.
    fn sidebar_name(&mut self, room: f32, cx: &mut Context<Self>) -> Div {
        let name = (self.selected_instance())
            .map_or_else(|| tr("Horizon").to_string(), |i| i.name.clone());
        let longest = name.split_whitespace().map(|w| w.chars().count()).max();
        let size = (room / (longest.unwrap_or(1) as f32 * 0.58)).clamp(20., 34.);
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

    /// Play for the selected instance, on any page; None while no version is installed.
    fn sidebar_play(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let java = self.selected_instance().is_some_and(|i| i.java.is_some());
        let tag = (self.selected().cloned()).or_else(|| java.then(String::new))?;
        let ready = java || backend::is_prepared(&tag);
        Some(self.play_group(&tag, ready, cx))
    }

    /// Resume, then the instance's tabs, the open one with its ways under it.
    fn sidebar_rows(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let shown = if self.page == Page::Settings {
            self.behind
        } else {
            self.page
        };
        let tab = self.open_home_tab(cx);
        // The row what is drawn belongs to, and what of that row it is.
        let (open, now) = match shown {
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
            let row = div()
                .id(SharedString::from(format!("sidebar-{tab:?}")))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(10.))
                .h(px(38.))
                .pl(px(4.))
                .pr(px(8.))
                .rounded_full()
                .when(lit, |d| d.bg(ui::accent().opacity(0.16)))
                .when(!lit, |d| d.hover(|s| s.bg(white(0.05))))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(30.))
                        .rounded_full()
                        .bg(ui::accent().opacity(0.12))
                        .child(ui::icon(icon, 16., ui::accent_text())),
                )
                .child(
                    ui::text(14.5, FontWeight::SEMIBOLD, ink::FULL)
                        .flex_1()
                        .truncate()
                        .child(name),
                );
            rows = rows
                .child(self.leads(row, To::Tab(tab), cx))
                .children(lit.then(|| self.sidebar_ways(tab, now, cx)).flatten());
        }
        rows
    }

    /// The ways to look at an open tab (what is there, what can be found), dropped down under its
    /// row and in line with it. None for a tab with only itself to show.
    fn sidebar_ways(&self, tab: HomeTab, now: To, cx: &mut Context<Self>) -> Option<AnyElement> {
        let find = |kind| (tr("Browse"), To::Find(kind));
        let installed = (tr("Installed"), To::Tab(tab));
        let ways = match tab {
            HomeTab::Mods => vec![
                installed,
                find(Find::Mod),
                (tr("Modpacks"), To::Find(Find::Modpack)),
            ],
            HomeTab::Packs => vec![installed, find(Find::ResourcePack)],
            HomeTab::Shaders => vec![installed, find(Find::Shader)],
            HomeTab::Worlds => vec![
                (tr("Worlds"), To::Tab(tab)),
                (tr("Data packs"), To::Find(Find::DataPack)),
            ],
            HomeTab::Multiplayer => vec![
                (tr("Join"), To::Tab(tab)),
                (tr("Host"), To::Page(Page::Servers)),
            ],
            HomeTab::Overview | HomeTab::Screenshots | HomeTab::Console => return None,
        };
        let high = ways.len() as f32 * (WAY + 2.) + 6.;
        let list = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .pt(px(4.))
            .children(ways.into_iter().map(|(way, to)| {
                let lit = to == now;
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
                    .when(lit, |d| d.bg(white(0.08)))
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
                    );
                self.leads(el, to, cx)
            }));
        Some(
            div()
                .flex_none()
                .cut_straight()
                .child(list)
                .with_animation(
                    SharedString::from(format!("ways-{tab:?}")),
                    motion::eased(horizon_theme::QUICK),
                    move |d, t| d.h(px(high * t)).opacity(t),
                )
                .into_any_element(),
        )
    }

    /// `el`, leading to `to` when pressed.
    fn leads(&self, el: Stateful<Div>, to: To, cx: &mut Context<Self>) -> Stateful<Div> {
        let el = el
            .cursor_pointer()
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.content_scroll = Scrollbar::default();
                match to {
                    To::Tab(tab) => {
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

    /// The sidebar's foot, `room` px wide: the player at its left, by name where that fits, and
    /// Settings at its right.
    fn sidebar_foot(&mut self, room: f32, cx: &mut Context<Self>) -> Div {
        // The face, the arrow and Settings, with the space around them.
        const REST: f32 = 134.;
        let name = self.who_plays().0;
        let font = horizon_theme::glass::FONT;
        let wide = ui::text_width(cx, &name, font, 14., FontWeight::SEMIBOLD);
        let account = self.sidebar_account(wide > room - REST, cx);
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .child(account)
            .children(self.sidebar_sign_in(cx))
            .child(div().flex_1())
            .child(self.sidebar_settings(cx))
    }

    /// The player, with the menu to switch over it. `tight`: only the face.
    fn sidebar_account(&mut self, tight: bool, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let (name, _) = self.who_plays();
        let face = self.accounts.selected().map(|a| a.uuid.clone());
        let open = self.account_menu;
        // Signed out, the chip is only the face: the sign-in button beside it says it once.
        let signed_in = face.is_some() && !tight;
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
                    if this.closed_by_this_press(event) {
                        return;
                    }
                    this.account_menu = !this.account_menu;
                    if this.account_menu {
                        this.accounts = Accounts::load();
                        this.load_profile_heads();
                    }
                    cx.notify();
                }));
        div()
            .relative()
            .child(keyboard(chip, &t))
            .children(self.glass_account_menu(cx))
    }

    /// Signing in with Microsoft, while nobody is.
    fn sidebar_sign_in(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        self.accounts.selected().is_none().then(|| {
            keyboard(
                div()
                    .id("sidebar-sign-in")
                    .flex()
                    .items_center()
                    .h(px(40.))
                    .px(px(14.))
                    .rounded(px(radius::ROW))
                    .bg(white(fill::BUTTON))
                    .hover(|s| s.bg(white(fill::BUTTON_HOVER)))
                    .cursor_pointer()
                    .child(microsoft::logo(16.))
                    .tooltip(ui::tip(tr("Sign in with Microsoft")))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.start_sign_in();
                        cx.notify();
                    })),
                &self.theme,
            )
        })
    }

    /// Settings, with a dot while the launcher's own update waits.
    fn sidebar_settings(&self, cx: &mut Context<Self>) -> Div {
        let updating = match self.self_update {
            SelfUpdate::Downloading(..) | SelfUpdate::Ready(_) => true,
            SelfUpdate::Stuck(_) => !self.self_update_hidden,
            _ => false,
        };
        div()
            .relative()
            .child(
                ui::icon_button(
                    "sidebar-settings",
                    tr("Settings"),
                    "sliders-horizontal",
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
                        this.go(Page::Wardrobe);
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
            // the menu. Java and modded ones keep their game's or loader's mark.
            None if i.java.is_none() && i.kind != InstanceKind::Port => {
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
