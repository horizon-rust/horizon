use super::*;

pub(super) struct DownloadLatestContent<'a> {
    pub(super) progress: &'a Arc<download::DownloadProgress>,
    pub(super) job: &'a Option<Job<Result<(), download::DownloadError>>>,
    pub(super) error: &'a Option<download::DownloadError>,
    pub(super) done: &'a bool,
    pub(super) started: &'a Instant,
    pub(super) speed: &'a std::cell::Cell<(u64, Instant, u64)>,
    pub(super) world_name: &'a str,
}

const FIRST_BACKUP: u8 = 210;

impl Screen {
    pub(super) fn buttons_backups(
        &self,
        layout: Layout,
        backups: &Option<Result<Vec<Backup>, RealmsError>>,
    ) -> Buttons {
        let Layout { h, cx, .. } = layout;
        let mut buttons = Vec::new();
        let t = crate::lang::get;
        // `RealmsBackupScreen.init`: Download Latest and Back, two default
        // 150-wide buttons 8 apart at h - 27. `downloadButton.active` starts
        // false and turns true once a non-empty list is in (`fetchRealmsBackups`).
        let can_download = matches!(backups, Some(Ok(list)) if !list.is_empty());
        buttons.push((
            cx - 154.0,
            h - 27.0,
            150.0,
            t("mco.backup.button.download"),
            can_download,
            192,
            None,
        ));
        buttons.push((cx + 4.0, h - 27.0, 150.0, t("gui.back"), true, 190, None));
        buttons
    }

    pub(super) fn draw_backups(
        &self,
        frame: DrawFrame<'_>,
        server: &RealmServer,
        backups: &Option<Result<Vec<Backup>, RealmsError>>,
        selected: &Option<usize>,
        scroll: &crate::ui::Scroll,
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
        // `RealmsBackupScreen`: a 33-tall title header, a 36-tall row per backup
        // (content from 33 to h-33), and the two footer buttons.
        centered(
            batch,
            atlas,
            &t("mco.configure.world.backup"),
            cx,
            12.0,
            u32::MAX,
        );
        let (top, bottom) = (33.0, h - 33.0);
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
        match backups {
            Some(Ok(list)) if list.is_empty() => {
                // `noBackups`: centred in the list, white.
                centered(
                    batch,
                    atlas,
                    &t("mco.backup.nobackups"),
                    cx,
                    top + (bottom - top) / 2.0 - 4.0,
                    u32::MAX,
                );
            }
            Some(Ok(list)) => {
                let changes = backup_changes(list);
                let rx = ((w - ROW_WIDTH) / 2.0).floor();
                let content = list.len() as f32 * ROW_HEIGHT;
                let changes_label = t("mco.backup.changes.tooltip");
                let restore_label = t("mco.backup.button.restore");
                let changes_w = 8.0 + HudBatch::text_width(atlas, &changes_label);
                // Vanilla measures the Restore button with the changes label's
                // width too (`8 + font.width(HAS_CHANGES_TOOLTIP)`).
                let restore_w = changes_w;
                let first = batch.vertices.len();
                let mut rects = self.backup_row_buttons.borrow_mut();
                rects.clear();
                for (i, backup) in list.iter().enumerate() {
                    let y = top + 2.0 + i as f32 * ROW_HEIGHT - scroll.amount;
                    if y + ROW_HEIGHT <= top || y >= bottom {
                        continue;
                    }
                    if *selected == Some(i) {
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
                            0xFF00_0000,
                        );
                    }
                    // `Entry.extractContent`: the age line 7 under the row top in
                    // -8388737 for an uploaded version, then the short date in
                    // -11776948 13 lower.
                    let age = age_presentation(backup.last_modified);
                    let line =
                        crate::lang::tr("mco.backup.entry", &[&age as &dyn std::fmt::Display]);
                    batch.text(
                        atlas,
                        &line,
                        rx + 2.0,
                        y + 7.0,
                        if changes[i].contains_key("uploaded") {
                            0xFF7F_FF7F
                        } else {
                            u32::MAX
                        },
                        true,
                    );
                    batch.text(
                        atlas,
                        &short_date_text(backup.last_modified),
                        rx + 2.0,
                        y + 20.0,
                        0xFF4C_4C4C,
                        true,
                    );
                    // The Restore button is rightmost, the Changes one 8 left of
                    // it (`iconXOffset` chains them from contentRight).
                    let mut right = rx + ROW_WIDTH - 2.0;
                    let mut row_rects = Vec::new();
                    if let Some(id) = row_button(FIRST_BACKUP, i) {
                        if !server.expired {
                            let x = right - restore_w - 8.0;
                            row_rects.push(([x, y + 8.0, restore_w, 20.0], id + 1));
                            right = x - 8.0;
                        }
                        if !changes[i].is_empty() {
                            let x = right - changes_w - 8.0;
                            row_rects.push(([x, y + 8.0, changes_w, 20.0], id));
                        }
                    }
                    for ([bx, by, bw, _], id) in &row_rects {
                        let label = if *id % 2 == 0 {
                            &changes_label
                        } else {
                            &restore_label
                        };
                        let hovered = crate::ui::hovered(cursor, *bx, *by, *bw, 20.0);
                        crate::ui::button(
                            batch,
                            atlas,
                            *bx,
                            *by,
                            *bw,
                            20.0,
                            &Text::literal(label),
                            true,
                            hovered,
                        );
                    }
                    rects.extend(row_rects);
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
            }
            // `fetchRealmsBackups` only logs a failure: the list stays empty.
            Some(Err(_)) => {}
            None => centered(
                batch,
                atlas,
                &t("mco.configure.world.loading"),
                cx,
                60.0,
                u32::MAX,
            ),
        }
    }

