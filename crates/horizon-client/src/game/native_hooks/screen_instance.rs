use super::*;

/// The hook points. Each does nothing in Horizon.
impl Game<'_> {
    /// One open screen instance initialized or was removed, keyed by an
    /// opaque `token` that stays the same across resizes of that open
    /// screen and is never reused within a session.
    pub(in crate::game) fn native_screen_instance(
        &self,
        token: u64,
        screen: &ScreenView<'_>,
        phase: mod_api::ScreenInstancePhase,
    ) {
        self.fire_screen_instance(token, screen, phase);
    }
}
