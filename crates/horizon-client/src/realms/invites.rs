use super::*;

/// Only complete rows above the two-row footer are drawn and selectable.
fn code_row_y(row: usize, h: f32) -> Option<f32> {
    let y = 35.0 + row as f32 * 28.0;
    (y + 28.0 <= h - 64.0).then_some(y)
}

impl Screen {
    pub(super) fn buttons_invite(
        &self,
        layout: Layout,
        job: &Option<Job<Result<Vec<PlayerInfo>, RealmsError>>>,
    ) -> Buttons {
        let Layout { h, cx, .. } = layout;
        let mut buttons = Vec::new();
        let t = crate::lang::get;
        // `RealmsInviteScreen.init`: the Invite button 8 under the field (104),
        // the 200-wide Back in the 33-tall footer (h - 27).
        buttons.push((
            cx - 100.0,
            104.0,
            200.0,
            t("mco.configure.world.buttons.invite"),
            job.is_none(),
            80,
            None,
        ));
        buttons.push((cx - 100.0, h - 27.0, 200.0, t("gui.back"), true, 81, None));

        buttons
    }

    pub(super) fn draw_invite(
        &self,
        frame: DrawFrame<'_>,
        name: &str,
        job: &Option<Job<Result<Vec<PlayerInfo>, RealmsError>>>,
        error: &Option<String>,
    ) {
        let DrawFrame {
            layout: Layout { cx, .. },
            batch,
            atlas,
            caret,
            focused_at,
            cursor,
            ..
        } = frame;
        let t = crate::lang::get;
        // `RealmsInviteScreen`: the title, the name field and the message below
        // the Invite button.
        centered(
            batch,
            atlas,
            &t("mco.configure.world.buttons.invite"),
            cx,
            12.0,
            u32::MAX,
        );
        // `RealmsInviteScreen.init`: contents at header + 30 = 63, the
        // labeledElement's label there and its 200x20 EditBox 13 below; the
        // Invite button 8 under the field (33 + 8).
        batch.text(
            atlas,
            &t("mco.configure.world.invite.profile.name"),
            cx - 100.0,
            63.0,
            GREY,
            true,
        );
        let rect = [cx - 100.0, 76.0, 200.0, 20.0];
        let hovered = crate::ui::hovered(cursor, rect[0], rect[1], rect[2], rect[3]);
        caret.draw_hovered(
            batch,
            atlas,
            (REALMS_PLAYER_NAME, name, 32),
            rect,
            true,
            focused_at,
            hovered,
        );
        // `showMessage`: the inviting text is grey (-6250336), an error red.
        let status = if job.is_some() {
            Some((t("mco.configure.world.players.inviting"), 0xFFA0_A0A0))
        } else {
            error.clone().map(|e| (e, RED))
        };
        if let Some((text, color)) = status {
            // `inviteButton.getY() + height + 8`: 104 + 20 + 8.
            for (i, line) in wrap_lines(&text, atlas, 200.0).iter().enumerate() {
                centered(batch, atlas, line, cx, 132.0 + i as f32 * 10.0, color);
            }
        }
    }

    pub(super) fn click_invite(&mut self, hit: Option<u8>) -> Outcome {
        match hit {
            // RealmsInviteScreen: Invite (80) and Back (81).
            Some(80) => {
                self.invite_clicked();
                Outcome::None
            }
            Some(81) => {
                self.back_to_players();
                Outcome::None
            }
            _ => Outcome::None,
        }
    }

