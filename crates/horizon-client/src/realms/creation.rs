use super::*;

pub(super) struct TemplateListContent<'a> {
    pub(super) group: &'a Option<TemplateGroup>,
    pub(super) templates: &'a [WorldTemplate],
    pub(super) selected: &'a Option<usize>,
    pub(super) scroll: &'a crate::ui::Scroll,
    pub(super) job: &'a Option<TemplatePages>,
    pub(super) icons: &'a std::cell::RefCell<Vec<(usize, [f32; 4], bool)>>,
    pub(super) error: &'a Option<String>,
}

pub(super) fn create_top(h: f32) -> f32 {
    (h - 107.0).min(63.0)
}

impl Screen {
    pub(super) fn buttons_create_realm(&self, layout: Layout, name: &str) -> Buttons {
        let Layout { w, h, .. } = layout;
        let mut buttons = Vec::new();
        let t = crate::lang::get;
        // `RealmsCreateRealmScreen.init`: Continue stays inactive while the name is
        // blank; two default 150-wide buttons 8 apart in the 33-tall footer.
        let x = (w - 308.0) / 2.0;
        buttons.push((
            x,
            h - 27.0,
            150.0,
            t("gui.continue"),
            !name.trim().is_empty(),
            42,
            None,
        ));
        buttons.push((x + 158.0, h - 27.0, 150.0, t("gui.back"), true, 43, None));

        buttons
    }

    pub(super) fn draw_create_realm(
        &self,
        frame: DrawFrame<'_>,
        name: &str,
        description: &str,
        on_description: &bool,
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
        // `RealmsCreateRealmScreen`: the title, then the name and description
        // fields under their labels (210 wide, as `CommonLayouts.labeledElement`).
        centered(
            batch,
            atlas,
            &t("mco.selectServer.create"),
            cx,
            12.0,
            u32::MAX,
        );
        // `HeaderAndFooterLayout`: the two 33-tall labeledElements with 8 of
        // spacing make 74, so content y = min(33 + 30, H - 33 - 74).
        let content_y = create_top(h);
        let left = cx - 105.0;
        // `CommonLayouts.labeledElement`'s StringWidget keeps the default white.
        batch.text(
            atlas,
            &t("mco.configure.world.name"),
            left,
            content_y,
            u32::MAX,
            true,
        );
        let rect = [left, content_y + 13.0, 210.0, 20.0];
        let hovered = crate::ui::hovered(cursor, rect[0], rect[1], rect[2], rect[3]);
        caret.draw_hovered(
            batch,
            atlas,
            (REALMS_CREATE_NAME, name, 32),
            rect,
            !*on_description,
            focused_at,
            hovered,
        );
        batch.text(
            atlas,
            &t("mco.configure.world.description"),
            left,
            content_y + 41.0,
            u32::MAX,
            true,
        );
        let rect = [left, content_y + 54.0, 210.0, 20.0];
        let hovered = crate::ui::hovered(cursor, rect[0], rect[1], rect[2], rect[3]);
        caret.draw_hovered(
            batch,
            atlas,
            (REALMS_CREATE_DESC, description, 32),
            rect,
            *on_description,
            focused_at,
            hovered,
        );
        if let Some(e) = error {
            for (i, line) in wrap_lines(e, atlas, w - 40.0).iter().enumerate() {
                centered(batch, atlas, line, cx, h - 56.0 + i as f32 * 10.0, RED);
            }
        }
    }

