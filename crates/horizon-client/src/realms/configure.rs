use super::*;

pub(super) struct ConfigureControls<'a> {
    pub(super) server: &'a RealmServer,
    pub(super) tab: &'a ConfigureTab,
    pub(super) subscription: &'a Option<Result<Subscription, RealmsError>>,
    pub(super) detail: &'a Option<Result<RealmServer, RealmsError>>,
    pub(super) tier: &'a Option<Result<RealmTierConfiguration, RealmsError>>,
    pub(super) deleting: &'a Option<Job<Result<(), RealmsError>>>,
    pub(super) job: &'a Option<Job<Result<(), RealmsError>>>,
}

pub(super) struct ConfigureContent<'a> {
    pub(super) server: &'a RealmServer,
    pub(super) tab: &'a ConfigureTab,
    pub(super) subscription: &'a Option<Result<Subscription, RealmsError>>,
    pub(super) detail: &'a Option<Result<RealmServer, RealmsError>>,
    pub(super) settings: &'a Option<SettingsDraft>,
    pub(super) tier: &'a Option<Result<RealmTierConfiguration, RealmsError>>,
    pub(super) regions: &'a Option<Result<Vec<RegionDataDto>, RealmsError>>,
    pub(super) saving: &'a Option<Job<Result<(), RealmsError>>>,
    pub(super) deleting: &'a Option<Job<Result<(), RealmsError>>>,
    pub(super) error: &'a Option<String>,
    pub(super) job: &'a Option<Job<Result<(), RealmsError>>>,
}

/// Positions in the clipped Settings column, shared by focus, hit tests and paint.
pub(super) struct SettingsLayout {
    pub(super) left: f32,
    rows: [f32; 6],
    content_h: f32,
    scroll: f32,
    bottom: f32,
}

impl SettingsLayout {
    pub(super) fn new(w: f32, h: f32, tier: bool, offset: f32) -> Self {
        let (mut rows, content_h) = settings_rows(tier);
        let top = settings_column_top(h, content_h);
        let bottom = h - 33.0;
        let scroll = offset.min((content_h - (bottom - TAB_HEIGHT)).max(0.0));
        for row in &mut rows {
            *row = top + *row + SETTINGS_CELL_PADDING - scroll;
        }
        Self {
            left: (w / 2.0).floor() - 106.0,
            rows,
            content_h,
            scroll,
            bottom,
        }
    }

    pub(super) fn widget_y(&self, row: usize) -> f32 {
        self.rows[row] + SETTINGS_LABEL_HEIGHT + SETTINGS_LABEL_SPACING
    }

    pub(super) fn visible(&self, y: f32) -> bool {
        y >= TAB_HEIGHT && y + SETTINGS_WIDGET_HEIGHT <= self.bottom
    }
}

struct WorldSlot {
    slot: i32,
    x: f32,
    y: f32,
    size: f32,
    active: bool,
    empty: bool,
    switchable: bool,
}

fn worlds_origin(w: f32, h: f32) -> (f32, f32) {
    (
        ((w - 278.0) / 2.0).floor(),
        TAB_HEIGHT + ((h - 57.0 - 176.0) / 6.0).trunc(),
    )
}

/// The active slot is 80 wide, the others 50, all bottom-aligned. Slot 4
/// represents the minigame and has no ordinary world options.
fn world_slots<'a>(
    w: f32,
    h: f32,
    server: &'a RealmServer,
    detail: &'a RealmServer,
) -> impl Iterator<Item = WorldSlot> + 'a {
    let (mut x, top) = worlds_origin(w, h);
    let big = if detail.world_type == "MINIGAME" {
        4
    } else {
        detail.active_slot
    };
    (1..=4).map(move |slot| {
        let active = slot == big;
        let size = if active { 80.0 } else { 50.0 };
        let y = if active { top } else { top + 30.0 };
        let empty = if slot == 4 {
            server.minigame_id.is_none_or(|id| id == -1)
        } else {
            detail
                .slots
                .get(&slot)
                .is_none_or(|entry| entry.options.empty)
        };
        let switchable = !active && !(server.expired && empty);
        let frame = WorldSlot {
            slot,
            x,
            y,
            size,
            active,
            empty,
            switchable,
        };
        x += size + 16.0;
        frame
    })
}

