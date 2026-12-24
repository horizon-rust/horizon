use super::Viewer;
use crate::fast_hash::FxHashMap;

type Cell = (i32, i32);

/// A viewer covers whole buckets of 8×8 chunks, with an exact test at the edges.
/// Index the viewer slots, not entity ids (a slot can change owners between ticks).
#[derive(Clone, Copy, PartialEq)]
struct Area {
    lo: Cell,
    hi: Cell,
}

impl Area {
    fn of(v: &Viewer) -> Option<Self> {
        // Bound the index even for a caller with an unusually large view distance.
        if v.sources.is_some() || !(0..=128).contains(&v.view_distance) {
            return None;
        }
        let r = v.view_distance + 1;
        let x = (v.position[0].floor() as i32) >> 4;
        let z = (v.position[2].floor() as i32) >> 4;
        Some(Self {
            lo: (x - r, z - r),
            hi: (x + r, z + r),
        })
    }

    fn contains(self, (x, z): Cell) -> bool {
        (self.lo.0..=self.hi.0).contains(&x) && (self.lo.1..=self.hi.1).contains(&z)
    }

    fn buckets(self) -> Self {
        Self {
            lo: bucket(self.lo),
            hi: bucket(self.hi),
        }
    }

    fn cells(self) -> impl Iterator<Item = Cell> {
        (self.lo.0..=self.hi.0).flat_map(move |x| (self.lo.1..=self.hi.1).map(move |z| (x, z)))
    }
}

fn bucket((x, z): Cell) -> Cell {
    (x >> 3, z >> 3)
}

#[derive(Default)]
pub(super) struct Areas {
    buckets: FxHashMap<Cell, Vec<usize>>,
    slots: Vec<Option<Area>>,
    near: Vec<Vec<usize>>,
    pub(super) full: Vec<bool>,
}

impl Areas {
    /// Walk occupied chunks once in encounter order so even the ordering of starts is unchanged.
    /// Aliases and remote cameras need the full sweep. Small worlds cost less to scan directly.
    pub(super) fn update(
        &mut self,
        viewers: &[Viewer],
        chunks: &[Cell],
        alias: bool,
        full: impl Fn(&Viewer) -> bool,
    ) {
        self.full.clear();
        self.full.extend(viewers.iter().map(full));
        if !self.full.iter().any(|&v| v) {
            return;
        }
        let indexed = !alias && chunks.len() >= 128 && viewers.len() >= 2;
        self.near.resize_with(viewers.len(), Vec::new);
        self.slots.resize(self.slots.len().max(viewers.len()), None);
        for (i, slot) in self.slots.iter_mut().enumerate() {
            let next = viewers.get(i).filter(|_| indexed).and_then(Area::of);
            if *slot == next {
                continue;
            }
            let old = slot.map(Area::buckets);
            let new = next.map(Area::buckets);
            if old != new {
                if let Some(last) = old {
                    for key in last
                        .cells()
                        .filter(|&k| !new.is_some_and(|a| a.contains(k)))
                    {
                        let row = self.buckets.get_mut(&key).unwrap();
                        row.swap_remove(row.iter().position(|&v| v == i).unwrap());
                        if row.is_empty() {
                            self.buckets.remove(&key);
                        }
                    }
                }
                if let Some(current) = new {
                    for key in current
                        .cells()
                        .filter(|&k| !old.is_some_and(|a| a.contains(k)))
                    {
                        self.buckets.entry(key).or_default().push(i);
                    }
                }
            }
            *slot = next;
        }
        self.slots.truncate(viewers.len());
        if self.buckets.is_empty() {
            return;
        }
        for near in &mut self.near {
            near.clear();
        }
        for (index, &cell) in chunks.iter().enumerate() {
            if let Some(slots) = self.buckets.get(&bucket(cell)) {
                for &slot in slots {
                    if self.full[slot] && self.slots[slot].is_some_and(|area| area.contains(cell)) {
                        self.near[slot].push(index);
                    }
                }
            }
        }
    }

    pub(super) fn sweep(
        &self,
        slot: usize,
        viewer: &mut Viewer,
        len: usize,
    ) -> impl Iterator<Item = usize> + '_ {
        let near = self.slots[slot].map(|area| {
            // A skipped cell can no longer count as tracked whole on a return trip.
            viewer
                .tracker
                .verified
                .retain(|&cell, _| area.contains(cell));
            self.near[slot].as_slice()
        });
        (0..near.map_or(len, <[_]>::len)).map(move |i| near.map_or(i, |row| row[i]))
    }
}

/// Only reset and merge pages the last sweep wrote. Untouched flags stay zero, so
/// the hot packet send loop still gets a direct byte lookup with no epoch test.
const PAGE: usize = 64;

#[derive(Default)]
pub(super) struct Flags {
    bytes: Vec<u8>,
    epochs: Vec<u32>,
    epoch: u32,
    dirty: Vec<usize>,
}

impl Flags {
    pub(super) fn begin(&mut self, len: usize) {
        for page in self.dirty.drain(..) {
            self.bytes[page * PAGE..(page + 1) * PAGE].fill(0);
        }
        self.epoch = self.epoch.wrapping_add(1);
        if self.epoch == 0 {
            self.epochs.fill(0);
            self.epoch = 1;
        }
        let pages = len.div_ceil(PAGE);
        if pages > self.epochs.len() {
            self.epochs.resize(pages, 0);
            self.bytes.resize(pages * PAGE, 0);
        }
    }

    #[inline]
    pub(super) fn set(&mut self, index: usize, flag: u8) {
        let page = index / PAGE;
        if self.epochs[page] != self.epoch {
            if flag == 0 {
                return;
            }
            self.epochs[page] = self.epoch;
            self.dirty.push(page);
        }
        self.bytes[index] = flag;
    }

    pub(super) fn merge(&self, wanted: &mut [u8]) {
        for &page in &self.dirty {
            let start = page * PAGE;
            let range = start..(start + PAGE).min(wanted.len());
            for (all, flag) in wanted[range.clone()].iter_mut().zip(&self.bytes[range]) {
                *all |= *flag;
            }
        }
    }
}

impl std::ops::Index<usize> for Flags {
    type Output = u8;
    #[inline]
    fn index(&self, index: usize) -> &u8 {
        &self.bytes[index]
    }
}