    pub(super) fn buttons_invite_codes(
        &self,
        layout: Layout,
        codes: &Option<Result<Vec<InviteCode>, RealmsError>>,
        list_job: &Option<Job<Result<Vec<InviteCode>, RealmsError>>>,
        job: &Option<Job<Result<(), RealmsError>>>,
        selected: &Option<usize>,
    ) -> Buttons {
        let Layout { w, h, .. } = layout;
        let mut buttons = Vec::new();
        let t = crate::lang::get;
        // `RealmsInviteCodesScreen`: a footer of two rows, Copy/Delete/Edit 97
        // wide over Create/Back 150 wide, 8 apart (`FOOTER_HEIGHT` 64).
        let fetched = matches!(codes, Some(Ok(_)));
        let count = codes
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .map_or(0, |list| list.len());
        let busy = list_job.is_some() || job.is_some();
        let idle = |enabled: bool| enabled && !busy;
        let row1 = h - 56.0;
        let x0 = ((w - 307.0) / 2.0).floor();
        buttons.push((
            x0,
            row1,
            97.0,
            t("mco.configure.world.invite_codes.copy"),
            idle(selected.is_some()),
            180,
            None,
        ));
        buttons.push((
            x0 + 105.0,
            row1,
            97.0,
            t("mco.configure.world.invite_codes.delete"),
            idle(selected.is_some()),
            181,
            None,
        ));
        buttons.push((
            x0 + 210.0,
            row1,
            97.0,
            t("mco.configure.world.invite_codes.edit"),
            idle(selected.is_some()),
            182,
            None,
        ));
        let x = ((w - 308.0) / 2.0).floor();
        buttons.push((
            x,
            h - 28.0,
            150.0,
            t("mco.configure.world.invite_codes.create"),
            idle(fetched && count < 5),
            160,
            None,
        ));
        // `onClose` only runs while the back button is active; a fetch or a
        // create/delete turns it off (`setControlsActive(false)`).
        buttons.push((x + 158.0, h - 28.0, 150.0, t("gui.back"), !busy, 161, None));

        buttons
    }

    pub(super) fn draw_invite_codes(
        &self,
        frame: DrawFrame<'_>,
        codes: &Option<Result<Vec<InviteCode>, RealmsError>>,
        error: &Option<String>,
        selected: &Option<usize>,
    ) {
        let DrawFrame {
            layout: Layout { w, h, cx },
            batch,
            atlas,
            list_focused,
            ..
        } = frame;
        let t = crate::lang::get;
        // `RealmsInviteCodesScreen`: the count in the title once fetched — the
        // title sits 8 down when the empty list's subtitle joins the header (the
        // header grows by the subtitle and centres the pair) — then a 28-high row
        // per code whose selection is `extractSelection`'s, or the loading dots
        // at the contents' top (63).
        let loaded = matches!(codes, Some(Ok(_)));
        let count = codes
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .map_or(0, |list| list.len());
        let empty = loaded && count == 0;
        let subtitle_lines = if empty {
            let subtitle = crate::lang::tr(
                "mco.configure.world.invite_codes.subtitle",
                &[&5usize as &dyn std::fmt::Display],
            );
            wrap_lines(&subtitle, atlas, 308.0)
        } else {
            Vec::new()
        };
        let header_h = 33.0 + subtitle_lines.len() as f32 * 9.0;
        // `shouldRenderListBackgroundAndSeparators`: only while the list is still
        // null (the loading state); a loaded list draws no band or separators.
        if !loaded {
            crate::ui::list_background(batch, atlas, header_h, h - 64.0, false);
            crate::ui::tiled_sized(
                batch,
                atlas,
                "gui/header_separator",
                0.0,
                header_h - 2.0,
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
                h - 64.0,
                w,
                2.0,
                [32.0, 2.0],
                u32::MAX,
            );
        }
        let title = if loaded {
            crate::lang::tr(
                "mco.configure.world.invite_codes.title",
                &[&count as &dyn std::fmt::Display, &5usize],
            )
        } else {
            t("mco.configure.world.buttons.invite_codes")
        };
        centered(
            batch,
            atlas,
            &title,
            cx,
            if empty { 8.0 } else { 12.0 },
            u32::MAX,
        );
        for (i, line) in subtitle_lines.iter().enumerate() {
            centered(batch, atlas, line, cx, 25.0 + i as f32 * 9.0, GREY);
        }
        let top = header_h;
        let bottom = h - 64.0;
        match codes {
            Some(Ok(list)) => {
                let rx = ((w - 308.0) / 2.0).floor();
                let content = list.len() as f32 * 28.0;
                crate::ui::scrollbar(batch, atlas, rx + 308.0 + 2.0, top, bottom, content, 0.0);
                for (i, code) in list.iter().enumerate() {
                    let Some(y) = code_row_y(i, h) else {
                        break;
                    };
                    if *selected == Some(i) {
                        // `extractSelection`: the whole 308x28 entry, then its
                        // one-pixel black inner fill.
                        batch.fill(
                            atlas,
                            rx,
                            y,
                            308.0,
                            28.0,
                            if list_focused {
                                0xFFFF_FFFF
                            } else {
                                0xFF80_8080
                            },
                        );
                        batch.fill(atlas, rx + 1.0, y + 1.0, 306.0, 26.0, 0xFF00_0000);
                    }
                    // `Entry.extractContent`: the code alone, centred in its row.
                    batch.text(atlas, &code.code, rx + 10.0, y + 10.0, u32::MAX, true);
                }
            }
            Some(Err(e)) => {
                for (i, line) in wrap_lines(&e.text(), atlas, w - 40.0).iter().enumerate() {
                    centered(batch, atlas, line, cx, 63.0 + i as f32 * 10.0, RED);
                }
            }
            // `init`'s LoadingDotsWidget: the message at the contents' top +2 and
            // the grey dots at +17.
            None => {
                centered(
                    batch,
                    atlas,
                    &t("mco.configure.world.invite_codes.loading"),
                    cx,
                    65.0,
                    u32::MAX,
                );
                centered(batch, atlas, loading_dots(), cx, 80.0, 0xFF80_8080);
            }
        }
        if let Some(e) = error {
            for (i, line) in wrap_lines(e, atlas, w - 40.0).iter().enumerate() {
                centered(batch, atlas, line, cx, h - 76.0 + i as f32 * 10.0, RED);
            }
        }
    }