    pub(super) fn click_backups(
        &mut self,
        hit: Option<u8>,
        (x, y): (f32, f32),
        (w, h): (f32, f32),
    ) -> Outcome {
        match hit {
            // RealmsBackupScreen: a row's Changes (210 + 2i) and Restore (211 + 2i).
            Some(btn @ FIRST_BACKUP..=u8::MAX) => {
                let picked = match &self.subscreen {
                    SubScreen::Backups {
                        server,
                        slot_id,
                        backups: Some(Ok(list)),
                        selected,
                        scroll,
                        ..
                    } => {
                        let row = usize::from((btn - FIRST_BACKUP) / 2);
                        let restore = (btn - FIRST_BACKUP) % 2 == 1;
                        list.get(row).cloned().map(|backup| {
                            (
                                server.clone(),
                                *slot_id,
                                backup,
                                restore,
                                list.clone(),
                                *selected,
                                *scroll,
                            )
                        })
                    }
                    _ => None,
                };
                let Some((server, slot_id, backup, restore, list, selected, list_scroll)) = picked
                else {
                    return Outcome::None;
                };
                if restore && !server.expired {
                    // `restoreClicked`: `RealmsPopups.warningPopupScreen` first.
                    self.subscreen = SubScreen::Popup(Popup::RestoreBackup {
                        server,
                        slot_id,
                        backup,
                        list,
                        selected,
                    });
                } else if !restore {
                    // `Entry.populateChangeList` filled the backup's change list when the
                    // list was built; the info screen reads that, not the metadata.
                    let changes = backup_changes(&list);
                    let row = usize::from((btn - FIRST_BACKUP) / 2);
                    let mut backup = backup;
                    if let Some(changes) = changes.get(row) {
                        backup.change_list = changes.clone();
                        backup.uploaded_version = changes.contains_key("uploaded");
                    }
                    self.subscreen = SubScreen::BackupInfo {
                        server,
                        slot_id,
                        backup,
                        list,
                        selected,
                        list_scroll,
                        scroll: crate::ui::Scroll::default(),
                    };
                }
                Outcome::None
            }
            // `RealmsBackupScreen.downloadClicked`: the info popup, over the list.
            Some(192) => {
                let picked = match &self.subscreen {
                    SubScreen::Backups {
                        server,
                        slot_id,
                        backups: Some(Ok(list)),
                        selected,
                        ..
                    } if !list.is_empty() => {
                        Some((server.clone(), *slot_id, list.clone(), *selected))
                    }
                    _ => None,
                };
                if let Some((server, slot_id, list, selected)) = picked {
                    self.subscreen = SubScreen::Popup(Popup::DownloadLatest {
                        server,
                        slot_id,
                        list,
                        selected,
                    });
                }
                Outcome::None
            }
            Some(190) => self.click_back(),
            None => {
                // `RealmsBackupScreen.Entry`: its Restore and Changes buttons first, then the row
                // itself opens the metadata screen.
                if (33.0..h - 33.0).contains(&y)
                    && matches!(
                        self.subscreen,
                        SubScreen::Backups {
                            backups: Some(Ok(_)),
                            ..
                        }
                    )
                {
                    let id = self
                        .backup_row_buttons
                        .borrow()
                        .iter()
                        .find(|([bx, by, bw, bh], _)| {
                            x >= *bx && x < bx + bw && y >= *by && y < by + bh
                        })
                        .map(|(_, id)| *id);
                    if let Some(id) = id {
                        return self.click(Some(id), x, y, (w, h));
                    }
                    // The row itself only takes the selection; the Changes button opens the
                    // metadata screen (`ContainerObjectSelectionList.mouseClicked`).
                    if let SubScreen::Backups {
                        backups: Some(Ok(list)),
                        scroll,
                        selected,
                        ..
                    } = &mut self.subscreen
                    {
                        let rx = ((w - ROW_WIDTH) / 2.0).floor();
                        if x >= rx && x < rx + ROW_WIDTH && y >= 33.0 && y < h - 33.0 {
                            let row = ((y - 33.0 - 2.0 + scroll.amount) / ROW_HEIGHT).floor();
                            if row >= 0.0 && (row as usize) < list.len() {
                                *selected = Some(row as usize);
                            }
                        }
                    }
                    return Outcome::None;
                }
                Outcome::None
            }
            _ => Outcome::None,
        }
    }

