//! C ABI for POSIX reader-writer locks.
use core::ffi::c_int;

use super::pthread_mutex::status;
use crate::{
    pthread::{rwlock::RwLock, PROCESS_PRIVATE, PROCESS_SHARED},
    time::{Timespec, CLOCK_REALTIME},
    EINVAL,
};

fn process_shared(value: u32) -> Result<u32, u32> {
    match value {
        PROCESS_PRIVATE | PROCESS_SHARED => Ok(value),
        _ => Err(EINVAL),
    }
}

#[no_mangle]
pub unsafe extern "C" fn pthread_rwlockattr_init(attr: *mut u32) -> c_int {
    if attr.is_null() { return EINVAL as c_int; }
    unsafe { attr.write(PROCESS_PRIVATE) };
    0
}

#[no_mangle]
pub unsafe extern "C" fn pthread_rwlockattr_destroy(attr: *mut u32) -> c_int {
    let Some(attr) = (unsafe { attr.as_mut() }) else { return EINVAL as c_int };
    status(process_shared(*attr).map(|_| *attr = u32::MAX))
}

#[no_mangle]
pub unsafe extern "C" fn pthread_rwlockattr_setpshared(attr: *mut u32, value: c_int) -> c_int {
    let Some(attr) = (unsafe { attr.as_mut() }) else { return EINVAL as c_int };
    status(process_shared(*attr).and_then(|_| process_shared(value as u32)).map(|shared| *attr = shared))
}

#[no_mangle]
pub unsafe extern "C" fn pthread_rwlockattr_getpshared(attr: *const u32, value: *mut c_int) -> c_int {
    let Some((attr, value)) = (unsafe { attr.as_ref().zip(value.as_mut()) }) else { return EINVAL as c_int };
    status(process_shared(*attr).map(|shared| *value = shared as c_int))
}

#[no_mangle]
pub unsafe extern "C" fn pthread_rwlock_init(lock: *mut RwLock, attr: *const u32) -> c_int {
    if lock.is_null() { return EINVAL as c_int; }
    let shared = unsafe { attr.as_ref() }.copied().unwrap_or(PROCESS_PRIVATE);
    status(process_shared(shared).map(|_| unsafe { lock.write(RwLock::new()) }))
}

#[no_mangle]
pub unsafe extern "C" fn pthread_rwlock_destroy(lock: *mut RwLock) -> c_int {
    status(unsafe { lock.as_ref() }.ok_or(EINVAL).and_then(RwLock::destroy))
}

#[no_mangle]
pub unsafe extern "C" fn pthread_rwlock_unlock(lock: *mut RwLock) -> c_int {
    status(unsafe { lock.as_ref() }.ok_or(EINVAL).and_then(RwLock::unlock))
}

macro_rules! acquire {
    ($lock:ident, $try:ident, $timed:ident, $clock:ident, $write:literal) => {
        #[no_mangle]
        pub unsafe extern "C" fn $lock(lock: *mut RwLock) -> c_int {
            status(unsafe { lock.as_ref() }.ok_or(EINVAL).and_then(|lock| lock.lock($write, true, None)))
        }

        #[no_mangle]
        pub unsafe extern "C" fn $try(lock: *mut RwLock) -> c_int {
            status(unsafe { lock.as_ref() }.ok_or(EINVAL).and_then(|lock| lock.lock($write, false, None)))
        }

        #[no_mangle]
        pub unsafe extern "C" fn $timed(lock: *mut RwLock, time: *const Timespec) -> c_int {
            unsafe { $clock(lock, CLOCK_REALTIME, time) }
        }

        #[no_mangle]
        pub unsafe extern "C" fn $clock(lock: *mut RwLock, clock: c_int, time: *const Timespec) -> c_int {
            let values = unsafe { lock.as_ref().zip(time.as_ref()) };
            status(values.ok_or(EINVAL).and_then(|(lock, time)| lock.lock($write, true, Some((clock, *time)))))
        }
    };
}

acquire!(pthread_rwlock_rdlock, pthread_rwlock_tryrdlock, pthread_rwlock_timedrdlock, pthread_rwlock_clockrdlock, false);
acquire!(pthread_rwlock_wrlock, pthread_rwlock_trywrlock, pthread_rwlock_timedwrlock, pthread_rwlock_clockwrlock, true);
