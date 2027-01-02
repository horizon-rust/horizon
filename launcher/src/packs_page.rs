//! The selected instance's resource packs and shader packs on Home (`horizon_launcher::packs`):
//! each turned on or off with one click, Remove (to the trash, after a confirmation), and
//! Add (a file picker) or a .zip or .hshader dropped anywhere on the section.
use super::*;
use gpui::{Image, ImageFormat};
use horizon_launcher::packs::{self, Kind as PackKind, Pack};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Packs {
    home: Option<PathBuf>,
    pub(super) resource: Vec<(Pack, Option<Arc<Image>>)>,
    pub(super) shader: Vec<Pack>,
    fresh: bool,
    /// Whether a read of `home` has arrived: until then the list is empty, not read.
    arrived: bool,
    /// The list's read on a thread: decoding and shrinking each `pack.png` is too slow to do
    /// while drawing.
    reads: modpacks_page::PackReads,
    /// The pack waiting for its removal to be confirmed: its kind and file.
    pub(super) confirm_remove: Option<(PackKind, String)>,
    /// What the last action did, or why it failed.
    pub(super) note: Option<Result<String, String>>,
}

impl Packs {
    pub(super) fn stale(&mut self) {
        self.fresh = false;
        self.reads.changed();
    }
}

impl Launcher {
    /// Reads the packs of `home` in the background when the list is missing, out of date or of
    /// another instance: each pack's picture is decoded and made small (`pictures::list_picture`).
    pub(super) fn load_packs_list(&mut self, home: PathBuf, cx: &mut Context<Self>) {
        if self.game_packs.home.as_ref() != Some(&home) {
            // The read numbers go on, so a read of the instance picked before never applies.
            let mut reads = std::mem::take(&mut self.game_packs.reads);
            reads.changed();
            self.game_packs = Packs {
                home: Some(home.clone()),
                reads,
                ..Packs::default()
            };
        }
        if self.game_packs.fresh || self.game_packs.reads.running() {
            return;
        }
        let read = self.game_packs.reads.ask();
        let task = cx.background_executor().spawn(async move {
            let resource: Vec<(Pack, Option<Arc<Image>>)> = packs::list(&home, PackKind::Resource)
                .into_iter()
                .map(|p| {
                    let icon = p
                        .icon
                        .clone()
                        .map(|png| Arc::new(Image::from_bytes(ImageFormat::Png, png)));
                    (p, icon)
                })
                .collect();
            (resource, packs::list(&home, PackKind::Shader))
        });
        cx.spawn(async move |this, cx| {
            let (resource, shader) = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.game_packs.reads.arrived(read) {
                    this.game_packs.resource = resource;
                    this.game_packs.shader = shader;
                    this.game_packs.fresh = true;
                    this.game_packs.arrived = true;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn pack_action(
        &mut self,
        act: impl FnOnce(&std::path::Path) -> Result<String, String>,
    ) {
        let Some(home) = self.game_packs.home.clone() else {
            return;
        };
        self.game_packs.note = Some(act(&home));
        self.game_packs.confirm_remove = None;
        self.game_packs.stale();
    }

    /// Copies dropped or picked files into the instance's pack folders.
    pub(super) fn add_packs(&mut self, files: Vec<PathBuf>) {
        self.pack_action(|home| {
            let mut added = Vec::new();
            for file in &files {
                added.push(packs::add(home, file)?.title);
            }
            Ok(trf(
                "Added {names}: turn it on below.",
                &[("names", &added.join(", "))],
            ))
        });
    }

    pub(super) fn choose_packs(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(tr("Add").into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await {
                let _ = this.update(cx, |this, cx| {
                    this.add_packs(paths);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// How many resource packs and shader packs the selected instance has; none until the first
    /// read of its packs has arrived.
    pub(super) fn pack_counts(&mut self, cx: &mut Context<Self>) -> Option<(usize, usize)> {
        let home = self.selected_instance()?.home.clone();
        self.load_packs_list(home, cx);
        self.game_packs
            .arrived
            .then_some((self.game_packs.resource.len(), self.game_packs.shader.len()))
    }
}
