//! The official Horizon SMP: its state and the launch straight into `links.official_server`, for
//! the Blocky top bar's button.
use super::*;
use crate::glass_ui as ui;

/// Minimum window width for the full Blocky `▶ Horizon SMP · <count>` top-bar button.
pub(crate) const BLOCKY_SMP_FULL_WIDTH: f32 = 1160.;
/// Minimum window width for the compact Blocky `▶ SMP · <count>` top-bar button.
pub(crate) const BLOCKY_SMP_COMPACT_WIDTH: f32 = 960.;
/// Minimum window width for the count-only Blocky `▶ <count>` top-bar button before falling back
/// to the icon-only `▶` button with full tooltip.
pub(crate) const BLOCKY_SMP_COUNT_WIDTH: f32 = 740.;
/// Extra horizontal allowance in the Blocky top bar when optional neighbours are present.
const BLOCKY_BUILD_LOG_ALLOWANCE: f32 = 150.;
const BLOCKY_SPONSOR_ALLOWANCE: f32 = 100.;
const BLOCKY_SIGNED_OUT_ALLOWANCE: f32 = 60.;

/// Responsive density of the Blocky top-bar Horizon SMP direct-launch button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BlockySmpLayout {
    /// Full label: `▶ Horizon SMP · <count>`.
    Full,
    /// Compact label: `▶ SMP · <count>`.
    Compact,
    /// Count only: `▶ <count>` (or icon-only `▶` when no live count is available).
    CountOnly,
    /// Icon-only square button: `▶` with full tooltip.
    IconOnly,
}

impl BlockySmpLayout {
    /// Picks the Blocky top-bar SMP button density for `window_width`, budgeting for optional
    /// right-hand neighbours (`Build log`, `Sponsor`, and the wider signed-out account chip) so
    /// `Settings` is never pushed offscreen even with longer translations.
    pub(crate) fn for_window(
        window_width: f32,
        has_build_log: bool,
        has_sponsor: bool,
        signed_out: bool,
    ) -> Self {
        let mut effective = window_width;
        if has_build_log {
            effective -= BLOCKY_BUILD_LOG_ALLOWANCE;
        }
        if has_sponsor {
            effective -= BLOCKY_SPONSOR_ALLOWANCE;
        }
        if signed_out {
            effective -= BLOCKY_SIGNED_OUT_ALLOWANCE;
        }
        if effective >= BLOCKY_SMP_FULL_WIDTH {
            Self::Full
        } else if effective >= BLOCKY_SMP_COMPACT_WIDTH {
            Self::Compact
        } else if effective >= BLOCKY_SMP_COUNT_WIDTH {
            Self::CountOnly
        } else {
            Self::IconOnly
        }
    }

    /// Whether the Blocky SMP button renders as a compact icon-only `▶` control.
    pub(crate) fn is_icon_only(self, players: Option<u64>) -> bool {
        matches!(self, Self::IconOnly) || (matches!(self, Self::CountOnly) && players.is_none())
    }
}

/// Normalizes a configured official server address (`links.official_server`), returning `None`
/// when blank so the top bar hides its button.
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
    OfflineDeveloper,
    Busy,
}

