//! Host-only Level 1 timings. Per-thread inline aggregation keeps both inclusive and exclusive
//! (`self`) totals without a flat per-thread call cap. No arguments or game data are retained.
//! Start/stop must run outside mod calls; stop drains in-flight guards. Repeated start is a
//! no-op; repeated stop preserves the last report.
#[path = "profiler/firefox.rs"]
mod firefox;
use crate::content::crash::ModCall;
use std::cell::{Cell, UnsafeCell};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering::SeqCst};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

const THREADS: usize = 64;
const STACK_DEPTH: usize = 64;
// This cannot index any real stack frame, even after depth/thread exhaustion.
const OVERFLOW: usize = usize::MAX;
pub(crate) static ENABLED: AtomicBool = AtomicBool::new(false);
static EPOCH: AtomicUsize = AtomicUsize::new(0);
// Unlike the admission epoch, this remains valid while stop drains existing guards.
static POOL_EPOCH: AtomicUsize = AtomicUsize::new(0);
static ACTIVE: AtomicUsize = AtomicUsize::new(0);
static POOL: AtomicPtr<Pool> = AtomicPtr::new(std::ptr::null_mut());
static CONTROL: Mutex<()> = Mutex::new(());
thread_local! { static SLOT: Cell<(usize, usize)> = const { Cell::new((0, 0)) }; }

