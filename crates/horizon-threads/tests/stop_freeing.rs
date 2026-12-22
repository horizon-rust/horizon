//! Its own process: `stop_freeing` is for good.
#![cfg(all(target_os = "linux", not(feature = "test-allocation-count")))]

use horizon_threads::heap_sample::{SamplingAllocator, stop_freeing};
use std::alloc::{GlobalAlloc, Layout};

#[test]
fn a_block_freed_while_exiting_is_never_handed_out_again() {
    let layout = Layout::new::<[u8; 64]>();
    // SAFETY: a non-zero layout; each block is freed once, with it, and not used after.
    unsafe {
        let first = SamplingAllocator.alloc(layout);
        SamplingAllocator.dealloc(first, layout);
        // The control: mimalloc hands a just-freed block straight back.
        let again = SamplingAllocator.alloc(layout);
        assert_eq!(again, first);
        stop_freeing();
        SamplingAllocator.dealloc(again, layout);
        assert_ne!(SamplingAllocator.alloc(layout), again);
    }
}
