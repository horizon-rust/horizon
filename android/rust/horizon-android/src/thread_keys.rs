//! Thread-local storage for more values than Android allows. Rust keeps each `thread_local!` behind
//! a pthread key of its own there, a process has at most 128 of those, and std aborts without one;
//! the game has hundreds. `build.rs` has the linker send every use of the four key functions in
//! this library here, where all keys share one real key: it holds each thread's table of values.
//!
//! With native mods the game is several libraries. Then this file alone is one too
//! (`horizon_key_library`, tools/prebuilt_android), which stands in front of libc for all of them.

use std::ffi::{c_int, c_void};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

#[cfg(horizon_key_library)]
#[path = "malloc.rs"]
mod malloc;

type Key = u32;
type Destructor = unsafe extern "C" fn(*mut c_void);

/// Keys are never used again after a delete: std deletes one only when two threads race to make it.
const KEYS: usize = 4096;
/// `PTHREAD_DESTRUCTOR_ITERATIONS`.
const ROUNDS: usize = 4;
const EAGAIN: c_int = 11;
const ENOMEM: c_int = 12;
const EINVAL: c_int = 22;

#[cfg(not(horizon_key_library))]
unsafe extern "C" {
    #[cfg_attr(target_os = "android", link_name = "__real_pthread_key_create")]
    fn pthread_key_create(key: *mut Key, destructor: Option<Destructor>) -> c_int;
    #[cfg_attr(target_os = "android", link_name = "__real_pthread_key_delete")]
    fn pthread_key_delete(key: Key) -> c_int;
    #[cfg_attr(target_os = "android", link_name = "__real_pthread_getspecific")]
    fn pthread_getspecific(key: Key) -> *mut c_void;
    #[cfg_attr(target_os = "android", link_name = "__real_pthread_setspecific")]
    fn pthread_setspecific(key: Key, value: *const c_void) -> c_int;
}

#[cfg(not(horizon_key_library))]
unsafe extern "C" {
    // Not Rust's allocator, which may use thread-locals itself.
    fn calloc(count: usize, size: usize) -> *mut c_void;
    fn free(memory: *mut c_void);
}

#[cfg(horizon_key_library)]
use libc_keys::{
    calloc, free, pthread_getspecific, pthread_key_create, pthread_key_delete, pthread_setspecific,
};

/// libc's functions, which this library's own have the names of.
#[cfg(horizon_key_library)]
mod libc_keys {
    use super::*;
    use std::ffi::{CStr, c_char};

    unsafe extern "C" {
        fn dlopen(file: *const c_char, flags: c_int) -> *mut c_void;
        fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
    }

    pub(super) fn find(known: &AtomicUsize, name: &CStr) -> usize {
        let mut function = known.load(Ordering::Relaxed);
        if function == 0 {
            // SAFETY: both strings end in a zero, and 1 is RTLD_LAZY.
            function = unsafe { dlsym(dlopen(c"libc.so".as_ptr(), 1), name.as_ptr()) } as usize;
            if function == 0 {
                std::process::abort();
            }
            known.store(function, Ordering::Relaxed);
        }
        function
    }

    macro_rules! from_libc {
        ($name:ident, $c:literal, ($($arg:ident: $type:ty),*) -> $out:ty) => {
            /// # Safety
            /// As libc's.
            pub(super) unsafe fn $name($($arg: $type),*) -> $out {
                static KNOWN: AtomicUsize = AtomicUsize::new(0);
                let function = $crate::libc_keys::find(&KNOWN, $c);
                // SAFETY: libc's function of this name has this type.
                unsafe {
                    std::mem::transmute::<usize, unsafe extern "C" fn($($type),*) -> $out>(function)(
                        $($arg),*
                    )
                }
            }
        };
    }
    pub(super) use from_libc;
    // libc's own, as this library's `malloc` uses a thread's values itself.
    from_libc!(calloc, c"calloc", (count: usize, size: usize) -> *mut c_void);
    from_libc!(free, c"free", (memory: *mut c_void) -> ());
    from_libc!(pthread_key_create, c"pthread_key_create", (key: *mut Key, destructor: Option<Destructor>) -> c_int);
    from_libc!(pthread_key_delete, c"pthread_key_delete", (key: Key) -> c_int);
    from_libc!(pthread_getspecific, c"pthread_getspecific", (key: Key) -> *mut c_void);
    from_libc!(pthread_setspecific, c"pthread_setspecific", (key: Key, value: *const c_void) -> c_int);
}

