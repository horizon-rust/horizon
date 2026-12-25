use super::*;

pub(super) struct SlotOptionsControls<'a> {
    pub(super) server: &'a RealmServer,
    pub(super) slot: &'a RealmSlot,
    pub(super) difficulty: &'a usize,
    pub(super) game_mode: &'a usize,
    pub(super) force_game_mode: &'a bool,
    pub(super) job: &'a Option<Job<Result<(), RealmsError>>>,
}

fn warning(server: &RealmServer) -> Option<&'static str> {
    match server.world_type.as_str() {
        "ADVENTUREMAP" => Some("mco.configure.world.edit.subscreen.adventuremap"),
        "INSPIRATION" => Some("mco.configure.world.edit.subscreen.inspiration"),
        "EXPERIENCE" => Some("mco.configure.world.edit.subscreen.experience"),
        _ => None,
    }
}

pub(super) fn slot_top(server: &RealmServer) -> f32 {
    if warning(server).is_some() {
        88.0
    } else {
        63.0
    }
}

impl Screen {
    pub(super) fn buttons_slot_options(
        &self,
        layout: Layout,
        view: SlotOptionsControls<'_>,
    ) -> Buttons {
        let SlotOptionsControls {
            server,
            slot,
            difficulty,
            game_mode,
            force_game_mode,
            job,
        } = view;
        let Layout { h, cx, .. } = layout;
        let mut buttons = Vec::new();
        let t = crate::lang::get;
        // `RealmsSlotOptionsScreen`: two 150-wide columns at content top + 41 and
        // + 69, and the footer's Continue/Cancel centred in the 33-tall footer.
        let normal = server.world_type == "NORMAL";
        let hardcore = slot.is_hardcore();
        let content_top = slot_top(server) + 41.0;
        let on_off = |on: bool| {
            if on {
                t("options.on")
            } else {
                t("options.off")
            }
        };
        buttons.push((
            cx - 154.0,
            content_top,
            150.0,
            crate::lang::tr(
                "options.generic_value",
                &[&t("options.difficulty"), &t(DIFFICULTIES[*difficulty])],
            ),
            !hardcore,
            95,
            None,
        ));
        buttons.push((
            cx + 4.0,
            content_top,
            150.0,
            crate::lang::tr(
                "options.generic_value",
                &[&t("selectWorld.gameMode"), &t(GAME_MODES[*game_mode])],
            ),
            !hardcore,
            96,
            None,
        ));
        buttons.push((
            cx - 154.0,
            content_top + 28.0,
            150.0,
            crate::lang::tr(
                "options.generic_value",
                &[
                    &t("mco.configure.world.forceGameMode"),
                    &on_off(*force_game_mode),
                ],
            ),
            normal && !hardcore,
            97,
            None,
        ));
        buttons.push((
            cx - 154.0,
            h - 27.0,
            150.0,
            t("gui.continue"),
            job.is_none(),
            98,
            None,
        ));
        buttons.push((cx + 4.0, h - 27.0, 150.0, t("gui.cancel"), true, 99, None));

        buttons
    }

    pub(super) fn draw_slot_options(
        &self,
        frame: DrawFrame<'_>,
        server: &RealmServer,
        name: &str,
        spawn_protection: &i32,
        error: &Option<String>,
    ) {
        let DrawFrame {
            layout: Layout { w, h, cx },
            batch,
            atlas,
            caret,
            focused_at,
            cursor,
            ..
        } = frame;
        let t = crate::lang::get;
        // `RealmsSlotOptionsScreen`: the title in the 33-tall header — 58 with the
        // world-type warning under it — then the content at header + 30: the
        // labelled 150-wide name field, the cycle-button row and the force/
        // spawn-protection row 28 lower, in two 150-wide columns.
        let warning = warning(server);
        let content_top = slot_top(server);
        // With the warning the 26-tall header pair centres in 58: title 16,
        // warning 33; without it the title centres in 33 at 12.
        centered(
            batch,
            atlas,
            &t("mco.configure.world.buttons.options"),
            cx,
            if warning.is_some() { 16.0 } else { 12.0 },
            u32::MAX,
        );
        if let Some(key) = warning {
            centered(batch, atlas, &t(key), cx, 33.0, RED);
        }
        // `CommonLayouts.labeledElement`: the label 4 over the field, 150 wide.
        batch.text(
            atlas,
            &t("mco.configure.world.edit.slot.name"),
            cx - 75.0,
            content_top,
            u32::MAX,
            true,
        );
        let rect = [cx - 75.0, content_top + 13.0, 150.0, 20.0];
        let hovered = crate::ui::hovered(cursor, rect[0], rect[1], rect[2], rect[3]);
        caret.draw_hovered(
            batch,
            atlas,
            (REALMS_SLOT_NAME, name, 32),
            rect,
            true,
            focused_at,
            hovered,
        );
        let off = *spawn_protection == 0;
        let label = crate::lang::tr(
            "options.generic_value",
            &[
                &t("mco.configure.world.spawnProtection"),
                &if off {
                    t("options.off")
                } else {
                    spawn_protection.to_string()
                },
            ],
        );
        let value = *spawn_protection as f32 / 16.0;
        // `spawnProtectionButton.active`: a non-NORMAL worldType keeps it off;
        // hardcore does not (only the cycles and the force toggle).
        crate::ui::slider(
            batch,
            atlas,
            cx + 4.0,
            content_top + 69.0,
            150.0,
            &Text::literal(&label),
            value,
            crate::ui::hovered(cursor, cx + 4.0, content_top + 69.0, 150.0, 20.0),
            server.world_type == "NORMAL",
            false,
        );
        if let Some(e) = error {
            for (i, line) in wrap_lines(e, atlas, w - 40.0).iter().enumerate() {
                centered(batch, atlas, line, cx, h - 56.0 + i as f32 * 10.0, RED);
            }
        }
    }