impl Screen {
    pub(super) fn buttons_configure(&self, layout: Layout, view: ConfigureControls<'_>) -> Buttons {
        let ConfigureControls {
            server,
            tab,
            subscription,
            detail,
            tier,
            deleting,
            job,
        } = view;
        let Layout { w, h, cx } = layout;
        let mut buttons = Vec::new();
        let t = crate::lang::get;
        // The footer: Play and Back, two 150-wide buttons 8 apart at h - 27.
        buttons.push((
            cx - 154.0,
            h - 27.0,
            150.0,
            t("mco.selectServer.play"),
            can_play(server, session().map(|s| s.uuid)) && job.is_none(),
            64,
            None,
        ));
        buttons.push((cx + 4.0, h - 27.0, 150.0, t("gui.back"), true, 32, None));
        // RealmsSettingsTab: the region preference and the open/close toggle
        // (vanilla keeps the toggle on this tab), at the row tops the tab's
        // padded column gives them. Both live inside the `ScrollableLayout`, whose
        // scissor hides them outside its view; a widget that is only partly in the
        // view is not offered either, since the button list cannot clip a sprite.
        if *tab == ConfigureTab::Settings {
            let layout = SettingsLayout::new(
                w,
                h,
                matches!(tier, Some(Ok(_))),
                self.settings_scroll.amount,
            );
            let row_y = |row: usize| layout.rows[row];
            let visible = |y| layout.visible(y);
            // The region cell's label, its 13-offset line, then the button 9
            // under the line.
            let region_y =
                row_y(4) + SETTINGS_LABEL_HEIGHT + SETTINGS_LABEL_SPACING + SETTINGS_LABEL_HEIGHT;
            if visible(region_y) {
                buttons.push((
                    cx - 106.0,
                    region_y,
                    212.0,
                    t("mco.configure.world.buttons.region_preference"),
                    true,
                    89,
                    None,
                ));
            }
            let toggle = if server.is_open() {
                t("mco.configure.world.buttons.close")
            } else {
                t("mco.configure.world.buttons.open")
            };
            if visible(row_y(5)) {
                buttons.push((cx - 106.0, row_y(5), 212.0, toggle, job.is_none(), 30, None));
            }
        }
        // RealmsSubscriptionTab's own two buttons, where the draw centred the
        // column (Extend, then a 2px spacer over Delete).
        if *tab == ConfigureTab::Subscription && matches!(subscription, Some(Ok(_))) {
            let (extend_y, delete_y) = self.subscription_buttons.get();
            buttons.push((
                cx - 100.0,
                extend_y,
                200.0,
                t("mco.configure.world.subscription.extend"),
                true,
                66,
                None,
            ));
            buttons.push((
                cx - 100.0,
                delete_y,
                200.0,
                t("mco.configure.world.delete.button"),
                server.expired && deleting.is_none(),
                65,
                None,
            ));
        }
        // RealmsWorldsTab: World Options, World Backups and Reset/New World, three
        // 150-wide buttons 8 apart under the slots (`GridLayout.spacing(8)`).
        if *tab == ConfigureTab::Worlds
            && let Some(Ok(detail)) = detail
        {
            let active = detail.slots.get(&detail.active_slot);
            let empty = active.is_none_or(|slot| slot.options.empty);
            let minigame = server.world_type == "MINIGAME";
            let (x0, y0) = worlds_origin(w, h);
            buttons.push((
                x0 + 64.0,
                y0 + 100.0,
                150.0,
                t("mco.configure.world.buttons.options"),
                !server.expired && !minigame,
                94,
                None,
            ));
            // `RealmsWorldsTab`: `backupButton.active = !isMinigame()`.
            buttons.push((
                x0 + 64.0,
                y0 + 128.0,
                150.0,
                t("mco.configure.world.backup"),
                !minigame,
                170,
                None,
            ));
            let reset = if minigame {
                t("mco.configure.world.buttons.switchminigame")
            } else if empty {
                t("mco.configure.world.buttons.newworld")
            } else {
                t("mco.configure.world.buttons.resetworld")
            };
            buttons.push((
                x0 + 64.0,
                y0 + 156.0,
                150.0,
                reset,
                !server.expired,
                90,
                None,
            ));
        }
        if self.players_ready() {
            // `init`'s actions row: Invite Player and the invite codes, two
            // default-width buttons 8 apart, bottom-aligned under the list.
            // The tab's actions row: 8 under the list's `contentHeight - 36`
            // (list bottom h-68), so the buttons sit at h-60.
            buttons.push((
                cx - 154.0,
                h - 60.0,
                150.0,
                t("mco.configure.world.buttons.invite"),
                true,
                67,
                None,
            ));
            buttons.push((
                cx + 4.0,
                h - 60.0,
                150.0,
                t("mco.configure.world.buttons.invite_codes"),
                true,
                68,
                None,
            ));
        }

        buttons
    }