    pub(super) fn click_create_realm(
        &mut self,
        hit: Option<u8>,
        (x, y): (f32, f32),
        (w, h): (f32, f32),
    ) -> Outcome {
        match hit {
            // `RealmsCreateRealmScreen`: Continue goes to the reset screen, whose tasks
            // create the Realm (`showResetWorldScreen`); Back returns to the list.
            Some(42) => {
                if let SubScreen::CreateRealm {
                    server,
                    name,
                    description,
                    ..
                } = &self.subscreen
                    && !name.trim().is_empty()
                {
                    let (server, name, description) = (
                        server.clone(),
                        name.trim().to_owned(),
                        description.trim().to_owned(),
                    );
                    let slot = server.active_slot;
                    let job = client().map(|client| {
                        spawn(move || {
                            [
                                client.fetch_world_templates(1, 10, "NORMAL"),
                                client.fetch_world_templates(1, 10, "ADVENTUREMAP"),
                                client.fetch_world_templates(1, 10, "EXPERIENCE"),
                                client.fetch_world_templates(1, 10, "INSPIRATION"),
                            ]
                        })
                    });
                    self.subscreen = SubScreen::ResetWorld {
                        server,
                        slot,
                        kind: ResetKind::NewRealm,
                        creation: Some((name, description)),
                        templates: None,
                        job,
                        reset: None,
                        error: None,
                    };
                }
                Outcome::None
            }
            Some(43) => {
                self.subscreen = SubScreen::Main;
                Outcome::None
            }
            None => {
                // RealmsCreateRealmScreen's two fields: the click moves the caret.
                if let SubScreen::CreateRealm { on_description, .. } = &mut self.subscreen {
                    let left = (w / 2.0).floor() - 105.0;
                    let content_y = create_top(h);
                    if (left..left + 210.0).contains(&x) {
                        if (content_y + 13.0..content_y + 33.0).contains(&y) {
                            *on_description = false;
                            return Outcome::None;
                        }
                        if (content_y + 54.0..content_y + 74.0).contains(&y) {
                            *on_description = true;
                            return Outcome::None;
                        }
                    }
                }
                Outcome::None
            }
            _ => Outcome::None,
        }
    }

    pub(super) fn buttons_reset_world(&self, layout: Layout) -> Buttons {
        let Layout { h, cx, .. } = layout;
        let mut buttons = Vec::new();
        let t = crate::lang::get;
        buttons.push((cx - 75.0, h - 27.0, 150.0, t("gui.back"), true, 76, None));
        buttons
    }

    pub(super) fn draw_reset_world(
        &self,
        frame: DrawFrame<'_>,
        kind: &ResetKind,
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
        // `init`: the header's two 9-tall lines with 3 of padding, centred in
        // the 33-tall frame — title 4, subtitle 19.
        let (title, subtitle) = (kind.title(), kind.subtitle());
        centered(batch, atlas, &t(title), cx, 4.0, u32::MAX);
        centered(
            batch,
            atlas,
            &t(subtitle.0),
            cx,
            19.0,
            if subtitle.1 { RED } else { GREY },
        );
        if let Some(e) = error {
            // The reset screen's own error line, under the tiles.
            for (i, line) in wrap_lines(e, atlas, w - 40.0).iter().enumerate() {
                centered(batch, atlas, line, cx, h - 56.0 + i as f32 * 10.0, RED);
            }
        }
        // `RealmsResetWorldScreen.init`'s tiles: Generate New World, Upload, the
        // four groups. Generate New World opens Create New World
        // (`RealmsCreateWorldFlow.createWorld`) and uploads what it made.
        let tiles = [
            ("mco.reset.world.generate", "gui/realms/new_world"),
            ("mco.upload.select.world.title", "gui/realms/upload"),
            ("mco.reset.world.template", "gui/realms/survival_spawn"),
            ("mco.reset.world.adventure", "gui/realms/adventure"),
            ("mco.reset.world.experience", "gui/realms/experience"),
            ("mco.reset.world.inspiration", "gui/realms/inspiration"),
        ];
        let content_y = reset_content_y(h);
        for (i, (label, image)) in tiles.iter().enumerate() {
            let (x, y) = reset_tile(cx, content_y, i);
            let rect = [x, y, 60.0, 69.0];
            crate::ui::frame_button::draw(
                batch,
                atlas,
                [x, y],
                &Text::tr(label, &[]),
                image,
                true,
                crate::ui::hovered(cursor, x, y, rect[2], rect[3]),
                crate::widgets::narration_focused(rect),
            );
        }
    }