    pub(super) fn click_invite_codes(
        &mut self,
        hit: Option<u8>,
        (x, y): (f32, f32),
        (w, h): (f32, f32),
    ) -> Outcome {
        if matches!(
            self.subscreen,
            SubScreen::InviteCodes {
                list_job: Some(_),
                ..
            } | SubScreen::InviteCodes { job: Some(_), .. }
        ) {
            return Outcome::None;
        }
        match hit {
            // RealmsInviteCodesScreen: Create (160) and Back (161).
            Some(160) => {
                if let SubScreen::InviteCodes { server, job, .. } = &mut self.subscreen
                    && job.is_none()
                    && let Some(client) = client()
                {
                    let id = server.id;
                    *job = Some(spawn_request(move || {
                        client.create_invite_code(id, true, None)
                    }));
                }
                Outcome::None
            }
            Some(161) => {
                self.back_to_players_tab();
                Outcome::None
            }
            // RealmsInviteCodesScreen: Copy, Delete and Edit act on the selected row.
            Some(180) => {
                if let SubScreen::InviteCodes {
                    codes: Some(Ok(list)),
                    selected,
                    ..
                } = &self.subscreen
                    && let Some(code) = selected.and_then(|i| list.get(i))
                {
                    return Outcome::Copy(code.code.clone());
                }
                Outcome::None
            }
            Some(181) => {
                if let SubScreen::InviteCodes {
                    codes: Some(Ok(list)),
                    selected,
                    job,
                    ..
                } = &mut self.subscreen
                    && job.is_none()
                    && let Some(code) = selected.and_then(|i| list.get(i))
                    && let Some(client) = client()
                {
                    let code = code.code.clone();
                    *job = Some(spawn_request(move || client.delete_invite_code(&code)));
                }
                Outcome::None
            }
            Some(182) => {
                if let SubScreen::InviteCodes {
                    codes: Some(Ok(list)),
                    selected,
                    ..
                } = &self.subscreen
                    && let Some(code) = selected.and_then(|i| list.get(i).cloned())
                {
                    let expiration = code
                        .expiration_date
                        .map(closest_expiration)
                        .unwrap_or(EXPIRATIONS.len() - 1);
                    let active = code.enabled;
                    if let SubScreen::InviteCodes { server, .. } = &self.subscreen {
                        let server = server.clone();
                        self.subscreen = SubScreen::EditCode {
                            server,
                            code,
                            active,
                            expiration,
                            job: None,
                            error: None,
                        };
                    }
                }
                Outcome::None
            }
            None => {
                if let SubScreen::InviteCodes {
                    codes: Some(Ok(list)),
                    selected,
                    ..
                } = &mut self.subscreen
                {
                    let left = ((w - 308.0) / 2.0).floor();
                    if (left..left + 308.0).contains(&x) && (35.0..h - 64.0).contains(&y) {
                        let row = ((y - 35.0) / 28.0).floor() as usize;
                        *selected =
                            (row < list.len() && code_row_y(row, h).is_some()).then_some(row);
                    }
                }
                Outcome::None
            }
            _ => Outcome::None,
        }
    }