/// Whether an active download blocks joining Official Horizon SMP: the download is updating the
/// current build, installing a Stable or instance update for the selected instance, or installing
/// the selected tag itself.
pub(crate) fn install_blocks_smp(
    installing_tag: Option<&str>,
    update_install: Option<&str>,
    instance_install: Option<&str>,
    stable_install_tag: Option<&str>,
    selected_tag: Option<&str>,
) -> bool {
    installing_tag.is_some_and(|tag| {
        update_install == Some(tag)
            || instance_install == Some(tag)
            || stable_install_tag == Some(tag)
            || selected_tag == Some(tag)
    })
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct SmpActionState {
    pub(crate) active_work: bool,
    pub(crate) preview_owner: bool,
    pub(crate) developer_offline: bool,
    pub(crate) owner: Option<bool>,
    pub(crate) can_join_selected: bool,
    pub(crate) needs_prepare: bool,
}

/// Resolves the top-bar SMP action from launcher state. Busy states take precedence over `SignIn`
/// and preview mode; offline developer sessions always disable joining because
/// `developer_offline::validate` rejects `--server`.
pub(crate) fn resolve_smp_action(state: SmpActionState) -> JoinAction {
    if state.active_work {
        return JoinAction::Busy;
    }
    if state.preview_owner {
        return JoinAction::Join;
    }
    if state.developer_offline {
        return JoinAction::OfflineDeveloper;
    }
    if state.owner == Some(false) {
        return JoinAction::SignIn;
    }
    if state.can_join_selected {
        return JoinAction::Join;
    }
    if state.needs_prepare {
        JoinAction::NeedsPrepare
    } else {
        JoinAction::Busy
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
        let busy_install = install_blocks_smp(
            self.installing.as_ref().map(|(tag, _)| tag.as_str()),
            self.update_install.as_deref(),
            self.instance_install.as_deref(),
            self.stable_install.as_ref().map(|r| r.tag.as_str()),
            self.selected().map(String::as_str),
        );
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
        let needs_prepare = self.settings.instance_versions_migrated
            && self.selected_instance().is_none_or(|i| i.java.is_none())
            && self
                .selected()
                .is_some_and(|tag| !backend::is_prepared(tag));

        resolve_smp_action(SmpActionState {
            active_work,
            preview_owner: preview_owner(),
            developer_offline: horizon_launcher::developer_offline::selected(),
            owner: self.owner,
            can_join_selected: self.can_join_selected(),
            needs_prepare,
        })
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
            JoinAction::OfflineDeveloper => {
                tr("Multiplayer is disabled in offline developer sessions.").to_owned()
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
            JoinAction::NeedsPrepare | JoinAction::OfflineDeveloper | JoinAction::Busy => {
                el.opacity(0.4).cursor_default().tooltip(ui::tip(tip))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn blocky_smp_layout_compacts_at_narrow_widths_and_budgets_for_neighbours() {
        // Wide desktop with Sponsor only: full label fits.
        assert_eq!(
            BlockySmpLayout::for_window(1280., false, true, false),
            BlockySmpLayout::Full
        );
        // Medium width compacts to `SMP · <count>`.
        assert_eq!(
            BlockySmpLayout::for_window(1100., false, true, false),
            BlockySmpLayout::Compact
        );
        // 960px with Sponsor only compacts to count-only `▶ <count>`.
        assert_eq!(
            BlockySmpLayout::for_window(960., false, true, false),
            BlockySmpLayout::CountOnly
        );
        // 960px with Build log + Sponsor + signed-out account collapses to icon-only `▶`.
        let narrow_crowded = BlockySmpLayout::for_window(960., true, true, true);
        assert_eq!(narrow_crowded, BlockySmpLayout::IconOnly);
        assert!(narrow_crowded.is_icon_only(Some(42)));
        assert!(narrow_crowded.is_icon_only(None));
        // CountOnly falls back to icon-only when no live player count is available.
        assert!(!BlockySmpLayout::CountOnly.is_icon_only(Some(42)));
        assert!(BlockySmpLayout::CountOnly.is_icon_only(None));
    }

    #[test]
    fn stable_and_instance_installs_disable_smp_join() {
        // Installing a new Stable or instance update while an older tag is selected must block Join.
        assert!(install_blocks_smp(
            Some("26.3-rc2"),
            None,
            None,
            Some("26.3-rc2"),
            Some("26.3-rc1"),
        ));
        assert!(install_blocks_smp(
            Some("nightly-2026-12-15"),
            None,
            Some("nightly-2026-12-15"),
            None,
            Some("nightly-2026-12-14"),
        ));
        assert!(install_blocks_smp(
            Some("nightly-2026-12-15"),
            Some("nightly-2026-12-15"),
            None,
            None,
            Some("nightly-2026-12-14"),
        ));
        // Unrelated manual install of a different tag does not block the selected build.
        assert!(!install_blocks_smp(
            Some("26.3-other"),
            None,
            None,
            None,
            Some("26.3-rc1"),
        ));
        // No active install does not block even if a field is unset.
        assert!(!install_blocks_smp(
            None,
            None,
            Some("nightly-2026-12-15"),
            Some("26.3-rc2"),
            Some("26.3-rc1"),
        ));
    }

    #[test]
    fn offline_developer_session_disables_smp_join() {
        let action = resolve_smp_action(SmpActionState {
            active_work: false,
            preview_owner: false,
            developer_offline: true,
            owner: Some(false),
            can_join_selected: true,
            needs_prepare: false,
        });
        assert_eq!(action, JoinAction::OfflineDeveloper);

        // Even when an owner session is present, an offline developer session still disables Join.
        let action_with_owner = resolve_smp_action(SmpActionState {
            active_work: false,
            preview_owner: false,
            developer_offline: true,
            owner: Some(true),
            can_join_selected: true,
            needs_prepare: false,
        });
        assert_eq!(action_with_owner, JoinAction::OfflineDeveloper);
    }

    #[test]
    fn busy_state_takes_precedence_over_sign_in() {
        let action = resolve_smp_action(SmpActionState {
            active_work: true,
            preview_owner: false,
            developer_offline: false,
            owner: Some(false),
            can_join_selected: false,
            needs_prepare: false,
        });
        assert_eq!(action, JoinAction::Busy);

        // When idle and signed out, SignIn is offered.
        let idle_signed_out = resolve_smp_action(SmpActionState {
            active_work: false,
            preview_owner: false,
            developer_offline: false,
            owner: Some(false),
            can_join_selected: false,
            needs_prepare: false,
        });
        assert_eq!(idle_signed_out, JoinAction::SignIn);
    }
}
