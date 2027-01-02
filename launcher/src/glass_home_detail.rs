//! The side pane beside Home's Mods, Resource packs and Shaders lists: what the picked row is,
//! what it needs and everything that can be done to it. Dark appearance only.
use super::*;
use crate::a11y::A11yName;
use crate::glass_ui::{self as ui, white};
use glass_home_lists::{danger_button, picture};
use horizon_launcher::browser::{self, installed, SourceId};
use horizon_launcher::packs::{self, Kind as PackKind, Pack};
use horizon_theme::glass::{ink, radius};
use instance_mods::ModRow;

/// The pane's width, and in a narrow window.
const WIDTH: f32 = 300.;
const WIDTH_NARROW: f32 = 252.;

/// The key of a mod's row, which is also what picking it remembers.
pub(super) fn mod_key(row: &ModRow) -> SharedString {
    format!("mod-{}", row.file).into()
}

/// The key of a pack's row.
pub(super) fn pack_key(pack: &Pack) -> SharedString {
    let kind = match pack.kind {
        PackKind::Resource => "resource",
        PackKind::Shader => "shader",
    };
    format!("pack-{kind}-{}", pack.file).into()
}

/// The picked row of `keys`, or the first when the picked one isn't among them (another tab, a
/// filter, a removed row).
pub(super) fn picked_index(
    picked: Option<&SharedString>,
    keys: impl Iterator<Item = SharedString>,
) -> usize {
    let mut keys = keys;
    picked
        .and_then(|picked| keys.position(|key| &key == picked))
        .unwrap_or(0)
}

/// The pane's title block: a picture, the name and a line under it.
fn head(icon: AnyElement, title: &str, under: String) -> Div {
    div()
        .flex()
        .flex_col()
        .child(div().flex().child(icon))
        .child(
            ui::text(18., FontWeight::SEMIBOLD, ink::FULL)
                .mt(px(12.))
                .line_height(px(24.))
                .child(title.to_string()),
        )
        .children((!under.is_empty()).then(|| {
            ui::text(13., FontWeight::NORMAL, ink::QUIET)
                .mt(px(4.))
                .child(under)
        }))
}

fn line(text: String) -> Div {
    ui::text(13., FontWeight::NORMAL, 0.75)
        .mt(px(12.))
        .line_height(px(20.))
        .child(text)
}

fn warning(text: String) -> Div {
    line(text).text_color(ui::warn())
}

fn file_line(name: &str, path: &std::path::Path) -> Div {
    let size = std::fs::metadata(path)
        .ok()
        .filter(|m| m.is_file())
        .map(|m| format!(" · {:.1} MB", m.len() as f64 / 1e6));
    ui::text(12., FontWeight::NORMAL, ink::QUIET)
        .mt(px(16.))
        .child(format!("{name}{}", size.unwrap_or_default()))
}

fn actions() -> Div {
    div().flex().flex_wrap().gap(px(8.)).mt(px(16.))
}

impl Launcher {
    /// Below this width the sidebar, status, switch and pane crowd out the row title.
    pub(super) fn inline_details(&self) -> bool {
        self.window_width < 1024.
    }

    /// The list with the pane beside it, which stays in view as the list scrolls.
    pub(super) fn manage_split(&mut self, list: impl IntoElement, pane: Div) -> Div {
        let width = if self.narrow() { WIDTH_NARROW } else { WIDTH };
        let down = self.manage_sticky.offset(&self.content_scroll.handle);
        div()
            .relative()
            .flex()
            .items_start()
            .gap(px(12.))
            .child(self.manage_sticky.row(&self.content_scroll.handle))
            .child(div().flex().flex_col().flex_1().min_w_0().child(list))
            .child(
                pane.relative()
                    .flex_none()
                    .w(px(width))
                    .top(px(down))
                    .child(self.manage_sticky.panel()),
            )
    }

    /// Picks the row the pane shows; a removal asked about on another row is forgotten.
    pub(super) fn manage_pick(&mut self, key: SharedString) {
        self.manage_picked = if self.inline_details() && self.manage_picked.as_ref() == Some(&key) {
            None
        } else {
            Some(key)
        };
        self.mods.route_open = None;
        self.game_packs.confirm_remove = None;
    }

    fn pane_plate(&self) -> Div {
        div()
            .flex()
            .flex_col()
            .p(px(16.))
            .rounded(px(radius::ROW))
            .bg(white(0.05))
    }

