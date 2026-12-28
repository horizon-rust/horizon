//! Windows: one sampler thread suspends each sampled thread in turn, reads its registers, copies the top of its
//! stack into its ring and resumes it. A thread's CPU samples follow its cycle count, so they weigh CPU time as the
//! Linux CPU-time timers do; nothing allocates or locks while a thread is suspended, since it may hold the heap lock.

use std::io;
use std::mem::size_of;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering::{Acquire, Relaxed, Release};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE, HMODULE,
};
use windows_sys::Win32::System::Diagnostics::Debug::{
    CONTEXT, CONTEXT_CONTROL_AMD64, CONTEXT_INTEGER_AMD64, GetThreadContext,
};
use windows_sys::Win32::System::ProcessStatus::{
    EnumProcessModules, GetModuleFileNameExW, GetModuleInformation, MODULEINFO,
};
use windows_sys::Win32::System::Threading::{
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, GetCurrentProcess,
    GetCurrentThread, INFINITE, ResumeThread, SetThreadPriority, SetWaitableTimer, SuspendThread,
    THREAD_PRIORITY_TIME_CRITICAL, TIMER_ALL_ACCESS, WaitForSingleObject,
};
use windows_sys::Win32::System::WindowsProgramming::QueryThreadCycleTime;

use super::{Regs, ThreadState};
use crate::eh::Loaded;

/// A duplicated handle to a sampled thread, with the rights to suspend it and read its context and cycle count.
pub struct Target(HANDLE);

// SAFETY: a thread handle is a kernel handle, usable and closable from any thread.
unsafe impl Send for Target {}
// SAFETY: see Send; the handle is never changed after creation.
unsafe impl Sync for Target {}

impl Default for Target {
    fn default() -> Self {
        Self(std::ptr::null_mut())
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the handle came from DuplicateHandle and is closed once.
            unsafe { CloseHandle(self.0) };
        }
    }
}

impl Target {
    pub fn current() -> Option<Self> {
        let mut handle = std::ptr::null_mut();
        // SAFETY: the pseudo-handles are always valid for the calling process and thread; handle is a live out-pointer.
        let ok = unsafe {
            let process = GetCurrentProcess();
            DuplicateHandle(
                process,
                GetCurrentThread(),
                process,
                &mut handle,
                0,
                0,
                DUPLICATE_SAME_ACCESS,
            )
        };
        (ok != 0).then_some(Self(handle))
    }

    fn cycles(&self) -> u64 {
        let mut cycles = 0;
        // SAFETY: the handle is a live thread handle with query rights; cycles is a live out-pointer.
        unsafe { QueryThreadCycleTime(self.0, &mut cycles) };
        cycles
    }
}

/// One armed timer: the sampler thread's entry for a thread and kind of sample.
pub struct Timer(u64);

struct Armed {
    id: u64,
    state: Arc<ThreadState>,
    /// Cleared by `disarm`; a visit that has not sampled yet then writes nothing.
    live: Arc<AtomicBool>,
    wall: bool,
    period: Duration,
    due: Instant,
    /// The thread's cycle count at the last visit.
    cycles: u64,
    /// CPU cycles run and not yet sampled (CPU timers only).
    owed: u64,
}

/// One due sample, taken out of the sampler's list so that suspending, reading and resuming a thread does not hold
/// the lock that `disarm` needs.
struct Visit {
    state: Arc<ThreadState>,
    live: Arc<AtomicBool>,
    wall: bool,
    count: u64,
    cycles: u64,
}

struct Sampler {
    armed: Vec<Armed>,
    next_id: u64,
}

static SAMPLER: Mutex<Sampler> = Mutex::new(Sampler {
    armed: Vec::new(),
    next_id: 0,
});
/// Signalled when the sampler has no timer to wait for.
static ARMED: Condvar = Condvar::new();
/// The timer the sampler waits on, made before its thread starts so `wake_sampler` can reach a wait in progress.
static WAITER: OnceLock<Waiter> = OnceLock::new();
/// Cycle counter ticks per second, measured once against the monotonic clock.
static CYCLES_PER_SEC: OnceLock<f64> = OnceLock::new();
/// CPU samples one visit may write for a thread the sampler reached late.
const MAX_CATCH_UP: u64 = 4;

