//! What the launcher's window does only on a phone (docs/android.md): it asks before the big first
//! download, tells Android of work that goes on when the player leaves, takes the files other apps
//! open with it, and says why the game crashed.
use super::*;
use crate::glass_ui as ui;
use crate::widgets::{button, Kind};
use horizon_theme::glass::{ink, radius};

#[derive(Default)]
pub(super) struct Phone {
    /// The player said that they own Minecraft.
    agreed: bool,
    asking: bool,
    /// The notification's title and thousandths; none while nothing goes on.
    told: Option<(String, i32)>,
}

impl Launcher {
    /// With every look at what workers said.
    pub(super) fn phone_tick(&mut self, cx: &mut Context<Self>) {
        let opened = horizon_gpui_android::on_opened();
        if !opened.is_empty() {
            self.import_dropped(opened, cx);
            cx.notify();
        }
        let part = |fraction: Option<f32>| fraction.map_or(-1, |f| (f * 1000.) as i32);
        let work = if self.preparing {
            let done = home::download_progress().map(|(d, n)| d as f32 / n.max(1) as f32);
            Some((tr("Getting the game ready").to_string(), part(done)))
        } else if let Some(step) = &self.native_step {
            let done = self.native_progress.as_ref().and_then(|p| p.fraction);
            Some((step.clone(), part(done)))
        } else {
            None
        };
        // Not more than one for each hundredth: Android drops an app's faster ones.
        let coarse = |work: &Option<(String, i32)>| work.clone().map(|(t, n)| (t, n / 10));
        if coarse(&work) != coarse(&self.phone.told) {
            let (title, thousandths) = work.clone().unwrap_or_default();
            horizon_gpui_android::working(&title, thousandths);
            self.phone.told = work;
        }
    }

    /// Whether the first download may start; asks if the player hasn't said so yet.
    pub(super) fn may_download(&mut self) -> bool {
        self.phone.asking = !self.phone.agreed;
        self.phone.agreed
    }

    /// Android's record of the crash, in the console and the log.
    pub(super) fn phone_crash(&mut self) {
        let record = horizon_gpui_android::crash().map(|r| horizon_launcher::tombstone::text(&r));
        for line in record.unwrap_or_default().lines() {
            eprintln!("{line}");
            console_page::keep_line(&mut self.prepare_log, &mut self.log_revision, line.into());
        }
    }

    pub(super) fn phone_escape(&mut self) -> bool {
        std::mem::take(&mut self.phone.asking)
    }

    /// The question before the first download.
    pub(super) fn phone_question(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.phone.asking {
            return None;
        }
        let t = self.theme;
        let no = button("download-no", "Not now", Kind::Secondary, &t).on_click(cx.listener(
            |this, _: &ClickEvent, _, cx| {
                this.phone.asking = false;
                cx.notify();
            },
        ));
        let yes = button("download-yes", "I own it: download", Kind::Primary, &t).on_click(
            cx.listener(|this, _: &ClickEvent, _, cx| {
                this.phone.asking = false;
                this.phone.agreed = true;
                this.prepare_and_play();
                cx.notify();
            }),
        );
        let line = |text: &'static str| {
            ui::text(14., FontWeight::NORMAL, 0.7)
                .line_height(px(21.))
                .child(tr(text))
        };
        let card = ui::dialog_plate(radius::MODAL)
            .occlude()
            .flex()
            .flex_col()
            .gap(px(14.))
            .w_full()
            .max_w(px(460.))
            .p(px(22.))
            .child(
                ui::text(20., FontWeight::SEMIBOLD, ink::FULL)
                    .font_family(horizon_theme::glass::DISPLAY_FONT)
                    .child(tr("Get the game ready")),
            )
            .child(line("Horizon needs Minecraft: Java Edition's own files. They are downloaded from Mojang (about 550 MB) and prepared on this phone once. Use Wi-Fi and have about 3 GB free."))
            .child(line("Only continue if you own Minecraft: Java Edition."))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(px(10.))
                    .pt(px(4.))
                    .child(no)
                    .child(yes),
            );
        Some(
            div()
                .id("phone-question")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .p(px(20.))
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .bg(ui::scrim().opacity(0.6)),
                )
                .child(card)
                .into_any_element(),
        )
    }
}
