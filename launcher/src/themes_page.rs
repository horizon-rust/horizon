//! Settings' theme and accent colour rows (`horizon_launcher::themes`).
use super::*;
use crate::glass_ui as ui;
use crate::servers_page::Field;
use crate::theme::Night;
use gpui::{
    canvas, fill, point, size, Bounds, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Point,
};
use horizon_launcher::themes::{self, Accent};

/// An accent's name for screen readers.
fn accent_name(accent: Accent) -> &'static str {
    if accent == Accent::VIOLET {
        tr("Violet")
    } else if accent == Accent::BLUE {
        tr("Blue")
    } else if accent == Accent::TEAL {
        tr("Teal")
    } else if accent == Accent::GREEN {
        tr("Green")
    } else if accent == Accent::AMBER {
        tr("Amber")
    } else if accent == Accent::RED {
        tr("Red")
    } else if accent == Accent::PINK {
        tr("Pink")
    } else {
        tr("Custom colour")
    }
}

/// Each accent's swatch, in points.
const SWATCH: f32 = 26.;
/// The hue strip beside the swatches, in points: 0 to 360 degrees across it.
const STRIP: f32 = 120.;

impl Launcher {
    /// The theme Settings ask for, under the window's own light or dark: the player's look,
    /// under the launcher theme's sky if they picked one.
    pub(super) fn settings_theme(&self, window: &Window) -> Theme {
        let accent = self.tint.map_or(self.settings.accent, Accent::from_rgb);
        crate::theme::in_accent(&self.settings, accent, window.appearance())
    }

    /// The colour the instance gives the glass look, while the player picked neither an accent nor
    /// a launcher theme.
    pub(super) fn instance_tint(&self) -> Option<u32> {
        let own = self.settings.accent != Accent::VIOLET
            || self.settings.accent_chosen
            || themes::theme(self.settings.theme.as_deref()).is_some();
        (!own).then(|| frame::colour_of(self.selected_instance()?))?
    }

    /// Picks a launcher theme: the accent picked under the theme left is kept for it, and the
    /// new one brings back its own (`themes::starting_accent`). The page and its scroll stay.
    fn pick_theme(&mut self, id: Option<&'static str>) {
        let left = themes::accent_key(self.settings.theme.as_deref()).to_string();
        self.settings
            .theme_accents
            .insert(left, self.settings.accent);
        self.settings.theme = id.map(str::to_owned);
        self.settings.accent = themes::starting_accent(id, &self.settings.theme_accents);
        self.save_settings();
        self.restyle = true;
    }

