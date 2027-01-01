//! The instance dialog in the glass look (the mockup's `InstanceModal`, horizon-site
//! `components/launcher/instance-modal.tsx`): one plate round at 28 over the dimmed page. On the
//! left, what the instance will be (its icon, name and what it plays); on the right,
//! what it plays, its name and group, and its icon; Cancel and Create at the foot. Dark
//! appearance only: the light look keeps `instance_dialog`.
use super::*;
use crate::glass_ui::{self as ui, white};
use horizon_launcher::instances::{self, Icon, Instance};
use horizon_theme::glass::{fill, ink, radius};
use servers_page::Field;
use std::sync::Arc;

/// Logos offered as icons (the mockup's `LOGO_ICONS`, but Minecraft's, which is Mojang's).
const LOGO_ICONS: [&str; 4] = ["neoforge", "fabric", "quilt", "forge"];
/// The colours offered (`ICON_COLORS`).
pub(super) const COLOURS: [u32; 8] = [
    0x6b4bff, 0x3b82f6, 0x14b8a6, 0x22c55e, 0xeab308, 0xf97316, 0xef4444, 0x8b8a99,
];

/// A choice card (`CHOICE`): round at 16, white at 12 % when chosen, else 4 %, 7 % under the
/// pointer.
pub(super) fn choice(id: impl Into<SharedString>, on: bool, t: &Theme) -> Stateful<Div> {
    keyboard(
        div()
            .id(id.into())
            .relative()
            .flex()
            .rounded(px(radius::POPOVER))
            .cursor_pointer()
            .bg(white(if on { fill::ACTIVE } else { 0.04 }))
            .when(!on, |d| {
                d.child(ui::back_tint(radius::POPOVER, white(0.03)))
            }),
        t,
    )
}

/// A choice's two lines: its title at 15 px, semibold, its note at 13 px.
pub(super) fn choice_text(title: impl Into<SharedString>, note: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .child(
            ui::text(15., FontWeight::SEMIBOLD, ink::FULL)
                .truncate()
                .child(title.into()),
        )
        .child(
            ui::text(13., FontWeight::NORMAL, ink::QUIET)
                .line_height(px(18.))
                .child(note.into()),
        )
}

/// A `Section`: its title at 13 px, white at 60 %, anything `aside` at its right, then `body`.
pub(super) fn section(title: SharedString, aside: Option<Div>, body: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_none()
        .child(
            div()
                .flex()
                .items_end()
                .justify_between()
                .gap(px(16.))
                .mb(px(12.))
                .child(ui::text(13., FontWeight::MEDIUM, ink::NOTE).child(title))
                .children(aside),
        )
        .child(body)
}

/// A list's row of choices: round at 12, white at 11 % when chosen, 5 % under the pointer.
pub(super) fn list_choice(id: impl Into<SharedString>, on: bool, t: &Theme) -> Stateful<Div> {
    keyboard(
        div()
            .id(id.into())
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(16.))
            .px(px(16.))
            .rounded(px(radius::ROW))
            .cursor_pointer()
            .when(on, |d| d.bg(white(0.11)))
            .when(!on, |d| {
                d.child(ui::back_tint(radius::ROW, white(fill::HOVER)))
            }),
        t,
    )
}

/// The tick at a list row's end, the accent's soft shade, in a 20 px column.
pub(super) fn tick(on: bool, soft: u32) -> Div {
    div()
        .flex()
        .flex_none()
        .justify_center()
        .w(px(20.))
        .children(on.then(|| ui::icon("tick-02", 18., ui::color(soft))))
}

/// A list of rows on white at 4 %, round at 16, scrolling past `max` px.
pub(super) fn list_box(id: &'static str, max: f32) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_col()
        .max_h(px(max))
        .overflow_y_scroll()
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .p(px(6.))
        .rounded(px(radius::POPOVER))
        .bg(white(0.04))
}

