//! Settings' Accounts page: a large card for who plays now, the other accounts one click away
//! under it, and adding one. A sign-in under way (its code, progress or problem) takes the
//! place of the switcher.

use super::*;
use crate::glass_ui::{self as ui, white, Tone};
use horizon_theme::glass::{ink, radius};

fn display(size: f32, label: impl Into<SharedString>) -> Div {
    div()
        .font_family(horizon_theme::glass::DISPLAY_FONT)
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(size))
        .line_height(px(size * 1.25))
        .text_color(white(ink::FULL))
        .child(label.into())
}

fn note(label: impl Into<SharedString>) -> Div {
    ui::text(13., FontWeight::NORMAL, 0.6).child(label.into())
}

/// A round chip of the switcher.
fn chip(id: impl Into<SharedString>, t: &Theme) -> Stateful<Div> {
    keyboard(
        div()
            .id(id.into())
            .flex()
            .items_center()
            .gap(px(10.))
            .h(px(48.))
            .max_w_full()
            .pl(px(8.))
            .pr(px(16.))
            .rounded_full()
            .bg(white(0.06))
            .hover(|s| s.bg(white(0.12)))
            .cursor_pointer(),
        t,
    )
}

impl Launcher {
    pub(super) fn glass_account(&mut self, cx: &mut Context<Self>) -> Div {
        let page = div().flex().flex_col().gap(px(14.)).px(px(14.)).pb(px(14.));
        let signing_in = self.sign_in_target.is_some()
            || !matches!(self.sign_in_state, None | Some(SignInState::Done(Ok(_))))
            || account::client_id().is_none();
        let Some(current) = self.accounts.selected().cloned() else {
            return page.child(if signing_in {
                self.glass_sign_in(cx)
            } else {
                self.glass_signed_out(cx)
            });
        };
        let page = page.child(self.glass_current_player(&current, cx));
        #[cfg(target_os = "linux")]
        let page = page.child(self.sign_in_storage(&current, cx));
        let page = page.children(self.keychain.clone().map(note));
        if signing_in {
            page.child(self.glass_sign_in(cx))
        } else {
            page.child(self.glass_switcher(&current, cx))
        }
    }

    fn glass_signed_out(&mut self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        div()
            .flex()
            .flex_col()
            .items_center()
            .text_center()
            .gap(px(14.))
            .py(px(32.))
            .child(microsoft::logo(40.))
            .child(display(24., tr("Sign in to play")))
            .child(note(tr(
                "Use the Microsoft account that owns Minecraft: Java Edition.",
            )))
            .child(
                ui::solid("glass-sign-in", tr("Sign in with Microsoft"), 46., 15., &t)
                    .w(px(280.))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.start_sign_in();
                        cx.notify();
                    })),
            )
            .child(note(tr("Microsoft's page opens in your browser.")))
    }

    /// The sign-in's code, progress or problem, and its buttons.
    fn glass_sign_in(&mut self, cx: &mut Context<Self>) -> Div {
        let (title, detail, action) = self.sign_in_parts(cx);
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(12.))
            .p(px(20.))
            .rounded(px(16.))
            .bg(white(0.045))
            .child(display(18., title))
            .child(ui::text(14., FontWeight::NORMAL, 0.65).child(detail))
            .children(action)
    }

    fn glass_face(&self, uuid: &str, size: f32) -> Div {
        self.profile_heads
            .draw(Some(uuid), size, size * 0.22, self.scale, &self.theme)
    }

    fn glass_current_player(&mut self, player: &account::Account, cx: &mut Context<Self>) -> Div {
        use account::session::State;
        let t = self.theme;
        let uuid = player.uuid.clone();
        let phase = self.auth_progress.get(&uuid).map(|p| p.label());
        let busy = self.auth_busy.contains_key(&uuid);
        let status = self.auth_status.get(&uuid);
        let needs_sign_in = status.is_some_and(|s| s.state == State::SignInRequired);
        let (tone, state) = match (phase, status) {
            (Some(phase), _) => (Tone::Busy, tr(phase)),
            (None, Some(s)) if s.state == State::Ready => {
                (Tone::Live, tr("Ready for online servers"))
            }
            (None, Some(s)) => (Tone::Warn, tr(s.label())),
            (None, None) => (Tone::Off, tr("Sign-in not checked")),
        };
        // What went wrong, where the state's own words don't say it.
        let problem = status
            .filter(|s| !busy && s.message != s.label())
            .map(|s| note(tr(&s.message)));
        let action = |id: &'static str, label: &'static str| {
            let button = button(id, label, Kind::Secondary, &t);
            if busy {
                disabled(button)
            } else {
                button
            }
        };
        let check = if needs_sign_in {
            let uuid = uuid.clone();
            action("account-check", "Sign in again").when(!busy, |b| {
                b.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.re_sign_in(&uuid);
                    cx.notify();
                }))
            })
        } else {
            let uuid = uuid.clone();
            action("account-check", tr("Check sign-in")).when(!busy, |b| {
                b.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.refresh_account(uuid.clone());
                    cx.notify();
                }))
            })
        };
        let sign_out = action("account-sign-out", "Sign out").when(!busy, |b| {
            let uuid = uuid.clone();
            b.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.sign_out_account(uuid.clone());
                cx.notify();
            }))
        });
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(24.))
            .p(px(24.))
            .rounded(px(20.))
            .bg(ui::color(ui::look().accent).opacity(0.2))
            .child(self.glass_face(&uuid, 112.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .gap(px(6.))
                    .min_w(px(220.))
                    .child(note(tr("Playing as")))
                    .child(display(32., player.name.clone()).truncate())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(ui::dot(tone))
                            .child(note(state)),
                    )
                    .children(problem)
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(8.))
                            .mt(px(8.))
                            .child(check)
                            .child(sign_out),
                    ),
            )
    }

    /// The other accounts, one click from playing, and adding one.
    fn glass_switcher(&mut self, current: &account::Account, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let mut chips = div().flex().flex_wrap().gap(px(8.));
        for (i, other) in self.accounts.accounts.clone().into_iter().enumerate() {
            if other.uuid == current.uuid {
                continue;
            }
            let uuid = other.uuid.clone();
            chips = chips.child(
                chip(format!("select-{i}"), &t)
                    .child(self.glass_face(&other.uuid, 32.))
                    .child(display(14., other.name).truncate())
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.play_as(&uuid);
                        cx.notify();
                    })),
            );
        }
        let add = chip("account-add", &t)
            .pl(px(16.))
            .child(ui::icon("plus-sign", 16., white(ink::FULL)))
            .child(display(14., tr("Add account")))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.start_sign_in();
                cx.notify();
            }));
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .rounded(px(radius::ROW))
            .when(self.accounts.accounts.len() > 1, |d| {
                d.child(note(tr("Switch to")))
            })
            .child(chips.child(add))
    }

    fn sign_out_account(&mut self, uuid: String) {
        let Some(generation) = self.begin_auth_job(&uuid) else {
            return;
        };
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Msg::AccountProgress(
                uuid.clone(),
                generation,
                account::session::Phase::SigningOut,
            ));
            let result = Accounts::sign_out(account::store(), &uuid)
                .map(|accounts| accounts.has_owner(account::store()));
            let _ = tx.send(Msg::AccountRemoved(uuid, generation, result));
        });
    }
}
