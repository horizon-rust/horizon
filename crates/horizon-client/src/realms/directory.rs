use super::*;

impl Screen {
    pub(super) fn buttons_main(&self, layout: Layout) -> Buttons {
        let Layout { h, cx, .. } = layout;
        let mut buttons = Vec::new();
        let left = cx - (CONTENT_WIDTH / 2.0).floor();
        let t = crate::lang::get;
        self.header_buttons(&mut buttons, cx);

        match self.layout_state() {
            LayoutState::List => {
                let server = self.selected_server();
                let uuid = session().map(|s| s.uuid);
                let owned = server.zip(uuid).is_some_and(|(s, u)| s.owned_by(u));
                // `RealmsServer.shouldPlayButtonBeActive`: unexpired, open, and
                // compatible (or an upgrade, or the player's own Realm).
                let can_play = server.is_some_and(|s| can_play(s, uuid));
                let expired = server.is_some_and(|s| s.expired);
                // `updateLayout`'s footer: the grid centred in 66 puts row 1 at
                // h-55 and row 2 24 lower.
                let row1 = h - 55.0;
                let row2 = h - 31.0;
                buttons.push((
                    left,
                    row1,
                    100.0,
                    t("mco.selectServer.play"),
                    can_play,
                    1,
                    None,
                ));
                // `RealmsMainScreen.updateButtonStates`: a self-owned Realm
                // that is not uninitialized.
                buttons.push((
                    left + 104.0,
                    row1,
                    100.0,
                    t("mco.selectServer.configure"),
                    owned && server.is_some_and(|s| s.state != "UNINITIALIZED"),
                    10,
                    None,
                ));
                buttons.push((
                    left + 208.0,
                    row1,
                    100.0,
                    t("mco.selectServer.expiredRenew"),
                    owned && expired,
                    11,
                    None,
                ));
                buttons.push((
                    left,
                    row2,
                    100.0,
                    t("mco.selectServer.leave"),
                    server.is_some() && uuid.is_some() && !owned && self.leaving.is_none(),
                    12,
                    None,
                ));
                buttons.push((
                    left + 104.0,
                    row2,
                    100.0,
                    self.add_realm_label(),
                    true,
                    13,
                    None,
                ));
                buttons.push((left + 208.0, row2, 100.0, t("gui.back"), true, 2, None));
            }
            LayoutState::NoRealms | LayoutState::Loading => {
                // `updateButtonStates`: Add Realm and Join Realm are off while
                // the list is still LOADING (a failed fetch keeps it loading).
                let add_enabled =
                    !matches!(self.state, FetchState::Loading(_) | FetchState::Error(_));
                if matches!(self.state, FetchState::Error(_)) {
                    buttons.push((
                        cx - 154.0,
                        h - 31.0,
                        100.0,
                        t("mco.errorMessage.retry"),
                        true,
                        17,
                        None,
                    ));
                    buttons.push((
                        cx - 50.0,
                        h - 31.0,
                        100.0,
                        self.add_realm_label(),
                        add_enabled,
                        13,
                        None,
                    ));
                    buttons.push((cx + 54.0, h - 31.0, 100.0, t("gui.back"), true, 2, None));
                } else {
                    buttons.push((
                        cx - 102.0,
                        h - 31.0,
                        100.0,
                        self.add_realm_label(),
                        add_enabled,
                        13,
                        None,
                    ));
                    buttons.push((cx + 2.0, h - 31.0, 100.0, t("gui.back"), true, 2, None));
                }
            }
        }

        buttons
    }