    pub(super) fn click_slot_options(
        &mut self,
        hit: Option<u8>,
        x: f32,
        y: f32,
        w: f32,
    ) -> Outcome {
        match hit {
            // RealmsSlotOptionsScreen: cycle, toggle, Done and Cancel.
            Some(95) => {
                if let SubScreen::SlotOptions {
                    slot, difficulty, ..
                } = &mut self.subscreen
                    && !slot.is_hardcore()
                {
                    *difficulty = (*difficulty + 1) % DIFFICULTIES.len();
                }
                Outcome::None
            }
            Some(96) => {
                if let SubScreen::SlotOptions {
                    slot, game_mode, ..
                } = &mut self.subscreen
                    && !slot.is_hardcore()
                {
                    *game_mode = (*game_mode + 1) % GAME_MODES.len();
                }
                Outcome::None
            }
            Some(97) => {
                if let SubScreen::SlotOptions {
                    server,
                    slot,
                    force_game_mode,
                    ..
                } = &mut self.subscreen
                    && server.world_type == "NORMAL"
                    && !slot.is_hardcore()
                {
                    *force_game_mode = !*force_game_mode;
                }
                Outcome::None
            }
            Some(98) => {
                self.save_slot_options();
                Outcome::None
            }
            Some(99) => {
                self.back_to_worlds();
                Outcome::None
            }
            None => {
                // RealmsSlotOptionsScreen's spawn-protection slider: a click on the track
                // sets the value (there is no drag event on this screen yet).
                if let SubScreen::SlotOptions {
                    server,
                    spawn_protection,
                    ..
                } = &mut self.subscreen
                    && server.world_type == "NORMAL"
                {
                    let top = slot_top(server) + 69.0;
                    let (sx, sw) = (((w / 2.0).floor()) + 4.0, 150.0);
                    if (top..top + 20.0).contains(&y) && (sx..sx + sw).contains(&x) {
                        let value = crate::ui::slider_value(sx, sw, x);
                        *spawn_protection = (value * 16.0).round() as i32;
                        self.other_slider = Some(1);
                        return Outcome::None;
                    }
                }
                Outcome::None
            }
            _ => Outcome::None,
        }
    }

    pub(super) fn buttons_region_preference(
        &self,
        layout: Layout,
        selected: &Option<(i32, Option<String>)>,
    ) -> Buttons {
        let Layout { w, h, .. } = layout;
        let mut buttons = Vec::new();
        let t = crate::lang::get;
        // `RealmsPreferredRegionSelectionScreen`: two 150-wide buttons 8 apart
        // in the default footer; Done needs a selection.
        let x = (w - 308.0) / 2.0;
        buttons.push((
            x,
            h - 27.0,
            150.0,
            t("gui.done"),
            selected.is_some(),
            87,
            None,
        ));
        buttons.push((x + 158.0, h - 27.0, 150.0, t("gui.cancel"), true, 86, None));

        buttons
    }

