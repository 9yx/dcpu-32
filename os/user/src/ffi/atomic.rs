//! Addressable C11 operations for the guest compiler's one-byte atomic_flag.
use core::sync::atomic::{compiler_fence, fence, AtomicBool, Ordering};

fn order(value: i32) -> Ordering {
    match value {
        0 => Ordering::Relaxed,
        1 | 2 => Ordering::Acquire, // consume is implemented as acquire
        3 => Ordering::Release,
        4 => Ordering::AcqRel,
        _ => Ordering::SeqCst,
    }
}

#[no_mangle]
pub extern "C" fn atomic_flag_test_and_set(flag: &AtomicBool) -> bool {
    flag.swap(true, Ordering::SeqCst)
}

#[no_mangle]
pub extern "C" fn atomic_flag_test_and_set_explicit(flag: &AtomicBool, ordering: i32) -> bool {
    flag.swap(true, order(ordering))
}

#[no_mangle]
pub extern "C" fn atomic_flag_clear(flag: &AtomicBool) {
    flag.store(false, Ordering::SeqCst);
}

#[no_mangle]
pub extern "C" fn atomic_flag_clear_explicit(flag: &AtomicBool, ordering: i32) {
    let ordering = match order(ordering) {
        Ordering::Relaxed => Ordering::Relaxed,
        Ordering::Release => Ordering::Release,
        _ => Ordering::SeqCst,
    };
    flag.store(false, ordering);
}

#[no_mangle]
pub extern "C" fn atomic_thread_fence(ordering: i32) {
    let ordering = order(ordering);
    if ordering != Ordering::Relaxed { fence(ordering); }
}

#[no_mangle]
pub extern "C" fn atomic_signal_fence(ordering: i32) {
    let ordering = order(ordering);
    if ordering != Ordering::Relaxed { compiler_fence(ordering); }
}
