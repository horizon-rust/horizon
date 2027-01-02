//! Home's Packs tab in the glass look (the mockup's `Packs`, `launcher-views.tsx`): one `ROW`
//! per resource or shader pack, its picture, "Resource pack · on" and a `Toggle` that turns it on
//! or off. Add pack… and Open folder head the list; packs dropped on it are added. The pane
//! beside it (`glass_home_detail.rs`) describes and removes the picked pack. Dark appearance only.
use super::*;
use crate::a11y::A11yName;
use crate::glass_ui::{self as ui, white};
use glass_home_lists::{danger_line, picture};
use gpui::ExternalPaths;
use horizon_launcher::packs::{self, Kind as PackKind, Pack};
use horizon_theme::glass::{fill, ink, radius};

impl Launcher {
    /// Home's Resource packs or Shaders tab: the selected instance's packs of that `kind`.
    pub(super) fn glass_packs(
        &mut self,
        kind: PackKind,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let t = self.theme;
        let instance = self.selected_instance()?;
        let home = instance.home.clone();
        self.load_packs_list(home.clone(), cx);
        let (resource, shader) = match kind {
            PackKind::Resource => (self.game_packs.resource.clone(), Vec::new()),
            PackKind::Shader => (Vec::new(), self.game_packs.shader.clone()),
        };
        let count = resource.len() + shader.len();
        // The whole tab takes dropped packs, lit as a row under the pointer while one is over it.
        let mut body = div()
            .id("packs")
            .flex()
            .flex_col()
            .rounded(px(radius::ROW))
            .drag_over::<ExternalPaths>(|s, _, _, _| s.bg(white(fill::ROW_HOVER)))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.add_packs(paths.paths().to_vec());
                // Not the window's import as well.
                cx.stop_propagation();
                cx.notify();
            }));
        let add = || {
            cx.listener(
                |this: &mut Self, _: &ClickEvent, _, cx: &mut Context<Self>| {
                    this.choose_packs(cx);
                    cx.notify();
                },
            )
        };
        // Find opens Browse on this kind; Add asks for files.
        let browse_kind = match kind {
            PackKind::Resource => horizon_launcher::browser::Kind::ResourcePack,
            PackKind::Shader => horizon_launcher::browser::Kind::Shader,
        };
        let find = || {
            cx.listener(
                move |this: &mut Self, _: &ClickEvent, _, cx: &mut Context<Self>| {
                    this.mods_set_kind(browse_kind);
                    this.go(Page::Mods);
                    cx.notify();
                },
            )
        };
        let (find_label, add_label) = match kind {
            PackKind::Resource => (tr("Find resource packs"), tr("Add resource packs")),
            PackKind::Shader => (tr("Find shaders"), tr("Add shaders")),
        };
        if count == 0 {
            return Some(
                body.child(
                    ui::empty()
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap(px(14.))
                        .child(match kind {
                            PackKind::Resource => tr("No resource packs yet."),
                            PackKind::Shader => tr("No shaders yet."),
                        })
                        .child(
                            div()
                                .flex()
                                .gap(px(8.))
                                .child(
                                    ui::quiet_icon(
                                        "packs-find",
                                        Some("search-01"),
                                        find_label,
                                        38.,
                                        &t,
                                    )
                                    .on_click(find()),
                                )
                                .child(
                                    ui::quiet_icon(
                                        "packs-add",
                                        Some("plus-sign"),
                                        add_label,
                                        38.,
                                        &t,
                                    )
                                    .on_click(add()),
                                ),
                        ),
                ),
            );
        }
        let folder = home.join(kind.folder());
        body = body.child(
            // Flush with the side pane's edge below.
            ui::list_tools().pr_0().child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(
                        ui::quiet("packs-folder", tr("Open folder"), 36., &t).on_click(
                            move |_, _, cx| {
                                let _ = std::fs::create_dir_all(&folder);
                                crate::glass_toast::open(cx, &folder);
                            },
                        ),
                    )
                    .child(
                        ui::quiet_icon("packs-find", Some("search-01"), find_label, 36., &t)
                            .on_click(find()),
                    )
                    .child(
                        ui::quiet_icon("packs-add", Some("plus-sign"), add_label, 36., &t)
                            .on_click(add()),
                    ),
            ),
        );
        if let Some(Err(e)) = self.game_packs.note.clone() {
            body = body.child(danger_line(e));
        }
        if self.game_running() {
            body = body.child(ui::list_head(tr(
                "The game is running: change packs in its own menus, or here once it is closed.",
            )));
        }
        // For the pane: a browser pack's version and page are in the installed list.
        self.mods_load();
        let packs: Vec<(Pack, Option<gpui::ImageSource>)> = resource
            .into_iter()
            .map(|(pack, icon)| (pack, icon.map(gpui::ImageSource::from)))
            .chain(shader.into_iter().map(|pack| (pack, None)))
            .collect();
        let at = glass_home_detail::picked_index(
            self.manage_picked.as_ref(),
            packs
                .iter()
                .map(|(pack, _)| glass_home_detail::pack_key(pack)),
        );
        let picked = glass_home_detail::pack_key(&packs[at].0);
        let inline = self.inline_details();
        let expanded = inline && self.manage_picked.as_ref() == Some(&picked);
        let mut pane =
            (!inline || expanded).then(|| self.pack_pane(&packs[at].0, packs[at].1.clone(), cx));
        let mut list = div().id("packs-list").flex().flex_col().w_full();
        for (index, (pack, icon)) in packs.into_iter().enumerate() {
            let row = self.glass_pack_row(pack, icon, &picked, cx);
            list = list.child(row);
            if expanded && index == at {
                list = list.children(pane.take());
            }
        }
        let list = crate::a11y::list("packs-list", list, tr("Packs"));
        Some(match pane {
            Some(pane) => body.child(self.manage_split(list, pane)),
            None => body.child(list),
        })
    }

    fn glass_pack_row(
        &mut self,
        pack: Pack,
        icon: Option<gpui::ImageSource>,
        picked: &SharedString,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let t = self.theme;
        let key = glass_home_detail::pack_key(&pack);
        let selected = &key == picked
            && (!self.inline_details() || self.manage_picked.as_ref() == Some(picked));
        let hovered = self.list_hover.as_ref() == Some(&key);
        let running = self.game_running();
        let hover = self.list_hover_listener(key.clone(), cx);
        let pick = key.clone();
        let title = crate::a11y::control(
            SharedString::from(format!("{key}-pick")),
            crate::keyboard(
                div()
                    .id(SharedString::from(format!("{key}-pick")))
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(12.))
                    .rounded(px(radius::SMALL))
                    .cursor_pointer()
                    .child(picture(icon, "package-01"))
                    // On or off is the toggle's to say, the kind is the tab's.
                    .child(ui::list_text(pack.title.clone(), pack.description.clone()))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.manage_pick(pick.clone());
                        cx.notify();
                    })),
                &t,
            ),
            gpui::Role::Button,
            pack.title.clone(),
        );
        let toggle = ui::toggle(
            SharedString::from(format!("{key}-toggle")),
            pack.title.clone(),
            pack.enabled,
            self.look.accent,
            self.look.on_accent,
            &t,
        );
        let toggle = if running {
            toggle.opacity(0.4).cursor_default()
        } else {
            let flip = pack.clone();
            toggle.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                let flip = flip.clone();
                this.pack_action(move |home| {
                    packs::set_enabled(home, &flip, !flip.enabled).map(|()| match flip.enabled {
                        true => trf("{name} is off.", &[("name", &flip.title)]),
                        false => trf("{name} is on.", &[("name", &flip.title)]),
                    })
                });
                cx.notify();
            }))
        };
        ui::list_row_static(key, hovered || selected, hover, &t)
            .a11y_name(pack.title.clone())
            .child(title)
            .child(toggle.relative())
    }
}