/// A tile with a name's initial on `colour` (`ColorTile`), round at 26 %.
pub(super) fn letter_tile(colour: Hsla, name: &str, size: f32) -> Div {
    let letter = (size * 0.46).round();
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size))
        .rounded(px((size * 0.26).round()))
        .bg(colour)
        .font_family(if letter >= 40. {
            horizon_theme::glass::DISPLAY_FONT
        } else {
            horizon_theme::glass::HEADING_FONT
        })
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(letter))
        .line_height(px(letter))
        .text_color(gpui::white())
        .child(instances_page::initial(name))
}

/// An image `size` px square, round at 26 % (`LogoIcon`).
pub(super) fn tile_image(image: Arc<gpui::RenderImage>, size: f32) -> AnyElement {
    gpui::img(image)
        .flex_none()
        .size(px(size))
        .rounded(px((size * 0.26).round()))
        .into_any_element()
}

/// An icon choice (52 px, round at 15): white at 16 % in the accent's ring when chosen, 7 % under
/// the pointer.
fn icon_choice(
    id: impl Into<SharedString>,
    name: impl Into<SharedString>,
    on: bool,
    t: &Theme,
) -> Stateful<Div> {
    let id: SharedString = id.into();
    let el = keyboard(
        div()
            .id(id.clone())
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(52.))
            .rounded(px(15.))
            .cursor_pointer()
            .when(on, |d| d.bg(white(0.16)))
            .when(!on, |d| d.child(ui::back_tint(15., white(0.07)))),
        t,
    );
    crate::a11y::radio(id, el, name, on)
}

impl Launcher {
    pub(super) fn glass_instance_dialog(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        if let Some(d) = &self.instances.dialog {
            // Editing an instance is a page beside the sidebar (`frame.rs`); a new one is this.
            if d.editing.is_some() {
                return None;
            }
            self.instances.leaving = None;
            let p = motion::toward("instance-dialog", true, motion::PAGE);
            return self.new_instance_layer(p, false, cx);
        }
        // Closed: it eases out as it came in, drawn from what it held when it closed.
        let p = motion::toward("instance-dialog", false, motion::PAGE);
        if p <= 0. {
            self.instances.leaving = None;
            return None;
        }
        let ghost = self.instances.leaving.take()?;
        self.instances.dialog = Some(ghost);
        let layer = self.new_instance_layer(p, true, cx);
        self.instances.leaving = self.instances.dialog.take();
        layer
    }

