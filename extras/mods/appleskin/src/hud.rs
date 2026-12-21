//! The HUD overlays: exhaustion under the hunger bar, the saturation bar, the hunger and
//! saturation a held food would restore, and the estimated health it would bring back.
//!
//! AppleSkin hooks vanilla's `Hud.extractFood` and `Hud.extractHearts` and draws over the
//! rows they laid out. Horizon has no per-row hook, and its `health_hud` hook replaces the
//! complete row draw list, so the port splits the same work another way:
//!
//! * `HudState::frame` is filled from the health rows' own inputs (`health_hud`, answered
//!   with `None` so Horizon still draws armour, hearts, food and air). That gives the port
//!   the exact tick count, health, hunger, saturation and hardcore flag the rows were
//!   drawn from, and the GUI size.
//! * `draw_exhaustion_underlay` runs in `gui_layer_pre` for `minecraft:player_health`: the
//!   progress bar draws *behind* the hunger icons, as AppleSkin's `HEAD` injection into
//!   `extractFood` draws it.
//! * `draw_overlays` runs in `gui_layer_post` for the same layer: the saturation, hunger and
//!   estimated-health icons draw on top of the row, as AppleSkin's `RETURN` injections do.
//!
//! The geometry, the flash cycle and the jittered offsets are ported line for line from
//! `HUDOverlayHandler.java`; the sprite ids are AppleSkin's `TextureHelper`.

use crate::food::{self, ConsumableFood, QueriedFood};
use crate::random::LegacyRandom;
use crate::settings::Preferences;
use mod_api::DrawContext;

/// AppleSkin's own icon sheet (`textures/icons.png`): the saturation arcs at `v = 0`, the
/// exhaustion bar at `v = 18`, the small 7-pixel saturation arcs at `v = 27` and `v = 34`.
pub const MOD_ICONS: &str = "appleskin:gui/icons";
/// `appleskin:tooltip_hunger_outline`, the tinted border of the tooltip's hunger icons.
pub const TOOLTIP_HUNGER_OUTLINE: &str = "appleskin:gui/tooltip_hunger_outline";

/// A 9x9 GUI sprite's whole area: `src` for `DrawContext::sprite`.
const SRC_9: [f32; 4] = [0.0, 0.0, 9.0, 9.0];

/// `TextureHelper.FoodType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FoodIcon {
    Empty,
    Half,
    Full,
}

/// `TextureHelper.HeartType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeartIcon {
    Container,
    Full,
    Half,
}

/// `TextureHelper.getFoodTexture`: vanilla's hunger sprites, the `_hunger` set for rotten food.
pub fn food_sprite(rotten: bool, kind: FoodIcon) -> &'static str {
    match (rotten, kind) {
        (false, FoodIcon::Empty) => "minecraft:hud/food_empty",
        (false, FoodIcon::Half) => "minecraft:hud/food_half",
        (false, FoodIcon::Full) => "minecraft:hud/food_full",
        (true, FoodIcon::Empty) => "minecraft:hud/food_empty_hunger",
        (true, FoodIcon::Half) => "minecraft:hud/food_half_hunger",
        (true, FoodIcon::Full) => "minecraft:hud/food_full_hunger",
    }
}

/// `TextureHelper.getHeartTexture`: vanilla's heart sprites, the hardcore set for a hardcore
/// world.
pub fn heart_sprite(hardcore: bool, kind: HeartIcon) -> &'static str {
    match (hardcore, kind) {
        (false, HeartIcon::Container) => "minecraft:hud/heart/container",
        (false, HeartIcon::Full) => "minecraft:hud/heart/full",
        (false, HeartIcon::Half) => "minecraft:hud/heart/half",
        (true, HeartIcon::Container) => "minecraft:hud/heart/container_hardcore",
        (true, HeartIcon::Full) => "minecraft:hud/heart/hardcore_full",
        (true, HeartIcon::Half) => "minecraft:hud/heart/hardcore_half",
    }
}

