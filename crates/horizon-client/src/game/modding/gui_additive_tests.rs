#![cfg(test)]
//! `DrawContext::gui_additive`: what a hook call draws between `gui_additive(true)` and
//! `gui_additive(false)` (a quad, a fill, a painted gradient) is one run of additive vertices
//! (`SRC_ALPHA, ONE`); what comes before and after stays alpha-blended. Additive blending left on
//! at the end of the call is closed when the call returns.
use horizon_client::hud::{Blend, HudBatch};
use horizon_client::text::{Style, Text};
use mod_api::client::hud_layout::GuiDraw;
use mod_api::{ComponentHoverEvent, Hooks, ModEntry};
use mod_platform::testing::with_mods;

struct Additive;
#[mod_api::__subscriptions]
impl Hooks for Additive {
    fn component_hover(
        &self,
        _: &dyn mod_api::ClientHost,
        event: &mut ComponentHoverEvent<'_>,
    ) -> mod_api::Flow {
        let draw = &mut *event.draw;
        draw.fill([0.0, 0.0, 4.0, 4.0], 0xFF11_2233);
        draw.gui_additive(true);
        draw.quad([[10.0, 10.0], [20.0, 10.0], [20.0, 20.0], [10.0, 20.0]], 0x8044_5566);
        draw.fill([30.0, 30.0, 4.0, 4.0], 0xFF77_8899);
        draw.gui_additive(false);
        draw.fill([50.0, 50.0, 4.0, 4.0], 0xFFAA_BBCC);
        draw.gui_additive(true);
        draw.gui_paint(&[GuiDraw::FillGradient { x0: 60, y0: 60, x1: 64, y1: 64, top: 0xFFFF_0000, bottom: 0xFF00_00FF }])
            .unwrap();
        // left on: closed when the call returns
        mod_api::Flow::Cancel
    }
}

#[test]
#[ignore = "daily"]
fn what_is_drawn_between_gui_additive_on_and_off_blends_additively() {
    let text = Text::from(serde_json::json!({
        "text": "x", "hover_event": { "action": "show_text", "value": "hi" }
    }));
    let style: Style = text.spans[0].style.clone();
    let mods: mod_api::Mods = vec![ModEntry::new("additive", Box::new(Additive))].into();
    let mut batch = HudBatch::scratch([320, 240]);
    with_mods(mods, || {
        crate::game::native_entity_refs::tests::with_game(|game| {
            game.component_hover_effect(&mut batch, &style, (40.0, 30.0));
        });
    });
    let runs: Vec<_> = batch.blends.iter().filter(|(_, b)| *b == Blend::AlphaAdd).collect();
    assert_eq!(runs.len(), 2, "{:?}", batch.blends);
    let at = |r: &std::ops::Range<u32>| (batch.vertices[r.start as usize].pos, r.end - r.start);
    // the quad + the fill: 6 vertices each, in one run; the plain fills around it are not in a run
    assert_eq!(at(&runs[0].0).0, [10.0, 10.0]);
    assert_eq!(runs[0].0.end - runs[0].0.start, 12);
    // the gradient left on at the end of the call
    assert_eq!(at(&runs[1].0).0, [60.0, 60.0]);
    assert_eq!(runs[1].0.end as usize, batch.vertices.len());
    let first_plain = batch.vertices[0].pos;
    assert_eq!(first_plain, [0.0, 0.0]);
}
