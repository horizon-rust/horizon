//! Decorations handed to the workers together. Most chunks wait for one decorated just before them, so
//! each step of vanilla's order used to be a round trip through the thread that ticks. Here a worker
//! that ends a decoration starts what waited for it.
use super::Proto;
use crate::fast_hash::FxHashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

type Key = (i32, i32);

struct Centre {
    region: [Key; 9],
    priority: i64,
    /// How many earlier decorations share a proto chunk with this one and haven't ended.
    waits: usize,
    /// Whether a worker has its proto chunks, or has had them.
    started: bool,
    /// The later ones that wait for this one.
    next: Vec<Key>,
}
struct Held {
    /// None while a worker decorates with it.
    proto: Option<Proto>,
    /// The decorations that still need it.
    users: Vec<Key>,
}
#[derive(Default)]
struct State {
    centres: FxHashMap<Key, Centre>,
    protos: FxHashMap<Key, Held>,
}
/// Decorations whose turn has come, with their priorities.
pub(super) type Ready = Vec<(Key, i64)>;

#[derive(Default)]
pub(super) struct Chain(Mutex<State>);

impl Chain {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
    /// Adds the decoration of `region` after all that are here. `take` gives the proto chunks that aren't
    /// here yet; without all of them (`there`) nothing is added. Some(true) when it can start at once.
    pub(super) fn add(
        &self,
        at: Key,
        region: [Key; 9],
        priority: i64,
        there: impl Fn(Key) -> bool,
        mut take: impl FnMut(Key) -> Proto,
    ) -> Option<bool> {
        let State { centres, protos } = &mut *self.state();
        if !(region.iter()).all(|key| protos.contains_key(key) || there(*key)) {
            return None;
        }
        let mut before = Vec::new();
        for key in region {
            let held = protos.entry(key).or_insert_with(|| Held {
                proto: Some(take(key)),
                users: Vec::new(),
            });
            before.extend_from_slice(&held.users);
            held.users.push(at);
        }
        before.sort_unstable();
        before.dedup();
        for earlier in &before {
            let earlier = centres.get_mut(earlier).expect("a user is a centre");
            earlier.next.push(at);
        }
        let centre = Centre {
            region,
            priority,
            waits: before.len(),
            started: false,
            next: Vec::new(),
        };
        centres.insert(at, centre);
        Some(before.is_empty())
    }
    /// The proto chunks of a decoration whose turn it is, or None after [`Self::clear`].
    pub(super) fn start(&self, at: Key) -> Option<([Key; 9], Box<[Proto; 9]>)> {
        let State { centres, protos } = &mut *self.state();
        let centre = centres.get_mut(&at)?;
        centre.started = true;
        let region = centre.region;
        let taken = region.map(|key| {
            let held = protos.get_mut(&key).expect("held for its users");
            held.proto.take().expect("one decoration at a time")
        });
        Some((region, Box::new(taken)))
    }
    /// Takes the proto chunks back: gives those no other decoration here needs, and what can start now.
    pub(super) fn end(
        &self,
        at: Key,
        region: [Key; 9],
        decorated: [Proto; 9],
    ) -> (Vec<(Key, Proto)>, Ready) {
        let State { centres, protos } = &mut *self.state();
        let Some(centre) = centres.remove(&at) else {
            return (region.into_iter().zip(decorated).collect(), Vec::new());
        };
        let mut free = Vec::new();
        for (key, proto) in region.into_iter().zip(decorated) {
            let held = protos.get_mut(&key).expect("held for its users");
            held.users.retain(|user| *user != at);
            if held.users.is_empty() {
                protos.remove(&key);
                free.push((key, proto));
            } else {
                held.proto = Some(proto);
            }
        }
        let mut ready = Vec::new();
        for key in centre.next {
            let next = centres.get_mut(&key).expect("it waits");
            next.waits -= 1;
            if next.waits == 0 {
                ready.push((key, next.priority));
            }
        }
        (free, ready)
    }
    /// Gives up what hasn't started: those decorations, and the proto chunks no worker has as they are now.
    /// Those a worker has come with its result.
    pub(super) fn clear(&self) -> (Vec<(Key, Proto)>, Vec<Key>) {
        let state = std::mem::take(&mut *self.state());
        let protos = (state.protos.into_iter())
            .filter_map(|(key, held)| Some((key, held.proto?)))
            .collect();
        let dropped = (state.centres.into_iter())
            .filter_map(|(at, centre)| (!centre.started).then_some(at))
            .collect();
        (protos, dropped)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever order the workers end in, each proto chunk is decorated by the same centres in the same order as
    /// one after the other, and comes back once.
    #[test]
    fn every_chunk_sees_its_decorations_in_the_order_they_were_added() {
        const SIDE: i32 = 9;
        let region =
            |(x, z): Key| std::array::from_fn(|i| (x + i as i32 % 3 - 1, z + i as i32 / 3 - 1));
        let mut order: Vec<Key> = (0..SIDE * SIDE).map(|i| (i % SIDE, i / SIDE)).collect();
        order.sort_by_key(|&(x, z)| (x * 7 + z * 13) % 31);
        let mut expected = FxHashMap::<Key, Vec<Key>>::default();
        for &at in &order {
            for key in region(at) {
                expected.entry(key).or_default().push(at);
            }
        }
        for seed in 0..20usize {
            let chain = Chain::default();
            let (mut ready, mut running) = (Vec::new(), Vec::new());
            let (mut added, mut step) = (order.iter(), seed);
            let mut back = FxHashMap::<Key, Vec<Key>>::default();
            loop {
                step = step.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                let pick = step >> 33;
                // All are added before any ends: what has left the chain could not be used again here.
                if let Some(&at) = added.next() {
                    let there = |_: Key| true;
                    let take = |_: Key| Box::new(Vec::<Key>::new()) as Proto;
                    if chain.add(at, region(at), 0, there, take) == Some(true) {
                        ready.push(at);
                    }
                } else if !ready.is_empty() && (pick & 1 == 0 || running.is_empty()) {
                    let at = ready.swap_remove(pick % ready.len());
                    running.push((at, chain.start(at).unwrap().1));
                } else if !running.is_empty() {
                    let (at, mut protos) = running.swap_remove(pick % running.len());
                    for proto in protos.iter_mut() {
                        proto.downcast_mut::<Vec<Key>>().unwrap().push(at);
                    }
                    let (free, next) = chain.end(at, region(at), *protos);
                    ready.extend(next.into_iter().map(|(at, _)| at));
                    for (key, proto) in free {
                        let log = *proto.downcast::<Vec<Key>>().unwrap();
                        assert!(back.insert(key, log).is_none(), "{key:?} came back twice");
                    }
                } else {
                    break;
                }
            }
            assert!(back == expected, "seed {seed}");
        }
    }
}
