//! The client's settings, options, and UI screens above `horizon-client-render`.
#![forbid(unsafe_code)]

use horizon_client_core::{bossbar, component, gamerules, scoreboard};
use horizon_client_render::{
    audio, bidi, clipboard, datapack, extras, font, gamepad, gfx, graphics, graphics_style,
    hdr_calibration, horizon_optifine, horizon_polytone, horizon_shader_api, horizon_shaders, hud,
    hud_kit, hud_layout, hud_overlays, keybinds, lang, lod, menu_style, mod_browser, mod_list,
    options_file, pack_browser, pack_screen, packs, pad_glyph, preedit, pvp, radial, random_source,
    resource_source, screen_draw, settings, shader_options, shader_pack_list, split_layout,
    split_map, tab_list, text, title_edition, ui, widgets, window,
};
use horizon_command as command;

#[cfg(any(test, feature = "test-support"))]
use horizon_client_render::bundled_text;

pub mod boss_overlay;
pub mod confirm_screen;
pub mod controller_ui;
pub mod dialog;
pub mod dialog_screen;
pub(crate) mod extras_ui;
pub mod game_mode_switcher;
pub mod game_rules_screen;
pub mod graphics_ui;
pub mod gui_layers;
pub mod locator_bar;
pub mod mods_screen;
pub mod multiline_edit;
pub mod options_ui;
pub mod pack_options_ui;
pub(crate) mod pvp_ui;
pub mod radial_editor;
pub mod radial_overlay;
pub mod screen_narrator;
pub mod settings_shell;
pub mod shader_ui;
pub mod spectator_menu;
pub mod split_profiles;
pub mod split_ui;
pub mod touch;
pub mod win_screen;
