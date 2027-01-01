//! Where the entities a player can stand on have been lately (`Entity.canBeCollidedWith`: boats
//! and rafts, living shulkers, happy ghasts held still, and solid mod entities).
//!
//! A client moves against the copy of such an entity it has: late by its round trip, up to three
//! ticks behind while it steps to the last place it heard (`InterpolationHandler`), a 1/4096 step
//! off (`VecDeltaCodec`), and still there after the server took it away. So a move is judged by the
//! places the entity had since the last server tick the client answered for, not only by where the
//! server has it now. The server itself moves nothing by this: it only keeps from sending back a
//! player whose own copy held it up.
use crate::collisions::EntityObstacle;
use horizon_core::fast_hash::FxHashMap;
use horizon_core::geometry::{Aabb, Axis, COLLISION_EPSILON, Vec3};
use std::borrow::Cow;

/// The most server ticks a place is remembered, however far behind the client is.
pub(super) const KEPT: u64 = 40;

/// Ticks a client's copy trails what it heard: its three interpolation steps, and the three ticks
/// between two updates of a boat, a shulker or a ghast.
const TRAILS: u64 = 6;

/// How far a decoded place may be off the server's (half of `VecDeltaCodec`'s 1/4096, and a little).
const CODEC: f64 = 1.5e-4;

/// The last places of one entity that moved, came or went lately.
struct Track {
    /// Its boxes, each with the server tick it was first seen at, the oldest first.
    boxes: Vec<(u64, EntityObstacle)>,
    /// The server tick it came at; 0 if it was there before its history starts.
    came: u64,
    /// The last server tick it was there, if it is gone.
    gone: Option<u64>,
}

impl Track {
    fn new(at: EntityObstacle, came: u64) -> Self {
        Self {
            boxes: vec![(came, at)],
            came,
            gone: None,
        }
    }

    /// Forget what is older than the kept ticks. Returns whether anything is left to know: an
    /// entity without a track has been at rest for all of them.
    fn expire(&mut self, now: u64) -> bool {
        let old = self.boxes.partition_point(|b| b.0 + KEPT < now);
        // The last of the old ones is where it was as the kept ticks began.
        self.boxes.drain(..old.saturating_sub(1));
        match self.gone {
            Some(last) => last + KEPT >= now,
            None => self.boxes.len() > 1 || self.came + KEPT >= now,
        }
    }

    /// The space it filled at every moment from `since` on, or None.
    fn common(&self, since: u64) -> Option<EntityObstacle> {
        // Came or went meanwhile: the client may not have it.
        if self.gone.is_some() || self.came > since {
            return None;
        }
        let from = self.boxes.partition_point(|b| b.0 <= since);
        let places = &self.boxes[from.saturating_sub(1)..];
        if let [(_, only)] = places {
            return only.inset(CODEC);
        }
        // A shape replacement or turn can open a gap anywhere in its
        // enclosing box. Retry against a compound only once the client is
        // certain to have seen that pose.
        filled(places.iter().map(|b| &b.1))
    }
}

fn corners(b: &Aabb) -> ([f64; 3], [f64; 3]) {
    let (min, max) = (b.min_position(), b.max_position());
    ([min.x, min.y, min.z], [max.x, max.y, max.z])
}

/// The space every one of `boxes` fills, wherever the codec put each of them.
fn filled<'a>(boxes: impl Iterator<Item = &'a EntityObstacle>) -> Option<EntityObstacle> {
    let (mut lo, mut hi) = ([f64::NEG_INFINITY; 3], [f64::INFINITY; 3]);
    for b in boxes {
        let EntityObstacle::Aligned(b) = b else {
            return None;
        };
        let (min, max) = corners(b);
        for k in 0..3 {
            (lo[k], hi[k]) = (lo[k].max(min[k] + CODEC), hi[k].min(max[k] - CODEC));
        }
    }
    (0..3).all(|k| lo[k] < hi[k]).then(|| {
        Aabb::new(
            Vec3::new(lo[0], lo[1], lo[2]),
            Vec3::new(hi[0], hi[1], hi[2]),
        )
        .into()
    })
}

/// One level's solid entities.
#[derive(Default)]
struct Level {
    /// All of them as the last tick noted them, that tick, and in the game's order: one whose box
    /// is the same again costs a comparison.
    ids: Vec<u32>,
    boxes: Vec<EntityObstacle>,
    noted: u64,
    /// Those that moved, came or went within the kept ticks.
    tracks: FxHashMap<u32, Track>,
}

