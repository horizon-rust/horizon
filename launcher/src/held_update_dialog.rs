//! The question before an instance moves to a build some of its mods don't load on
//! (`horizon_launcher::held_update`), and Home's notice while it stays where it is.
use super::*;
use horizon_launcher::held_update::{
    self, Check, Failed, Fitting, Mods, Outcome, State, Unfit, Waiting,
};
use horizon_theme::glass::radius;

/// What the window knows of the instances held back from a newer build.
pub(crate) struct Held {
    waiting: Vec<Waiting>,
    checking: bool,
    /// Something changed while a check ran: check again after it.
    again: bool,
    /// The instance whose question the player opened, whatever was answered before.
    open: Option<String>,
    /// The update under way: its last step.
    busy: Option<String>,
    error: Option<String>,
    /// The update that changed nothing: of which instance, to which build, and what failed.
    failed: Option<(String, String, Failed)>,
    preview: bool,
    focus: FocusHandle,
    stay_focus: FocusHandle,
    update_focus: FocusHandle,
    without_focus: FocusHandle,
}

impl Held {
    pub(crate) fn new(cx: &mut Context<Launcher>) -> Self {
        Self {
            waiting: Vec::new(),
            checking: false,
            again: false,
            open: None,
            busy: None,
            error: None,
            failed: None,
            preview: false,
            focus: cx.focus_handle(),
            stay_focus: cx.focus_handle().tab_stop(true),
            update_focus: cx.focus_handle().tab_stop(true),
            without_focus: cx.focus_handle().tab_stop(true),
        }
    }

    /// Whether a check couldn't be made, so it is worth another try.
    pub(crate) fn unknown(&self) -> bool {
        let unknown = |w: &Waiting| matches!(w.state, State::Unknown(_));
        self.waiting.iter().any(unknown)
    }
}