    pub(super) fn click_reset_world(
        &mut self,
        hit: Option<u8>,
        (x, y): (f32, f32),
        (w, h): (f32, f32),
    ) -> Outcome {
        match hit {
            // `RealmsResetWorldScreen.init`'s tiles: Generate New World (70), Upload (71)
            // and the four template groups (72..=75).
            Some(tile @ 70..=75) => {
                if let SubScreen::ResetWorld {
                    server,
                    slot,
                    kind,
                    creation,
                    reset: None,
                    ..
                } = &self.subscreen
                {
                    let (server, slot, kind) = (server.clone(), *slot, *kind);
                    let creation = creation.clone();
                    if tile == 70 {
                        // `RealmsCreateWorldFlow.createWorld`: the title opens its Create
                        // New World screen; the settings come back for the upload.
                        return Outcome::CreateWorld(CreateWorldRequest {
                            server,
                            slot,
                            kind,
                            creation,
                        });
                    }
                    if tile == 71 {
                        self.open_upload_select(server, slot, kind, creation);
                    } else if let Some(group) = TemplateGroup::ALL.get(usize::from(tile - 72)) {
                        self.open_template_list(server, slot, kind, creation, Some(*group));
                    }
                }
                Outcome::None
            }
            Some(76) => self.click_back(),
            None => {
                if let Some(tile) = self.reset_tile_at(x, y, (w, h)) {
                    return self.click(Some(70 + tile as u8), x, y, (w, h));
                }
                Outcome::None
            }
            _ => Outcome::None,
        }
    }

    pub(super) fn buttons_template_list(
        &self,
        layout: Layout,
        templates: &[WorldTemplate],
        selected: &Option<usize>,
    ) -> Buttons {
        let Layout { h, cx, .. } = layout;
        let mut buttons = Vec::new();
        let t = crate::lang::get;
        // `RealmsSelectWorldTemplateScreen`'s footer: trailer, select, cancel and the
        // publisher page, four 100-wide buttons 8 apart (424 total, or 212 either
        // side of the centre), at h - 27. Trailer and publisher are `visible =
        // false` until a template with those links is selected — their slots stay
        // reserved, they just do not draw or focus.
        let chosen = selected.and_then(|i| templates.get(i));
        let x = |i: usize| cx - 212.0 + i as f32 * 108.0;
        if chosen.is_some_and(|template| template.trailer.is_some()) {
            buttons.push((
                x(0),
                h - 27.0,
                100.0,
                t("mco.template.button.trailer"),
                true,
                79,
                None,
            ));
        }
        buttons.push((
            x(1),
            h - 27.0,
            100.0,
            t("mco.template.button.select"),
            chosen.is_some(),
            77,
            None,
        ));
        buttons.push((x(2), h - 27.0, 100.0, t("gui.cancel"), true, 78, None));
        if chosen.is_some_and(|template| template.link.is_some()) {
            buttons.push((
                x(3),
                h - 27.0,
                100.0,
                t("mco.template.button.publisher"),
                true,
                92,
                None,
            ));
        }
        buttons
    }

