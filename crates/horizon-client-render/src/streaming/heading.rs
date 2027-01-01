//! Where a fast player is heading. At walking speed the chunks nearest the player are also the ones seen soonest. At
//! hundreds of blocks a second half of those are behind and about to unload, so jobs are ranked from a point ahead.
//! Only the order of the jobs follows it: what is loaded, and the order chunks are decorated in, stay as they are.
use std::collections::VecDeque;
use std::time::{Duration, Instant};

type Chunk = (i32, i32);

/// The movement looked at, and how long it is taken to go on for.
const WINDOW: Duration = Duration::from_millis(500);
const LEAD: f32 = 2.0;
/// The nearest point worth ranking from, in chunks: about 64 blocks a second, past an elytra with rockets.
const NEAREST: f32 = 8.0;
/// A longer step between two updates is a teleport.
const JUMP: i32 = 16;

#[derive(Default)]
pub(super) struct Heading {
    path: VecDeque<(Instant, Chunk)>,
    ahead: Chunk,
}

impl Heading {
    /// Notes that the view of `radius` is around `centre` now.
    pub(super) fn update(&mut self, now: Instant, centre: Chunk, radius: i32) {
        let last = self.path.back().map(|&(_, last)| last);
        if last.is_some_and(|(x, z)| (x - centre.0).abs().max((z - centre.1).abs()) > JUMP) {
            self.path.clear();
        }
        // A frame is much shorter than the window: a place every tenth of it is enough.
        if (self.path.back()).is_none_or(|&(at, _)| now - at >= WINDOW / 10) {
            self.path.push_back((now, centre));
        }
        while self.path.len() > 1 && now - self.path[0].0 > WINDOW {
            self.path.pop_front();
        }
        let (since, from) = self.path[0];
        let took = (now - since).as_secs_f32();
        self.ahead = (0, 0);
        if took < WINDOW.as_secs_f32() / 2.0 {
            return;
        }
        let by = LEAD / took;
        let (x, z) = ((centre.0 - from.0) as f32, (centre.1 - from.1) as f32);
        let (x, z) = (x * by, z * by);
        let far = x.hypot(z);
        if far >= NEAREST {
            // Short of the view's edge, so that what is beside the player still has its turn.
            let keep = (radius as f32 * 0.75 / far).min(1.0);
            self.ahead = ((x * keep).round() as i32, (z * keep).round() as i32);
        }
    }
    /// How far ahead of the player jobs are ranked from, in chunks: (0, 0) unless the player is fast.
    pub(super) fn ahead(&self) -> Chunk {
        self.ahead
    }
    pub(super) fn fast(&self) -> bool {
        self.ahead != (0, 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The point after a second at `speed` chunks a second along x, 20 updates a second.
    fn flown(speed: f32) -> Heading {
        let (mut heading, start) = (Heading::default(), Instant::now());
        for i in 0..=20 {
            let x = (speed * i as f32 / 20.0) as i32;
            heading.update(start + Duration::from_millis(50) * i, (x, 5), 32);
        }
        heading
    }

    #[test]
    fn only_a_fast_player_has_one() {
        // Sprinting, an elytra with rockets, 400 blocks a second.
        assert_eq!(flown(0.35).ahead(), (0, 0));
        assert_eq!(flown(2.1).ahead(), (0, 0));
        assert_eq!(flown(25.0).ahead(), (24, 0));
    }

    #[test]
    fn a_teleport_and_a_stop_end_it() {
        let start = Instant::now() + Duration::from_secs(2);
        let mut heading = flown(25.0);
        heading.update(start, (500, 5), 32);
        assert!(!heading.fast());
        let mut heading = flown(25.0);
        for i in 0..20 {
            heading.update(start + Duration::from_millis(50) * i, (25, 5), 32);
        }
        assert!(!heading.fast());
    }
}
