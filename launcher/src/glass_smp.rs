//! Responsive top-bar Horizon SMP direct-launch pill in the Glass look, plus shared official SMP
//! state and launch helpers used by both Glass and Blocky top bars.
//!
//! Displays live status, server name/player count (with OpenType tabular figures), and an
//! integrated circular Play chip that launches straight into `links.official_server`.
//! Automatically hides when `links.official_server` is empty and compacts across three
//! breakpoints (`Wide`, `Medium`, `Slim`) so the top bar never overflows or clips alongside
//! `Sponsor`, `Search`, and `Account` / `Sign in with Microsoft`.
use super::*;
use crate::glass_ui::{self as ui, white, Tone};
use horizon_theme::glass::{fill, ink};

/// Minimum window width for the full `Horizon SMP` pill with player count and Play chip.
pub(crate) const SMP_WIDE_WIDTH: f32 = 1380.;
/// Minimum window width to spell out `{count} online` inside the Wide pill; between
/// [`SMP_WIDE_WIDTH`] and this width, the pill shows the tabular count alone so full-width
/// neighbours (`Sponsor`, `Search`, `Account`) keep clean breathing room.
pub(crate) const SMP_ONLINE_WORD_WIDTH: f32 = 1420.;
/// Minimum window width for the compact `SMP · <count>` pill before collapsing to Slim.
pub(crate) const SMP_MEDIUM_WIDTH: f32 = 1100.;
/// Minimum window width before the top bar switches to its tight account/sign-in form while the
/// SMP pill is present, preventing the wide `"Sign in with Microsoft"` button from colliding.
pub(crate) const SMP_TIGHT_WIDTH: f32 = 1080.;
/// Minimum window width (signed in) to keep the full 230 px `Search…` field beside the SMP pill
/// and `Sponsor` button; below this, `Search` uses its existing 38 px icon button.
pub(crate) const SMP_FULL_SEARCH_WIDTH: f32 = 1340.;
/// Extra horizontal allowance when the wide `"Sign in with Microsoft"` top-bar button is shown.
const SIGNED_OUT_ALLOWANCE: f32 = 100.;

/// Responsive density of the top-bar Horizon SMP direct-launch pill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SmpPillLayout {
    /// Full desktop (`>= 1380px` signed in): live dot + `Horizon SMP` + tabular count + Play chip.
    Wide { show_online_word: bool },
    /// Medium (`1100..1379px` signed in): live dot + `SMP` + tabular count + Play chip.
    Medium,
    /// Slim (`< 1100px`, safe down to minimum window width): live dot + tabular count + Play chip
    /// (or a compact circular Play button when the live count is unavailable).
    Slim,
}

impl SmpPillLayout {
    /// Picks the pill density for `window_width`. When `signed_out` in the non-tight range
    /// (`>= SMP_TIGHT_WIDTH`), the wider `"Sign in with Microsoft"` top-bar button takes ~100 px
    /// extra, so the pill steps down one tier earlier to guarantee zero collision.
    pub(crate) fn for_window(window_width: f32, signed_out: bool) -> Self {
        let effective = if signed_out && window_width >= SMP_TIGHT_WIDTH {
            window_width - SIGNED_OUT_ALLOWANCE
        } else {
            window_width
        };
        if effective >= SMP_WIDE_WIDTH {
            Self::Wide {
                show_online_word: effective >= SMP_ONLINE_WORD_WIDTH,
            }
        } else if effective >= SMP_MEDIUM_WIDTH {
            Self::Medium
        } else {
            Self::Slim
        }
    }

    /// Whether the pill collapses to the circular Play chip alone (Slim width with no live count).
    pub(crate) fn is_icon_only(self, players: Option<u64>) -> bool {
        matches!(self, Self::Slim) && players.is_none()
    }
}

/// Whether the Glass top bar should use the compact 38 px `Search` icon button so the SMP pill,
/// `Sponsor` button, and `Account` / `Sign in with Microsoft` never collide.
pub(crate) fn topbar_search_compact(
    window_width: f32,
    compact: bool,
    has_smp: bool,
    signed_out: bool,
) -> bool {
    if compact {
        return true;
    }
    if !has_smp {
        return false;
    }
    let threshold = if signed_out {
        SMP_ONLINE_WORD_WIDTH
    } else {
        SMP_FULL_SEARCH_WIDTH
    };
    window_width < threshold
}

