//! Sharded priority queue for streaming worker jobs.
//!
//! Replaces the single `Mutex<BinaryHeap<Queued>>` with bucket 0 (`urgent`,
//! holding `at.is_none()` jobs and all `Job::Save` jobs) plus 16 tiered
//! column-job buckets (`1..=16`) partitioned monotonically by `priority`.
//!
//! Because bucket indices are monotonic with `Queued::priority`, the lowest
//! set bit in `non_empty` always identifies the bucket holding the globally
//! highest-priority (lowest numeric `priority`) queued job. Lock-free atomics
//! (`non_empty`, `total_len`, `save_count`, and per-bucket capacities) let
//! `is_empty`, `len`, `queued`, empty `next` polls, and census reads avoid
//! taking any mutex.
use super::{Job, Queued};
use crate::fast_hash::FxHashSet;
use horizon_threads::jobs::{Class, Rank};
use std::{
    collections::BinaryHeap,
    convert::Infallible,
    sync::{
        Mutex,
        atomic::{AtomicU32, AtomicUsize, Ordering},
    },
};

/// Number of tiered buckets for column-scoped jobs (`1..=TIER_COUNT`).
const TIER_COUNT: usize = 16;
/// Total bucket count: bucket 0 (`urgent`) + `TIER_COUNT` tiered buckets.
const BUCKET_COUNT: usize = 1 + TIER_COUNT;
/// Matches `job_order::AFTER_PLAYERS` (`1 << 40`).
const AFTER_PLAYERS: i64 = 1 << 40;
/// `4 * AFTER_PLAYERS`: base priority of pregeneration band jobs.
const BAND_BASE: i64 = AFTER_PLAYERS * 4;
/// Threshold below `BAND_BASE` separating deferred extra meshes from band decorations.
const BAND_DECORATE_FLOOR: i64 = BAND_BASE - (1 << 35);

/// Monotonic mapping from `Queued::priority` to tiered bucket index `1..=16`.
///
/// For any `p1 <= p2`, `tier_for_priority(p1) <= tier_for_priority(p2)`.
#[inline]
fn tier_for_priority(p: i64) -> usize {
    if p < 16 {
        1
    } else if p < 64 {
        2
    } else if p < 144 {
        3
    } else if p < 256 {
        4
    } else if p < 400 {
        5
    } else if p < 676 {
        6
    } else if p < 1024 {
        7
    } else if p < 1600 {
        8
    } else if p < 2500 {
        9
    } else if p < 4096 {
        10
    } else if p < 16384 {
        11
    } else if p < (1 << 24) {
        12
    } else if p < AFTER_PLAYERS {
        13
    } else if p < BAND_DECORATE_FLOOR {
        14
    } else if p < BAND_BASE {
        15
    } else {
        16
    }
}

/// Bucket index (`0..BUCKET_COUNT`) for `item`.
///
/// All column-less jobs (`at.is_none()`) and all `Job::Save` jobs go into
/// bucket 0 so urgent work and abort-mode save handling only ever touch
/// bucket 0.
#[inline]
fn bucket_for(item: &Queued) -> usize {
    if item.at.is_none() || matches!(item.job, Job::Save(..)) {
        0
    } else {
        tier_for_priority(item.priority)
    }
}

/// Lock-free snapshot returned by [`JobQueue::lock`] for read-only callers
/// (`queue_census.rs`).
pub(super) struct QueueCensusView {
    len: usize,
    capacity: usize,
}

impl QueueCensusView {
    #[inline]
    pub(super) fn len(&self) -> usize {
        self.len
    }

    #[inline]
    pub(super) fn capacity(&self) -> usize {
        self.capacity
    }
}

/// Sharded priority queue backing `Shared::queue`.
pub(super) struct JobQueue {
    /// Bucket 0: `at.is_none()` jobs (`Save`, `Free`) and any `Job::Save`.
    urgent: Mutex<BinaryHeap<Queued>>,
    /// Buckets `1..=16`: column-scoped jobs tiered monotonically by `priority`.
    buckets: [Mutex<BinaryHeap<Queued>>; TIER_COUNT],
    /// Bitmask of non-empty buckets (bit `i` corresponds to bucket `i`).
    /// Every bit is updated strictly while holding that bucket's mutex.
    non_empty: AtomicU32,
    /// Total queued job count across all buckets.
    total_len: AtomicUsize,
    /// Number of `Job::Save` items currently queued in bucket 0.
    save_count: AtomicUsize,
    /// Cached `BinaryHeap::capacity()` per bucket for lock-free census reads.
    bucket_caps: [AtomicUsize; BUCKET_COUNT],
}