    /// The browser's page of an installed project, and its listing outside.
    fn pane_pages(
        &mut self,
        entry: &installed::Entry,
        mut row: Div,
        cx: &mut Context<Self>,
    ) -> Div {
        let t = self.theme;
        let Some(page) = entry.listing().map(str::to_owned) else {
            return row;
        };
        if let Some(glass_home_mods::ModDestination::Project(project)) =
            glass_home_mods::installed_destination(entry)
        {
            row = row.child(
                ui::quiet("manage-page", tr("Open mod page"), 32., &t).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        this.mods_open_from_home(project.as_ref().clone());
                        cx.notify();
                    },
                )),
            );
        }
        row.child(
            ui::quiet("manage-link", tr("Open link"), 32., &t)
                .on_click(move |_, _, cx| cx.open_url(&page)),
        )
    }

    /// The update offered for an installed project, as the pane's main button.
    fn pane_update(
        &mut self,
        entry: &installed::Entry,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let (source, id) = (entry.source, entry.project.clone());
        let offer = self.mods.update_offer(&(source, id.clone()))?;
        let label = match offer.back {
            true => offer.label(),
            false => trf("Update {version}", &[("version", &offer.number)]),
        };
        let button = ui::solid("manage-update", label, 36., 13., &self.theme).w_full();
        let button = match busy {
            true => button.opacity(0.5).cursor_default(),
            false => button.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.mods_install(crate::mods_page::InstallRequest::Installed(
                    source,
                    id.clone(),
                ));
                cx.notify();
            })),
        };
        Some(div().mt(px(16.)).child(button))
    }

    pub(super) fn mod_pane(&mut self, row: &ModRow, busy: bool, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let entry = row.entry.clone();
        // What the registry says of it; another source only names its authors.
        let known = entry
            .as_ref()
            .filter(|e| e.source == SourceId::Horizon)
            .and_then(|e| browser::horizon::known_project(&e.project));
        let mut author = known.as_ref().map(|p| p.author.clone()).unwrap_or_default();
        if let Some(e) = entry.as_ref().filter(|e| e.source != SourceId::Horizon) {
            if let Some(glass_home_mods::ModDestination::Project(project)) =
                glass_home_mods::installed_destination(e)
            {
                self.mods_ensure_details(&project);
            }
            if let Some(details) = self.mods.browse.cached_details(e.source, &e.project) {
                author = details.authors.join(", ");
            }
        }
        let mut under = Vec::new();
        if !row.version.is_empty() {
            under.push(row.version.clone());
        }
        if !author.is_empty() {
            under.push(trf("by {author}", &[("author", &author)]));
        }
        if let Some(license) = known.as_ref().map(|p| &p.license).filter(|l| !l.is_empty()) {
            under.push(license.clone());
        }
        let icon = self.mod_icon(entry.as_ref(), row.icon.clone(), 52., 12.);
        let mut pane = self
            .pane_plate()
            .child(head(icon.into_any_element(), &row.name, under.join(" · ")))
            .children(row.kind.as_ref().map(|(kind, _)| {
                div().flex().mt(px(8.)).child(self.with_reason(
                    glass_home_mods::kind_pill(*kind).id("manage-kind"),
                    kind.hint(),
                ))
            }))
            .children(known.map(|p| p.summary).filter(|s| !s.is_empty()).map(line))
            .children(row.error.clone().map(warning));

        // What it needs, each said to be there or not.
        let needs: Vec<(String, bool)> = entry
            .iter()
            .flat_map(|e| {
                e.required_deps.iter().filter_map(|id| {
                    (self.mods.installed.iter()).find(|d| d.source == e.source && &d.project == id)
                })
            })
            .map(|d| d.title.clone())
            .filter(|title| !row.missing_deps.contains(title))
            .map(|title| (title, true))
            .chain(row.missing_deps.iter().map(|name| (name.clone(), false)))
            .collect();
        if !needs.is_empty() {
            pane = pane.child(
                ui::text(12., FontWeight::MEDIUM, ink::QUIET)
                    .mt(px(16.))
                    .child(tr("Dependencies")),
            );
            for (name, there) in needs {
                pane = pane.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .mt(px(6.))
                        .child(ui::text(13., FontWeight::NORMAL, 0.85).child(name))
                        .child(
                            ui::text(12., FontWeight::MEDIUM, 1.)
                                .text_color(if there { ui::live() } else { ui::warn() })
                                .child(if there {
                                    tr("Installed")
                                } else {
                                    tr("Missing dependency")
                                }),
                        ),
                );
            }
        }
        if !row.required_by.is_empty() {
            pane = pane.child(line(trf(
                "Needed by {mods}",
                &[("mods", &row.required_by.join(", "))],
            )));
        }
        // What it reaches inside the game: never hidden, it runs as real code.
        if !row.internals.is_empty() {
            pane = pane
                .child(line(trf(
                    "Uses game internals ({count})",
                    &[("count", &row.internals.len().to_string())],
                )))
                .child(
                    ui::text(12., FontWeight::NORMAL, ink::QUIET)
                        .mt(px(4.))
                        .child(row.internals.join(", ")),
                );
        }
        let home = self.mods.home();
        let path = home.join(&row.file);
        // A switched-off jar is renamed to `.disabled`; a native mod keeps its name.
        let disabled = home.join(format!("{}.disabled", row.file));
        let on_disk = if disabled.is_file() {
            disabled
        } else {
            path.clone()
        };
        pane = pane.child(file_line(&row.file, &on_disk));
        if let Some(e) = entry.as_ref().filter(|_| !row.missing) {
            pane = pane.children(self.pane_update(e, busy, cx));
        }
        // A GitHub mod keeps its Update (or Check for updates) and Source.
        if let Some(origin) = row.native.as_ref().and_then(|n| n.origin.as_ref()) {
            let github = self.github_actions(origin, busy || self.github.busy(), cx);
            pane = pane.child(github.mt(px(16.)));
        }

        let mut buttons = actions();
        if let Some(e) = &entry {
            buttons = self.pane_pages(e, buttons, cx);
        }
        if row.native_id().is_some() {
            buttons = buttons.child(
                ui::quiet("manage-log", tr("View build log"), 32., &t).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.native_log_open();
                        cx.notify();
                    },
                )),
            );
        }
        // The confirmation belongs to the row's state when it started: if a missing file comes
        // back meanwhile, the pane asks again before the ordinary Remove, which deletes it.
        let again = match row.missing {
            true => format!("mod-menu:{}:forget", row.file),
            false => format!("mod-menu:{}:remove", row.file),
        };
        let confirming = self.mods.route_open.as_deref() == Some(again.as_str());
        let doomed = row.clone();
        let remove = ui::quiet(
            "manage-remove",
            if confirming {
                tr("Remove for good")
            } else {
                tr("Remove")
            },
            32.,
            &t,
        )
        .a11y_name(trf("Remove {name}", &[("name", &row.name)]))
        .when(confirming, |d| {
            d.text_color(ui::danger()).on_mouse_down_out(cx.listener(
                |this, _: &MouseDownEvent, _, cx| {
                    this.mods.route_open = None;
                    cx.notify();
                },
            ))
        });
        buttons = buttons.child(match busy {
            true => remove.opacity(0.4).cursor_default(),
            false => remove.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if !confirming {
                    this.mods.route_open = Some(again.clone());
                } else {
                    this.mods.route_open = None;
                    if doomed.missing {
                        this.forget_missing_mods(Some(&doomed.file));
                    } else {
                        this.remove_mod_row(&doomed);
                    }
                }
                cx.notify();
            })),
        });
        pane.child(buttons)
            .children((confirming && !row.required_by.is_empty()).then(|| {
                warning(trf(
                    "Required by {mods}. Click again to remove.",
                    &[("mods", &row.required_by.join(", "))],
                ))
            }))
    }

    pub(super) fn pack_pane(
        &mut self,
        pack: &Pack,
        icon: Option<gpui::ImageSource>,
        cx: &mut Context<Self>,
    ) -> Div {
        let t = self.theme;
        let file = format!("{}/{}", pack.kind.folder(), pack.file);
        let entry = self.mods.installed.iter().find(|e| e.file == file).cloned();
        let under = entry
            .as_ref()
            .map(|e| format!("{} · {}", e.number, e.source.label()))
            .unwrap_or_else(|| tr("Local file").to_string());
        let mut pane = self
            .pane_plate()
            .child(head(picture(icon, "package-01"), &pack.title, under))
            .children((!pack.description.is_empty()).then(|| line(pack.description.clone())))
            .children(pack.unsupported.clone().map(warning))
            .child(file_line(&pack.file, &pack.path));
        let busy = self.mods.busy.is_some();
        let running = self.game_running();
        if let Some(e) = entry.as_ref().filter(|_| !running) {
            pane = pane.children(self.pane_update(e, busy, cx));
        }
        let mut buttons = actions();
        if let Some(e) = &entry {
            buttons = self.pane_pages(e, buttons, cx);
        }
        if !running {
            let confirm = (pack.kind, pack.file.clone());
            let remove = if self.game_packs.confirm_remove.as_ref() == Some(&confirm) {
                let gone = pack.clone();
                danger_button(
                    "manage-trash".into(),
                    tr("Click again to remove").into(),
                    &t,
                )
                .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.game_packs.confirm_remove = None;
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let gone = gone.clone();
                    this.pack_action(move |home| {
                        packs::remove(home, &gone)
                            .map(|()| trf("{name} moved to the trash.", &[("name", &gone.title)]))
                    });
                    cx.notify();
                }))
            } else {
                ui::quiet("manage-remove", tr("Remove"), 32., &t)
                    .a11y_name(trf("Remove {name}", &[("name", &pack.title)]))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.game_packs.confirm_remove = Some(confirm.clone());
                        cx.notify();
                    }))
            };
            buttons = buttons.child(remove);
        }
        pane.child(buttons)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pane_keeps_the_picked_row_and_falls_back_to_the_first() {
        let keys = || ["a", "b", "c"].into_iter().map(SharedString::from);
        assert_eq!(picked_index(Some(&"c".into()), keys()), 2);
        assert_eq!(picked_index(Some(&"gone".into()), keys()), 0);
        assert_eq!(picked_index(None, keys()), 0);
    }
}
