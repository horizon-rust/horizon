//! Autoclicker cadence check (`[anticheat.autoclicker]`, default `log_only`):
//! inspects click interval distribution (mean, variance, Shannon entropy, consistency).
//! High CPS with natural human variance NEVER flags; only sustained robotic cadence flags.
use crate::AutoclickerConfig;

const CLICK_RING_CAP: usize = 40;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AutoclickerFoul {
    pub mean_ms: f64,
    pub variance_ms2: f64,
    pub entropy: f64,
    pub consistency: f64,
}

#[derive(Clone, Debug)]
pub struct ClickTracker {
    intervals_ms: [u16; CLICK_RING_CAP],
    head: usize,
    len: usize,
    last_click_ms: Option<f64>,
}

impl Default for ClickTracker {
    fn default() -> Self {
        Self {
            intervals_ms: [0; CLICK_RING_CAP],
            head: 0,
            len: 0,
            last_click_ms: None,
        }
    }
}

impl ClickTracker {
    /// Records a click at `now_ms`. Discards `< 5 ms` coalesced TCP burst packets and `> 1000 ms`
    /// idle pauses.
    pub fn record_click(
        &mut self,
        now_ms: f64,
        cfg: &AutoclickerConfig,
    ) -> Option<AutoclickerFoul> {
        if !now_ms.is_finite() {
            return None;
        }
        let prev = self.last_click_ms.replace(now_ms)?;
        let dt = now_ms - prev;
        // Fast-path: ignore coalesced packet bursts (<5ms) and clear history on idle gaps (>1000ms).
        if dt > 1000.0 || dt < 0.0 {
            self.head = 0;
            self.len = 0;
            return None;
        }
        if dt < 5.0 {
            return None;
        }
        let dt_u16 = dt.round() as u16;
        if self.len < CLICK_RING_CAP {
            let idx = (self.head + self.len) % CLICK_RING_CAP;
            self.intervals_ms[idx] = dt_u16;
            self.len += 1;
        } else {
            self.intervals_ms[self.head] = dt_u16;
            self.head = (self.head + 1) % CLICK_RING_CAP;
        }
        if self.len < 24 {
            return None;
        }

        // Slow-path: compute mean, variance, Shannon entropy across 10ms buckets, and consistency.
        let n = self.len as f64;
        let mut sum = 0.0_f64;
        let mut buckets = [0u16; 32];
        for k in 0..self.len {
            let v = self.intervals_ms[(self.head + k) % CLICK_RING_CAP];
            sum += f64::from(v);
            let b = (usize::from(v) / 10).min(31);
            buckets[b] += 1;
        }
        let mean = sum / n;
        // Do not flag slow clicking even if regular.
        if mean > cfg.max_interval_ms {
            return None;
        }

        let mut var_sum = 0.0_f64;
        let mut within_5ms = 0u32;
        for k in 0..self.len {
            let v = f64::from(self.intervals_ms[(self.head + k) % CLICK_RING_CAP]);
            let d = v - mean;
            var_sum += d * d;
            if d.abs() <= 5.0 {
                within_5ms += 1;
            }
        }
        let variance = var_sum / n;
        let consistency = f64::from(within_5ms) / n;

        let mut entropy = 0.0_f64;
        for count in buckets {
            if count > 0 {
                let p = f64::from(count) / n;
                entropy -= p * p.log2();
            }
        }

        if variance <= cfg.max_variance_ms2 && entropy <= cfg.max_entropy {
            self.len = 0;
            self.head = 0;
            return Some(AutoclickerFoul {
                mean_ms: mean,
                variance_ms2: variance,
                entropy,
                consistency,
            });
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn high_cps_with_human_variance_is_never_flagged() {
        let cfg = AutoclickerConfig::default();
        let mut tracker = ClickTracker::default();
        let mut t = 1000.0;
        // ~13 CPS average with natural human jitter (55ms..105ms).
        let intervals = [62.0, 88.0, 71.0, 95.0, 58.0, 102.0, 74.0, 83.0];
        for i in 0..40 {
            t += intervals[i % intervals.len()];
            assert_eq!(tracker.record_click(t, &cfg), None);
        }
    }

    #[test]
    fn robotic_constant_autoclicker_is_caught() {
        let cfg = AutoclickerConfig::default();
        let mut tracker = ClickTracker::default();
        let mut t = 1000.0;
        let mut caught = false;
        for _ in 0..30 {
            t += 50.0; // constant 20 CPS macro
            if tracker.record_click(t, &cfg).is_some() {
                caught = true;
            }
        }
        assert!(caught);
    }
}
