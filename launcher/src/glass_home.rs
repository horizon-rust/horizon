//! Play and the instance menu of the glass look, both in its sidebar (`frame.rs`), and the notices
//! over Home.
use super::*;
use crate::a11y::A11yName;
use crate::glass_ui::{self as ui, white};
use gpui::deferred;
use horizon_theme::glass::{fill, ink, radius};

const MOD_SCAN_BUSY_LABEL: &str = "Reading the mods";
/// Play's height, its corners and its lettering.
const PLAY: f32 = 52.;
const PLAY_RADIUS: f32 = 18.;
const PLAY_TEXT: f32 = 18.;

/// The Version menu's state (Home's picker).
#[derive(Default)]
pub(super) struct PickerState {
    pub(super) open: bool,
    pub(super) builds: crate::version_picker::Builds,
}

impl Launcher {
    /// The menu under the sidebar's name: the player's instances, the chosen one ticked, then New
    /// instance.
    pub(super) fn glass_instance_menu(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        if !self.instance_menu {
            return None;
        }
        let t = self.theme;
        let soft = self.look.accent_soft;
        let now = self.selected_instance().map(|i| i.id.clone());
        let mut menu = ui::popover(300.)
            .id("instance-menu")
            .occlude()
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                this.instance_menu = false;
                this.menu_closed_at = Some(event.position);
                cx.notify();
            }));
        let list: Vec<_> = self
            .instances
            .list
            .iter()
            .filter(|i| {
                use horizon_launcher::instances::Kind;
                match i.kind {
                    Kind::Default | Kind::Own => true,
                    Kind::Pack => {
                        instances_page::registry_pack_on_home(&self.instances.list, &i.work)
                            .is_some()
                    }
                    Kind::Port => false,
                }
            })
            .cloned()
            .collect();
        for i in list {
            let chosen = now.as_deref() == Some(i.id.as_str());
            let id = SharedString::from(format!("instance-pick-{}", i.id));
            let icon = self.glass_instance_icon(&i, 30.);
            let picked = i.clone();
            menu = menu.child(crate::keyboard(
                div()
                    .id(id)
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .h(px(48.))
                    .px(px(10.))
                    .rounded(px(radius::CONTROL))
                    .cursor_pointer()
                    .hover(|s| s.bg(white(0.07)))
                    .child(icon)
                    .child(
                        ui::text(14., FontWeight::MEDIUM, ink::FULL)
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(i.name.clone()),
                    )
                    .when(chosen, |d| {
                        d.child(ui::icon("tick-02", 16., ui::color(soft)))
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.instance_menu = false;
                        if this.leave_sheet() {
                            this.home_tab = home_tabs::HomeTab::Overview;
                            this.select_instance(&picked);
                        }
                        cx.notify();
                    })),
                &t,
            ));
        }
        menu = menu.child(div().mt(px(4.)).child(
            ui::menu_row("instance-new", "plus-sign", tr("New instance"), false, &t).on_click(
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.instance_menu = false;
                    if this.leave_sheet() {
                        this.open_instance_dialog(None);
                    }
                    cx.notify();
                }),
            ),
        ));
        Some(deferred(div().absolute().top(px(8.)).left_0().child(menu)))
    }

    /// The newer Nightly Home offers for `tag`, when the instance follows each new one.
    pub(super) fn home_update(&self, tag: &str) -> Option<&Release> {
        self.updates.horizon.as_ref().filter(|_| {
            !tag.is_empty()
                && self
                    .selected_instance()
                    .is_some_and(|i| i.follows_horizon())
        })
    }

    /// Play, with Stop beside it while something can be stopped (`PlayGroup`): Stop while the game runs, Update when the launcher's
    /// version has a newer one, the progress while preparing, updating or starting.
    pub(super) fn play_group(&mut self, tag: &str, ready: bool, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let state = self.selected_game_state();
        if self.picker.builds.busy() && matches!(state, SelectedGameState::Idle) {
            return div()
                .child(ui::quiet("picker-wait", tr("Getting ready…"), PLAY, &t).cursor_default());
        }
        let accent = ui::color(self.look.accent);
        let any_game_active = !matches!(state, SelectedGameState::Idle);
        let is_selected_running = matches!(state, SelectedGameState::SelectedRunning { .. });
        let is_selected_starting = matches!(state, SelectedGameState::SelectedStarting);
        let other_game = match state {
            SelectedGameState::OtherRunning { id } => {
                let (name, has_home) = other_game_info(&self.instances.list, id);
                Some((
                    frame::RowPhase::Running,
                    other_game_label(frame::RowPhase::Running, name),
                    !has_home,
                ))
            }
            SelectedGameState::OtherStarting { id } => {
                let (name, has_home) = other_game_info(&self.instances.list, id);
                Some((
                    frame::RowPhase::Starting,
                    other_game_label(frame::RowPhase::Starting, name),
                    !has_home,
                ))
            }
            _ => None,
        };
        let is_quiet_game = is_selected_running || other_game.is_some();
        let other_without_home = other_game.as_ref().is_some_and(|(_, _, no_home)| *no_home);
        let other_is_running = matches!(state, SelectedGameState::OtherRunning { .. });
        let other_is_starting = matches!(state, SelectedGameState::OtherStarting { .. });
        let update = self.home_update(tag).map(|r| r.tag.clone());
        let installing = update
            .as_ref()
            .and_then(|u| self.installing.as_ref().filter(|(t, _)| t == u))
            .map(|(_, p)| *p);
        // The version this instance keeps, downloading since it was made or edited to play it.
        let own = self
            .selected_instance()
            .and_then(|i| i.version.as_ref())
            .and_then(|v| {
                let queued = self
                    .install_queue
                    .iter()
                    .any(|request| request.release.tag == *v);
                let running = self.installing.as_ref().filter(|(t, _)| t == v);
                running.map(|(_, p)| Some(*p)).or(queued.then_some(None))
            });
        let mine = self
            .selected_instance()
            .is_some_and(|i| self.native_for.as_deref() == Some(i.id.as_str()));
        let building = mine && self.native_step.is_some();
        // Native mods that changed since the last build: Play builds them first, one button.
        let mods = self.selected_instance().filter(|_| !building);
        // While a switched mod is read again, the button keeps its look; a press waits for it.
        let mod_state = mods.and_then(|i| self.native_state_shown(i, cx));
        let needs_build = matches!(
            mod_state,
            Some(native_status::State::NotBuilt | native_status::State::Outdated)
        );
        let waiting_for_update = update.is_some() && self.update_waits();
        let busy: Option<(SharedString, Option<f32>)> =
            match (installing, self.preparing, is_selected_starting) {
                (Some(p), _, _) => Some((tr("Updating").into(), Some(p))),
                (_, _, _) if own.is_some() => Some((tr("Installing").into(), own.flatten())),
                _ if waiting_for_update => Some((tr("Waiting for another download").into(), None)),
                (_, true, _) => Some((
                    tr("Preparing").into(),
                    home::download_progress().map(|(d, n)| d as f32 / n.max(1) as f32),
                )),
                (_, _, true) => Some((
                    self.play_step
                        .now()
                        .unwrap_or(tr("Starting"))
                        .to_owned()
                        .into(),
                    None,
                )),
                // This instance's mods building (Build and play): the build's overall progress,
                // the same figure as its card.
                _ if building => Some((
                    match self.native_stopping {
                        true => tr("Stopping the build…").into(),
                        false => tr("Building mods").into(),
                    },
                    self.native_progress
                        .and_then(|p| build_mode::percent(Some(p)))
                        .map(|percent| percent as f32 / 100.),
                )),
                _ if wait_for_mod_scan(any_game_active, mods.is_some() && mod_state.is_none())
                    && ready
                    && update.is_none() =>
                {
                    Some((tr(MOD_SCAN_BUSY_LABEL).into(), None))
                }
                // One build at a time: another instance's build first, and this one says whose.
                _ if needs_build && self.native_step.is_some() => Some((
                    trf(
                        "Waiting for {instance}",
                        &[(
                            "instance",
                            self.native_for
                                .as_deref()
                                .and_then(|id| self.instances.list.iter().find(|i| i.id == id))
                                .map_or("", |i| i.name.as_str()),
                        )],
                    )
                    .into(),
                    None,
                )),
                _ => None,
            };
        // What is drawn on the accent takes its own ink (white on the default violet), in the
        // light look too, where `white` is the page's dark ink; Stop and the other-instance
        // status pill sit on a quiet fill.
        let on_accent = ui::color(self.look.on_accent);
        let glyph = if is_quiet_game && busy.is_none() {
            white(ink::FULL)
        } else {
            on_accent
        };
        // Stop, while there is something to: its own square beside Play, flat like it.
        let side = |id: &'static str| {
            div()
                .id(id)
                .occlude()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(PLAY))
                .rounded(px(PLAY_RADIUS))
                .cursor_pointer()
                // Only a highlight under the pointer: no button at rest.
                .hover(|s| s.bg(white(fill::ROW_HOVER)))
        };
        // A build under way, a start's pre-launch command (for this instance, or for a starting
        // game with no Home view of its own), or a running game with no Home view of its own (a
        // ported/registry modpack) can be stopped here.
        let stop_pre_launch = (is_selected_starting || (other_is_starting && other_without_home))
            && self.pre_launch_stoppable();
        let stop_other = other_is_running && other_without_home && busy.is_none();
        let prepare_stop = prepare_stop(
            self.prepare_job.is_some(),
            installing,
            own,
            waiting_for_update || building || stop_pre_launch,
        );
        let stop_prepare = prepare_stop == Some(PrepareStop::Inline);
        let stop = (building || stop_pre_launch || stop_other || stop_prepare).then(|| {
            side("play-cancel")
                .child(ui::icon("stop", 18., white(ink::FULL)))
                .tooltip(ui::tip(if building {
                    tr("Stop the build")
                } else if stop_prepare {
                    tr("Cancel preparation")
                } else {
                    tr("Stop")
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    if building {
                        // A second press while it stops would only stop it again.
                        if !this.native_stopping {
                            this.stop_native_build();
                        }
                    } else if stop_prepare {
                        this.cancel_preparation();
                    } else if stop_pre_launch {
                        this.stop_pre_launch();
                    } else {
                        this.stop_selected();
                    }
                    cx.notify();
                }))
        });
        let base = div()
            .relative()
            .flex()
            .items_center()
            .flex_1()
            .min_w(px(120.))
            .h(px(PLAY))
            .cut_straight()
            .rounded(px(PLAY_RADIUS));
        let body = |label: SharedString, icon: &'static str| {
            div()
                .flex()
                .flex_1()
                .h_full()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .px(px(PLAY * 0.375))
                .whitespace_nowrap()
                .font_family(horizon_theme::glass::DISPLAY_FONT)
                .text_size(px(PLAY_TEXT))
                .font_weight(FontWeight::SEMIBOLD)
                // The glyph leans into the press while the pointer is on Play, and eases back
                // when it leaves.
                .child(crate::hover_move(
                    &SharedString::from("play"),
                    div().id("play-glyph").flex().flex_none().child(ui::icon(
                        icon,
                        PLAY_TEXT + 2.,
                        glyph,
                    )),
                    |d, t| d.left(px(3. * t)),
                ))
                .child(label)
        };
        let busy_none = busy.is_none();
        let group = match busy {
            Some((label, progress)) => base
                .bg(accent.opacity(0.35))
                .child(ui::filled(PLAY_RADIUS, progress.unwrap_or(0.), accent))
                .child(
                    ui::tabular(div())
                        .relative()
                        .flex()
                        .flex_1()
                        .justify_center()
                        .px(px(16.))
                        .whitespace_nowrap()
                        .text_color(on_accent)
                        .font_family(horizon_theme::glass::DISPLAY_FONT)
                        .text_size(px(PLAY_TEXT - 2.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(play_busy_caption(&label, progress)),
                ),
            None if is_selected_running => base.bg(white(0.14)).child(keyboard_home_inside(
                body(tr("Stop").into(), "stop")
                    .id("play")
                    .rounded(px(PLAY_RADIUS))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.stop_selected();
                        cx.notify();
                    })),
                glyph,
            )),
            None if other_game.is_some() => {
                let (phase, label, _) = other_game.unwrap();
                let dot_tone = match phase {
                    frame::RowPhase::Running => ui::Tone::Live,
                    frame::RowPhase::Starting => ui::Tone::Busy,
                };
                base.max_w(px(280.))
                    .bg(white(0.14))
                    .text_color(white(ink::FULL))
                    .child(
                        div()
                            .id("play")
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .items_center()
                            .justify_center()
                            .gap(px(10.))
                            .px(px(18.))
                            .font_family(horizon_theme::glass::FONT)
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .cursor_default()
                            .tooltip(ui::tip(label.clone()))
                            .child(ui::dot(dot_tone))
                            .child(div().min_w_0().truncate().child(label)),
                    )
            }
            None => {
                let owner = if horizon_launcher::developer_offline::selected() {
                    Some(true)
                } else {
                    self.owner
                };
                // `HORIZON_LAUNCHER_PREVIEW_OWNER=1`: Play as for an owner with the game's files
                // ready, to drive Build and play in debug builds without a sign-in.
                let preview = cfg!(debug_assertions)
                    && std::env::var_os("HORIZON_LAUNCHER_PREVIEW_OWNER").is_some_and(|v| v == "1");
                let (ready, owner) = if preview {
                    (true, Some(true))
                } else {
                    (ready, owner)
                };
                let press = play_press(ready, owner, self.pending_build_import.is_some());
                let build_first =
                    needs_build && update.is_none() && matches!(press, PlayPress::Play);
                let (label, icon) = match &update {
                    Some(_) => (tr("Update"), "download-04"),
                    None if build_first => (tr("Build and play"), "hammer"),
                    None => (tr(play_label(press, owner)), "play"),
                };
                let main = crate::track_hover(
                    body(label.into(), icon).id("play").cursor_pointer(),
                    SharedString::from("play"),
                );
                let main = match (&update, press) {
                    (None, PlayPress::Play) if build_first => {
                        main.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            if this.native_state_pending(cx) {
                                return;
                            }
                            if this.play_blocked_by_migration() {
                                cx.notify();
                                return;
                            }
                            this.play_after_build = this.selected_instance().map(|i| i.id.clone());
                            if this.settings.native_mods_allowed_at.is_some() {
                                this.build_native();
                            } else {
                                this.request_native_build_consent();
                            }
                            cx.notify();
                        }))
                    }
                    (Some(_), _) => main.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.install_update();
                        cx.notify();
                    })),
                    (None, PlayPress::Play) => {
                        // The way straight into a world or a server is on Home.
                        let main = main.tooltip(ui::tip(tr("Opens the game's title screen")));
                        main.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            if this.native_state_pending(cx) {
                                return;
                            }
                            this.picker.open = false;
                            this.play();
                            cx.notify();
                        }))
                    }
                    (None, PlayPress::PrepareThenPlay) => {
                        main.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.picker.open = false;
                            this.prepare_and_play();
                            cx.notify();
                        }))
                    }
                    // No account here owns the game: the button says "Sign in to play", so a
                    // press signs in.
                    (None, PlayPress::Nothing) if owner == Some(false) => {
                        main.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.picker.open = false;
                            this.sign_in_to_play();
                            cx.notify();
                        }))
                    }
                    (None, PlayPress::Nothing) => main.opacity(0.5).cursor_default(),
                };
                (base.bg(accent).text_color(on_accent)).child(keyboard_home_inside(
                    main.rounded(px(PLAY_RADIUS)),
                    on_accent,
                ))
            }
        };
        // Ready to play: the accent's glow comes up under the pointer, a press dims it.
        let primary = !any_game_active && busy_none;
        let group = group
            .id("play-group")
            .group("play-glyph")
            .when(primary, |d| {
                d.hover(|s| s.opacity(0.9)).active(|s| s.opacity(0.82))
            });
        // Play and Stop are each pressed on their own, so each takes the focus; the group, which
        // presses nothing, doesn't.
        let stop = stop.map(|stop| keyboard(stop, &t));
        let wrap = div()
            .relative()
            .flex()
            .items_center()
            .gap(px(8.))
            .w_full()
            .child(group)
            .children(stop);
        // Don't attach the preparation's Stop to an unrelated download's
        // progress, or replace a build's own Stop.
        if prepare_stop == Some(PrepareStop::Separate) {
            let cancel = hero_button("cancel-prepare", "stop", tr("Cancel preparation").into())
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.cancel_preparation();
                    cx.notify();
                }));
            return div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(wrap)
                .child(keyboard(cancel, &t));
        }
        wrap
    }
}