    pub(super) fn buttons_edit_code(
        &self,
        layout: Layout,
        active: &bool,
        job: &Option<Job<Result<(), RealmsError>>>,
    ) -> Buttons {
        let Layout { h, cx, .. } = layout;
        let mut buttons = Vec::new();
        let t = crate::lang::get;
        let on_off = if *active {
            t("options.on")
        } else {
            t("options.off")
        };
        // `init`'s Active cycle button: the top grid's second column, 8 past the
        // 200-wide code column, vertically centred in its 22-tall row (64).
        buttons.push((
            cx - 154.0 + 200.0 + 8.0,
            64.0,
            100.0,
            format!(
                "{}: {on_off}",
                t("mco.configure.world.invite_codes.edit.active")
            ),
            job.is_none(),
            162,
            None,
        ));
        // The footer's 2x2 grid of 150-wide buttons in the 64-tall footer: rows
        // centred 8 in, Copy,Delete over Done,Back.
        buttons.push((
            cx - 154.0,
            h - 56.0,
            150.0,
            t("mco.configure.world.invite_codes.copy"),
            true,
            163,
            None,
        ));
        buttons.push((
            cx + 4.0,
            h - 56.0,
            150.0,
            t("mco.configure.world.invite_codes.delete"),
            job.is_none(),
            164,
            None,
        ));
        buttons.push((
            cx - 154.0,
            h - 28.0,
            150.0,
            t("gui.done"),
            job.is_none(),
            165,
            None,
        ));
        // `setControlsActive(false)` turns Back off while a request runs.
        buttons.push((
            cx + 4.0,
            h - 28.0,
            150.0,
            t("gui.back"),
            job.is_none(),
            166,
            None,
        ));

        buttons
    }

    pub(super) fn draw_edit_code(
        &self,
        frame: DrawFrame<'_>,
        code: &InviteCode,
        active: &bool,
        expiration: &usize,
        job: &Option<Job<Result<(), RealmsError>>>,
        error: &Option<String>,
    ) {
        let DrawFrame {
            layout: Layout { w, h, cx },
            batch,
            atlas,
            cursor,
            ..
        } = frame;
        let t = crate::lang::get;
        // `RealmsEditInviteCodeScreen`: the band over the default header and the
        // 64-tall footer, then the content stack at 63 — the code, its saved
        // expiration line 4 under it, the Active cycle button a row below that
        // and the 308-wide expiration slider under the top row.
        crate::ui::list_background(batch, atlas, 33.0, h - 64.0, false);
        crate::ui::tiled_sized(
            batch,
            atlas,
            "gui/header_separator",
            0.0,
            31.0,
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
            h - 64.0,
            w,
            2.0,
            [32.0, 2.0],
            u32::MAX,
        );
        centered(
            batch,
            atlas,
            &t("mco.configure.world.invite_codes.edit.title"),
            cx,
            12.0,
            u32::MAX,
        );
        let left = cx - 154.0;
        batch.text(atlas, &code.code, left, 63.0, u32::MAX, true);
        // `getExpiresLabel`: the code's *stored* expiration date (or Never), not
        // the slider's current choice.
        let expires = crate::lang::tr(
            "mco.configure.world.invite_codes.edit.expires",
            &[&match code.expiration_date {
                Some(date) => short_date_text(date),
                None => t("mco.configure.world.invite_codes.expiration.never"),
            } as &dyn std::fmt::Display],
        );
        batch.text(atlas, &expires, left, 76.0, GREY, true);
        // `ExpirationSlider.updateMessage`: `optionNameValue` of its caption and
        // the current choice.
        let value = *expiration as f32 / (EXPIRATIONS.len() - 1) as f32;
        let label = crate::lang::tr(
            "options.generic_value",
            &[
                &t("mco.configure.world.invite_codes.edit.expiration_date")
                    as &dyn std::fmt::Display,
                &t(EXPIRATIONS[*expiration].0) as &dyn std::fmt::Display,
            ],
        );
        crate::ui::slider(
            batch,
            atlas,
            left,
            93.0,
            308.0,
            &Text::literal(&label),
            value,
            crate::ui::hovered(cursor, left, 93.0, 308.0, 20.0),
            *active && job.is_none(),
            false,
        );
        if let Some(e) = error {
            for (i, line) in wrap_lines(e, atlas, w - 40.0).iter().enumerate() {
                centered(batch, atlas, line, cx, 121.0 + i as f32 * 10.0, RED);
            }
        }
    }