    pub(super) fn buttons_backup_info(&self, layout: Layout) -> Buttons {
        let Layout { h, cx, .. } = layout;
        let mut buttons = Vec::new();
        let t = crate::lang::get;
        // `RealmsBackupInfoScreen.init`: a default 150-wide Back in the footer.
        buttons.push((cx - 75.0, h - 27.0, 150.0, t("gui.back"), true, 191, None));

        buttons
    }

    pub(super) fn draw_backup_info(
        &self,
        frame: DrawFrame<'_>,
        backup: &Backup,
        scroll: &crate::ui::Scroll,
    ) {
        let DrawFrame {
            layout: Layout { w, h, cx },
            batch,
            atlas,
            ..
        } = frame;
        let t = crate::lang::get;
        // `RealmsBackupInfoScreen`: the changed metadata's key above its value,
        // 36-tall rows in the default 220-wide list, from 33 to h-33.
        centered(
            batch,
            atlas,
            &t("mco.backup.info.title"),
            cx,
            12.0,
            u32::MAX,
        );
        let (top, bottom) = (33.0, h - 33.0);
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
        let rx = ((w - 220.0) / 2.0).floor();
        let entries: Vec<(&String, &String)> = backup.change_list.iter().collect();
        let content = entries.len() as f32 * 36.0;
        let first = batch.vertices.len();
        for (i, (key, value)) in entries.iter().enumerate() {
            let y = top + 2.0 + i as f32 * 36.0 - scroll.amount;
            if y + 36.0 <= top || y >= bottom {
                continue;
            }
            batch.text(
                atlas,
                &backup_info_key(key.as_str()),
                rx + 2.0,
                y + 2.0,
                GREY,
                true,
            );
            batch.text(
                atlas,
                &backup_info_value(key.as_str(), value.as_str()),
                rx + 2.0,
                y + 14.0,
                u32::MAX,
                true,
            );
        }
        batch.clip_since(first, 0.0, top, w, bottom);
        crate::ui::scrollbar(
            batch,
            atlas,
            rx + 220.0 + 8.0,
            top,
            bottom,
            content,
            scroll.amount,
        );
    }

    /// Both Back and Escape return to the same rows, selection and scroll.
    pub(super) fn close_backup_info(&mut self) {
        if let SubScreen::BackupInfo {
            server,
            slot_id,
            list,
            selected,
            list_scroll,
            ..
        } = &mut self.subscreen
        {
            self.subscreen = SubScreen::Backups {
                server: server.clone(),
                slot_id: *slot_id,
                backups: Some(Ok(std::mem::take(list))),
                list_job: None,
                restore_job: None,
                download_task: None,
                selected: *selected,
                scroll: *list_scroll,
            };
        }
    }

