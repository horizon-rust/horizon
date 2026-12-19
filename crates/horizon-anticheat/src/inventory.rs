//! Inventory interaction check (`[anticheat.inventory]`, default `log_only`):
//! detects impossible container click bursts or clicking while actively sprinting in survival.
//! Zero heap allocations.
use crate::InventoryConfig;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InventoryFoul {
    pub clicks_in_window: u16,
    pub moving_while_open: bool,
}

#[derive(Clone, Debug, Default)]
pub struct InventoryTracker {
    window_start_ms: f64,
    clicks_in_window: u16,
}

impl InventoryTracker {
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
}
