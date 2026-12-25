use super::*;

impl Screen {
    pub(super) fn buttons_popup(&self, layout: Layout, popup: &Popup) -> Buttons {
        let Layout { cx, .. } = layout;
        let mut buttons = Vec::new();
        let t = crate::lang::get;
        match popup {
            // `PopupScreen.buildButtonRow`: OK and the optional URL button, centered.
            Popup::Notice { url, .. } => {
                // The row the draw laid out: the URL button first, OK last
                // (`RealmsNotification.InfoPopup.buildScreen`).
                let rects = self.notice_buttons.get();
                if let Some((_, label)) = url {
                    buttons.push((
                        rects[0][0],
                        rects[0][1],
                        rects[0][2],
                        label.clone(),
                        true,
                        57,
                        None,
                    ));
                }
                buttons.push((
                    rects[1][0],
                    rects[1][1],
                    rects[1][2],
                    t("gui.ok"),
                    true,
                    56,
                    None,
                ));
            }
            // `ConfirmLinkScreen.addButtons`: Open in Browser, Copy to Clipboard and Cancel,
            // 100 wide each where its message laid them out (`Choice::new`).
            Popup::OpenLink { .. } => {
                let labels = [t("chat.link.open"), t("chat.copy"), t("gui.cancel")];
                for (i, (x, y)) in self.link_buttons.get().into_iter().enumerate() {
                    buttons.push((x, y, 100.0, labels[i].clone(), true, 53 + i as u8, None));
                }
            }
            // `RealmsConfirmScreen.init`: Yes and No, 100 wide, 10 apart at row(9) —
            // w/2 - 105 and w/2 + 5.
            Popup::Uninvite { .. } => {
                buttons.push((cx - 105.0, 157.0, 100.0, t("gui.yes"), true, 50, None));
                buttons.push((cx + 5.0, 157.0, 100.0, t("gui.no"), true, 51, None));
            }
            // `warningAcknowledgePopupScreen`: a single OK (`buildButtonRow` gives one
            // button the full 150).
            Popup::DownloadOversized { .. } => {
                let [x, y, bw, _] = self.popup_buttons.get()[0];
                buttons.push((x, y, bw, t("gui.ok"), true, 194, None));
            }
            _ => {
                // `PopupScreen.buildButtonRow`'s Continue and Cancel, where the draw laid
                // the row out.
                for (i, [x, y, bw, _]) in self.popup_buttons.get().into_iter().enumerate() {
                    let label = if i == 0 {
                        t("gui.continue")
                    } else {
                        t("gui.cancel")
                    };
                    buttons.push((x, y, bw, label, true, 50 + i as u8, None));
                }
            }
        }
        buttons
    }

