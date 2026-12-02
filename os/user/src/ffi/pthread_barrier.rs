use core::ffi::c_int;
use super::pthread_mutex::status;
use crate::{pthread::{Barrier, PROCESS_PRIVATE, PROCESS_SHARED}, EINVAL};

#[no_mangle]
pub unsafe extern "C" fn pthread_barrierattr_init(attr: *mut u32) -> c_int {
    if attr.is_null() { return EINVAL as c_int; }
    unsafe { attr.write(PROCESS_PRIVATE) };
    0
}

#[no_mangle]
pub unsafe extern "C" fn pthread_barrierattr_destroy(attr: *mut u32) -> c_int {
    let Some(attr) = (unsafe { attr.as_mut() }).filter(|v| **v <= PROCESS_SHARED) else { return EINVAL as c_int; };
    *attr = u32::MAX;
    0
}

#[no_mangle]
pub unsafe extern "C" fn pthread_barrierattr_getpshared(attr: *const u32, out: *mut c_int) -> c_int {
    let Some(value) = (unsafe { attr.as_ref() }).copied().filter(|v| *v <= PROCESS_SHARED) else { return EINVAL as c_int; };
    if out.is_null() { return EINVAL as c_int; }
    unsafe { out.write(value as c_int) };
    0
}

#[no_mangle]
pub unsafe extern "C" fn pthread_barrierattr_setpshared(attr: *mut u32, shared: c_int) -> c_int {
    let Some(attr) = (unsafe { attr.as_mut() }).filter(|v| **v <= PROCESS_SHARED) else { return EINVAL as c_int; };
    if shared as u32 > PROCESS_SHARED { return EINVAL as c_int; }
    *attr = shared as u32;
    0
}

#[no_mangle]
pub unsafe extern "C" fn pthread_barrier_init(barrier: *mut Barrier, attr: *const u32, count: u32) -> c_int {
    if barrier.is_null() || unsafe { attr.as_ref() }.is_some_and(|v| *v > PROCESS_SHARED) { return EINVAL as c_int; }
    status(Barrier::new(count).map(|value| unsafe { barrier.write(value) }))
}

#[no_mangle]
pub unsafe extern "C" fn pthread_barrier_wait(barrier: *mut Barrier) -> c_int {
    match unsafe { barrier.as_ref() }.ok_or(EINVAL).and_then(Barrier::wait) {
        Ok(true) => -1,
        Ok(false) => 0,
        Err(error) => error as c_int,
    }
}

#[no_mangle]
pub unsafe extern "C" fn pthread_barrier_destroy(barrier: *mut Barrier) -> c_int {
    status(unsafe { barrier.as_ref() }.ok_or(EINVAL).and_then(Barrier::destroy))
}