    /// The new-instance dialog over the dimmed launcher, `p` of the way in (0 to 1). `leaving`:
    /// it is easing out, and takes no presses.
    fn new_instance_layer(
        &mut self,
        p: f32,
        leaving: bool,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let d = self.instances.dialog.as_ref()?;
        let busy = d.busy;
        let editing = d
            .editing
            .as_ref()
            .and_then(|id| self.instances.list.iter().find(|i| &i.id == id))
            .cloned();
        let aside = crate::pad_nav::viewport_scope(self.instance_aside(editing.as_ref(), cx));
        let main = self.instance_main(editing.as_ref(), cx);
        let close = cx.listener(move |this, _: &MouseDownEvent, _, cx| {
            if !busy {
                this.instances.close_dialog();
            }
            cx.notify();
        });
        // The scrim fades in and the card rises into place as the dialog opens, and the other way
        // as it closes.
        let shown = p.clamp(0., 1.);
        let card = ui::dialog_plate(radius::MODAL)
            .id("instance-card")
            .occlude()
            .top(px(motion::PAGE_RISE * 2. * (1. - p)))
            .opacity(shown)
            .flex()
            .w_full()
            .max_w(px(1180.))
            .h_full()
            .max_h(px(820.))
            .child(aside)
            .child(main);
        let card = crate::a11y::dialog(
            "instance-card",
            card,
            if editing.is_some() {
                tr("Edit instance")
            } else {
                tr("New instance")
            },
        );
        Some(
            div()
                .id("instance-dialog")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p(px(24.))
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .opacity(shown)
                        .child(ui::scrim_backdrop()),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .bg(ui::scrim())
                        .opacity(shown)
                        .on_mouse_down(gpui::MouseButton::Left, close),
                )
                .child(card)
                // Easing out, it is already closed: a cover takes the presses meant for it.
                .when(leaving, |d| {
                    d.child(div().absolute().top_0().left_0().size_full().occlude())
                }),
        )
    }

    /// The Horizon version an instance plays: the one it keeps, else the one it follows.
    pub(super) fn draft_horizon(&self) -> Option<String> {
        let d = self.instances.dialog.as_ref()?;
        d.pin.clone().or_else(|| self.launcher_version().cloned())
    }

    /// Download a missing pin, or the first available Nightly on a fresh install.
    pub(super) fn draft_download(&self) -> Option<Release> {
        let draft = self.instances.dialog.as_ref()?;
        let tag = draft.pin.clone().or_else(|| {
            self.installed
                .is_empty()
                .then(|| self.horizon_choices().into_iter().next())
                .flatten()
        })?;
        self.release_to_install(&tag)
    }

    /// The Horizon versions the dialog offers (the mockup's `data.nightlies`): see
    /// [`horizon_choices`].
    pub(super) fn horizon_choices(&self) -> Vec<String> {
        let releases = match &self.releases {
            Load::Ready(r) => r.as_slice(),
            _ => &[],
        };
        horizon_choices(releases, &self.installed)
    }

    /// The release to download for the Horizon version `tag`, when it isn't installed.
    pub(super) fn release_to_install(&self, tag: &str) -> Option<Release> {
        let Load::Ready(releases) = &self.releases else {
            return None;
        };
        (!self.installed.iter().any(|t| t == tag))
            .then(|| releases.iter().find(|r| r.tag == tag && r.asset.is_some()))
            .flatten()
            .cloned()
    }

    /// The icon the instance will show, `size` px.
    fn draft_icon(&mut self, editing: Option<&Instance>, name: &str, size: f32) -> AnyElement {
        let Some(d) = self.instances.dialog.as_ref() else {
            return div().into_any_element();
        };
        let d_logo = d.logo;
        let (icon, picture) = (
            d.icon.clone(),
            d.picture
                .as_ref()
                .map(|p| p.as_ref().map(|c| c.png.clone())),
        );
        let image = match picture {
            Some(Some(png)) => {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                png.hash(&mut h);
                self.icon_image(format!("chosen:{:x}", h.finish()), size, false, || {
                    Some(png)
                })
            }
            Some(None) => None,
            None => editing.and_then(|i| self.instance_picture(i, size)),
        };
        if let Some(image) = image {
            // A loader's logo is a tile, round as the others; a picture keeps its own shape.
            return match d_logo {
                Some(_) => tile_image(image, size),
                None => instance_icons::centred(image, size, self.scale).into_any_element(),
            };
        }
        match icon {
            Some(Icon::Colour(hex)) => {
                let rgb = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0);
                letter_tile(ui::color(rgb), name, size).into_any_element()
            }
            Some(Icon::Texture(texture)) => match self.texture_image(&texture, size) {
                Some(image) => tile_image(image, size),
                None => letter_tile(ui::color(self.look.accent), name, size).into_any_element(),
            },
            None => self.horizon_mark(size),
        }
    }

    /// The left column: the instance as it will be.
    fn instance_aside(
        &mut self,
        editing: Option<&Instance>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let t = self.theme;
        let typed = self.servers.value(Field::InstanceName).trim().to_string();
        let name = if typed.is_empty() {
            tr("New instance").to_string()
        } else {
            typed
        };
        let mut summary = match self.draft_horizon() {
            Some(tag) => format!("Horizon · {}", self.version_label(&tag)),
            None => "Horizon".into(),
        };
        let group = self.servers.value(Field::InstanceGroup).trim().to_string();
        if !group.is_empty() {
            summary = format!("{summary} · {group}");
        }
        let icon = self.draft_icon(editing, &name, 88.);
        let note = tr("Its own worlds and packs. Your options and player name come along.");
        // The default instance was removed: the way back to its worlds, where a player who
        // misses it looks to add one.
        let removed = self.instances.removed.clone();
        let busy = self.instances.dialog.as_ref().is_some_and(|d| d.busy);
        let restore = removed.filter(|_| editing.is_none() && !busy).map(|name| {
            keyboard(
                div()
                    .id("instance-restore")
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .p(px(8.))
                    .rounded(px(radius::CONTROL))
                    .cursor_pointer()
                    .child(ui::back_tint(radius::CONTROL, white(fill::ROW_HOVER)))
                    .child(ui::icon("refresh", 18., white(ink::BODY)).relative())
                    .child(
                        div()
                            .relative()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(
                                ui::text(14., FontWeight::NORMAL, ink::FULL)
                                    .truncate()
                                    .child(trf("Restore {name}", &[("name", &name)])),
                            )
                            .child(
                                ui::text(12.5, FontWeight::NORMAL, ink::NOTE)
                                    .child(tr("You removed it. Its worlds are still here.")),
                            ),
                    ),
                &t,
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.restore_default();
                cx.notify();
            }))
        });
        div()
            .id("instance-aside")
            .flex()
            .flex_col()
            .flex_none()
            .w(px(340.))
            .h_full()
            .p(px(28.))
            .overflow_y_scroll()
            .rounded_l(px(radius::MODAL))
            .bg(white(0.035))
            .child(
                ui::text(13., FontWeight::MEDIUM, ink::QUIET).child(tr(if editing.is_some() {
                    "Edit instance"
                } else {
                    "New instance"
                })),
            )
            .child(crate::a11y::control(
                "aside-instance-icon",
                keyboard(
                    div()
                        .id("aside-instance-icon")
                        .mt(px(24.))
                        .cursor_pointer()
                        .hover(|s| s.opacity(0.85))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.choose_instance_picture(cx);
                        }))
                        .child(icon),
                    &self.theme,
                ),
                gpui::Role::Button,
                tr("Choose image…"),
            ))
            .child(
                div()
                    .mt(px(20.))
                    .truncate()
                    .font_family(horizon_theme::glass::DISPLAY_FONT)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(30.))
                    .line_height(px(32.))
                    .text_color(white(ink::FULL))
                    .child(name),
            )
            .child(
                ui::text(14., FontWeight::NORMAL, ink::MUTED)
                    .mt(px(8.))
                    .child(summary),
            )
            .child(
                ui::text(13., FontWeight::NORMAL, ink::FAINT)
                    .mt(px(16.))
                    .line_height(px(20.))
                    .child(note),
            )
            .child(div().flex_1().min_h(px(32.)))
            .children(restore)
    }
}