    pub(super) fn draw_popup(&self, frame: DrawFrame<'_>, popup: &Popup) {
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
        match popup {
            // `PopupScreen`: the list behind (`backgroundScreen`), dimmed, then the panel
            // with its 130x64 image, the 214-wide message and the button row.
            Popup::Notice {
                title,
                message,
                image,
                url,
                ..
            } => {
                self.draw_main(batch, atlas, cursor, w, h, false);
                batch.fill(atlas, 0.0, 0.0, w, h, rgba(16, 16, 16, 192));
                let lines = if message.is_empty() {
                    Vec::new()
                } else {
                    wrap_lines(message, atlas, 214.0)
                };
                let image = image.as_ref().and_then(|identifier| {
                    let key = identifier.strip_prefix("minecraft:").unwrap_or(identifier);
                    let key = key.strip_prefix("textures/").unwrap_or(key);
                    let key = key.strip_suffix(".png").unwrap_or(key);
                    atlas.sprites.contains_key(key).then(|| key.to_owned())
                });
                let n: f32 = if url.is_some() { 2.0 } else { 1.0 };
                let button_w = ((214.0 - 6.0 * (n - 1.0)) / n).min(150.0);
                let mut height = 9.0 + 12.0 + 20.0;
                if image.is_some() {
                    height += 12.0 + 64.0;
                }
                if !lines.is_empty() {
                    height += 12.0 + lines.len() as f32 * 10.0;
                }
                let top = ((h - height) / 2.0).floor();
                let left = ((w - 214.0) / 2.0).floor();
                if atlas.sprites.contains_key("gui/sprites/popup/background") {
                    crate::ui::blit_sprite(
                        batch,
                        atlas,
                        "gui/sprites/popup/background",
                        left - 18.0,
                        top - 18.0,
                        214.0 + 36.0,
                        height + 36.0,
                        u32::MAX,
                    );
                } else {
                    batch.fill(
                        atlas,
                        left - 18.0,
                        top - 18.0,
                        214.0 + 36.0,
                        height + 36.0,
                        rgba(16, 16, 16, 255),
                    );
                }
                phases(crate::screen_draw::RenderPhase::Background, batch);
                let mut y = top;
                let heading = Text::literal(title.clone()).bold();
                let tw = HudBatch::text_width(atlas, title);
                batch.text_styled(atlas, &heading, cx - (tw / 2.0).floor(), y, u32::MAX, true);
                y += 9.0 + 12.0;
                if let Some(image) = &image {
                    crate::ui::blit_sprite(
                        batch,
                        atlas,
                        image,
                        cx - 65.0,
                        y,
                        130.0,
                        64.0,
                        u32::MAX,
                    );
                    y += 64.0 + 12.0;
                }
                for line in &lines {
                    let lw = HudBatch::text_width(atlas, line);
                    batch.text(atlas, line, cx - (lw / 2.0).floor(), y, u32::MAX, true);
                    y += 10.0;
                }
                let by = top + height - 20.0;
                let row: f32 = button_w * n + 6.0 * (n - 1.0);
                let bx = left + ((214.0 - row) / 2.0).floor();
                // `buildScreen`'s row: the URL button comes first, OK last.
                let mut rects = [[0.0; 4]; 2];
                let mut x = bx;
                if let Some((_, label)) = url {
                    let label = Text::literal(label.clone());
                    let hovered = crate::ui::hovered(cursor, x, by, button_w, 20.0);
                    crate::ui::button(batch, atlas, x, by, button_w, 20.0, &label, true, hovered);
                    rects[0] = [x, by, button_w, 20.0];
                    x += button_w + 6.0;
                }
                let ok = Text::literal(crate::lang::get("gui.ok"));
                let hovered = crate::ui::hovered(cursor, x, by, button_w, 20.0);
                crate::ui::button(batch, atlas, x, by, button_w, 20.0, &ok, true, hovered);
                rects[1] = [x, by, button_w, 20.0];
                self.notice_buttons.set(rects);
            }
            // `RealmsConfirmScreen`: the question at row(3), the player's name at row(5)
            // (`RealmsPlayersTab.uninvite`), white and centred, over the plain background.
            Popup::Uninvite { player, .. } => {
                centered(batch, atlas, &t("mco.question"), cx, 79.0, u32::MAX);
                let message = crate::lang::tr(
                    "mco.configure.world.uninvite.player",
                    &[&player.name as &dyn std::fmt::Display],
                );
                centered(batch, atlas, &message, cx, 105.0, u32::MAX);
            }
            // `ConfirmLinkScreen`: chat.link.confirmTrusted as its title, the link as its
            // message, and Open in Browser / Copy to Clipboard / Cancel 100 wide each.
            Popup::OpenLink { url, .. } => {
                let layout = crate::confirm_screen::Choice::new(
                    &atlas.font,
                    (w, h),
                    &Text::translate("chat.link.confirmTrusted", &[]),
                    &Text::literal(url),
                    3,
                    100.0,
                );
                for (line, x, y) in &layout.lines {
                    batch.text_styled(atlas, line, *x, *y, u32::MAX, true);
                }
                self.link_buttons
                    .set([layout.buttons[0], layout.buttons[1], layout.buttons[2]]);
            }
            popup => {
                // `PopupScreen.extractRenderState` draws its `backgroundScreen` first, then
                // the transparent gradient: the leave and resource-pack questions sit over
                // the list, the close question over the settings tab with its draft.
                let underlay = match popup {
                    Popup::Leave(_) | Popup::ResourcePack { .. } => Some(SubScreen::Main),
                    Popup::CloseWorld {
                        server,
                        settings,
                        detail,
                        tier,
                    } => Some(SubScreen::Configure {
                        server: server.clone(),
                        tab: ConfigureTab::Settings,
                        subscription: None,
                        subscription_job: None,
                        detail: detail.clone(),
                        detail_job: None,
                        deleting: None,
                        switching_slot: None,
                        member_job: None,
                        settings: Some(settings.clone()),
                        players_scroll: crate::ui::Scroll::default(),
                        tier: tier.clone(),
                        tier_job: None,
                        regions: None,
                        regions_job: None,
                        saving: None,
                        error: None,
                        job: None,
                    }),
                    // Both backup popups draw the same list behind them.
                    Popup::RestoreBackup {
                        server,
                        slot_id,
                        list,
                        selected,
                        ..
                    }
                    | Popup::DownloadLatest {
                        server,
                        slot_id,
                        list,
                        selected,
                    } => Some(SubScreen::Backups {
                        server: server.clone(),
                        slot_id: *slot_id,
                        backups: Some(Ok(list.clone())),
                        list_job: None,
                        restore_job: None,
                        download_task: None,
                        selected: *selected,
                        scroll: crate::ui::Scroll::default(),
                    }),
                    // `warningAcknowledgePopupScreen(this, ...)`: the download screen,
                    // still in its `mco.download.preparing` state, behind the dim.
                    Popup::DownloadOversized {
                        server,
                        slot_id,
                        download,
                        world_name,
                        started,
                    } => Some(SubScreen::DownloadLatest {
                        server: server.clone(),
                        slot_id: *slot_id,
                        download: download.clone(),
                        world_name: world_name.clone(),
                        size_job: None,
                        progress: Arc::new(download::DownloadProgress::default()),
                        job: None,
                        error: None,
                        done: false,
                        started: *started,
                        speed: std::cell::Cell::new((0, Instant::now(), 0)),
                    }),
                    _ => None,
                };
                if let Some(subscreen) = underlay {
                    let mut parent = self.clone();
                    parent.subscreen = subscreen;
                    parent.draw(
                        batch,
                        atlas,
                        caret,
                        focused_at,
                        cursor,
                        w,
                        h,
                        list_focused,
                        &mut |_, _| {},
                    );
                }
                // `PopupScreen`: the dimmed background, the `popup/background` panel — the
                // 250-wide default minus its 18 border on each side, so 214 of content —
                // the bold title, the wrapped message and `buildButtonRow`'s buttons,
                // 6 apart and at most 150 wide (`RealmsPopups` picks the title).
                // `Screen.extractTransparentBackground`: `fillGradient` from
                // 0xC0101010 to 0xD0101010 down the screen.
                batch.fill_gradient(atlas, (0.0, 0.0, w, h), 0xC010_1010, 0xD010_1010);
                let message = match popup {
                    Popup::Leave(_) => t("mco.configure.world.leave.question.line1"),
                    Popup::ResourcePack { .. } => t("mco.configure.world.resourcepack.question"),
                    Popup::Delete(_) => t("mco.configure.world.delete.question.line1"),
                    // `restoreClicked`: the backup's short date and its age.
                    Popup::RestoreBackup { backup, .. } => crate::lang::tr(
                        "mco.configure.world.restore.question.line1",
                        &[
                            &short_date_text(backup.last_modified),
                            &age_presentation(backup.last_modified),
                        ],
                    ),
                    Popup::SwitchSlot { .. } | Popup::SwitchEmpty { .. } => {
                        t("mco.configure.world.slot.switch.question.line1")
                    }
                    Popup::CloseWorld { .. } => t("mco.configure.world.close.question.line1"),
                    // `downloadClicked`: `infoPopupScreen`'s question.
                    Popup::DownloadLatest { .. } => {
                        t("mco.configure.world.restore.download.question.line1")
                    }
                    // `checkDownloadSize`: the 5 GiB warning, one line break included.
                    Popup::DownloadOversized { .. } => crate::lang::tr(
                        "mco.download.confirmation.oversized",
                        &[&human_readable(download::SIZE_LIMIT)],
                    ),
                    // Asked as `RealmsConfirmScreen`, drawn above.
                    Popup::Uninvite { .. } => String::new(),
                    // Asked as `ConfirmLinkScreen`, drawn above.
                    Popup::OpenLink { .. } => String::new(),
                    // Drawn as a `PopupScreen` above.
                    Popup::Notice { .. } => String::new(),
                };
                let (title, color) = match popup {
                    // `RealmsPopups.warningPopupScreen` asks the delete question.
                    // `warningPopupScreen` asks the delete and restore questions.
                    Popup::Delete(_) | Popup::RestoreBackup { .. } => ("mco.warning", RED),
                    // `warningAcknowledgePopupScreen`'s title is the warning too.
                    Popup::DownloadOversized { .. } => ("mco.warning", RED),
                    // `customPopupScreen` keeps the given title's own colour.
                    Popup::CloseWorld { .. } => {
                        ("mco.configure.world.close.question.title", u32::MAX)
                    }
                    _ => ("mco.info", INFO),
                };
                // `MultiLineTextWidget`: 9 per line, `buildButtonRow` 20 tall.
                let lines = wrap_lines(&message, atlas, 214.0);
                let height = 9.0 + 12.0 + lines.len() as f32 * 9.0 + 12.0 + 20.0;
                let top = ((h - height) / 2.0).floor();
                let left = ((w - 214.0) / 2.0).floor();
                if atlas.sprites.contains_key("gui/sprites/popup/background") {
                    crate::ui::blit_sprite(
                        batch,
                        atlas,
                        "gui/sprites/popup/background",
                        left - 18.0,
                        top - 18.0,
                        214.0 + 36.0,
                        height + 36.0,
                        u32::MAX,
                    );
                } else {
                    batch.fill(
                        atlas,
                        left - 18.0,
                        top - 18.0,
                        214.0 + 36.0,
                        height + 36.0,
                        rgba(16, 16, 16, 255),
                    );
                }
                phases(crate::screen_draw::RenderPhase::Background, batch);
                let heading = Text::translate(title, &[]).bold();
                let tw = HudBatch::text_width(atlas, &t(title));
                batch.text_styled(atlas, &heading, cx - (tw / 2.0).floor(), top, color, true);
                for (i, line) in lines.iter().enumerate() {
                    centered(
                        batch,
                        atlas,
                        line,
                        cx,
                        top + 9.0 + 12.0 + i as f32 * 9.0,
                        u32::MAX,
                    );
                }
                // `buildButtonRow`'s two buttons: (214 - 6) / 2 = 104 wide, 6 apart, the
                // row as wide as the content. A single button takes `min(214, 150)`.
                let by = top + height - 20.0;
                if matches!(popup, Popup::DownloadOversized { .. }) {
                    self.popup_buttons
                        .set([[left + 32.0, by, 150.0, 20.0], [0.0; 4]]);
                } else {
                    self.popup_buttons
                        .set([[left, by, 104.0, 20.0], [left + 110.0, by, 104.0, 20.0]]);
                }
            }
        }
    }