/// One call, shared by native and wasm timing producers. Names are resolved at load time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Record {
    pub mod_id: &'static str,
    pub hook: &'static str,
    pub part: Option<&'static str>,
    pub nanoseconds: u64,
}
/// Inclusive and exclusive (`self`) nanoseconds; bucket 0 contains 0 and 1, bucket n contains [2^n, 2^(n+1)).
#[derive(Clone, Debug)]
pub(crate) struct Aggregate {
    pub count: u64,
    pub total: u128,
    pub self_total: u128,
    pub min: u64,
    pub max: u64,
    pub histogram: [u64; 64],
}
impl Default for Aggregate {
    fn default() -> Self {
        Self {
            count: 0,
            total: 0,
            self_total: 0,
            min: 0,
            max: 0,
            histogram: [0; 64],
        }
    }
}
impl Aggregate {
    fn add(&mut self, inclusive_ns: u64, self_ns: u64) {
        self.min = if self.count == 0 {
            inclusive_ns
        } else {
            self.min.min(inclusive_ns)
        };
        self.count += 1;
        self.total += u128::from(inclusive_ns);
        self.self_total += u128::from(self_ns);
        self.max = self.max.max(inclusive_ns);
        self.histogram[(63 - inclusive_ns.max(1).leading_zeros()) as usize] += 1;
    }
    fn merge(&mut self, other: &Self) {
        if other.count == 0 {
            return;
        }
        self.min = if self.count == 0 {
            other.min
        } else {
            self.min.min(other.min)
        };
        self.count += other.count;
        self.total += other.total;
        self.self_total += other.self_total;
        self.max = self.max.max(other.max);
        for (dst, src) in self.histogram.iter_mut().zip(&other.histogram) {
            *dst += *src;
        }
    }
}
type Key = (&'static str, &'static str, Option<&'static str>);
#[derive(Default, Debug)]
pub(crate) struct Report {
    pub calls: BTreeMap<Key, Aggregate>,
    /// Capacity exhaustion (threads or nesting depth) is explicit, never silently hidden.
    pub dropped: usize,
}
impl Report {
    #[cfg(test)]
    fn completed(&mut self, stored: StoredRecord) {
        if stored.completed {
            self.record(stored.record);
        } else {
            self.dropped += 1;
        }
    }
    #[cfg(test)]
    fn record(&mut self, record: Record) {
        self.calls
            .entry((record.mod_id, record.hook, record.part))
            .or_default()
            .add(record.nanoseconds, record.nanoseconds);
    }
    fn merge_table(&mut self, calls: &BTreeMap<Key, Aggregate>) {
        for (key, agg) in calls {
            self.calls.entry(*key).or_default().merge(agg);
        }
    }
    /// Mods sorted by self time (no double-counting nested hooks), then hooks/parts by self time.
    pub fn summary(&self) -> String {
        use std::fmt::Write;
        let mut mods = BTreeMap::<_, u128>::new();
        let mut grand_self = 0u128;
        for ((id, _, _), a) in &self.calls {
            *mods.entry(*id).or_default() += a.self_total;
            grand_self += a.self_total;
        }
        let mut mods: Vec<_> = mods.into_iter().collect();
        mods.sort_by_key(|(id, self_total)| (std::cmp::Reverse(*self_total), *id));
        let mut text = format!(
            "Mod call timings (self={} total; dropped: {}; avg/p95/max inclusive)\n",
            fmt_ns(grand_self),
            self.dropped
        );
        for (id, self_total) in mods {
            let pct = share_pct(self_total, grand_self);
            writeln!(text, "{id}: self={} ({pct:.1}%)", fmt_ns(self_total)).unwrap();
            let mut calls: Vec<_> = self
                .calls
                .iter()
                .filter(|((m, _, _), _)| *m == id)
                .collect();
            calls.sort_by_key(|(key, a)| {
                (
                    std::cmp::Reverse(a.self_total),
                    std::cmp::Reverse(a.total),
                    **key,
                )
            });
            for ((_, hook, part), a) in calls {
                let avg = if a.count == 0 {
                    0
                } else {
                    a.total / u128::from(a.count)
                };
                let p95 = histogram_percentile(&a.histogram, a.count, 95, 100).min(a.max);
                writeln!(
                    text,
                    "  {hook} [{}]: count={} self={} avg={} p95={} max={}",
                    part.unwrap_or("-"),
                    a.count,
                    fmt_ns(a.self_total),
                    fmt_ns(avg),
                    fmt_ns(u128::from(p95)),
                    fmt_ns(u128::from(a.max)),
                )
                .unwrap();
            }
        }
        text
    }
}
fn fmt_ns(ns: u128) -> String {
    if ns < 1_000 {
        format!("{ns}ns")
    } else if ns < 1_000_000 {
        format!("{:.2}us", ns as f64 / 1_000.0)
    } else if ns < 1_000_000_000 {
        format!("{:.2}ms", ns as f64 / 1_000_000.0)
    } else {
        format!("{:.2}s", ns as f64 / 1_000_000_000.0)
    }
}
fn share_pct(part: u128, whole: u128) -> f64 {
    if whole == 0 {
        0.0
    } else {
        (part as f64 / whole as f64) * 100.0
    }
}
fn histogram_percentile(histogram: &[u64; 64], count: u64, num: u64, den: u64) -> u64 {
    if count == 0 {
        return 0;
    }
    let target = (u128::from(count) * u128::from(num)).div_ceil(u128::from(den));
    let mut seen = 0u128;
    for (bucket, &hits) in histogram.iter().enumerate() {
        seen += u128::from(hits);
        if seen >= target {
            return if bucket == 0 {
                1
            } else {
                1u64.checked_shl(bucket as u32 + 1)
                    .map_or(u64::MAX, |v| v - 1)
            };
        }
    }
    0
}
#[cfg(test)]
#[derive(Clone, Copy)]
struct StoredRecord {
    record: Record,
    completed: bool,
}
struct Frame {
    mod_id: &'static str,
    hook: &'static str,
    part: Option<&'static str>,
    start_ns: u64,
    child_ns: u64,
    completed: bool,
}
struct ThreadBuffer {
    stack: Vec<Frame>,
    calls: BTreeMap<Key, Aggregate>,
}
struct Buffer {
    inner: UnsafeCell<ThreadBuffer>,
}
// Each thread slot is assigned once via next_thread.fetch_add and touched only by
// its owning thread during an active epoch (ModGuard is !Send via NativeFrame); stop
// reads only after ACTIVE reaches 0.
#[allow(
    unsafe_code,
    reason = "Thread-owned buffers are read only after profiling drains."
)]
unsafe impl Sync for Buffer {}
struct Pool {
    next_thread: AtomicUsize,
    buffers: Vec<Buffer>,
    dropped: AtomicUsize,
    clock: fn() -> u64,
}
fn clock() -> u64 {
    #[cfg(test)]
    tests::CLOCK_READS.fetch_add(1, SeqCst);
    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    ORIGIN
        .get_or_init(Instant::now)
        .elapsed()
        .as_nanos()
        .min(u128::from(u64::MAX)) as u64
}
pub fn is_enabled() -> bool {
    ENABLED.load(std::sync::atomic::Ordering::Relaxed)
}
/// Allocate all thread buffers before enabling. Returns false if already running.
pub fn start() -> bool {
    // Initialize the monotonic origin on the control path, never in the first call.
    clock();
    start_with_clock(clock)
}
fn start_with_clock(clock: fn() -> u64) -> bool {
    let _control = CONTROL.lock().unwrap_or_else(|e| e.into_inner());
    if is_enabled() {
        return false;
    }
    let pool = Box::new(Pool {
        next_thread: AtomicUsize::new(0),
        dropped: AtomicUsize::new(0),
        clock,
        buffers: (0..THREADS)
            .map(|_| Buffer {
                inner: UnsafeCell::new(ThreadBuffer {
                    stack: Vec::with_capacity(STACK_DEPTH),
                    calls: BTreeMap::new(),
                }),
            })
            .collect(),
    });
    POOL.store(Box::into_raw(pool), SeqCst);
    POOL_EPOCH.store(EPOCH.fetch_add(1, SeqCst) + 1, SeqCst);
    ENABLED.store(true, SeqCst);
    true
}
static REPORT: Mutex<Option<Report>> = Mutex::new(None);
/// Stop outside any profiled guard, retaining the report privately for the command.
pub fn stop() {
    let mut report = REPORT.lock().unwrap_or_else(|e| e.into_inner());
    if is_enabled() {
        *report = Some(stop_report());
    }
}
/// The last stopped session's text report, or an empty string before the first stop.
pub fn summary() -> String {
    REPORT
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map_or_else(String::new, Report::summary)
}
/// Export the last stopped session as raw Gecko/Firefox profile JSON, format version 37.
/// Output is limited to 8 MiB; missing reports or oversized output return an error,
/// never an empty or truncated file. Counters remain exact decimal strings. Markers
/// are aggregate snapshots, not sampled execution or an invocation timeline.
pub fn firefox_profile() -> Result<Vec<u8>, String> {
    let report = REPORT.lock().unwrap_or_else(|e| e.into_inner());
    firefox::encode(
        report
            .as_ref()
            .ok_or("No stopped mod profiler session is available")?,
    )
}
/// One merged (mod, hook) row of [`rotate`]: the mod id, the hook, how many calls, their inclusive nanoseconds.
// no wire: a tuple the host's profiler returns in process; it never crosses the mod boundary
pub type CallRow = (String, String, u64, u64);
/// Ends the running session and returns its calls merged by (mod, hook) with the count the pool
/// had no room for, then starts the next session when `restart` is set. For a caller that
/// samples for longer than one pool holds: it rotates every few ticks and adds the rows up. The
/// retained `/modprofile` report is not touched. Call outside any profiled guard.
pub fn rotate(restart: bool) -> (Vec<CallRow>, u64) {
    let report = stop_report();
    if restart {
        start();
    }
    let mut rows = BTreeMap::<(&str, &str), (u64, u128)>::new();
    for ((id, hook, _), a) in &report.calls {
        let row = rows.entry((id, hook)).or_default();
        row.0 += a.count;
        row.1 += a.total;
    }
    let rows = rows
        .into_iter()
        .map(|((id, hook), (count, total))| {
            (
                id.to_owned(),
                hook.to_owned(),
                count,
                u64::try_from(total).unwrap_or(u64::MAX),
            )
        })
        .collect();
    (rows, report.dropped as u64)
}
/// The calls a trace keeps at most, whatever limit is asked.
const TRACE_MAX: usize = 4096;
static TRACE_LIMIT: AtomicUsize = AtomicUsize::new(0);
/// The player whose turn a trace follows; None follows every call.
static TRACE_ACTOR: Mutex<Option<u128>> = Mutex::new(None);
static TRACE_ROWS: Mutex<Vec<(String, String, u64)>> = Mutex::new(Vec::new());
thread_local! { static TURN: Cell<Option<u128>> = const { Cell::new(None) }; }
/// The player whose turn this thread runs now (None between turns), for a trace that follows one player.
pub fn set_turn(player: Option<u128>) {
    TURN.with(|turn| turn.set(player));
}
/// Starts (`limit` above 0, kept calls at most `limit`, 4096 at most) or ends a trace: every
/// completed call, in order, of `actor`'s turns (every call for None), read by [`trace_take`].
/// It only sees calls while the profiler runs. Starting drops what an earlier trace held.
pub fn trace_set(actor: Option<u128>, limit: usize) {
    TRACE_ROWS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    *TRACE_ACTOR.lock().unwrap_or_else(|e| e.into_inner()) = actor;
    TRACE_LIMIT.store(limit.min(TRACE_MAX), SeqCst);
}
/// The calls traced since the last take, oldest first; clears them.
pub fn trace_take() -> Vec<(String, String, u64)> {
    std::mem::take(&mut *TRACE_ROWS.lock().unwrap_or_else(|e| e.into_inner()))
}
/// One atomic read while no trace runs.
fn trace_note(record: &Record) {
    let limit = TRACE_LIMIT.load(SeqCst);
    if limit == 0 {
        return;
    }
    let actor = *TRACE_ACTOR.lock().unwrap_or_else(|e| e.into_inner());
    if actor.is_some() && actor != TURN.with(Cell::get) {
        return;
    }
    let mut rows = TRACE_ROWS.lock().unwrap_or_else(|e| e.into_inner());
    if rows.len() < limit {
        rows.push((
            record.mod_id.to_owned(),
            record.hook.to_owned(),
            record.nanoseconds,
        ));
    }
}
/// Disable, drain active calls, and merge every thread. Call outside any profiled guard.
pub(crate) fn stop_report() -> Report {
    let _control = CONTROL.lock().unwrap_or_else(|e| e.into_inner());
    if !ENABLED.swap(false, SeqCst) {
        return Report::default();
    }
    EPOCH.fetch_add(1, SeqCst);
    while ACTIVE.load(SeqCst) != 0 {
        std::thread::yield_now();
    }
    // No validated entrant can access the old pool after disable/epoch change and drain.
    #[allow(
        unsafe_code,
        reason = "The disabled and drained pool has one owning allocation."
    )]
    let pool = unsafe { Box::from_raw(POOL.swap(std::ptr::null_mut(), SeqCst)) };
    let mut report = Report {
        dropped: pool.dropped.load(SeqCst),
        ..Report::default()
    };
    for buffer in &pool.buffers {
        // All writers have finished, including guards unwound by panics.
        #[allow(
            unsafe_code,
            reason = "Profiling has drained all writers before reading thread tables."
        )]
        let thread = unsafe { &*buffer.inner.get() };
        report.merge_table(&thread.calls);
    }
    report
}
pub(crate) struct Guard {
    timing: Option<mod_vocab::dispatch_scope::Timing>,
}
impl Guard {
    pub(crate) fn into_timing(mut self) -> mod_vocab::dispatch_scope::Timing {
        self.timing
            .take()
            .expect("live profiler guard owns its timing")
    }
}
pub(crate) fn enter(call: ModCall) -> Option<Guard> {
    if !is_enabled() {
        return None;
    }
    let epoch = EPOCH.load(SeqCst);
    #[cfg(test)]
    tests::PAUSE.with(|p| {
        if let Some(pause) = p.take() {
            pause();
        }
    });
    ACTIVE.fetch_add(1, SeqCst);
    if !ENABLED.load(SeqCst) || EPOCH.load(SeqCst) != epoch {
        ACTIVE.fetch_sub(1, SeqCst);
        return None;
    }
    // ACTIVE pins this pool until the returned guard drops.
    #[allow(
        unsafe_code,
        reason = "ACTIVE pins the pool until the guard is dropped."
    )]
    let pool = unsafe { &*POOL.load(SeqCst) };
    let slot = SLOT.with(|s| {
        let (old_epoch, old_slot) = s.get();
        if old_epoch == epoch {
            old_slot
        } else {
            let slot = pool.next_thread.fetch_add(1, SeqCst);
            s.set((epoch, slot));
            slot
        }
    });
    // Each thread exclusively owns its buffer slot. Calls aggregate inline on leave;
    // only thread or stack-depth exhaustion returns the OVERFLOW sentinel (which still
    // owns one ACTIVE reference).
    let record = match pool.buffers.get(slot) {
        Some(buffer) => {
            #[allow(
                unsafe_code,
                reason = "Each slot belongs to a single thread; stop waits for ACTIVE."
            )]
            let thread = unsafe { &mut *buffer.inner.get() };
            if thread.stack.len() < STACK_DEPTH {
                let index = thread.stack.len();
                thread.stack.push(Frame {
                    mod_id: call.id,
                    hook: call.hook,
                    part: call.part,
                    start_ns: (pool.clock)(),
                    child_ns: 0,
                    completed: false,
                });
                index
            } else {
                pool.dropped.fetch_add(1, SeqCst);
                OVERFLOW
            }
        }
        None => {
            pool.dropped.fetch_add(1, SeqCst);
            OVERFLOW
        }
    };
    Some(Guard {
        timing: Some(mod_vocab::dispatch_scope::Timing {
            generation: epoch,
            slot,
            record,
        }),
    })
}
impl Drop for Guard {
    fn drop(&mut self) {
        if let Some(timing) = self.timing.take() {
            leave(timing);
        }
    }
}
pub(crate) fn leave(timing: mod_vocab::dispatch_scope::Timing) {
    // The factory capability ensures only an authentic entry reaches this private
    // callback. Its ACTIVE reference pins the pool epoch until completion.
    if POOL_EPOCH.load(SeqCst) != timing.generation {
        return;
    }
    if timing.record == OVERFLOW {
        ACTIVE.fetch_sub(1, SeqCst);
        return;
    }
    if timing.slot >= THREADS || timing.record >= STACK_DEPTH {
        return;
    }
    let pointer = POOL.load(SeqCst);
    if pointer.is_null() {
        return;
    }
    #[allow(
        unsafe_code,
        reason = "The authentic timing token owns an ACTIVE reference to this epoch."
    )]
    let pool = unsafe { &*pointer };
    let mut traced = None;
    if let Some(buffer) = pool.buffers.get(timing.slot) {
        #[allow(
            unsafe_code,
            reason = "Each slot belongs to a single thread; stop waits for ACTIVE."
        )]
        let thread = unsafe { &mut *buffer.inner.get() };
        if let Some(frame) = thread.stack.get_mut(timing.record) {
            let elapsed = (pool.clock)().saturating_sub(frame.start_ns);
            let self_ns = elapsed.saturating_sub(frame.child_ns);
            let record = Record {
                mod_id: frame.mod_id,
                hook: frame.hook,
                part: frame.part,
                nanoseconds: elapsed,
            };
            frame.completed = true;
            thread
                .calls
                .entry((record.mod_id, record.hook, record.part))
                .or_default()
                .add(elapsed, self_ns);
            if timing.record > 0
                && let Some(parent) = thread.stack.get_mut(timing.record - 1)
            {
                parent.child_ns = parent.child_ns.saturating_add(elapsed);
            }
            while thread.stack.last().is_some_and(|f| f.completed) {
                thread.stack.pop();
            }
            traced = Some(record);
        }
    }
    if let Some(record) = traced {
        trace_note(&record);
    }
    ACTIVE.fetch_sub(1, SeqCst);
}