/// Every Nightly published with a build for this platform, newest first, then the installed
/// versions that list lacks (older Nightlies, imported builds). Picking one not installed installs
/// it on Create.
pub(super) fn horizon_choices(releases: &[Release], installed: &[String]) -> Vec<String> {
    let published = releases
        .iter()
        .filter(|r| r.nightly.is_some() && r.asset.is_some())
        .map(|r| &r.tag);
    let mut out: Vec<String> = Vec::new();
    for tag in published.chain(installed) {
        if !out.contains(tag) {
            out.push(tag.clone());
        }
    }
    out
}

impl Launcher {
    /// The mockup's three ways to a new instance, over the form: make one here (this dialog),
    /// install a modpack (the Mods page's Modpacks) or import one (a file, or another
    /// launcher's instances, which the Modpacks tab lists).
    fn new_entry(&mut self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let accent = ui::look().accent;
        let card = |id: &'static str, icon: &'static str, title: &str, note: &str, on: bool| {
            let id = SharedString::from(id);
            keyboard(
                track_hover(
                    div()
                        .id(id.clone())
                        .relative()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .gap(px(12.))
                        .p(px(12.))
                        .relative()
                        .rounded(px(radius::LARGE))
                        .cursor_pointer()
                        .when(on, |d| d.bg(ui::color(accent).opacity(0.14)))
                        .when(!on, |d| {
                            d.bg(white(0.035))
                                .child(ui::back_edge(radius::LARGE, 0.025))
                        })
                        .child(
                            div()
                                .flex()
                                .flex_none()
                                .items_center()
                                .justify_center()
                                .size(px(36.))
                                .rounded(px(10.))
                                .bg(white(0.07))
                                .child(ui::icon(
                                    icon,
                                    18.,
                                    if on {
                                        ui::color(accent)
                                    } else {
                                        white(ink::BODY)
                                    },
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .child(
                                    ui::text(14., FontWeight::SEMIBOLD, ink::FULL)
                                        .truncate()
                                        .child(tr(title).to_string()),
                                )
                                .child(
                                    ui::text(12.5, FontWeight::NORMAL, ink::NOTE)
                                        .truncate()
                                        .child(tr(note).to_string()),
                                ),
                        ),
                    id,
                ),
                &t,
            )
        };
        div()
            .flex()
            .gap(px(10.))
            .child(card(
                "entry-custom",
                "plus-sign",
                "Create custom",
                "Pick a version",
                true,
            ))
            .child(
                card(
                    "entry-pack",
                    "package-01",
                    "Install a modpack",
                    "Browse Modrinth and Horizon packs",
                    false,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.instances.close_dialog();
                    this.show_modpack(None);
                    cx.notify();
                })),
            )
            .child(
                card(
                    "entry-import",
                    "download-04",
                    "Import an instance",
                    "A .mrpack or .zip file",
                    false,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.instances.close_dialog();
                    this.show_modpack(None);
                    this.choose_pack(false, cx);
                    cx.notify();
                })),
            )
    }
}

