//! Read-only process memory diagnostics.
/// The process's memory counters.
#[cfg(windows)]
fn counters() -> Option<windows_sys::Win32::System::ProcessStatus::PROCESS_MEMORY_COUNTERS_EX2> {
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX2,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
    // SAFETY: all-zero is a valid value of this plain C struct, which starts with the fields of the
    // one the call is declared with, and the call writes at most `size` bytes into it; the current
    // process's pseudo-handle needs no closing.
    unsafe {
        let mut counters: PROCESS_MEMORY_COUNTERS_EX2 = std::mem::zeroed();
        counters.cb = size;
        (K32GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut counters).cast(), size) != 0)
            .then_some(counters)
    }
}

/// The memory this process holds in RAM, in bytes.
#[cfg(windows)]
pub fn resident_bytes() -> Option<u64> {
    Some(counters()?.WorkingSetSize as u64)
}

/// The machine's RAM and how much of it a program could still take without anything going to the
/// page file, in bytes.
#[cfg(windows)]
pub(crate) fn machine() -> Option<[u64; 2]> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: all-zero is a valid value of this plain C struct, its length is set as the call
    // requires, and the call only writes into it.
    unsafe {
        let mut status: MEMORYSTATUSEX = std::mem::zeroed();
        status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        (GlobalMemoryStatusEx(&mut status) != 0)
            .then_some([status.ullTotalPhys, status.ullAvailPhys])
    }
}

/// The private memory Windows has promised this process, in bytes: in RAM, in the page file, or not
/// touched yet.
#[cfg(windows)]
pub(crate) fn committed() -> Option<u64> {
    Some(counters()?.PrivateUsage as u64)
}

/// The private memory this process holds in RAM, all it holds in RAM and the machine's RAM, in
/// bytes.
#[cfg(windows)]
pub fn usage() -> Option<[u64; 3]> {
    let counters = counters()?;
    let resident = counters.WorkingSetSize as u64;
    let private = match counters.PrivateWorkingSetSize {
        // Windows before 10 22H2 leaves it empty: the private commit is the nearest it has.
        0 => (counters.PrivateUsage as u64).min(resident),
        bytes => bytes as u64,
    };
    Some([private, resident, machine()?[0]])
}

/// [`usage`]'s counters: not read on this system.
#[cfg(not(any(
    windows,
    target_os = "linux",
    target_os = "android",
    target_vendor = "apple"
)))]
pub fn usage() -> Option<[u64; 3]> {
    None
}

/// The private anonymous memory this process holds in RAM, its total resident memory, and the
/// machine's total RAM, in bytes. Falls back to resident memory if `RssAnon` is unavailable.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn usage() -> Option<[u64; 3]> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let meminfo = std::fs::read_to_string("/proc/meminfo").ok()?;
    parse_linux_usage(&status, &meminfo)
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn parse_linux_usage(status: &str, meminfo: &str) -> Option<[u64; 3]> {
    let kib = |text: &str, key: &str| -> Option<u64> {
        let line = text.lines().find(|l| l.starts_with(key))?;
        Some(line.split_whitespace().nth(1)?.parse::<u64>().ok()? * 1024)
    };
    let resident = kib(status, "VmRSS:")?;
    let used = kib(status, "RssAnon:").unwrap_or(resident);
    let max = kib(meminfo, "MemTotal:")?.max(1);
    Some([used, resident, max])
}

#[cfg(target_os = "ios")]
fn mach_task_self() -> libc::mach_port_t {
    unsafe extern "C" {
        // libc declares it for macOS only.
        static mach_task_self_: libc::mach_port_t;
    }
    // SAFETY: reads the process-wide Mach task port handle.
    unsafe { mach_task_self_ }
}

/// Total physical RAM reported by Darwin's `hw.memsize`, in bytes.
#[cfg(target_vendor = "apple")]
fn apple_total_ram() -> Option<u64> {
    let mut mib = [libc::CTL_HW, libc::HW_MEMSIZE];
    let mut memsize: u64 = 0;
    let mut len = std::mem::size_of::<u64>();
    // SAFETY: `mib` has length 2, and `sysctl` writes at most `len` bytes into `memsize`.
    let ok = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as libc::c_uint,
            (&raw mut memsize).cast(),
            &raw mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    (ok == 0 && len == std::mem::size_of::<u64>() && memsize > 0).then_some(memsize)
}

