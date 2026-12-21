//! The mod's settings, named after AppleSkin's `ModConfig` fields.
//!
//! AppleSkin reads `config/appleskin.json5`; a Horizon mod keeps its options in the game's
//! settings store instead, so each field becomes one toggle (or one slider, for the flash
//! alpha) on the mod's page in **Options > Mods**. Keys cannot hold upper-case letters, so
//! `showFoodValuesInTooltip` is `show_food_values_in_tooltip`; labels and tooltips are the
//! strings AppleSkin's `en_us.json` ships, under `horizon.extras.appleskin.*`.

use mod_api::{ClientHost, Registrar, SettingSpec};

/// The mod id (`horizon-mod.toml`).
pub const MOD_ID: &str = "appleskin";

pub const KEY_SHOW_FOOD_VALUES_IN_TOOLTIP: &str = "show_food_values_in_tooltip";
pub const KEY_SHOW_FOOD_VALUES_IN_TOOLTIP_ALWAYS: &str = "show_food_values_in_tooltip_always";
pub const KEY_SHOW_SATURATION_HUD_OVERLAY: &str = "show_saturation_hud_overlay";
pub const KEY_SHOW_FOOD_VALUES_HUD_OVERLAY: &str = "show_food_values_hud_overlay";
pub const KEY_SHOW_FOOD_VALUES_HUD_OVERLAY_WHEN_OFFHAND: &str =
    "show_food_values_hud_overlay_when_offhand";
pub const KEY_SHOW_FOOD_EXHAUSTION_HUD_UNDERLAY: &str = "show_food_exhaustion_hud_underlay";
pub const KEY_SHOW_FOOD_HEALTH_HUD_OVERLAY: &str = "show_food_health_hud_overlay";
pub const KEY_SHOW_VANILLA_ANIMATIONS_OVERLAY: &str = "show_vanilla_animations_overlay";
pub const KEY_MAX_HUD_OVERLAY_FLASH_ALPHA: &str = "max_hud_overlay_flash_alpha";

/// AppleSkin's `maxHudOverlayFlashAlpha` default.
pub const DEFAULT_MAX_HUD_OVERLAY_FLASH_ALPHA: f32 = 0.65;

/// The options in force for one read: AppleSkin's defaults unless the player changed one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Preferences {
    pub show_food_values_in_tooltip: bool,
    pub show_food_values_in_tooltip_always: bool,
    pub show_saturation_hud_overlay: bool,
    pub show_food_values_hud_overlay: bool,
    pub show_food_values_hud_overlay_when_offhand: bool,
    pub show_food_exhaustion_hud_underlay: bool,
    pub show_food_health_hud_overlay: bool,
    pub show_vanilla_animations_overlay: bool,
    pub max_hud_overlay_flash_alpha: f32,
}

impl Default for Preferences {
    /// AppleSkin's `new ModConfig()`: every overlay on, the flash fading to 0.65.
    fn default() -> Self {
        Self {
            show_food_values_in_tooltip: true,
            show_food_values_in_tooltip_always: true,
            show_saturation_hud_overlay: true,
            show_food_values_hud_overlay: true,
            show_food_values_hud_overlay_when_offhand: true,
            show_food_exhaustion_hud_underlay: true,
            show_food_health_hud_overlay: true,
            show_vanilla_animations_overlay: true,
            max_hud_overlay_flash_alpha: DEFAULT_MAX_HUD_OVERLAY_FLASH_ALPHA,
        }
    }
}

impl Preferences {
    /// `HUDOverlayHandler.shouldRenderAnyOverlays`.
    pub fn shows_any_hud_overlay(self) -> bool {
        self.show_food_values_hud_overlay
            || self.show_saturation_hud_overlay
            || self.show_food_health_hud_overlay
    }
}

/// Register the mod's settings in `Hooks::register`.
pub fn register(reg: &mut dyn Registrar) {
    for (key, name) in [
        (KEY_SHOW_FOOD_VALUES_IN_TOOLTIP, "show_food_values_in_tooltip"),
        (
            KEY_SHOW_FOOD_VALUES_IN_TOOLTIP_ALWAYS,
            "show_food_values_in_tooltip_always",
        ),
        (KEY_SHOW_SATURATION_HUD_OVERLAY, "show_saturation_hud_overlay"),
        (KEY_SHOW_FOOD_VALUES_HUD_OVERLAY, "show_food_values_hud_overlay"),
        (
            KEY_SHOW_FOOD_VALUES_HUD_OVERLAY_WHEN_OFFHAND,
            "show_food_values_hud_overlay_when_offhand",
        ),
        (
            KEY_SHOW_FOOD_EXHAUSTION_HUD_UNDERLAY,
            "show_food_exhaustion_hud_underlay",
        ),
        (KEY_SHOW_FOOD_HEALTH_HUD_OVERLAY, "show_food_health_hud_overlay"),
        (
            KEY_SHOW_VANILLA_ANIMATIONS_OVERLAY,
            "show_vanilla_animations_overlay",
        ),
    ] {
        let spec = SettingSpec::toggle(key, format!("horizon.extras.appleskin.{name}"), true)
            .tooltip(format!("horizon.extras.appleskin.{name}.tooltip"));
        let _ = reg.register_setting(spec);
    }
    let spec = SettingSpec::range(
        KEY_MAX_HUD_OVERLAY_FLASH_ALPHA,
        "horizon.extras.appleskin.max_hud_overlay_flash_alpha",
        0.0,
        1.0,
        0.05,
        f64::from(DEFAULT_MAX_HUD_OVERLAY_FLASH_ALPHA),
    )
    .tooltip("horizon.extras.appleskin.max_hud_overlay_flash_alpha.tooltip");
    let _ = reg.register_setting(spec);
}

