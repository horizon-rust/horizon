//! Instances in the window (`horizon_launcher::instances`): the sidebar's list, by group, and the
//! dialog that makes one (empty, or a copy of the selected one) or changes its name, group and
//! icon.
use super::*;
use gpui::RenderImage;
use horizon_launcher::instances::{self, Icon, Instance, Kind as InstanceKind};
use servers_page::Field;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

/// Textures offered as icons, when the player's prepared files hold them: block faces and items
/// that read well at sidebar size.
pub(super) const TEXTURES: [&str; 24] = [
    "grass_block_side",
    "oak_planks",
    "oak_log",
    "cobblestone",
    "bricks",
    "bookshelf",
    "crafting_table_front",
    "tnt_side",
    "sand",
    "snow",
    "ice",
    "obsidian",
    "netherrack",
    "end_stone",
    "glowstone",
    "diamond_ore",
    "diamond",
    "emerald",
    "apple",
    "ender_pearl",
    "iron_pickaxe",
    "diamond_sword",
    "bow",
    "book",
];

/// The dialog: a new instance (`editing` None) or one being changed. Its name and group are the
/// text fields `Field::InstanceName` and `Field::InstanceGroup`.
pub(super) struct InstanceDialog {
    pub(super) editing: Option<String>,
    /// A new instance copies the selected one's worlds, options and packs.
    pub(super) copy: bool,
    pub(super) icon: Option<Icon>,
    /// A picture chosen since it opened (None in it: the instance's is removed on Save).
    pub(super) picture: Option<Option<instance_icons::Chosen>>,
    pub(super) error: Option<String>,
    pub(super) busy: bool,
    /// The Horizon version it keeps (`Instance::version`); None follows the launcher's.
    pub(super) pin: Option<String>,
    /// The loader logo `picture` was made from, when it was one.
    pub(super) logo: Option<&'static str>,
    /// The sheet was closed with edits not saved: asking whether to drop them.
    pub(super) discarding: bool,
    /// Duplicate is copying this instance.
    pub(super) copying: bool,
}

/// The instances and their icons as images, kept between frames.
#[derive(Default)]
pub(super) struct Instances {
    pub(super) list: Vec<Instance>,
    /// How long they were all played together, with the removed ones.
    pub(super) total_played: std::time::Duration,
    /// The default instance's name while it is removed: the new-instance dialog offers it back.
    pub(super) removed: Option<String>,
    pub(super) dialog: Option<InstanceDialog>,
    /// A new-instance dialog just closed, drawn on while it eases out ([`Instances::close_dialog`]).
    pub(super) leaving: Option<InstanceDialog>,
    /// The instance whose Delete is waiting for its confirmation, and why the last one failed.
    confirm_delete: Option<String>,
    delete_error: Option<String>,
    /// Textures, pictures and marks as images, by name and size in device pixels.
    pub(super) icons: HashMap<(String, u32), Option<Arc<RenderImage>>>,
}

impl Instances {
    /// Closes the dialog. A new instance's dialog is kept a moment, to ease out as it came in;
    /// the instance sheet (editing) closes at once.
    pub(super) fn close_dialog(&mut self) {
        if let Some(d) = self.dialog.take() {
            if d.editing.is_none() {
                self.leaving = Some(d);
            }
        }
    }

    pub(super) fn location_busy(&self) -> bool {
        self.dialog.as_ref().is_some_and(|d| d.busy)
    }
}

/// A registry pack can open on Home only if its exact folder has a unique instance ID.
/// The Modpacks page can still launch copies by folder when their saved IDs are shared.
pub(super) fn registry_pack_on_home<'a>(list: &'a [Instance], work: &Path) -> Option<&'a Instance> {
    let instance = list
        .iter()
        .find(|i| i.kind == InstanceKind::Pack && i.work == work && i.matches_home_id(&i.id))?;
    (list.iter().filter(|i| i.id == instance.id).count() == 1).then_some(instance)
}

impl Launcher {
    pub(super) fn reload_instances(&mut self) {
        (
            self.instances.list,
            self.instances.total_played,
            self.instances.removed,
        ) = instances::listing();
        // A picture may have come or gone with the change.
        self.instances
            .icons
            .retain(|(key, _), _| !key.starts_with("picture:"));
    }