    pub(super) fn draw_configure(&self, frame: DrawFrame<'_>, view: ConfigureContent<'_>) {
        let ConfigureContent {
            server,
            tab,
            subscription,
            detail,
            settings,
            tier,
            regions,
            saving,
            deleting,
            error,
            job,
        } = view;
        let DrawFrame {
            layout: Layout { w, h, cx },
            batch,
            atlas,
            caret,
            focused_at,
            cursor,
            list_focused,
            phases,
        } = frame;
        let t = crate::lang::get;
        // `RealmsConfigureWorldScreen`: the tab bar over `gui/tab_header_background`,
        // the header separators either side of it, and the footer's separator.
        crate::ui::tiled(
            batch,
            atlas,
            "gui/tab_header_background",
            0.0,
            0.0,
            w,
            TAB_HEIGHT,
            16.0,
            u32::MAX,
        );
        phases(crate::screen_draw::RenderPhase::Background, batch);
        let (bar_x, tab_w) = tab_geometry(w);
        let now = crate::hud_overlays::now_ms();
        for (i, which) in ConfigureTab::ALL.iter().enumerate() {
            let x = bar_x + i as f32 * tab_w;
            let selected = which == tab;
            let hover = crate::ui::hovered(cursor, x, 0.0, tab_w, TAB_HEIGHT);
            // Painted by hand: the bumpers look for these.
            crate::widgets::target_as(
                [x, 0.0, tab_w, TAB_HEIGHT],
                crate::widgets::Kind::Tab(selected),
            );
            let sprite = match (selected, hover) {
                (true, true) => "gui/sprites/widget/tab_selected_highlighted",
                (true, false) => "gui/sprites/widget/tab_selected",
                (false, true) => "gui/sprites/widget/tab_highlighted",
                (false, false) => "gui/sprites/widget/tab",
            };
            crate::ui::nine_slice(batch, atlas, sprite, x, 0.0, tab_w, TAB_HEIGHT, u32::MAX);
            if selected {
                crate::ui::menu_background(batch, atlas, x + 2.0, 2.0, tab_w - 4.0, 22.0, false);
                // The underline is the label's width, at most tabWidth - 4,
                // centred in the tab.
                let label_w = HudBatch::text_width(atlas, &t(which.title())).min(tab_w - 4.0);
                batch.fill(
                    atlas,
                    x + ((tab_w - label_w) / 2.0).floor(),
                    22.0,
                    label_w,
                    1.0,
                    u32::MAX,
                );
            }
            crate::ui::menu_tab_label(
                batch,
                atlas,
                &Text::translate(which.title(), &[]),
                (x, 0.0, tab_w, TAB_HEIGHT),
                selected,
                which.enabled(server.expired),
                now,
            );
            // `setTabTooltip(3, mco.configure.world.settings.expired)` is drawn by
            // `draw_tooltip`, after every widget and the scrollbar.
        }
        for (left, width) in [(0.0, bar_x), (bar_x + 4.0 * tab_w, w - bar_x - 4.0 * tab_w)] {
            crate::ui::tiled_sized(
                batch,
                atlas,
                "gui/header_separator",
                left,
                TAB_HEIGHT - 2.0,
                width,
                2.0,
                [32.0, 2.0],
                u32::MAX,
            );
        }
        crate::ui::tiled_sized(
            batch,
            atlas,
            "gui/footer_separator",
            0.0,
            h - 35.0,
            w,
            2.0,
            [32.0, 2.0],
            u32::MAX,
        );
        match tab {
            ConfigureTab::Subscription => match subscription {
                Some(Ok(sub)) => {
                    // `RealmsSubscriptionTab`: one 200-wide column of 9-tall rows,
                    // `rowSpacing(6)` and a 2-tall spacer before each button, in
                    // `GridLayoutTab`'s 1/6 alignment. Row tops: start 0, date 15,
                    // days label 38, days 53, extend 76, delete 110, info 144.
                    let info_lines = wrap_lines(
                        &t("mco.configure.world.subscription.recurring.info"),
                        atlas,
                        192.0,
                    );
                    let info_h = info_lines.len() as f32 * 9.0 + 8.0;
                    let rows_h = 144.0 + info_h;
                    let y0 = settings_column_top(h, rows_h);
                    subscription_label(
                        batch,
                        atlas,
                        cx - 100.0,
                        y0,
                        &t("mco.configure.world.subscription.start"),
                        u32::MAX,
                    );
                    subscription_label(
                        batch,
                        atlas,
                        cx - 100.0,
                        y0 + 15.0,
                        &start_date_text(sub.start_date),
                        GREY,
                    );
                    let days_label = if sub.kind == "RECURRING" {
                        t("mco.configure.world.subscription.recurring.daysleft")
                    } else {
                        t("mco.configure.world.subscription.timeleft")
                    };
                    subscription_label(batch, atlas, cx - 100.0, y0 + 38.0, &days_label, u32::MAX);
                    subscription_label(
                        batch,
                        atlas,
                        cx - 100.0,
                        y0 + 53.0,
                        &days_left_text(sub.days_left, server.expired),
                        GREY,
                    );
                    // `updateData`: the recurring info is plain white, inside its
                    // `FocusableTextWidget` — backgroundFill ALWAYS (black, 4
                    // around the text) with the 1px border it always shows
                    // (grey until focused, which this screen never is). The text
                    // is left-aligned (`setCentered(false)`).
                    let panel = (cx - 100.0, y0 + 144.0, 200.0, info_h);
                    batch.fill(
                        atlas,
                        panel.0 + 1.0,
                        panel.1,
                        panel.2 - 1.0,
                        panel.3,
                        0xFF00_0000,
                    );
                    batch.fill(atlas, panel.0, panel.1, panel.2, 1.0, GREY);
                    batch.fill(atlas, panel.0, panel.1 + panel.3 - 1.0, panel.2, 1.0, GREY);
                    batch.fill(atlas, panel.0, panel.1, 1.0, panel.3, GREY);
                    batch.fill(atlas, panel.0 + panel.2 - 1.0, panel.1, 1.0, panel.3, GREY);
                    for (i, line) in info_lines.iter().enumerate() {
                        subscription_label(
                            batch,
                            atlas,
                            cx - 96.0,
                            y0 + 148.0 + i as f32 * 9.0,
                            line,
                            u32::MAX,
                        );
                    }
                    self.subscription_buttons.set((y0 + 76.0, y0 + 110.0));
                }
                Some(Err(e)) => {
                    for (i, line) in wrap_lines(&e.text(), atlas, w - 40.0).iter().enumerate() {
                        centered(batch, atlas, line, cx, 60.0 + i as f32 * 10.0, RED);
                    }
                }
                None => centered(
                    batch,
                    atlas,
                    &t("mco.configure.world.loading"),
                    cx,
                    60.0,
                    u32::MAX,
                ),
            },
            ConfigureTab::Worlds => match detail {
                Some(Ok(detail)) => {
                    // `RealmsWorldsTab`: four 80/50 square slots 16 apart, the
                    // active one 80 (slot 4 on a minigame Realm), bottom-aligned.
                    for WorldSlot {
                        slot,
                        x,
                        y,
                        size,
                        active,
                        empty,
                        switchable,
                    } in world_slots(w, h, server, detail)
                    {
                        let entry = detail.slots.get(&slot);
                        let hardcore = slot != 4 && entry.is_some_and(|slot| slot.is_hardcore());
                        // `RealmsWorldSlotButton.State`'s picture: the minigame's
                        // image or `isles.png`, the empty frame, the slot's own
                        // template image, or the slot's panorama (the atlas keeps
                        // the four slot pictures at full size).
                        let image = if slot == 4 {
                            server.minigame_image.as_deref()
                        } else {
                            entry.and_then(|entry| {
                                (entry.options.template_id != -1)
                                    .then_some(entry.options.template_image.as_deref())
                                    .flatten()
                            })
                        };
                        let tint = if active { u32::MAX } else { 0xFF8E_8E8E };
                        match slot_picture(slot, empty, image) {
                            SlotPicture::Empty => crate::ui::blit_sprite(
                                batch,
                                atlas,
                                "gui/realms/empty_frame",
                                x + 1.0,
                                y + 1.0,
                                size - 2.0,
                                size - 2.0,
                                tint,
                            ),
                            SlotPicture::Image(encoded) => {
                                let key = format!("slot-{slot}-{}", encoded_key(encoded));
                                let pixels = {
                                    let mut cache = self.template_images.borrow_mut();
                                    cache
                                        .entry(key)
                                        .or_insert_with(|| template_image(encoded))
                                        .clone()
                                };
                                if let Some(sprite) = pixels.as_deref().and_then(|rgba| {
                                    icon_sprite(batch, atlas, slot as usize - 1, rgba)
                                }) {
                                    batch.sprite_scaled(
                                        atlas,
                                        &sprite,
                                        x + 1.0,
                                        y + 1.0,
                                        size - 2.0,
                                        size - 2.0,
                                        tint,
                                    );
                                }
                            }
                            SlotPicture::Preset => batch.picture(
                                atlas,
                                "gui/presets/isles",
                                x + 1.0,
                                y + 1.0,
                                size - 2.0,
                                size - 2.0,
                                tint,
                            ),
                            SlotPicture::Panorama(panorama) => batch.picture(
                                atlas,
                                &format!("gui/title/background/{panorama}"),
                                x + 1.0,
                                y + 1.0,
                                size - 2.0,
                                size - 2.0,
                                tint,
                            ),
                        }
                        // `RealmsWorldSlotButton.extractContents`: a switchable slot
                        // shows the white frame while hovered, the active one its
                        // 0.8 grey, the rest 0.56 grey.

                        let frame = if switchable && crate::ui::hovered(cursor, x, y, size, size) {
                            u32::MAX
                        } else if active {
                            0xFFCC_CCCC
                        } else {
                            0xFF8E_8E8E
                        };
                        crate::ui::blit_sprite(
                            batch,
                            atlas,
                            "gui/sprites/widget/slot_frame",
                            x,
                            y,
                            size,
                            size,
                            frame,
                        );
                        // `RealmsWorldSlotButton.extractContents`: the hardcore
                        // heart 9x8 at x + 3, y + 4.
                        if hardcore
                            && atlas
                                .sprites
                                .contains_key("gui/sprites/hud/heart/hardcore_full")
                        {
                            crate::ui::blit_sprite(
                                batch,
                                atlas,
                                "gui/sprites/hud/heart/hardcore_full",
                                x + 3.0,
                                y + 4.0,
                                9.0,
                                8.0,
                                u32::MAX,
                            );
                        }
                        let name = if slot == 4 {
                            t("mco.worldSlot.minigame")
                        } else {
                            entry
                                .map(|entry| slot_name(&entry.options, slot))
                                .unwrap_or_else(|| t("mco.configure.world.slot.empty"))
                        };
                        // `slotNameWidget.setMaxWidth(width - (active ? 2 : 0))`:
                        // a long name never leaves its frame.
                        let name = clamp_text(atlas, &name, size - if active { 2.0 } else { 0.0 });
                        let tw = HudBatch::text_width(atlas, &name);
                        batch.text(
                            atlas,
                            &name,
                            x + ((size - tw) / 2.0).floor(),
                            y + size - 14.0,
                            u32::MAX,
                            true,
                        );
                        if active
                            && let Some(entry) = entry
                            && !entry.options.version.is_empty()
                        {
                            let version = &entry.options.version;
                            // `RealmsMainScreen.getVersionComponent`: grey when
                            // COMPATIBLE, -2142128 otherwise.
                            let color = if entry.options.compatibility == "COMPATIBLE" {
                                GREY
                            } else {
                                0xFF50_50DF
                            };
                            let vw = HudBatch::text_width(atlas, version);
                            batch.text(
                                atlas,
                                version,
                                x + ((size - vw) / 2.0).floor(),
                                y + size + 2.0,
                                color,
                                true,
                            );
                        }
                    }
                }
                Some(Err(e)) => {
                    for (i, line) in wrap_lines(&e.text(), atlas, w - 40.0).iter().enumerate() {
                        centered(batch, atlas, line, cx, 60.0 + i as f32 * 10.0, RED);
                    }
                }
                None => centered(
                    batch,
                    atlas,
                    &t("mco.configure.world.loading"),
                    cx,
                    60.0,
                    u32::MAX,
                ),
            },
            ConfigureTab::Players if self.players_ready() => {
                self.draw_players(batch, atlas, cursor, (w, h), list_focused);
            }
            ConfigureTab::Players => match detail {
                Some(Err(e)) => {
                    for (i, line) in wrap_lines(&e.text(), atlas, w - 40.0).iter().enumerate() {
                        centered(batch, atlas, line, cx, 60.0 + i as f32 * 10.0, RED);
                    }
                }
                None | Some(Ok(_)) => centered(
                    batch,
                    atlas,
                    &t("mco.configure.world.loading"),
                    cx,
                    60.0,
                    u32::MAX,
                ),
            },
            ConfigureTab::Settings => match settings {
                Some(draft) => {
                    // `RealmsSettingsTab`: its `GridLayout` pads every cell by 8,
                    // so the rows are 49 apart (the region cell 58), and the whole
                    // column is centred at 1/6 of the tab area's leftover height
                    // inside a `ScrollableLayout` that scrolls a short window.
                    let layout = SettingsLayout::new(
                        w,
                        h,
                        matches!(tier, Some(Ok(_))),
                        self.settings_scroll.amount,
                    );
                    let (view_top, view_bottom) = (TAB_HEIGHT, layout.bottom);
                    let (content_h, scroll, left) = (layout.content_h, layout.scroll, layout.left);
                    let label_y = |row: usize| layout.rows[row];
                    let widget_y = |row| layout.widget_y(row);
                    let first = batch.vertices.len();
                    // `isRealmNameValid`: an empty or space-padded name turns the
                    // field red and carries the validation tooltip.
                    let name_ok = realm_name_valid(&draft.name);
                    batch.text(
                        atlas,
                        &t("mco.configure.world.name"),
                        left,
                        label_y(0),
                        GREY,
                        true,
                    );
                    let name_rect = [left, widget_y(0), 212.0, 20.0];
                    let hovered = crate::ui::hovered(
                        cursor,
                        name_rect[0],
                        name_rect[1],
                        name_rect[2],
                        name_rect[3],
                    ) && (view_top..view_bottom).contains(&cursor.1);
                    caret.draw_color_hovered(
                        batch,
                        atlas,
                        (REALMS_SETTINGS_NAME, &draft.name, SETTINGS_FIELD_MAX_UNITS),
                        name_rect,
                        !draft.on_description,
                        focused_at,
                        if name_ok { 0xFFE0_E0E0 } else { 0xFFDF_5050 },
                        hovered,
                    );
                    // The validation tooltip is drawn by `draw_tooltip`, after
                    // every widget and the scrollbar.
                    batch.text(
                        atlas,
                        &t("mco.configure.world.description"),
                        left,
                        label_y(1),
                        GREY,
                        true,
                    );
                    let desc_rect = [left, widget_y(1), 212.0, 20.0];
                    let hovered = crate::ui::hovered(
                        cursor,
                        desc_rect[0],
                        desc_rect[1],
                        desc_rect[2],
                        desc_rect[3],
                    ) && (view_top..view_bottom).contains(&cursor.1);
                    caret.draw_hovered(
                        batch,
                        atlas,
                        (
                            REALMS_SETTINGS_DESC,
                            &draft.description,
                            SETTINGS_FIELD_MAX_UNITS,
                        ),
                        desc_rect,
                        draft.on_description,
                        focused_at,
                        hovered,
                    );
                    if let Some(Ok(config)) = tier.as_ref() {
                        // `createDistanceOption`: a slider over the range, its value
                        // as `options.chunks`, under its caption. The button's
                        // `cachedConstantTooltip` is drawn by `draw_tooltip`, after
                        // the scrollbar and every other widget.
                        for (row, range, picked, label_key) in [
                            (
                                2,
                                config.render_distance.as_ref(),
                                draft.render_distance,
                                "mco.configure.world.renderDistance",
                            ),
                            (
                                3,
                                config.sim_distance.as_ref(),
                                draft.simulation_distance,
                                "mco.configure.world.simulationDistance",
                            ),
                        ] {
                            let Some((range, picked)) = range.zip(picked) else {
                                continue;
                            };
                            let value =
                                (picked - range.min) as f32 / (range.max - range.min) as f32;
                            // `CommonLayouts.labeledElement`: the caption above, the
                            // button showing the value alone (`options.chunks`).
                            batch.text(atlas, &t(label_key), left, label_y(row), GREY, true);
                            let text = crate::lang::tr(
                                "options.chunks",
                                &[&picked as &dyn std::fmt::Display],
                            );
                            let y = widget_y(row);
                            let hover = crate::ui::hovered(cursor, left, y, 212.0, 20.0);
                            crate::ui::slider(
                                batch,
                                atlas,
                                left,
                                y,
                                212.0,
                                &Text::literal(&text),
                                value.clamp(0.0, 1.0),
                                hover,
                                saving.is_none(),
                                false,
                            );
                        }
                    }
                    // `getTranslatableFromPreference`: the chosen region (or the
                    // automatic mode) in grey; a manual choice shows its
                    // `ServiceQuality` icon 10x8 at the line's end (`202` into the
                    // 212-wide cell) and only then.
                    batch.text(
                        atlas,
                        &t("mco.configure.world.region_preference"),
                        left,
                        label_y(4),
                        GREY,
                        true,
                    );
                    let current = preference_label(draft.preference, draft.region.as_deref());
                    let line_y = widget_y(4);
                    batch.text(atlas, &current, left, line_y, GREY, true);
                    if draft.preference == client::MANUAL {
                        let quality = regions
                            .as_ref()
                            .and_then(|answer| answer.as_ref().ok())
                            .and_then(|list| {
                                list.iter().find(|region| {
                                    draft.region.as_deref() == Some(region.region.as_str())
                                })
                            })
                            .map_or(5, |region| region.service_quality);
                        let icon = match quality {
                            1 => "gui/sprites/icon/ping_5",
                            2 => "gui/sprites/icon/ping_4",
                            3 => "gui/sprites/icon/ping_3",
                            4 => "gui/sprites/icon/ping_2",
                            _ => "gui/sprites/icon/ping_unknown",
                        };
                        crate::ui::blit_sprite(
                            batch,
                            atlas,
                            icon,
                            left + 202.0,
                            line_y,
                            10.0,
                            8.0,
                            u32::MAX,
                        );
                    }
                    if saving.is_some() {
                        centered(
                            batch,
                            atlas,
                            &t("mco.configure.world.loading"),
                            cx,
                            view_bottom - 12.0,
                            u32::MAX,
                        );
                    }
                    batch.clip_since(first, 0.0, view_top, w, view_bottom);
                    // `ScrollableLayout`'s scrollbar sits 4 past the 212-wide
                    // content (the container reserves 4 + a 6-wide bar).
                    if content_h > view_bottom - view_top {
                        crate::ui::scrollbar(
                            batch,
                            atlas,
                            left + 224.0,
                            view_top,
                            view_bottom,
                            content_h,
                            scroll,
                        );
                    }
                }
                None => centered(
                    batch,
                    atlas,
                    &t("mco.configure.world.loading"),
                    cx,
                    60.0,
                    u32::MAX,
                ),
            },
        }
        let status = if job.is_some() {
            Some((
                t(if server.is_open() {
                    "mco.configure.world.closing"
                } else {
                    "mco.configure.world.opening"
                }),
                u32::MAX,
            ))
        } else if deleting.is_some() {
            Some((t("mco.configure.world.buttons.delete"), u32::MAX))
        } else {
            error.clone().map(|e| (e, RED))
        };
        if let Some((text, color)) = status {
            for (i, line) in wrap_lines(&text, atlas, w - 40.0).iter().enumerate() {
                centered(batch, atlas, line, cx, h - 60.0 + i as f32 * 10.0, color);
            }
        }
    }