/// Whether the Glass top bar should collapse the account chip / Microsoft sign-in button to
/// icons only. When the SMP pill is shown, this kicks in slightly earlier (`1080 px`) so
/// `"Sign in with Microsoft"` never clips at `1000..1079 px`.
pub(crate) fn topbar_tight(window_width: f32, has_smp: bool) -> bool {
    let threshold = if has_smp { SMP_TIGHT_WIDTH } else { 1000. };
    window_width < threshold
}

/// Normalizes a configured official server address (`links.official_server`), returning `None`
/// when blank so both top bars hide cleanly.
pub(crate) fn official_smp_address_str(raw: &str) -> Option<&str> {
    let addr = raw.trim();
    (!addr.is_empty()).then_some(addr)
}

/// Whether `HORIZON_LAUNCHER_PREVIEW_OWNER=1` is active in a debug build (same preview hook as
/// `glass_home::play_group`).
#[cfg(debug_assertions)]
fn preview_owner() -> bool {
    std::env::var_os("HORIZON_LAUNCHER_PREVIEW_OWNER").is_some_and(|v| v == "1")
}

#[cfg(not(debug_assertions))]
fn preview_owner() -> bool {
    false
}

/// Optional preview player count override (`HORIZON_LAUNCHER_PREVIEW_SMP_ONLINE=42`) in debug
/// builds for deterministic screenshot captures.
#[cfg(debug_assertions)]
fn preview_online() -> Option<u64> {
    static COUNT: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *COUNT.get_or_init(|| {
        std::env::var("HORIZON_LAUNCHER_PREVIEW_SMP_ONLINE")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
    })
}

#[cfg(not(debug_assertions))]
fn preview_online() -> Option<u64> {
    None
}

/// What clicking the top-bar Horizon SMP control does right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum JoinAction {
    Join,
    SignIn,
    NeedsPrepare,
    Busy,
}

impl JoinAction {
    pub(crate) fn interactive(self) -> bool {
        matches!(self, Self::Join | Self::SignIn)
    }
}

impl Launcher {
    /// Configured official server address (`links.official_server`), or `None` when disabled.
    pub(crate) fn official_smp_address(&self) -> Option<&str> {
        official_smp_address_str(&self.links.official_server)
    }

    /// Live player count on Official Horizon SMP (telemetry at runtime, or debug preview override).
    pub(crate) fn official_smp_players(&self) -> Option<u64> {
        self.official_players.or_else(preview_online)
    }

    pub(crate) fn official_smp_action(&self) -> JoinAction {
        let busy_install = self.installing.as_ref().is_some_and(|(tag, _)| {
            self.update_install.as_deref() == Some(tag.as_str())
                || self.selected().is_some_and(|s| s == tag)
        });
        let busy_native = self.native_step.is_some()
            && self
                .selected_instance()
                .is_some_and(|i| self.native_for.as_deref() == Some(i.id.as_str()));
        let active_work = self.client.is_some()
            || self.starting_client.is_some()
            || self.preparing
            || self.pending_build_import.is_some()
            || busy_install
            || busy_native;

        if preview_owner() {
            return if active_work {
                JoinAction::Busy
            } else {
                JoinAction::Join
            };
        }
        let signed_out =
            self.owner == Some(false) && !horizon_launcher::developer_offline::selected();
        if signed_out {
            return JoinAction::SignIn;
        }
        if active_work {
            return JoinAction::Busy;
        }
        if self.can_join_selected() {
            return JoinAction::Join;
        }
        let needs_prepare = self.settings.instance_versions_migrated
            && self.selected_instance().is_none_or(|i| i.java.is_none())
            && self
                .selected()
                .is_some_and(|tag| !backend::is_prepared(tag));
        if needs_prepare {
            JoinAction::NeedsPrepare
        } else {
            JoinAction::Busy
        }
    }

    fn smp_tooltip(&self, action: JoinAction, addr: &str, players: Option<u64>) -> String {
        match action {
            JoinAction::Join => match players {
                Some(count) => trf(
                    "Join Official Horizon SMP ({count} online)",
                    &[("count", &thousands(count))],
                ),
                None => trf(
                    "Join Official Horizon SMP ({address})",
                    &[("address", addr)],
                ),
            },
            JoinAction::SignIn => tr("Sign in to join").to_owned(),
            JoinAction::NeedsPrepare => {
                tr("This version needs to be prepared before it can play.").to_owned()
            }
            JoinAction::Busy => tr("Wait for the game to finish starting or installing").to_owned(),
        }
    }

