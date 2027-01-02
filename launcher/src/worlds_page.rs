//! The selected instance's worlds on Home (`horizon_launcher::worlds`): each with its picture,
//! mode, version, when it was last played and its size, and Back up, Copy, Delete (to the
//! trash, after a confirmation) and Open folder. Reading sizes and copying run in the background.
use super::*;
use horizon_launcher::worlds::{self, World};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Worlds {
    /// The game folder the list is of, and the list as last read: kept on screen while it is
    /// read again, so the page doesn't jump.
    pub(super) home: Option<PathBuf>,
    pub(super) list: Vec<World>,
    /// The worlds' pictures by their folder, made small when the list is read
    /// (`worlds::icon_picture`): GPUI never gets a file's picture as it is.
    pub(super) icons: HashMap<PathBuf, Arc<gpui::Image>>,
    /// Which of the list's rows Home's glass Worlds tab has built and measured (`cull`).
    pub(super) cull: cull::Cull,
    fresh: bool,
    reading: bool,
    /// The world being backed up, copied or deleted now.
    pub(super) busy: Option<String>,
    pub(super) confirm_delete: Option<String>,
    /// What the last action did (a backup's zip), or why it failed.
    pub(super) done: Option<Result<(String, Option<PathBuf>), String>>,
}

impl Worlds {
    pub(super) fn location_busy(&self) -> bool {
        self.busy.is_some()
    }

    /// Read again on the next frame: the game may have saved, or an action changed the list.
    pub(super) fn stale(&mut self) {
        self.fresh = false;
    }
}

/// The pictures of the worlds in the folders `worlds`, made small (`worlds::icon_picture`), by
/// folder; a world without a picture that can be drawn has none.
pub(super) fn icons<'a>(
    worlds: impl Iterator<Item = &'a Path>,
) -> HashMap<PathBuf, Arc<gpui::Image>> {
    worlds
        .filter_map(|world| {
            let png = worlds::icon_picture(world)?;
            let image = gpui::Image::from_bytes(gpui::ImageFormat::Png, png);
            Some((world.to_path_buf(), Arc::new(image)))
        })
        .collect()
}

pub(super) enum Action {
    Backup,
    Copy,
    Delete,
}

impl Launcher {
    /// Reads the worlds of `home` in the background when the list is missing or of another
    /// instance.
    pub(super) fn load_worlds(&mut self, home: PathBuf, cx: &mut Context<Self>) {
        if self.worlds.home.as_ref() != Some(&home) {
            self.worlds = Worlds {
                home: Some(home.clone()),
                ..Worlds::default()
            };
        }
        if self.worlds.fresh || self.worlds.reading {
            return;
        }
        self.worlds.reading = true;
        let read = home.clone();
        let task = cx.background_executor().spawn(async move {
            let list = worlds::list(&read);
            let icons = icons(list.iter().map(|w| w.path.as_path()));
            (list, icons)
        });
        cx.spawn(async move |this, cx| {
            let (list, icons) = task.await;
            let _ = this.update(cx, |this, cx| {
                // Another instance may have been picked meanwhile.
                if this.worlds.home.as_ref() == Some(&home) {
                    this.worlds.list = list;
                    this.worlds.icons = icons;
                    this.worlds.cull.reset();
                    this.worlds.fresh = true;
                    this.worlds.reading = false;
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn world_action(&mut self, action: Action, world: World, cx: &mut Context<Self>) {
        let Some(home) = self.worlds.home.clone() else {
            return;
        };
        if self.worlds.busy.is_some() {
            return;
        }
        self.worlds.busy = Some(world.folder.clone());
        self.worlds.confirm_delete = None;
        self.worlds.done = None;
        let task = cx.background_executor().spawn(async move {
            match action {
                Action::Backup => worlds::backup(&home, &world).map(|zip| {
                    (
                        trf("{name} backed up.", &[("name", &world.name)]),
                        Some(zip),
                    )
                }),
                Action::Copy => worlds::copy(&world)
                    .map(|c| (trf("Copied to {name}.", &[("name", &c.name)]), None)),
                Action::Delete => worlds::delete(&world).map(|()| {
                    (
                        trf("{name} moved to the trash.", &[("name", &world.name)]),
                        None,
                    )
                }),
            }
        });
        cx.spawn(async move |this, cx| {
            let done = task.await;
            let _ = this.update(cx, |this, cx| {
                this.worlds.busy = None;
                this.worlds.done = Some(done);
                this.worlds.stale();
                cx.notify();
            });
        })
        .detach();
    }

    /// How many worlds the selected instance has; None while they are read.
    pub(super) fn worlds_count(&mut self, cx: &mut Context<Self>) -> Option<usize> {
        let home = self.selected_instance()?.home.clone();
        self.load_worlds(home, cx);
        self.worlds.fresh.then_some(self.worlds.list.len())
    }
}