    pub(super) fn click_configure(
        &mut self,
        hit: Option<u8>,
        (x, y): (f32, f32),
        (w, h): (f32, f32),
    ) -> Outcome {
        match hit {
            Some(30) => {
                // `RealmsSettingsTab.closeOpenButton`: a close asks first (`RealmsPopups`
                // custom popup), and both answers save the tab before the request.
                let state = match &self.subscreen {
                    SubScreen::Configure {
                        server,
                        tab: ConfigureTab::Settings,
                        settings: Some(draft),
                        detail,
                        tier,
                        ..
                    } => Some((server.clone(), draft.clone(), detail.clone(), tier.clone())),
                    _ => None,
                };
                let Some((server, settings, detail, tier)) = state else {
                    return Outcome::None;
                };
                if server.is_open() {
                    self.subscreen = SubScreen::Popup(Popup::CloseWorld {
                        server,
                        settings,
                        detail,
                        tier,
                    });
                } else {
                    return self.save_then(AfterSave::Open(server.id));
                }
                Outcome::None
            }
            // RealmsWorldsTab's Backup button: the backup list.
            Some(170) => {
                if let SubScreen::Configure {
                    server,
                    detail: Some(Ok(detail)),
                    ..
                } = &self.subscreen
                    && let Some(client) = client()
                {
                    let (server, slot_id, id) = (detail.clone(), detail.active_slot, server.id);
                    self.subscreen = SubScreen::Backups {
                        server,
                        slot_id,
                        backups: None,
                        list_job: Some(spawn(move || client.backups_for(id))),
                        restore_job: None,
                        download_task: None,
                        selected: None,
                        scroll: crate::ui::Scroll::default(),
                    };
                }
                Outcome::None
            }
            // RealmsWorldsTab's reset/new-world button.
            Some(90) => {
                self.reset_button();
                Outcome::None
            }
            Some(64) => match &self.subscreen {
                // `RealmsConfigureWorldScreen`'s Play: `onClose()` saves the active tab
                // first, then the join starts.
                SubScreen::Configure { server, .. } => {
                    self.save_then(AfterSave::Play(server.clone()))
                }
                _ => Outcome::None,
            },
            // The subscription tab's own buttons: Delete (expired only, after its question)
            // and Extend.
            Some(65) => {
                if let SubScreen::Configure {
                    server, deleting, ..
                } = &self.subscreen
                    && server.expired
                    && deleting.is_none()
                {
                    let server = server.clone();
                    self.subscreen = SubScreen::Popup(Popup::Delete(server));
                }
                Outcome::None
            }
            Some(67) => {
                if self.players_ready()
                    && let SubScreen::Configure {
                        server,
                        detail: Some(Ok(detail)),
                        ..
                    } = &self.subscreen
                {
                    let invite = SubScreen::Invite {
                        server: server.clone(),
                        players: detail.players.clone(),
                        name: String::new(),
                        job: None,
                        error: None,
                    };
                    self.players_parent =
                        Some(Box::new(std::mem::replace(&mut self.subscreen, invite)));
                }
                Outcome::None
            }
            // RealmsSlotOptionsScreen: the active slot's options.
            Some(94) => {
                if let SubScreen::Configure {
                    server,
                    detail: Some(Ok(detail)),
                    ..
                } = &self.subscreen
                    && let Some(slot) = detail.slots.get(&detail.active_slot)
                {
                    let normal = server.world_type == "NORMAL";
                    // `RealmsWorldOptions.getSlotName`: an empty name reads the slot's
                    // default (or empty for an empty slot).
                    let name = if slot.options.slot_name.is_empty() {
                        if slot.options.empty {
                            crate::lang::get("mco.configure.world.slot.empty")
                        } else {
                            crate::lang::tr(
                                "mco.configure.world.slot",
                                &[&slot.slot_id as &dyn std::fmt::Display],
                            )
                        }
                    } else {
                        slot.options.slot_name.clone()
                    };
                    self.subscreen = SubScreen::SlotOptions {
                        server: server.clone(),
                        slot: slot.clone(),
                        name,
                        difficulty: usize::try_from(slot.options.difficulty)
                            .ok()
                            .filter(|d| *d < DIFFICULTIES.len())
                            .unwrap_or(DIFFICULTY_DEFAULT),
                        game_mode: usize::try_from(slot.options.game_mode)
                            .ok()
                            .filter(|m| *m < GAME_MODES.len())
                            .unwrap_or(GAME_MODE_DEFAULT),
                        force_game_mode: normal && slot.options.force_game_mode,
                        spawn_protection: if normal {
                            slot.options.spawn_protection
                        } else {
                            0
                        },
                        job: None,
                        error: None,
                    };
                }
                Outcome::None
            }
            // RealmsSettingsTab.openPreferenceSelector: the region list, then the screen.
            Some(89) => {
                if let SubScreen::Configure {
                    server,
                    settings: Some(draft),
                    regions,
                    detail,
                    tier,
                    ..
                } = &self.subscreen
                {
                    let draft = draft.clone();
                    let server = server.clone();
                    let loaded = matches!(regions, Some(Ok(_)));
                    if loaded {
                        if let SubScreen::Configure {
                            regions: Some(Ok(regions)),
                            ..
                        } = &self.subscreen
                        {
                            let regions = regions.clone();
                            let selected = Some((draft.preference, draft.region.clone()));
                            self.subscreen = SubScreen::RegionPreference {
                                server,
                                settings: draft,
                                regions,
                                selected,
                                scroll: crate::ui::Scroll::default(),
                                detail: detail.clone(),
                                tier: tier.clone(),
                            };
                        }
                    } else if matches!(self.subscreen, SubScreen::Configure { .. }) {
                        // `openPreferenceSelector` while the entry fetch is still running:
                        // the answer opens the list.
                        self.region_screen_requested = true;
                        self.start_configure_regions();
                    }
                }
                Outcome::None
            }
            // RealmsInviteCodesScreen: the Players tab's second button.
            Some(68) => {
                if self.players_ready()
                    && let SubScreen::Configure { server, .. } = &self.subscreen
                {
                    let id = server.id;
                    let codes = SubScreen::InviteCodes {
                        server: server.clone(),
                        codes: None,
                        list_job: client().map(|client| spawn(move || client.invite_codes(id))),
                        job: None,
                        error: None,
                        selected: None,
                    };
                    self.players_parent =
                        Some(Box::new(std::mem::replace(&mut self.subscreen, codes)));
                }
                Outcome::None
            }
            Some(66) => {
                // RealmsSubscriptionTab's extend: `ConfirmLinkScreen.confirmLinkNow`.
                let link = match (&self.subscreen, session()) {
                    (SubScreen::Configure { server, .. }, Some(s)) => {
                        Some(extend_link(server, s.uuid, false))
                    }
                    _ => None,
                };
                if let Some(link) = link {
                    self.open_link(link);
                }
                Outcome::None
            }
            Some(32) => self.click_back(),
            Some(id @ 60..=63) => self.select_configure_tab(usize::from(id - 60)),
            None => {
                if let Some((outcome, action_clicked)) = self.press_players((x, y), (w, h)) {
                    self.list_clicked = action_clicked;
                    return outcome;
                }
                // The tab bar draws its own tabs (`MenuTabBar`), so a click there carries no
                // button id: the tab bar's geometry decides.
                let (bar_x, tab_w) = tab_geometry(w);
                if y < TAB_HEIGHT && x >= bar_x {
                    let index = ((x - bar_x) / tab_w).floor() as usize;
                    return self.select_configure_tab(index);
                }
                // RealmsSettingsTab's two fields: the click moves the caret between them.
                // The two distance sliders: a press on the track starts
                // `AbstractSliderButton`'s drag and snaps the value into the range.
                if let SubScreen::Configure {
                    tab: ConfigureTab::Settings,
                    settings: Some(draft),
                    tier,
                    ..
                } = &mut self.subscreen
                {
                    let layout = SettingsLayout::new(
                        w,
                        h,
                        matches!(tier, Some(Ok(_))),
                        self.settings_scroll.amount,
                    );
                    let (left, content_h) = (layout.left, layout.content_h);
                    // `ScrollableLayout`'s scrollbar (4 past the 212-wide column, 6 wide).
                    if self
                        .settings_scroll
                        .press((x, y), left + 224.0, 24.0, h - 33.0, content_h)
                    {
                        return Outcome::None;
                    }
                    if !(TAB_HEIGHT..layout.bottom).contains(&y) {
                        return Outcome::None;
                    }
                    let widget_y = |row| layout.widget_y(row);
                    if (left..left + 212.0).contains(&x) {
                        if (widget_y(0)..widget_y(0) + 20.0).contains(&y) {
                            draft.on_description = false;
                            return Outcome::None;
                        }
                        if (widget_y(1)..widget_y(1) + 20.0).contains(&y) {
                            draft.on_description = true;
                            return Outcome::None;
                        }
                    }
                    if let Some(Ok(config)) = tier.as_ref() {
                        // `OptionInstance`'s slider: the value snaps into the range.
                        let bands = [
                            (
                                config.render_distance.as_ref(),
                                widget_y(2),
                                &mut draft.render_distance,
                            ),
                            (
                                config.sim_distance.as_ref(),
                                widget_y(3),
                                &mut draft.simulation_distance,
                            ),
                        ];
                        for (which, (range, slider_y, picked)) in bands.into_iter().enumerate() {
                            let (Some(range), Some(picked)) = (range, picked) else {
                                continue;
                            };
                            if (slider_y..slider_y + 20.0).contains(&y)
                                && (left..left + 212.0).contains(&x)
                            {
                                *picked =
                                    range.from_slider(crate::ui::slider_value(left, 212.0, x));
                                self.settings_slider = Some(which);
                                return Outcome::None;
                            }
                        }
                    }
                }
                // RealmsWorldsTab's slot buttons (`createSlotButton`): `getAction` leaves the
                // active slot and, on an expired Realm, an empty one inert.
                let switch = match &self.subscreen {
                    SubScreen::Configure {
                        server,
                        tab: ConfigureTab::Worlds,
                        detail: Some(Ok(detail)),
                        ..
                    } => world_slots(w, h, server, detail)
                        .find(|slot| {
                            slot.switchable
                                && crate::ui::hovered((x, y), slot.x, slot.y, slot.size, slot.size)
                        })
                        .map(|hit| (server.clone(), hit.slot, hit.slot == 4, hit.empty)),
                    _ => None,
                };
                if let Some((server, slot, minigame, empty)) = switch {
                    if minigame {
                        // `RealmsWorldsTab.switchToMinigame`: the minigame template list.
                        let active = server.active_slot;
                        self.open_template_list(server, active, ResetKind::Reset, None, None);
                    } else if empty {
                        // `RealmsWorldsTab.switchToEmptySlot`'s question, then
                        // `RealmsResetWorldScreen.forEmptySlot`.
                        self.subscreen = SubScreen::Popup(Popup::SwitchEmpty { server, slot });
                    } else {
                        // `RealmsWorldsTab.switchToFullSlot`'s question, then the switch.
                        self.subscreen = SubScreen::Popup(Popup::SwitchSlot { server, slot });
                    }
                }
                Outcome::None
            }
            _ => Outcome::None,
        }
    }

