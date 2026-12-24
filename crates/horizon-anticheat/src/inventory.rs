//! Inventory interaction check (`[anticheat.inventory]`, default `log_only`):
//! detects impossible container click bursts or clicking while actively sprinting in survival.
//! Zero heap allocations.
use crate::InventoryConfig;
use std::hash::{DefaultHasher, Hash, Hasher};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InventoryFoul {
    pub clicks_in_window: u16,
    pub moving_while_open: bool,
}

/// One `ServerboundContainerClickPacket`, as far as this check reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContainerClick<'a> {
    pub slot: i16,
    pub button: i8,
    /// `ContainerInput`'s id.
    pub input: i32,
    /// The item in the clicked slot before the click.
    pub item: Option<&'a str>,
}

const QUICK_MOVE: i32 = 1;
const SWAP: i32 = 2;
const THROW: i32 = 4;
const QUICK_CRAFT: i32 = 5;

#[derive(Clone, Debug, Default)]
pub struct InventoryTracker {
    window_start_ms: f64,
    clicks_in_window: u16,
    /// The last quick move: its tick's time and its item's hash.
    quick_move: Option<(f64, u64)>,
    /// The last click's slot, button and input, when a key made it.
    key: Option<(i16, i8, i32)>,
}

impl InventoryTracker {
    /// [`Self::on_click`] for each action of the player. `AbstractContainerScreen` sends many
    /// packets for some of them, and those count once:
    /// - a drag (`quickCraftToSlots`): a start, one packet for each slot, and an end;
    /// - a Shift double-click (`handleDoublePress`): a quick move of each stack of one item, sent
    ///   at once (`now_ms` is the same for every packet of a server tick);
    /// - a held drop or hotbar key: the same click again at the keyboard's repeat rate.
    pub fn on_packet(
        &mut self,
        now_ms: f64,
        sprinting_moving: bool,
        click: ContainerClick<'_>,
        cfg: &InventoryConfig,
    ) -> Option<InventoryFoul> {
        let key =
            matches!(click.input, SWAP | THROW).then_some((click.slot, click.button, click.input));
        let repeated_key = key.is_some() && self.key == key;
        self.key = key;
        let quick_move = click
            .item
            .filter(|_| click.input == QUICK_MOVE)
            .map(|item| {
                let mut hash = DefaultHasher::new();
                item.hash(&mut hash);
                (now_ms, hash.finish())
            });
        let same_quick_move = quick_move.is_some() && self.quick_move == quick_move;
        self.quick_move = quick_move;
        // `getQuickcraftHeader`: 0 starts a drag, 1 adds a slot, 2 ends it.
        let drag_step = click.input == QUICK_CRAFT && matches!(click.button & 3, 1 | 2);
        if repeated_key || same_quick_move || drag_step {
            return None;
        }
        self.on_click(now_ms, sprinting_moving, cfg)
    }

    pub fn on_click(
        &mut self,
        now_ms: f64,
        sprinting_moving: bool,
        cfg: &InventoryConfig,
    ) -> Option<InventoryFoul> {
        if !now_ms.is_finite() {
            return None;
        }
        if now_ms - self.window_start_ms > 1000.0 || self.clicks_in_window == 0 {
            self.window_start_ms = now_ms;
            self.clicks_in_window = 1;
        } else {
            self.clicks_in_window = self.clicks_in_window.saturating_add(1);
        }

        if sprinting_moving || self.clicks_in_window > cfg.max_clicks_per_second {
            return Some(InventoryFoul {
                clicks_in_window: self.clicks_in_window,
                moving_while_open: sprinting_moving,
            });
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_container_clicks_are_clean() {
        let cfg = InventoryConfig::default();
        let mut inv = InventoryTracker::default();
        for i in 0..8 {
            assert_eq!(inv.on_click(1000.0 + i as f64 * 110.0, false, &cfg), None);
        }
    }

    #[test]
    fn sprinting_or_burst_inventory_clicks_are_caught() {
        let cfg = InventoryConfig::default();
        let mut inv = InventoryTracker::default();
        let foul = inv.on_click(1000.0, true, &cfg).expect("sprinting click");
        assert!(foul.moving_while_open);
    }

    fn click(slot: i16, button: i8, input: i32, item: Option<&str>) -> ContainerClick<'_> {
        ContainerClick {
            slot,
            button,
            input,
            item,
        }
    }

    /// The fouls of `clicks`, all in one tick.
    fn fouls<'a>(clicks: impl IntoIterator<Item = ContainerClick<'a>>) -> usize {
        let cfg = InventoryConfig::default();
        let mut inv = InventoryTracker::default();
        clicks
            .into_iter()
            .filter(|&c| inv.on_packet(1000.0, false, c, &cfg).is_some())
            .count()
    }

    #[test]
    fn a_drag_counts_once() {
        for button in [0, 4] {
            let drag = || {
                let slots = (0..54).map(move |slot| click(slot, button + 1, QUICK_CRAFT, None));
                [click(-999, button, QUICK_CRAFT, None)]
                    .into_iter()
                    .chain(slots)
                    .chain([click(-999, button + 2, QUICK_CRAFT, None)])
            };
            assert_eq!(fouls(drag()), 0);
            // The limit is on drags, then: 20 of them pass and each one after is a foul.
            assert_eq!(fouls((0..23).flat_map(|_| drag())), 3);
        }
    }

    #[test]
    fn a_shift_double_click_counts_once() {
        let moves = |item: fn(i16) -> &'static str| {
            fouls((0..54).map(move |slot| click(slot, 0, QUICK_MOVE, Some(item(slot)))))
        };
        assert_eq!(moves(|_| "minecraft:stone"), 0);
        // A chest emptied in one tick, whatever it holds, is no double-click.
        assert_eq!(
            moves(|slot| ["minecraft:stone", "minecraft:dirt"][slot as usize % 2]),
            34
        );
        // Nor are quick moves of one item spread over the second.
        let cfg = InventoryConfig::default();
        let mut inv = InventoryTracker::default();
        let spread = (0..30).filter(|&i| {
            let c = click(i, 0, QUICK_MOVE, Some("minecraft:stone"));
            let now = 1000.0 + f64::from(i) * 30.0;
            inv.on_packet(now, false, c, &cfg).is_some()
        });
        assert_eq!(spread.count(), 10);
    }

    #[test]
    fn a_held_key_counts_once() {
        for input in [SWAP, THROW] {
            assert_eq!(fouls((0..30).map(|_| click(5, 0, input, None))), 0);
            assert_eq!(fouls((0..30).map(|slot| click(slot, 0, input, None))), 10);
        }
        assert_eq!(fouls((0..30).map(|_| click(5, 0, 0, None))), 10);
    }
}