impl JobQueue {
    pub(super) fn new() -> Self {
        Self {
            urgent: Mutex::new(BinaryHeap::new()),
            buckets: std::array::from_fn(|_| Mutex::new(BinaryHeap::new())),
            non_empty: AtomicU32::new(0),
            total_len: AtomicUsize::new(0),
            save_count: AtomicUsize::new(0),
            bucket_caps: std::array::from_fn(|_| AtomicUsize::new(0)),
        }
    }

    #[inline]
    fn bucket(&self, idx: usize) -> &Mutex<BinaryHeap<Queued>> {
        if idx == 0 {
            &self.urgent
        } else {
            &self.buckets[idx - 1]
        }
    }

    #[inline]
    fn set_bit(&self, idx: usize) {
        self.non_empty.fetch_or(1u32 << idx, Ordering::Release);
    }

    #[inline]
    fn clear_bit(&self, idx: usize) {
        self.non_empty.fetch_and(!(1u32 << idx), Ordering::Release);
    }

    #[inline]
    fn record_cap(&self, idx: usize, cap: usize) {
        self.bucket_caps[idx].store(cap, Ordering::Relaxed);
    }

    /// Lock-free read-only snapshot matching the `queue.lock().unwrap()` call
    /// shape used by `queue_census.rs`.
    #[inline]
    pub(super) fn lock(&self) -> Result<QueueCensusView, Infallible> {
        let len = self.total_len.load(Ordering::Relaxed);
        let mut capacity = 0usize;
        for cap in &self.bucket_caps {
            capacity += cap.load(Ordering::Relaxed);
        }
        Ok(QueueCensusView { len, capacity })
    }

    /// Whether the queue has no items (lock-free).
    #[inline]
    pub(super) fn is_empty(&self) -> bool {
        self.non_empty.load(Ordering::Acquire) == 0
    }

    /// Approximate total number of queued jobs (lock-free).
    #[inline]
    pub(super) fn len(&self) -> usize {
        self.total_len.load(Ordering::Relaxed)
    }

    /// Number of jobs reported to `horizon_threads::jobs::Source::queued`
    /// without acquiring any mutex.
    #[inline]
    pub(super) fn queued(&self, aborted: bool) -> usize {
        if aborted {
            // Only saves run while aborted, one worker per save: reporting two
            // when two are pending lets the first save's worker wake a peer
            // instead of running both saves in series.
            self.save_count.load(Ordering::Acquire).min(2)
        } else {
            self.total_len.load(Ordering::Relaxed)
        }
    }

    /// Highest-priority job rank currently queued, for `Source::next`.
    pub(super) fn peek_rank(&self, aborted: bool) -> Option<Rank> {
        if aborted {
            if self.save_count.load(Ordering::Acquire) == 0 {
                return None;
            }
            let urgent = self.urgent.lock().unwrap();
            return urgent
                .iter()
                .filter(|q| matches!(q.job, Job::Save(..)))
                .map(|q| Rank::new(Class::Urgent, q.priority))
                .next();
        }
        loop {
            let mask = self.non_empty.load(Ordering::Acquire);
            if mask == 0 {
                return None;
            }
            let idx = mask.trailing_zeros() as usize;
            if idx >= BUCKET_COUNT {
                return None;
            }
            let guard = self.bucket(idx).lock().unwrap();
            if let Some(q) = guard.peek() {
                // Jobs without a column (saves, meshes to free) go first.
                let class = if q.at.is_none() {
                    Class::Urgent
                } else {
                    Class::Near
                };
                return Some(Rank::new(class, q.priority));
            }
            // Bucket emptied between loading `non_empty` and acquiring its lock.
            // Its popping thread cleared its bit under lock before unlocking.
        }
    }

    /// Push a single job into its target bucket.
    pub(super) fn push(&self, item: Queued) {
        let idx = bucket_for(&item);
        let is_save = matches!(item.job, Job::Save(..));
        let mut guard = self.bucket(idx).lock().unwrap();
        guard.push(item);
        self.record_cap(idx, guard.capacity());
        if is_save {
            self.save_count.fetch_add(1, Ordering::Release);
        }
        self.total_len.fetch_add(1, Ordering::Release);
        self.set_bit(idx);
    }

