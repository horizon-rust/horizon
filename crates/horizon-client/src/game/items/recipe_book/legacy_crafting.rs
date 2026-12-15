//! The Legacy UI style's crafting screen (hs-engine `legacy-ui`): a tabbed list of the recipes the
//! crafting table can make, one cell per recipe, and A crafts the selected one into the inventory.
//! Original layout and flat drawing only (no console artwork). It is a view over the recipe book's own
//! model (`RecipeUi::view`: tabs and recipe buttons, `Book::can_craft`) and crafts with the pad's
//! direct craft (`pad_craft`: place the recipe, quick-move its result), so a server sees the clicks
//! a player's own would send.
use super::*;
use horizon_client::gamepad::Button as Pad;

/// The window, in GUI px.
const W: f32 = 296.0;
const H: f32 = 160.0;
const COLS: usize = 6;
const ROWS: usize = 5;
const CELL: f32 = 22.0;

/// What the screen keeps between frames.
#[derive(Default)]
pub(super) struct LegacyCraft {
    /// The recipe selected, an index into the shown list.
    pub(super) sel: usize,
    /// The first row shown.
    pub(super) scroll: usize,
    /// List every recipe, dimming those that can't be made, instead of only the craftable.
    pub(super) all: bool,
    /// A line for the player (a craft that was refused), and the tick it was set.
    pub(super) notice: Option<(String, u64)>,
}

/// Where everything sits for a view of `width` x `height` GUI px.
struct Layout {
    x: f32,
    y: f32,
}
impl Layout {
    fn of(width: f32, height: f32) -> Self {
        Self {
            x: ((width - W) / 2.0).floor(),
            y: ((height - H) / 2.0).floor(),
        }
    }
    fn tab(&self, i: usize) -> [f32; 4] {
        [self.x + 24.0 + i as f32 * 30.0, self.y + 4.0, 28.0, 26.0]
    }
    fn cell(&self, row: usize, col: usize) -> [f32; 4] {
        [
            self.x + 8.0 + col as f32 * CELL,
            self.y + 36.0 + row as f32 * CELL,
            CELL,
            CELL,
        ]
    }
    fn detail(&self) -> [f32; 4] {
        let x = self.x + 8.0 + COLS as f32 * CELL + 8.0;
        [x, self.y + 36.0, self.x + W - 8.0 - x, ROWS as f32 * CELL]
    }
}

fn hit([x, y, w, h]: [f32; 4], (px, py): (f32, f32)) -> bool {
    px >= x && px < x + w && py >= y && py < y + h
}