    /// The instance Play starts.
    pub(super) fn selected_instance(&self) -> Option<&Instance> {
        let id = self
            .settings
            .instance
            .as_deref()
            .unwrap_or(instances::DEFAULT);
        let list = &self.instances.list;
        list.iter().find(|i| i.matches_home_id(id)).or_else(|| {
            // A missing selection must not make a renamed pack copy the Home fallback.
            list.iter().find(|i| i.matches_home_id(&i.id))
        })
    }

    /// The installed build this instance plays.
    pub(super) fn version_of(&self, instance: &Instance) -> Option<&String> {
        let tag = instance.installed_version(&self.installed, self.settings.selected.as_deref())?;
        self.installed.iter().find(|installed| **installed == tag)
    }

    pub(super) fn select_instance(&mut self, instance: &Instance) {
        self.picker.open = false;
        self.picker.builds.select(&instance.id);
        self.github.open = false;
        // A native build's warning names the mods of the instance it was opened for.
        self.pending_consent = None;
        self.settings.instance =
            (instance.kind != InstanceKind::Default).then(|| instance.id.clone());
        self.save_settings();
    }

    pub(super) fn open_registry_pack_home(&mut self, work: &Path) {
        if let Some(instance) = registry_pack_on_home(&self.instances.list, work).cloned() {
            self.select_instance(&instance);
            self.go(Page::Play);
            self.mods_load();
        } else {
            self.show_modpack(None);
        }
    }

    /// A texture from the selected version's prepared files, its first frame, drawn as pixels.
    pub(super) fn texture_image(&mut self, name: &str, size: f32) -> Option<Arc<RenderImage>> {
        let tag = self.selected().filter(|t| backend::is_prepared(t))?.clone();
        let scale = self.scale;
        self.instances
            .icons
            .entry((name.to_string(), (size * scale) as u32))
            .or_insert_with(|| {
                let path = Icon::Texture(name.into()).texture(&backend::resources(&tag))?;
                let png = image::open(path).ok()?.to_rgba8();
                let w = png.width() as usize;
                // An animated texture is its frames one under another: the first is square.
                let texels: Vec<[u8; 4]> = png.pixels().take(w * w).map(|p| p.0).collect();
                Some(art::bake(&texels, w, w, size / w as f32, scale))
            })
            .clone()
    }

    /// The instance sheet for `instance`, open on `tab`. It picks the instance, since Launch and
    /// Storage act on the one picked.
    pub(super) fn open_instance_sheet(&mut self, instance: Instance, tab: glass_sheet::SheetTab) {
        if matches!(instance.kind, InstanceKind::Default | InstanceKind::Own) {
            self.select_instance(&instance);
        }
        self.sheet_tab = tab;
        self.open_instance_dialog(Some(instance));
    }

    /// The release list and its notes: Installation in the settings of the selected Horizon
    /// instance, else the first one; with none, a new instance.
    pub(crate) fn open_version_list(&mut self) {
        let horizon = self
            .selected_instance()
            .or_else(|| self.instances.list.first())
            .cloned();
        self.go(Page::Play);
        match horizon {
            Some(instance) => {
                self.open_instance_sheet(instance, glass_sheet::SheetTab::Installation)
            }
            None => self.open_instance_dialog(None),
        }
    }

    /// Opens the dialog for a new instance, or for changing `editing`.
    pub(super) fn open_instance_dialog(&mut self, editing: Option<Instance>) {
        self.older_versions = false;
        // Each instance's sheet opens at its top.
        self.sheet_scroll = Scrollbar::default();
        // The hook fields start again from the saved instance, not from what was left typed.
        self.launch = None;
        let editing_one = editing.is_some();
        let (name, group) = editing
            .as_ref()
            .map(|i| (i.name.clone(), i.group.clone().unwrap_or_default()))
            .unwrap_or_default();
        self.servers.text(Field::InstanceName).set(name);
        self.servers.text(Field::InstanceGroup).set(group);
        let args = editing
            .as_ref()
            .map(|i| i.launch.game_args(&self.settings.game_args).to_string())
            .unwrap_or_default();
        self.servers.text(Field::GameArgs).set(args);
        self.servers.focus_soon = Some(Field::InstanceName);
        self.instances.dialog = Some(InstanceDialog {
            icon: editing.as_ref().and_then(|i| i.icon.clone()),
            pin: editing.as_ref().and_then(|i| i.version.clone()),
            logo: None,
            discarding: false,
            copying: false,
            picture: None,
            editing: editing.map(|i| i.id),
            copy: false,
            error: None,
            busy: false,
        });
        self.servers.text(Field::InstanceVersion).set(String::new());
        // A new one starts with the name it would get ("My Horizon"), until the player types one.
        if !editing_one {
            let name = self.default_name();
            self.servers.text(Field::InstanceName).set(name);
        }
    }

