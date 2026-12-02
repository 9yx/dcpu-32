use core::ffi::{c_char, c_int, c_long, c_longlong, c_ulong, c_ulonglong};
use core::ptr;

use crate::{integer::scan, EINVAL, ERANGE};
use super::{failure, multibyte::Wchar};

unsafe fn convert<T>(
    input: *const T,
    end: *mut *mut T,
    byte: impl Fn(T) -> u8,
    base: c_int,
    maximum: u64,
    signed: bool,
) -> u64 {
    let Some(result) = scan(|index| byte(unsafe { input.add(index).read() }), base, maximum, signed) else {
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
    unsafe { convert(input, end, |byte| byte as u8, base, c_long::MAX as u64, true) as c_long }
}

/// # Safety
/// `input` must be a readable C string. A non-null `end` must be writable.
#[no_mangle]
pub unsafe extern "C" fn strtoll(input: *const c_char, end: *mut *mut c_char, base: c_int) -> c_longlong {
    unsafe { convert(input, end, |byte| byte as u8, base, c_longlong::MAX as u64, true) as c_longlong }
}

/// # Safety
/// `input` must be a readable C string. A non-null `end` must be writable.
#[no_mangle]
pub unsafe extern "C" fn strtoul(input: *const c_char, end: *mut *mut c_char, base: c_int) -> c_ulong {
    unsafe { convert(input, end, |byte| byte as u8, base, c_ulong::MAX as u64, false) as c_ulong }
}

/// # Safety
/// `input` must be a readable C string. A non-null `end` must be writable.
#[no_mangle]
pub unsafe extern "C" fn strtoull(input: *const c_char, end: *mut *mut c_char, base: c_int) -> c_ulonglong {
    unsafe { convert(input, end, |byte| byte as u8, base, c_ulonglong::MAX, false) as c_ulonglong }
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

fn integer_byte(wc: Wchar) -> u8 {
    // All digits and whitespace of the C locale fit in one byte.
    // Codes outside that range must behave like ordinary non-digits.
    u8::try_from(wc).unwrap_or(u8::MAX)
}

/// # Safety
/// `input` must be a readable NUL-terminated wide string. A non-null `end` must be writable.
#[no_mangle]
pub unsafe extern "C" fn wcstol(
    input: *const Wchar,
    end: *mut *mut Wchar,
    base: c_int,
) -> c_long {
    unsafe { convert(input, end, integer_byte, base, c_long::MAX as u64, true) as c_long }
}

/// # Safety
/// `input` must be a readable NUL-terminated wide string. A non-null `end` must be writable.
#[no_mangle]
pub unsafe extern "C" fn wcstoll(
    input: *const Wchar,
    end: *mut *mut Wchar,
    base: c_int,
) -> c_longlong {
    unsafe { convert(input, end, integer_byte, base, c_longlong::MAX as u64, true) as c_longlong }
}

/// # Safety
/// `input` must be a readable NUL-terminated wide string. A non-null `end` must be writable.
#[no_mangle]
pub unsafe extern "C" fn wcstoul(
    input: *const Wchar,
    end: *mut *mut Wchar,
    base: c_int,
) -> c_ulong {
    unsafe { convert(input, end, integer_byte, base, c_ulong::MAX as u64, false) as c_ulong }
}

macro_rules! signed_arithmetic {
    ($integer:ty, $absolute:ident, $divide:ident, $result:ident) => {
        #[repr(C)]
        pub struct $result {
            pub quot: $integer,
            pub rem: $integer,
        }

        #[no_mangle]
        pub extern "C" fn $absolute(value: $integer) -> $integer {
            value.wrapping_abs()
        }

        #[no_mangle]
        pub extern "C" fn $divide(numerator: $integer, denominator: $integer) -> $result {
            $result { quot: numerator / denominator, rem: numerator % denominator }
        }
    };
}

signed_arithmetic!(c_int, abs, div, Div);
signed_arithmetic!(c_long, labs, ldiv, Ldiv);
signed_arithmetic!(c_longlong, llabs, lldiv, Lldiv);
signed_arithmetic!(i64, imaxabs, imaxdiv, ImaxDiv);

/// # Safety
/// `input` must be a readable C string. A non-null `end` must be writable.
#[no_mangle]
pub unsafe extern "C" fn strtoimax(input: *const c_char, end: *mut *mut c_char, base: c_int) -> i64 {
    unsafe { strtoll(input, end, base) }
}

/// # Safety
/// `input` must be a readable C string. A non-null `end` must be writable.
#[no_mangle]
pub unsafe extern "C" fn strtoumax(input: *const c_char, end: *mut *mut c_char, base: c_int) -> u64 {
    unsafe { strtoull(input, end, base) }
}

/// # Safety
/// `input` must be a readable NUL-terminated wide string. A non-null `end` must be writable.
#[no_mangle]
pub unsafe extern "C" fn wcstoimax(input: *const Wchar, end: *mut *mut Wchar, base: c_int) -> i64 {
    unsafe { wcstoll(input, end, base) }
}

/// # Safety
/// `input` must be a readable NUL-terminated wide string. A non-null `end` must be writable.
#[no_mangle]
pub unsafe extern "C" fn wcstoumax(input: *const Wchar, end: *mut *mut Wchar, base: c_int) -> u64 {
    unsafe { wcstoull(input, end, base) }
}

/// # Safety
/// `input` must be a readable NUL-terminated wide string. A non-null `end` must be writable.
#[no_mangle]
pub unsafe extern "C" fn wcstoull(
    input: *const Wchar,
    end: *mut *mut Wchar,
    base: c_int,
) -> c_ulonglong {
    unsafe { convert(input, end, integer_byte, base, c_ulonglong::MAX, false) }
}