impl Game<'_> {
    /// The Legacy crafting screen replaces the crafting table's own: Legacy UI on, the table (a
    /// three-by-three grid) open, no mod's screen over it.
    pub(in crate::game) fn legacy_craft_active(&self) -> bool {
        self.legacy_ui()
            && self.screen == Screen::Inventory
            && self.title.is_none()
            && self.craft_size == 3
            && self.active_book() == Some(BookType::Crafting)
            && !self.native_screen_shown()
            && !self.mount_active()
    }

    /// The tabs shown: the book's categories, without the search tab a keyboard would use.
    fn legacy_tabs(&self) -> Vec<Tab> {
        let all = &self.recipe_ui.view.tabs;
        let cats: Vec<Tab> = all.iter().copied().filter(|t| *t != Tab::Search).collect();
        if cats.is_empty() { all.clone() } else { cats }
    }

    fn legacy_tab_index(&self) -> usize {
        let tabs = self.legacy_tabs();
        self.recipe_ui
            .tab
            .and_then(|t| tabs.iter().position(|x| *x == t))
            .unwrap_or(0)
    }

    /// The buttons of the current tab shown, as indexes into the view's buttons.
    fn legacy_shown(&self) -> Vec<usize> {
        self.recipe_ui
            .view
            .buttons
            .iter()
            .enumerate()
            .filter(|(_, b)| self.recipe_ui.legacy.all || b.craftable())
            .map(|(i, _)| i)
            .collect()
    }

    /// The entry a button crafts: its first craftable one, else its first.
    fn legacy_entry(&self, button: usize) -> Option<(usize, bool)> {
        let b = self.recipe_ui.view.buttons.get(button)?;
        b.entries.iter().find(|e| e.1).or(b.entries.first()).copied()
    }

    /// Keep the book's model current for this screen (the recipe book draws it only when open).
    fn legacy_refresh(&mut self) {
        self.ensure_book();
        self.refresh_book_view(BookType::Crafting);
        let tabs = self.legacy_tabs();
        let current = self.recipe_ui.tab;
        if current.is_none_or(|t| !tabs.contains(&t))
            && let Some(first) = tabs.first().copied()
        {
            self.recipe_ui.tab = Some(first);
            self.recipe_ui.view_key = 0;
            self.refresh_book_view(BookType::Crafting);
        }
        let n = self.legacy_shown().len();
        let ui = &mut self.recipe_ui.legacy;
        if ui.sel >= n {
            ui.sel = n.saturating_sub(1);
        }
        ui.scroll = ui
            .scroll
            .min((n.div_ceil(COLS)).saturating_sub(ROWS))
            .min(ui.sel / COLS);
        if ui.sel / COLS >= ui.scroll + ROWS {
            ui.scroll = ui.sel / COLS + 1 - ROWS;
        }
    }

    fn legacy_set_tab(&mut self, step: isize) {
        let tabs = self.legacy_tabs();
        if tabs.is_empty() {
            return;
        }
        let i = (self.legacy_tab_index() as isize + step).rem_euclid(tabs.len() as isize) as usize;
        self.recipe_ui.tab = Some(tabs[i]);
        self.recipe_ui.view_key = 0;
        self.recipe_ui.legacy.sel = 0;
        self.recipe_ui.legacy.scroll = 0;
        self.audio.play("minecraft:ui.button.click", None, 0.25, 1.0);
    }

    fn legacy_move(&mut self, dx: isize, dy: isize) {
        let n = self.legacy_shown().len();
        if n == 0 {
            return;
        }
        let ui = &mut self.recipe_ui.legacy;
        // Left and right run along the list, onto the next row; up and down jump a row.
        let to = (ui.sel as isize + dx + dy * COLS as isize).clamp(0, n as isize - 1) as usize;
        if to != ui.sel {
            ui.sel = to;
            self.audio.play("minecraft:ui.button.click", None, 0.15, 1.2);
        }
    }

    /// Craft the selected recipe into the inventory (the pad's direct craft).
    fn legacy_craft_selected(&mut self) {
        let shown = self.legacy_shown();
        let Some(&button) = shown.get(self.recipe_ui.legacy.sel) else {
            return;
        };
        let Some((entry, craftable)) = self.legacy_entry(button) else {
            return;
        };
        let now = self.ticks;
        if !craftable {
            self.recipe_ui.legacy.notice = Some(("Missing ingredients".into(), now));
            self.audio.play("minecraft:block.note_block.bass", None, 0.4, 0.7);
            return;
        }
        if !self.direct_craft_start(entry) {
            self.direct_craft_stop();
            if !self.direct_craft_start(entry) {
                self.recipe_ui.legacy.notice = Some(("Can't craft here".into(), now));
            }
        }
    }

    /// A pad button on the Legacy crafting screen. `true` when it was taken; B, Start and the
    /// rest go on to the screen's usual handling (B closes).
    pub(in crate::game) fn legacy_craft_button(&mut self, button: Pad) -> bool {
        if !self.legacy_craft_active() {
            return false;
        }
        self.legacy_refresh();
        match button {
            Pad::DPadLeft => self.legacy_move(-1, 0),
            Pad::DPadRight => self.legacy_move(1, 0),
            Pad::DPadUp => self.legacy_move(0, -1),
            Pad::DPadDown => self.legacy_move(0, 1),
            Pad::LeftBumper => self.legacy_set_tab(-1),
            Pad::RightBumper => self.legacy_set_tab(1),
            Pad::South => self.legacy_craft_selected(),
            Pad::North => {
                let ui = &mut self.recipe_ui.legacy;
                ui.all = !ui.all;
                ui.sel = 0;
                ui.scroll = 0;
            }
            // X, the triggers and the stick clicks have no job here; swallowed so they can't
            // reach the hidden slots.
            Pad::West | Pad::LeftTrigger | Pad::RightTrigger | Pad::LeftStick | Pad::RightStick | Pad::Select => {}
            _ => return false,
        }
        true
    }

    /// A mouse or touch click on the Legacy crafting screen, in the cursor's GUI px. Always taken
    /// while the screen is up; the inventory's slots under it are hidden.
    pub(in crate::game) fn legacy_craft_click(&mut self) -> bool {
        if !self.legacy_craft_active() {
            return false;
        }
        let Some(batch) = self.batch_for_size() else {
            return true;
        };
        self.legacy_refresh();
        let at = self.cursor;
        let l = Layout::of(batch.width, batch.height);
        for i in 0..self.legacy_tabs().len() {
            if hit(l.tab(i), at) {
                let tabs = self.legacy_tabs();
                self.recipe_ui.tab = Some(tabs[i]);
                self.recipe_ui.view_key = 0;
                self.recipe_ui.legacy.sel = 0;
                self.recipe_ui.legacy.scroll = 0;
                return true;
            }
        }
        let n = self.legacy_shown().len();
        let first = self.recipe_ui.legacy.scroll;
        for row in 0..ROWS {
            for col in 0..COLS {
                let at_index = (first + row) * COLS + col;
                if at_index < n && hit(l.cell(row, col), at) {
                    if self.recipe_ui.legacy.sel == at_index {
                        self.legacy_craft_selected();
                    } else {
                        self.recipe_ui.legacy.sel = at_index;
                    }
                    return true;
                }
            }
        }
        true
    }

    /// For the `legacy` control command and tests: the screen's state.
    pub(in crate::game) fn legacy_craft_status(&self) -> serde_json::Value {
        let shown = self.legacy_shown();
        // Where a touch lands: the tabs' and the first cells' rects, in GUI pixels.
        let (tab_rects, cell_rects): (Vec<[f32; 4]>, Vec<[f32; 4]>) = match self.batch_for_size() {
            Some(batch) if self.legacy_craft_active() => {
                let l = Layout::of(batch.width, batch.height);
                (
                    (0..self.legacy_tabs().len()).map(|i| l.tab(i)).collect(),
                    (0..shown.len().min(COLS * ROWS)).map(|i| l.cell(i / COLS, i % COLS)).collect(),
                )
            }
            _ => (Vec::new(), Vec::new()),
        };
        serde_json::json!({
            "tab_rects": tab_rects,
            "cell_rects": cell_rects,
            "active": self.legacy_craft_active(),
            "tab": self.legacy_tab_index(),
            "tabs": self.legacy_tabs().len(),
            "shown": shown.len(),
            "selected": self.recipe_ui.legacy.sel,
            "craftable_selected": self.legacy_craft_selected_craftable(),
            "all": self.recipe_ui.legacy.all,
            "selected_result": shown.get(self.recipe_ui.legacy.sel)
                .and_then(|&b| self.legacy_entry(b))
                .and_then(|(e, _)| self.recipe_results(e).first().map(|s| s.item.to_string())),
            "crafting_now": self.pad.menu.craft.is_some(),
        })
    }

    /// What the bottom guide rows say here.
    pub(in crate::game) fn legacy_craft_selected_craftable(&self) -> bool {
        let shown = self.legacy_shown();
        shown
            .get(self.recipe_ui.legacy.sel)
            .and_then(|&b| self.legacy_entry(b))
            .is_some_and(|e| e.1)
    }

    /// Draw the screen (instead of the container's).
    pub(in crate::game) fn draw_legacy_craft_screen(&mut self, batch: &mut HudBatch) {
        self.legacy_refresh();
        let l = Layout::of(batch.width, batch.height);
        let panel = rgba(43, 50, 70, 255);
        let well = rgba(24, 28, 42, 255);
        let white = u32::MAX;
        let grey = rgba(170, 178, 196, 255);
        self.render_transparent_background("inventory", batch);
        self.draw_legacy_frame(batch, [l.x, l.y, W, H]);
        batch.fill(&self.gui.atlas, l.x, l.y, W, H, panel);
        // Title.
        let title = Text::literal("Crafting".to_owned());
        let tw = self.gui.atlas.font.width_text(&title);
        batch.text_styled(&self.gui.atlas, &title, l.x + W - 8.0 - tw, l.y + 13.0, white, true);
        // Tabs.
        let tabs = self.legacy_tabs();
        let current = self.legacy_tab_index();
        for (i, tab) in tabs.iter().enumerate() {
            let [x, y, w, h] = l.tab(i);
            let on = i == current;
            batch.fill(&self.gui.atlas, x, y + if on { 0.0 } else { 3.0 }, w, h - if on { 0.0 } else { 3.0 }, if on { rgba(88, 106, 148, 255) } else { rgba(34, 40, 58, 255) });
            if on {
                batch.fill(&self.gui.atlas, x, y + h - 2.0, w, 2.0, rgba(255, 214, 72, 255));
            }
            let (a, _) = tab.icons();
            let stack = ItemStack::new(a, 1);
            self.draw_item_icon(batch, &stack, x + 6.0, y + 5.0, -1, false);
        }
        // Bumper marks at the ends of the strip.
        batch.text(&self.gui.atlas, "LB", l.x + 6.0, l.y + 13.0, grey, false);
        let end = l.tab(tabs.len().saturating_sub(1))[0] + 32.0;
        batch.text(&self.gui.atlas, "RB", end, l.y + 13.0, grey, false);
        // The list's well.
        batch.fill(&self.gui.atlas, l.x + 7.0, l.y + 35.0, COLS as f32 * CELL + 2.0, ROWS as f32 * CELL + 2.0, well);
        let shown = self.legacy_shown();
        let first = self.recipe_ui.legacy.scroll;
        let sel = self.recipe_ui.legacy.sel;
        let mut selected_rect = None;
        for row in 0..ROWS {
            for col in 0..COLS {
                let i = (first + row) * COLS + col;
                let [x, y, w, h] = l.cell(row, col);
                batch.fill(&self.gui.atlas, x + 1.0, y + 1.0, w - 2.0, h - 2.0, rgba(58, 66, 92, 255));
                let Some(&button) = shown.get(i) else {
                    continue;
                };
                let Some((entry, craftable)) = self.legacy_entry(button) else {
                    continue;
                };
                if let Some(stack) = self.recipe_results(entry).first().cloned() {
                    self.draw_item_icon(batch, &stack, x + 3.0, y + 3.0, -1, false);
                    self.draw_item_decorations(batch, &stack, x + 3.0, y + 3.0, None);
                }
                if !craftable {
                    batch.fill(&self.gui.atlas, x + 1.0, y + 1.0, w - 2.0, h - 2.0, rgba(0, 0, 0, 150));
                }
                if i == sel {
                    selected_rect = Some([x, y, w, h]);
                }
            }
        }
        if shown.is_empty() {
            let msg = if self.recipe_ui.legacy.all { "No recipes here" } else { "Nothing to craft here yet" };
            batch.text(&self.gui.atlas, msg, l.x + 14.0, l.y + 46.0, grey, false);
        }
        // Scroll bar.
        let rows = shown.len().div_ceil(COLS);
        if rows > ROWS {
            let track = [l.x + 8.0 + COLS as f32 * CELL + 1.0, l.y + 36.0, 3.0, ROWS as f32 * CELL];
            batch.fill(&self.gui.atlas, track[0], track[1], track[2], track[3], rgba(20, 24, 36, 255));
            let th = track[3] * ROWS as f32 / rows as f32;
            let ty = track[1] + (track[3] - th) * first as f32 / (rows - ROWS) as f32;
            batch.fill(&self.gui.atlas, track[0], ty, track[2], th, rgba(160, 176, 214, 255));
        }
        // Detail pane.
        let [dx, dy, dw, dh] = l.detail();
        batch.fill(&self.gui.atlas, dx, dy, dw, dh, well);
        if let Some(&button) = shown.get(sel)
            && let Some((entry, craftable)) = self.legacy_entry(button)
        {
            let results: Vec<ItemStack> = self.recipe_results(entry).to_vec();
            if let Some(stack) = results.first() {
                self.draw_item_icon(batch, stack, dx + 5.0, dy + 5.0, -1, false);
                self.draw_item_decorations(batch, stack, dx + 5.0, dy + 5.0, None);
                let name = self.stack_tooltip(stack).into_iter().next().map(|(t, _)| t);
                if let Some(name) = name {
                    batch.text_styled(&self.gui.atlas, &name, dx + 26.0, dy + 9.0, white, true);
                }
            }
            batch.text(&self.gui.atlas, "Ingredients", dx + 5.0, dy + 24.0, grey, false);
            let ingredients: Vec<Vec<String>> = self
                .recipe_ui
                .book
                .as_ref()
                .and_then(|b| b.entries.get(entry).map(|e| e.requirements().into_iter().map(|i| b.items_of(i)).collect()))
                .unwrap_or_default();
            let per_row = ((dw - 10.0) / 19.0).floor().max(1.0) as usize;
            let cycle = (self.ticks / 24) as usize;
            for (n, items) in ingredients.iter().enumerate() {
                if items.is_empty() {
                    continue;
                }
                let ix = dx + 5.0 + (n % per_row) as f32 * 19.0;
                let iy = dy + 36.0 + (n / per_row) as f32 * 19.0;
                batch.fill(&self.gui.atlas, ix - 1.0, iy - 1.0, 18.0, 18.0, rgba(58, 66, 92, 255));
                let stack = ItemStack::new(&items[cycle % items.len()], 1);
                self.draw_item_icon(batch, &stack, ix, iy, -1, false);
            }
            let (status, colour) = if craftable {
                ("Ready to craft", rgba(120, 230, 120, 255))
            } else {
                ("Missing ingredients", rgba(240, 120, 110, 255))
            };
            batch.text(&self.gui.atlas, status, dx + 5.0, dy + dh - 11.0, colour, false);
        }
        if let Some(rect) = selected_rect {
            self.draw_legacy_focus(batch, rect);
        }
        // A short-lived line for a refused craft.
        if let Some((line, at)) = self.recipe_ui.legacy.notice.clone() {
            if self.ticks.saturating_sub(at) < 60 {
                batch.text(&self.gui.atlas, &line, l.x + 8.0, l.y + H + 10.0, rgba(255, 190, 120, 255), true);
            } else {
                self.recipe_ui.legacy.notice = None;
            }
        }
    }
}

#[allow(dead_code)]
fn _unused(_: Rect) {}