#[cfg(test)]
mod tests {
    use super::stop_report as stop;
    use super::*;
    use crate::content::crash::enter_native_mod;
    static SERIAL: Mutex<()> = Mutex::new(());
    type Pause = Box<dyn FnOnce()>;
    thread_local! {
        static TIME: Cell<u64> = const { Cell::new(0) };
        pub(super) static PAUSE: std::cell::RefCell<Option<Pause>> = const { std::cell::RefCell::new(None) };
    }
    pub(super) static CLOCK_READS: AtomicUsize = AtomicUsize::new(0);
    fn tick() -> u64 {
        TIME.with(|t| {
            let now = t.get();
            t.set(now + 1);
            now
        })
    }
    fn call(id: &'static str, hook: &'static str, part: Option<&'static str>) -> ModCall {
        ModCall { id, hook, part }
    }
    #[test]
    fn incomplete_records_are_skipped_and_counted() {
        let mut report = Report::default();
        report.completed(StoredRecord {
            record: Record {
                mod_id: "unfinished",
                hook: "reserved",
                part: None,
                nanoseconds: u64::MAX,
            },
            completed: false,
        });
        assert!(report.calls.is_empty());
        assert_eq!(report.dropped, 1);
    }

    #[test]
    #[ignore = "daily"]
    fn overflow_tokens_do_not_alias_records_or_lose_crash_owners() {
        if !isolated("overflow_tokens_do_not_alias_records_or_lose_crash_owners") {
            return;
        }
        let _serial = SERIAL.lock().unwrap();
        stop();
        TIME.with(|time| time.set(0));
        assert!(start_with_clock(tick));
        let mut guards: Vec<_> = (0..STACK_DEPTH)
            .map(|_| enter_native_mod(call("nested", "frame", None)))
            .collect();
        let overflowing = enter_native_mod(call("overflow", "frame", None));
        assert_eq!(
            crate::content::crash::current_native_mod(),
            Some("overflow")
        );
        drop(overflowing);
        assert_eq!(crate::content::crash::current_native_mod(), Some("nested"));
        while let Some(guard) = guards.pop() {
            drop(guard);
        }
        assert_eq!(crate::content::crash::current_native_mod(), None);
        assert_eq!(ACTIVE.load(SeqCst), 0);
        let report = stop_report();
        assert_eq!(report.dropped, 1);
        let nested = &report.calls[&("nested", "frame", None)];
        assert_eq!(nested.count, STACK_DEPTH as u64);
        // The deterministic clock yields odd inclusive durations 1 .. 2*STACK_DEPTH-1.
        // A sentinel aliasing any real frame breaks these bounds.
        assert_eq!(nested.min, 1);
        assert_eq!(nested.max, (2 * STACK_DEPTH - 1) as u64);
        assert!(!report.calls.contains_key(&("overflow", "frame", None)));
    }