/// QueryThreadCycleTime counts time-stamp counter ticks while the thread runs, so the TSC's rate converts it. Both
/// ends of this measurement are wall clocks: a preemption during it costs no accuracy. Spins 2 ms, once.
fn cycles_per_sec() -> f64 {
    // SAFETY: RDTSC reads a counter every x86-64 processor has; it touches no memory.
    let tsc = || unsafe { std::arch::x86_64::_rdtsc() };
    *CYCLES_PER_SEC.get_or_init(|| {
        let (started, from) = (Instant::now(), tsc());
        while started.elapsed() < Duration::from_millis(2) {
            std::hint::spin_loop();
        }
        let ticks = tsc().saturating_sub(from) as f64;
        (ticks / started.elapsed().as_secs_f64()).max(1.0)
    })
}

fn cycles_to_ns(cycles: u64) -> u64 {
    (cycles as f64 * 1e9 / cycles_per_sec()) as u64
}

/// The cycle-based sampler schedules one delivery per requested CPU millisecond, so no kernel delivery calibration is
/// needed on Windows. The test support API uses this to scale workloads to the requested 1 kHz rate.
#[cfg(any(test, feature = "sampling-test-support"))]
pub(super) fn measure_cpu_hz() -> io::Result<f64> {
    Ok(1000.0)
}

fn arm_timer(state: &Arc<ThreadState>, hz: u32, wall: bool) -> io::Result<Timer> {
    let mut sampler = SAMPLER.lock().unwrap();
    let id = sampler.next_id;
    sampler.next_id += 1;
    let period = Duration::from_nanos(1_000_000_000 / u64::from(hz.max(1)));
    let cycles = state.target.cycles();
    if wall {
        state.wall_cpu_ns.store(cycles_to_ns(cycles), Relaxed);
    }
    sampler.armed.push(Armed {
        id,
        state: state.clone(),
        live: Arc::new(AtomicBool::new(true)),
        wall,
        period,
        due: Instant::now() + period,
        cycles,
        owed: 0,
    });
    // Under the lock: the sampler arms the same timer under it, so neither write can undo the other's deadline.
    wake_sampler();
    ARMED.notify_all();
    Ok(Timer(id))
}

pub(super) fn arm(state: &Arc<ThreadState>, hz: u32) -> io::Result<Timer> {
    arm_timer(state, hz, false)
}

pub(super) fn arm_wall(state: &Arc<ThreadState>, hz: u32) -> io::Result<Timer> {
    arm_timer(state, hz, true)
}

/// Removes the timer. A visit already suspending a thread finishes on its own, so this never waits for one; the flag
/// it clears keeps that visit from writing a sample of a capture that has stopped.
pub fn disarm(timer: Timer) {
    let mut sampler = SAMPLER.lock().unwrap();
    sampler.armed.retain(|a| {
        if a.id == timer.0 {
            a.live.store(false, Release);
            false
        } else {
            true
        }
    });
    wake_sampler();
    ARMED.notify_all();
}

/// The calling thread's CPU time, from its cycle count.
pub fn thread_cpu_ns() -> u64 {
    // SAFETY: the pseudo-handle is valid for the calling thread; cycles is a live out-pointer.
    let mut cycles = 0;
    unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut cycles) };
    cycles_to_ns(cycles)
}

/// Starts the sampler thread once and leaves it waiting (idle when nothing is armed).
pub fn install_handler() -> io::Result<()> {
    static STARTED: OnceLock<Result<(), String>> = OnceLock::new();
    let result = STARTED.get_or_init(|| {
        cycles_per_sec();
        // Made here, before the thread starts, so `arm` and `disarm` can wake a wait that is already in progress.
        let _ = WAITER.set(Waiter::new());
        std::thread::Builder::new()
            .name("cpu sampler".into())
            .spawn(run)
            .map(drop)
            .map_err(|e| e.to_string())
    });
    result.clone().map_err(io::Error::other)
}

/// A waitable timer with sub-millisecond resolution (Windows 10 1803 and later), else none: without one the loop
/// waits on [`ARMED`] instead, at the system's coarser timer resolution.
struct Waiter(HANDLE);

// SAFETY: a timer handle is a kernel handle, usable and closable from any thread.
unsafe impl Send for Waiter {}
// SAFETY: see Send; the handle is never changed after creation.
unsafe impl Sync for Waiter {}

impl Waiter {
    fn new() -> Self {
        // SAFETY: no name or security attributes; a null handle on failure is handled by `set`.
        Self(unsafe {
            CreateWaitableTimerExW(
                std::ptr::null(),
                std::ptr::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS,
            )
        })
    }