    pub(super) fn draw_template_list(&self, frame: DrawFrame<'_>, view: TemplateListContent<'_>) {
        let TemplateListContent {
            group,
            templates,
            selected,
            scroll,
            job,
            icons,
            error,
        } = view;
        let DrawFrame {
            layout: Layout { w, h, cx },
            batch,
            atlas,
            cursor,
            list_focused,
            ..
        } = frame;
        let t = crate::lang::get;
        let title = group.map_or("mco.template.title.minigame", TemplateGroup::title);
        centered(batch, atlas, &t(title), cx, 12.0, u32::MAX);
        // `init`: header height 33 + 13 per subtitle line (the minigame list
        // has two); the list starts at the header's height.
        let top = if group.is_none() { 59.0 } else { 33.0 };
        if group.is_none() {
            // `mco.minigame.world.info.line1`/`line2`: the switch's two
            // warnings, grey (-4539718), 13 apart.
            for (i, key) in [
                "mco.minigame.world.info.line1",
                "mco.minigame.world.info.line2",
            ]
            .iter()
            .enumerate()
            {
                centered(
                    batch,
                    atlas,
                    &t(key),
                    cx,
                    25.0 + i as f32 * 13.0,
                    0xFFBA_BABA,
                );
            }
        }
        let bottom = h - 33.0;
        crate::ui::list_background(batch, atlas, top, bottom, false);
        // `ObjectSelectionList` separators at the list's edges.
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
        let rx = ((w - ROW_WIDTH) / 2.0).floor();
        let content = templates.len() as f32 * TEMPLATE_ROW;
        let mut icons = icons.borrow_mut();
        icons.clear();
        let first = batch.vertices.len();
        for (i, template) in templates.iter().enumerate() {
            let y = top + 2.0 + i as f32 * TEMPLATE_ROW - scroll.amount;
            if y + TEMPLATE_ROW <= top || y >= bottom {
                continue;
            }
            if *selected == Some(i) {
                // `AbstractSelectionList.extractSelection`: the whole entry,
                // white while the list is focused.
                batch.fill(
                    atlas,
                    rx,
                    y,
                    ROW_WIDTH,
                    TEMPLATE_ROW,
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
                    TEMPLATE_ROW - 2.0,
                    0xFF00_0000,
                );
            }
            // `RealmsTextureManager.worldTemplate`: the service's base64 PNG,
            // decoded to a 64x64 icon slot and drawn 38x38 inside the frame.
            let pixels = template.image.as_ref().and_then(|image| {
                let key = format!("{}:{}", template.id, image.len());
                let mut cache = self.template_images.borrow_mut();
                cache
                    .entry(key)
                    .or_insert_with(|| template_image(image))
                    .clone()
            });
            let picture = pixels
                .as_deref()
                .and_then(|rgba| icon_sprite(batch, atlas, i, rgba));
            match picture {
                Some(sprite) => {
                    batch.sprite_scaled(atlas, &sprite, rx + 3.0, y + 4.0, 38.0, 38.0, u32::MAX);
                }
                None => {
                    batch.fill(atlas, rx + 3.0, y + 4.0, 38.0, 38.0, 0xFF20_2020);
                }
            }
            crate::ui::blit_sprite(
                batch,
                atlas,
                "gui/sprites/widget/slot_frame",
                rx + 2.0,
                y + 3.0,
                40.0,
                40.0,
                u32::MAX,
            );
            batch.text(atlas, &template.name, rx + 67.0, y + 7.0, u32::MAX, true);
            let version = HudBatch::text_width(atlas, &template.version);
            batch.text(
                atlas,
                &template.version,
                rx + 298.0 - version - 5.0,
                y + 7.0,
                GREY,
                true,
            );
            // `Entry`: the website and trailer buttons, left of the version.
            for (trailer, offset) in [(false, 10.0), (true, 15.0 + 15.0)] {
                let present = if trailer {
                    template.trailer.is_some()
                } else {
                    template.link.is_some()
                };
                if !present {
                    continue;
                }
                // `Entry.extractContent`: `setPosition(..., getContentY())`.
                let (x, icon_y) = (rx + 298.0 - version - 15.0 - offset, y + 2.0);
                let hovered = crate::ui::hovered(cursor, x, icon_y, 15.0, 15.0);
                let sprite = match (trailer, hovered) {
                    (false, false) => "gui/sprites/icon/link",
                    (false, true) => "gui/sprites/icon/link_highlighted",
                    (true, false) => "gui/sprites/icon/video_link",
                    (true, true) => "gui/sprites/icon/video_link_highlighted",
                };
                crate::ui::blit_sprite(batch, atlas, sprite, x, icon_y, 15.0, 15.0, u32::MAX);
                icons.push((i, [x, icon_y, 15.0, 15.0], trailer));
            }
            batch.text(atlas, &template.author, rx + 67.0, y + 21.0, GREY, true);
            if !template.recommended_players.is_empty() {
                batch.text(
                    atlas,
                    &template.recommended_players,
                    rx + 67.0,
                    y + 35.0,
                    0xFF80_8080,
                    true,
                );
            }
        }
        batch.clip_since(first, 0.0, top, w, bottom);
        crate::ui::scrollbar(
            batch,
            atlas,
            rx + ROW_WIDTH + 8.0,
            top,
            bottom,
            content,
            scroll.amount,
        );
        if templates.is_empty() {
            if error.is_some() {
                // `RealmsSelectWorldTemplateScreen`: a failed fetch says so with
                // `mco.template.select.failure`, not the error's text.
                centered(
                    batch,
                    atlas,
                    &t("mco.template.select.failure"),
                    cx,
                    top + 10.0,
                    u32::MAX,
                );
            } else if job.is_some() {
                centered(batch, atlas, loading_dots(), cx, top + 10.0, GREY);
            } else {
                // `RealmsSelectWorldTemplateScreen` asks
                // `I18n.get("mco.template.select.none", "%link")` and decomposes
                // the result (`TextRenderingUtils.decompose`): only the line with
                // the `%s` argument carries the link (the raw translation has
                // `%s`, not `%link`), in -13408581 (0xFF3366BB), the rest white,
                // each line centred; hovering the link shows its URL.
                let lines = template_none_lines(
                    &t("mco.template.select.none"),
                    &t("mco.template.select.none.linkTitle"),
                );
                let mut link_rect = [0.0; 4];
                for (i, (before, link, after)) in lines.iter().enumerate() {
                    let y = 92.0 + i as f32 * 13.0;
                    let width = HudBatch::text_width(atlas, before)
                        + link
                            .as_deref()
                            .map_or(0.0, |link| HudBatch::text_width(atlas, link))
                        + HudBatch::text_width(atlas, after);
                    let mut x = cx - (width / 2.0).floor();
                    batch.text(atlas, before, x, y, u32::MAX, true);
                    x += HudBatch::text_width(atlas, before);
                    if let Some(link) = link {
                        batch.text(atlas, link, x, y, 0xFF33_66BB, true);
                        let link_w = HudBatch::text_width(atlas, link);
                        if crate::ui::hovered(cursor, x, y - 3.0, link_w, 11.0) {
                            crate::ui::tooltip(
                                batch,
                                atlas,
                                &[Text::literal(REALMS_CONTENT_CREATION)],
                                cursor,
                            );
                            link_rect = [x, y - 3.0, link_w, 11.0];
                        }
                        x += link_w;
                    }
                    batch.text(atlas, after, x, y, u32::MAX, true);
                }
                self.template_link_rect.set(link_rect);
            }
        }
    }