    #[test]
    #[ignore = "daily"]
    fn rotate_merges_by_mod_and_hook_and_a_trace_follows_one_players_turn() {
        if !isolated("rotate_merges_by_mod_and_hook_and_a_trace_follows_one_players_turn") {
            return;
        }
        let _serial = SERIAL.lock().unwrap();
        stop();
        TIME.with(|t| t.set(0));
        assert!(start_with_clock(tick));
        trace_set(Some(7), 8);
        set_turn(Some(7));
        drop(enter_native_mod(call("a", "move", None)));
        drop(enter_native_mod(call("a", "move", Some("Part"))));
        set_turn(Some(8));
        drop(enter_native_mod(call("b", "chat", None)));
        set_turn(None);
        let traced = trace_take();
        assert_eq!(
            traced
                .iter()
                .map(|r| (r.0.as_str(), r.1.as_str()))
                .collect::<Vec<_>>(),
            [("a", "move"), ("a", "move")],
            "only the followed player's turn is kept"
        );
        trace_set(None, 0);
        drop(enter_native_mod(call("b", "chat", None)));
        assert!(trace_take().is_empty(), "a stopped trace keeps nothing");
        let (rows, dropped) = rotate(true);
        assert_eq!(dropped, 0);
        let a = rows.iter().find(|r| r.0 == "a").expect("mod a");
        assert_eq!(
            (a.1.as_str(), a.2),
            ("move", 2),
            "parts merge into one hook row"
        );
        assert_eq!(rows.iter().find(|r| r.0 == "b").map(|r| r.2), Some(2));
        assert!(is_enabled(), "restart keeps the next session running");
        let (rows, _) = rotate(false);
        assert!(rows.is_empty() && !is_enabled());
    }

