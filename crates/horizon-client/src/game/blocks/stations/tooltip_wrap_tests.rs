//! `Tooltip.createForItem` wraps an item's lines at 170 pixels unless its `tooltip_display` has
//! `split_lines` false; a trade offer, a text component's item and the creative search do not.
use super::*;
use horizon_core::nbt::Tag;
use mod_api::{ClientHost, Flow, Hooks, ModEntry, RenderTooltipPreEvent};
use std::sync::{Arc, Mutex};

const NAME: &str = "This is a very long custom item name that vanilla wraps over several lines";

/// The elements each tooltip was drawn with.
#[derive(Clone, Default)]
struct Drawn(Arc<Mutex<Vec<TooltipElement>>>);
#[mod_api::__subscriptions]
impl Hooks for Drawn {
    fn render_tooltip_pre(
        &self,
        _: &dyn ClientHost,
        event: &mut RenderTooltipPreEvent<'_>,
    ) -> Flow {
        *self.0.lock().unwrap() = event.elements.to_vec();
        Flow::Continue
    }
}

impl Drawn {
    fn lines(&self) -> Vec<horizon_client::text::Text> {
        let elements = std::mem::take(&mut *self.0.lock().unwrap());
        elements
            .into_iter()
            .filter_map(|element| match element {
                TooltipElement::Text(text, _) => Some(text.try_into_engine(&()).unwrap()),
                TooltipElement::Image(_) => None,
            })
            .collect()
    }
}

fn stick(name: &str) -> ItemStack {
    let mut stack = ItemStack::new("minecraft:stick", 1);
    stack.data_mut().custom_name = Some(Tag::String(name.into()));
    stack
}

#[test]
#[ignore = "daily"]
fn an_items_long_lines_wrap_unless_its_display_keeps_them_whole() {
    let drawn = Drawn::default();
    let mods = vec![ModEntry::new("tooltip_wrap", Box::new(drawn.clone()))].into();
    mod_platform::testing::with_mods(mods, || {
        crate::game::native_entity_refs::tests::with_game(|game| {
            let mut batch = HudBatch::scratch([640, 480]);
            let long = stick(NAME);
            game.draw_stack_tooltip(&mut batch, &long, 10.0, 20.0);
            let lines = drawn.lines();
            assert!(lines.len() > 1, "{} line", lines.len());
            let font = &game.gui.atlas.font;
            assert!(lines.iter().all(|line| font.width_text(line) <= 170.0));
            let words: Vec<_> = lines.iter().map(|line| line.plain()).collect();
            assert_eq!(words.join(" "), NAME);

            // The gap follows the whole title: another line comes after all of them.
            let title = lines.len();
            let rest = (horizon_client::text::Text::literal("Rest"), u32::MAX);
            let named = game.stack_tooltip_lines(&long, false, false);
            let (elements, title_lines) = game
                .gather_tooltip(
                    &long,
                    vec![named[0].clone(), rest],
                    Vec::new(),
                    (640.0, 480.0),
                    true,
                )
                .unwrap();
            assert_eq!((elements.len(), title_lines), (title + 1, title));

            game.draw_stack_tooltip(&mut batch, &stick("Short name"), 10.0, 20.0);
            assert_eq!(drawn.lines().len(), 1);

            let mut whole = long.clone();
            whole.data_mut().set_other(
                "minecraft:tooltip_display",
                Some(Tag::compound([("split_lines", Tag::Byte(0))])),
            );
            game.draw_stack_tooltip(&mut batch, &whole, 10.0, 20.0);
            assert_eq!(drawn.lines().len(), 1, "split_lines is false");

            game.draw_unsplit_stack_tooltip(&mut batch, &long, 10.0, 20.0);
            assert_eq!(
                drawn.lines().len(),
                1,
                "a trade offer or a hovered component"
            );

            let indexed = game.creative_search_tooltip_lines(&long);
            assert!(indexed.iter().any(|line| line == NAME), "{indexed:?}");
        });
    });
}