impl Launcher {
    /// Home's Screenshots tab (the mockup's `Screenshots`): how many, then the pictures in a
    /// grid, 4 across from 1280 px (`xl:grid-cols-4`), else 2, each 16:9, round at 12, its file
    /// name under it. A click opens the viewer.
    pub(super) fn glass_screenshots(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let t = self.theme;
        let home = self.selected_instance()?.home.clone();
        self.load_screenshots(home.clone());
        let list = self.screenshots.list.clone();
        if list.is_empty() {
            return Some(
                div().child(ui::empty().child(tr("No screenshots yet. Press F2 in the game."))),
            );
        }
        let folder = horizon_launcher::screenshots::folder(&home);
        // The mockup's blur toggle, then the folder (not in the mockup, kept), the same 32 px
        // `ICON_BUTTON`.
        let privacy = self.shots_privacy(cx);
        let head = div().flex().items_center().justify_end().h(px(32.)).child(
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(privacy)
                .child(
                    ui::icon_button(
                        "screenshots-folder",
                        tr("Open the screenshots folder"),
                        "folder-01",
                        32.,
                        17.,
                        radius::CONTROL,
                        false,
                        &t,
                    )
                    .tooltip(ui::tip(tr("Open the screenshots folder")))
                    .on_click(move |_, _, cx| {
                        let _ = std::fs::create_dir_all(&folder);
                        crate::glass_toast::open(cx, &folder);
                    }),
                ),
        );
        let shown = if self.screenshots.all {
            list.len()
        } else {
            screenshots_page::FIRST
        };
        let more = list.len() > screenshots_page::FIRST;
        let pictures: Vec<AnyElement> = list
            .iter()
            .take(shown)
            .map(|s| self.shot_picture(&s.path, cx))
            .collect();
        let mut pictures = pictures.into_iter();
        let grid = div()
            .grid()
            .grid_cols(if self.window_width >= 1280. { 4 } else { 2 })
            .gap_x(px(12.))
            .gap_y(px(16.))
            .mt(px(12.))
            .children(list.into_iter().take(shown).enumerate().map(|(i, shot)| {
                let picture = pictures.next();
                div()
                    .id(SharedString::from(format!("screenshot-{i}")))
                    .min_w_0()
                    .cursor_pointer()
                    .child(
                        div()
                            .w_full()
                            .aspect_ratio(16. / 9.)
                            .rounded(px(radius::ROW))
                            .bg(white(fill::HOVER))
                            .children(picture),
                    )
                    .child(
                        ui::text(12., FontWeight::NORMAL, ink::NOTE)
                            .line_height(px(18.))
                            .pt(px(8.))
                            .truncate()
                            .child(shot.name.clone()),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.screenshots.viewing = Some(i);
                        this.screenshots.confirm_delete = false;
                        this.screenshots.note = None;
                        cx.notify();
                    }))
            }));
        let toggle_all = more.then(|| {
            let label = match self.screenshots.all {
                true => tr("Show fewer").to_string(),
                false => trf(
                    "Show all {count}",
                    &[("count", &self.screenshots.list.len().to_string())],
                ),
            };
            div()
                .mt(px(16.))
                .child(
                    ui::quiet("screenshots-all", label, 36., &t).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            this.screenshots.all = !this.screenshots.all;
                            cx.notify();
                        },
                    )),
                )
        });
        let error = match (&self.screenshots.note, self.screenshots.viewing) {
            (Some(Err(e)), None) => Some(div().mt(px(8.)).child(ui::error_line(e.clone()))),
            _ => None,
        };
        Some(
            div()
                .px(px(12.))
                .child(head)
                .children(error)
                .child(grid)
                .children(toggle_all),
        )
    }
}