    /// Push a batch of jobs, acquiring each touched bucket's lock at most once.
    /// Returns whether the queue is non-empty after the push.
    pub(super) fn extend(&self, items: impl IntoIterator<Item = Queued>) -> bool {
        let mut per_bucket: [Vec<Queued>; BUCKET_COUNT] = std::array::from_fn(|_| Vec::new());
        let mut any = false;
        for item in items {
            let idx = bucket_for(&item);
            per_bucket[idx].push(item);
            any = true;
        }
        if !any {
            return !self.is_empty();
        }
        for (idx, mut batch) in per_bucket.into_iter().enumerate() {
            if batch.is_empty() {
                continue;
            }
            let count = batch.len();
            let saves = if idx == 0 {
                batch
                    .iter()
                    .filter(|item| matches!(item.job, Job::Save(..)))
                    .count()
            } else {
                0
            };
            let mut guard = self.bucket(idx).lock().unwrap();
            guard.extend(batch.drain(..));
            self.record_cap(idx, guard.capacity());
            if saves > 0 {
                self.save_count.fetch_add(saves, Ordering::Release);
            }
            self.total_len.fetch_add(count, Ordering::Release);
            self.set_bit(idx);
        }
        true
    }

    /// Pop the highest-priority queued job across all buckets.
    pub(super) fn pop(&self) -> Option<Queued> {
        loop {
            let mask = self.non_empty.load(Ordering::Acquire);
            if mask == 0 {
                return None;
            }
            let idx = mask.trailing_zeros() as usize;
            if idx >= BUCKET_COUNT {
                return None;
            }
            let mut guard = self.bucket(idx).lock().unwrap();
            if let Some(item) = guard.pop() {
                if matches!(item.job, Job::Save(..)) {
                    self.save_count.fetch_sub(1, Ordering::Release);
                }
                self.total_len.fetch_sub(1, Ordering::Release);
                if guard.is_empty() {
                    self.clear_bit(idx);
                }
                return Some(item);
            }
        }
    }

    /// Pop a `Job::Save` item from bucket 0 while leaving any non-save urgent
    /// jobs untouched. Used when `aborted` is set so workers neither lose saves
    /// nor stall on non-save urgent work (`Free`, `LightView`).
    pub(super) fn pop_save(&self) -> Option<Queued> {
        if self.save_count.load(Ordering::Acquire) == 0 {
            return None;
        }
        let mut guard = self.urgent.lock().unwrap();
        if guard.is_empty() {
            return None;
        }
        let item = if matches!(guard.peek(), Some(q) if matches!(q.job, Job::Save(..))) {
            guard.pop()
        } else {
            let mut vec = std::mem::take(&mut *guard).into_vec();
            let pos = vec
                .iter()
                .enumerate()
                .filter(|(_, q)| matches!(q.job, Job::Save(..)))
                .min_by(|(_, a), (_, b)| a.priority.cmp(&b.priority).then(a.order.cmp(&b.order)))
                .map(|(i, _)| i);
            let extracted = pos.map(|i| vec.swap_remove(i));
            *guard = BinaryHeap::from(vec);
            extracted
        };
        if item.is_some() {
            self.record_cap(0, guard.capacity());
            self.save_count.fetch_sub(1, Ordering::Release);
            self.total_len.fetch_sub(1, Ordering::Release);
            if guard.is_empty() {
                self.clear_bit(0);
            }
        }
        item
    }

    /// Take all jobs from tiered buckets `1..=16` for off-lock priority
    /// recomputation (`Streaming::requeue`), leaving urgent bucket 0 untouched.
    pub(super) fn take_column_jobs(&self) -> Vec<Queued> {
        let mask = self.non_empty.load(Ordering::Acquire) & !1u32;
        if mask == 0 {
            return Vec::new();
        }
        let mut out = Vec::new();
        for idx in 1..BUCKET_COUNT {
            if (mask & (1u32 << idx)) == 0 {
                continue;
            }
            let mut guard = self.bucket(idx).lock().unwrap();
            if guard.is_empty() {
                continue;
            }
            let drained = std::mem::take(&mut *guard).into_vec();
            let count = drained.len();
            self.clear_bit(idx);
            self.record_cap(idx, 0);
            self.total_len.fetch_sub(count, Ordering::Release);
            drop(guard);
            out.extend(drained);
        }
        out
    }

