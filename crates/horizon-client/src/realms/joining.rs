use super::*;

const FIRST_INVITE: u8 = 100;

pub(super) fn join_top(h: f32) -> f32 {
    (h - 94.0).min(63.0)
}

impl Screen {
    pub(super) fn buttons_join_code(
        &self,
        layout: Layout,
        code: &str,
        job: &Option<Job<Result<(), RealmsError>>>,
    ) -> Buttons {
        let Layout { h, cx, .. } = layout;
        let mut buttons = Vec::new();
        let t = crate::lang::get;
        // `RealmsJoinRealmWithCodeScreen.init`: the Join Realm button at
        // contentY + 41, then the footer's 200-wide Back.
        let content_y = join_top(h);
        buttons.push((
            cx - 100.0,
            content_y + 41.0,
            200.0,
            t("mco.selectServer.joinCode.select"),
            !code.trim().is_empty() && job.is_none(),
            20,
            None,
        ));
        // The footer is the default 33 tall: the 20-tall button centres 6 into it.
        buttons.push((cx - 100.0, h - 27.0, 200.0, t("gui.back"), true, 21, None));

        buttons
    }

    pub(super) fn draw_join_code(
        &self,
        frame: DrawFrame<'_>,
        code: &str,
        error: &Option<String>,
        job: &Option<Job<Result<(), RealmsError>>>,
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
        // `AbstractRealmsCodeScreen`: the band over the default 33-tall header
        // and footer, with their separators. `RealmsJoinRealmWithCodeScreen`:
        // header title, the gray "Join Code" label, a 200-wide field, then the
        // Join Realm button 8 below it.
        crate::ui::list_background(batch, atlas, 33.0, h - 33.0, false);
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
            h - 33.0,
            w,
            2.0,
            [32.0, 2.0],
            u32::MAX,
        );
        centered(
            batch,
            atlas,
            &t("mco.selectServer.joinCode.title"),
            cx,
            12.0,
            u32::MAX,
        );
        let content_y = join_top(h);
        batch.text(
            atlas,
            &t("mco.selectServer.joinCode"),
            cx - 100.0,
            content_y,
            GREY,
            true,
        );
        let rect = [cx - 100.0, content_y + 13.0, 200.0, 20.0];
        let hovered = crate::ui::hovered(cursor, rect[0], rect[1], rect[2], rect[3]);
        caret.draw_hovered(
            batch,
            atlas,
            (REALMS_INVITE_CODE, code, 32),
            rect,
            true,
            focused_at,
            hovered,
        );
        // `EditBox.setHint` draws only while the box is not focused; this screen
        // focuses the box on open, so the hint never shows.
        if job.is_some() {
            centered(
                batch,
                atlas,
                &t("mco.selectServer.joinCode.validating"),
                cx,
                content_y + 69.0,
                u32::MAX,
            );
        } else if let Some(err) = error {
            centered(batch, atlas, err, cx, content_y + 69.0, RED);
        }
    }

    pub(super) fn click_join_code(&mut self, hit: Option<u8>) -> Outcome {
        match hit {
            Some(20) => {
                if let SubScreen::JoinCode { code, error, job } = &mut self.subscreen
                    && job.is_none()
                    && !code.trim().is_empty()
                {
                    match client() {
                        Some(client) => {
                            let code = code.trim().to_owned();
                            *error = None;
                            *job = Some(spawn(move || client.redeem_invite_code(&code)));
                        }
                        None => *error = Some(crate::lang::get("horizon.realms.not_signed_in")),
                    }
                }
                Outcome::None
            }
            Some(21) => self.click_back(),
            _ => Outcome::None,
        }
    }

    pub(super) fn buttons_pending_invites(
        &self,
        layout: Layout,
        invites: &Option<Result<Vec<PendingInviteDto>, RealmsError>>,
        job: &Option<Job<Result<Vec<PendingInviteDto>, RealmsError>>>,
        scroll: &crate::ui::Scroll,
    ) -> Buttons {
        let Layout { w, h, cx } = layout;
        let mut buttons = Vec::new();
        let t = crate::lang::get;
        // The footer is the default 33 tall: Done centres 6 into it.
        buttons.push((cx - 100.0, h - 27.0, 200.0, t("gui.done"), true, 22, None));
        if let Some(Ok(list)) = invites {
            let rx = ((w - 280.0) / 2.0).floor();
            let (top, bottom) = (33.0, h - 33.0);
            for (i, _) in list.iter().enumerate() {
                let row_y = top + 2.0 + i as f32 * ROW_HEIGHT - scroll.amount;
                if row_y + ROW_HEIGHT <= top || row_y >= bottom {
                    continue;
                }
                let Some(id) = row_button(FIRST_INVITE, i) else {
                    continue;
                };
                // `Entry`'s SpriteIconButtons: 21 square, the accept one 58 from
                // the row's content end and the reject 29 behind it, an 18 sprite
                // inside.
                buttons.push((
                    rx + 220.0,
                    row_y + 8.0,
                    21.0,
                    String::new(),
                    job.is_none(),
                    id,
                    Some(("pending_invite/accept", 18.0)),
                ));
                buttons.push((
                    rx + 249.0,
                    row_y + 8.0,
                    21.0,
                    String::new(),
                    job.is_none(),
                    id + 1,
                    Some(("pending_invite/reject", 18.0)),
                ));
            }
        }

        buttons
    }

    pub(super) fn draw_pending_invites(
        &self,
        frame: DrawFrame<'_>,
        invites: &Option<Result<Vec<PendingInviteDto>, RealmsError>>,
        scroll: &crate::ui::Scroll,
        selected_row: &Option<usize>,
    ) {
        let DrawFrame {
            layout: Layout { w, h, cx },
            batch,
            atlas,
            list_focused,
            ..
        } = frame;
        let mid = (h / 2.0).floor();
        let t = crate::lang::get;
        // `HeaderAndFooterLayout.addTitleHeader`: the title centred in the 33-tall
        // header, (33 - 9) / 2 = 12.
        centered(batch, atlas, &t("mco.invites.title"), cx, 12.0, u32::MAX);
        // `PendingInvitationSelectionList` fills the contents: y 33 to h - 33,
        // its first entry at +2.
        let (top, bottom) = (33.0, h - 33.0);
        crate::ui::list_background(batch, atlas, top, bottom, false);
        // `AbstractSelectionList.extractListSeparators`.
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
        match invites {
            None => {}
            // `extractRenderState`: once the answer is done, an empty list — a
            // failed fetch included — shows the no-pending text.
            Some(Err(_)) => {
                centered(
                    batch,
                    atlas,
                    &t("mco.invites.nopending"),
                    cx,
                    mid - 20.0,
                    u32::MAX,
                );
            }
            Some(Ok(list)) if list.is_empty() => {
                centered(
                    batch,
                    atlas,
                    &t("mco.invites.nopending"),
                    cx,
                    mid - 20.0,
                    u32::MAX,
                );
            }
            Some(Ok(list)) => {
                // `PendingInvitationSelectionList`: 280-wide rows of 36.
                let rx = ((w - 280.0) / 2.0).floor();
                let content = list.len() as f32 * ROW_HEIGHT;
                let first = batch.vertices.len();
                // `StringWidget.setMaxWidth(maxTextWidth)`: 280 - 32 - 32 - 42.
                let max_text = 174.0;
                for (i, invite) in list.iter().enumerate() {
                    let y = top + 2.0 + i as f32 * ROW_HEIGHT - scroll.amount;
                    if y + ROW_HEIGHT <= top || y >= bottom {
                        continue;
                    }
                    if *selected_row == Some(i) {
                        // `AbstractSelectionList.extractSelection`: the entry's
                        // 280x36 rect, white while the list is focused.
                        batch.fill(
                            atlas,
                            rx,
                            y,
                            280.0,
                            ROW_HEIGHT,
                            if list_focused {
                                0xFFFF_FFFF
                            } else {
                                0xFF80_8080
                            },
                        );
                        batch.fill(
                            atlas,
                            rx + 1.0,
                            y + 1.0,
                            278.0,
                            ROW_HEIGHT - 2.0,
                            0xFF00_0000,
                        );
                    }
                    // `Entry.extractContent`: the owner's 32px face at the content
                    // origin (`extractPlayerFace`), the text 40 in, at +3, +14
                    // and +26.
                    let face =
                        self.face_sprite(batch, atlas, invite.world_owner_uuid.as_deref(), i);
                    batch.sprite_scaled(
                        atlas,
                        face.as_deref().unwrap_or("misc/unknown_server"),
                        rx + 2.0,
                        y + 2.0,
                        32.0,
                        32.0,
                        u32::MAX,
                    );
                    batch.text(
                        atlas,
                        &clamp_text(atlas, &invite.world_name, max_text),
                        rx + 40.0,
                        y + 3.0,
                        u32::MAX,
                        true,
                    );
                    batch.text(
                        atlas,
                        &clamp_text(atlas, &invite.world_owner_name, max_text),
                        rx + 40.0,
                        y + 14.0,
                        GREY,
                        true,
                    );
                    // `RealmsUtil.convertToAgePresentationFromInstant`.
                    let diff = crate::hud_overlays::now_ms() - invite.date;
                    let age = if diff < 0 {
                        t("mco.time.now")
                    } else {
                        let seconds = diff / 1000;
                        let key = if seconds < 60 {
                            ("mco.time.secondsAgo", seconds)
                        } else if seconds < 3600 {
                            ("mco.time.minutesAgo", seconds / 60)
                        } else if seconds < 86400 {
                            ("mco.time.hoursAgo", seconds / 3600)
                        } else {
                            ("mco.time.daysAgo", seconds / 86400)
                        };
                        crate::lang::tr(key.0, &[&key.1 as &dyn std::fmt::Display])
                    };
                    batch.text(
                        atlas,
                        &clamp_text(atlas, &age, max_text),
                        rx + 40.0,
                        y + 26.0,
                        GREY,
                        true,
                    );
                }
                batch.clip_since(first, 0.0, top, w, bottom);
                crate::ui::scrollbar(
                    batch,
                    atlas,
                    rx + 280.0 + 8.0,
                    top,
                    bottom,
                    content,
                    scroll.amount,
                );
            }
        }
    }

    pub(super) fn click_pending_invites(
        &mut self,
        hit: Option<u8>,
        (x, y): (f32, f32),
        (w, h): (f32, f32),
    ) -> Outcome {
        match hit {
            Some(22) => self.click_back(),
            Some(id @ FIRST_INVITE..=u8::MAX) => {
                let offset = id - FIRST_INVITE;
                if let SubScreen::PendingInvites {
                    invites: Some(Ok(list)),
                    job,
                    ..
                } = &mut self.subscreen
                    && job.is_none()
                    && let Some(invite) = list.get(usize::from(offset / 2))
                    && let Some(client) = client()
                {
                    let id = invite.invitation_id.clone();
                    let accept = offset % 2 == 0;
                    *job = Some(spawn(move || {
                        let done = if accept {
                            client.accept_invite(&id)
                        } else {
                            client.reject_invite(&id)
                        };
                        done.and_then(|()| client.pending_invites())
                    }));
                }
                Outcome::None
            }
            None => {
                // `RealmsPendingInvitesScreen`'s list: a press takes the row's selection
                // (`ContainerObjectSelectionList.mouseClicked`); the accept/reject buttons are
                // hit-tested before this.
                if let SubScreen::PendingInvites {
                    invites: Some(Ok(list)),
                    scroll,
                    selected,
                    ..
                } = &mut self.subscreen
                {
                    let (top, bottom) = (33.0, h - 33.0);
                    let rx = ((w - 280.0) / 2.0).floor();
                    if x >= rx && x < rx + 280.0 && y >= top && y < bottom {
                        let row = ((y - top - 2.0 + scroll.amount) / ROW_HEIGHT).floor();
                        if row >= 0.0 {
                            let row = row as usize;
                            if row < list.len() {
                                *selected = Some(row);
                            }
                        }
                    }
                }
                Outcome::None
            }
            _ => Outcome::None,
        }
    }

    pub(super) fn buttons_terms(&self, layout: Layout) -> Buttons {
        let Layout { w, .. } = layout;
        let mut buttons = Vec::new();
        let t = crate::lang::get;
        // `RealmsTermsScreen.init`: (width / 4 - 2)-wide Agree and Disagree at
        // (width / 4, row(12)) and (width / 2 + 4, row(12)).
        let column = (w / 4.0).floor() - 2.0;
        buttons.push((
            (w / 4.0).floor(),
            196.0,
            column,
            t("mco.terms.buttons.agree"),
            true,
            23,
            None,
        ));
        buttons.push((
            (w / 2.0).floor() + 4.0,
            196.0,
            column,
            t("mco.terms.buttons.disagree"),
            true,
            24,
            None,
        ));

        buttons
    }

    pub(super) fn draw_terms(&self, frame: DrawFrame<'_>) {
        let DrawFrame {
            layout: Layout { cx, .. },
            batch,
            atlas,
            cursor,
            ..
        } = frame;
        let t = crate::lang::get;
        // `RealmsTermsScreen.extractRenderState`: the title at 17, the page's
        // first sentence at (width/2 - 120, row(5)), the underlined link after it.
        centered(batch, atlas, &t("mco.terms.title"), cx, 17.0, u32::MAX);
        let y = 105.0;
        let x = cx - 120.0;
        let first = t("mco.terms.sentence.1");
        batch.text(atlas, &first, x, y, u32::MAX, true);
        let first_width = HudBatch::text_width(atlas, &first);
        // `TERMS_LINK_TEXT`: a space, then the underlined second sentence.
        let link = format!(" {}", t("mco.terms.sentence.2"));
        let link_x = x + first_width;
        let x1 = cx - 121.0 + first_width;
        let x2 = x1 + HudBatch::text_width(atlas, &link) + 1.0;
        self.terms_link.set([x1, y, x2, y + 10.0]);
        let (mx, my) = cursor;
        let on_link = x1 <= mx && mx <= x2 && y <= my && my <= y + 10.0;
        let color = if on_link { 0xFF6C_71C4 } else { 0xFF33_66BB };
        batch.text_styled(
            atlas,
            &Text::literal(link).underlined(),
            link_x,
            y,
            color,
            true,
        );
    }

    pub(super) fn click_terms(&mut self, hit: Option<u8>, x: f32, y: f32) -> Outcome {
        match hit {
            // `RealmsTermsScreen.init`: Agree posts the terms, then the join runs again.
            Some(23) => {
                if let SubScreen::Terms { agree, .. } = &mut self.subscreen
                    && agree.is_none()
                    && let Some(client) = client()
                {
                    *agree = Some(spawn(move || client.agree_to_tos()));
                }
                Outcome::None
            }
            Some(24) => self.click_back(),
            None => {
                // `RealmsTermsScreen.mouseClicked`: a click on the underlined link opens
                // `CommonLinks.REALMS_TERMS` (the draw recorded the text's box).
                let [x1, y1, x2, y2] = self.terms_link.get();
                if x1 <= x && x <= x2 && y1 <= y && y <= y2 {
                    return Outcome::OpenUri(REALMS_TERMS_URL.to_owned());
                }
                Outcome::None
            }
            _ => Outcome::None,
        }
    }

    pub(super) fn buttons_error(&self, layout: Layout) -> Buttons {
        let Layout { h, cx, .. } = layout;
        let mut buttons = Vec::new();
        let t = crate::lang::get;
        // `RealmsGenericErrorScreen.init`: OK, 200 wide at h - 52.
        buttons.push((cx - 100.0, h - 52.0, 200.0, t("gui.ok"), true, 91, None));

        buttons
    }

    pub(super) fn draw_error(&self, frame: DrawFrame<'_>, title: &str, detail: &str) {
        let DrawFrame {
            layout: Layout { w, cx, .. },
            batch,
            atlas,
            ..
        } = frame;
        // `RealmsGenericErrorScreen`: the title at 80, the detail from 100 in the
        // -2142128 red, wrapped at 3/4 of the screen, 9 apart.
        centered(batch, atlas, title, cx, 80.0, u32::MAX);
        for (i, line) in wrap_lines(detail, atlas, w * 3.0 / 4.0).iter().enumerate() {
            centered(batch, atlas, line, cx, 100.0 + i as f32 * 9.0, 0xFF50_50DF);
        }
    }
}
