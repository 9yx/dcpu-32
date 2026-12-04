//! POSIX cancellation requests and explicit checkpoints for the guest runtime.

use core::ffi::c_int;
use dcpu32_os_abi::process::{CANCELED_VALUE, CANCEL_DISABLE, CANCEL_PENDING, CANCEL_REQUEST, CANCEL_SET_STATE, CANCEL_TEST, THREAD_CANCEL};
use crate::{EINVAL, ENOTSUP};

pub(crate) fn checkpoint<T>(result: Result<T, u32>) -> Result<T, u32> {
    if matches!(result, Err(CANCEL_PENDING)) {
        match super::exit_worker(CANCELED_VALUE).expect("POSIX service rejected canceled thread exit") {}
    }
    result
}

fn control(operation: u32, argument: u32) -> Result<u32, u32> {
    let reply = crate::transport::invoke(THREAD_CANCEL, argument, [operation, 0, 0, 0]);
    match (reply.status, reply.words[0]) {
        (0, value) => Ok(value),
        (_, 0) => Err(crate::ENOSYS),
        (_, error) => Err(error),
    }
}

pub(super) fn disable_for_exit() -> Result<(), u32> {
    control(CANCEL_SET_STATE, CANCEL_DISABLE).map(|_| ())
}

#[no_mangle]
pub extern "C" fn pthread_cancel(thread: u32) -> c_int {
    control(CANCEL_REQUEST, thread).err().unwrap_or(0) as c_int
}

/// A non-null `previous` must point to a writable cancellation-state integer.
#[no_mangle]
pub unsafe extern "C" fn pthread_setcancelstate(state: c_int, previous: *mut c_int) -> c_int {
    match control(CANCEL_SET_STATE, state as u32) {
        Ok(old) => {
            if !previous.is_null() {
                unsafe { previous.write(old as c_int) };
            }
            0
        }
        Err(error) => error as c_int,
    }
}

/// A non-null `previous` must point to a writable cancellation-type integer.
#[no_mangle]
pub unsafe extern "C" fn pthread_setcanceltype(kind: c_int, previous: *mut c_int) -> c_int {
    match kind {
        0 => {
            if !previous.is_null() {
                unsafe { previous.write(0) };
            }
            0
        }
        1 => ENOTSUP as c_int,
        _ => EINVAL as c_int,
    }
}

#[no_mangle]
pub extern "C" fn pthread_testcancel() {
    let _ = checkpoint(control(CANCEL_TEST, 0));
}