    pub(crate) fn apply_smp_click(
        &self,
        el: Stateful<Div>,
        action: JoinAction,
        addr: &str,
        players: Option<u64>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let tip = self.smp_tooltip(action, addr, players);
        match action {
            JoinAction::Join => {
                let target = addr.to_owned();
                el.cursor_pointer()
                    .tooltip(ui::tip(tip))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.quick_play("--server", target.clone());
                        cx.notify();
                    }))
            }
            JoinAction::SignIn => el
                .cursor_pointer()
                .tooltip(ui::tip(tip))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.sign_in_to_play();
                    cx.notify();
                })),
            JoinAction::NeedsPrepare | JoinAction::Busy => {
                el.opacity(0.4).cursor_default().tooltip(ui::tip(tip))
            }
        }
    }

    /// Borderless frosted Glass live pill in the top bar with an integrated concentric circular
    /// Play chip that launches directly into Official Horizon SMP.
    pub(crate) fn glass_smp_topbar_pill(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let addr = self.official_smp_address()?.to_owned();
        let players = self.official_smp_players();
        let signed_out = self.accounts.selected().is_none();
        let layout = SmpPillLayout::for_window(self.window_width, signed_out);
        let action = self.official_smp_action();
        let interactive = action.interactive();
        let t = self.theme;
        let dot_tone = if players.is_some() {
            Tone::Live
        } else {
            Tone::Off
        };

        // Concentric 28 px circular Play chip nestled inside the 38 px frosted pill (5 px inset):
        // unmistakable direct-launch affordance without competing with Home's primary Play glow.
        let accent = ui::color(self.look.accent);
        let on_accent = ui::color(self.look.on_accent);
        let chip_rest_bg = accent.opacity(if ui::light() { 0.88 } else { 0.84 });
        let play_chip = div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(28.))
            .rounded_full()
            .bg(chip_rest_bg)
            .when(interactive, |d| {
                d.group_hover("topbar-smp-pill", move |s| s.bg(accent))
            })
            .child(
                ui::icon("play", 13., on_accent)
                    // Optical right nudge for the play triangle inside a circle.
                    .ml(px(1.5)),
            );

        let pill_r = 19.;
        let icon_only = layout.is_icon_only(players);
        let mut pill = div()
            .id("topbar-smp-pill")
            .group("topbar-smp-pill")
            .relative()
            .overflow_hidden()
            .flex()
            .flex_none()
            .items_center()
            .h(px(38.))
            .rounded_full()
            .when(interactive, |d| d.active(|s| s.opacity(0.88)))
            .child(crate::glass::backdrop(crate::glass::Kind::Glass, pill_r))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .rounded_full()
                    .bg(white(fill::HOVER)),
            )
            .when(interactive, |d| d.child(ui::back_tint(pill_r, white(0.08))));

        if icon_only {
            pill = pill.w(px(38.)).justify_center().child(play_chip);
        } else {
            let (pl, gap, chip_ml) = match layout {
                SmpPillLayout::Wide { .. } => (13., 8., 2.),
                SmpPillLayout::Medium => (11., 6., 2.),
                SmpPillLayout::Slim => (10., 6., 1.),
            };
            pill = pill.pl(px(pl)).pr(px(5.)).gap(px(gap)).child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .child(ui::dot(dot_tone)),
            );

            match layout {
                SmpPillLayout::Wide { show_online_word } => {
                    pill = pill
                        .child(
                            ui::text(13.5, FontWeight::MEDIUM, ink::FULL)
                                .relative()
                                .whitespace_nowrap()
                                .child(tr("Horizon SMP")),
                        )
                        .children(players.map(|count| {
                            let count_text = if show_online_word {
                                trf("{count} online", &[("count", &thousands(count))])
                            } else {
                                thousands(count)
                            };
                            div()
                                .relative()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(div().w(px(1.)).h(px(12.)).bg(white(0.18)))
                                .child(
                                    ui::tabular(ui::text(12.5, FontWeight::MEDIUM, ink::BODY))
                                        .whitespace_nowrap()
                                        .child(count_text),
                                )
                        }));
                }
                SmpPillLayout::Medium => {
                    pill = pill
                        .child(
                            ui::text(13., FontWeight::MEDIUM, ink::FULL)
                                .relative()
                                .whitespace_nowrap()
                                .child(tr("SMP")),
                        )
                        .children(players.map(|count| {
                            div()
                                .relative()
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .child(
                                    ui::text(12., FontWeight::NORMAL, ink::FAINT)
                                        .whitespace_nowrap()
                                        .child("·"),
                                )
                                .child(
                                    ui::tabular(ui::text(12.5, FontWeight::MEDIUM, ink::BODY))
                                        .whitespace_nowrap()
                                        .child(thousands(count)),
                                )
                        }));
                }
                SmpPillLayout::Slim => {
                    if let Some(count) = players {
                        pill = pill.child(
                            ui::tabular(ui::text(12.5, FontWeight::MEDIUM, ink::FULL))
                                .relative()
                                .whitespace_nowrap()
                                .child(thousands(count)),
                        );
                    }
                }
            }

            pill = pill.child(play_chip.ml(px(chip_ml)));
        }

        let pill = self.apply_smp_click(pill, action, &addr, players, cx);
        Some(keyboard(pill, &t))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smp_pill_layout_adapts_across_wide_medium_and_slim_widths() {
        assert_eq!(
            SmpPillLayout::for_window(1440., false),
            SmpPillLayout::Wide {
                show_online_word: true
            }
        );
        assert_eq!(
            SmpPillLayout::for_window(1400., false),
            SmpPillLayout::Wide {
                show_online_word: false
            }
        );
        assert_eq!(
            SmpPillLayout::for_window(1360., false),
            SmpPillLayout::Medium
        );
        assert_eq!(
            SmpPillLayout::for_window(1160., false),
            SmpPillLayout::Medium
        );
        assert_eq!(SmpPillLayout::for_window(920., false), SmpPillLayout::Slim);
        assert_eq!(SmpPillLayout::for_window(860., false), SmpPillLayout::Slim);
    }

    #[test]
    fn smp_pill_steps_down_earlier_when_signed_out() {
        assert_eq!(
            SmpPillLayout::for_window(1520., true),
            SmpPillLayout::Wide {
                show_online_word: true
            }
        );
        assert_eq!(
            SmpPillLayout::for_window(1480., true),
            SmpPillLayout::Wide {
                show_online_word: false
            }
        );
        assert_eq!(
            SmpPillLayout::for_window(1440., true),
            SmpPillLayout::Medium
        );
        assert_eq!(SmpPillLayout::for_window(1160., true), SmpPillLayout::Slim);
        assert_eq!(SmpPillLayout::for_window(920., true), SmpPillLayout::Slim);
    }

    #[test]
    fn smp_pill_icon_only_only_at_slim_without_player_count() {
        let wide = SmpPillLayout::for_window(1440., false);
        let medium = SmpPillLayout::for_window(1160., false);
        let slim = SmpPillLayout::for_window(920., false);

        assert!(!wide.is_icon_only(None));
        assert!(!wide.is_icon_only(Some(42)));
        assert!(!medium.is_icon_only(None));
        assert!(!medium.is_icon_only(Some(42)));
        assert!(slim.is_icon_only(None));
        assert!(!slim.is_icon_only(Some(42)));
    }

    #[test]
    fn official_smp_address_hides_when_empty_or_whitespace() {
        assert_eq!(official_smp_address_str(""), None);
        assert_eq!(official_smp_address_str("   \t\n "), None);
        assert_eq!(
            official_smp_address_str("  play.playhorizon.dev  "),
            Some("play.playhorizon.dev")
        );
    }

    #[test]
    fn topbar_search_and_tight_thresholds_make_room_for_smp_and_sponsor() {
        assert!(!topbar_search_compact(1440., false, true, false));
        assert!(!topbar_search_compact(1440., false, true, true));
        assert!(topbar_search_compact(1380., false, true, true));
        assert!(!topbar_search_compact(1340., false, true, false));
        assert!(topbar_search_compact(1180., false, true, false));
        assert!(!topbar_search_compact(1180., false, false, false));

        assert!(topbar_tight(1040., true));
        assert!(!topbar_tight(1080., true));
        assert!(!topbar_tight(1040., false));
        assert!(topbar_tight(920., false));
    }
}