    /// Drop queued column jobs belonging strictly to `gone`, keeping urgent jobs
    /// and any job that still has a column outside `gone`.
    pub(super) fn release_columns(&self, gone: &FxHashSet<(i32, i32)>) -> usize {
        if gone.is_empty() {
            return 0;
        }
        let mask = self.non_empty.load(Ordering::Acquire) & !1u32;
        if mask == 0 {
            return 0;
        }
        let mut released = 0usize;
        for idx in 1..BUCKET_COUNT {
            if (mask & (1u32 << idx)) == 0 {
                continue;
            }
            let mut guard = self.bucket(idx).lock().unwrap();
            if guard.is_empty() {
                continue;
            }
            let before = guard.len();
            guard.retain(|job| job.at.is_none() || job.columns().any(|at| !gone.contains(&at)));
            let removed = before - guard.len();
            if removed > 0 {
                if guard.is_empty() {
                    self.clear_bit(idx);
                }
                self.record_cap(idx, guard.capacity());
                self.total_len.fetch_sub(removed, Ordering::Release);
                released += removed;
            }
        }
        released
    }

    /// Retain only jobs matching `keep` across all non-empty buckets.
    pub(super) fn retain(&self, mut keep: impl FnMut(&Queued) -> bool) {
        let mask = self.non_empty.load(Ordering::Acquire);
        if mask == 0 {
            return;
        }
        for idx in 0..BUCKET_COUNT {
            if (mask & (1u32 << idx)) == 0 {
                continue;
            }
            let mut guard = self.bucket(idx).lock().unwrap();
            if guard.is_empty() {
                continue;
            }
            let before = guard.len();
            let mut saves_removed = 0usize;
            guard.retain(|job| {
                let kept = keep(job);
                if !kept && idx == 0 && matches!(job.job, Job::Save(..)) {
                    saves_removed += 1;
                }
                kept
            });
            let removed = before - guard.len();
            if removed > 0 {
                if guard.is_empty() {
                    self.clear_bit(idx);
                }
                self.record_cap(idx, guard.capacity());
                if saves_removed > 0 {
                    self.save_count.fetch_sub(saves_removed, Ordering::Release);
                }
                self.total_len.fetch_sub(removed, Ordering::Release);
            }
        }
    }

    /// Discard all queued jobs except `Job::Save` items (`abort_generation`).
    pub(super) fn retain_saves(&self) {
        let mask = self.non_empty.load(Ordering::Acquire);
        if mask == 0 {
            return;
        }
        // Clear tiered buckets 1..=16 first.
        for idx in 1..BUCKET_COUNT {
            if (mask & (1u32 << idx)) == 0 {
                continue;
            }
            let mut guard = self.bucket(idx).lock().unwrap();
            if guard.is_empty() {
                continue;
            }
            let removed = guard.len();
            guard.clear();
            self.clear_bit(idx);
            self.record_cap(idx, guard.capacity());
            self.total_len.fetch_sub(removed, Ordering::Release);
        }
        // Filter bucket 0 down to saves only.
        let mut urgent = self.urgent.lock().unwrap();
        let before = urgent.len();
        let mut saves = Vec::new();
        for item in std::mem::take(&mut *urgent).into_vec() {
            if matches!(item.job, Job::Save(..)) {
                saves.push(item);
            }
        }
        let kept_saves = saves.len();
        *urgent = BinaryHeap::from(saves);
        if urgent.is_empty() {
            self.clear_bit(0);
        }
        self.record_cap(0, urgent.capacity());
        let removed = before - kept_saves;
        if removed > 0 {
            self.total_len.fetch_sub(removed, Ordering::Release);
        }
        self.save_count.store(kept_saves, Ordering::Release);
    }

    /// Drain all queued jobs from every bucket (used by tests).
    #[cfg(test)]
    pub(super) fn drain_all(&self) -> Vec<Queued> {
        let mut out = Vec::new();
        for idx in 0..BUCKET_COUNT {
            let mut guard = self.bucket(idx).lock().unwrap();
            if guard.is_empty() {
                continue;
            }
            let drained = std::mem::take(&mut *guard).into_vec();
            let count = drained.len();
            self.clear_bit(idx);
            self.record_cap(idx, 0);
            if idx == 0 {
                let saves = drained
                    .iter()
                    .filter(|item| matches!(item.job, Job::Save(..)))
                    .count();
                if saves > 0 {
                    self.save_count.fetch_sub(saves, Ordering::Release);
                }
            }
            self.total_len.fetch_sub(count, Ordering::Release);
            drop(guard);
            out.extend(drained);
        }
        out
    }
}