    pub(super) fn click_main(
        &mut self,
        hit: Option<u8>,
        (x, y): (f32, f32),
        (w, h): (f32, f32),
    ) -> Outcome {
        match hit {
            Some(1) => self.play_selected(),
            Some(2) => Outcome::Back,
            Some(10) => {
                if let Some(server) = self.selected_server().cloned() {
                    self.configure_changed = false;
                    self.subscreen = SubScreen::Configure {
                        server,
                        tab: ConfigureTab::Worlds,
                        subscription: None,
                        subscription_job: None,
                        detail: None,
                        detail_job: None,
                        deleting: None,
                        switching_slot: None,
                        member_job: None,
                        settings: None,
                        players_scroll: crate::ui::Scroll::default(),
                        tier: None,
                        tier_job: None,
                        regions: None,
                        regions_job: None,
                        saving: None,
                        error: None,
                        job: None,
                    };
                    self.start_configure_subscription();
                    self.start_configure_detail();
                }
                Outcome::None
            }
            Some(11) => {
                // RealmsMainScreen.onRenew: `ConfirmLinkScreen.confirmLink`.
                if let (Some(server), Some(s)) = (self.selected_server().cloned(), session()) {
                    self.open_link(extend_link(&server, s.uuid, true));
                }
                Outcome::None
            }
            Some(12) => {
                self.leave_clicked(session().map(|s| s.uuid));
                Outcome::None
            }
            Some(13) => {
                self.open_pdp();
                Outcome::None
            }
            Some(17) => {
                self.refresh();
                Outcome::None
            }
            Some(14..=16) => self.click_header(hit),
            None => {
                let footer_h = main_footer_h(self.layout_state());
                let (top, bottom) = (HEADER_HEIGHT, h - footer_h);
                let rx = ((w - ROW_WIDTH) / 2.0).floor();
                if y < top || y > bottom || x < rx || x > rx + ROW_WIDTH {
                    return Outcome::None;
                }
                // `NotificationMessageEntry.mouseClicked`: its dismiss cross, then its open button;
                // a press anywhere on the entry stays there. The entry scrolls with the list.
                let amount = self.main_scroll.amount;
                let notice_height = self.notice_height.get();
                if y < top + 2.0 + notice_height - amount {
                    let [open, dismiss] = self.notice_rects.get();
                    let inside =
                        |r: [f32; 4]| x >= r[0] && x < r[0] + r[2] && y >= r[1] && y < r[1] + r[3];
                    if inside(dismiss) {
                        if let Some(uuid) =
                            self.notice().map(|notification| notification.uuid.clone())
                        {
                            self.dismiss_notification(&uuid);
                        }
                    } else if inside(open)
                        && let Some(url) = self
                            .notice()
                            .and_then(|notification| notification.url.clone())
                    {
                        self.open_link(url);
                    }
                    // `AbstractSelectionList.setSelected(entry)`: the notice entry takes the
                    // selection, so no server is selected and the footer's buttons go grey.
                    self.selected = None;
                    return Outcome::None;
                }
                let row = ((y - top - 2.0 - notice_height - amount) / ROW_HEIGHT).floor();
                let Some(row) = usize::try_from(row as i64)
                    .ok()
                    .filter(|row| *row < self.servers().len())
                else {
                    return Outcome::None;
                };
                let Some(selected) = self.servers().get(row) else {
                    return Outcome::None;
                };
                if selected.state == "UNINITIALIZED" {
                    // `ServerEntry.mouseClicked`: a single click here creates rather than plays.
                    // `RealmsCreateRealmScreen`'s fields start empty (no prefill from the entry).
                    self.subscreen = SubScreen::CreateRealm {
                        name: String::new(),
                        description: String::new(),
                        server: selected.clone(),
                        on_description: false,
                        error: None,
                    };
                    return Outcome::None;
                }
                let can_play = can_play(selected, session().map(|s| s.uuid));
                let now = SystemTime::now();
                let double = matches!(self.last_click, Some((last, at)) if last == row
                    && now.duration_since(at).is_ok_and(|d| d.as_millis() < 250));
                self.selected = Some(row);
                self.last_click = Some((row, now));
                if double && can_play {
                    return self.play_selected();
                }
                Outcome::None
            }
            _ => Outcome::None,
        }
    }