    /// Closes the dialog; a sheet holding edits not saved asks first. A dialog that is saving
    /// stays.
    pub(super) fn close_instance_dialog(&mut self) {
        let changed = self.sheet_changed();
        if let Some(d) = self.instances.dialog.as_mut().filter(|d| !d.busy) {
            if changed {
                d.discarding = true;
            } else {
                self.instances.close_dialog();
            }
        }
    }

    /// Escape closes the dialog, or answers the question about the edits with "Keep editing".
    /// Whether it did anything.
    pub(super) fn instance_escape(&mut self) -> bool {
        match self.instances.dialog.as_mut() {
            Some(d) if d.busy => false,
            Some(d) if d.discarding => {
                d.discarding = false;
                true
            }
            Some(_) => {
                self.close_instance_dialog();
                true
            }
            None => false,
        }
    }

    /// The name a new instance gets when none is typed: "My Horizon", numbered past the ones
    /// already taken.
    fn default_name(&self) -> String {
        let taken: Vec<&str> = (self.instances.list.iter().map(|i| i.name.as_str()))
            .chain(self.instances.removed.as_deref())
            .collect();
        free_name(tr("My Horizon").to_string(), &taken)
    }

    /// Creates or changes the instance as the dialog says. A copy can be gigabytes of worlds, so
    /// the work runs in the background.
    pub(super) fn save_instance(&mut self, cx: &mut Context<Self>) {
        let edited_id = self
            .instances
            .dialog
            .as_ref()
            .filter(|d| !d.busy)
            .and_then(|d| d.editing.clone());
        if edited_id.is_some() {
            // Nothing to save, as the footer's Save says.
            if !self.sheet_changed() {
                return;
            }
        }
        let launch = match edited_id
            .as_deref()
            .and_then(|id| self.parsed_launch(id))
            .transpose()
        {
            Ok(launch) => launch,
            Err(e) => {
                if let Some(d) = &mut self.instances.dialog {
                    d.error = Some(e);
                }
                return;
            }
        };
        let selected = self.selected_instance().map(|i| i.id.clone());
        let name = self.servers.value(Field::InstanceName).trim().to_string();
        let group = Some(self.servers.value(Field::InstanceGroup).to_string());
        let typed = self.servers.value(Field::GameArgs).trim().to_string();
        let game_args = edited_id
            .as_deref()
            .and_then(|id| self.instances.list.iter().find(|i| i.id == id))
            .and_then(|i| edited_game_args(typed, &i.launch, &self.settings.game_args));
        let download = self.draft_download();
        let Some(d) = self.instances.dialog.as_mut().filter(|d| !d.busy) else {
            return;
        };
        let icon = d.icon.clone();
        let pin = d.pin.clone();
        let picture = d
            .picture
            .as_ref()
            .map(|p| p.as_ref().map(|c| c.png.clone()));
        let editing = d.editing.clone();
        let edited = editing.is_some();
        let copy = selected.filter(|_| d.copy);
        // The picture choice this save keeps: once kept, it is no longer an unsaved edit.
        let sent_picture = picture.clone();
        let Some(d) = self.instances.dialog.as_mut() else {
            return;
        };
        let download = download.filter(|release| !self.removing.contains(&release.tag));
        d.busy = true;
        d.error = None;
        let downloading = download.as_ref().map(|release| release.tag.clone());
        let task = cx.background_executor().spawn(async move {
            let id = match editing {
                Some(id) => id,
                None => {
                    instances::create_with_installation(
                        &name,
                        copy.as_deref(),
                        pin.clone(),
                        downloading.as_deref(),
                    )?
                    .id
                }
            };
            // Finish fallible picture work before committing the edited metadata and commands.
            if let Some(png) = picture {
                let instance = instances::find_id(&id)?;
                instances::set_picture(
                    &instance.home,
                    png.as_deref(),
                    &horizon_launcher::desktop_seams::to_trash,
                )?;
            }
            instances::edit_installation(&id, downloading.as_deref(), |m| {
                m.name = Some(name);
                m.group = group;
                m.icon = icon;
                if let Some(launch) = launch {
                    m.launch = launch;
                }
                if let Some(game_args) = game_args {
                    m.launch.game_args = game_args;
                }
                m.version = pin;
            })
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(instance) => {
                        let name = [("name", instance.name.as_str())];
                        crate::glass_toast::say(if edited {
                            trf("Saved {name}", &name)
                        } else {
                            trf("Created {name}", &name)
                        });
                        this.select_instance(&instance);
                        this.reload_instances();
                        if let Some(d) = &mut this.instances.dialog {
                            let now = d.picture.as_ref().map(|p| p.as_ref().map(|c| &c.png));
                            if now == sent_picture.as_ref().map(Option::as_ref) {
                                d.picture = None;
                            }
                        }
                        // Edits typed while it saved are still open: the sheet stays for them.
                        let typed_meanwhile = edited && this.sheet_changed();
                        match (typed_meanwhile, &mut this.instances.dialog) {
                            (true, Some(d)) => d.busy = false,
                            _ => this.instances.close_dialog(),
                        }
                        // Play shows the download's progress; Versions shows it too.
                        if let Some(release) = download {
                            this.install_for_instance(release);
                        }
                        if edited {
                            // Its settings are a page of their own there: they stay open.
                            if !typed_meanwhile {
                                this.open_instance_sheet(instance, this.sheet_tab);
                            }
                        } else if matches!(instance.kind, InstanceKind::Default | InstanceKind::Own)
                        {
                            this.go(Page::Play);
                        }
                    }
                    Err(e) => {
                        this.refresh_installed();
                        if let Some(d) = &mut this.instances.dialog {
                            d.busy = false;
                            d.error = Some(e);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn instance_dialog(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<crate::pad_nav::ViewportScope> {
        self.glass_instance_dialog(cx)
            .map(crate::pad_nav::viewport_scope)
    }
}

impl Launcher {
    /// Delete…, for every instance (and Horizon's own once another instance exists); not while a game runs.
    pub(super) fn delete_button(
        &self,
        instance: &Instance,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        if instance.kind == InstanceKind::Default && self.instances.list.len() <= 1 {
            return None;
        }
        let t = self.theme;
        let label = if instance.kind == InstanceKind::Default {
            "Remove…"
        } else {
            "Delete…"
        };
        let delete = button("instance-delete", label, Kind::Ghost, &t);
        if self.game_running() || self.starting_client.is_some() {
            return Some(disabled(delete));
        }
        let id = instance.id.clone();
        Some(
            delete.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.instances.confirm_delete = Some(id.clone());
                this.instances.delete_error = None;
                cx.notify();
            })),
        )
    }

    /// "Move it to the Trash?" under the actions, once Delete… is pressed.
    pub(super) fn delete_confirmation(
        &self,
        instance: &Instance,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if self.instances.confirm_delete.as_ref() != Some(&instance.id) {
            return None;
        }
        let t = self.theme;
        let id = instance.id.clone();
        let is_default = instance.kind == InstanceKind::Default;
        let line = match &self.instances.delete_error {
            Some(e) => e.clone(),
            None if is_default => removal_note(&instance.name),
            None => trf(
                "Move {name} to the Trash, with its worlds and settings? You can get it back from there.",
                &[("name", &instance.name)],
            ),
        };
        let confirm_label = if is_default {
            "Remove"
        } else {
            "Move to Trash"
        };
        Some(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .mt(px(8.))
                .child(text(theme::CAPTION).text_color(t.danger).child(line))
                .child(
                    button("instance-keep", "Keep", Kind::Ghost, &t).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            this.instances.confirm_delete = None;
                            this.instances.delete_error = None;
                            cx.notify();
                        },
                    )),
                )
                .child(
                    button("instance-trash", confirm_label, Kind::Secondary, &t).on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.delete_instance(&id);
                            cx.notify();
                        }),
                    ),
                ),
        )
    }

    pub(super) fn delete_instance(&mut self, id: &str) {
        if self.game_running() || self.starting_client.is_some() {
            return;
        }
        let name = self
            .instances
            .list
            .iter()
            .find(|i| i.id == id)
            .map(|i| i.name.clone());
        match instances::delete_id_with_selection(id) {
            Ok((gone, store_saved, _selection_saved)) => {
                if let Some(name) = name {
                    let message = if gone.kind == InstanceKind::Default {
                        trf("Removed {name}", &[("name", &name)])
                    } else {
                        trf("Deleted {name}", &[("name", &name)])
                    };
                    crate::glass_toast::say(message);
                }
                self.instances.confirm_delete = None;
                self.instances.delete_error = None;
                let was_selected = self.settings.instance.as_deref() == Some(id)
                    || (gone.kind == InstanceKind::Default && self.settings.instance.is_none());
                self.reload_instances();
                if was_selected {
                    self.settings.instance = self
                        .instances
                        .list
                        .first()
                        .and_then(|i| (i.kind != InstanceKind::Default).then(|| i.id.clone()));
                    self.save_settings();
                    // save_settings just reported its own outcome; a failed
                    // store save is separate news (the selection save's
                    // outcome is covered by that save).
                    if let Err(error) = store_saved {
                        self.settings_save_error = Some(error);
                    }
                } else if let Err(error) = store_saved {
                    self.settings_save_error = Some(error);
                }
            }
            Err(e) => self.instances.delete_error = Some(e),
        }
    }
}

