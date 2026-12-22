//! Whether the server has time to spare for the far ring to read ahead: the last average tick
//! was short and, once a second, at least [`SPARE_CPUS`] CPUs' worth of time went idle. The ticks
//! alone don't say it: they stay short on a server whose cores are all busy with chunks. Off Linux,
//! where the idle time isn't read, it never has.

use crate::lan::brake::CALM_MS;
use std::time::{Duration, Instant};

const SPARE_CPUS: f64 = 2.0;

#[derive(Default)]
pub struct Spare {
    /// When `/proc/stat` was read, with its idle and total time.
    last: Option<(Instant, u64, u64)>,
    idle: bool,
    slow: bool,
}

impl Spare {
    pub fn tick(&mut self, mspt: f64) {
        self.slow = mspt >= CALM_MS;
    }

    /// As after an idle second, and never read again.
    #[cfg(test)]
    pub fn idle() -> Self {
        Self {
            last: Some((Instant::now() + Duration::from_secs(3600), 0, 0)),
            idle: true,
            slow: false,
        }
    }

    pub fn has_time(&self) -> bool {
        self.idle && !self.slow
    }

    /// Once a second; called every pass.
    pub fn sample(&mut self) {
        if !cfg!(any(target_os = "linux", target_os = "android"))
            || self
                .last
                .is_some_and(|(at, ..)| at.elapsed() < Duration::from_secs(1))
        {
            return;
        }
        self.observe(std::fs::read_to_string("/proc/stat").ok().as_deref());
    }

    /// Takes in one reading of `/proc/stat`; none when it couldn't be read, after which nothing
    /// is spare until two readings say so again.
    fn observe(&mut self, stat: Option<&str>) {
        let Some((idle, total, cpus)) = stat.and_then(cpu_times) else {
            (self.idle, self.last) = (false, None);
            return;
        };
        if let Some((_, idle0, total0)) = self.last {
            self.idle = idle_cpus((idle0, total0), (idle, total), cpus) >= SPARE_CPUS;
        }
        self.last = Some((Instant::now(), idle, total));
    }
}

/// The CPUs' worth of time that went idle between two readings of (idle, total) time.
fn idle_cpus((idle0, total0): (u64, u64), (idle, total): (u64, u64), cpus: usize) -> f64 {
    idle.saturating_sub(idle0) as f64 / total.saturating_sub(total0).max(1) as f64 * cpus as f64
}

/// `/proc/stat`'s idle and total CPU time, and its CPUs.
fn cpu_times(stat: &str) -> Option<(u64, u64, usize)> {
    let mut lines = stat.lines();
    // user nice system idle iowait irq softirq steal (guest time is in user's already).
    let times: Vec<u64> = lines
        .next()?
        .strip_prefix("cpu ")?
        .split_ascii_whitespace()
        .take(8)
        .map_while(|v| v.parse().ok())
        .collect();
    let idle = times.get(3)? + times.get(4)?;
    let cpus = lines.take_while(|line| line.starts_with("cpu")).count();
    Some((idle, times.iter().sum(), cpus))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_cpus_are_counted_from_proc_stat() {
        let stat = "cpu  10 0 20 60 5 1 4 0 7 0\ncpu0 5 0 10 30 2 0 2 0 3 0\n\
                    cpu1 5 0 10 30 3 1 2 0 4 0\nintr 9\n";
        let (idle, total, cpus) = cpu_times(stat).unwrap();
        assert_eq!((idle, total, cpus), (65, 100, 2));
        assert_eq!(idle_cpus((15, 0), (idle, total), cpus), 1.0);
    }

    #[test]
    fn nothing_is_spare_once_the_idle_time_can_t_be_read() {
        let stat = |idle| format!("cpu  0 0 0 {idle} 0 0 0 0\ncpu0\ncpu1\ncpu2\ncpu3\n");
        let mut spare = Spare::default();
        spare.observe(Some(&stat(100)));
        spare.observe(Some(&stat(200)));
        assert!(spare.has_time());
        spare.observe(None);
        assert!(!spare.has_time());
        spare.observe(Some(&stat(300)));
        assert!(!spare.has_time());
    }
}
