//! Middle click on a video setting: two pictures of the open world, one with each value, in the
//! graphics benchmark's before and after view. The settings change in memory only, and only while
//! a picture is taken.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};

use horizon_client::benchmark_compare::{Compare, Picture};
use horizon_client::graphics_ui::{BenchmarkAction, BenchmarkRow, Item};
use horizon_client::options_ui::Event;
use horizon_client::settings::Settings;
use horizon_client::text::Text;
use horizon_client::toasts::SystemToast;
use horizon_client::{benchmark, lang};

use super::Screen;

pub(in crate::game) struct Preview {
    item: Item,
    /// The settings to put back.
    player: Settings,
    player_value: String,
    /// The value on the right: being pictured, or last pictured.
    other: Settings,
    other_value: String,
    /// The value in the view's right picture.
    pictured: String,
    shot: Option<Shot>,
    /// The player's picture, until the view opens with it.
    before: Option<Picture>,
    /// The view, while it is away for another picture.
    view: Option<Compare>,
    hide_gui: bool,
    /// The player's hurt animation last frame: it rises when they are hit.
    hurt: i32,
}

struct Shot {
    of_player: bool,
    /// Chunks only arrive while the world runs.
    loads: bool,
    done: Receiver<Result<(), String>>,
    path: PathBuf,
    /// Gives this capture up, and no other.
    stop: Arc<AtomicBool>,
}

impl Preview {
    fn moves_the_view(&self) -> bool {
        self.player.render_distance != self.other.render_distance
    }
}

