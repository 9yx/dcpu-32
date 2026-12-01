use core::ffi::c_int;

use super::{failure, status_result, EFAULT};
use crate::termios::{self, Speed, Termios};

#[no_mangle]
pub unsafe extern "C" fn cfgetispeed(attrs: *const Termios) -> Speed {
    unsafe { attrs.as_ref() }.map_or_else(|| failure(EFAULT) as Speed, termios::cfgetispeed)
}

#[no_mangle]
pub unsafe extern "C" fn cfgetospeed(attrs: *const Termios) -> Speed {
    unsafe { attrs.as_ref() }.map_or_else(|| failure(EFAULT) as Speed, termios::cfgetospeed)
}

unsafe fn set(
    attrs: *mut Termios, speed: Speed, update: fn(&mut Termios, Speed) -> Result<(), u32>,
) -> c_int {
    status_result(unsafe { attrs.as_mut() }.ok_or(EFAULT as u32).and_then(|attrs| update(attrs, speed)))
}

#[no_mangle]
pub unsafe extern "C" fn cfsetispeed(attrs: *mut Termios, speed: Speed) -> c_int {
    unsafe { set(attrs, speed, termios::cfsetispeed) }
}

#[no_mangle]
pub unsafe extern "C" fn cfsetospeed(attrs: *mut Termios, speed: Speed) -> c_int {
    unsafe { set(attrs, speed, termios::cfsetospeed) }
}

#[no_mangle]
pub unsafe extern "C" fn cfsetspeed(attrs: *mut Termios, speed: Speed) -> c_int {
    unsafe { set(attrs, speed, termios::cfsetspeed) }
}
