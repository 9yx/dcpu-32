use core::{ffi::{c_char, c_int, c_uint}, ptr};

use super::status_result;
use crate::{
    semaphore::{close_named, open_named, unlink_named, Semaphore},
    time::{Timespec, CLOCK_REALTIME}, EINVAL, ENAMETOOLONG, O_CREAT,
};

/// # Safety
/// The name is a readable C string. O_CREAT requires mode_t and unsigned arguments.
#[no_mangle]
pub unsafe extern "C" fn sem_open(name: *const c_char, flags: c_int, mut args: ...) -> *mut Semaphore {
    let result = unsafe { super::bounded_string(name, crate::tmpfs::NAME_BYTES + 2, ENAMETOOLONG) }
        .and_then(|name| {
            let flags = flags as u32;
            let (mode, value) = if flags & O_CREAT != 0 {
                unsafe { (args.next_arg::<c_uint>(), args.next_arg::<c_uint>()) }
            } else {
                (0, 0)
            };
            open_named(name, flags, mode, value)
        });
    match result {
        Ok(semaphore) => semaphore.as_ptr(),
        Err(errno) => {
            super::failure(errno as c_int);
            ptr::null_mut()
        }
    }
}

/// # Safety
/// The caller releases one reference obtained from sem_open.
#[no_mangle]
pub unsafe extern "C" fn sem_close(sem: *mut Semaphore) -> c_int {
    status_result(unsafe { close_named(sem) })
}

/// # Safety
/// The name is a readable C string.
#[no_mangle]
pub unsafe extern "C" fn sem_unlink(name: *const c_char) -> c_int {
    status_result(unsafe { super::bounded_string(name, crate::tmpfs::NAME_BYTES + 2, ENAMETOOLONG) }
        .and_then(unlink_named))
}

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