    pub(super) fn draw_region_preference(
        &self,
        frame: DrawFrame<'_>,
        regions: &[RegionDataDto],
        selected: &Option<(i32, Option<String>)>,
        scroll: &crate::ui::Scroll,
    ) {
        let DrawFrame {
            layout: Layout { w, h, cx },
            batch,
            atlas,
            ..
        } = frame;
        let t = crate::lang::get;
        // `RealmsPreferredRegionSelectionScreen`: the preference rows in the
        // 220-wide list (rows of 16 from y 40), then the MANUAL rows per region;
        // the text sits at (rowLeft + 7, rowTop + 4) with the region's
        // `ServiceQuality` icon 10x8 at rowLeft + 200.
        centered(
            batch,
            atlas,
            &t("mco.configure.world.region_preference.title"),
            cx,
            12.0,
            u32::MAX,
        );
        // The list fills the contents (33..h-33), its first entry at +2.
        let top = 33.0;
        let bottom = h - 33.0;
        crate::ui::list_background(batch, atlas, top, bottom, false);
        crate::ui::tiled_sized(
            batch,
            atlas,
            "gui/header_separator",
            0.0,
            top - 2.0,
            w,
            2.0,
            [32.0, 2.0],
            u32::MAX,
        );
        crate::ui::tiled_sized(
            batch,
            atlas,
            "gui/footer_separator",
            0.0,
            bottom,
            w,
            2.0,
            [32.0, 2.0],
            u32::MAX,
        );
        let rows = region_rows(regions);
        let left = ((w - 220.0) / 2.0).floor();
        let content = rows.len() as f32 * 16.0;
        crate::ui::scrollbar(
            batch,
            atlas,
            left + 220.0 + 8.0,
            top,
            bottom,
            content,
            scroll.amount,
        );
        // `AbstractSelectionList` scissors its items to the list: a row that
        // pokes past either separator stays inside (`extractListItems`).
        let first = batch.vertices.len();
        for (i, (preference, region)) in rows.iter().enumerate() {
            let y = top + 2.0 + i as f32 * 16.0 - scroll.amount;
            if y + 16.0 <= top || y >= bottom {
                continue;
            }
            let picked = selected
                .as_ref()
                .is_some_and(|(p, r)| p == preference && *r == *region);
            let label = preference_label(*preference, region.as_deref());
            if picked {
                // `AbstractSelectionList.extractSelection`: the entry black, its
                // outline white (the list is focused).
                batch.fill(atlas, left, y, 220.0, 16.0, 0xFFFF_FFFF);
                batch.fill(atlas, left + 1.0, y + 1.0, 218.0, 14.0, 0xFF00_0000);
            }
            batch.text(atlas, &label, left + 7.0, y + 4.0, u32::MAX, true);
            // `Entry.extractContent`: the region's `ServiceQuality` icon, 10x8 at
            // rowLeft + 200 (`ping_5` great to `ping_2` poor, `ping_unknown`).
            if let Some(region) = region
                && let Some(quality) = regions
                    .iter()
                    .find(|data| &data.region == region)
                    .map(|data| data.service_quality)
            {
                let icon = match quality {
                    1 => "gui/sprites/icon/ping_5",
                    2 => "gui/sprites/icon/ping_4",
                    3 => "gui/sprites/icon/ping_3",
                    4 => "gui/sprites/icon/ping_2",
                    _ => "gui/sprites/icon/ping_unknown",
                };
                if atlas.sprites.contains_key(icon) {
                    crate::ui::blit_sprite(
                        batch,
                        atlas,
                        icon,
                        left + 200.0,
                        y + 4.0,
                        10.0,
                        8.0,
                        u32::MAX,
                    );
                }
            }
        }
        batch.clip_since(first, left, top, left + 220.0, bottom);
    }

    pub(super) fn click_region_preference(
        &mut self,
        hit: Option<u8>,
        (x, y): (f32, f32),
        (w, h): (f32, f32),
    ) -> Outcome {
        match hit {
            // RealmsPreferredRegionSelectionScreen.onDone / onClose.
            Some(87) => {
                if let SubScreen::RegionPreference {
                    server,
                    settings,
                    selected,
                    detail,
                    tier,
                    ..
                } = &self.subscreen
                    && let Some((preference, region)) = selected
                {
                    let server = server.clone();
                    let mut settings = settings.clone();
                    settings.preference = *preference;
                    settings.region = region.clone();
                    self.back_to_settings(server, settings, detail.clone(), tier.clone());
                }
                Outcome::None
            }
            Some(86) => {
                if let SubScreen::RegionPreference {
                    server,
                    settings,
                    detail,
                    tier,
                    ..
                } = &self.subscreen
                {
                    let server = server.clone();
                    let settings = settings.clone();
                    self.back_to_settings(server, settings, detail.clone(), tier.clone());
                }
                Outcome::None
            }
            None => {
                // `RealmsPreferredRegionSelectionScreen`: a row is the preference (the
                // region rows are MANUAL + that region); a double click plays it down
                // (`Entry.mouseClicked`'s `playDownSound` + `onDone`).
                if let SubScreen::RegionPreference {
                    regions,
                    selected,
                    scroll,
                    ..
                } = &mut self.subscreen
                {
                    let rows = region_rows(regions);
                    // The list is 33..h-33, its first entry at 35.
                    let top = 35.0;
                    let row = ((y - top + scroll.amount) / 16.0).floor() as usize;
                    let mut double = false;
                    let left = ((w - 220.0) / 2.0).floor();
                    if (left..left + 220.0).contains(&x)
                        && (33.0..h - 33.0).contains(&y)
                        && y + scroll.amount >= top
                        && let Some(pick) = rows.get(row)
                    {
                        let now = SystemTime::now();
                        double = matches!(self.last_click, Some((last, at)) if last == row
                                    && now.duration_since(at).is_ok_and(|d| d.as_millis() < 250));
                        self.last_click = Some((row, now));
                        *selected = Some(pick.clone());
                    }
                    if double {
                        return self.click(Some(87), x, y, (w, h));
                    }
                    return Outcome::None;
                }
                Outcome::None
            }
            _ => Outcome::None,
        }
    }
}