impl Launcher {
    /// Puts the removed default instance back and selects it, so its worlds show at once.
    pub(super) fn restore_default(&mut self) {
        match instances::restore_default() {
            Ok(back) => {
                self.instances.close_dialog();
                self.reload_instances();
                self.select_instance(&back);
                self.go(Page::Play);
                self.check_held();
                crate::glass_toast::say(trf("{name} is back", &[("name", &back.name)]));
            }
            Err(e) => {
                if let Some(d) = &mut self.instances.dialog {
                    d.error = Some(e);
                }
            }
        }
    }
}

/// What removing the default instance keeps, and how it comes back.
pub(super) fn removal_note(name: &str) -> String {
    trf(
        "Its worlds stay on disk. To bring it back: Add instance, then Restore {name}.",
        &[("name", name)],
    )
}

/// The first letter or digit of a name, for an icon without a picture.
pub(super) fn initial(name: &str) -> String {
    name.chars()
        .find(|c| c.is_alphanumeric())
        .unwrap_or('?')
        .to_uppercase()
        .to_string()
}

/// `base`, or "base 2", "base 3"… when an instance already has it (names ignore case, as
/// `instances::create` does).
fn free_name(base: String, taken: &[&str]) -> String {
    let free = |n: &String| !taken.iter().any(|t| instances::folded_name_eq(t, n));
    if free(&base) {
        return base;
    }
    (2..)
        .map(|n| format!("{base} {n}"))
        .find(free)
        .unwrap_or(base)
}

