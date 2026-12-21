//! AppleSkin's tooltip overlay: the hunger and saturation a food restores, drawn under the
//! item's tooltip lines.
//!
//! AppleSkin appends a `ClientTooltipComponent` to `ItemStack.getTooltipLines`, which vanilla
//! lays out and then asks to draw. Horizon's equivalent is a mod's own tooltip component:
//! `Hooks::tooltip_component` answers its size in GUI pixels and `Hooks::tooltip_component_draw`
//! draws it at the origin the tooltip layout gives it. Both are asked for the stack the
//! tooltip is for, so the two halves recompute the same layout from it.

use crate::food::{self, Consumable, FoodProperties, QueriedFood};
use crate::hud::{FoodIcon, MOD_ICONS, TOOLTIP_HUNGER_OUTLINE, argb, food_sprite};
use crate::settings::Preferences;
use mod_api::{ClientHost, DrawContext, ItemStack, Text};

/// `FoodOverlay.getHeight`: the hunger row, its spacing, the saturation row and three spare
/// pixels, which AppleSkin says "looks best".
pub const OVERLAY_HEIGHT: f32 = 9.0 + 1.0 + 7.0 + 3.0;

/// `TooltipOverlayHandler.FoodOutline`: how a hunger icon compares with what the food restores.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FoodOutline {
    /// The food takes hunger away (a negative nutrition, as some mods' foods have).
    Negative,
    /// The food restores more than the icon shows.
    Extra,
    /// Exactly what the icon shows; no outline is drawn.
    Normal,
    /// The food restores half of the icon.
    Partial,
    /// The food restores nothing here.
    Missing,
}

impl FoodOutline {
    /// `FoodOutline.argb`.
    pub fn argb(self) -> u32 {
        match self {
            Self::Negative => argb(1.0, 1.0, 1.0, 1.0),
            Self::Extra => argb(0.06, 0.32, 0.02, 1.0),
            Self::Normal => argb(0.0, 0.0, 0.0, 1.0),
            Self::Partial => argb(0.53, 0.21, 0.08, 1.0),
            Self::Missing => argb(0.62, 0.0, 0.0, 0.5),
        }
    }

    /// `FoodOutline.get(modifiedFoodHunger, defaultFoodHunger, i)` for the icon at half-shank
    /// `i` (`0, 2, 4, ...`).
    pub fn get(modified_food_hunger: i32, default_food_hunger: i32, i: i32) -> Self {
        if modified_food_hunger < 0 {
            Self::Negative
        } else if modified_food_hunger > default_food_hunger && default_food_hunger <= i {
            Self::Extra
        } else if modified_food_hunger > i + 1 || default_food_hunger == modified_food_hunger {
            Self::Normal
        } else if modified_food_hunger == i + 1 {
            Self::Partial
        } else {
            Self::Missing
        }
    }
}

/// `TooltipOverlayHandler.FoodOverlay`: the component's measurements and what it draws.
#[derive(Clone, Debug, PartialEq)]
pub struct FoodOverlay {
    pub default_food: FoodProperties,
    pub modified_food: FoodProperties,
    pub consumable: Consumable,
    /// 9-pixel icons across, or 1 next to a `x<n>` label.
    pub hunger_bars: i32,
    /// `x<n>` when there are more than ten hunger icons' worth.
    pub hunger_bars_text: Option<String>,
    /// 7-pixel icons across, or 1 next to a `x<n>` label.
    pub saturation_bars: i32,
    /// `x<n>` when there are more than ten saturation icons' worth, or none at all.
    pub saturation_bars_text: Option<String>,
}

impl FoodOverlay {
    /// `new FoodOverlay(...)`: the bars the food's default and restored values need.
    pub fn new(
        default_food: FoodProperties,
        modified_food: FoodProperties,
        consumable: Consumable,
    ) -> Self {
        let biggest_hunger = default_food.nutrition.max(modified_food.nutrition);
        let biggest_saturation_increment = if default_food.saturation > modified_food.saturation {
            default_food.saturation
        } else {
            modified_food.saturation
        };
        let mut hunger_bars = (biggest_hunger.abs() as f32 / 2.0).ceil() as i32;
        let mut hunger_bars_text = None;
        if hunger_bars > 10 {
            let sign = if biggest_hunger < 0 { -1 } else { 1 };
            hunger_bars_text = Some(format!("x{}", sign * hunger_bars));
            hunger_bars = 1;
        }
        let mut saturation_bars = (biggest_saturation_increment.abs() / 2.0).ceil() as i32;
        let mut saturation_bars_text = None;
        if saturation_bars > 10 || saturation_bars == 0 {
            let sign = if biggest_saturation_increment < 0.0 {
                -1
            } else {
                1
            };
            saturation_bars_text = Some(format!("x{}", sign * saturation_bars));
            saturation_bars = 1;
        }
        Self {
            default_food,
            modified_food,
            consumable,
            hunger_bars,
            hunger_bars_text,
            saturation_bars,
            saturation_bars_text,
        }
    }