/// `ColorHelper.argbFromRGBA`: straight-alpha ARGB, each channel truncated as Java's
/// `Mth.floor(value * 255.0)` truncates it.
pub fn argb(r: f32, g: f32, b: f32, a: f32) -> u32 {
    let channel = |value: f32| ((value * 255.0).floor() as i64 & 0xFF) as u32;
    (channel(a) << 24) | (channel(r) << 16) | (channel(g) << 8) | channel(b)
}

/// `IntPoint`: one icon's offset from its row's origin.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IntPoint {
    pub x: i32,
    pub y: i32,
}

/// One HUD frame's status-row inputs, from `HealthInputs` and the row layout.
#[derive(Clone, Copy, Debug, Default)]
pub struct Frame {
    /// `HealthInputs.tick`: `Hud.tickCount`, the counter the row's jitter is seeded with.
    pub tick: i32,
    pub health: f32,
    pub max_health: f32,
    pub absorption: f32,
    pub food: i32,
    pub saturation: f32,
    pub exhaustion: f32,
    pub hardcore: bool,
    /// `HealthInputs.vehicle_hearts`: the mount's heart row, which keeps the player's row off.
    pub vehicle_hearts: i32,
    /// `HudStatusLayout.show_food_while_riding`, applied: the hunger row draws this frame.
    pub show_food: bool,
    /// `HudStatusFacts.can_hurt_player`: the heart row draws this frame.
    pub can_hurt_player: bool,
    /// The level's difficulty is `peaceful`.
    pub peaceful: bool,
    pub poison: bool,
    pub wither: bool,
    pub regeneration: bool,
    /// The `natural_regeneration` game rule as the server last reported it.
    pub natural_regeneration: bool,
    pub width: i32,
    pub height: i32,
}

impl Frame {
    /// `Hud.extractHearts`' `left`: the first heart's column.
    pub fn left(&self) -> i32 {
        self.width / 2 - 91
    }

    /// `Hud.extractFood`'s `right`: the last hunger icon's column.
    pub fn right(&self) -> i32 {
        self.width / 2 + 91
    }

    /// `Hud.extractFood`'s `top`: the row's first line.
    pub fn top(&self) -> i32 {
        self.height - 39
    }
}

/// `HUDOverlayHandler`'s flashing alpha: a triangle wave from -0.5 to 1.5, clamped to 0..1
/// and scaled by the player's `maxHudOverlayFlashAlpha`.
#[derive(Clone, Copy, Debug)]
pub struct Flash {
    unclamped: f32,
    pub alpha: f32,
    dir: i8,
}

impl Default for Flash {
    fn default() -> Self {
        Self {
            unclamped: 0.0,
            alpha: 0.0,
            dir: 1,
        }
    }
}

impl Flash {
    /// `onClientTick`: one step of the wave, then the alpha the icons draw with.
    pub fn advance(&mut self, max_alpha: f32) {
        self.unclamped += f32::from(self.dir) * 0.125;
        if self.unclamped >= 1.5 {
            self.dir = -1;
        } else if self.unclamped <= -0.5 {
            self.dir = 1;
        }
        self.alpha = self.unclamped.clamp(0.0, 1.0) * max_alpha.clamp(0.0, 1.0);
    }