    pub(super) fn buttons_download_latest(&self, layout: Layout, done: &bool) -> Buttons {
        let Layout { w, h, .. } = layout;
        let mut buttons = Vec::new();
        let t = crate::lang::get;
        // `RealmsDownloadLatestWorldScreen.init`: a 200-wide Cancel at h - 42
        // (Done once the worker answered).
        let label = if *done {
            t("gui.done")
        } else {
            t("gui.cancel")
        };
        buttons.push((
            ((w - 200.0) / 2.0).floor(),
            h - 42.0,
            200.0,
            label,
            true,
            195,
            None,
        ));

        buttons
    }

    pub(super) fn draw_download_latest(
        &self,
        frame: DrawFrame<'_>,
        view: DownloadLatestContent<'_>,
    ) {
        let DownloadLatestContent {
            progress,
            job,
            error,
            done,
            started,
            speed,
            world_name,
        } = view;
        let DrawFrame {
            layout: Layout { w, cx, .. },
            batch,
            atlas,
            ..
        } = frame;
        let t = crate::lang::get;
        // `RealmsDownloadLatestWorldScreen.extractRenderState`: the title at 20,
        // the status at 50 with its dots, the 200-wide bar at 80-95 with the
        // percentage inside and the speed to its right, the failure at 110 in red.
        centered(batch, atlas, &t("mco.download.title"), cx, 20.0, u32::MAX);
        let status = match error {
            Some(_) => t("mco.download.failed"),
            None if *done => t("mco.download.done"),
            None if progress.is_extracting() => t("mco.download.extracting"),
            None if job.is_some() => crate::lang::tr("mco.download.downloading", &[&world_name]),
            None => t("mco.download.preparing"),
        };
        centered(batch, atlas, &status, cx, 50.0, u32::MAX);
        if !*done && error.is_none() {
            // `extractDots`: one dot step a tick count's ten (half a second).
            let dots = ["", ".", ". .", ". . ."];
            let index = (started.elapsed().as_millis() / 500) as usize % dots.len();
            let width = HudBatch::text_width(atlas, &status);
            batch.text(
                atlas,
                dots[index],
                cx + width / 2.0 + 5.0,
                50.0,
                u32::MAX,
                true,
            );
        }
        // `if (downloadStatus.bytesWritten != 0 && !cancelled)`.
        if progress.written() != 0 && !progress.is_cancelled() {
            let percentage = progress.percentage();
            let left = (w - 200.0) / 2.0;
            let right = left + (200.0 * percentage as f32).round();
            batch.fill(atlas, left - 1.0, 79.0, right - left + 2.0, 17.0, u32::MAX);
            batch.fill(
                atlas,
                left,
                80.0,
                (right - left).max(0.0),
                15.0,
                0xFF80_8080,
            );
            let percent = transfer_percent(percentage);
            centered(
                batch,
                atlas,
                &crate::lang::tr("mco.download.percent", &[&percent]),
                cx,
                84.0,
                u32::MAX,
            );
            // `extractDownloadSpeed`: a sample every 20 ticks (a second), drawn
            // beside the percentage while it is not 0.
            let (last_written, last_sample, last_rate) = speed.get();
            let now = Instant::now();
            let rate = if now.duration_since(last_sample) >= Duration::from_secs(1) {
                let elapsed = now.duration_since(last_sample).as_millis().max(1) as u64;
                let rate = 1000 * progress.written().saturating_sub(last_written) / elapsed;
                speed.set((progress.written(), now, rate));
                rate
            } else {
                last_rate
            };
            if rate > 0 {
                let label = crate::lang::tr("mco.download.speed", &[&human_readable(rate)]);
                let percent_w = HudBatch::text_width(atlas, &percent);
                batch.text(
                    atlas,
                    &label,
                    cx + (percent_w / 2.0).floor() + 15.0,
                    84.0,
                    u32::MAX,
                    true,
                );
            }
        }
        if error.is_some() {
            centered(batch, atlas, &t("mco.download.failed"), cx, 110.0, RED);
        }
    }
}
