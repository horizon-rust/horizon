//! The touch layout editor canvas (Android touch input, parts 6a+11c): the
//! built-in controls and the player's own custom buttons over a dimmed
//! backdrop, dragged where they sit in play. The logic is
//! `horizon_client_ui::touch::editor`; this screen only draws it and
//! feeds it the pointer, mouse or finger (menu touch turns a finger into
//! the virtual mouse, so no raw-touch path of its own is needed).
//!
//! Hard rule: edits land in `Game::touch_settings`, the player's own saved
//! layout, never in the merged feed play draws from. Mod buttons therefore
//! never appear here and can never be written into the player's file; play
//! picks edits up through the same merged refresh it already recomputes.
use super::{Game, Screen};
use horizon_client::hud::{HudBatch, rgba};
use horizon_client::text::Text;
use horizon_client::ui;
use horizon_client_ui::touch::editor::{Editor, Selection, picker_entries};
use horizon_client_ui::touch::{Control, Mode, TouchControls};

#[derive(Default)]
pub(super) struct TouchEditor {
    editor: Editor,
    /// Opened from the Controls page: Done goes back there.
    from_options: bool,
    /// An edit landed: only then does closing save, so merely opening the
    /// editor never overwrites the layout file.
    pub(in crate::game) edited: bool,
    /// Key picker open, scrolled to this row; a hardware key press while
    /// open captures that key instead (Escape means unassigned).
    picker: Option<usize>,
    /// The 32-button cap refused an add; shown until the next press.
    cap_notice: bool,
    /// Where a press landed while the key picker was open. Selection or
    /// dismissal waits for the release, so a second finger can still
    /// scroll the picker; None means no tap is pending.
    picker_press: Option<(f32, f32)>,
    /// Accumulates fractional scroll deltas so touch drags scroll smoothly
    /// instead of jumping three rows per event.
    picker_scroll_accum: f64,
    /// When true, the inspector dock sits along the top edge so bottom
    /// controls (joystick, jump, sneak, sprint, custom buttons) can be dragged.
    dock_top: bool,
    /// When true, the inspector dock collapses to its compact header bar so
    /// controls underneath are uncovered for dragging.
    dock_collapsed: bool,
}

const BUTTON_H: f32 = 20.0;
const GAP: f32 = 4.0;
const DOCK_PAD: f32 = 6.0;
const DOCK_HEADER_H: f32 = 16.0;
const DOCK_MAX_W: f32 = 520.0;
const HEADER_BTN_W_DOCK: f32 = 46.0;
const HEADER_BTN_W_FOLD: f32 = 54.0;
const FRAME: u32 = 0xFFFF_DD55;
fn card_bg() -> u32 {
    rgba(16, 18, 24, 212)
}
fn card_border() -> u32 {
    rgba(255, 255, 255, 56)
}
fn picker_bg() -> u32 {
    rgba(16, 18, 24, 232)
}
const PICKER_ROW_H: f32 = 20.0;
const PICKER_HEADER_H: f32 = 22.0;

/// Two-row inspector dock: 6 selection/adjust controls on row 1,
/// 6 visibility/add/key/scheme/exit actions on row 2.
const BUTTONS: usize = 12;
const PER_ROW: usize = 6;

fn dock_rect((w, h): (f32, f32), dock_top: bool, dock_collapsed: bool) -> (f32, f32, f32, f32) {
    let dw = (w - GAP * 2.0).clamp(0.0, DOCK_MAX_W);
    let dh = if dock_collapsed {
        DOCK_PAD * 2.0 + DOCK_HEADER_H
    } else {
        DOCK_PAD * 2.0 + DOCK_HEADER_H + GAP + BUTTON_H * 2.0 + GAP
    };
    let dx = ((w - dw) / 2.0).floor();
    let dy = if dock_top {
        GAP
    } else {
        (h - dh - GAP).max(0.0).floor()
    };
    (dx, dy, dw, dh)
}