    #[test]
    #[ignore = "daily"]
    fn profiler_guards_and_threads() {
        if !isolated("profiler_guards_and_threads") {
            return;
        }
        let _serial = SERIAL.lock().unwrap();
        stop();
        *REPORT.lock().unwrap() = None;
        assert!(firefox_profile().unwrap_err().contains("No stopped"));
        TIME.with(|t| t.set(0));
        CLOCK_READS.store(0, SeqCst);
        drop(enter_native_mod(call("off", "off", None)));
        assert_eq!(TIME.with(Cell::get), 0);
        assert_eq!(CLOCK_READS.load(SeqCst), 0);
        assert!(start_with_clock(tick));
        assert!(!start());
        let outer = enter_native_mod(call("a", "outer", None));
        drop(enter_native_mod(call("b", "inner", Some("Part"))));
        drop(outer);
        let panic = std::panic::catch_unwind(|| {
            let _guard = enter_native_mod(call("c", "panic", None));
            panic!("mod panic");
        });
        assert!(panic.is_err());
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let workers: Vec<_> = (0..2)
            .map(|_| {
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    let guard = enter_native_mod(call("d", "thread", None));
                    barrier.wait();
                    drop(guard);
                })
            })
            .collect();
        for worker in workers {
            worker.join().unwrap();
        }
        let report = stop();
        // Unrelated crate tests may enter other native hooks while this session runs.
        for (key, count, total, self_total) in [
            (("a", "outer", None), 1, 3, 2),
            (("b", "inner", Some("Part")), 1, 1, 1),
            (("c", "panic", None), 1, 1, 1),
            (("d", "thread", None), 2, 2, 2),
        ] {
            let a = &report.calls[&key];
            assert_eq!((a.count, a.total, a.self_total), (count, total, self_total));
        }
        assert_eq!(TIME.with(Cell::get), 6);
        assert_eq!(report.dropped, 0);
        assert!(stop().calls.is_empty());
        assert!(start_with_clock(tick));
        drop(enter_native_mod(call("fresh", "epoch", None)));
        super::stop();
        assert!(super::summary().contains("fresh:"));
        let profile = firefox_profile().unwrap();
        let json: serde_json::Value = serde_json::from_slice(&profile).unwrap();
        assert!(
            json["threads"][0]["markers"]["data"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row[5]["mod"] == "fresh")
        );
        super::stop();
        assert_eq!(firefox_profile().unwrap(), profile);
        assert!(super::summary().contains("fresh:"));
    }
    #[test]
    #[ignore = "daily"]
    fn profiler_drains_in_flight_and_reports_overflow() {
        if !isolated("profiler_drains_in_flight_and_reports_overflow") {
            return;
        }
        let _serial = SERIAL.lock().unwrap();
        assert!(start_with_clock(tick));
        let (entered, ready) = std::sync::mpsc::channel();
        let (release, exit) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let _guard = enter_native_mod(call("drain", "waiting", None));
            entered.send(()).unwrap();
            exit.recv().unwrap();
        });
        ready.recv().unwrap();
        let stopper = std::thread::spawn(stop);
        while is_enabled() {
            std::thread::yield_now();
        }
        assert!(!stopper.is_finished());
        release.send(()).unwrap();
        worker.join().unwrap();
        assert_eq!(
            stopper.join().unwrap().calls[&("drain", "waiting", None)].count,
            1
        );
        assert!(start_with_clock(tick));
        // Flat sequential calls must never hit the old 4,096 per-thread record cliff.
        for _ in 0..10_000 {
            drop(enter_native_mod(call("capacity", "unbounded", None)));
        }
        let report = stop();
        assert_eq!(report.calls[&("capacity", "unbounded", None)].count, 10_000);
        assert_eq!(report.dropped, 0);
    }
    #[test]
    #[ignore = "daily"]
    fn profiler_stale_epoch_is_rejected() {
        if !isolated("profiler_stale_epoch_is_rejected") {
            return;
        }
        let _serial = SERIAL.lock().unwrap();
        assert!(start_with_clock(tick));
        let (entered, ready) = std::sync::mpsc::channel();
        let (release, exit) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            drop(enter(call("epoch", "warm", None)));
            PAUSE.with(|p| {
                *p.borrow_mut() = Some(Box::new(move || {
                    entered.send(()).unwrap();
                    exit.recv().unwrap();
                }))
            });
            let stale = enter(call("epoch", "stale", None));
            let rejected = stale.is_none();
            drop(stale);
            drop(enter(call("epoch", "fresh", None)));
            rejected
        });
        ready.recv().unwrap();
        stop();
        assert!(start_with_clock(tick));
        release.send(()).unwrap();
        let rejected = worker.join().unwrap();
        let report = stop();
        assert!(rejected, "stale snapshot attached to the restarted session");
        assert!(!report.calls.contains_key(&("epoch", "stale", None)));
        assert_eq!(report.calls[&("epoch", "fresh", None)].count, 1);
    }
    // Isolate process-wide service tests from unrelated crate tests entering native guards.
    fn isolated(name: &str) -> bool {
        if std::env::var_os("HORIZON_PROFILER_TEST_CHILD").is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--include-ignored",
                    "--exact",
                    &format!("__private::profiler::tests::{name}"),
                ])
                .env("HORIZON_PROFILER_TEST_CHILD", "1")
                .output()
                .unwrap();
            // The child must run this one test: a success that ran nothing checks nothing.
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("test result: ok. 1 passed;"),
                "the isolated rerun of {name} did not pass exactly one test:\n{stdout}{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return false;
        }
        true
    }
    #[test]
    #[ignore = "daily"]
    fn profiler_empty_session_replaces_previous_report() {
        if !isolated("profiler_empty_session_replaces_previous_report") {
            return;
        }
        let _serial = SERIAL.lock().unwrap();
        *REPORT.lock().unwrap() = None;
        assert!(firefox_profile().is_err());
        assert!(super::start());
        super::stop();
        let empty = firefox_profile();
        assert!(
            empty.is_ok(),
            "a completed zero-call session must be exportable"
        );
        let marker_count = || {
            let json: serde_json::Value =
                serde_json::from_slice(&firefox_profile().unwrap()).unwrap();
            json["threads"][0]["markers"]["data"]
                .as_array()
                .unwrap()
                .len()
        };
        assert_eq!(marker_count(), 0);
        assert!(super::start());
        drop(enter_native_mod(call("replace", "old", None)));
        super::stop();
        assert_eq!(marker_count(), 1);
        assert!(super::start());
        super::stop();
        assert_eq!(
            marker_count(),
            0,
            "old rows must not survive an empty session"
        );
        let empty = firefox_profile().unwrap();
        super::stop();
        assert_eq!(firefox_profile().unwrap(), empty);
    }
    fn capacity(threads: usize, calls: usize, name: &str) {
        if !isolated(name) {
            return;
        }
        assert!(start_with_clock(tick));
        for _ in 0..threads {
            std::thread::spawn(move || {
                for _ in 0..calls {
                    drop(enter(call("capacity", "thread", None)));
                }
            })
            .join()
            .unwrap();
        }
        let report = stop();
        assert_eq!(
            report.calls[&("capacity", "thread", None)].count,
            (threads.min(THREADS) * calls) as u64
        );
        assert_eq!(report.dropped, threads.saturating_sub(THREADS) * calls);
    }
    #[test]
    #[ignore = "daily"]
    fn profiler_two_full_threads() {
        capacity(2, 5_000, "profiler_two_full_threads");
    }
    #[test]
    #[ignore = "daily"]
    fn profiler_thread_exhaustion() {
        capacity(THREADS + 1, 1, "profiler_thread_exhaustion");
    }
    #[test]
    fn profiler_histogram_and_summary() {
        let mut report = Report::default();
        for nanoseconds in [0, 1, 2, 3, 4, 7, 8, u64::MAX] {
            report.record(Record {
                mod_id: "m",
                hook: "h",
                part: None,
                nanoseconds,
            });
        }
        let a = &report.calls[&("m", "h", None)];
        assert_eq!((a.count, a.min, a.max), (8, 0, u64::MAX));
        assert_eq!(a.total, u128::from(u64::MAX) + 25);
        let mut expected = [0; 64];
        expected[0] = 2;
        expected[1] = 2;
        expected[2] = 2;
        expected[3] = 1;
        expected[63] = 1;
        assert_eq!(a.histogram, expected);
        report.record(Record {
            mod_id: "z",
            hook: "first",
            part: Some("P"),
            nanoseconds: u64::MAX,
        });
        report.record(Record {
            mod_id: "z",
            hook: "second",
            part: None,
            nanoseconds: 100,
        });
        let text = report.summary();
        assert!(text.find("z:").unwrap() < text.find("m:").unwrap());
        assert!(text.find("first [P]").unwrap() < text.find("second [-]").unwrap());
        assert!(text.contains("self="));
        assert!(text.contains("avg="));
        assert!(text.contains("p95="));
        assert!(text.contains("max="));
    }

    #[test]
    fn profiler_summary_sorts_by_self_time_and_formats_units() {
        let mut report = Report::default();
        // Outer spent 10 ms inclusive, only 1 ms self (9 ms inside inner).
        report
            .calls
            .entry(("outer_mod", "tick", None))
            .or_default()
            .add(10_000_000, 1_000_000);
        // Inner spent 9 ms self.
        report
            .calls
            .entry(("inner_mod", "tick", None))
            .or_default()
            .add(9_000_000, 9_000_000);
        let text = report.summary();
        assert!(
            text.find("inner_mod:").unwrap() < text.find("outer_mod:").unwrap(),
            "mods must sort by self time so nested hooks are not double-counted:\n{text}"
        );
        assert!(text.contains("inner_mod: self=9.00ms (90.0%)"));
        assert!(text.contains("outer_mod: self=1.00ms (10.0%)"));
        assert_eq!(fmt_ns(42), "42ns");
        assert_eq!(fmt_ns(1_500), "1.50us");
        assert_eq!(fmt_ns(2_500_000), "2.50ms");
        assert_eq!(fmt_ns(1_250_000_000), "1.25s");
        assert_eq!(histogram_percentile(&[0; 64], 0, 95, 100), 0);
        let mut hist = [0; 64];
        hist[0] = 2;
        assert_eq!(histogram_percentile(&hist, 2, 95, 100), 1);
    }
}