/// The real key plus one; zero until the first key is made.
static REAL: AtomicU32 = AtomicU32::new(0);
/// The next key to give out. Zero is skipped, as std doesn't keep a key zero.
static NEXT: AtomicUsize = AtomicUsize::new(1);
/// Each key's destructor, or zero.
static DESTRUCTORS: [AtomicUsize; KEYS] = [const { AtomicUsize::new(0) }; KEYS];

fn real_key() -> Option<Key> {
    REAL.load(Ordering::Acquire).checked_sub(1)
}

/// The calling thread's table, or null.
fn table() -> *mut *mut c_void {
    // SAFETY: the key is a live one that is never deleted.
    real_key().map_or(null_mut(), |key| unsafe { pthread_getspecific(key).cast() })
}

/// # Safety
/// As `pthread_key_create`.
#[cfg_attr(horizon_key_library, unsafe(export_name = "pthread_key_create"))]
#[cfg_attr(
    all(target_os = "android", not(horizon_key_library)),
    unsafe(export_name = "__wrap_pthread_key_create")
)]
unsafe extern "C" fn create(key: *mut Key, destructor: Option<Destructor>) -> c_int {
    if real_key().is_none() {
        let mut real = 0;
        // SAFETY: `real` is writable and `end_thread` takes what `set` stores under the key.
        let error = unsafe { pthread_key_create(&mut real, Some(end_thread)) };
        if error != 0 {
            return error;
        }
        // Bionic's keys have the top bit set and stay far below the largest number.
        if REAL
            .compare_exchange(0, real + 1, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            // SAFETY: another thread's key won, so nothing uses this one.
            unsafe { pthread_key_delete(real) };
        }
    }
    let new = NEXT.fetch_add(1, Ordering::Relaxed);
    let Some(slot) = DESTRUCTORS.get(new) else {
        return EAGAIN;
    };
    slot.store(destructor.map_or(0, |d| d as usize), Ordering::Release);
    // SAFETY: the caller's pointer is writable.
    unsafe { key.write(new as Key) };
    0
}

/// # Safety
/// As `pthread_key_delete`.
#[cfg_attr(horizon_key_library, unsafe(export_name = "pthread_key_delete"))]
#[cfg_attr(
    all(target_os = "android", not(horizon_key_library)),
    unsafe(export_name = "__wrap_pthread_key_delete")
)]
unsafe extern "C" fn delete(key: Key) -> c_int {
    match DESTRUCTORS.get(key as usize) {
        Some(slot) => {
            slot.store(0, Ordering::Release);
            0
        }
        None => EINVAL,
    }
}

/// # Safety
/// As `pthread_getspecific`.
#[cfg_attr(horizon_key_library, unsafe(export_name = "pthread_getspecific"))]
#[cfg_attr(
    all(target_os = "android", not(horizon_key_library)),
    unsafe(export_name = "__wrap_pthread_getspecific")
)]
unsafe extern "C" fn get(key: Key) -> *mut c_void {
    let table = table();
    if table.is_null() || key as usize >= KEYS {
        return null_mut();
    }
    // SAFETY: a table has KEYS entries and only its own thread uses it.
    unsafe { *table.add(key as usize) }
}