/// What saving the dialog writes as the instance's own argument line, `None` when the field
/// wasn't edited. Typing the shared line has the instance follow it again.
fn edited_game_args(
    typed: String,
    launch: &horizon_launcher::launch::Launch,
    shared: &str,
) -> Option<Option<String>> {
    (launch.game_args(shared).trim() != typed).then(|| (typed != shared.trim()).then_some(typed))
}

#[cfg(test)]
mod tests {
    use super::{edited_game_args, free_name};

    #[test]
    fn a_default_name_skips_the_ones_taken() {
        assert_eq!(free_name("My Horizon".into(), &["Horizon"]), "My Horizon");
        assert_eq!(
            free_name("My Horizon".into(), &["my horizon", "My Horizon 2"]),
            "My Horizon 3"
        );
        assert_eq!(
            free_name("Мой Horizon".into(), &["мой Horizon"]),
            "Мой Horizon 2"
        );
        // Taken names include the removed instance's reserved name as well.
        assert_eq!(
            free_name("Мой Horizon".into(), &["мой Horizon", "МОЙ HORIZON 2"]),
            "Мой Horizon 3"
        );
    }

    #[test]
    fn typing_the_shared_arguments_follows_them_again() {
        let own = horizon_launcher::launch::Launch {
            game_args: Some("--own".into()),
            ..Default::default()
        };
        let save = |typed: &str| edited_game_args(typed.into(), &own, "--shared");
        assert_eq!(save("--own"), None);
        assert_eq!(save("--new"), Some(Some("--new".into())));
        assert_eq!(save("--shared"), Some(None));
        assert_eq!(save(""), Some(Some(String::new())));
    }
}
