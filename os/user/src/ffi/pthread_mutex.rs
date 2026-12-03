use core::ffi::c_int;

use crate::{pthread::{Mutex, MutexAttr}, time::{Timespec, CLOCK_REALTIME}, EINVAL};

pub(super) fn status(result: Result<(), u32>) -> c_int {
    result.err().unwrap_or(0) as c_int
}

#[no_mangle]
pub unsafe extern "C" fn pthread_mutexattr_init(attr: *mut MutexAttr) -> c_int {
    if attr.is_null() { return EINVAL as c_int; }
    unsafe { attr.write(MutexAttr::DEFAULT) };
    0
}

#[no_mangle]
pub unsafe extern "C" fn pthread_mutexattr_destroy(attr: *mut MutexAttr) -> c_int {
    status(unsafe { attr.as_mut() }.ok_or(EINVAL).and_then(MutexAttr::destroy))
}

#[no_mangle]
pub unsafe extern "C" fn pthread_mutexattr_getrobust(attr: *const MutexAttr, robust: *mut c_int) -> c_int {
    status(unsafe { get_attr(attr, robust, MutexAttr::robust) })
}

#[no_mangle]
pub unsafe extern "C" fn pthread_mutexattr_setrobust(attr: *mut MutexAttr, robust: c_int) -> c_int {
    status(unsafe { attr.as_mut() }.ok_or(EINVAL).and_then(|attr| attr.set_robust(robust as u32)))
}

#[no_mangle]
pub unsafe extern "C" fn pthread_mutexattr_gettype(attr: *const MutexAttr, kind: *mut c_int) -> c_int {
    status(unsafe { get_attr(attr, kind, MutexAttr::kind) })
}

#[no_mangle]
pub unsafe extern "C" fn pthread_mutexattr_settype(attr: *mut MutexAttr, kind: c_int) -> c_int {
    status(unsafe { attr.as_mut() }.ok_or(EINVAL).and_then(|attr| attr.set_kind(kind as u32)))
}

#[no_mangle]
pub unsafe extern "C" fn pthread_mutexattr_getpshared(attr: *const MutexAttr, shared: *mut c_int) -> c_int {
    status(unsafe { get_attr(attr, shared, MutexAttr::process_shared) })
}

#[no_mangle]
pub unsafe extern "C" fn pthread_mutexattr_setpshared(attr: *mut MutexAttr, shared: c_int) -> c_int {
    status(unsafe { attr.as_mut() }.ok_or(EINVAL).and_then(|attr| attr.set_process_shared(shared as u32)))
}

#[no_mangle]
pub unsafe extern "C" fn pthread_mutexattr_getprotocol(attr: *const MutexAttr, protocol: *mut c_int) -> c_int {
    status(unsafe { get_attr(attr, protocol, MutexAttr::protocol) })
}

#[no_mangle]
pub unsafe extern "C" fn pthread_mutexattr_setprotocol(attr: *mut MutexAttr, protocol: c_int) -> c_int {
    status(unsafe { attr.as_mut() }.ok_or(EINVAL).and_then(|attr| attr.set_protocol(protocol as u32)))
}

#[no_mangle]
pub unsafe extern "C" fn pthread_mutexattr_getprioceiling(attr: *const MutexAttr, ceiling: *mut c_int) -> c_int {
    status(unsafe { get_attr(attr, ceiling, MutexAttr::priority_ceiling) })
}

#[no_mangle]
pub unsafe extern "C" fn pthread_mutexattr_setprioceiling(attr: *mut MutexAttr, ceiling: c_int) -> c_int {
    status(unsafe { attr.as_mut() }.ok_or(EINVAL).and_then(|attr| attr.set_priority_ceiling(ceiling as u32)))
}

#[no_mangle]
pub unsafe extern "C" fn pthread_mutex_getprioceiling(mutex: *const Mutex, ceiling: *mut c_int) -> c_int {
    status(unsafe { mutex.as_ref().zip(ceiling.as_mut()) }.ok_or(EINVAL).and_then(|(mutex, output)| {
        *output = mutex.priority_ceiling()? as c_int;
        Ok(())
    }))
}

#[no_mangle]
pub unsafe extern "C" fn pthread_mutex_setprioceiling(mutex: *mut Mutex, ceiling: c_int, old: *mut c_int) -> c_int {
    status(unsafe { mutex.as_ref().zip(old.as_mut()) }.ok_or(EINVAL).and_then(|(mutex, output)| {
        *output = mutex.set_priority_ceiling(ceiling as u32)? as c_int;
        Ok(())
    }))
}

unsafe fn get_attr(
    attr: *const MutexAttr, output: *mut c_int, get: impl FnOnce(&MutexAttr) -> Result<u32, u32>,
) -> Result<(), u32> {
    let attr = unsafe { attr.as_ref() }.ok_or(EINVAL)?;
    if output.is_null() { return Err(EINVAL); }
    let value = get(attr)?;
    unsafe { output.write(value as c_int) };
    Ok(())
}

#[no_mangle]
pub unsafe extern "C" fn pthread_mutex_init(mutex: *mut Mutex, attr: *const MutexAttr) -> c_int {
    if mutex.is_null() { return EINVAL as c_int; }
    let attr = unsafe { attr.as_ref() }.copied().unwrap_or(MutexAttr::DEFAULT);
    status(Mutex::with_attr(attr).map(|value| unsafe { mutex.write(value) }))
}

#[no_mangle]
pub unsafe extern "C" fn pthread_mutex_consistent(mutex: *mut Mutex) -> c_int {
    status(unsafe { mutex.as_ref() }.ok_or(EINVAL).and_then(Mutex::consistent))
}

#[no_mangle]
pub unsafe extern "C" fn pthread_mutex_destroy(mutex: *mut Mutex) -> c_int {
    status(unsafe { mutex.as_ref() }.ok_or(EINVAL).and_then(Mutex::destroy))
}

#[no_mangle]
pub unsafe extern "C" fn pthread_mutex_lock(mutex: *mut Mutex) -> c_int {
    status(unsafe { mutex.as_ref() }.ok_or(EINVAL).and_then(Mutex::lock))
}

#[no_mangle]
pub unsafe extern "C" fn pthread_mutex_trylock(mutex: *mut Mutex) -> c_int {
    status(unsafe { mutex.as_ref() }.ok_or(EINVAL).and_then(Mutex::try_lock))
}

#[no_mangle]
pub unsafe extern "C" fn pthread_mutex_timedlock(mutex: *mut Mutex, deadline: *const Timespec) -> c_int {
    unsafe { pthread_mutex_clocklock(mutex, CLOCK_REALTIME, deadline) }
}

#[no_mangle]
pub unsafe extern "C" fn pthread_mutex_clocklock(mutex: *mut Mutex, clock: c_int, deadline: *const Timespec) -> c_int {
    let values = unsafe { mutex.as_ref().zip(deadline.as_ref()) };
    status(values.ok_or(EINVAL).and_then(|(mutex, deadline)| mutex.clock_lock(clock, *deadline)))
}

#[no_mangle]
pub unsafe extern "C" fn pthread_mutex_unlock(mutex: *mut Mutex) -> c_int {
    status(unsafe { mutex.as_ref() }.ok_or(EINVAL).and_then(Mutex::unlock))
}