/// # Safety
/// As `pthread_setspecific`.
#[cfg_attr(horizon_key_library, unsafe(export_name = "pthread_setspecific"))]
#[cfg_attr(
    all(target_os = "android", not(horizon_key_library)),
    unsafe(export_name = "__wrap_pthread_setspecific")
)]
unsafe extern "C" fn set(key: Key, value: *const c_void) -> c_int {
    let Some(real) = real_key().filter(|_| (key as usize) < KEYS) else {
        return EINVAL;
    };
    let mut table = table();
    if table.is_null() {
        if value.is_null() {
            return 0;
        }
        // SAFETY: zeroed memory is a table of null values; `end_thread` frees it.
        unsafe {
            table = calloc(KEYS, size_of::<*mut c_void>()).cast();
            if table.is_null() {
                return ENOMEM;
            }
            let error = pthread_setspecific(real, table.cast());
            if error != 0 {
                free(table.cast());
                return error;
            }
        }
    }
    // SAFETY: as in `get`.
    unsafe { *table.add(key as usize) = value.cast_mut() };
    0
}

/// Runs the destructors of an ending thread's values as pthreads does: each value is cleared first,
/// and values that destructors store get further rounds.
unsafe extern "C" fn end_thread(table: *mut c_void) {
    let Some(real) = real_key() else { return };
    let values: *mut *mut c_void = table.cast();
    // SAFETY: the table is this thread's own. pthreads cleared the real key before this call, and
    // the destructors still read and store values, so it is put back until they are done.
    unsafe {
        pthread_setspecific(real, table);
        for _ in 0..ROUNDS {
            let mut ran = false;
            for key in 1..NEXT.load(Ordering::Acquire).min(KEYS) {
                let value = *values.add(key);
                let destructor = DESTRUCTORS[key].load(Ordering::Acquire);
                if value.is_null() || destructor == 0 {
                    continue;
                }
                *values.add(key) = null_mut();
                std::mem::transmute::<usize, Destructor>(destructor)(value);
                ran = true;
            }
            if !ran {
                break;
            }
        }
        pthread_setspecific(real, std::ptr::null());
        free(table);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static ENDED: AtomicUsize = AtomicUsize::new(0);
    static AGAIN: AtomicU32 = AtomicU32::new(0);

    /// Stores its value once more, as a value's destructor may.
    unsafe extern "C" fn ends(value: *mut c_void) {
        ENDED.fetch_add(value as usize, Ordering::Relaxed);
        if value as usize == 7 {
            // SAFETY: the key was made by the test.
            unsafe { assert_eq!(set(AGAIN.load(Ordering::Relaxed), 1000 as *const c_void), 0) };
        }
    }

    #[test]
    fn threads_keep_and_end_more_values_than_android_has_keys() {
        let keys: Vec<Key> = (0..500)
            .map(|_| {
                let mut key = 0;
                // SAFETY: `key` is writable.
                assert_eq!(unsafe { create(&mut key, Some(ends)) }, 0);
                key
            })
            .collect();
        AGAIN.store(keys[0], Ordering::Relaxed);
        std::thread::scope(|scope| {
            for thread in 0..2 {
                let keys = &keys;
                scope.spawn(move || {
                    for (i, &key) in keys.iter().enumerate() {
                        // SAFETY: the key was made above.
                        unsafe {
                            assert!(get(key).is_null());
                            assert_eq!(set(key, (i * 2 + thread + 1) as *const c_void), 0);
                        }
                    }
                    for (i, &key) in keys.iter().enumerate() {
                        // SAFETY: as above.
                        assert_eq!(unsafe { get(key) } as usize, i * 2 + thread + 1);
                    }
                });
            }
        });
        // `scope` can return before the threads' destructors have run.
        for _ in 0..1000 {
            if ENDED.load(Ordering::Relaxed) == 501_500 {
                for key in keys {
                    // SAFETY: the threads that used the key have ended.
                    assert_eq!(unsafe { delete(key) }, 0);
                }
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("{} of 501500", ENDED.load(Ordering::Relaxed));
    }
}