    /// `resetFlash`: no food in hand, so nothing flashes.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// `OffsetsCache`: where each hunger and heart icon sits, regenerated once a tick from the
/// same generator and seed vanilla uses, so the overlays shake with the row.
#[derive(Clone, Debug, Default)]
pub struct OffsetsCache {
    food: Vec<IntPoint>,
    health: Vec<IntPoint>,
    last_tick: i32,
    generated: bool,
}

/// Vanilla's `Hud` keeps ten hunger icons and ten hearts a row.
const PREFER_HEALTH_BARS: i32 = 10;
const PREFER_FOOD_BARS: i32 = 10;

impl OffsetsCache {
    /// `OffsetsCache.generate`: both rows together, because the hearts' draws move the
    /// generator the hunger icons' jitter is taken from.
    fn generate(&mut self, frame: &Frame, show_vanilla_animations: bool) {
        let max_health = frame.max_health;
        let absorption_health = frame.absorption.ceil();
        let mut health_bars = ((max_health + absorption_health) / 2.0).ceil() as i32;
        // Vanilla draws no hearts at all when the count overflows; a few thousand heart rows
        // are no reason to lay out that many either.
        if !(0..=1000).contains(&health_bars) {
            health_bars = 0;
        }
        let health_rows = (health_bars as f32 / PREFER_HEALTH_BARS as f32).ceil() as i32;
        let health_row_height = (10 - (health_rows - 2)).max(3);
        let mut animated_health = false;
        let mut animated_food = false;
        if show_vanilla_animations {
            animated_food = frame.saturation <= 0.0 && frame.tick % (frame.food * 3 + 1) == 0;
            // Vanilla's heartbeat: the shake a nearly dead player's hearts take.
            animated_health = frame.health.ceil() <= 4.0;
        }
        // `random.setSeed((long) (guiTicks * 312871))`: the multiplication is an `int` one in
        // Java, so it wraps at 32 bits before it is widened, and vanilla's jitter follows the
        // wrapped seed. The engine's own `Hud` seeds the same way.
        let mut random = LegacyRandom::new(i64::from(frame.tick.wrapping_mul(312_871)));
        self.health.clear();
        self.health.resize(health_bars.max(0) as usize, IntPoint::default());
        self.food.resize(PREFER_FOOD_BARS as usize, IntPoint::default());
        // Hearts: right to left, ten a row, rows stacked upward.
        for i in (0..health_bars).rev() {
            let row = ((i + 1) as f32 / PREFER_HEALTH_BARS as f32).ceil() as i32 - 1;
            let x = i % PREFER_HEALTH_BARS * 8;
            let mut y = -(row * health_row_height);
            if animated_health {
                y += random.next_int_bound(2);
            }
            self.health[i as usize] = IntPoint { x, y };
        }
        // Hunger: one row, right to left.
        for i in 0..PREFER_FOOD_BARS {
            let x = -(i * 8) - 9;
            let mut y = 0;
            if animated_food {
                y += random.next_int_bound(3) - 1;
            }
            self.food[i as usize] = IntPoint { x, y };
        }
        self.last_tick = frame.tick;
        self.generated = true;
    }

    /// `healthBarOffsets`: the hearts' offsets for this tick, empty when vanilla draws no
    /// hearts, which AppleSkin treats as "no estimated health overlay".
    pub fn health(&mut self, frame: &Frame, show_vanilla_animations: bool) -> &[IntPoint] {
        self.refresh(frame, show_vanilla_animations);
        &self.health
    }

    /// `foodBarOffsets`: the hunger icons' offsets for this tick.
    pub fn food(&mut self, frame: &Frame, show_vanilla_animations: bool) -> &[IntPoint] {
        self.refresh(frame, show_vanilla_animations);
        &self.food
    }

    fn refresh(&mut self, frame: &Frame, show_vanilla_animations: bool) {
        if !self.generated || frame.tick != self.last_tick {
            self.generate(frame, show_vanilla_animations);
        }
    }
}

/// The overlays' state between frames: the flash, the cached offsets, the held food and what
/// the server synced.
#[derive(Debug)]
pub struct HudState {
    pub flash: Flash,
    pub offsets: OffsetsCache,
    /// `HeldFoodCache`: the held food and the tick it was queried on.
    held: Option<QueriedFood>,
    held_tick: i32,
    /// `FoodHelper.isRotten` of the held food, read where the host could answer it.
    held_rotten: bool,
    /// What the server last sent: the saturation vanilla does not sync on its own, the
    /// exhaustion it never syncs, and the `natural_regeneration` rule.
    pub sync: crate::sync::ClientSync,
    /// This tick's options.
    pub prefs: Preferences,
}

impl Default for HudState {
    fn default() -> Self {
        Self {
            flash: Flash::default(),
            offsets: OffsetsCache::default(),
            held: None,
            held_tick: 0,
            held_rotten: false,
            sync: crate::sync::ClientSync::default(),
            prefs: Preferences::default(),
        }
    }
}

impl HudState {
    /// `onClientTick`: the flash's next step. AppleSkin ticks this with the game, whatever
    /// the HUD shows.
    pub fn tick(&mut self) {
        self.flash.advance(self.prefs.max_hud_overlay_flash_alpha);
    }