/// Compact header controls inside the dock: `[0]` flips top/bottom,
/// `[1]` collapses/expands the two button rows.
fn header_buttons(
    size: (f32, f32),
    dock_top: bool,
    dock_collapsed: bool,
) -> [(f32, f32, f32, f32); 2] {
    let (dx, dy, dw, _) = dock_rect(size, dock_top, dock_collapsed);
    let y = dy + DOCK_PAD;
    let fold_x = dx + dw - DOCK_PAD - HEADER_BTN_W_FOLD;
    let dock_x = fold_x - GAP - HEADER_BTN_W_DOCK;
    [
        (dock_x, y, HEADER_BTN_W_DOCK, DOCK_HEADER_H),
        (fold_x, y, HEADER_BTN_W_FOLD, DOCK_HEADER_H),
    ]
}

fn buttons(size: (f32, f32), dock_top: bool) -> Vec<(f32, f32, f32)> {
    let (dx, dy, dw, _) = dock_rect(size, dock_top, false);
    let inner_w = (dw - DOCK_PAD * 2.0).max(0.0);
    let bw = ((inner_w - GAP * (PER_ROW as f32 - 1.0)) / PER_ROW as f32)
        .floor()
        .max(0.0);
    let row0_y = dy + DOCK_PAD + DOCK_HEADER_H + GAP;
    let row1_y = row0_y + BUTTON_H + GAP;
    (0..BUTTONS)
        .map(|i| {
            let row = i / PER_ROW;
            let col = i % PER_ROW;
            let y = if row == 0 { row0_y } else { row1_y };
            (dx + DOCK_PAD + col as f32 * (bw + GAP), y, bw)
        })
        .collect()
}

#[cfg(test)]
fn rect_contains((x, y, w, h): (f32, f32, f32, f32), p: (f32, f32)) -> bool {
    p.0 >= x && p.0 < x + w && p.1 >= y && p.1 < y + h
}

/// Shared geometry for the Key Picker modal so drawing and hit-testing match.
struct PickerLayout {
    card_x: f32,
    card_y: f32,
    card_w: f32,
    card_h: f32,
    list_x: f32,
    list_y: f32,
    list_w: f32,
    shown: usize,
    close_rect: (f32, f32, f32, f32),
}

fn picker_layout((w, h): (f32, f32), dock_top: bool, dock_collapsed: bool) -> PickerLayout {
    let (_, dy, _, dh) = dock_rect((w, h), dock_top, dock_collapsed);
    let (area_top, area_bottom) = if dock_top {
        (dy + dh + GAP, (h - GAP).max(dy + dh + GAP))
    } else {
        (GAP, (dy - GAP).max(GAP))
    };
    let area_h = (area_bottom - area_top).max(PICKER_HEADER_H + PICKER_ROW_H + DOCK_PAD * 2.0);
    let card_w = (w * 0.62).min(360.0).min((w - GAP * 2.0).max(1.0));
    let list_w = (card_w - DOCK_PAD * 2.0).max(1.0);
    let avail_rows = (area_h - PICKER_HEADER_H - DOCK_PAD * 2.0).max(PICKER_ROW_H);
    let shown = (avail_rows / PICKER_ROW_H).floor().clamp(1.0, 14.0) as usize;
    let card_h = PICKER_HEADER_H + DOCK_PAD * 2.0 + shown as f32 * PICKER_ROW_H;
    let card_x = ((w - card_w) / 2.0).floor();
    let card_y = (area_top + (area_bottom - area_top - card_h) / 2.0)
        .max(area_top)
        .floor();
    let close_w = 48.0_f32.min((list_w * 0.35).max(20.0));
    let close_h = 16.0;
    let close_rect = (
        card_x + card_w - DOCK_PAD - close_w,
        card_y + DOCK_PAD,
        close_w,
        close_h,
    );
    PickerLayout {
        card_x,
        card_y,
        card_w,
        card_h,
        list_x: card_x + DOCK_PAD,
        list_y: card_y + DOCK_PAD + PICKER_HEADER_H,
        list_w,
        shown,
        close_rect,
    }
}