impl Level {
    fn note(&mut self, ids: &[u32], boxes: &[EntityObstacle], now: u64) {
        let step =
            |tracks: &mut FxHashMap<u32, Track>, id, from: &EntityObstacle, to: &EntityObstacle| {
                if from != to {
                    let track = tracks
                        .entry(id)
                        .or_insert_with(|| Track::new(from.clone(), 0));
                    track.boxes.push((now, to.clone()));
                }
            };
        if self.ids == ids {
            for ((&id, from), to) in ids.iter().zip(&self.boxes).zip(boxes) {
                step(&mut self.tracks, id, from, to);
            }
        } else {
            let mut before: FxHashMap<u32, EntityObstacle> =
                self.ids.drain(..).zip(self.boxes.drain(..)).collect();
            for (&id, to) in ids.iter().zip(boxes) {
                if let Some(from) = before.remove(&id) {
                    step(&mut self.tracks, id, &from, to);
                } else {
                    self.tracks.insert(id, Track::new(to.clone(), now));
                }
            }
            for (id, at) in before {
                let track = self.tracks.entry(id).or_insert_with(|| Track::new(at, 0));
                track.gone = Some(self.noted);
            }
            self.ids.extend_from_slice(ids);
        }
        self.boxes.clear();
        self.boxes.extend(boxes.iter().take(ids.len()).cloned());
        self.noted = now;
        self.tracks.retain(|_, track| track.expire(now));
    }
}

/// Of each level the hub ticks, its solid entities' last places.
#[derive(Default)]
pub struct Solids {
    /// The ids of the entities behind `Hub::entity_colliders`, in its order; the game sets both.
    pub ids: Vec<u32>,
    /// Root vehicle (self if unmounted) of each mod collider, the suffix of `ids`.
    /// Never mixed into the tracking ids: each rider has its own movement history.
    pub mod_roots: Vec<u32>,
    levels: FxHashMap<String, Level>,
}

impl Solids {
    /// The level `dimension`'s solid entities are at `boxes` (`ids`' entities, in order) in server
    /// tick `now`.
    pub(super) fn note(&mut self, dimension: &str, boxes: &[EntityObstacle], now: u64) {
        // A level no longer noted was unloaded.
        self.levels.retain(|_, level| level.noted + KEPT >= now);
        if !self.levels.contains_key(dimension) {
            if self.ids.is_empty() {
                return;
            }
            self.levels.insert(dimension.to_owned(), Level::default());
        }
        let Some(level) = self.levels.get_mut(dimension) else {
            return;
        };
        level.note(&self.ids, boxes, now);
        if level.ids.is_empty() && level.tracks.is_empty() {
            self.levels.remove(dimension);
        }
    }

    /// Forget every level: the hub's ticks start again.
    pub(super) fn clear(&mut self) {
        self.ids.clear();
        self.mod_roots.clear();
        self.levels.clear();
    }

    /// The hub checks walking guests only: the mover is its own root. Even then it may
    /// be carrying a mod entity, possibly indirectly. Ordinary entities are unaffected.
    fn own_box(&self, k: usize, player: u32) -> bool {
        let start = self.ids.len() - self.mod_roots.len();
        k >= start
            && k < self.ids.len()
            && (self.ids[k] == player || self.mod_roots[k - start] == player)
    }