    pub(super) fn click_template_list(
        &mut self,
        hit: Option<u8>,
        (x, y): (f32, f32),
        (w, h): (f32, f32),
    ) -> Outcome {
        match hit {
            Some(77) => {
                self.select_template();
                Outcome::None
            }
            // The selected template's trailer and publisher page (`ConfirmLinkScreen`).
            Some(which @ (79 | 92)) => {
                if let SubScreen::TemplateList {
                    templates,
                    selected,
                    ..
                } = &self.subscreen
                    && let Some(template) = selected.and_then(|i| templates.get(i))
                {
                    let link = if which == 79 {
                        template.trailer.clone()
                    } else {
                        template.link.clone()
                    };
                    if let Some(link) = link {
                        self.open_link(link);
                    }
                }
                Outcome::None
            }
            Some(78) => self.click_back(),
            None => {
                // `RealmsSelectWorldTemplateScreen.WorldTemplateList.mouseClicked`: the empty
                // list's link asks before opening the content-creation page.
                if matches!(self.subscreen, SubScreen::TemplateList { .. }) {
                    let [lx, ly, lw, lh] = self.template_link_rect.get();
                    if lw > 0.0 && x >= lx && x < lx + lw && y >= ly && y < ly + lh {
                        self.open_link(REALMS_CONTENT_CREATION.to_owned());
                        return Outcome::None;
                    }
                }
                // `Entry.mouseClicked` checks its two link buttons before the list; the question
                // (`ConfirmLinkScreen.confirmLink`) is asked by the popup.
                let link = match &self.subscreen {
                    SubScreen::TemplateList {
                        templates, icons, ..
                    } => icons.borrow().iter().find_map(|(row, rect, trailer)| {
                        let [ix, iy, iw, ih] = *rect;
                        if x < ix || x >= ix + iw || y < iy || y >= iy + ih {
                            return None;
                        }
                        let template = templates.get(*row)?;
                        if *trailer {
                            template.trailer.clone()
                        } else {
                            template.link.clone()
                        }
                    }),
                    _ => None,
                };
                if let Some(link) = link {
                    self.open_link(link);
                    return Outcome::None;
                }
                self.pick_world_row(x, y, (w, h))
            }
            _ => Outcome::None,
        }
    }

    pub(super) fn buttons_upload_select(
        &self,
        layout: Layout,
        worlds: &[crate::title::WorldEntry],
        selected: &Option<usize>,
        query: &str,
    ) -> Buttons {
        let Layout { w, h, .. } = layout;
        let mut buttons = Vec::new();
        let t = crate::lang::get;
        // `RealmsSelectFileToUploadScreen.init`: two default 150-wide buttons 8
        // apart in the 33-tall footer (h - 27); Upload needs a selected row of
        // the filtered list.
        let x = (w - 308.0) / 2.0;
        let shown = worlds
            .iter()
            .filter(|world| upload_matches(world, query))
            .count();
        buttons.push((
            x,
            h - 27.0,
            150.0,
            t("mco.upload.button.name"),
            selected.is_some_and(|i| i < shown),
            82,
            None,
        ));
        buttons.push((x + 158.0, h - 27.0, 150.0, t("gui.back"), true, 83, None));

        buttons
    }

