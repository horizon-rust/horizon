//! Small shared parts: the icons and their loader, panels, badges, and the slots that hold icons
//! downloaded at run time.
use crate::theme::{self, Theme};
use gpui::{
    div, img, prelude::*, px, svg, Div, FontWeight, Hsla, ImageSource, ObjectFit, SharedString, Svg,
};
use std::borrow::Cow;

/// The icons, served to `svg()` as `icons/<name>.svg`.
pub struct Assets;

impl gpui::AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if let Some(name) = path
            .strip_prefix("icons/glass/")
            .and_then(|p| p.strip_suffix(".svg"))
        {
            return Ok(horizon_theme::glass_icons::get(name).map(Cow::Borrowed));
        }
        let name = path
            .strip_prefix("icons/")
            .and_then(|p| p.strip_suffix(".svg"));
        Ok(name.and_then(horizon_theme::icons::get).map(Cow::Borrowed))
    }

    fn list(&self, _path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(horizon_theme::icons::ALL
            .iter()
            .map(|(name, _)| format!("icons/{name}.svg").into())
            .chain(
                horizon_theme::glass_icons::ALL
                    .iter()
                    .map(|(name, _)| format!("icons/glass/{name}.svg").into()),
            )
            .collect())
    }
}

/// A pixel icon (`horizon_theme::icons`) in `color`.
pub fn icon(name: &'static str, size: f32, color: Hsla) -> Svg {
    svg()
        .path(format!("icons/{name}.svg"))
        .flex_none()
        .size(px(size))
        .text_color(color)
}

/// Text in the pixel face: headings, navigation, buttons, badges.
pub fn pixel(size: f32, weight: FontWeight) -> Div {
    div()
        .font_family(theme::PIXEL)
        .font_weight(weight)
        .text_size(px(size))
        .line_height(px((size * 1.2).round()))
}

/// A panel: rows, cards, notices, dialogs.
pub fn panel() -> Div {
    crate::glass::plate(horizon_theme::glass::radius::POPOVER)
}

/// A small label in a block of its colour: "Runs", "Partly", a version.
pub fn badge(label: impl Into<SharedString>, color: Hsla, t: &Theme) -> Div {
    let label: SharedString = label.into();
    let label = SharedString::from(crate::i18n::tr(&label).to_string());
    let tint = if t.dark { 0.14 } else { 0.12 };
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .h(px(22.))
        .px(px(8.))
        .bg(color.opacity(tint))
        .child(div().size(px(6.)).bg(color))
        .child(
            pixel(12., FontWeight::MEDIUM)
                .text_color(color)
                .child(label),
        )
}

/// A square slot for an icon: the picture at `source` when there is one, else the first letter of
/// `name` on a raised block. Round at `r`.
pub fn slot(source: Option<ImageSource>, name: &str, size: f32, r: f32, t: &Theme) -> Div {
    // The picture lies 2 px inside, so the slot's curve takes less off its corners: this much.
    let picture = (r - 2. * std::f32::consts::SQRT_2 / (std::f32::consts::SQRT_2 - 1.)).max(0.);
    let frame = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size))
        .rounded(px(r))
        .bg(t.well);
    match source {
        Some(source) => frame.child(
            img(source)
                .size(px(size - 4.))
                .rounded(px(picture))
                .object_fit(ObjectFit::Cover),
        ),
        None => frame.bg(t.raised).child(
            pixel((size * 0.42).round(), FontWeight::BOLD)
                .text_color(t.muted)
                .child(
                    name.chars()
                        .find(|c| c.is_alphanumeric())
                        .unwrap_or('?')
                        .to_uppercase()
                        .to_string(),
                ),
        ),
    }
}
