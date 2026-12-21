//! AppleSkin's own instance of Java's `java.util.Random` (`LegacyRandomSource`).
//!
//! The vanilla HUD jitters its hunger icons from a generator seeded with
//! `guiTicks * 312871` (`Hud.extractFood`). AppleSkin re-seeds a `Random` with the same
//! number and draws the same jitter on its overlays, so that they shake together with
//! vanilla's row. Matching it needs a generator producing Java's exact bit stream; the mod
//! API hands out entities' random sources rather than a fresh Java generator, so the
//! algorithm lives here.
//!
//! This is `horizon_core::random::LegacyRandom`'s algorithm, which the engine proves
//! against Java's `nextInt(bound)` stream in its own tests. Only the calls AppleSkin makes
//! are here: seeding, and `nextInt(bound)` for the small bounds 2 and 3.

const MULTIPLIER: u64 = 0x5DEECE66D;
const MASK: u64 = (1 << 48) - 1;
const ADDEND: u64 = 0xB;

/// A Java `Random`: its 48-bit state, and Java's `setSeed` and `nextInt(bound)`.
#[derive(Clone, Debug)]
pub struct LegacyRandom {
    state: u64,
}

impl LegacyRandom {
    /// `new Random(seed)`.
    pub fn new(seed: i64) -> Self {
        Self {
            state: (seed as u64 ^ MULTIPLIER) & MASK,
        }
    }

    /// One LCG step, the top `count` bits of the new state as a Java `int`.
    fn stepped(&mut self, count: u32) -> i32 {
        self.state = self
            .state
            .wrapping_mul(MULTIPLIER)
            .wrapping_add(ADDEND)
            & MASK;
        (self.state >> (48 - count)) as i32
    }

    /// `Random.nextInt(bound)` for a positive `bound`: the same draws and the same rejection
    /// redraws, so a caller's stream stays aligned with Java's.
    pub fn next_int_bound(&mut self, bound: i32) -> i32 {
        debug_assert!(bound > 0, "Java's nextInt refuses a bound of zero or less");
        if bound & (bound - 1) == 0 {
            // A power of two needs no rejection: `(bound * bits) >> 31`.
            return ((i64::from(bound) * i64::from(self.stepped(31))) >> 31) as i32;
        }
        loop {
            let bits = self.stepped(31);
            let value = bits % bound;
            // Java's accept test, in its own (overflowing) int arithmetic:
            // `bits - value + (bound - 1) >= 0`.
            if bits.wrapping_sub(value).wrapping_add(bound - 1) >= 0 {
                return value;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `new Random(0).nextInt()` is Java's `-1155484576`: the state after one step.
    #[test]
    fn seed_zero_matches_java() {
        let mut random = LegacyRandom::new(0);
        assert_eq!(random.stepped(32), -1155484576);
    }

    /// `new Random(312871).nextInt(2)` and `nextInt(3)`: the heart jitter's and the hunger
    /// jitter's draws, as Java answers them for the seed the HUD picks at tick 1.
    #[test]
    fn bounded_draws_match_java() {
        let mut random = LegacyRandom::new(312_871);
        let draws: Vec<i32> = (0..4).map(|_| random.next_int_bound(2)).collect();
        assert_eq!(draws, vec![1, 0, 0, 1]);

        let mut random = LegacyRandom::new(312_871);
        let draws: Vec<i32> = (0..4).map(|_| random.next_int_bound(3)).collect();
        assert_eq!(draws, vec![1, 1, 2, 0]);
    }

    /// A whole hunger row's jitter: ten `nextInt(3)` draws from the seed `guiTicks * 312871`
    /// takes at tick 1.
    #[test]
    fn a_food_rows_jitter_draws_match_java() {
        let mut random = LegacyRandom::new(312_871);
        let draws: Vec<i32> = (0..10).map(|_| random.next_int_bound(3)).collect();
        assert_eq!(draws, vec![1, 1, 2, 0, 0, 0, 2, 2, 2, 1]);
    }
}
