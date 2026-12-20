//! Blatant's shadow score: what a kick would do that weighs each gross tick by how far over its
//! limit it went, and counts the gross ticks of the last minutes. It only logs ("would kick"), so
//! it can be judged against the players the blatant check kicked, and the ones it cleared, before
//! it acts.
//!
//! Blatant's own level weighs every gross tick 1 and decays, so a speed cheat a little over the
//! limit, or one that rests between bursts, never reaches its kick; and a player whose moves the
//! replay gets wrong for a few seconds gets as far as one that blinks ten blocks.

use crate::BlatantConfig;

/// Fixed capacity of the inline gross-tick ring buffer (zero heap allocations).
pub const SHADOW_RING_CAP: usize = 64;

/// A player's shadow score (zero heap allocations).
#[derive(Clone, Debug)]
pub struct Shadow {
    level: f32,
    /// The time in milliseconds of the last gross tick: the level decays from there.
    at: f64,
    /// Fixed-capacity ring buffer of recent gross-tick timestamps (ms), oldest at `head`.
    recent: [f64; SHADOW_RING_CAP],
    head: u8,
    len: u8,
}

impl Default for Shadow {
    fn default() -> Self {
        Self {
            level: 0.0,
            at: 0.0,
            recent: [0.0; SHADOW_RING_CAP],
            head: 0,
            len: 0,
        }
    }
}

/// What the shadow score would have kicked for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WouldKick {
    /// The level, and whether it reached `shadow_kick`.
    pub level: f32,
    pub by_level: bool,
    /// The gross ticks within the window, and whether they reached `shadow_ticks`.
    pub recent: u32,
    pub by_count: bool,
}

impl Shadow {
    fn push_tick(&mut self, now: f64, cap: usize) {
        if cap == 0 {
            return;
        }
        let max_len = cap.min(SHADOW_RING_CAP);
        if usize::from(self.len) >= max_len {
            // Overwrite oldest slot.
            let idx = usize::from(self.head);
            self.recent[idx] = now;
            self.head = ((idx + 1) % SHADOW_RING_CAP) as u8;
            if usize::from(self.len) > max_len {
                self.len = max_len as u8;
            }
        } else {
            let tail = (usize::from(self.head) + usize::from(self.len)) % SHADOW_RING_CAP;
            self.recent[tail] = now;
            self.len += 1;
        }
    }

    fn evict_expired(&mut self, now: f64, window: f64) {
        while self.len > 0 {
            let front = self.recent[usize::from(self.head)];
            if now - front >= window {
                self.head = ((usize::from(self.head) + 1) % SHADOW_RING_CAP) as u8;
                self.len -= 1;
            } else {
                break;
            }
        }
    }

    /// `ticks` gross ticks weighing `weight` together, at server tick `now` (20 a second). A
    /// would-be kick starts the score again, as a kick ends the session.
    pub fn add(
        &mut self,
        config: &BlatantConfig,
        ticks: u32,
        weight: f32,
        now: u64,
    ) -> Option<WouldKick> {
        self.add_at(config, ticks, weight, now as f64 * crate::TICK_MS)
    }

    /// Record gross ticks at the same elapsed milliseconds used for violation levels.
    pub fn add_at(
        &mut self,
        config: &BlatantConfig,
        ticks: u32,
        weight: f32,
        now: f64,
    ) -> Option<WouldKick> {
        if !self.level.is_finite() || self.level < 0.0 {
            self.level = 0.0;
        }
        let seconds = ((now - self.at) / crate::SECOND_MS).max(0.0) as f32;
        let weight = if weight.is_finite() && weight > 0.0 {
            weight
        } else {
            0.0
        };
        let decay = if config.shadow_decay.is_finite() && config.shadow_decay >= 0.0 {
            config.shadow_decay
        } else {
            0.0
        };
        self.level = (self.level - decay * seconds).max(0.0) + weight;
        self.at = now;
        let window = f64::from(config.shadow_window_s) * crate::SECOND_MS;
        self.evict_expired(now, window);
        let kept = (config.shadow_ticks as usize).min(SHADOW_RING_CAP);
        for _ in 0..(ticks as usize).min(kept) {
            self.push_tick(now, kept);
        }
        let by_level = config.shadow_kick > 0.0 && self.level >= config.shadow_kick;
        let by_count = kept > 0 && usize::from(self.len) >= kept;
        if !(by_level || by_count) {
            return None;
        }
        let would = WouldKick {
            level: self.level,
            by_level,
            recent: u32::from(self.len),
            by_count,
        };
        *self = Shadow::default();
        Some(would)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> BlatantConfig {
        BlatantConfig {
            shadow_kick: 28.0,
            shadow_decay: 0.3,
            shadow_ticks: 40,
            shadow_window_s: 600,
            ..BlatantConfig::default()
        }
    }

    #[test]
    fn shadow_decay_and_window_use_elapsed_milliseconds() {
        let c = BlatantConfig {
            shadow_ticks: 2,
            shadow_window_s: 1,
            shadow_decay: 1.0,
            ..config()
        };
        let mut s = Shadow::default();
        assert_eq!(s.add_at(&c, 1, 2.0, 0.0), None);
        assert_eq!(s.add_at(&c, 1, 2.0, 1_000.0), None);
        let result = s.add_at(&c, 1, 1.0, 1_500.0).unwrap();
        assert_eq!(result.level, 3.5);
        assert_eq!(result.recent, 2);
    }

    /// A blink of ten blocks weighs 5 a tick: six such ticks in a second would kick, where
    /// blatant's own level, at 1 a tick, is at 6.
    #[test]
    fn far_ticks_weigh_more() {
        let c = config();
        let mut s = Shadow::default();
        assert_eq!(s.add(&c, 5, 25.0, 100), None);
        let would = s.add(&c, 1, 5.0, 110).unwrap();
        assert!(would.by_level && !would.by_count, "{would:?}");
    }

    #[test]
    fn gross_ticks_kept_up_within_the_window_kick() {
        let c = config();
        let mut s = Shadow::default();
        for i in 0..39 {
            assert_eq!(s.add(&c, 1, 1.0, i * 300), None, "tick {i}");
        }
        let would = s.add(&c, 1, 1.0, 39 * 300).unwrap();
        assert!(
            would.by_count && !would.by_level && would.recent == 40,
            "{would:?}"
        );
        let mut s = Shadow::default();
        assert!((0..200).all(|i| s.add(&c, 1, 1.0, i * 320).is_none()));
    }

    #[test]
    fn at_0_both_are_off() {
        let c = BlatantConfig {
            shadow_kick: 0.0,
            shadow_ticks: 0,
            ..config()
        };
        let mut s = Shadow::default();
        assert!((0..1000).all(|i| s.add(&c, 10, 50.0, i).is_none()));
    }

    #[test]
    fn non_finite_weight_never_poisons_shadow_level() {
        let c = config();
        let mut s = Shadow::default();
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -5.0] {
            assert_eq!(s.add(&c, 1, bad, 10), None);
        }
        assert_eq!(s.add(&c, 1, 5.0, 20), None);
    }
}
