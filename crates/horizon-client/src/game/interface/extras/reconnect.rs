//! Existing native menus edit `Extras::auto_reconnect` directly. Keep that key as the
//! single source of truth for each seat.
use crate::game::Game;

impl Game<'_> {
    /// Once per frame: the `autoReconnect` setting, for the hook to read when a connection ends.
    pub(in crate::game) fn sync_reconnect_setting(&self) {
        horizon_client::reconnect::HOOKS.set_enabled(self.settings.extras.auto_reconnect);
    }
}