    fn header_buttons(&self, buttons: &mut Buttons, cx: f32) {
        let t = crate::lang::get;
        let left = cx - (CONTENT_WIDTH / 2.0).floor();
        let signed_in = session().is_some();
        // `RealmsHeader.createLayout`: join on the left of the 308 content, the
        // invite and news buttons 4 apart on its right.
        buttons.push((
            left,
            12.0,
            self.join_width.get().max(40.0),
            t("mco.selectServer.joinRealm"),
            signed_in,
            14,
            None,
        ));
        buttons.push((
            left + CONTENT_WIDTH - 20.0 - 20.0 - 4.0,
            12.0,
            20.0,
            String::new(),
            signed_in,
            15,
            Some(("icon/invite", 14.0)),
        ));
        buttons.push((
            left + CONTENT_WIDTH - 20.0,
            12.0,
            20.0,
            String::new(),
            self.news_link.is_some(),
            16,
            Some(("icon/news", 14.0)),
        ));
    }

    fn click_header(&mut self, hit: Option<u8>) -> Outcome {
        match hit {
            Some(14) => {
                self.subscreen = SubScreen::JoinCode {
                    code: String::new(),
                    error: None,
                    job: None,
                };
                Outcome::None
            }
            Some(15) => {
                let job = client().map(|c| spawn(move || c.pending_invites()));
                self.subscreen = SubScreen::PendingInvites {
                    invites: None,
                    job,
                    scroll: crate::ui::Scroll::default(),
                    selected: None,
                };
                Outcome::None
            }
            Some(16) => {
                // `RealmsHeader.openNews`: the link, then the read state saved.
                if let Some(link) = self.news_link.clone() {
                    self.news_unread = false;
                    self.write_news_persistence(self.news_link.as_deref(), false);
                    self.open_link(link);
                }
                Outcome::None
            }
            _ => Outcome::None,
        }
    }