/// AppleSkin keeps its options in `config/appleskin.json5`, which is not one of Horizon's
/// legacy extras files, so a built-in install has nothing to migrate.
pub fn legacy_preferences(
    _text: &str,
    _setting: &mut dyn FnMut(&str, bool),
    _binding: &mut dyn FnMut(&str, String),
) {
}

/// Read the options in force now: each one the player's, else AppleSkin's default.
pub fn read(host: &dyn ClientHost) -> Preferences {
    let defaults = Preferences::default();
    let toggle = |key: &str, default: bool| match host.setting(MOD_ID, key).as_deref() {
        Some("true") => true,
        Some("false") => false,
        _ => default,
    };
    let flash_alpha = host
        .setting(MOD_ID, KEY_MAX_HUD_OVERLAY_FLASH_ALPHA)
        .and_then(|value| value.parse::<f64>().ok())
        .map_or(defaults.max_hud_overlay_flash_alpha, |value| {
            // The slider's bounds; a hand-edited file could hold anything.
            value.clamp(0.0, 1.0) as f32
        });
    Preferences {
        show_food_values_in_tooltip: toggle(
            KEY_SHOW_FOOD_VALUES_IN_TOOLTIP,
            defaults.show_food_values_in_tooltip,
        ),
        show_food_values_in_tooltip_always: toggle(
            KEY_SHOW_FOOD_VALUES_IN_TOOLTIP_ALWAYS,
            defaults.show_food_values_in_tooltip_always,
        ),
        show_saturation_hud_overlay: toggle(
            KEY_SHOW_SATURATION_HUD_OVERLAY,
            defaults.show_saturation_hud_overlay,
        ),
        show_food_values_hud_overlay: toggle(
            KEY_SHOW_FOOD_VALUES_HUD_OVERLAY,
            defaults.show_food_values_hud_overlay,
        ),
        show_food_values_hud_overlay_when_offhand: toggle(
            KEY_SHOW_FOOD_VALUES_HUD_OVERLAY_WHEN_OFFHAND,
            defaults.show_food_values_hud_overlay_when_offhand,
        ),
        show_food_exhaustion_hud_underlay: toggle(
            KEY_SHOW_FOOD_EXHAUSTION_HUD_UNDERLAY,
            defaults.show_food_exhaustion_hud_underlay,
        ),
        show_food_health_hud_overlay: toggle(
            KEY_SHOW_FOOD_HEALTH_HUD_OVERLAY,
            defaults.show_food_health_hud_overlay,
        ),
        show_vanilla_animations_overlay: toggle(
            KEY_SHOW_VANILLA_ANIMATIONS_OVERLAY,
            defaults.show_vanilla_animations_overlay,
        ),
        max_hud_overlay_flash_alpha: flash_alpha,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_appleskins_mod_config() {
        let prefs = Preferences::default();
        assert!(prefs.shows_any_hud_overlay());
        assert!(prefs.show_food_values_in_tooltip);
        assert!(prefs.show_food_values_in_tooltip_always);
        assert!(prefs.show_food_values_hud_overlay_when_offhand);
        assert!(prefs.show_vanilla_animations_overlay);
        assert_eq!(prefs.max_hud_overlay_flash_alpha, 0.65);
    }

    #[test]
    fn keys_are_lower_snake_case() {
        for key in [
            KEY_SHOW_FOOD_VALUES_IN_TOOLTIP,
            KEY_SHOW_FOOD_VALUES_IN_TOOLTIP_ALWAYS,
            KEY_SHOW_SATURATION_HUD_OVERLAY,
            KEY_SHOW_FOOD_VALUES_HUD_OVERLAY,
            KEY_SHOW_FOOD_VALUES_HUD_OVERLAY_WHEN_OFFHAND,
            KEY_SHOW_FOOD_EXHAUSTION_HUD_UNDERLAY,
            KEY_SHOW_FOOD_HEALTH_HUD_OVERLAY,
            KEY_SHOW_VANILLA_ANIMATIONS_OVERLAY,
            KEY_MAX_HUD_OVERLAY_FLASH_ALPHA,
        ] {
            assert!(
                key.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
                "{key}"
            );
        }
    }
}
