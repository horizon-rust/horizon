use super::*;

impl Screen {
    pub(super) fn buttons_uploading(
        &self,
        layout: Layout,
        progress: &Arc<upload::UploadProgress>,
        done: &bool,
    ) -> Buttons {
        let Layout { h, cx, .. } = layout;
        let mut buttons = Vec::new();
        let t = crate::lang::get;
        // `RealmsUploadScreen.init`: Done/Cancel is the default 150-wide button in
        // the 33-tall footer (h - 27), and Cancel is off while the answer verifies.
        if *done {
            buttons.push((cx - 75.0, h - 27.0, 150.0, t("gui.done"), true, 85, None));
        } else {
            buttons.push((
                cx - 75.0,
                h - 27.0,
                150.0,
                t("gui.cancel"),
                !progress.completed(),
                84,
                None,
            ));
        }

        buttons
    }

    pub(super) fn draw_uploading(
        &self,
        frame: DrawFrame<'_>,
        world: &crate::title::WorldEntry,
        progress: &Arc<upload::UploadProgress>,
        error: &Option<upload::UploadError>,
        done: &bool,
        started: &Instant,
    ) {
        let DrawFrame {
            layout: Layout { w, cx, .. },
            batch,
            atlas,
            ..
        } = frame;
        let t = crate::lang::get;
        // `RealmsUploadScreen.extractRenderState`: the status, dots, the bar and the
        // error lines; the upload speed is not shown (the port keeps no rate).
        let running = if progress.completed() {
            t("mco.upload.verifying")
        } else if progress.started() {
            crate::lang::tr("mco.upload.uploading", &[&world.name])
        } else {
            t("mco.upload.preparing")
        };
        let status = match error {
            Some(upload::UploadError::Cancelled) => t("mco.upload.cancelled"),
            Some(upload::UploadError::WorldNotClosed) => t("mco.upload.close.failure"),
            Some(upload::UploadError::Failed(message)) => {
                crate::lang::tr("mco.upload.failed", &[message])
            }
            Some(upload::UploadError::TooLarge) => running.clone(),
            None if *done => t("mco.upload.done"),
            None => running,
        };
        centered(batch, atlas, &status, cx, 50.0, u32::MAX);
        if !*done {
            let elapsed = started.elapsed().as_millis() / 500;
            let dots = ["", ".", ". .", ". . ."][elapsed as usize % 4];
            let width = HudBatch::text_width(atlas, &status);
            batch.text(atlas, dots, cx + width / 2.0 + 5.0, 50.0, u32::MAX, true);
        }
        // `uploadStarted() && !cancelled`: a cancelled upload hides its bar.
        if progress.started() && !progress.is_cancelled() {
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
                &crate::lang::tr("mco.upload.percent", &[&percent]),
                cx,
                84.0,
                u32::MAX,
            );
            // `extractUploadSpeed`: `(Unit.humanReadable(bytesPerSecond) + "/s")`
            // just right of the percentage. The rate is the bytes over the
            // screen's elapsed time (`UploadStatus.refreshBytesPerSecond`'s idea).
            let elapsed = started.elapsed().as_secs_f64();
            let rate = if elapsed > 0.0 {
                (progress.written() as f64 / elapsed) as u64
            } else {
                0
            };
            if rate > 0 {
                let label = format!("({}/s)", human_readable(rate));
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
        if let Some(upload::UploadError::TooLarge) = error {
            centered(
                batch,
                atlas,
                &t("mco.upload.failed.too_big.title"),
                cx,
                110.0,
                RED,
            );
            let size = human_readable(upload::SIZE_LIMIT);
            centered(
                batch,
                atlas,
                &crate::lang::tr("mco.upload.failed.too_big.description", &[&size]),
                cx,
                122.0,
                RED,
            );
        }
    }

    pub(super) fn click_uploading(&mut self, hit: Option<u8>) -> Outcome {
        match hit {
            Some(84) if matches!(self.subscreen, SubScreen::Uploading { done: false, .. }) => {
                self.click_back()
            }
            Some(85) if matches!(self.subscreen, SubScreen::Uploading { done: true, .. }) => {
                self.click_back()
            }
            _ => Outcome::None,
        }
    }

    pub(super) fn buttons_create_world_upload(&self, layout: Layout) -> Buttons {
        let Layout { h, cx, .. } = layout;
        let mut buttons = Vec::new();
        let t = crate::lang::get;
        // `AlertScreen.init`: Cancel is the 150-wide button at
        // `clamp(90 + textHeight + 12, h / 6 + 96, h - 24)`, the message empty.
        let y = (h / 6.0 + 96.0).max(102.0_f32.min(h - 24.0));
        buttons.push((cx - 75.0, y, 150.0, t("gui.cancel"), true, 93, None));

        buttons
    }

    pub(super) fn draw_create_world_upload(&self, frame: DrawFrame<'_>) {
        let DrawFrame {
            layout: Layout { cx, .. },
            batch,
            atlas,
            ..
        } = frame;
        let t = crate::lang::get;
        // `AlertScreen.extractRenderState`: the title at 70 over an empty message;
        // the Cancel button is drawn with the screen's buttons.
        centered(
            batch,
            atlas,
            &t("mco.create.world.reset.title"),
            cx,
            70.0,
            u32::MAX,
        );
    }

    pub(super) fn click_create_world_upload(&mut self, hit: Option<u8>) -> Outcome {
        match hit {
            // `RealmsCreateWorldFlow`'s `AlertScreen` Cancel: `realmsWorldUpload.cancel()`.
            // The worker's cancelled answer returns to the reset screen (`poll`).
            Some(93) => {
                if let SubScreen::CreateWorldUpload { progress, .. } = &self.subscreen {
                    progress.cancel();
                }
                Outcome::None
            }
            _ => Outcome::None,
        }
    }
}
