use core::ffi::{c_char, c_int, c_long, c_longlong, c_ulong, c_ulonglong};
use core::ptr;

use crate::{integer::scan, EINVAL, ERANGE};
use super::failure;

unsafe fn convert(
    input: *const c_char,
    end: *mut *mut c_char,
    base: c_int,
    maximum: u64,
    signed: bool,
) -> u64 {
    let Some(result) = scan(|index| unsafe { input.add(index).read() as u8 }, base, maximum, signed) else {
        failure(EINVAL as c_int);
        return 0;
    };
    if !end.is_null() {
        unsafe { end.write(input.add(result.consumed).cast_mut()) };
    }
    if result.overflow {
        failure(ERANGE as c_int);
    }
    result.value
}

/// # Safety
/// `input` must be a readable C string. A non-null `end` must be writable.
#[no_mangle]
pub unsafe extern "C" fn strtol(input: *const c_char, end: *mut *mut c_char, base: c_int) -> c_long {
    unsafe { convert(input, end, base, c_long::MAX as u64, true) as c_long }
}

/// # Safety
/// `input` must be a readable C string. A non-null `end` must be writable.
#[no_mangle]
pub unsafe extern "C" fn strtoll(input: *const c_char, end: *mut *mut c_char, base: c_int) -> c_longlong {
    unsafe { convert(input, end, base, c_longlong::MAX as u64, true) as c_longlong }
}

/// # Safety
/// `input` must be a readable C string. A non-null `end` must be writable.
#[no_mangle]
pub unsafe extern "C" fn strtoul(input: *const c_char, end: *mut *mut c_char, base: c_int) -> c_ulong {
    unsafe { convert(input, end, base, c_ulong::MAX as u64, false) as c_ulong }
}

/// # Safety
/// `input` must be a readable C string. A non-null `end` must be writable.
#[no_mangle]
pub unsafe extern "C" fn strtoull(input: *const c_char, end: *mut *mut c_char, base: c_int) -> c_ulonglong {
    unsafe { convert(input, end, base, c_ulonglong::MAX, false) as c_ulonglong }
}

/// # Safety
/// `input` must be a readable C string.
#[no_mangle]
pub unsafe extern "C" fn atoi(input: *const c_char) -> c_int {
    unsafe { strtol(input, ptr::null_mut(), 10) as c_int }
}

/// # Safety
/// `input` must be a readable C string.
#[no_mangle]
pub unsafe extern "C" fn atol(input: *const c_char) -> c_long {
    unsafe { strtol(input, ptr::null_mut(), 10) }
}

/// # Safety
/// `input` must be a readable C string.
#[no_mangle]
pub unsafe extern "C" fn atoll(input: *const c_char) -> c_longlong {
    unsafe { strtoll(input, ptr::null_mut(), 10) }
}
