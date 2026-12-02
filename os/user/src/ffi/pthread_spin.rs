use core::ffi::c_int;
use super::pthread_mutex::status;
use crate::{pthread::{SpinLock, PROCESS_SHARED}, EINVAL};

#[no_mangle]
pub unsafe extern "C" fn pthread_spin_init(lock: *mut SpinLock, shared: c_int) -> c_int {
    if lock.is_null() || shared as u32 > PROCESS_SHARED { return EINVAL as c_int; }
    unsafe { lock.write(SpinLock::new()) };
    0
}

#[no_mangle]
pub unsafe extern "C" fn pthread_spin_destroy(lock: *mut SpinLock) -> c_int {
    status(unsafe { lock.as_ref() }.ok_or(EINVAL).and_then(SpinLock::destroy))
}

#[no_mangle]
pub unsafe extern "C" fn pthread_spin_lock(lock: *mut SpinLock) -> c_int {
    status(unsafe { lock.as_ref() }.ok_or(EINVAL).and_then(SpinLock::lock))
}

#[no_mangle]
pub unsafe extern "C" fn pthread_spin_trylock(lock: *mut SpinLock) -> c_int {
    status(unsafe { lock.as_ref() }.ok_or(EINVAL).and_then(SpinLock::try_lock))
}

#[no_mangle]
pub unsafe extern "C" fn pthread_spin_unlock(lock: *mut SpinLock) -> c_int {
    status(unsafe { lock.as_ref() }.ok_or(EINVAL).and_then(SpinLock::unlock))
}
