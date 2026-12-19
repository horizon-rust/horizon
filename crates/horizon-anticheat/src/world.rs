//! World interaction checks (`[anticheat.world_interaction]`, default `log_only`):
//! Fast-break, Nuker (multiple distinct survival breaks in one tick), and Scaffold/Fast-Place.
//! Zero heap allocations.
use crate::WorldInteractionConfig;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WorldFoul {
    FastBreak {
        observed_ticks: f64,
        expected_ticks: f64,
    },
    Nuker {
        same_tick_breaks: u16,
    },
    Scaffold {
        places_in_window: u16,
    },
}

#[derive(Clone, Debug, Default)]
pub struct WorldTracker {
    dig_pos: Option<[i32; 3]>,
    dig_start_tick: u64,
    break_tick: u64,
    breaks_this_tick: u16,
    place_window_start: u64,
    places_in_window: u16,
}

impl WorldTracker {
    pub fn on_dig_start(&mut self, tick: u64, pos: [i32; 3]) {
        self.dig_pos = Some(pos);
        self.dig_start_tick = tick;
    }

    pub fn on_dig_stop(
        &mut self,
        tick: u64,
        pos: [i32; 3],
        per_tick_progress: f32,
        ping_ms: u16,
        cfg: &WorldInteractionConfig,
    ) -> Option<WorldFoul> {
        let mut foul = None;
        if self.break_tick == tick {
            self.breaks_this_tick = self.breaks_this_tick.saturating_add(1);
            if self.breaks_this_tick > cfg.max_breaks_per_tick {
                foul = Some(WorldFoul::Nuker {
                    same_tick_breaks: self.breaks_this_tick,
                });
            }
        } else {
            self.break_tick = tick;
            self.breaks_this_tick = 1;
        }

        if foul.is_none()
            && self.dig_pos == Some(pos)
            && per_tick_progress.is_finite()
            && per_tick_progress > 0.0
            && per_tick_progress < 1.0
        {
            let expected = (1.0 / f64::from(per_tick_progress)).ceil();
            // Vanilla allows 0.7x server progress on stop-dig; also grant ping ticks margin.
            let ping_ticks = f64::from(ping_ms) / 50.0;
            let min_allowed = (expected * cfg.fast_break_factor - ping_ticks - 2.0).max(1.0);
            let observed = tick.saturating_sub(self.dig_start_tick) as f64;
            if expected >= 6.0 && observed < min_allowed {
                foul = Some(WorldFoul::FastBreak {
                    observed_ticks: observed,
                    expected_ticks: min_allowed,
                });
            }
        }
        self.dig_pos = None;
        foul
    }

    /// Checks sustained abnormal block placement bursts (e.g. scaffold/fast-place).
    pub fn on_block_place(&mut self, tick: u64, cfg: &WorldInteractionConfig) -> Option<WorldFoul> {
        if tick.saturating_sub(self.place_window_start) > 20 || self.places_in_window == 0 {
            self.place_window_start = tick;
            self.places_in_window = 1;
            return None;
        }
        self.places_in_window = self.places_in_window.saturating_add(1);
        if self.places_in_window > cfg.max_places_per_second {
            return Some(WorldFoul::Scaffold {
                places_in_window: self.places_in_window,
            });
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_mining_and_placing_never_flag() {
        let cfg = WorldInteractionConfig::default();
        let mut wt = WorldTracker::default();
        wt.on_dig_start(100, [0, 64, 0]);
        assert_eq!(wt.on_dig_stop(120, [0, 64, 0], 0.05, 50, &cfg), None);
        for t in 0..8 {
            assert_eq!(wt.on_block_place(200 + t * 2, &cfg), None);
        }
    }

    #[test]
    fn nuker_and_fast_break_are_caught() {
        let cfg = WorldInteractionConfig::default();
        let mut wt = WorldTracker::default();
        wt.on_dig_start(100, [1, 64, 1]);
        assert!(matches!(
            wt.on_dig_stop(101, [1, 64, 1], 0.05, 20, &cfg),
            Some(WorldFoul::FastBreak { .. })
        ));
        for k in 0..=cfg.max_breaks_per_tick {
            let res = wt.on_dig_stop(200, [k as i32, 64, 0], 1.0, 20, &cfg);
            if k == cfg.max_breaks_per_tick {
                assert!(matches!(res, Some(WorldFoul::Nuker { .. })));
            }
        }
    }
}
