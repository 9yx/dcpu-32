//! POSIX repeatable process-local pseudo-random sequence.
use core::sync::atomic::{AtomicU32, Ordering};

// An odd increment visits all 2^32 states. The MurmurHash3 finalizer
// mixes the counter bits before we return the high 31 bits.
static STATE: AtomicU32 = AtomicU32::new(1);

#[no_mangle]
pub extern "C" fn srand(seed: u32) {
    STATE.store(seed, Ordering::Relaxed);
}

#[no_mangle]
pub extern "C" fn rand() -> i32 {
    let mut value = STATE.fetch_add(0x9e37_79b9, Ordering::Relaxed);
    value = (value ^ (value >> 16)).wrapping_mul(0x85eb_ca6b);
    value = (value ^ (value >> 13)).wrapping_mul(0xc2b2_ae35);
    ((value ^ (value >> 16)) >> 1) as i32
}