    pub(super) fn draw_upload_select(
        &self,
        frame: DrawFrame<'_>,
        worlds: &[crate::title::WorldEntry],
        selected: &Option<usize>,
        scroll: &crate::ui::Scroll,
        query: &str,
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
        // `RealmsSelectFileToUploadScreen.init`: the title and a 200-wide search
        // box 4 under it in the 33-tall header (title 0, box 13), then the list
        // from 33 to h - 33, its first entry at +2.
        centered(
            batch,
            atlas,
            &t("mco.upload.select.world.title"),
            cx,
            0.0,
            u32::MAX,
        );
        let rect = [cx - 100.0, 13.0, 200.0, 20.0];
        let hovered = crate::ui::hovered(cursor, rect[0], rect[1], rect[2], rect[3]);
        caret.draw_hovered(
            batch,
            atlas,
            (REALMS_UPLOAD_SEARCH, query, 32),
            rect,
            true,
            focused_at,
            hovered,
        );
        if query.is_empty() {
            batch.text(
                atlas,
                &t("selectWorld.search"),
                cx - 96.0,
                19.0,
                rgba(64, 64, 64, 255),
                true,
            );
        }
        let shown: Vec<&crate::title::WorldEntry> = worlds
            .iter()
            .filter(|world| upload_matches(world, query))
            .collect();
        let (top, bottom) = (33.0, h - 33.0);
        crate::ui::list_background(batch, atlas, top, bottom, false);
        let rx = ((w - 270.0) / 2.0).floor();
        let content = shown.len() as f32 * ROW_HEIGHT;
        let first = batch.vertices.len();
        for (i, world) in shown.iter().enumerate() {
            let y = top + 2.0 + i as f32 * ROW_HEIGHT - scroll.amount;
            if y + ROW_HEIGHT <= top || y >= bottom {
                continue;
            }
            if *selected == Some(i) {
                batch.fill(atlas, rx, y, 270.0, ROW_HEIGHT, 0xFF80_8080);
                batch.fill(
                    atlas,
                    rx + 1.0,
                    y + 1.0,
                    268.0,
                    ROW_HEIGHT - 2.0,
                    0xFF00_0000,
                );
            }
            // `WorldListEntry.extractContent`: the world's 32x32 `icon.png` at the
            // content origin (a missing icon shows the unknown-server sprite),
            // then three lines at contentY+1/+12/+21, the text at contentX + 35.
            let pixels = self.saves.as_ref().and_then(|saves| {
                let path = saves.join(&world.folder).join("icon.png");
                let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok()?;
                let mut icons = self.world_icons.borrow_mut();
                let cached = icons
                    .entry(path.clone())
                    .or_insert_with(|| (std::time::UNIX_EPOCH, None));
                if cached.0 != modified {
                    *cached = (
                        modified,
                        crate::hud::decode(&path)
                            .ok()
                            .filter(|(w, h, _)| *w == 64 && *h == 64)
                            .map(|(_, _, pixels)| pixels),
                    );
                }
                cached.1.clone()
            });
            let icon = pixels
                .as_deref()
                .and_then(|rgba| icon_sprite(batch, atlas, i, rgba));
            match icon {
                Some(sprite) => {
                    batch.sprite_scaled(atlas, &sprite, rx + 2.0, y + 2.0, 32.0, 32.0, u32::MAX);
                }
                None => {
                    batch.sprite_scaled(
                        atlas,
                        "misc/unknown_server",
                        rx + 2.0,
                        y + 2.0,
                        32.0,
                        32.0,
                        u32::MAX,
                    );
                }
            }
            let text_x = rx + 37.0;
            batch.text(atlas, &world.name, text_x, y + 3.0, u32::MAX, true);
            let info = format!("{} · {}", world.folder, world.version);
            batch.text(atlas, &info, text_x, y + 14.0, 0xFF80_8080, true);
            let mode = if world.hardcore {
                "gameMode.hardcore"
            } else {
                match world.game_mode {
                    1 => "gameMode.creative",
                    2 => "gameMode.adventure",
                    3 => "gameMode.spectator",
                    _ => "gameMode.survival",
                }
            };
            batch.text(
                atlas,
                &t(mode),
                text_x,
                y + 23.0,
                if world.hardcore { RED } else { 0xFF80_8080 },
                true,
            );
        }
        batch.clip_since(first, 0.0, top, w, bottom);
        crate::ui::scrollbar(
            batch,
            atlas,
            rx + 270.0 + 8.0,
            top,
            bottom,
            content,
            scroll.amount,
        );
        if shown.is_empty() {
            centered(
                batch,
                atlas,
                &t("mco.upload.select.world.none"),
                cx,
                top + 16.0,
                u32::MAX,
            );
        }
    }