    fn select_configure_tab(&mut self, index: usize) -> Outcome {
        let current = match &self.subscreen {
            SubScreen::Configure { tab, .. } => Some(*tab),
            _ => None,
        };
        if let (Some(current), Some(wanted)) = (current, ConfigureTab::ALL.get(index))
            && *wanted != current
            && current == ConfigureTab::Settings
        {
            self.save_settings_tab();
        }
        if let SubScreen::Configure {
            server,
            tab,
            settings,
            tier,
            ..
        } = &mut self.subscreen
            && let Some(wanted) = ConfigureTab::ALL.get(index)
            && wanted.enabled(server.expired)
        {
            // `onSelected` → `updateData`: the tab refills its fields from
            // the Realm each time it is opened, discarding a stale draft.
            if *wanted == ConfigureTab::Settings {
                let mut draft = SettingsDraft::of(server);
                if let Some(Ok(config)) = tier.as_ref() {
                    draft.render_distance = config
                        .render_distance
                        .as_ref()
                        .map(RealmTierRange::current_or_default);
                    draft.simulation_distance = config
                        .sim_distance
                        .as_ref()
                        .map(RealmTierRange::current_or_default);
                }
                *settings = Some(draft);
            }
            *tab = *wanted;
        }
        Outcome::None
    }
}