    /// The saturation to draw: the server's when it synced one, else the client's own.
    pub fn saturation(&self, frame: &Frame) -> f32 {
        self.sync.saturation.unwrap_or(frame.saturation)
    }

    /// The exhaustion to draw: the server's when it synced one, else the client's own.
    pub fn exhaustion(&self, frame: &Frame) -> f32 {
        self.sync.exhaustion.unwrap_or(frame.exhaustion)
    }

    /// `HeldFoodCache.result`: the food the player is about to eat, if any. Cached per tick,
    /// as AppleSkin caches it.
    pub fn held_food(
        &mut self,
        frame: &Frame,
        main_hand: Option<&mod_api::ItemStack>,
        off_hand: Option<&mod_api::ItemStack>,
        host: &dyn mod_api::Host,
    ) -> Option<&QueriedFood> {
        if frame.tick != self.held_tick {
            self.query_held(frame, main_hand, off_hand, host);
            self.held_tick = frame.tick;
        }
        self.held.as_ref()
    }

    /// `HeldFoodCache.query`: the main hand's food, or the off hand's when the main hand's
    /// would not be eaten and the player asked for off-hand overlays.
    fn query_held(
        &mut self,
        frame: &Frame,
        main_hand: Option<&mod_api::ItemStack>,
        off_hand: Option<&mod_api::ItemStack>,
        host: &dyn mod_api::Host,
    ) {
        let mut stack = main_hand;
        let mut queried = stack.and_then(|stack| food::query(stack, host));
        let mut can_consume = queried
            .as_ref()
            .is_some_and(|food| food::can_consume(&food.modified_food, frame.food));
        if self.prefs.show_food_values_hud_overlay_when_offhand && !can_consume {
            stack = off_hand;
            queried = stack.and_then(|stack| food::query(stack, host));
            can_consume = queried
                .as_ref()
                .is_some_and(|food| food::can_consume(&food.modified_food, frame.food));
        }
        // `local_held_stack` answers None for an empty hand, so holding something is
        // `is_some` alone.
        let shows = stack.is_some() && can_consume;
        if !shows {
            // AppleSkin resets the flash the moment nothing would draw.
            self.flash.reset();
        }
        self.held_rotten = queried
            .as_ref()
            .is_some_and(|food| food::is_rotten(&food.consumable, host));
        self.held = if shows { queried } else { None };
    }

    /// `onPreRenderFood`: the exhaustion bar behind the hunger row, when the hunger row
    /// draws. AppleSkin's `alpha` argument is unused, so neither is one here.
    pub fn draw_exhaustion_underlay(&self, draw: &mut dyn DrawContext, frame: &Frame) {
        if !self.prefs.show_food_exhaustion_hud_underlay || !frame.show_food {
            return;
        }
        let ratio = (self.exhaustion(frame) / food::MAX_EXHAUSTION).clamp(0.0, 1.0);
        let width = (ratio * 81.0) as i32;
        if width <= 0 {
            return;
        }
        let height = 9;
        let color = argb(1.0, 1.0, 1.0, 0.75);
        let (right, top) = (frame.right(), frame.top());
        let _ = draw.sprite(
            MOD_ICONS,
            [
                (81 - width) as f32,
                18.0,
                width as f32,
                height as f32,
            ],
            [
                (right - width) as f32,
                top as f32,
                width as f32,
                height as f32,
            ],
            Some(color),
        );
    }

