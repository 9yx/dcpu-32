use core::ffi::{c_int, c_uint};

use super::status_result;
use crate::{semaphore::Semaphore, time::{Timespec, CLOCK_REALTIME}, EINVAL};

#[no_mangle]
pub unsafe extern "C" fn sem_init(sem: *mut Semaphore, _pshared: c_int, value: c_uint) -> c_int {
    status_result(Semaphore::new(value).and_then(|value| {
        if sem.is_null() {
            return Err(EINVAL);
        }
        unsafe { sem.write(value) };
        Ok(())
    }))
}

#[no_mangle]
pub unsafe extern "C" fn sem_destroy(sem: *mut Semaphore) -> c_int {
    if sem.is_null() {
        return status_result(Err(EINVAL));
    }
    // POSIX requires that no operation on the semaphore remains in progress.
    unsafe { sem.write(Semaphore::new(0).unwrap()) };
    0
}

#[no_mangle]
pub unsafe extern "C" fn sem_trywait(sem: *const Semaphore) -> c_int {
    status_result(unsafe { sem.as_ref() }.ok_or(EINVAL).and_then(Semaphore::try_wait))
}

#[no_mangle]
pub unsafe extern "C" fn sem_wait(sem: *const Semaphore) -> c_int {
    status_result(unsafe { sem.as_ref() }.ok_or(EINVAL).and_then(Semaphore::wait))
}

#[no_mangle]
pub unsafe extern "C" fn sem_clockwait(
    sem: *const Semaphore, clock: c_int, deadline: *const Timespec,
) -> c_int {
    let result = unsafe { sem.as_ref().zip(deadline.as_ref()) }
        .ok_or(EINVAL).and_then(|(sem, deadline)| sem.clock_wait(clock, *deadline));
    status_result(result)
}

#[no_mangle]
pub unsafe extern "C" fn sem_timedwait(sem: *const Semaphore, deadline: *const Timespec) -> c_int {
    unsafe { sem_clockwait(sem, CLOCK_REALTIME, deadline) }
}

#[no_mangle]
pub unsafe extern "C" fn sem_post(sem: *const Semaphore) -> c_int {
    status_result(unsafe { sem.as_ref() }.ok_or(EINVAL).and_then(Semaphore::post))
}

#[no_mangle]
pub unsafe extern "C" fn sem_getvalue(sem: *const Semaphore, output: *mut c_int) -> c_int {
    if output.is_null() {
        return status_result(Err(EINVAL));
    }
    status_result(unsafe { sem.as_ref() }.ok_or(EINVAL).map(|sem| {
        unsafe { output.write(sem.value() as c_int) };
    }))
}