impl super::Game<'_> {
    /// Whether a picture is being taken: the menu is away and the input is held.
    pub(in crate::game) fn preview_capturing(&self) -> bool {
        self.ui.preview.as_ref().is_some_and(|p| p.shot.is_some())
    }

    /// Whether the picture being taken is one to zoom into, drawn finer than the window.
    pub(in crate::game) fn preview_is_fine(&self) -> bool {
        self.preview_capturing() && self.ui.preview.as_ref().is_some_and(|p| !p.item.sampled())
    }

    /// Whether the menu must not pause the world, for the chunks a picture waits for.
    pub(in crate::game) fn preview_runs_the_world(&self) -> bool {
        self.ui
            .preview
            .as_ref()
            .and_then(|p| p.shot.as_ref())
            .is_some_and(|shot| shot.loads)
    }

    /// The middle click on the video settings screen.
    pub(in crate::game) fn preview_setting_at_cursor(&mut self) {
        if self.ui.preview.is_some() || self.ui.options.compare.is_some() {
            return;
        }
        let (size, cursor) = (self.gui_size(), self.cursor.input());
        let Some(item) = self.ui.options.setting_at(&self.settings, size, cursor) else {
            return;
        };
        // A benchmark result compares the pictures its run took.
        if let Item::Benchmark(BenchmarkRow::Action(BenchmarkAction::Toggle(index))) = item
            && self.ui.options.benchmark_pictured(index)
        {
            if let Err(error) = self.compare_benchmark_pictures(index) {
                log::warn!("Horizon graphics benchmark: couldn't compare the pictures: {error}");
            }
            return;
        }
        if !item.pictured() {
            return self.preview_note("Pictures can't compare this setting");
        }
        if self.title.is_some() {
            return self.preview_note("Open a world to compare settings");
        }
        let player_value = self.ui.options.setting_text(&self.settings, item).1;
        let Some(other) =
            self.ui
                .options
                .stepped_setting(&self.settings, item, false, &self.settings)
        else {
            return self.preview_note("This setting can't be changed right now");
        };
        let other_value = self.ui.options.setting_text(&other, item).1;
        // What the player chose is on disk before anything else is held in memory.
        self.settings.save(&Self::options_path());
        self.ui.preview = Some(Box::new(Preview {
            item,
            player: self.settings.clone(),
            player_value,
            other,
            pictured: other_value.clone(),
            other_value,
            shot: None,
            before: None,
            view: None,
            hide_gui: self.ui.hide_gui,
            hurt: self.hurt_time(),
        }));
        self.take_preview(true);
    }

    /// The open view's button: the setting's next value on the right.
    pub(in crate::game) fn step_preview(&mut self) {
        let Some(preview) = &self.ui.preview else {
            return;
        };
        if preview.shot.is_none()
            && let Some(other) =
                self.ui
                    .options
                    .stepped_setting(&preview.other, preview.item, false, &preview.other)
        {
            self.choose_preview(other);
            self.picture_slid_preview();
        }
    }

    /// The open view's slider on the move: its caption follows, the picture waits.
    pub(in crate::game) fn slide_preview(&mut self, position: f32) {
        let Some(preview) = &self.ui.preview else {
            return;
        };
        if preview.shot.is_none() {
            let other = self
                .ui
                .options
                .slid_setting(&preview.other, preview.item, position);
            self.choose_preview(other);
        }
    }

    fn choose_preview(&mut self, other: Settings) {
        let Some(preview) = &mut self.ui.preview else {
            return;
        };
        preview.other_value = self.ui.options.setting_text(&other, preview.item).1;
        preview.other = other;
        let control = self
            .ui
            .options
            .setting_control(&preview.other, preview.item);
        if let Some(view) = &mut self.ui.options.compare {
            view.control = Some(control);
        }
    }

    /// Takes the chosen value's picture, unless it is the one on show.
    pub(in crate::game) fn picture_slid_preview(&mut self) {
        let Some(preview) = &mut self.ui.preview else {
            return;
        };
        if preview.shot.is_none() && preview.other_value != preview.pictured {
            preview.view = self.ui.options.compare.take();
            self.take_preview(false);
        }
    }

    /// Wears one side's settings and asks for its picture.
    fn take_preview(&mut self, of_player: bool) {
        let Some(preview) = &self.ui.preview else {
            return;
        };
        let mut worn = if of_player {
            preview.player.clone()
        } else {
            preview.other.clone()
        };
        // The world is short of chunks after a picture at a shorter render distance: they
        // don't come back while the menu pauses it.
        let chunks = benchmark::view_chunks(worn.render_distance.max(0) as u64);
        let loads = self.has_singleplayer_server()
            && (preview.moves_the_view() || (self.world.chunks.len() as u64) < chunks);
        let wait = if loads {
            benchmark::Wait::FullView
        } else if of_player {
            benchmark::Wait::AsShown
        } else {
            benchmark::Wait::Redraw
        };
        worn.hold_saves = true;
        worn.horizon.dynamic_resolution = false;
        // Rebuilt chunks would still be fading in when their picture is taken.
        worn.chunk_fade = 0.0;
        let window = self.window.as_ref().map_or(0, |w| w.inner_size().width);
        worn.horizon.screenshot_quality = super::graphics_tuning::picture_quality(window);
        self.ui.hide_gui = true;
        self.apply_preview_settings(worn);
        let dir = horizon_client::logging::player_dir().join("graphics-preview");
        if let Err(error) = std::fs::create_dir_all(&dir) {
            return self.abandon_preview(Some(&error.to_string()));
        }
        let path = dir.join(if of_player { "before.png" } else { "after.png" });
        let requests = self
            .control
            .get_or_insert_with(horizon_client::control::Server::local)
            .sender();
        let stop = Arc::<AtomicBool>::default();
        let done = benchmark::take_picture(requests, path.clone(), wait, stop.clone());
        if let Some(preview) = &mut self.ui.preview {
            preview.shot = Some(Shot {
                of_player,
                loads,
                done,
                path,
                stop,
            });
        }
    }

    fn apply_preview_settings(&mut self, settings: Settings) {
        self.settings = settings;
        if let Err(error) = self.handle_option_events(vec![Event::Changed]) {
            log::warn!("Horizon setting preview: couldn't apply the settings: {error}");
        }
    }

    fn hurt_time(&self) -> i32 {
        self.player
            .as_ref()
            .map_or(0, |p| p.health.hurt_animation_time)
    }

    /// Called every frame.
    pub(in crate::game) fn tick_preview(&mut self) {
        let now = self.hurt_time();
        // The menu is away while a picture is taken, so a hit ends it.
        if let Some(preview) = &mut self.ui.preview
            && std::mem::replace(&mut preview.hurt, now) < now
            && preview.shot.is_some()
        {
            self.abandon_preview(None);
            return self.preview_note("Stopped: you took damage");
        }
        let Some(preview) = &self.ui.preview else {
            return;
        };
        let Some(shot) = &preview.shot else {
            // The view closed, or the screen under it did.
            if self.ui.options.compare.is_none() || self.screen != Screen::Options {
                self.ui.preview = None;
                self.ui.options.compare = None;
            }
            return;
        };
        if self.screen != Screen::Options {
            return self.abandon_preview(None);
        }
        let done = match shot.done.try_recv() {
            Err(TryRecvError::Empty) => return,
            Ok(done) => done,
            Err(TryRecvError::Disconnected) => Err("the preview thread ended".to_owned()),
        };
        let (of_player, path) = (shot.of_player, shot.path.clone());
        let picture = done
            .and_then(|()| super::options::load_picture(&path).map_err(|error| error.to_string()));
        let _ = std::fs::remove_file(path);
        match picture {
            Err(error) => self.abandon_preview(Some(&error)),
            Ok(picture) if of_player => {
                if let Some(preview) = &mut self.ui.preview {
                    preview.before = Some(picture);
                }
                self.take_preview(false);
            }
            Ok(picture) => self.show_preview(picture),
        }
    }

    /// Puts the player's settings back and opens the view on the two pictures.
    fn show_preview(&mut self, after: Picture) {
        let Some(mut preview) = self.ui.preview.take() else {
            return;
        };
        preview.shot = None;
        preview.pictured = preview.other_value.clone();
        self.ui.hide_gui = preview.hide_gui;
        self.apply_preview_settings(preview.player.clone());
        let name = lang::tr("After: %s", &[&preview.other_value]);
        if let Some(mut view) = preview.view.take() {
            view.set_after(after, name);
            self.ui.options.compare = Some(view);
        } else if let Some(before) = preview.before.take() {
            let title = self
                .ui
                .options
                .setting_text(&preview.player, preview.item)
                .0;
            if let Err(error) = self.show_comparison([before, after], title) {
                log::warn!("Horizon setting preview: couldn't show the pictures: {error}");
                return;
            }
            let control = self
                .ui
                .options
                .setting_control(&preview.other, preview.item);
            if let Some(view) = &mut self.ui.options.compare {
                view.names = [lang::tr("Before: %s", &[&preview.player_value]), name];
                view.control = Some(control);
            }
        }
        self.ui.preview = Some(preview);
    }

    /// Stops a picture being taken and puts the player's settings back.
    pub(in crate::game) fn abandon_preview(&mut self, error: Option<&str>) {
        let Some(preview) = self.ui.preview.take() else {
            return;
        };
        if let Some(shot) = &preview.shot {
            shot.stop.store(true, Ordering::Relaxed);
            // Already armed: take it back, so the next capture finds the slot free.
            super::pending_screenshot::cancel(
                &mut self.pending_screenshot,
                self.renderer.as_mut().map(|r| &mut r.screenshot),
                &shot.path,
            );
        }
        self.ui.hide_gui = preview.hide_gui;
        self.apply_preview_settings(preview.player);
        // An open view keeps its pictures, but has no settings left to step from.
        self.ui.options.compare = preview.view.map(|mut view| {
            view.control = None;
            view
        });
        if let Some(error) = error {
            log::warn!("Horizon setting preview: {error}");
            self.preview_note("Couldn't take the pictures");
        }
    }

    fn preview_note(&mut self, note: &str) {
        let toast = SystemToast::new(Text::literal(lang::get(note)), None);
        self.narrator_toast = self.add_system_toast(toast);
    }
}