    pub(super) fn for_player<'a>(
        &self,
        boxes: &'a [EntityObstacle],
        player: u32,
    ) -> Cow<'a, [EntityObstacle]> {
        let start = self.ids.len() - self.mod_roots.len();
        if !(start..self.ids.len()).any(|k| self.own_box(k, player)) {
            return Cow::Borrowed(boxes);
        }
        Cow::Owned(
            boxes
                .iter()
                .enumerate()
                .filter(|(k, _)| !self.own_box(*k, player))
                .map(|(_, b)| b.clone())
                .collect(),
        )
    }

    /// A client sends the already clipped landing, often with no downward motion left.
    /// Count a mod box under its feet with the same vertical allowance as a boat.
    pub(super) fn mod_support(
        &self,
        boxes: &[EntityObstacle],
        player: u32,
        [x, y, z]: [f64; 3],
        width: f32,
        dimension: &str,
        since: u64,
    ) -> bool {
        let half = f64::from(width) / 2.0;
        let start = self.ids.len() - self.mod_roots.len();
        let supports = |obstacle: &EntityObstacle| {
            match obstacle {
                EntityObstacle::Aligned(b) => {
                    let (lo, hi) = (b.min_position(), b.max_position());
                    (y - hi.y).abs() <= 0.0625
                        && x + half > lo.x
                        && x - half < hi.x
                        && z + half > lo.z
                        && z - half < hi.z
                }
                EntityObstacle::Compound(shape) => {
                    // Check the actual surfaces within a sixteenth above or below
                    // the feet. A horizontal gap in the enclosing box is open.
                    const FALL: f64 = -0.125 - COLLISION_EPSILON;
                    let feet = Aabb::new(
                        Vec3::new(x - half, y + 0.0625, z - half),
                        Vec3::new(x + half, y + 0.125, z + half),
                    );
                    if !obstacle
                        .bounds()
                        .intersects(feet.expand_towards(Vec3::new(0.0, FALL, 0.0)))
                    {
                        return false;
                    }
                    let moving = feet.into();
                    shape
                        .parts()
                        .iter()
                        .any(|b| b.collide(Axis::Y, &moving, FALL) > FALL)
                }
            }
        };
        let level = self.levels.get(dimension);
        (start..self.ids.len()).any(|k| {
            if self.own_box(k, player) {
                return false;
            }
            if supports(&boxes[k]) {
                return true;
            }
            // A landing can have been clipped by the pose in the last update
            // the guest received. Test each actual pose, never their union.
            let Some(track) = level.and_then(|level| level.tracks.get(&self.ids[k])) else {
                return false;
            };
            let from = track
                .boxes
                .partition_point(|b| b.0 <= since)
                .saturating_sub(1);
            track.boxes[from..].iter().any(|(_, b)| supports(b))
        })
    }

    /// Of the solid entities at `boxes` near `reach`, the space no copy of theirs a client could
    /// have since server tick `since` leaves free.
    pub(super) fn certain(
        &self,
        dimension: &str,
        boxes: &[EntityObstacle],
        since: u64,
        reach: &Aabb,
        player: u32,
    ) -> Vec<EntityObstacle> {
        let level = self.levels.get(dimension);
        let track = |k| level?.tracks.get(self.ids.get(k)?);
        boxes
            .iter()
            .enumerate()
            .filter(|(k, b)| b.intersects(*reach) && !self.own_box(*k, player))
            .filter_map(|(k, b)| match track(k) {
                Some(track) => track.common(since),
                None => b.inset(CODEC),
            })
            .collect()
    }
}

/// The server tick a client's copies of the entities may still be from, in tick `now`: the last one
/// it `answered` for (without a record of its answers, its round trip `ping_ms` ago), less what a
/// copy trails.
pub(super) fn heard_since(now: u64, answered: Option<u64>, ping_ms: i32) -> u64 {
    let answered = answered
        .unwrap_or_else(|| now.saturating_sub(round_trip(ping_ms)))
        .min(now);
    answered
        .saturating_sub(TRAILS)
        .max(now.saturating_sub(KEPT))
}