    pub(super) fn click_edit_code(&mut self, hit: Option<u8>, x: f32, y: f32, w: f32) -> Outcome {
        if hit != Some(163) && matches!(self.subscreen, SubScreen::EditCode { job: Some(_), .. }) {
            return Outcome::None;
        }
        match hit {
            // RealmsEditInviteCodeScreen: Active (162), Copy (163), Delete (164), Done
            // (165) and Back (166).
            Some(162) => {
                if let SubScreen::EditCode { active, .. } = &mut self.subscreen {
                    *active = !*active;
                }
                Outcome::None
            }
            Some(163) => {
                if let SubScreen::EditCode { code, .. } = &self.subscreen {
                    return Outcome::Copy(code.code.clone());
                }
                Outcome::None
            }
            Some(164) => {
                if let SubScreen::EditCode { job, code, .. } = &mut self.subscreen
                    && job.is_none()
                    && let Some(client) = client()
                {
                    let code = code.code.clone();
                    *job = Some(spawn_request(move || client.delete_invite_code(&code)));
                }
                Outcome::None
            }
            Some(165) => {
                // `onSave`: unchanged values just close; a changed expiration is resolved
                // against the current date, while an unchanged one keeps the stored date.
                let unchanged = match &self.subscreen {
                    SubScreen::EditCode {
                        code,
                        active,
                        expiration,
                        ..
                    } => {
                        *active == code.enabled
                            && *expiration
                                == code
                                    .expiration_date
                                    .map(closest_expiration)
                                    .unwrap_or(EXPIRATIONS.len() - 1)
                    }
                    _ => false,
                };
                if unchanged {
                    self.back_to_codes();
                    return Outcome::None;
                }
                if let SubScreen::EditCode {
                    server,
                    code,
                    active,
                    expiration,
                    job,
                    ..
                } = &mut self.subscreen
                    && job.is_none()
                    && let Some(client) = client()
                {
                    let (id, code_text) = (server.id, code.code.clone());
                    let (enabled, index, stored) = (*active, *expiration, code.expiration_date);
                    let changed = index
                        != stored
                            .map(closest_expiration)
                            .unwrap_or(EXPIRATIONS.len() - 1);
                    *job = Some(spawn_request(move || {
                        // `resolveExpirationDate`: a changed choice becomes now + its
                        // duration (epoch millis, `Instant.toEpochMilli`); otherwise the
                        // code keeps the date it had.
                        let expiration = if changed {
                            EXPIRATIONS[index.min(EXPIRATIONS.len() - 1)]
                                .1
                                .map(|seconds| {
                                    use std::time::{SystemTime, UNIX_EPOCH};
                                    let now = SystemTime::now()
                                        .duration_since(UNIX_EPOCH)
                                        .map(|d| d.as_millis() as i64)
                                        .unwrap_or(0);
                                    now + seconds * 1000
                                })
                        } else {
                            stored
                        };
                        client.update_invite_code(id, &code_text, enabled, expiration)
                    }));
                }
                Outcome::None
            }
            Some(166) => {
                // `RealmsEditInviteCodeScreen.onClose`: `parentScreen` is the codes list.
                self.back_to_codes();
                Outcome::None
            }
            None => {
                if let SubScreen::EditCode {
                    active,
                    expiration,
                    job,
                    ..
                } = &mut self.subscreen
                    && *active
                    && job.is_none()
                {
                    let left = (w / 2.0).floor() - 154.0;
                    if (93.0..113.0).contains(&y) && (left..left + 308.0).contains(&x) {
                        let value = crate::ui::slider_value(left, 308.0, x);
                        *expiration = (value * (EXPIRATIONS.len() - 1) as f32).round() as usize;
                        self.other_slider = Some(2);
                        return Outcome::None;
                    }
                }
                Outcome::None
            }
            _ => Outcome::None,
        }
    }
}