    /// `shouldRenderHungerBars`: a food that restores no hunger has no overlay at all.
    pub fn should_render_hunger_bars(&self) -> bool {
        self.hunger_bars > 0
    }

    /// `getWidth(Font)`: the wider of the two rows, `x<n>` labels included at their
    /// unscaled width, as AppleSkin measures them.
    pub fn width(&self, host: &dyn ClientHost) -> i32 {
        let label_width = |text: &Option<String>| {
            text.as_ref().map_or(0, |text| {
                host.text_width(&Text::literal(text.as_str())).unwrap_or(0)
            })
        };
        let hunger = self.hunger_bars * 9 + label_width(&self.hunger_bars_text);
        let saturation = self.saturation_bars * 7 + label_width(&self.saturation_bars_text);
        hunger.max(saturation)
    }
}

/// Whether the tooltip overlay shows for this hover: AppleSkin's `shouldShowTooltip`, after
/// the game's own checks (a stack that hides its tooltip never reaches the hook).
pub fn shows(host: &dyn ClientHost, stack: &ItemStack, prefs: &Preferences) -> bool {
    // The tooltip hook is asked for the stack it is drawing, which is never the empty one.
    let shift = host.is_key_down("key.keyboard.left.shift")
        || host.is_key_down("key.keyboard.right.shift");
    if !((prefs.show_food_values_in_tooltip && shift) || prefs.show_food_values_in_tooltip_always)
    {
        return false;
    }
    food::is_food(stack, host)
}

/// The component's size for `stack`, or `None` for no component.
pub fn component_size(
    host: &dyn ClientHost,
    stack: &ItemStack,
    prefs: &Preferences,
) -> Option<[f32; 2]> {
    let overlay = overlay_of(&query(host, stack, prefs)?);
    Some([overlay.width(host) as f32, OVERLAY_HEIGHT])
}

/// The layout of one queried food.
fn overlay_of(food: &QueriedFood) -> FoodOverlay {
    FoodOverlay::new(food.default_food, food.modified_food, food.consumable.clone())
}

/// `TooltipOverlayHandler.onRenderTooltip`: both rows, right to left so the icons face the
/// way vanilla's do.
pub fn draw_component(
    host: &dyn ClientHost,
    draw: &mut dyn DrawContext,
    stack: &ItemStack,
    origin: [f32; 2],
    prefs: &Preferences,
) {
    let Some(food) = query(host, stack, prefs) else {
        return;
    };
    let overlay = overlay_of(&food);
    let rotten = food::is_rotten(&overlay.consumable, host);
    let (x0, y0) = (origin[0], origin[1]);

    // The hunger row: empty icons, the outline of what the food restores, the default food
    // faded, then the restored food solid.
    let default_hunger = overlay.default_food.nutrition;
    let modified_hunger = overlay.modified_food.nutrition;
    let mut x = x0 + ((overlay.hunger_bars - 1) * 9) as f32;
    let mut i = 0;
    while i < overlay.hunger_bars * 2 {
        let at = [x, y0, 9.0, 9.0];
        let _ = draw.sprite(food_sprite(false, FoodIcon::Empty), [0.0, 0.0, 9.0, 9.0], at, None);
        let outline = FoodOutline::get(modified_hunger, default_hunger, i);
        if outline != FoodOutline::Normal {
            let _ = draw.sprite(
                TOOLTIP_HUNGER_OUTLINE,
                [0.0, 0.0, 9.0, 9.0],
                at,
                Some(outline.argb()),
            );
        }
        let default_half = default_hunger - 1 == i;
        let default_icon = if default_half {
            FoodIcon::Half
        } else {
            FoodIcon::Full
        };
        let faded = argb(1.0, 1.0, 1.0, 0.25);
        let _ = draw.sprite(food_sprite(rotten, default_icon), [0.0, 0.0, 9.0, 9.0], at, Some(faded));
        if modified_hunger > i {
            let modified_half = modified_hunger - 1 == i;
            let modified_icon = if modified_half {
                FoodIcon::Half
            } else {
                FoodIcon::Full
            };
            let _ = draw.sprite(
                food_sprite(rotten, modified_icon),
                [0.0, 0.0, 9.0, 9.0],
                at,
                None,
            );
        }
        x -= 9.0;
        i += 2;
    }
    if let Some(text) = &overlay.hunger_bars_text {
        x += 18.0;
        // AppleSkin translates to `x`, scales by 0.75 and draws at (2, 2).
        draw.text_scaled(
            text,
            [x + 2.0 * 0.75, y0 + 2.0 * 0.75],
            0xFFAAAAAA,
            true,
            0.75,
        );
    }

    // The saturation row, ten pixels lower: 7-pixel arcs, faded past the food's own
    // saturation, brown when the food takes saturation away.
    let modified_saturation_increment = overlay.modified_food.saturation;
    let absolute_increment = modified_saturation_increment.abs();
    let y = y0 + 10.0;
    let mut x = x0 + ((overlay.saturation_bars - 1) * 7) as f32;
    let mut i = 0;
    while i < overlay.saturation_bars * 2 {
        let effective = (absolute_increment - i as f32) / 2.0;
        let faded = absolute_increment <= i as f32;
        let color = if faded {
            argb(1.0, 1.0, 1.0, 0.5)
        } else {
            argb(1.0, 1.0, 1.0, 1.0)
        };
        let u = if effective >= 1.0 {
            21
        } else if effective > 0.5 {
            14
        } else if effective > 0.25 {
            7
        } else if effective > 0.0 {
            0
        } else {
            28
        };
        let v = if modified_saturation_increment >= 0.0 {
            27
        } else {
            34
        };
        let _ = draw.sprite(
            MOD_ICONS,
            [u as f32, v as f32, 7.0, 7.0],
            [x, y, 7.0, 7.0],
            Some(color),
        );
        x -= 7.0;
        i += 2;
    }
    if let Some(text) = &overlay.saturation_bars_text {
        x += 14.0;
        draw.text_scaled(
            text,
            [x + 2.0 * 0.75, y + 1.0 * 0.75],
            0xFFAAAAAA,
            true,
            0.75,
        );
    }
}

