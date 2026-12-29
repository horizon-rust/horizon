//! mimalloc behind libc's names, for a game of several libraries (native mods). The game's own
//! allocator can't be one for all of them there (tools/prebuilt_android), and Android's holds at
//! most 256 MB of blocks of one size, which a game with many mods passes. This library stands in
//! front of libc for all of them, so what they allocate and free comes here.
//!
//! What libc or a system library allocated goes back to libc.

use super::libc_keys::from_libc;
use std::ffi::{c_int, c_void};
use std::sync::atomic::AtomicUsize;

const ENOMEM: c_int = 12;
const EINVAL: c_int = 22;

unsafe extern "C" {
    fn mi_malloc(size: usize) -> *mut c_void;
    fn mi_calloc(count: usize, size: usize) -> *mut c_void;
    fn mi_realloc(memory: *mut c_void, size: usize) -> *mut c_void;
    fn mi_malloc_aligned(size: usize, align: usize) -> *mut c_void;
    fn mi_free(memory: *mut c_void);
    fn mi_usable_size(memory: *const c_void) -> usize;
    fn mi_is_in_heap_region(memory: *const c_void) -> bool;
}

from_libc!(libc_free, c"free", (memory: *mut c_void) -> ());
from_libc!(libc_realloc, c"realloc", (memory: *mut c_void, size: usize) -> *mut c_void);
from_libc!(libc_usable_size, c"malloc_usable_size", (memory: *const c_void) -> usize);

fn ours(memory: *const c_void) -> bool {
    // SAFETY: it looks the address up and reads nothing behind it.
    unsafe { mi_is_in_heap_region(memory) }
}

/// # Safety
/// As C's.
#[unsafe(no_mangle)]
unsafe extern "C" fn malloc(size: usize) -> *mut c_void {
    // SAFETY: any size is one it takes; it answers null for what it can't give.
    unsafe { mi_malloc(size) }
}

#[unsafe(no_mangle)]
extern "C" fn calloc(count: usize, size: usize) -> *mut c_void {
    // SAFETY: as in `malloc`.
    unsafe { mi_calloc(count, size) }
}

/// # Safety
/// As C's.
#[unsafe(no_mangle)]
unsafe extern "C" fn realloc(memory: *mut c_void, size: usize) -> *mut c_void {
    // SAFETY: the caller's block goes to the allocator it came from.
    unsafe {
        if memory.is_null() || ours(memory) {
            mi_realloc(memory, size)
        } else {
            libc_realloc(memory, size)
        }
    }
}

/// # Safety
/// As C's.
#[unsafe(no_mangle)]
unsafe extern "C" fn free(memory: *mut c_void) {
    if memory.is_null() {
        return;
    }
    // SAFETY: the caller's block goes to the allocator it came from.
    unsafe {
        if ours(memory) {
            mi_free(memory);
        } else {
            libc_free(memory);
        }
    }
}

#[unsafe(no_mangle)]
extern "C" fn memalign(align: usize, size: usize) -> *mut c_void {
    if !align.is_power_of_two() {
        return std::ptr::null_mut();
    }
    // SAFETY: the alignment is a power of two.
    unsafe { mi_malloc_aligned(size, align) }
}

#[unsafe(no_mangle)]
extern "C" fn aligned_alloc(align: usize, size: usize) -> *mut c_void {
    memalign(align, size)
}

/// # Safety
/// As C's.
#[unsafe(no_mangle)]
unsafe extern "C" fn posix_memalign(to: *mut *mut c_void, align: usize, size: usize) -> c_int {
    if !align.is_power_of_two() || !align.is_multiple_of(size_of::<usize>()) {
        return EINVAL;
    }
    let memory = memalign(align, size);
    if memory.is_null() {
        return ENOMEM;
    }
    // SAFETY: the caller's pointer is writable.
    unsafe { to.write(memory) };
    0
}

/// # Safety
/// As C's.
#[unsafe(no_mangle)]
unsafe extern "C" fn malloc_usable_size(memory: *const c_void) -> usize {
    // SAFETY: the allocator the caller's block came from is asked.
    unsafe {
        if memory.is_null() || ours(memory) {
            mi_usable_size(memory)
        } else {
            libc_usable_size(memory)
        }
    }
}
