use core::ffi::c_int;

use super::pthread_mutex::status;
use crate::{pthread::{CondAttr, Condvar, Mutex}, time::Timespec, EINVAL};

#[no_mangle]
pub unsafe extern "C" fn pthread_condattr_init(attr: *mut CondAttr) -> c_int {
    if attr.is_null() { return EINVAL as c_int; }
    unsafe { attr.write(CondAttr::DEFAULT) };
    0
}

#[no_mangle]
pub unsafe extern "C" fn pthread_condattr_destroy(attr: *mut CondAttr) -> c_int {
    status(unsafe { attr.as_mut() }.ok_or(EINVAL).and_then(CondAttr::destroy))
}

unsafe fn get_attr(
    attr: *const CondAttr, output: *mut c_int, get: impl FnOnce(&CondAttr) -> Result<c_int, u32>,
) -> c_int {
    if output.is_null() { return EINVAL as c_int; }
    status(unsafe { attr.as_ref() }.ok_or(EINVAL).and_then(get).map(|value| unsafe { output.write(value) }))
}

#[no_mangle]
pub unsafe extern "C" fn pthread_condattr_getclock(attr: *const CondAttr, clock: *mut c_int) -> c_int {
    unsafe { get_attr(attr, clock, CondAttr::clock) }
}

#[no_mangle]
pub unsafe extern "C" fn pthread_condattr_setclock(attr: *mut CondAttr, clock: c_int) -> c_int {
    status(unsafe { attr.as_mut() }.ok_or(EINVAL).and_then(|attr| attr.set_clock(clock)))
}

#[no_mangle]
pub unsafe extern "C" fn pthread_condattr_getpshared(attr: *const CondAttr, shared: *mut c_int) -> c_int {
    unsafe { get_attr(attr, shared, |attr| attr.process_shared().map(|value| value as c_int)) }
}

#[no_mangle]
pub unsafe extern "C" fn pthread_condattr_setpshared(attr: *mut CondAttr, shared: c_int) -> c_int {
    status(unsafe { attr.as_mut() }.ok_or(EINVAL).and_then(|attr| attr.set_process_shared(shared as u32)))
}

#[no_mangle]
pub unsafe extern "C" fn pthread_cond_init(cond: *mut Condvar, attr: *const CondAttr) -> c_int {
    if cond.is_null() { return EINVAL as c_int; }
    let attr = unsafe { attr.as_ref() }.copied().unwrap_or(CondAttr::DEFAULT);
    status(Condvar::with_attr(attr).map(|value| unsafe { cond.write(value) }))
}

#[no_mangle]
pub unsafe extern "C" fn pthread_cond_destroy(cond: *mut Condvar) -> c_int {
    status(unsafe { cond.as_ref() }.ok_or(EINVAL).and_then(Condvar::destroy))
}

#[no_mangle]
pub unsafe extern "C" fn pthread_cond_signal(cond: *mut Condvar) -> c_int {
    status(unsafe { cond.as_ref() }.ok_or(EINVAL).and_then(Condvar::signal))
}

#[no_mangle]
pub unsafe extern "C" fn pthread_cond_broadcast(cond: *mut Condvar) -> c_int {
    status(unsafe { cond.as_ref() }.ok_or(EINVAL).and_then(Condvar::broadcast))
}

#[no_mangle]
pub unsafe extern "C" fn pthread_cond_wait(cond: *mut Condvar, mutex: *mut Mutex) -> c_int {
    let target = unsafe { cond.as_ref() }.ok_or(EINVAL).and_then(Condvar::wait_target);
    status(target.and_then(|target| target.wait(unsafe { mutex.as_ref() }.ok_or(EINVAL)?)))
}

#[no_mangle]
pub unsafe extern "C" fn pthread_cond_timedwait(cond: *mut Condvar, mutex: *mut Mutex, deadline: *const Timespec) -> c_int {
    let target = unsafe { cond.as_ref() }.ok_or(EINVAL).and_then(Condvar::wait_target);
    let args = unsafe { mutex.as_ref().zip(deadline.as_ref().copied()) };
    status(target.and_then(|target| {
        let (mutex, deadline) = args.ok_or(EINVAL)?;
        target.timed_wait(mutex, deadline)
    }))
}

#[no_mangle]
pub unsafe extern "C" fn pthread_cond_clockwait(
    cond: *mut Condvar, mutex: *mut Mutex, clock: c_int, deadline: *const Timespec,
) -> c_int {
    let target = unsafe { cond.as_ref() }.ok_or(EINVAL).and_then(Condvar::wait_target);
    let args = unsafe { mutex.as_ref().zip(deadline.as_ref().copied()) };
    status(target.and_then(|target| {
        let (mutex, deadline) = args.ok_or(EINVAL)?;
        target.clock_wait(mutex, clock, deadline)
    }))
}