impl Launcher {
    /// Checks the mods of every held instance on a thread ([`held_update::settle`]).
    pub(crate) fn check_held(&mut self) {
        if self.held.preview {
            return;
        }
        if self.held.checking {
            self.held.again = true;
            return;
        }
        self.held.checking = true;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Held(held_update::settle()));
        });
    }

    pub(crate) fn held_checked(&mut self, waiting: Vec<Waiting>) {
        self.held.checking = false;
        self.held.waiting = waiting;
        self.reload_instances();
        if std::mem::take(&mut self.held.again) {
            self.check_held();
        }
    }

    /// Opens the question of the instance `id` again, on its mods as they are now.
    pub(crate) fn ask_held(&mut self, id: String) {
        self.held.open = Some(id);
        self.held.error = None;
        self.check_held();
    }

    /// The selected instance's builds when it is held back: what it plays and the newer one.
    fn held_builds(&self) -> Option<(String, String)> {
        self.selected_instance()?
            .held_back(&self.installed, self.settings.selected.as_deref())
    }

    /// The selected instance's checked state, while it still goes for the builds it has.
    fn held_now(&self) -> Option<&Waiting> {
        let id = &self.selected_instance()?.id;
        if self.held.preview {
            return self.held.waiting.first();
        }
        let (on, to) = self.held_builds()?;
        let w = self.held.waiting.iter().find(|w| w.id == *id)?;
        (w.on == on && w.to == to).then_some(w)
    }

    /// What failed in the last try of the update `w` is about.
    fn held_failed(&self, w: &Waiting) -> Option<&Failed> {
        let (id, to, failed) = self.held.failed.as_ref()?;
        (*id == w.id && *to == w.to).then_some(failed)
    }

    fn stay_held(&mut self) {
        self.held.failed = None;
        let Some(w) = self.held_now().cloned() else {
            return;
        };
        self.held.open = None;
        self.held.error = None;
        if self.held.preview {
            if let (Some(w), State::Ask(check)) = (self.held.waiting.first_mut(), w.state) {
                w.state = State::Stayed(check);
            }
            return;
        }
        if let State::Ask(check) = &w.state {
            if let Err(e) = held_update::stay(&w.id, &w.to) {
                self.client_error = Some(e);
            }
            // Not asked again in this window even when the answer couldn't be saved.
            let stayed = State::Stayed(check.clone());
            for other in self.held.waiting.iter_mut().filter(|o| o.id == w.id) {
                other.state = stayed.clone();
            }
        }
        self.reload_instances();
    }

    /// Updates the selected instance; `without_failed`, going on without the mods whose versions
    /// couldn't be installed the last time. A check that couldn't be made is made again first:
    /// nothing is updated on a guess.
    fn update_held(&mut self, without_failed: bool) {
        let Some(w) = self.held_now().cloned() else {
            return;
        };
        if self.held.busy.is_some() || self.held.preview {
            return;
        }
        let failed = self.held_failed(&w).filter(|_| without_failed).cloned();
        let check = match (failed, w.state) {
            (Some(failed), _) => Check {
                on: w.on,
                to: w.to,
                mods: failed.mods,
                worlds: failed.worlds,
            },
            (None, State::Ask(check) | State::Stayed(check)) => check,
            (None, State::Unknown(_)) => {
                self.held.failed = None;
                return self.ask_held(w.id);
            }
        };
        self.held.busy = Some(tr("Updating…").to_string());
        self.held.error = None;
        self.held.failed = None;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let step = |line: &str, f: f32| {
                let _ = tx.send(Msg::HeldStep(format!("{line} {:.0}%", f * 100.)));
            };
            let result = match held_update::update(&w.id, &check, &step) {
                Ok(Outcome::Done) => Ok(None),
                Ok(Outcome::Failed(failed)) => Ok(Some((w.id, check.to, failed))),
                Ok(Outcome::Changed) => Err(held_update::changed().to_owned()),
                Err(e) => Err(e),
            };
            let _ = tx.send(Msg::HeldUpdated(result));
        });
    }

    pub(crate) fn held_step(&mut self, step: String) {
        if self.held.busy.is_some() {
            self.held.busy = Some(step);
        }
    }

    pub(crate) fn held_updated(
        &mut self,
        result: Result<Option<(String, String, Failed)>, String>,
    ) {
        self.held.busy = None;
        match result {
            Ok(Some(failed)) => self.held.failed = Some(failed),
            Ok(None) => {
                self.held.open = None;
                self.reload_instances();
                self.native_look_again(None, None);
            }
            Err(e) => self.held.error = Some(e),
        }
        self.check_held();
    }

    /// The question, when the selected instance has one and nothing else is under way.
    pub(crate) fn held_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let opened = self.held.open.clone();
        let w = self.held_now()?.clone();
        let opened = opened.as_deref() == Some(w.id.as_str()) && !self.held.checking;
        let failed = self.held_failed(&w).cloned();
        let asks =
            (matches!(w.state, State::Ask(_)) || failed.is_some()) && self.page == Page::Play;
        let busy = self.held.busy.is_some();
        let elsewhere = self.client.is_some()
            || self.starting_client.is_some()
            || self.pending_consent.is_some()
            || self.pending_build_import.is_some()
            || self.welcoming()
            || self.asking_consent()
            || self.asking_owner();
        if !(opened || asks || busy) || elsewhere {
            return None;
        }
        if !self.held.focus.contains_focused(window, cx) {
            window.focus(&self.held.focus, cx);
        }
        let t = self.theme;
        let (on, to) = held_update::names(&w.on, &w.to);
        // After a failed try: what going on without the mods that failed does.
        let check = match (&failed, &w.state) {
            (Some(failed), _) => Some(Check {
                on: w.on.clone(),
                to: w.to.clone(),
                mods: failed.mods.clone(),
                worlds: failed.worlds.clone(),
            }),
            (None, State::Ask(check) | State::Stayed(check)) => Some(check.clone()),
            (None, State::Unknown(_)) => None,
        };
        let check = check.as_ref();
        let lead = match (&failed, &w.state) {
            (Some(_), _) => trf(
                "Nothing was changed: {instance} stays on {on}. You can try again, or go on without what failed.",
                &[("instance", &w.name), ("on", &on)],
            ),
            (None, State::Unknown(why)) => held_update::unknown(&to, why),
            (None, State::Ask(check) | State::Stayed(check)) => held_update::headline(check),
        };
        let worlds = check.map_or(&[][..], |c| &c.worlds);
        // Staying is the way that loses nothing: the main choice whenever a mod is left out.
        let safe = check.is_some_and(|c| c.mods.unfit.is_empty() && c.worlds.is_empty());
        let (stay_kind, update_kind) = match safe {
            true => (Kind::Secondary, Kind::Primary),
            false => (Kind::Primary, Kind::Secondary),
        };
        let (stay_kind, update_kind) = match failed {
            Some(_) => (Kind::Secondary, Kind::Primary),
            None => (stay_kind, update_kind),
        };
        let update_label = match (worlds.len(), safe) {
            _ if failed.is_some() => tr("Try again"),
            _ if check.is_none() => tr("Check again"),
            (0, true) => tr("Update"),
            (0, false) => tr("Update anyway"),
            (n, _) => native_mods::fit::back_up_and_update(n),
        };
        let mut body = div()
            .id("held-update-mods")
            .max_h(px(300.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(16.));
        if let Some(check) = check {
            body = body.children(rows(
                tr("Updated along with the game"),
                check.mods.fitting.iter().map(|m| {
                    let note = format!("{} → {}", m.from, m.to);
                    (m.name.clone(), note)
                }),
                &t,
            ));
            body = body.children(rows(
                tr("Left out for now"),
                check
                    .mods
                    .unfit
                    .iter()
                    .map(|m| (m.name.clone(), held_update::sentence(&m.why))),
                &t,
            ));
        }
        let mut notes = div().flex().flex_col().gap(px(8.));
        if check.is_some_and(|c| !c.mods.unfit.is_empty()) {
            notes = notes.child(note(
                tr("Mods that are left out stay installed. They come back once they have a version that fits.").into(),
                t.muted,
            ));
        }
        if !worlds.is_empty() {
            notes = notes.child(note(
                native_mods::fit::update_worlds(&held_update::world_names(worlds)),
                t.warn,
            ));
        }
        notes = notes.child(note(
            tr("If you stay, you can update later from Home.").into(),
            t.muted,
        ));
        let foot = match &self.held.busy {
            Some(step) => crate::glass_ui::tabular(div()).child(note(step.clone(), t.ink)),
            None => div()
                .flex()
                .flex_wrap()
                .justify_end()
                .gap(px(12.))
                .child(
                    button(
                        "held-update-stay",
                        trf("Stay on {build}", &[("build", &on)]),
                        stay_kind,
                        &t,
                    )
                    .track_focus(&self.held.stay_focus)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.stay_held();
                        cx.notify();
                    })),
                )
                .child(
                    button("held-update-take", update_label, update_kind, &t)
                        .track_focus(&self.held.update_focus)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.update_held(false);
                            cx.notify();
                        })),
                )
                .children(failed.as_ref().map(|failed| {
                    let label = held_update::go_on_without(failed);
                    button("held-update-without", label, Kind::Secondary, &t)
                        .track_focus(&self.held.without_focus)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.update_held(true);
                            cx.notify();
                        }))
                })),
        };
        let plate = if t.glass {
            crate::glass_ui::dialog_plate(radius::MODAL)
        } else {
            plate(&t).bg(t.surface).rounded(px(16.)).shadow_lg()
        };
        Some(
            div()
                .track_focus(&self.held.focus)
                .tab_group()
                .tab_stop(false)
                .absolute()
                .inset_0()
                .occlude()
                .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                    match ev.keystroke.key.as_str() {
                        "escape" if this.held.busy.is_none() => this.stay_held(),
                        "tab" => {
                            KEYBOARD.store(true, Ordering::Relaxed);
                            let mut stops = vec![&this.held.stay_focus, &this.held.update_focus];
                            let failed = this.held_now().and_then(|w| this.held_failed(w));
                            stops.extend(failed.map(|_| &this.held.without_focus));
                            let at = stops.iter().position(|stop| stop.is_focused(window));
                            let next = match (at, ev.keystroke.modifiers.shift) {
                                (None, _) => 0,
                                (Some(at), false) => (at + 1) % stops.len(),
                                (Some(at), true) => (at + stops.len() - 1) % stops.len(),
                            };
                            window.focus(stops[next], cx);
                        }
                        _ => return,
                    }
                    cx.stop_propagation();
                    cx.notify();
                }))
                .flex()
                .items_center()
                .justify_center()
                .p(px(24.))
                .bg(crate::glass_ui::scrim())
                .child(
                    plate
                        .w(px(560.))
                        .max_w_full()
                        .p(px(28.))
                        .flex()
                        .flex_col()
                        .gap(px(18.))
                        .child(
                            div()
                                .text_size(px(24.))
                                .font_weight(FontWeight::BOLD)
                                .child(trf("Update {instance}?", &[("instance", &w.name)])),
                        )
                        .child(div().text_size(px(15.)).child(lead))
                        .child(body)
                        .child(notes)
                        .children(
                            failed
                                .iter()
                                .flat_map(|f| &f.said)
                                .map(|e| note(e.clone(), t.danger)),
                        )
                        .children(self.held.error.clone().map(|e| note(e, t.danger)))
                        .child(foot),
                ),
        )
    }

    /// Home's line while the selected instance stays on its build, with the way to update.
    pub(crate) fn held_notice(&self, cx: &mut Context<Self>) -> Option<Div> {
        let t = self.theme;
        let id = self.selected_instance()?.id.clone();
        let w = self.held_now();
        let (on, to) = match w {
            Some(w) => (w.on.clone(), w.to.clone()),
            None => self.held_builds()?,
        };
        let (on, to) = held_update::names(&on, &to);
        let why = match w.map(|w| &w.state) {
            None => trf("Checking your mods against {build}…", &[("build", &to)]),
            Some(State::Unknown(why)) => held_update::unknown(&to, why),
            Some(State::Ask(check) | State::Stayed(check)) => held_update::headline(check),
        };
        let line = format!("{} {why}", trf("Staying on {build}.", &[("build", &on)]));
        let action = (w.is_some() && self.held.busy.is_none()).then(|| {
            button(
                "held-update-open",
                trf("Update to {build}…", &[("build", &to)]),
                Kind::Secondary,
                &t,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.ask_held(id.clone());
                cx.notify();
            }))
        });
        let shell = if t.glass {
            crate::glass::plate(radius::PANEL)
        } else {
            plate(&t)
        };
        Some(
            shell
                .flex()
                .flex_col()
                .gap(px(12.))
                .p(px(16.))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(10.))
                        .child(crate::glass_ui::icon("information-circle", 18., t.muted))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(14.))
                                .line_height(px(21.))
                                .child(line),
                        ),
                )
                .children(action.map(|a| div().flex().child(a))),
        )
    }

    /// `HORIZON_LAUNCHER_PAGE=held-update` (or `-fits`, `-worlds`, `-stayed`, `-unknown`, `-failed`) in debug
    /// builds: Home with the question for made-up mods, for screenshots.
    pub(crate) fn held_preview_from_env(&mut self) {
        let page = std::env::var("HORIZON_LAUNCHER_PAGE").unwrap_or_default();
        let Some(kind) = page
            .strip_prefix("held-update")
            .filter(|_| cfg!(debug_assertions))
        else {
            return;
        };
        let fitting = |id: &str, name: &str, from: &str, to: &str| Fitting {
            id: id.into(),
            name: name.into(),
            from: from.into(),
            to: to.into(),
            drops: false,
        };
        let unfit = |id: &str, name: &str, why: String| Unfit {
            id: id.into(),
            name: name.into(),
            version: "1.0.0".into(),
            why,
        };
        let mut mods = Mods {
            total: 7,
            fitting: vec![
                fitting("lanterns", "Lanterns", "1.4.0", "1.5.0"),
                fitting("coords-hud", "Coords HUD", "2.0.1", "2.1.0"),
            ],
            unfit: Vec::new(),
        };
        if !matches!(kind, "-fits" | "-failed") {
            mods.unfit = vec![
                unfit(
                    "deep-caves",
                    "Deep Caves",
                    tr("it uses the game's internals").into(),
                ),
                unfit(
                    "cave-lights",
                    "Cave Lights",
                    trf(
                        "it needs {library}, which doesn't fit",
                        &[("library", "Deep Caves")],
                    ),
                ),
            ];
        }
        let (on, to) = ("nightly-2026-11-21-aaaaaaa", "nightly-2026-11-22-bbbbbbb");
        let check = Check {
            on: on.into(),
            to: to.into(),
            mods,
            worlds: match kind {
                "-worlds" => vec![hollow_hills()],
                _ => Vec::new(),
            },
        };
        let Some((id, name)) = self
            .selected_instance()
            .map(|i| (i.id.clone(), i.name.clone()))
        else {
            return;
        };
        self.held.preview = true;
        if kind == "-failed" {
            let why = "No connection: timed out";
            let mut left = check.mods.clone();
            left.fitting.remove(0);
            left.unfit = vec![unfit("lanterns", "Lanterns", why.into())];
            let failed = Failed {
                said: vec![format!("Lanterns wasn't updated: {why}")],
                count: 1,
                mods: left,
                worlds: vec![hollow_hills()],
            };
            self.held.failed = Some((id.clone(), to.into(), failed));
        }
        self.held.waiting = vec![Waiting {
            id,
            name,
            on: on.into(),
            to: to.into(),
            state: match kind {
                "-stayed" => State::Stayed(check),
                "-unknown" => State::Unknown(
                    tr("The build's mod tools couldn't be read. Check your internet connection.")
                        .into(),
                ),
                _ => State::Ask(check),
            },
        }];
    }
}

/// The preview's world.
fn hollow_hills() -> horizon_launcher::worlds::World {
    horizon_launcher::worlds::World {
        folder: "hollow".into(),
        path: "hollow".into(),
        name: "Hollow Hills".into(),
        mode: "Survival",
        last_played: std::time::UNIX_EPOCH,
        version: None,
        size: 0,
        icon: None,
        mods: Vec::new(),
    }
}

fn note(text: String, colour: Hsla) -> Div {
    div()
        .text_size(px(13.))
        .line_height(px(19.))
        .text_color(colour)
        .child(text)
}

/// A headed list of mods, each with what happens to it; None when there are none.
fn rows(
    head: &'static str,
    mods: impl Iterator<Item = (String, String)>,
    t: &Theme,
) -> Option<Div> {
    let mut mods = mods.peekable();
    mods.peek()?;
    Some(
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.muted)
                    .child(head),
            )
            .children(mods.map(|(name, what)| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().text_size(px(15.)).child(name))
                    .child(note(what, t.muted))
            })),
    )
}