    /// `onRenderFood` and `onRenderHealth`: everything drawn over the rows.
    pub fn draw_overlays(&mut self, draw: &mut dyn DrawContext, frame: &Frame) {
        if !self.prefs.shows_any_hud_overlay() {
            return;
        }
        let held = self.held.clone();
        let saturated = self.saturation(frame);
        // Hearts draw before the hunger row in vanilla, so the estimated health is laid out
        // first and takes the hearts' offsets.
        if self.prefs.show_food_health_hud_overlay
            && frame.can_hurt_player
            && held.is_some()
            && self.shows_estimated_health(frame)
        {
            let food = held.as_ref().expect("held food was checked");
            let increment = food::estimated_health_increment(
                frame.health,
                frame.max_health,
                frame.food,
                saturated,
                self.exhaustion(frame),
                self.sync.natural_regeneration(),
                &ConsumableFood {
                    food: food.modified_food,
                    consumable: food.consumable.clone(),
                },
            );
            let modified_health = (frame.health + increment).min(frame.max_health);
            if frame.health < modified_health {
                let health_offsets =
                    self.offsets
                        .health(frame, self.prefs.show_vanilla_animations_overlay)
                        .to_vec();
                self.draw_health(draw, frame, &health_offsets, modified_health);
            }
        }
        if !frame.show_food {
            return;
        }
        let food_offsets = self
            .offsets
            .food(frame, self.prefs.show_vanilla_animations_overlay)
            .to_vec();
        if self.prefs.show_saturation_hud_overlay {
            self.draw_saturation(draw, frame, &food_offsets, saturated, 0.0, 1.0);
        }
        let Some(food) = held else {
            return;
        };
        if self.prefs.show_food_values_hud_overlay {
            self.draw_hunger(
                draw,
                frame,
                &food_offsets,
                food.modified_food.nutrition,
                self.held_rotten,
            );
            let new_food_value = frame.food + food.modified_food.nutrition;
            let new_saturation_value = saturated + food.modified_food.saturation;
            if self.prefs.show_saturation_hud_overlay {
                let gained = if new_saturation_value > new_food_value as f32 {
                    new_food_value as f32 - saturated
                } else {
                    food.modified_food.saturation
                };
                self.draw_saturation(
                    draw,
                    frame,
                    &food_offsets,
                    saturated,
                    gained,
                    self.flash.alpha,
                );
            }
        }
    }

    /// `shouldShowEstimatedHealth`: no overlay in peaceful, at 18 or more hunger, or while an
    /// effect makes the player's health move on its own.
    fn shows_estimated_health(&mut self, frame: &Frame) -> bool {
        if !self.prefs.show_food_health_hud_overlay {
            return false;
        }
        // Offsets are sized to zero intentionally to disable the overlay when the heart row
        // is not drawn, as vanilla would draw no hearts at all.
        if self
            .offsets
            .health(frame, self.prefs.show_vanilla_animations_overlay)
            .is_empty()
        {
            return false;
        }
        if frame.peaceful {
            return false;
        }
        if frame.food >= 18 {
            return false;
        }
        if frame.poison || frame.wither || frame.regeneration {
            return false;
        }
        true
    }

