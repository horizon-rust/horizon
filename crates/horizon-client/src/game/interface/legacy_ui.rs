//! The Legacy UI style (hs-engine `legacy-ui`, `Extras::legacy_ui`): console-like container screens.
//! This file holds the switch and the larger GUI scale; the look is `legacy_panel.rs`, the tabbed crafting
//! screen `items/legacy_crafting.rs`.
use super::{Game, Screen};

impl Game<'_> {
    /// The Legacy UI style is on.
    pub(in crate::game) fn legacy_ui(&self) -> bool {
        self.settings.extras.legacy_ui
    }

    /// Screens the style enlarges: the inventory and every container, the creative inventory and a mod's own.
    pub(in crate::game) fn legacy_screen(&self) -> bool {
        self.legacy_ui() && matches!(self.screen, Screen::Inventory | Screen::Creative | Screen::Mod)
    }

    /// Keep `Settings::legacy_boost` (the larger GUI scale) in step with the open screen. Cheap: called every frame.
    pub(in crate::game) fn sync_legacy_boost(&mut self) {
        // The GUI height the screen needs: the crafting screen has its guide rows under it too.
        let boost = if self.legacy_craft_active() {
            204
        } else if self.legacy_screen() {
            176
        } else {
            0
        };
        if self.settings.legacy_boost != boost {
            self.settings.legacy_boost = boost;
        }
    }

    /// The title and label colour of a container screen: the vanilla dark grey, or light on the Legacy
    /// style's dark panels.
    pub(in crate::game) fn legacy_label(&self) -> u32 {
        if self.legacy_screen() {
            horizon_client::hud::rgba(232, 236, 246, 255)
        } else {
            horizon_client::hud::rgba(64, 64, 64, 255)
        }
    }

    /// The colour the container textures are multiplied by under the Legacy style (white otherwise).
    pub(in crate::game) fn legacy_panel_tint(&self) -> u32 {
        if self.legacy_screen() {
            horizon_client::hud::rgba(78, 90, 128, 255)
        } else {
            u32::MAX
        }
    }
}