    pub(super) fn click_popup(&mut self, hit: Option<u8>) -> Outcome {
        match (&self.subscreen, hit) {
            (SubScreen::Popup(Popup::OpenLink { .. }), Some(id)) => match id {
                53 => self.popup_continue(),
                54 => self.popup_copy(),
                55 => self.click_back(),
                _ => Outcome::None,
            },
            (SubScreen::Popup(Popup::Notice { .. }), Some(id)) => match id {
                56 => self.click_back(),
                57 => self.notice_url(),
                _ => Outcome::None,
            },
            (SubScreen::Popup(Popup::DownloadOversized { .. }), Some(id)) => {
                if id == 194 {
                    self.download_oversized_ok();
                }
                Outcome::None
            }
            (_, Some(50)) => self.popup_continue(),
            (_, Some(51)) => self.click_back(),
            _ => Outcome::None,
        }
    }

    /// `ConfirmLinkScreen`'s copy button: the link to the clipboard, then the parent screen.
    fn popup_copy(&mut self) -> Outcome {
        let SubScreen::Popup(Popup::OpenLink { url, parent, .. }) = &self.subscreen else {
            return Outcome::None;
        };
        let (url, parent) = (url.clone(), parent.clone());
        self.subscreen = *parent;
        Outcome::Copy(url)
    }