/// Physical memory footprint, resident memory, and effective ceiling (Jetsam limit when
/// available, otherwise physical RAM), in bytes.
#[cfg(target_os = "ios")]
pub fn usage() -> Option<[u64; 3]> {
    const TASK_VM_INFO: u32 = 22;
    #[repr(C)]
    struct TaskVmInfoRev1 {
        virtual_size: u64,
        region_count: i32,
        page_size: i32,
        resident_size: u64,
        resident_size_peak: u64,
        device: u64,
        device_peak: u64,
        internal: u64,
        internal_peak: u64,
        external: u64,
        external_peak: u64,
        reusable: u64,
        reusable_peak: u64,
        purgeable_volatile_pmap: u64,
        purgeable_volatile_resident: u64,
        purgeable_volatile_virtual: u64,
        compressed: u64,
        compressed_peak: u64,
        compressed_lifetime: u64,
        phys_footprint: u64,
    }
    const _: () = {
        assert!(std::mem::size_of::<TaskVmInfoRev1>() == 152);
        assert!(std::mem::offset_of!(TaskVmInfoRev1, phys_footprint) == 144);
    };
    unsafe extern "C" {
        fn os_proc_available_memory() -> usize;
    }
    let mut count = (std::mem::size_of::<TaskVmInfoRev1>() / std::mem::size_of::<u32>()) as u32;
    // SAFETY: all-zero is valid for this plain C struct; `task_info` writes at most `count`
    // `natural_t` words and updates `count` with how many it filled.
    let (used, resident_fallback) = unsafe {
        let mut info: TaskVmInfoRev1 = std::mem::zeroed();
        let ok = libc::task_info(
            mach_task_self(),
            TASK_VM_INFO,
            (&raw mut info).cast(),
            &raw mut count,
        );
        let needed = (std::mem::offset_of!(TaskVmInfoRev1, phys_footprint)
            + std::mem::size_of::<u64>()) as u32;
        if ok != libc::KERN_SUCCESS || count * 4 < needed {
            return None;
        }
        (info.phys_footprint, info.resident_size)
    };
    let resident = resident_bytes().unwrap_or(resident_fallback);
    // SAFETY: query-only Apple system call returning remaining bytes before Jetsam.
    let available = unsafe { os_proc_available_memory() } as u64;
    let max = if available > 0 {
        used.saturating_add(available)
    } else {
        apple_total_ram().unwrap_or(used.max(resident))
    }
    .max(1);
    Some([used, resident, max])
}

/// Physical memory footprint, resident memory, and the machine's physical RAM, in bytes.
#[cfg(all(target_vendor = "apple", not(target_os = "ios")))]
pub fn usage() -> Option<[u64; 3]> {
    // SAFETY: all-zero is valid for this plain C struct, and `proc_pid_rusage` fills it.
    let (used, resident_fallback) = unsafe {
        let mut info: libc::rusage_info_v2 = std::mem::zeroed();
        let ok = libc::proc_pid_rusage(
            libc::getpid(),
            libc::RUSAGE_INFO_V2,
            (&raw mut info).cast::<libc::rusage_info_t>(),
        );
        if ok != 0 {
            return None;
        }
        (info.ri_phys_footprint, info.ri_resident_size)
    };
    let resident = resident_bytes().unwrap_or(resident_fallback);
    let max = apple_total_ram().unwrap_or(used.max(resident)).max(1);
    Some([used, resident, max])
}

/// The memory this process holds in RAM, in bytes.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn resident_bytes() -> Option<u64> {
    let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
    let pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
    // SAFETY: reads one system constant.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    Some(pages * u64::try_from(page).ok()?)
}

/// The memory this process holds in RAM, in bytes. iOS has no `proc_pidinfo` in libc: the Mach
/// task's basic info instead.
#[cfg(target_os = "ios")]
#[allow(deprecated)]
pub fn resident_bytes() -> Option<u64> {
    let mut count = libc::MACH_TASK_BASIC_INFO_COUNT;
    // SAFETY: all-zero is valid for this plain C struct; task_info writes at most `count`
    // natural_t words into it.
    unsafe {
        let mut info: libc::mach_task_basic_info = std::mem::zeroed();
        let ok = libc::task_info(
            mach_task_self(),
            libc::MACH_TASK_BASIC_INFO,
            (&raw mut info).cast(),
            &raw mut count,
        );
        (ok == libc::KERN_SUCCESS).then_some(info.resident_size)
    }
}

/// The memory this process holds in RAM, in bytes.
#[cfg(all(target_vendor = "apple", not(target_os = "ios")))]
pub fn resident_bytes() -> Option<u64> {
    let size = std::mem::size_of::<libc::proc_taskinfo>() as libc::c_int;
    // SAFETY: all-zero is a valid value of this plain C struct, and the call writes at most `size`
    // bytes into it.
    unsafe {
        let mut info: libc::proc_taskinfo = std::mem::zeroed();
        let written = libc::proc_pidinfo(
            libc::getpid(),
            libc::PROC_PIDTASKINFO,
            0,
            (&raw mut info).cast(),
            size,
        );
        (written == size).then_some(info.pti_resident_size)
    }
}

/// The memory this process holds in RAM, in bytes: not known on this system.
#[cfg(not(any(
    windows,
    target_os = "linux",
    target_os = "android",
    target_vendor = "apple"
)))]
pub fn resident_bytes() -> Option<u64> {
    None
}

#[cfg(all(test, any(windows, target_os = "linux", target_vendor = "apple")))]
mod tests {
    use super::*;

    #[test]
    fn touched_memory_counts_as_resident() {
        const SIZE: usize = 256 << 20;
        let before = resident_bytes().unwrap();
        let block = vec![1u8; SIZE];
        let during = resident_bytes().unwrap();
        std::hint::black_box(&block);
        assert!(
            during >= before + SIZE as u64 / 2,
            "{before} then {during} bytes"
        );
    }

    #[test]
    fn usage_reports_process_and_limit() {
        let [used, resident, max] = usage().expect("platform reports process memory usage");
        assert!(
            used > 0 && resident > 0 && max >= used,
            "{used} {resident} {max}"
        );
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn linux_usage_falls_back_to_vmrss_without_rss_anon() {
        let status = "Name:\thorizon\nVmRSS:\t  2048 kB\n";
        assert_eq!(
            parse_linux_usage(status, "MemTotal:       8192 kB\n"),
            Some([2048 * 1024, 2048 * 1024, 8192 * 1024])
        );
    }
}