/// Estimated round trip in ticks when there is no acknowledgement yet.
pub(super) fn round_trip(ping_ms: i32) -> u64 {
    ping_ms.max(0) as u64 / 50 + 2
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boat(x: f64, y: f64) -> EntityObstacle {
        Aabb::new(
            Vec3::new(x - 0.6875, y, -0.6875),
            Vec3::new(x + 0.6875, y + 0.5625, 0.6875),
        )
        .into()
    }

    fn solids(places: &[(u64, Option<EntityObstacle>)]) -> Solids {
        let mut s = Solids::default();
        for &(tick, ref at) in places {
            s.ids = at.iter().map(|_| 7).collect();
            s.note("a", at.as_slice(), tick);
        }
        s
    }

    #[test]
    fn mod_riders_do_not_block_or_support_their_own_player() {
        let mut s = Solids {
            ids: vec![1, 23, 24],
            mod_roots: vec![7, 8],
            ..Solids::default()
        };
        let vanilla = boat(0.0, 62.5);
        let rider = boat(3.0, 62.5);
        let other = boat(6.0, 62.5);
        let boxes = [vanilla.clone(), rider.clone(), other.clone()];
        assert_eq!(&*s.for_player(&boxes, 7), &[vanilla.clone(), other.clone()]);
        assert_eq!(&*s.for_player(&boxes, 8), &[vanilla.clone(), rider.clone()]);
        assert_eq!(&*s.for_player(&boxes, 23), &[vanilla, other]);
        assert!(!s.mod_support(&boxes, 7, [3.0, 63.0625, 0.0], 0.6, "a", 1));
        assert!(s.mod_support(&boxes, 8, [3.0, 63.0625, 0.0], 0.6, "a", 1));
        assert!(!s.mod_support(&boxes, 8, [3.0, 64.0, 0.0], 0.6, "a", 1));
        assert!(!s.mod_support(&boxes, 8, [0.0, 63.0625, 0.0], 0.6, "a", 1));
        // A second pass against the client's plausible positions must not put a rider back.
        s.note("a", &boxes, 1);
        assert!(s.certain("a", &boxes, 1, &rider.bounds(), 7).is_empty());
        assert!(!s.certain("a", &boxes, 1, &rider.bounds(), 8).is_empty());
    }

    #[test]
    fn landing_on_an_old_platform_expires_when_the_new_pose_is_known() {
        let mut s = solids(&[(1, Some(boat(3.0, 62.5))), (12, Some(boat(8.0, 62.5)))]);
        s.mod_roots = vec![7];
        let boxes = [boat(8.0, 62.5)];
        let stands =
            |since, player| s.mod_support(&boxes, player, [3.0, 63.0625, 0.0], 0.6, "a", since);
        assert!(stands(11, 8));
        assert!(!stands(12, 8));
        assert!(!stands(11, 7));
    }

    #[test]
    fn only_space_every_copy_fills_is_certain() {
        let near = boat(0.0, 62.5)
            .bounds()
            .inflate(Vec3::new(50.0, 50.0, 50.0));
        let still = solids(&[(1, Some(boat(0.0, 62.5))), (20, Some(boat(0.0, 62.5)))]);
        let certain = |s: &Solids, now| s.certain("a", &[now], 10, &near, 1);
        let boxes = certain(&still, boat(0.0, 62.5));
        assert_eq!(boxes.len(), 1);
        assert!((boxes[0].bounds().max_position().y - 63.0625).abs() < 2.0e-4);
        // It moved a quarter of a block: what both places fill; more than its width: nothing.
        let nudged = solids(&[(1, Some(boat(0.0, 62.5))), (20, Some(boat(0.25, 62.5)))]);
        let b = certain(&nudged, boat(0.25, 62.5))[0].bounds();
        assert!((b.min_position().x + 0.4375).abs() < 2.0e-4, "{b:?}");
        assert!((b.max_position().x - 0.6875).abs() < 2.0e-4, "{b:?}");
        let gone_by = solids(&[(1, Some(boat(0.0, 62.5))), (20, Some(boat(2.0, 62.5)))]);
        assert!(certain(&gone_by, boat(2.0, 62.5)).is_empty());
        // Placed since, or gone since.
        let placed = solids(&[(15, Some(boat(0.0, 62.5))), (20, Some(boat(0.0, 62.5)))]);
        assert!(certain(&placed, boat(0.0, 62.5)).is_empty());
        let left = solids(&[(1, Some(boat(0.0, 62.5))), (20, None)]);
        assert!(left.certain("a", &[], 10, &near, 1).is_empty());
        // One without a history lies where it is.
        let rest = certain(&Solids::default(), boat(0.0, 62.5));
        assert!((rest[0].bounds().max_position().y - 63.0625).abs() < 2.0e-4);
        // Gone for a moment and back in its place: the client may have missed that.
        let back = solids(&[
            (1, Some(boat(0.0, 62.5))),
            (14, None),
            (15, Some(boat(0.0, 62.5))),
            (20, Some(boat(0.0, 62.5))),
        ]);
        assert!(certain(&back, boat(0.0, 62.5)).is_empty());
    }

    #[test]
    fn a_level_no_longer_noted_is_forgotten() {
        let mut s = solids(&[(1, Some(boat(0.0, 62.5))), (2, Some(boat(0.5, 62.5)))]);
        s.ids = vec![8];
        s.note("b", &[boat(0.0, 62.5)], 2 + KEPT);
        assert!(s.levels.contains_key("a") && s.levels.contains_key("b"));
        s.note("b", &[boat(0.0, 62.5)], 3 + KEPT);
        assert!(!s.levels.contains_key("a") && s.levels.contains_key("b"));
    }

    #[test]
    fn a_client_that_answers_nothing_is_given_the_kept_ticks_only() {
        assert_eq!(heard_since(1000, Some(995), 0), 989);
        assert_eq!(heard_since(1000, None, 200), 988);
        assert_eq!(heard_since(1000, Some(3), 0), 960);
        assert_eq!(heard_since(3, None, 50), 0);
    }
}