    /// `InfoPopup`'s URL button: the notification is dismissed, the link asked about with
    /// the notice under the confirm and the list behind a yes.
    fn notice_url(&mut self) -> Outcome {
        let SubScreen::Popup(Popup::Notice {
            uuid,
            url: Some((url, _)),
            ..
        }) = &self.subscreen
        else {
            return Outcome::None;
        };
        let (uuid, url) = (uuid.clone(), url.clone());
        self.dismiss_notification(&uuid);
        let notice = self.subscreen.clone();
        self.subscreen = SubScreen::Popup(Popup::OpenLink {
            url,
            parent: Box::new(notice),
            open_parent: Some(Box::new(SubScreen::Main)),
        });
        Outcome::None
    }

    /// Continue in a popup.
    pub(super) fn popup_continue(&mut self) -> Outcome {
        let SubScreen::Popup(popup) = &self.subscreen else {
            return Outcome::None;
        };
        let popup = popup.clone();
        if let Popup::OpenLink {
            url,
            parent,
            open_parent,
        } = &popup
        {
            // `ConfirmLinkScreen`: yes opens the page and returns to the screen that asked.
            self.subscreen = open_parent
                .clone()
                .unwrap_or_else(|| parent.clone())
                .as_ref()
                .clone();
            return Outcome::OpenUri(url.clone());
        }
        // `RealmsBackupScreen.Entry.restoreClicked`: Continue runs `RestoreTask`.
        if let Popup::RestoreBackup {
            server,
            slot_id,
            backup,
            ..
        } = &popup
        {
            let (server, slot_id, backup) = (server.clone(), *slot_id, backup.clone());
            self.start_restore(server, slot_id, backup);
            return Outcome::None;
        }
        // `RealmsBackupScreen.downloadClicked`: Continue runs `DownloadTask` under
        // `RealmsLongRunningMcoTaskScreen`.
        if let Popup::DownloadLatest {
            server,
            slot_id,
            list,
            selected,
        } = &popup
        {
            let (server, slot_id) = (server.clone(), *slot_id);
            self.subscreen = SubScreen::Backups {
                server: server.clone(),
                slot_id,
                backups: Some(Ok(list.clone())),
                list_job: None,
                restore_job: None,
                download_task: None,
                selected: *selected,
                scroll: crate::ui::Scroll::default(),
            };
            self.start_download_task(server, slot_id);
            return Outcome::None;
        }
        // `RealmsSettingsTab`'s close question: Continue saves the tab, then the Realm
        // closes (`if (this.save()) configurationScreen.closeTheWorld()`).
        if let Popup::CloseWorld {
            server,
            settings,
            detail,
            tier,
        } = &popup
        {
            let id = server.id;
            self.back_to_settings(
                server.clone(),
                settings.clone(),
                detail.clone(),
                tier.clone(),
            );
            return self.save_then(AfterSave::Close(id));
        }
        self.subscreen = SubScreen::Main;
        match popup {
            // Answered above; the match needs the shape.
            Popup::OpenLink { .. }
            | Popup::Notice { .. }
            | Popup::CloseWorld { .. }
            | Popup::RestoreBackup { .. }
            | Popup::DownloadLatest { .. }
            // The oversized warning has its own single OK (`download_oversized_ok`).
            | Popup::DownloadOversized { .. } => Outcome::None,
            Popup::Leave(server) => {
                // leaveServer: on a thread, then the list reloads.
                if let Some(client) = client() {
                    let id = server.id;
                    self.leaving = Some(spawn(move || client.uninvite_myself(id)));
                    self.selected = None;
                }
                Outcome::None
            }
            Popup::ResourcePack { pack } => {
                let address = pack.address.clone();
                if let Ok(mut slot) = PENDING_PACK.lock() {
                    *slot = Some(pack);
                }
                Outcome::Connect(address)
            }
            // RealmsWorldsTab.switchToFullSlot, answered: `RealmsClient.switchSlot` on a
            // worker, then the detail reads again.
            Popup::SwitchSlot { server, slot } => {
                let Some(client) = client() else {
                    return Outcome::None;
                };
                // `RealmsWorldsTab.switchToFullSlot`: `stateChanged()`.
                self.configure_changed = true;
                let id = server.id;
                self.subscreen = SubScreen::Configure {
                    server,
                    tab: ConfigureTab::Worlds,
                    subscription: None,
                    subscription_job: None,
                    detail: None,
                    detail_job: None,
                    deleting: None,
                    switching_slot: Some(spawn(move || client.switch_slot(id, slot).map(drop))),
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
                Outcome::None
            }
            // RealmsWorldsTab.switchToEmptySlot, answered: `forEmptySlot`'s reset screen
            // replaces the empty slot's world.
            Popup::SwitchEmpty { server, slot } => {
                self.configure_changed = true;
                self.open_reset_world(server, slot, ResetKind::Empty);
                Outcome::None
            }
            // `RealmsPlayersTab.PlayerEntry.uninvite`: remove immediately when confirmed.
            Popup::Uninvite { player, parent } => {
                if let Some(client) = client() {
                    self.confirm_player_removal(&player, *parent, |id, uuid| {
                        let _ = spawn(move || {
                            if let Err(e) = client.uninvite_player(id, &format!("{uuid:032x}")) {
                                log::warn!("Couldn't uninvite Realm player: {}", e.text());
                            }
                        });
                    });
                } else {
                    self.subscreen = *parent;
                }
                Outcome::None
            }
            // RealmsSubscriptionTab.deleteRealm: the question was asked over the
            // configuration screen, so it answers there; the list returns once the
            // Realm is gone.
            Popup::Delete(server) => {
                let Some(client) = client() else {
                    return Outcome::None;
                };
                let id = server.id;
                self.subscreen = SubScreen::Configure {
                    server,
                    tab: ConfigureTab::Subscription,
                    subscription: None,
                    subscription_job: None,
                    detail: None,
                    detail_job: None,
                    deleting: Some(spawn(move || client.delete_realm(id))),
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
                // A failed delete stays here and the tab reads again.
                self.start_configure_subscription();
                self.start_configure_detail();
                Outcome::None
            }
        }
    }
}