    pub(super) fn draw_main(
        &self,
        batch: &mut HudBatch,
        atlas: &HudAtlas,
        cursor: (f32, f32),
        w: f32,
        h: f32,
        list_focused: bool,
    ) {
        let cx = (w / 2.0).floor();
        let mid = (h / 2.0).floor();
        let t = crate::lang::get;
        // RealmsHeader: the Realms logo, and the join button's width (`text + 16`, at
        // most half of the 308 content the 128-wide logo leaves).
        if atlas.sprites.contains_key("gui/title/realms") {
            batch.sprite_region(
                atlas,
                "gui/title/realms",
                [cx - 64.0, 5.0, 128.0, 34.0],
                128.0,
                64.0,
            );
        } else {
            centered(batch, atlas, &t("mco.title"), cx, 12.0, u32::MAX);
        }
        let join = t("mco.selectServer.joinRealm");
        self.join_width
            .set((HudBatch::text_width(atlas, &join) + 16.0).min(90.0));
        let footer_h = main_footer_h(self.layout_state());
        let (top, bottom) = (HEADER_HEIGHT, h - footer_h);
        // Only the LIST layout has an `ObjectSelectionList`: LOADING and NO_REALMS put a
        // `LoadingDotsWidget` or the empty-state content straight into the contents frame,
        // so no list band or separators.
        if self.layout_state() == LayoutState::List {
            crate::ui::list_background(batch, atlas, top, bottom, false);
            // `AbstractSelectionList.extractListSeparators`: the 2-tall lines over the
            // list's top and bottom edges.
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
        }
        let rx = ((w - ROW_WIDTH) / 2.0).floor();
        let paragraph = |batch: &mut HudBatch, text: &str, color: u32| {
            for (i, line) in wrap_lines(text, atlas, CONTENT_WIDTH).iter().enumerate() {
                centered(batch, atlas, line, cx, mid - 10.0 + i as f32 * 10.0, color);
            }
        };

        match &self.state {
            FetchState::Unauthenticated => {
                paragraph(batch, &t("horizon.realms.not_signed_in"), GREY)
            }
            FetchState::Loading(_) => {
                // `layout.addToContents(new LoadingDotsWidget(...))`: the widget is 28 tall
                // (2 + 9 + 6 + 9 + 2) and sits at the contents' top — `header + 30`, or the
                // space above the footer when the window is shorter. The message is white
                // at +2, the dots grey (-8355712) at +17.
                let y = 74.0_f32.min(h - footer_h - 28.0);
                centered(
                    batch,
                    atlas,
                    &t("mco.selectServer.loading"),
                    cx,
                    y + 2.0,
                    u32::MAX,
                );
                centered(batch, atlas, loading_dots(), cx, y + 17.0, 0xFF80_8080);
            }
            FetchState::Error(e) => paragraph(batch, &e.text(), RED),
            FetchState::Loaded(servers) if servers.is_empty() && self.notice().is_some() => {
                self.draw_notice(batch, atlas, cursor, rx, top, bottom);
            }
            FetchState::Loaded(servers) if servers.is_empty() => {
                self.notice_height.set(0.0);
                // `createNoRealmsContent`: the 130x64 image, 8 of spacing, then a
                // `FocusableTextWidget` padded 4 and wrapping at 308 - 8 = 300. The
                // column sits at the contents' top (74), or above the footer when short.
                let lines = wrap_lines(&t("mco.selectServer.noRealms"), atlas, 300.0);
                let content_h = 64.0 + 8.0 + lines.len() as f32 * 9.0 + 8.0;
                let img_y = 74.0_f32.min(h - footer_h - content_h);
                if atlas.sprites.contains_key("gui/realms/no_realms") {
                    batch.sprite_scaled(
                        atlas,
                        "gui/realms/no_realms",
                        cx - 65.0,
                        img_y,
                        130.0,
                        64.0,
                        u32::MAX,
                    );
                }
                for (i, line) in lines.iter().enumerate() {
                    centered(
                        batch,
                        atlas,
                        line,
                        cx,
                        img_y + 64.0 + 8.0 + 4.0 + i as f32 * 9.0,
                        u32::MAX,
                    );
                }
            }
            FetchState::Loaded(servers) => {
                // `NotificationMessageEntry` sits above the servers; the list scrolls
                // (`ObjectSelectionList`), so both move with the scroll and the rows
                // cull at the edges instead of stopping the list.
                let amount = self.main_scroll.amount;
                let notice = self.draw_notice(batch, atlas, cursor, rx, top - amount, bottom);
                let content = notice + servers.len() as f32 * ROW_HEIGHT;
                // `AbstractSelectionList` scissorses its entries (a half-visible row must
                // not paint over the header or the footer); the scrollbar draws outside.
                let first = batch.vertices.len();
                let mut face_slot = 0usize;
                for (i, server) in servers.iter().enumerate() {
                    let y = top + 2.0 + notice + i as f32 * ROW_HEIGHT - amount;
                    if y + ROW_HEIGHT <= top || y >= bottom {
                        continue;
                    }
                    if self.selected == Some(i) {
                        // `AbstractSelectionList.extractSelection`: the entry's own
                        // 300x36 rectangle in white with the list focused, grey without,
                        // then its black inner fill.
                        batch.fill(
                            atlas,
                            rx,
                            y,
                            ROW_WIDTH,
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
                            ROW_WIDTH - 2.0,
                            ROW_HEIGHT - 2.0,
                            rgba(0, 0, 0, 255),
                        );
                    }
                    if server.state == "UNINITIALIZED" {
                        // `ServerEntry.extractContent`: `getContentX() - 5` is the globe
                        // (contentX is the row's +2), `getContentX() + 40 - 2` the green
                        // "click to start" line instead of the name and owner.
                        crate::ui::blit_sprite(
                            batch,
                            atlas,
                            "gui/sprites/icon/new_realm",
                            rx + 2.0 - 5.0,
                            y + ROW_HEIGHT / 2.0 - 10.0,
                            40.0,
                            20.0,
                            u32::MAX,
                        );
                        batch.text(
                            atlas,
                            &t("mco.selectServer.uninitialized"),
                            rx + 40.0,
                            y + ROW_HEIGHT / 2.0 - 4.0,
                            rgba(127, 255, 127, 255),
                            true,
                        );
                        continue;
                    }
                    // `ServerEntry.extractContent`: the owner's 32px face at the content
                    // origin (`extractPlayerFace`), the lines at +1/+12/+23 of it, the
                    // text 2 right of the face's 36.
                    let face =
                        self.face_sprite(batch, atlas, server.owner_uuid.as_deref(), face_slot);
                    face_slot += 1;
                    batch.sprite_scaled(
                        atlas,
                        face.as_deref().unwrap_or("misc/unknown_server"),
                        rx + 2.0,
                        y + 2.0,
                        32.0,
                        32.0,
                        u32::MAX,
                    );
                    let text_x = rx + 38.0;
                    let first_y = y + 1.0;
                    let minigame_active = server.world_type == "MINIGAME";
                    // `extractFirstLine`: the version right-aligned 20 in from the edge,
                    // grey; the name clamps before it (`extractClampedString`).
                    let version = if minigame_active || server.active_version.is_empty() {
                        None
                    } else {
                        Some(server.active_version.clone())
                    };
                    let version_x = version.as_ref().map(|version| {
                        rx + ROW_WIDTH - HudBatch::text_width(atlas, version) - 20.0
                    });
                    let name_max = version_x.unwrap_or(rx + ROW_WIDTH - 38.0 - 20.0);
                    let name = clamp_text(atlas, &server.name, name_max - text_x);
                    batch.text(atlas, &name, text_x, first_y, u32::MAX, true);
                    if let Some(version) = &version {
                        batch.text(
                            atlas,
                            version,
                            version_x.expect("a version x"),
                            first_y,
                            GREY,
                            true,
                        );
                    }
                    // `extractSecondLine`: a minigame Realm names it — the key's text in
                    // -171 and the name grey — any other world shows its game mode
                    // right-aligned (hardcore in red with its heart) with the description
                    // clamping before it.
                    let second_y = y + 12.0;
                    if minigame_active {
                        let template = t("mco.selectServer.minigameName");
                        let prefix = template.strip_suffix("%s").unwrap_or(&template);
                        // The whole line carries -171 (#FFFF55); the name's grey style
                        // takes over for its span.
                        batch.text(atlas, prefix, text_x, second_y, 0xFF55_FFFF, true);
                        if let Some(minigame) =
                            server.minigame_name.as_deref().filter(|m| !m.is_empty())
                        {
                            let px = text_x + HudBatch::text_width(atlas, prefix);
                            batch.text(atlas, minigame, px, second_y, GREY, true);
                        }
                    } else {
                        let game_mode = if server.game_mode == 0 {
                            Some(t("selectWorld.gameMode.survival"))
                        } else if server.game_mode == 1 {
                            Some(t("selectWorld.gameMode.creative"))
                        } else if server.game_mode == 2 {
                            Some(t("selectWorld.gameMode.adventure"))
                        } else {
                            None
                        };
                        let mode = match game_mode.as_deref() {
                            // `getGameModeComponent`: hardcore's own name in -65536 with
                            // the heart 10 left of it; the others grey.
                            Some(_) if server.is_hardcore => {
                                Some((t("gameMode.hardcore"), 0xFF00_00FF))
                            }
                            Some(mode) => Some((mode.to_owned(), GREY)),
                            None => None,
                        };
                        let mode_x = mode.as_ref().map(|(mode, _)| {
                            rx + ROW_WIDTH - HudBatch::text_width(atlas, mode) - 20.0
                        });
                        if let (Some((mode, color)), Some(mode_x)) = (&mode, mode_x) {
                            batch.text(atlas, mode, mode_x, second_y, *color, true);
                        }
                        if server.is_hardcore
                            && let Some(mode_x) = mode_x
                            && atlas
                                .sprites
                                .contains_key("gui/sprites/hud/heart/hardcore_full")
                        {
                            crate::ui::blit_sprite(
                                batch,
                                atlas,
                                "gui/sprites/hud/heart/hardcore_full",
                                mode_x - 10.0,
                                second_y,
                                8.0,
                                8.0,
                                u32::MAX,
                            );
                        }
                        // `extractClampedString`: the description ends before the mode.
                        let max = mode_x.unwrap_or(rx + ROW_WIDTH - 38.0 - 20.0);
                        let description = clamp_text(atlas, &server.motd, max - text_x);
                        batch.text(atlas, &description, text_x, second_y, GREY, true);
                    }
                    // `extractThirdLine`: other people's Realms name their owner; the
                    // owner's own expired Realm says so in -2142128.
                    let self_owned = session().is_some_and(|me| server.owned_by(me.uuid));
                    let third_y = y + 23.0;
                    if !self_owned {
                        batch.text(
                            atlas,
                            server.owner.as_deref().unwrap_or(""),
                            text_x,
                            third_y,
                            GREY,
                            true,
                        );
                    } else if server.expired {
                        let text = if server.expired_trial {
                            t("mco.selectServer.expiredTrial")
                        } else {
                            t("mco.selectServer.expiredList")
                        };
                        batch.text(atlas, &text, text_x, third_y, 0xFF50_50DF, true);
                    }
                    // `extractStatusLights`: expired, closed, the owner's Realm with under
                    // a week left, or open; their tooltips hang off the light in
                    // [`Screen::draw_tooltip`].
                    let light = if server.expired {
                        Some("gui/sprites/realm_status/expired")
                    } else if server.state == "CLOSED" {
                        Some("gui/sprites/realm_status/closed")
                    } else if self_owned && server.days_left < 7 {
                        Some("gui/sprites/realm_status/expires_soon")
                    } else if server.is_open() {
                        Some("gui/sprites/realm_status/open")
                    } else {
                        None
                    };
                    if let Some(light) = light
                        && atlas.sprites.contains_key(light)
                    {
                        batch.sprite_scaled(
                            atlas,
                            light,
                            rx + ROW_WIDTH - 17.0,
                            y + 2.0,
                            10.0,
                            28.0,
                            u32::MAX,
                        );
                    }
                    // `ServerEntry.extractOnlinePlayers`: up to the row's end, 9x9 faces
                    // 12 apart (`9 * count + 3 * (count - 1)` wide, ending 21 in).
                    if let Some(players) = self.live_players.get(&server.id)
                        && !players.is_empty()
                    {
                        let count = players.len() as f32;
                        let mut px = rx + ROW_WIDTH - 21.0 - (9.0 * count + 3.0 * (count - 1.0));
                        for uuid in players {
                            if let Some(face) =
                                self.face_sprite(batch, atlas, Some(uuid), face_slot)
                            {
                                batch.sprite_scaled(
                                    atlas,
                                    &face,
                                    px,
                                    y + ROW_HEIGHT - 13.0,
                                    9.0,
                                    9.0,
                                    u32::MAX,
                                );
                            }
                            face_slot += 1;
                            px += 12.0;
                        }
                    }
                }
                batch.clip_since(first, 0.0, top, w, bottom);
                // `AbstractSelectionList.getScrollbarPosition`: rowRight + 6 + 2.
                crate::ui::scrollbar(
                    batch,
                    atlas,
                    rx + ROW_WIDTH + 8.0,
                    top,
                    bottom,
                    content,
                    amount,
                );
            }
        }
    }