pub(super) fn play_notice(message: String, t: &Theme) -> Div {
    let copied = message.clone();
    crate::glass::plate(radius::PANEL)
        .flex()
        .flex_col()
        .gap(px(12.))
        .p(px(16.))
        .border_1()
        .border_color(ui::danger().opacity(0.45))
        .child(
            div()
                .flex()
                .items_start()
                .gap(px(10.))
                .child(ui::icon("information-circle", 18., ui::danger()))
                // Room for the Dismiss button laid over this corner.
                .pr(px(28.))
                .child(
                    ui::text(14., FontWeight::NORMAL, ink::FULL)
                        .flex_1()
                        .min_w_0()
                        .debug_selector(|| "home-play-notice-message".into())
                        .child(message),
                ),
        )
        .child(
            div().flex().child(
                ui::button(
                    notice_copy_id(&copied).into(),
                    tr("Copy error").to_string().into(),
                    crate::Kind::Ghost,
                    t,
                )
                .debug_selector(|| "home-play-notice-copy".into())
                .on_click(move |_, _, cx| {
                    copy_to_clipboard(cx, gpui::ClipboardItem::new_string(copied.clone()));
                }),
            ),
        )
}

/// The × in a [`play_notice`]'s corner; `clear` drops the error it shows.
pub(super) fn dismiss_notice(
    id: &'static str,
    t: &Theme,
    cx: &mut Context<Launcher>,
    clear: impl Fn(&mut Launcher) + 'static,
) -> impl IntoElement {
    let button = div()
        .id(id)
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .size(px(28.))
        .rounded(px(radius::CONTROL))
        .cursor_pointer()
        .text_size(px(18.))
        .text_color(white(ink::BODY))
        .hover(|s| s.bg(white(0.1)).text_color(white(ink::FULL)))
        .child("×")
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            clear(this);
            cx.notify();
        }));
    div()
        .absolute()
        .top(px(10.))
        .right(px(10.))
        .child(crate::keyboard(button, t).a11y_name(tr("Dismiss")))
}