    /// Arms the timer for `at`; false when there is no timer or the time has already come.
    fn set(&self, at: Instant) -> bool {
        let wait = at.saturating_duration_since(Instant::now());
        if wait.is_zero() || self.0.is_null() {
            return false;
        }
        // Relative due times are negative, in 100 ns units.
        let due = -((wait.as_nanos() / 100).max(1) as i64);
        // SAFETY: the handle is live; due is a live local; no completion routine.
        let set = unsafe { SetWaitableTimer(self.0, &due, 0, None, std::ptr::null(), 0) };
        set != 0
    }

    fn wait(&self) {
        // SAFETY: the handle is live.
        unsafe { WaitForSingleObject(self.0, INFINITE) };
    }
}

impl Drop for Waiter {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the handle came from CreateWaitableTimerExW and is closed once.
            unsafe { CloseHandle(self.0) };
        }
    }
}

/// The high-resolution timer this system gave us, if any: a system older than Windows 10 1803 creates none.
fn waiter() -> Option<&'static Waiter> {
    WAITER.get().filter(|waiter| !waiter.0.is_null())
}

fn earliest_deadline(deadlines: impl Iterator<Item = Instant>) -> Option<Instant> {
    deadlines.min()
}

fn next_deadline(sampler: &Sampler, fallback: Instant) -> Instant {
    earliest_deadline(sampler.armed.iter().map(|a| a.due)).unwrap_or(fallback)
}

fn fallback_wait<'a>(
    sampler: MutexGuard<'a, Sampler>,
    armed: &Condvar,
    fallback: Instant,
) -> MutexGuard<'a, Sampler> {
    let next = next_deadline(&sampler, fallback);
    let still = next.saturating_duration_since(Instant::now());
    armed.wait_timeout(sampler, still).unwrap().0
}

/// Wakes a sampler waiting for its next deadline, so it recomputes the earliest one: a timer that was just armed may
/// be due first, and one that was just stopped may have been the only one.
fn wake_sampler() {
    let Some(waiter) = waiter() else {
        return;
    };
    // 100 ns from now: as soon as the timer can fire. Every caller holds the sampler's lock, which `run` also holds
    // while it arms the timer, so a deadline computed before this arm or disarm cannot replace the wake.
    let due = -1;
    // SAFETY: the handle is live; due is a live local; no completion routine.
    unsafe { SetWaitableTimer(waiter.0, &due, 0, None, std::ptr::null(), 0) };
}

fn run() {
    // A late visit costs the profile its timing, so the sampler runs ahead of the game's threads.
    // SAFETY: the pseudo-handle is valid for the calling thread.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) };
    let mut sampler = SAMPLER.lock().unwrap();
    let mut visits = Vec::new();
    loop {
        if sampler.armed.is_empty() {
            sampler = ARMED.wait(sampler).unwrap();
            continue;
        }
        let now = Instant::now();
        for armed in sampler.armed.iter_mut().filter(|a| a.due <= now) {
            armed.due = if armed.wall {
                now + armed.period
            } else {
                (armed.due + armed.period).max(now)
            };
            let cycles = armed.state.target.cycles();
            let ran = cycles.saturating_sub(std::mem::replace(&mut armed.cycles, cycles));
            let count = if armed.wall {
                1
            } else {
                let period = (armed.period.as_secs_f64() * cycles_per_sec()) as u64;
                armed.owed = armed.owed.saturating_add(ran);
                let count = (armed.owed / period.max(1)).min(MAX_CATCH_UP);
                armed.owed = (armed.owed - count * period).min(period);
                count
            };
            if count > 0 && armed.live.load(Acquire) {
                visits.push(Visit {
                    state: armed.state.clone(),
                    live: armed.live.clone(),
                    wall: armed.wall,
                    count,
                    cycles,
                });
            }
        }
        let next = next_deadline(&sampler, now);
        // Armed under the lock, so `wake_sampler` from `arm` or `disarm` either follows this deadline or is seen by
        // the next pass, never lost in between.
        let timed = waiter().is_some_and(|waiter| waiter.set(next));
        drop(sampler);
        for visit in visits.drain(..) {
            if visit.live.load(Acquire) {
                sample(
                    &visit.state,
                    &visit.live,
                    visit.wall,
                    visit.count,
                    visit.cycles,
                );
            }
        }
        if timed {
            // Waited for outside the lock, so `arm` and `disarm`, which hold it, can wake this wait.
            if let Some(waiter) = waiter() {
                waiter.wait();
            }
            sampler = SAMPLER.lock().unwrap();
        } else {
            sampler = SAMPLER.lock().unwrap();
            if waiter().is_none() {
                // Recompute after reacquiring the lock: a schedule change can happen while visits run and before this
                // fallback wait begins.
                sampler = fallback_wait(sampler, &ARMED, Instant::now());
            }
        }
    }
}