/// Accumulates fractional scroll deltas and clamps `offset` to the last full
/// page so touch drags move row-by-row proportionally instead of jumping.
fn apply_picker_scroll(
    offset: &mut usize,
    accum: &mut f64,
    amount: f64,
    total: usize,
    shown: usize,
) {
    let max_offset = total.saturating_sub(shown);
    *accum += amount;
    let step = accum.trunc() as isize;
    if step != 0 {
        *accum -= step as f64;
        if step > 0 {
            *offset = offset.saturating_sub(step as usize);
        } else {
            *offset = offset.saturating_add(step.unsigned_abs());
        }
    }
    *offset = (*offset).min(max_offset);
}

fn draw_card(
    batch: &mut HudBatch,
    atlas: &horizon_client::hud::HudAtlas,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    bg: u32,
) {
    batch.fill(atlas, x, y, w, h, bg);
    batch.fill(atlas, x, y, w, 1.0, card_border());
    batch.fill(atlas, x, y + h - 1.0, w, 1.0, card_border());
    batch.fill(atlas, x, y, 1.0, h, card_border());
    batch.fill(atlas, x + w - 1.0, y, 1.0, h, card_border());
}

impl Game<'_> {
    /// Opens the editor, from the Controls page (`from_options`) or from
    /// play's Touch settings button.
    pub(super) fn open_touch_editor(&mut self, from_options: bool) {
        if self.player.is_none() || self.title.is_some() {
            return;
        }
        self.set_screen(Screen::TouchEditor);
        if self.screen != Screen::TouchEditor {
            // A mod's `screen_opening` answered.
            return;
        }
        self.native_input.mappings.release_all();
        self.keys.clear();
        self.touch_editor_state = Some(TouchEditor {
            from_options,
            ..TouchEditor::default()
        });
        self.capture(false);
    }

    pub(super) fn close_touch_editor(&mut self) {
        if self.touch_editor_state.as_ref().is_some_and(|e| e.edited) {
            self.save_touch_settings();
        }
        if self
            .touch_editor_state
            .as_ref()
            .is_some_and(|e| e.from_options)
        {
            self.set_screen(Screen::Options);
        } else {
            self.set_screen(Screen::Playing);
        }
        if self.screen == Screen::TouchEditor {
            // A mod's `screen_opening` kept the editor.
            return;
        }
        self.touch_editor_state = None;
        if self.screen == Screen::Playing {
            self.capture(true);
        }
    }

    /// Sanitizes and saves the player's own layout; play refreshes from the
    /// merged feed on its next poll, so no refresh hook is needed here.
    pub(in crate::game) fn save_touch_settings(&mut self) {
        self.touch_settings.sanitize();
        if let Err(e) = self.touch_settings.save(&Self::touch_settings_path()) {
            log::warn!("Horizon: saving touch layout: {e}");
        }
    }

    fn editor_aspect(&self) -> f32 {
        let (w, h) = self.gui_size();
        (w / h.max(1.0)).max(0.1)
    }

    /// Whether the key-picker modal is currently open over the canvas.
    #[cfg(target_os = "ios")]
    pub(super) fn touch_editor_picker_open(&self) -> bool {
        self.screen == Screen::TouchEditor
            && self
                .touch_editor_state
                .as_ref()
                .is_some_and(|e| e.picker.is_some())
    }

    fn editor_point(&self) -> [f32; 2] {
        let (w, h) = self.gui_size();
        let (x, y) = self.cursor.input();
        [x / w.max(1.0), y / h.max(1.0)]
    }

    pub(super) fn draw_touch_editor(&mut self, batch: &mut HudBatch) {
        self.draw_screen_phase(batch, horizon_client::screen_draw::RenderPhase::Background);
        let atlas = &self.gui.atlas;
        let (w, h) = (batch.width, batch.height);
        batch.fill(atlas, 0.0, 0.0, w, h, rgba(0, 0, 0, 140));
        // The player's own layout only: no merged mod buttons on the canvas.
        let mut controls = TouchControls::with_settings(self.touch_settings.clone());
        controls.shield_available = true;
        controls.viewport(w as u32, h as u32);
        controls.draw(batch, atlas);
        let Some(state) = &self.touch_editor_state else {
            return;
        };
        let editor = state.editor;
        let aspect = self.editor_aspect();
        if editor.dragging() {
            let guide = rgba(255, 255, 255, 42);
            batch.fill(atlas, (w / 2.0).floor(), 0.0, 1.0, h, guide);
            batch.fill(atlas, 0.0, (h / 2.0).floor(), w, 1.0, guide);
        }
        if let Some(p) = editor.placement(&self.touch_settings, aspect, editor.selected) {
            let [x, y, bw, bh] = p.rect(aspect);
            let (x, y, bw, bh) = (x * w, y * h, bw * w, bh * h);
            let [a, r, g, b] = FRAME.to_be_bytes();
            let c = rgba(r, g, b, a);
            batch.fill(atlas, x - 1.0, y - 1.0, bw + 2.0, 1.0, c);
            batch.fill(atlas, x - 1.0, y + bh, bw + 2.0, 1.0, c);
            batch.fill(atlas, x - 1.0, y, 1.0, bh, c);
            batch.fill(atlas, x + bw, y, 1.0, bh, c);
        }
        let name = editor
            .palette(&self.touch_settings)
            .into_iter()
            .find(|(s, _, _)| *s == editor.selected)
            .map(|(_, name, visible)| {
                // Built-in names translate; a player's own button keeps its name.
                let name = match editor.selected {
                    Selection::BuiltIn(c) => horizon_client::lang::get(match c {
                        Control::Move => "horizon.touch.control.move",
                        Control::Sprint => "horizon.touch.control.sprint",
                        Control::Jump => "horizon.touch.control.jump",
                        Control::Sneak => "horizon.touch.control.sneak",
                        Control::Attack => "horizon.touch.control.attack",
                        Control::Use => "horizon.touch.control.use",
                        Control::Chat => "horizon.touch.control.chat",
                        Control::Pause => "horizon.touch.control.pause",
                        Control::Settings => "horizon.touch.control.settings",
                        Control::Inventory => "horizon.touch.control.inventory",
                        Control::Debug => "horizon.touch.control.debug",
                        Control::Perspective => "horizon.touch.control.perspective",
                        Control::Offhand => "horizon.touch.control.offhand",
                        Control::Shield => "horizon.touch.control.shield",
                    }),
                    Selection::Custom(_) => name,
                };
                if visible {
                    name
                } else {
                    format!(
                        "{name} ({})",
                        horizon_client::lang::get("horizon.touch.editor.hidden")
                    )
                }
            })
            .unwrap_or_default();
        let scheme = horizon_client::lang::get(
            match (self.touch_settings.mode, self.touch_settings.split_controls) {
                (Mode::Crosshair, _) => "horizon.touch.scheme.crosshair",
                (Mode::Tap, _) => "horizon.touch.scheme.tap",
                (Mode::Dpad, false) => "horizon.touch.scheme.dpad_tap",
                (Mode::Dpad, true) => "horizon.touch.scheme.dpad_crosshair",
            },
        );
        let dock_top = state.dock_top;
        let dock_collapsed = state.dock_collapsed;
        let (dx, dy, dw, dh) = dock_rect((w, h), dock_top, dock_collapsed);
        draw_card(batch, atlas, dx, dy, dw, dh, card_bg());
        let hbtns = header_buttons((w, h), dock_top, dock_collapsed);
        let hlabels = [
            if dock_top {
                "horizon.touch.editor.dock_bottom"
            } else {
                "horizon.touch.editor.dock_top"
            },
            if dock_collapsed {
                "horizon.touch.editor.expand"
            } else {
                "horizon.touch.editor.collapse"
            },
        ];
        for (label, &(bx, by, bw, bh)) in hlabels.iter().zip(&hbtns) {
            let hover = ui::hovered(self.cursor.pixel(), bx, by, bw, bh);
            ui::button(
                batch,
                atlas,
                bx,
                by,
                bw,
                bh,
                &Text::translate(label, &[]),
                true,
                hover,
            );
        }
        let title = Text::literal(format!("{name} · {scheme}"));
        let title_x = dx + DOCK_PAD;
        let header_y = dy + DOCK_PAD + 4.0;
        let header_avail = (hbtns[0].0 - title_x - GAP).max(0.0);
        if atlas.font.width_text(&title) <= header_avail {
            batch.text_styled(atlas, &title, title_x, header_y, u32::MAX, true);
        } else {
            let short = Text::literal(name);
            batch.text_styled(atlas, &short, title_x, header_y, u32::MAX, true);
        }
        if !dock_collapsed {
            let hide = match editor.selected {
                Selection::Custom(_) => "horizon.touch.editor.delete",
                Selection::BuiltIn(_) => "horizon.touch.editor.hide",
            };
            let is_custom = matches!(editor.selected, Selection::Custom(_));
            let labels = [
                "horizon.touch.editor.prev",
                "horizon.touch.editor.next",
                "horizon.touch.editor.smaller",
                "horizon.touch.editor.bigger",
                "horizon.touch.editor.fainter",
                "horizon.touch.editor.brighter",
                hide,
                "controls.reset",
                "horizon.touch.editor.add",
                "horizon.touch.editor.key",
                "horizon.touch.editor.scheme",
                "gui.done",
            ];
            for (i, (label, &(x, y, bw))) in
                labels.iter().zip(&buttons((w, h), dock_top)).enumerate()
            {
                let enabled = i != 9 || is_custom;
                let text = Text::translate(label, &[]);
                let hover = enabled && ui::hovered(self.cursor.pixel(), x, y, bw, BUTTON_H);
                ui::button(batch, atlas, x, y, bw, BUTTON_H, &text, enabled, hover);
            }
        }
        if state.cap_notice {
            let text = Text::translate("horizon.touch.editor.cap", &[]);
            let cw = atlas.font.width_text(&text);
            let cy = if dock_top {
                (dy + dh + 4.0).min((h - 14.0).max(4.0))
            } else {
                (dy - 14.0).max(4.0)
            };
            batch.fill(
                atlas,
                (w - cw) / 2.0 - 4.0,
                cy - 2.0,
                cw + 8.0,
                12.0,
                card_bg(),
            );
            batch.text_styled(
                atlas,
                &text,
                ((w - cw) / 2.0).floor(),
                cy,
                rgba(255, 215, 100, 255),
                true,
            );
        }
        if let Some(raw_offset) = state.picker {
            let rows = picker_entries();
            let pl = picker_layout((w, h), dock_top, dock_collapsed);
            let max_off = rows.len().saturating_sub(pl.shown);
            let offset = raw_offset.min(max_off);
            let has_bar = rows.len() > pl.shown;
            let item_w = if has_bar { pl.list_w - 6.0 } else { pl.list_w };
            draw_card(
                batch,
                atlas,
                pl.card_x,
                pl.card_y,
                pl.card_w,
                pl.card_h,
                picker_bg(),
            );
            let ptitle = Text::translate("horizon.touch.editor.key", &[]);
            batch.text_styled(
                atlas,
                &ptitle,
                pl.list_x,
                pl.card_y + DOCK_PAD + 4.0,
                u32::MAX,
                true,
            );
            let (cx, cy, cw, ch) = pl.close_rect;
            let chover = ui::hovered(self.cursor.pixel(), cx, cy, cw, ch);
            ui::button(
                batch,
                atlas,
                cx,
                cy,
                cw,
                ch,
                &Text::translate("gui.done", &[]),
                true,
                chover,
            );
            for (i, (_, label)) in rows.iter().skip(offset).take(pl.shown).enumerate() {
                let y = pl.list_y + i as f32 * PICKER_ROW_H;
                let hover = ui::hovered(self.cursor.pixel(), pl.list_x, y, item_w, PICKER_ROW_H);
                ui::button(
                    batch,
                    atlas,
                    pl.list_x,
                    y,
                    item_w,
                    PICKER_ROW_H,
                    &Text::literal(label.clone()),
                    true,
                    hover,
                );
            }
            if has_bar {
                let track_x = pl.list_x + pl.list_w - 3.0;
                let track_h = pl.shown as f32 * PICKER_ROW_H;
                batch.fill(
                    atlas,
                    track_x,
                    pl.list_y,
                    3.0,
                    track_h,
                    rgba(255, 255, 255, 36),
                );
                let thumb_h =
                    (track_h * (pl.shown as f32 / rows.len() as f32)).clamp(12.0, track_h);
                let frac = (offset as f32 / max_off.max(1) as f32).clamp(0.0, 1.0);
                let thumb_y = pl.list_y + (track_h - thumb_h) * frac;
                batch.fill(
                    atlas,
                    track_x,
                    thumb_y,
                    3.0,
                    thumb_h,
                    rgba(255, 255, 255, 190),
                );
            }
        }
        self.draw_screen_phase(batch, horizon_client::screen_draw::RenderPhase::Foreground);
    }

    /// A press: a button, else the control under the pointer (right button
    /// resets the selection).
    pub(super) fn touch_editor_press(&mut self, right: bool) {
        if let Some(state) = &mut self.touch_editor_state {
            state.cap_notice = false;
        }
        let cursor = self.cursor.input();
        if self
            .touch_editor_state
            .as_ref()
            .is_some_and(|e| e.picker.is_some())
        {
            if let Some(state) = &mut self.touch_editor_state {
                state.picker_press = Some(cursor);
            }
            return;
        }
        if right {
            if let Some(state) = &mut self.touch_editor_state {
                state.editor.reset_selected(&mut self.touch_settings);
                state.edited = true;
            }
            self.save_touch_settings();
            return;
        }
        let gui = self.gui_size();
        let (dock_top, dock_collapsed) = self
            .touch_editor_state
            .as_ref()
            .map_or((false, false), |s| (s.dock_top, s.dock_collapsed));
        for (i, &(x, y, bw, bh)) in header_buttons(gui, dock_top, dock_collapsed)
            .iter()
            .enumerate()
        {
            if !ui::hovered(cursor, x, y, bw, bh) {
                continue;
            }
            self.audio.play_button_click();
            if let Some(state) = &mut self.touch_editor_state {
                if i == 0 {
                    state.dock_top = !state.dock_top;
                } else {
                    state.dock_collapsed = !state.dock_collapsed;
                }
            }
            return;
        }
        if !dock_collapsed {
            for (i, &(x, y, bw)) in buttons(gui, dock_top).iter().enumerate() {
                if !ui::hovered(cursor, x, y, bw, BUTTON_H) {
                    continue;
                }
                self.audio.play_button_click();
                if i == BUTTONS - 1 {
                    self.close_touch_editor();
                    return;
                }
                if let Some(state) = &mut self.touch_editor_state {
                    let settings = &mut self.touch_settings;
                    match i {
                        0 => state.editor.select_step(settings, -1),
                        1 => state.editor.select_step(settings, 1),
                        2 => state.editor.resize(settings, 0.9),
                        3 => state.editor.resize(settings, 1.0 / 0.9),
                        4 => state.editor.opacity_step(settings, -0.1),
                        5 => state.editor.opacity_step(settings, 0.1),
                        6 => {
                            if !state.editor.delete_custom(settings) {
                                state.editor.toggle_visible(settings);
                            }
                        }
                        7 => state.editor.reset_selected(settings),
                        8 => state.cap_notice = !state.editor.add_custom(settings),
                        9 => {
                            if matches!(state.editor.selected, Selection::Custom(_)) {
                                state.picker = Some(0);
                                state.picker_scroll_accum = 0.0;
                            }
                        }
                        _ => state.editor.cycle_scheme(settings),
                    }
                    if i >= 2 {
                        state.edited = true;
                    }
                }
                if i >= 2 {
                    self.save_touch_settings();
                }
                return;
            }
        }
        let point = self.editor_point();
        let aspect = self.editor_aspect();
        if let Some(state) = &mut self.touch_editor_state {
            state.editor.begin_drag(&self.touch_settings, aspect, point);
        }
    }

    pub(super) fn touch_editor_drag(&mut self) {
        let point = self.editor_point();
        let aspect = self.editor_aspect();
        if let Some(state) = &mut self.touch_editor_state {
            if state.editor.dragging() {
                state.edited = true;
            }
            state
                .editor
                .drag_to(&mut self.touch_settings, aspect, point);
        }
    }

    pub(super) fn touch_editor_release(&mut self, cancelled: bool) {
        let picker_open = self
            .touch_editor_state
            .as_ref()
            .is_some_and(|state| state.picker.is_some());
        if picker_open {
            let press = self
                .touch_editor_state
                .as_mut()
                .and_then(|state| state.picker_press.take());
            if cancelled || press.is_none() {
                let dragged = self
                    .touch_editor_state
                    .as_mut()
                    .is_some_and(|state| state.editor.end_drag());
                if dragged {
                    self.save_touch_settings();
                }
                return;
            }
            let (press_x, press_y) = press.unwrap();
            let cursor = self.cursor.input();
            if (cursor.0 - press_x).hypot(cursor.1 - press_y) > 10.0 {
                return;
            }
            let (w, h) = self.gui_size();
            let rows = picker_entries();
            let (dock_top, dock_collapsed, raw_offset) =
                self.touch_editor_state
                    .as_ref()
                    .map_or((false, false, 0), |state| {
                        (
                            state.dock_top,
                            state.dock_collapsed,
                            state.picker.unwrap_or(0),
                        )
                    });
            let pl = picker_layout((w, h), dock_top, dock_collapsed);
            let offset = raw_offset.min(rows.len().saturating_sub(pl.shown));
            let (cx, cy, cw, ch) = pl.close_rect;
            if ui::hovered(cursor, cx, cy, cw, ch) {
                if let Some(state) = &mut self.touch_editor_state {
                    state.picker = None;
                    state.picker_scroll_accum = 0.0;
                }
                return;
            }
            let item_w = if rows.len() > pl.shown {
                pl.list_w - 6.0
            } else {
                pl.list_w
            };
            for i in 0..pl.shown {
                if ui::hovered(
                    cursor,
                    pl.list_x,
                    pl.list_y + i as f32 * PICKER_ROW_H,
                    item_w,
                    PICKER_ROW_H,
                ) {
                    if let (Some(state), Some((token, _))) =
                        (&mut self.touch_editor_state, rows.get(offset + i))
                    {
                        state.editor.set_custom_key(&mut self.touch_settings, token);
                        state.picker = None;
                        state.picker_scroll_accum = 0.0;
                    }
                    self.save_touch_settings();
                    return;
                }
            }
            if let Some(state) = &mut self.touch_editor_state {
                state.picker = None;
                state.picker_scroll_accum = 0.0;
            }
            return;
        }
        let dragged = self
            .touch_editor_state
            .as_mut()
            .is_some_and(|state| state.editor.end_drag());
        if dragged {
            self.save_touch_settings();
        }
    }

    /// A second finger or a cancelled touch press gives up the pending
    /// picker tap, so the synthetic release that follows picks nothing and
    /// the wheel can scroll the open picker.
    pub(super) fn touch_editor_cancel_press(&mut self) {
        if let Some(state) = &mut self.touch_editor_state {
            state.picker_press = None;
        }
    }

    /// Hardware key capture while the picker is open: the raw key becomes
    /// the button's token, Escape means unassigned. True when consumed.
    pub(super) fn touch_editor_capture(&mut self, token: &str) -> bool {
        let Some(state) = &mut self.touch_editor_state else {
            return false;
        };
        if state.picker.is_none() {
            return false;
        }
        state.editor.set_custom_key(&mut self.touch_settings, token);
        state.picker = None;
        state.picker_press = None;
        state.picker_scroll_accum = 0.0;
        self.save_touch_settings();
        true
    }

    /// The wheel over the canvas resizes the selection.
    pub(super) fn touch_editor_scroll(&mut self, amount: f64) {
        let gui = self.gui_size();
        if let Some(state) = &mut self.touch_editor_state {
            if let Some(offset) = &mut state.picker {
                state.picker_press = None;
                let pl = picker_layout(gui, state.dock_top, state.dock_collapsed);
                apply_picker_scroll(
                    offset,
                    &mut state.picker_scroll_accum,
                    amount,
                    picker_entries().len(),
                    pl.shown,
                );
                return;
            }
            state.editor.resize(
                &mut self.touch_settings,
                if amount > 0.0 { 1.1 } else { 1.0 / 1.1 },
            );
            state.edited = true;
            self.save_touch_settings();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_buttons_fit_the_bottom_without_overlapping() {
        for dock_top in [false, true] {
            for screen in [(480.0, 270.0), (854.0, 480.0), (240.0, 320.0)] {
                let places = buttons(screen, dock_top);
                assert_eq!(places.len(), BUTTONS);
                for &(x, y, bw) in &places {
                    assert!(x >= 0.0 && x + bw <= screen.0 && y >= 0.0 && y + BUTTON_H <= screen.1);
                }
                for row in places.chunks(PER_ROW) {
                    for pair in row.windows(2) {
                        assert!(pair[0].0 + pair[0].2 <= pair[1].0);
                    }
                }
                assert!(places[0].1 + BUTTON_H <= places[PER_ROW].1);
                let hbtns = header_buttons(screen, dock_top, false);
                assert!(hbtns[0].0 + hbtns[0].2 <= hbtns[1].0);
                assert!(hbtns[0].1 + hbtns[0].3 <= places[0].1);
            }
        }
    }

    #[test]
    fn moving_or_collapsing_the_dock_uncovers_bottom_controls() {
        let screen = (480.0, 270.0);
        // Custom button at [0.70, 0.83] with size 0.05 (from review):
        let target = (0.70 * screen.0, 0.83 * screen.1);
        let bottom_dock = dock_rect(screen, false, false);
        assert!(rect_contains(bottom_dock, target));

        // Moving the dock to the top uncovers the control completely.
        let top_dock = dock_rect(screen, true, false);
        assert!(!rect_contains(top_dock, target));
        assert!(
            !header_buttons(screen, true, false)
                .iter()
                .any(|&r| rect_contains(r, target))
        );
        assert!(
            !buttons(screen, true)
                .iter()
                .any(|&(x, y, bw)| rect_contains((x, y, bw, BUTTON_H), target))
        );

        // Collapsing the bottom dock also uncovers the control completely.
        let collapsed = dock_rect(screen, false, true);
        assert!(!rect_contains(collapsed, target));
        assert!(
            !header_buttons(screen, false, true)
                .iter()
                .any(|&r| rect_contains(r, target))
        );
    }

    #[test]
    fn picker_scroll_accumulates_small_deltas_and_clamps_to_last_page() {
        let mut offset = 0;
        let mut accum = 0.0;
        for _ in 0..10 {
            apply_picker_scroll(&mut offset, &mut accum, -0.25, 20, 8);
        }
        assert_eq!(offset, 2);
        assert!((accum - (-0.5)).abs() < 1e-6);

        // Scrolling past the end clamps to the last full page (20 - 8 = 12).
        apply_picker_scroll(&mut offset, &mut accum, -50.0, 20, 8);
        assert_eq!(offset, 12);

        // Scrolling back up from the last page respects fractional distance.
        apply_picker_scroll(&mut offset, &mut accum, 0.5, 20, 8);
        assert_eq!(offset, 12);
        apply_picker_scroll(&mut offset, &mut accum, 1.0, 20, 8);
        assert_eq!(offset, 11);
    }
}