    pub(super) fn buttons_add_realm(&self, layout: Layout, trial: &bool) -> Buttons {
        let Layout { h, cx, .. } = layout;
        let mut buttons = Vec::new();
        let t = crate::lang::get;
        self.header_buttons(&mut buttons, cx);
        // `RealmsPdpScreen`'s footer: two buttons 8 apart, the buy one carrying the
        // PDP's own title.
        // `RealmsPdpScreen.init`: a trial swaps the buy button for
        // Try for Free (START_REALMS_TRIAL instead of BUY_REALMS).
        let label = if *trial {
            t("mco.pdp.tryForFree")
        } else {
            t("mco.selectServer.purchase")
        };
        buttons.push((cx - 154.0, h - 27.0, 150.0, label, true, 40, None));
        buttons.push((cx + 4.0, h - 27.0, 150.0, t("gui.back"), true, 41, None));

        buttons
    }

    pub(super) fn draw_add_realm(
        &self,
        frame: DrawFrame<'_>,
        scroll: &crate::ui::Scroll,
        content: &std::cell::Cell<f32>,
        row_rects: &std::cell::RefCell<Vec<[f32; 4]>>,
        trial: &bool,
    ) {
        let DrawFrame {
            layout: Layout { w, h, cx },
            batch,
            atlas,
            cursor,
            list_focused,
            ..
        } = frame;
        let t = crate::lang::get;
        // `RealmsPdpScreen`: the Realms header's logo, then the trial header and
        // the three feature rows (an 80x45 picture and 182-wide text), scrolling
        // between the header and the footer.
        if atlas.sprites.contains_key("gui/title/realms") {
            // The header's logo, as `draw_main` draws it.
            batch.sprite_region(
                atlas,
                "gui/title/realms",
                [cx - 64.0, 5.0, 128.0, 34.0],
                128.0,
                64.0,
            );
        } else {
            centered(
                batch,
                atlas,
                &t("mco.selectServer.purchase"),
                cx,
                14.0,
                u32::MAX,
            );
        }
        // The footer is the default 33 tall: the list fills 44..h-33, its first
        // entry at 46 (`AbstractSelectionList.getFirstEntryY`). The band and its
        // two separators are the list's own.
        let (list_top, bottom) = (44.0, h - 33.0);
        let (top, bottom) = (46.0, bottom);
        let rx = ((w - PDP_ROW_WIDTH) / 2.0).floor();
        crate::ui::list_background(batch, atlas, list_top, bottom, false);
        crate::ui::tiled_sized(
            batch,
            atlas,
            "gui/header_separator",
            0.0,
            list_top - 2.0,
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
        // `PdpFeatureEntry.entryHeight`: the picture's 45 or the text, plus 16.
        let mut rows: Vec<(
            Option<&'static str>,
            &'static str,
            usize,
            Vec<String>,
            bool,
            f32,
        )> = Vec::new();
        for (image, title, descriptions) in pdp_entries() {
            // `PdpList.addHeader`: the trial note (`mco.pdp.trial.description`, with
            // its icon) only when the service says a trial is available.
            let descriptions = if title == "mco.pdp.trial.title" && !*trial {
                &[][..]
            } else {
                descriptions
            };
            // The font's lines are 9 apart (`wordWrapHeight`).
            let title_lines = wrap_lines(&t(title), atlas, PDP_TEXT_WIDTH);
            let mut lines = title_lines.clone();
            let mut height = title_lines.len() as f32 * 9.0 + 4.0;
            for description in descriptions {
                lines.push(String::new());
                height += 2.0;
                let wrapped = wrap_lines(&t(description), atlas, PDP_TEXT_WIDTH);
                height += wrapped.len() as f32 * 9.0;
                lines.extend(wrapped);
            }
            let header = image.is_empty();
            let row = if header {
                height + 16.0
            } else {
                height.max(45.0) + 16.0
            };
            let image = (!image.is_empty()).then_some(image);
            rows.push((image, title, title_lines.len(), lines, header, row));
        }
        let total: f32 = rows.iter().map(|row| row.5).sum();
        content.set(total);
        crate::ui::scrollbar(
            batch,
            atlas,
            rx + PDP_ROW_WIDTH + 8.0,
            list_top,
            bottom,
            total,
            scroll.amount,
        );
        // `ObjectSelectionList.extractListItems`: what the list draws is clipped to
        // its rectangle, so text never leaves the border.
        let first = batch.vertices.len();
        let mut y = top - scroll.amount;
        let mut rects: Vec<[f32; 4]> = Vec::new();
        let mut hovered_row = None;
        for (row, (image, title_key, title_lines, lines, header, height)) in rows.iter().enumerate()
        {
            rects.push([rx, y, PDP_ROW_WIDTH, *height]);
            if y + height >= top && y <= bottom {
                let hovered = crate::ui::hovered(cursor, rx, y, PDP_ROW_WIDTH, *height);
                if hovered {
                    hovered_row = Some(row);
                }
                if self.pdp_row == Some(row) {
                    // `AbstractSelectionList.extractSelection`: the row black, its
                    // outline white with the list focused and grey without.
                    batch.fill(
                        atlas,
                        rx,
                        y,
                        PDP_ROW_WIDTH,
                        *height,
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
                        PDP_ROW_WIDTH - 2.0,
                        *height - 2.0,
                        0xFF00_0000,
                    );
                }
                if let Some(image) = image {
                    crate::ui::blit_sprite(
                        batch,
                        atlas,
                        image,
                        // `getContentX() + 4`, `getContentY() + 4` (the entry's
                        // content origin is its own +2).
                        rx + 6.0,
                        y + 6.0,
                        80.0,
                        45.0,
                        u32::MAX,
                    );
                }
                let mut text_y = y + 6.0;
                let mut after_gap = false;
                // `RealmsPdpScreen`'s constants: the trial title carries
                // UNDERLINE, the feature titles BOLD.
                let heading = if *title_key == "mco.pdp.trial.title" {
                    Text::translate(title_key, &[]).underlined()
                } else {
                    Text::translate(title_key, &[]).bold()
                };
                for (line_index, line) in lines.iter().enumerate() {
                    if line.is_empty() {
                        if *header {
                            after_gap = true;
                        }
                        text_y += 2.0;
                        continue;
                    }
                    let x = if *header {
                        cx - (HudBatch::text_width(atlas, line) / 2.0).floor()
                    } else {
                        rx + 102.0
                    };
                    // `PdpHeaderEntry`: the trial subtitle's 8x8
                    // `icon/trial_available` sits left of it.
                    if after_gap && *trial {
                        crate::ui::blit_sprite(
                            batch,
                            atlas,
                            "gui/sprites/icon/trial_available",
                            x - 12.0,
                            text_y + 1.0,
                            8.0,
                            8.0,
                            u32::MAX,
                        );
                    }
                    after_gap = false;
                    if line_index < *title_lines {
                        batch.text_styled(atlas, &heading, x, text_y, u32::MAX, true);
                    } else {
                        batch.text(atlas, line, x, text_y, u32::MAX, true);
                    }
                    text_y += 9.0;
                }
            }
            y += height;
        }
        *row_rects.borrow_mut() = rects;
        // `ObjectSelectionList.updateWidgetNarration`: the list's position, then the
        // hovered row's or the selected one (`narrator.select` of its lines).
        crate::widgets::narratable(|| {
            use crate::widgets::{ListKind, Narratable, Row};
            let narrate = |row: usize| Row::new(row, pdp_row_narration(row, *trial));
            Narratable::list(
                ListKind::Object,
                rows.len(),
                hovered_row.map(narrate),
                self.pdp_row.map(narrate),
                [rx, top, PDP_ROW_WIDTH, bottom - top],
            )
            .focused(list_focused)
            .key(crate::widgets::key_of(&"realms/pdp"))
        });
        batch.clip_since(first, rx, top, rx + PDP_ROW_WIDTH, bottom);
    }

    pub(super) fn click_add_realm(&mut self, hit: Option<u8>, x: f32, y: f32) -> Outcome {
        match hit {
            Some(40) => {
                // RealmsPdpScreen's footer: Try for Free (START_REALMS_TRIAL) when a
                // trial is available, else Buy (BUY_REALMS).
                let on_trial = matches!(&self.subscreen, SubScreen::AddRealm { trial: true, .. });
                self.open_link(if on_trial {
                    "https://aka.ms/startjavarealmstrial".to_owned()
                } else {
                    BUY_REALMS.to_owned()
                });
                Outcome::None
            }
            Some(41) => self.click_back(),
            Some(14..=16) => self.click_header(hit),
            None => {
                // `ObjectSelectionList.mouseClicked`: a product-page row takes the selection (and
                // the focus); its rectangles are the ones the draw wrapped the text into.
                if let SubScreen::AddRealm { rows, .. } = &self.subscreen {
                    let row = rows.borrow().iter().position(|[rx, ry, rw, rh]| {
                        x >= *rx && x < rx + rw && y >= *ry && y < ry + rh
                    });
                    if let Some(row) = row {
                        self.pdp_row = Some(row);
                        self.list_clicked = true;
                        return Outcome::None;
                    }
                }
                Outcome::None
            }
            _ => Outcome::None,
        }
    }
}