    /// Settings' launcher theme: a card for each, drawn in its own colours (a text sample, a
    /// field and its main button) under the appearance on screen.
    pub(super) fn launcher_theme_row(&mut self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let current = themes::theme(self.settings.theme.as_deref()).map(|th| th.id);
        let mut options: Vec<(Option<&'static str>, &'static str, &'static str, Night)> = vec![(
            None,
            "Horizon",
            themes::HORIZON_DESCRIPTION,
            theme::night::NIGHT,
        )];
        options.extend(themes::THEMES.iter().map(|th| {
            let night = th.palette.copied().unwrap_or(Night {
                sky: th.sky,
                ..theme::night::NIGHT
            });
            (Some(th.id), th.name, th.description, night)
        }));
        let mut cards = div().flex().flex_wrap().gap(px(10.));
        for (id, name, about, p) in options {
            let accent = themes::starting_accent(id, &self.settings.theme_accents).rgb();
            let label = horizon_theme::glass::Glass::new(accent, 0., 0.).on_accent;
            let chosen = current == id;
            let preview = div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .p(px(10.))
                .h(px(92.))
                .rounded(px(10.))
                .bg(gpui::rgb(p.page))
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(gpui::rgb(p.ink))
                        .child(tr("Aa Text")),
                )
                .child(
                    div()
                        .h(px(14.))
                        .w_full()
                        .rounded(px(4.))
                        .bg(gpui::rgb(theme::night::over(p.card, p.card_alpha, p.page))),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .h(px(22.))
                        .w(px(64.))
                        .rounded(px(6.))
                        .bg(gpui::rgb(accent))
                        .text_size(px(12.))
                        .text_color(gpui::rgb(label))
                        .child(tr("Play")),
                );
            cards = cards.child(
                keyboard(
                    div().id(SharedString::from(format!(
                        "theme-{}",
                        id.unwrap_or(themes::HORIZON)
                    ))),
                    &t,
                )
                .flex()
                .flex_col()
                .gap(px(6.))
                .w(px(136.))
                .p(px(4.))
                .rounded(px(14.))
                .cursor_pointer()
                .when(chosen, |d| d.bg(ui::white(0.10)))
                .when(!chosen, |d| d.hover(|s| s.bg(ui::white(0.06))))
                .child(preview)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .px(px(4.))
                        .pb(px(2.))
                        .text_size(px(13.))
                        .text_color(t.ink)
                        .child(tr(name))
                        .when(chosen, |d| d.child(ui::icon("tick-02", 14., t.accent))),
                )
                .child(
                    div()
                        .px(px(4.))
                        .pb(px(2.))
                        .text_size(px(11.))
                        .line_height(px(14.))
                        .text_color(t.muted)
                        .child(tr(about)),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if themes::theme(this.settings.theme.as_deref()).map(|th| th.id) != id {
                        this.pick_theme(id);
                        cx.notify();
                    }
                })),
            );
        }
        ui::setting_row_stacked(tr("Theme"), None, cards.into_any_element())
    }

    /// The glass look's accent row (the mockup's): its seven swatches, the any-colour swatch
    /// (a click shows the hue strip under them, the browser's colour picker in the mockup) and
    /// the hex field, which takes the colour as soon as it is one.
    pub(super) fn glass_accent_row(&mut self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        self.sync_accent_hex(cx);
        let current = self.settings.accent;
        let custom = !Accent::ALL.contains(&current);
        let accent_strip_open = self.accent_strip;
        let swatch = |id: SharedString, on: bool| {
            keyboard(
                div()
                    .id(id)
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(36.))
                    .rounded(px(10.))
                    .cursor_pointer()
                    .when(on, |d| d.bg(ui::white(0.18)))
                    .when(!on, |d| d.hover(|s| s.bg(ui::white(0.08)))),
                &t,
            )
        };
        let chip = |rgb: u32| div().size(px(24.)).rounded(px(7.)).bg(gpui::rgb(rgb));
        let mut row = div().flex().flex_wrap().items_center().gap(px(4.));
        for (accent, rgb) in Accent::ALL.into_iter().zip(themes::SWATCHES) {
            let id: SharedString = format!("accent-{}", accent.name()).into();
            row = row.child(
                crate::a11y::radio(
                    id.clone(),
                    swatch(id, current == accent),
                    accent_name(accent),
                    current == accent,
                )
                .child(chip(rgb))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.settings.accent = accent;
                    this.settings.accent_chosen |= this.settings.theme.is_none();
                    this.save_settings();
                    this.restyle = true;
                    cx.notify();
                })),
            );
        }
        let custom_id: SharedString = "accent-any".into();
        row = row
            .child(
                crate::a11y::control(
                    custom_id.clone(),
                    swatch(custom_id, custom),
                    gpui::Role::Button,
                    tr("Custom colour"),
                )
                .aria_expanded(accent_strip_open)
                .child(if custom {
                    chip(current.rgb()).into_any_element()
                } else {
                    ui::icon("color-picker", 18., ui::white(0.7)).into_any_element()
                })
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.accent_strip = !this.accent_strip;
                    cx.notify();
                })),
            )
            .child(self.field(Field::AccentHex, "#6b4bff", 96., cx).ml(px(4.)));
        let control = div()
            .flex()
            .flex_col()
            .items_end()
            .gap(px(10.))
            .child(row)
            .when(self.accent_strip, |d| {
                d.child(self.hue_strip(6., &t, cx).w(px(212.)).h(px(24.)))
            });
        ui::setting_row(tr("Accent colour"), None, Some(control.into_any_element()))
    }

    /// The Performance mode row: the cheaper scene for older computers (a quarter-resolution
    /// sky, a box blur, resizes baked in the background, no frame per mouse move).
    pub(super) fn performance_row(&mut self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let on = self.settings.performance();
        ui::setting_row(
            tr("Performance mode"),
            None,
            Some(
                crate::switch("performance", on, &t)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.settings.performance = Some(!this.settings.performance());
                        // A painted theme's drifting sky follows it.
                        this.restyle = true;
                        this.save_settings();
                        cx.notify();
                    }))
                    .into_any_element(),
            ),
        )
    }

    /// Reset the look: the theme and accent go back to how Horizon ships. Language and while playing are not the look and stay.
    pub(super) fn reset_look_row(&mut self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        ui::setting_row(
            tr("Reset the launcher's look"),
            Some(
                div()
                    .child(tr("Theme and accent colour go back to how Horizon ships."))
                    .into_any_element(),
            ),
            Some(
                ui::quiet_icon(
                    "look-reset",
                    Some("refresh"),
                    tr("Reset to defaults"),
                    40.,
                    &t,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    reset_look(&mut this.settings);
                    let saved = this.save_settings();
                    titlebar::apply_appearance(window, this.settings.appearance);
                    this.accent_strip = false;
                    this.theme = this.settings_theme(window);
                    // A failed write keeps the save notice and its retry; the toast must not
                    // claim the old look is gone for good.
                    if !saved {
                        crate::glass_toast::say(tr(
                            "The launcher's look is reset for now, but it could not be saved",
                        ));
                    }
                    cx.notify();
                }))
                .into_any_element(),
            ),
        )
    }

    /// The hex field shows the accent, except while typed in: then each whole colour typed is
    /// the accent at once, as in the mockup.
    fn sync_accent_hex(&mut self, cx: &mut Context<Self>) {
        let shown = self.settings.accent.hex();
        if !self.servers.has_focus(Field::AccentHex) {
            if self.servers.value(Field::AccentHex) != shown {
                self.servers.text(Field::AccentHex).set(shown);
            }
            return;
        }
        let typed = self.servers.value(Field::AccentHex).trim();
        let hex = format!("#{}", typed.trim_start_matches('#'));
        if let Some(accent) = Accent::parse(&hex).filter(|a| *a != self.settings.accent) {
            self.settings.accent = accent;
            self.settings.accent_chosen |= self.settings.theme.is_none();
            self.save_settings();
            self.restyle = true;
            cx.notify();
        }
    }

    /// A strip of every hue: a click or a drag picks any of them, the swatches being shortcuts.
    fn hue_strip(&self, r: f32, t: &Theme, cx: &mut Context<Self>) -> Div {
        let current = self.settings.accent.hue();
        let area = self.hue_area.clone();
        let ink = t.ink;
        // Hues per painted quad: 60 of them, fine enough at this width.
        const STEPS: usize = 60;
        div()
            .relative()
            .flex_none()
            .w(px(STRIP))
            .h(px(SWATCH))
            .cursor_pointer()
            .child(
                canvas(
                    move |bounds, _, _| {
                        area.set(Some(bounds));
                        bounds
                    },
                    move |bounds, _, window, _| {
                        let width: f32 = bounds.size.width.into();
                        let step = width / STEPS as f32;
                        // Each colour is the whole strip seen through its own piece, so the end
                        // ones are round where the strip is.
                        let piece = |left: Pixels, w: Pixels, colour: Hsla, window: &mut Window| {
                            let seen = Bounds::new(
                                point(bounds.left() + left, bounds.top()),
                                size(w, bounds.size.height),
                            );
                            let mask = gpui::ContentMask { bounds: seen };
                            window.with_content_mask(Some(mask), |window| {
                                window.paint_quad(fill(bounds, colour).corner_radii(px(r)));
                            });
                        };
                        for i in 0..STEPS {
                            let left = px(step * i as f32);
                            let colour: Hsla =
                                gpui::rgb(themes::hue_colour(i as f32 * 360. / STEPS as f32))
                                    .into();
                            piece(left, px(step), colour, window);
                        }
                        if let Some(hue) = current {
                            let at = px(width * hue / 360.);
                            piece(at - px(1.5), px(3.), ink, window);
                        }
                    },
                )
                .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    this.pick_hue(ev.position, window, cx);
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                if ev.pressed_button == Some(MouseButton::Left) {
                    this.pick_hue(ev.position, window, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    this.finish_hue();
                    cx.notify();
                }),
            )
            // `on_mouse_up` fires only while the strip is hovered, so a drag released off it would
            // keep its accent in memory and never write it.
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    this.finish_hue();
                    cx.notify();
                }),
            )
    }

    /// A release ends the drag and writes `settings.json` once.
    fn finish_hue(&mut self) {
        if self.hue_dragging {
            self.hue_dragging = false;
            self.save_settings();
        }
    }

    /// The hue under the pointer, as the accent. Saving waits until the mouse comes up, so a drag
    /// writes `settings.json` once. A move that stays on the same degree changes nothing.
    fn pick_hue(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(area) = self.hue_area.get() else {
            return;
        };
        let width: f32 = area.size.width.into();
        if width <= 0. {
            return;
        }
        let across: f32 = (at.x - area.origin.x).into();
        let accent = Accent::custom(((across / width).clamp(0., 1.) * 360.).round());
        self.hue_dragging = true;
        if accent == self.settings.accent {
            return;
        }
        self.settings.accent = accent;
        self.settings.accent_chosen |= self.settings.theme.is_none();
        self.theme = self.settings_theme(window);
        cx.notify();
    }
}

/// The fields Reset the launcher's look puts back: the look only.
fn reset_look(s: &mut Settings) {
    s.appearance = Default::default();
    s.accent = Accent::VIOLET;
    s.accent_chosen = false;
    s.theme = None;
    s.theme_accents.clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reset_look_keeps_what_is_not_the_look() {
        let mut s = Settings {
            accent: Accent::custom(120.),
            theme: Some("taiga".into()),
            theme_accents: [("sunrise".to_string(), Accent::TEAL)].into(),
            language: Some(i18n::Language::French),
            game_args: "-Xmx4G".into(),
            while_playing: backend::WhilePlaying::Hide,
            ..Default::default()
        };
        reset_look(&mut s);
        assert_eq!(s.accent, Accent::VIOLET);
        assert!(s.theme_accents.is_empty());
        assert_eq!(s.theme, None);
        assert_eq!(s.language, Some(i18n::Language::French));
        assert_eq!(s.game_args, "-Xmx4G");
        assert_eq!(s.while_playing, backend::WhilePlaying::Hide);
    }
}