/// One of the two buttons at the hero title's right: 40 px glass with an 18 px icon and its
/// label, the icons in one stroke and ink so the pair reads as one.
fn hero_button(id: &'static str, icon: &'static str, label: SharedString) -> Stateful<Div> {
    let id = SharedString::from(id);
    let group = SharedString::from(format!("{id}-group"));
    let a11y_id = id.clone();
    let name = label.clone();
    crate::a11y::control(
        a11y_id,
        track_hover(
            div()
                .id(id.clone())
                .group(group.clone())
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .h(px(40.))
                .pl(px(14.))
                .pr(px(16.))
                .rounded(px(radius::CONTROL))
                .bg(white(fill::BUTTON))
                .cursor_pointer()
                .font_family(horizon_theme::glass::FONT)
                .text_size(px(14.))
                .line_height(px(20.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(white(ink::BODY))
                .hover(|s| s.text_color(white(ink::FULL)))
                .active(|s| s.bg(white(0.18)))
                .child(ui::hover_edge(&id, radius::CONTROL, 0.06))
                .child(
                    ui::icon(icon, 18., white(ink::STRONG))
                        .group_hover(group, |s| s.text_color(white(ink::FULL)))
                        .relative(),
                )
                .child(div().relative().child(label)),
            id,
        ),
        gpui::Role::Button,
        name,
    )
}

/// When something was last played, as the mockup writes it: "just now", "25 min ago", "2 hours
/// ago" within a day, then "yesterday", then the day ("Oct 31").
pub(super) fn last_played(when: std::time::SystemTime) -> String {
    let local: chrono::DateTime<chrono::Local> = when.into();
    since(
        std::time::SystemTime::now()
            .duration_since(when)
            .unwrap_or_default(),
        (chrono::Local::now().date_naive() - local.date_naive()).num_days(),
        &local.format("%Y-%m-%d").to_string(),
    )
}

/// [`last_played`] from how long ago it was, how many calendar days back, and its date.
fn since(ago: Duration, days: i64, date: &str) -> String {
    match ago.as_secs() / 60 {
        0 => tr("just now").into(),
        m @ 1..=59 => trf("{count} min ago", &[("count", &m.to_string())]),
        60..=119 => tr("1 hour ago").into(),
        m if m < 24 * 60 => trf("{count} hours ago", &[("count", &(m / 60).to_string())]),
        _ if days <= 1 => tr("yesterday").into(),
        _ => glass_versions::published(date, ""),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PrepareStop {
    Inline,
    Separate,
}

fn prepare_stop(
    active: bool,
    updating: Option<f32>,
    installing: Option<Option<f32>>,
    occupied: bool,
) -> Option<PrepareStop> {
    active.then_some(if updating.is_some() || installing.is_some() || occupied {
        PrepareStop::Separate
    } else {
        PrepareStop::Inline
    })
}

fn play_busy_caption(label: &str, progress: Option<f32>) -> String {
    match progress {
        Some(p) => format!("{label} {:.0}%", p * 100.),
        None => format!("{label}…"),
    }
}

fn wait_for_mod_scan(running: bool, pending: bool) -> bool {
    !running && pending
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(debug_assertions)]
    #[gpui::test]
    async fn play_notice_wraps_long_errors(cx: &mut gpui::TestAppContext) {
        struct ErrorNotice;

        impl Render for ErrorNotice {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().w(px(300.)).child(play_notice(
                    "Could not read the instance settings. Check the file permissions and retry saving your settings.".into(),
                    &Theme::for_appearance(
                        backend::Appearance::Dark,
                        horizon_launcher::themes::Accent::VIOLET,
                        gpui::WindowAppearance::Dark,
                    ),
                ))
            }
        }

        let (_, window) = cx.add_window_view(|_, _| ErrorNotice);
        let message = window.debug_bounds("home-play-notice-message").unwrap();
        assert!(message.right() <= px(300.));
        assert!(message.size.height > px(20.), "the error wraps");
    }

    #[cfg(debug_assertions)]
    #[gpui::test]
    async fn play_notice_offers_a_copy_error_button(cx: &mut gpui::TestAppContext) {
        struct ErrorNotice;

        impl Render for ErrorNotice {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().w(px(300.)).child(play_notice(
                    "Could not read the instance settings.".into(),
                    &Theme::for_appearance(
                        backend::Appearance::Dark,
                        horizon_launcher::themes::Accent::VIOLET,
                        gpui::WindowAppearance::Dark,
                    ),
                ))
            }
        }

        let (_, window) = cx.add_window_view(|_, _| ErrorNotice);
        let copy = window.debug_bounds("home-play-notice-copy").unwrap();
        assert!(copy.size.width > px(0.) && copy.size.height > px(0.));
    }

    #[test]
    fn an_unrelated_install_keeps_its_progress_and_prepare_gets_its_own_stop() {
        use PrepareStop::{Inline, Separate};
        for (update, install) in [
            (Some(0.5), None),
            (None, Some(None)),
            (None, Some(Some(0.2))),
        ] {
            assert_eq!(prepare_stop(true, update, install, false), Some(Separate));
            assert_eq!(prepare_stop(false, update, install, false), None);
        }
        assert_eq!(prepare_stop(true, None, None, true), Some(Separate));
        assert_eq!(prepare_stop(true, None, None, false), Some(Inline));
    }

    #[test]
    fn a_pending_scan_delays_play_but_keeps_stop_available() {
        assert!(wait_for_mod_scan(false, true));
        assert!(!wait_for_mod_scan(true, true));
        assert!(!wait_for_mod_scan(false, false));
    }

    #[test]
    fn play_shows_one_ellipsis_while_reading_mods() {
        use crate::i18n::{tr_in, Language};

        for (language, expected) in [
            (Language::English, "Reading the mods…"),
            (Language::Russian, "Чтение модов…"),
        ] {
            let label = tr_in(language, MOD_SCAN_BUSY_LABEL);
            assert_eq!(play_busy_caption(label, None), expected);
        }
    }

    #[test]
    fn last_played_counts_hours_within_a_day_then_days() {
        let m = |min: u64| Duration::from_secs(min * 60);
        assert_eq!(since(m(0), 0, "2026-11-03"), "just now");
        assert_eq!(since(m(25), 0, "2026-11-03"), "25 min ago");
        assert_eq!(since(m(130), 0, "2026-11-03"), "2 hours ago");
        // Under 24 hours, even across midnight.
        assert_eq!(since(m(20 * 60), 1, "2026-11-02"), "20 hours ago");
        assert_eq!(since(m(30 * 60), 1, "2026-11-02"), "yesterday");
        assert_eq!(since(m(3 * 24 * 60), 3, "2026-10-31"), "Oct 31");
    }
}