    /// `drawSaturationOverlay`: 9x9 arcs along the hunger row, brighter the more saturation a
    /// shank still holds.
    fn draw_saturation(
        &self,
        draw: &mut dyn DrawContext,
        frame: &Frame,
        offsets: &[IntPoint],
        saturation_level: f32,
        saturation_gained: f32,
        alpha: f32,
    ) {
        if saturation_level + saturation_gained < 0.0 {
            return;
        }
        let color = argb(1.0, 1.0, 1.0, alpha);
        let modified = (saturation_level + saturation_gained).clamp(0.0, 20.0);
        let end = (modified / 2.0).ceil() as i32;
        // When only the gained part draws, it starts where the current saturation ends.
        let start = if saturation_gained != 0.0 {
            (saturation_level / 2.0).max(0.0) as i32
        } else {
            0
        };
        let (right, top) = (frame.right(), frame.top());
        for i in start..end {
            let offset = offsets.get(i as usize).copied().unwrap_or_default();
            let effective = modified / 2.0 - i as f32;
            let u = if effective >= 1.0 {
                3 * 9
            } else if effective > 0.5 {
                2 * 9
            } else if effective > 0.25 {
                9
            } else {
                0
            };
            let _ = draw.sprite(
                MOD_ICONS,
                [u as f32, 0.0, 9.0, 9.0],
                [
                    (right + offset.x) as f32,
                    (top + offset.y) as f32,
                    9.0,
                    9.0,
                ],
                Some(color),
            );
        }
    }

    /// `drawHungerOverlay`: the faint empty icon behind the hunger the food would restore,
    /// then the restored icons themselves, flashing.
    fn draw_hunger(
        &self,
        draw: &mut dyn DrawContext,
        frame: &Frame,
        offsets: &[IntPoint],
        hunger_restored: i32,
        rotten: bool,
    ) {
        if hunger_restored <= 0 {
            return;
        }
        let alpha = self.flash.alpha;
        let color = argb(1.0, 1.0, 1.0, alpha);
        let background = argb(1.0, 1.0, 1.0, alpha * 0.25);
        let modified_food = (frame.food + hunger_restored).clamp(0, 20);
        let start = (frame.food / 2).max(0);
        let end = (modified_food as f32 / 2.0).ceil() as i32;
        let (right, top) = (frame.right(), frame.top());
        for i in start..end {
            let offset = offsets.get(i as usize).copied().unwrap_or_default();
            let dst = [
                (right + offset.x) as f32,
                (top + offset.y) as f32,
                9.0,
                9.0,
            ];
            let _ = draw.sprite(food_sprite(rotten, FoodIcon::Empty), SRC_9, dst, Some(background));
            let half = i * 2 + 1 == modified_food;
            let icon = if half { FoodIcon::Half } else { FoodIcon::Full };
            let _ = draw.sprite(food_sprite(rotten, icon), SRC_9, dst, Some(color));
        }
    }

    /// `drawHealthOverlay`: the faint container hearts behind the health the food would bring
    /// back, then the hearts themselves, flashing.
    fn draw_health(
        &self,
        draw: &mut dyn DrawContext,
        frame: &Frame,
        offsets: &[IntPoint],
        modified_health: f32,
    ) {
        if modified_health <= frame.health {
            return;
        }
        let alpha = self.flash.alpha;
        let color = argb(1.0, 1.0, 1.0, alpha);
        let background = argb(1.0, 1.0, 1.0, alpha * 0.25);
        let fixed_modified_health = modified_health.ceil() as i32;
        let start = (frame.health.ceil() / 2.0).max(0.0) as i32;
        let end = (modified_health / 2.0).ceil().max(0.0) as i32;
        let (left, top) = (frame.left(), frame.top());
        for i in start..end {
            // Past the cached row AppleSkin draws at the row's origin.
            let offset = offsets.get(i as usize).copied().unwrap_or_default();
            let dst = [
                (left + offset.x) as f32,
                (top + offset.y) as f32,
                9.0,
                9.0,
            ];
            let _ = draw.sprite(
                heart_sprite(frame.hardcore, HeartIcon::Container),
                SRC_9,
                dst,
                Some(background),
            );
            let half = i * 2 + 1 == fixed_modified_health;
            let icon = if half { HeartIcon::Half } else { HeartIcon::Full };
            let _ = draw.sprite(
                heart_sprite(frame.hardcore, icon),
                SRC_9,
                dst,
                Some(color),
            );
        }
    }
}
