//! Asking the CPU to start loading memory a loop will read a few steps from now. It changes no
//! value; on targets without a prefetch instruction it does nothing.

/// The cache line of every target this is used on.
const LINE: usize = 64;

/// Starts loading every cache line of `value` into the CPU's caches.
#[inline(always)]
pub fn prefetch_read<T: ?Sized>(value: &T) {
    let size = size_of_val(value);
    if size == 0 {
        return;
    }
    let start = core::ptr::from_ref(value).cast::<u8>();
    let mut at = 0;
    while at < size {
        line(start.wrapping_add(at));
        at += LINE;
    }
    // A value that does not start on a line ends on one the steps above may skip.
    line(start.wrapping_add(size - 1));
}

#[inline(always)]
#[allow(unsafe_code)]
fn line(at: *const u8) {
    #[cfg(target_arch = "x86_64")]
    // SAFETY: a prefetch is a hint that reads nothing and cannot fault, whatever the address;
    // SSE is part of the x86-64 baseline.
    unsafe {
        core::arch::x86_64::_mm_prefetch::<{ core::arch::x86_64::_MM_HINT_T0 }>(at.cast());
    }
    #[cfg(target_arch = "aarch64")]
    // SAFETY: as above, `prfm` is a hint that cannot fault.
    unsafe {
        core::arch::asm!("prfm pldl1keep, [{0}]", in(reg) at, options(nostack, readonly, preserves_flags));
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    let _ = at;
}