/// The tooltip's food, or `None` when the overlay is off or the stack is not food.
pub fn query(
    host: &dyn ClientHost,
    stack: &ItemStack,
    prefs: &Preferences,
) -> Option<QueriedFood> {
    if !shows(host, stack, prefs) {
        return None;
    }
    food::query(stack, host)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn food(default_nutrition: i32, modified_nutrition: i32, saturation: f32) -> FoodOverlay {
        FoodOverlay::new(
            FoodProperties {
                nutrition: default_nutrition,
                saturation,
                can_always_eat: false,
            },
            FoodProperties {
                nutrition: modified_nutrition,
                saturation,
                can_always_eat: false,
            },
            Consumable::default(),
        )
    }

    /// A steak into a full bar: eight hunger icons, and ten saturation icons at most.
    #[test]
    fn bars_cover_the_food() {
        let overlay = food(8, 8, 12.8);
        assert_eq!(overlay.hunger_bars, 4);
        assert_eq!(overlay.hunger_bars_text, None);
        assert_eq!(overlay.saturation_bars, 7);
        assert_eq!(overlay.saturation_bars_text, None);
        assert!(overlay.should_render_hunger_bars());
    }

    /// More than ten icons' worth collapses to one icon and an `x<n>` label.
    #[test]
    fn more_than_ten_icons_gets_a_label() {
        let overlay = food(0, 40, 0.0);
        assert_eq!(overlay.hunger_bars, 1);
        assert_eq!(overlay.hunger_bars_text.as_deref(), Some("x20"));
        // No saturation at all is `x0` rather than nothing.
        assert_eq!(overlay.saturation_bars, 1);
        assert_eq!(overlay.saturation_bars_text.as_deref(), Some("x0"));
    }

    /// A food that restores no hunger draws no overlay.
    #[test]
    fn no_hunger_no_overlay() {
        let overlay = food(-2, -2, 0.0);
        assert_eq!(overlay.hunger_bars, 0);
        assert!(!overlay.should_render_hunger_bars());
    }

    /// `FoodOutline.get` at the icon boundaries of a food that restores one shank more.
    #[test]
    fn outlines_mark_what_the_food_restores() {
        // Default 4, restored 6: icons at 0, 2, 4, 6.
        assert_eq!(FoodOutline::get(6, 4, 0), FoodOutline::Normal);
        assert_eq!(FoodOutline::get(6, 4, 2), FoodOutline::Normal);
        assert_eq!(FoodOutline::get(6, 4, 4), FoodOutline::Partial);
        assert_eq!(FoodOutline::get(6, 4, 6), FoodOutline::Extra);
        assert_eq!(FoodOutline::get(-1, 4, 0), FoodOutline::Negative);
        // The restored amount below the default food: the icons past it are missing.
        assert_eq!(FoodOutline::get(2, 8, 4), FoodOutline::Missing);
    }
}