/// The 16-byte alignment GetThreadContext requires of a CONTEXT.
#[repr(C, align(16))]
struct Aligned(CONTEXT);

/// Samples one due thread: suspend, read the registers, record the samples, resume.
fn sample(state: &ThreadState, live: &AtomicBool, wall: bool, count: u64, cycles: u64) {
    if !live.load(Acquire) {
        return;
    }
    let handle = state.target.0;
    // SAFETY: a live thread handle with suspend rights; it is resumed below on every path.
    if unsafe { SuspendThread(handle) } == u32::MAX {
        return;
    }
    let mut context = Aligned(CONTEXT {
        ContextFlags: CONTEXT_CONTROL_AMD64 | CONTEXT_INTEGER_AMD64,
        ..CONTEXT::default()
    });
    let cpu_ns = cycles_to_ns(cycles);
    // GetThreadContext also waits until the suspension has taken effect. A stop may also have run while this thread
    // was suspended; its flag then keeps this sample out of the next capture.
    // SAFETY: the handle has get-context rights and the CONTEXT is 16-byte aligned.
    if unsafe { GetThreadContext(handle, &mut context.0) } != 0 && live.load(Acquire) {
        let c = &context.0;
        let regs = Regs {
            pc: c.Rip as usize,
            fp: c.Rbp as usize,
            sp: c.Rsp as usize,
            lr: 0,
        };
        for _ in 0..count {
            // SAFETY: the thread is suspended and these are its registers, so its stack above sp stays put.
            super::record_sample(state, Some(live), regs, wall, || cpu_ns);
        }
    }
    // SAFETY: suspended above.
    unsafe { ResumeThread(handle) };
}

/// The modules loaded in the process now, with their files' paths.
pub(crate) fn loaded_modules() -> Vec<Loaded> {
    // SAFETY: the pseudo-handle is valid for this process; every buffer passed is live and sized as stated.
    unsafe {
        let process = GetCurrentProcess();
        let mut modules: Vec<HMODULE> = vec![std::ptr::null_mut(); 512];
        let mut needed = 0;
        loop {
            let bytes = (modules.len() * size_of::<HMODULE>()) as u32;
            if EnumProcessModules(process, modules.as_mut_ptr(), bytes, &mut needed) == 0 {
                return Vec::new();
            }
            if needed <= bytes {
                break;
            }
            modules.resize(needed as usize / size_of::<HMODULE>(), std::ptr::null_mut());
        }
        modules.truncate(needed as usize / size_of::<HMODULE>());
        let mut name = vec![0u16; 1024];
        modules
            .into_iter()
            .filter_map(|module| {
                let mut info: MODULEINFO = std::mem::zeroed();
                let size = size_of::<MODULEINFO>() as u32;
                if GetModuleInformation(process, module, &mut info, size) == 0 {
                    return None;
                }
                let len =
                    GetModuleFileNameExW(process, module, name.as_mut_ptr(), name.len() as u32);
                let base = info.lpBaseOfDll as u64;
                (len > 0).then(|| Loaded {
                    path: String::from_utf16_lossy(&name[..len as usize]),
                    base,
                    range: base..base + u64::from(info.SizeOfImage),
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{Armed, Sampler, fallback_wait, next_deadline};
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::{Duration, Instant};

    #[test]
    fn fallback_wait_rechecks_a_schedule_changed_before_wait() {
        let old = Instant::now() + Duration::from_secs(60);
        let sampler = Mutex::new(Sampler {
            armed: Vec::new(),
            next_id: 0,
        });
        let armed = Condvar::new();
        let mut sampler = sampler.lock().unwrap();
        let before = next_deadline(&sampler, old);
        sampler.armed.push(Armed {
            id: 0,
            state: Arc::new(Default::default()),
            live: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            wall: false,
            period: Duration::from_secs(1),
            due: Instant::now() + Duration::from_millis(1),
            cycles: 0,
            owed: 0,
        });
        let after_reacquiring_the_lock = next_deadline(&sampler, old);
        assert!(after_reacquiring_the_lock < before);
        let started = Instant::now();
        let sampler = fallback_wait(sampler, &armed, old);
        assert!(started.elapsed() < Duration::from_secs(1));
        assert_eq!(next_deadline(&sampler, old), after_reacquiring_the_lock);
    }
}