impl Launcher {
    /// A version as a player reads it: the Versions page's name for a build of the game ("Nov 13
    /// update", with its time when another came out that day; its commit stays in the details),
    /// "Imported · 2026-10-30", a developer build's name, or the tag.
    pub(super) fn version_label(&self, tag: &str) -> String {
        if let Some(developer) = horizon_launcher::developer_install::label(tag) {
            return developer;
        }
        // A game built with mods reads as what it was built on: "Nov 13 update, with your mods".
        if native_mods::is_native(tag) {
            return match native_base(tag) {
                Some(base) => trf(
                    "{version}, with your mods",
                    &[("version", &self.version_label(&base))],
                ),
                None => tr("A build with your mods").to_string(),
            };
        }
        match horizon_launcher::nightly::date_of(tag) {
            Some(_) => self.version_name(tag),
            None => build_import::label(tag).unwrap_or_else(|| tag.to_string()),
        }
    }
}

/// The release a native build started from, read once per build: a new build has a new tag.
fn native_base(tag: &str) -> Option<String> {
    thread_local! {
        static BASES: std::cell::RefCell<std::collections::HashMap<String, Option<String>>> =
            Default::default();
    }
    BASES.with(|bases| {
        bases
            .borrow_mut()
            .entry(tag.to_string())
            .or_insert_with(|| native_mods::about(tag).map(|about| about.base))
            .clone()
    })
}