    pub(super) fn click_upload_select(
        &mut self,
        hit: Option<u8>,
        (x, y): (f32, f32),
        (w, h): (f32, f32),
    ) -> Outcome {
        match hit {
            // `RealmsSelectFileToUploadScreen`'s Upload and Back.
            Some(82) => {
                self.upload_selected();
                Outcome::None
            }
            Some(83) => self.click_back(),
            None => self.pick_world_row(x, y, (w, h)),
            _ => Outcome::None,
        }
    }

    fn pick_world_row(&mut self, x: f32, y: f32, (w, h): (f32, f32)) -> Outcome {
        // The template and upload lists pick a row; a double click selects the template at
        // once (`Entry.mouseClicked`'s `doubleClick && isFocused`). The task screen has
        // replaced the list while the minigame switch runs, so nothing is picked then.
        let picked = match &self.subscreen {
            SubScreen::TemplateList {
                group,
                templates,
                scroll,
                select,
                ..
            } if select.is_none() => {
                let top = if group.is_none() { 59.0 } else { 33.0 };
                row_at(x, y, w, top, h - 33.0, TEMPLATE_ROW, scroll.amount)
                    .filter(|row| *row < templates.len())
                    .map(|row| (row, true))
            }
            SubScreen::UploadSelect {
                worlds,
                scroll,
                query,
                ..
            } => {
                // `RealmsSelectFileToUploadScreen`: 270-wide rows from y 33 to H - 33,
                // the list filtered by the search box.
                let (top, bottom) = (33.0, h - 33.0);
                let rx = ((w - 270.0) / 2.0).floor();
                let shown = worlds
                    .iter()
                    .filter(|world| upload_matches(world, query))
                    .count();
                if y < top || y >= bottom || x < rx || x >= rx + 270.0 {
                    None
                } else {
                    let row = ((y - top - 2.0 + scroll.amount) / ROW_HEIGHT).floor();
                    (row >= 0.0)
                        .then_some(row as usize)
                        .filter(|row| *row < shown)
                        .map(|row| (row, false))
                }
            }
            _ => None,
        };
        if let Some((row, template)) = picked {
            let now = SystemTime::now();
            // `MouseHandler.DOUBLE_CLICK_THRESHOLD_MS`.
            let double = matches!(self.last_click, Some((last, at)) if last == row
                && now.duration_since(at).is_ok_and(|d| d.as_millis() < 250));
            self.last_click = Some((row, now));
            match &mut self.subscreen {
                SubScreen::TemplateList { selected, .. } => *selected = Some(row),
                SubScreen::UploadSelect { selected, .. } => *selected = Some(row),
                _ => {}
            }
            if double && template {
                self.select_template();
            } else if double
                && let SubScreen::UploadSelect {
                    server,
                    slot,
                    worlds,
                    query,
                    creation,
                    ..
                } = &self.subscreen
            {
                // `WorldListEntry.mouseClicked`'s double click runs `onEntryInteract`,
                // which opens `RealmsUploadScreen` for that level.
                let world = worlds
                    .iter()
                    .filter(|world| upload_matches(world, query))
                    .nth(row)
                    .cloned();
                if let Some(world) = world {
                    let (server, slot, creation) = (server.clone(), *slot, creation.clone());
                    self.start_upload(server, slot, world, creation);
                }
            }
        }
        Outcome::None
    }
}
