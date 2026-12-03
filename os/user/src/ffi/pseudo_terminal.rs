use super::failure;
use crate::{pseudo_terminal as pty, TTY_NAME_MAX};
use core::{ffi::{c_char, c_int}, ptr, slice};

#[no_mangle]
pub extern "C" fn posix_openpt(flags: c_int) -> c_int {
    pty::posix_openpt(flags as u32).unwrap_or_else(|error| failure(error as c_int) as c_int)
}

#[no_mangle]
pub extern "C" fn grantpt(fd: c_int) -> c_int {
    pty::grantpt(fd).map_or_else(|error| failure(error as c_int) as c_int, |()| 0)
}

#[no_mangle]
pub extern "C" fn unlockpt(fd: c_int) -> c_int {
    pty::unlockpt(fd).map_or_else(|error| failure(error as c_int) as c_int, |()| 0)
}

/// # Safety
/// A non-null name with nonzero size must point to a writable buffer of that size.
#[no_mangle]
pub unsafe extern "C" fn ptsname_r(fd: c_int, name: *mut c_char, size: usize) -> c_int {
    if name.is_null() || size > isize::MAX as usize {
        return crate::EINVAL as c_int;
    }
    let output = unsafe { slice::from_raw_parts_mut(name.cast::<u8>(), size) };
    pty::ptsname_r(fd, output).map_or_else(|error| error as c_int, |_| 0)
}

/// # Safety
/// Calls and access to the returned library-owned buffer must be serialized.
#[no_mangle]
pub unsafe extern "C" fn ptsname(fd: c_int) -> *mut c_char {
    static mut NAME: [u8; TTY_NAME_MAX] = [0; TTY_NAME_MAX];
    let name = ptr::addr_of_mut!(NAME).cast();
    let error = unsafe { ptsname_r(fd, name, TTY_NAME_MAX) };
    if error != 0 {
        failure(error);
        return ptr::null_mut();
    }
    name
}