impl Launcher {
    /// The right column: the title, what the instance plays, its name and group, its icon, and
    /// the foot.
    fn instance_main(&mut self, editing: Option<&Instance>, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let Some(d) = self.instances.dialog.as_ref() else {
            return div();
        };
        let (busy, copy, error) = (d.busy, d.copy, d.error.clone());
        let title = match editing {
            Some(i) => trf("Edit {name}", &[("name", &i.name)]),
            None => tr("A new Horizon instance").into(),
        };
        let sub = match editing {
            Some(_) => tr("Changes apply the next time it starts. Worlds stay where they are."),
            None => tr("Name it, pick what it plays, then an icon."),
        };
        // The mockup's `clamp(1.6rem, 2.4vw, 2.1rem)`.
        let size = (self.window_width * 0.024).clamp(25.6, 33.6);
        let head = div()
            .flex()
            .flex_none()
            .items_start()
            .justify_between()
            .gap(px(16.))
            .px(px(36.))
            .pt(px(32.))
            .pb(px(20.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .font_family(horizon_theme::glass::DISPLAY_FONT)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(size))
                            .line_height(px(size * 1.25))
                            .text_color(white(ink::FULL))
                            .child(title),
                    )
                    .child(
                        ui::text(14., FontWeight::NORMAL, ink::NOTE)
                            .mt(px(6.))
                            .child(sub),
                    ),
            )
            .child(
                ui::icon_button(
                    "instance-close",
                    tr("Close"),
                    "cancel-01",
                    36.,
                    18.,
                    radius::CONTROL,
                    false,
                    &t,
                )
                .when(!busy, |b| {
                    b.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.instances.close_dialog();
                        cx.notify();
                    }))
                }),
            );
        let mut body = div()
            .id("instance-body")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(36.))
            .px(px(36.))
            .pb(px(32.))
            .overflow_y_scroll();
        if editing.is_none() {
            body = body.child(self.new_entry(cx));
        }
        // The name first, where focus starts: the version lists below are bounded, so it and
        // the foot's Create are on screen at laptop size without scrolling.
        let name = self
            .field(Field::InstanceName, tr("My instance"), 340., cx)
            .flex_1()
            .min_w_0();
        let group = self
            .field(Field::InstanceGroup, tr("No group"), 340., cx)
            .flex_1()
            .min_w_0();
        body = body.child(section(
            tr("Name and group").into(),
            None,
            div().flex().gap(px(10.)).child(name).child(group),
        ));
        body = body.child(self.horizon_versions(cx));
        if editing.is_none() {
            body = body.child(self.start_from(copy, cx));
        }
        body = body.child(self.icon_choice(editing, cx));
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(head)
            .child(crate::pad_nav::viewport_scope(body))
            .child(self.instance_foot(editing, copy, busy, error, cx))
    }

    /// The foot: where the instance lives, Cancel and Create.
    pub(super) fn instance_foot(
        &mut self,
        editing: Option<&Instance>,
        copy: bool,
        busy: bool,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) -> Div {
        let t = self.theme;
        let place = match editing {
            Some(i) => short(&i.home),
            None => trf(
                "Makes a folder in {path}",
                &[("path", &short(&backend::game_home().join("instances")))],
            ),
        };
        let cancel = keyboard(
            div()
                .id("instance-cancel")
                .relative()
                .flex()
                .items_center()
                .h(px(48.))
                .px(px(20.))
                .rounded(px(radius::ROW))
                .cursor_pointer()
                .font_family(horizon_theme::glass::FONT)
                .text_size(px(15.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(white(ink::BODY))
                .hover(|s| s.text_color(white(ink::FULL)))
                .child(ui::back_tint(radius::ROW, white(fill::ROW_HOVER)))
                .child(div().relative().child(tr("Cancel"))),
            &t,
        );
        let label = match (editing.is_some(), busy) {
            (true, _) => tr("Save changes"),
            (false, true) if copy => tr("Copying…"),
            (false, _) => tr("Create instance"),
        };
        let accent = ui::color(self.look.accent);
        let lit = gpui::hsla(accent.h, accent.s, (accent.l * 1.1).min(1.), 1.);
        let save = keyboard(
            div()
                .id("instance-save")
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .h(px(48.))
                .px(px(32.))
                .rounded(px(radius::LARGE))
                .bg(accent)
                .cursor_pointer()
                .child(ui::back_tint(radius::LARGE, lit))
                .font_family(horizon_theme::glass::FONT)
                .text_size(px(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ui::color(self.look.on_accent))
                .child(div().relative().child(label)),
            &t,
        );
        let buttons = if busy {
            div()
                .flex()
                .gap(px(8.))
                .opacity(0.5)
                .child(cancel)
                .child(save)
        } else {
            div()
                .flex()
                .gap(px(8.))
                .child(cancel.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.instances.close_dialog();
                    cx.notify();
                })))
                .child(save.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.save_instance(cx);
                    cx.notify();
                })))
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .px(px(36.))
            .py(px(20.))
            .rounded_br(px(radius::MODAL))
            .bg(white(0.03))
            // Why Create failed takes the folder's place, by the buttons.
            .child(match error {
                Some(e) => ui::error_line(e),
                None => ui::text(13., FontWeight::NORMAL, ink::FAINT)
                    .min_w_0()
                    .truncate()
                    .child(place),
            })
            .child(buttons.flex_none())
    }

    /// Empty, or a copy of the selected instance.
    fn start_from(&mut self, copy: bool, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let selected = self.selected_instance().cloned();
        let from = selected
            .as_ref()
            .map_or_else(|| "Horizon".into(), |i| i.name.clone());
        let icon = match &selected {
            Some(i) => self.glass_instance_icon(i, 36.),
            None => self.horizon_mark(36.),
        };
        let card = |on: bool, id: &'static str| {
            choice(id, on, &t)
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(px(12.))
                .p(px(16.))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let Some(d) = &mut this.instances.dialog {
                        d.copy = id == "instance-from-copy";
                    }
                    cx.notify();
                }))
        };
        let empty = card(!copy, "instance-from-empty")
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(36.))
                    .rounded(px(radius::CONTROL))
                    .bg(white(fill::BUTTON))
                    .child(ui::icon("plus-sign", 18., white(ink::BODY))),
            )
            .child(choice_text(tr("Empty"), tr("A fresh game folder")));
        let copied = card(copy, "instance-from-copy")
            .child(icon)
            .child(choice_text(
                trf("A copy of {name}", &[("name", &from)]),
                tr("Its mods, worlds and options"),
            ));
        section(
            tr("Start from").into(),
            None,
            div().flex().gap(px(10.)).child(empty).child(copied),
        )
    }

    /// The icons: the instance's own mark, the loaders' logos and the prepared files' blocks and
    /// items, then the colours and Choose image….
    pub(super) fn icon_choice(
        &mut self,
        editing: Option<&Instance>,
        cx: &mut Context<Self>,
    ) -> Div {
        let t = self.theme;
        let (icon, logo, d_picture) = {
            let Some(d) = self.instances.dialog.as_ref() else {
                return div();
            };
            (d.icon.clone(), d.logo, d.picture.clone())
        };
        let has_saved_picture = editing.is_some_and(|i| i.home.join(instances::PICTURE).is_file());
        let file_picture = matches!(&d_picture, Some(Some(_))) && logo.is_none();
        let own_picture = d_picture.is_none() && has_saved_picture;
        let pictured = matches!(&d_picture, Some(Some(_))) || own_picture;
        let typed = self.servers.value(Field::InstanceName).trim().to_string();
        let name = if typed.is_empty() { "N".into() } else { typed };
        let pick = |icon: Option<Icon>| {
            cx.listener(
                move |this: &mut Self, _: &ClickEvent, _, cx: &mut Context<Self>| {
                    if let Some(d) = &mut this.instances.dialog {
                        d.icon = icon.clone();
                        d.picture = Some(None);
                        d.logo = None;
                    }
                    cx.notify();
                },
            )
        };
        let mut first: Vec<AnyElement> = Vec::new();
        if file_picture || has_saved_picture {
            let picture_img = match &d_picture {
                Some(Some(chosen)) => {
                    use std::hash::{Hash, Hasher};
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    chosen.png.hash(&mut h);
                    self.icon_image(format!("chosen:{:x}", h.finish()), 40., false, || {
                        Some(chosen.png.clone())
                    })
                }
                _ => editing.and_then(|i| self.instance_picture(i, 40.)),
            };
            let picture_active = (file_picture || own_picture) && icon.is_none();
            if let Some(image) = picture_img {
                first.push(
                    icon_choice("icon-picture", tr("Instance picture"), picture_active, &t)
                        .child(instance_icons::centred(image, 40., self.scale))
                        .on_click(cx.listener(
                            move |this: &mut Self, _: &ClickEvent, _, cx: &mut Context<Self>| {
                                if picture_active {
                                    this.choose_instance_picture(cx);
                                } else if let Some(d) = &mut this.instances.dialog {
                                    d.icon = None;
                                    d.logo = None;
                                    if has_saved_picture {
                                        d.picture = None;
                                    }
                                    d.error = None;
                                }
                                cx.notify();
                            },
                        ))
                        .into_any_element(),
                );
            }
        }
        let auto = self.horizon_mark(40.);
        first.push(
            icon_choice(
                "icon-auto",
                tr("Automatic"),
                !pictured && icon.is_none(),
                &t,
            )
            .child(auto)
            .on_click(pick(None))
            .into_any_element(),
        );
        // Our grass block, then the loaders' logos: each becomes the instance's picture.
        let mut logos: Vec<(&'static str, Vec<u8>)> =
            vec![("grass", instance_icons::GRASS.to_vec())];
        for id in LOGO_ICONS {
            if let Some(png) = instance_icons::logo_png(id) {
                logos.push((id, png.to_vec()));
            }
        }
        for (id, png) in logos {
            let shown = match id {
                "grass" => self
                    .icon_image("mark:grass".into(), 40., false, || Some(png.clone()))
                    .map(|i| instance_icons::centred(i, 40., self.scale).into_any_element()),
                _ => self.loader_logo(id, 40.).map(|i| tile_image(i, 40.)),
            };
            let Some(shown) = shown else {
                continue;
            };
            first.push(
                icon_choice(
                    format!("icon-logo-{id}"),
                    trf("Logo: {name}", &[("name", id)]),
                    logo == Some(id),
                    &t,
                )
                .child(shown)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let made = instance_icons::chosen(png.clone(), this.scale);
                    if let (Some(d), Some(made)) = (&mut this.instances.dialog, made) {
                        d.picture = Some(Some(made));
                        d.icon = None;
                        d.logo = Some(id);
                        d.error = None;
                    }
                    cx.notify();
                }))
                .into_any_element(),
            );
        }
        for texture in instances_page::TEXTURES {
            let Some(image) = self.texture_image(texture, 40.) else {
                continue;
            };
            let on = !pictured && icon == Some(Icon::Texture(texture.into()));
            first.push(
                icon_choice(
                    format!("icon-{texture}"),
                    trf("Texture: {name}", &[("name", texture)]),
                    on,
                    &t,
                )
                .child(tile_image(image, 40.))
                .on_click(pick(Some(Icon::Texture(texture.into()))))
                .into_any_element(),
            );
        }
        let colours = COLOURS.map(|rgb| {
            let hex = format!("#{rgb:06x}");
            let on = !pictured && icon == Some(Icon::Colour(hex.clone()));
            icon_choice(
                format!("icon-{hex}"),
                trf("Colour {hex}", &[("hex", &hex)]),
                on,
                &t,
            )
            .child(letter_tile(ui::color(rgb), &name, 40.))
            .on_click(pick(Some(Icon::Colour(hex))))
        });
        let choose = ui::quiet_icon(
            "instance-picture",
            Some("image-01"),
            tr("Choose image…"),
            40.,
            &t,
        )
        .ml(px(6.))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.choose_instance_picture(cx);
        }));
        let mut body = div()
            .flex()
            .flex_col()
            .child(div().flex().flex_wrap().gap(px(6.)).children(first))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .mt(px(6.))
                    .children(colours)
                    .child(choose),
            );
        if self.selected().is_none_or(|t| !backend::is_prepared(t)) {
            body = body.child(
                ui::text(13., FontWeight::NORMAL, ink::FAINT)
                    .mt(px(12.))
                    .child(tr("More icons appear after the game is installed.")),
            );
        }
        section(tr("Icon").into(), None, body)
    }
}

#[cfg(test)]
mod tests;
