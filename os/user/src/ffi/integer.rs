use core::ffi::{c_char, c_int, c_long, c_longlong, c_ulong, c_ulonglong};
use core::ptr;

use crate::{integer::scan, EINVAL, ERANGE};
use super::{ctype::byte_whitespace, failure, multibyte::Wchar, wctype::wide_whitespace};

const RADIX64_DIGITS: &[u8; 64] = b"./0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
static mut RADIX64_TEXT: [u8; 7] = [0; 7];

/// # Safety
/// Input must be readable through the lesser of six bytes and its terminating NUL.
#[no_mangle]
pub unsafe extern "C" fn a64l(input: *const c_char) -> c_long {
    let mut value = 0u32;
    for index in 0..6 {
        let byte = unsafe { input.add(index).read() } as u8;
        let digit = match byte {
            b'.' => 0,
            b'/' => 1,
            b'0'..=b'9' => byte - b'0' + 2,
            b'A'..=b'Z' => byte - b'A' + 12,
            b'a'..=b'z' => byte - b'a' + 38,
            _ => break,
        };
        value |= u32::from(digit) << (6 * index);
    }
    value as c_long
}

#[no_mangle]
pub extern "C" fn l64a(value: c_long) -> *mut c_char {
    let output = ptr::addr_of_mut!(RADIX64_TEXT).cast::<u8>();
    let mut bits = value as u32;
    let mut length = 0;
    while bits != 0 {
        let digit = RADIX64_DIGITS[(bits & 63) as usize];
        unsafe { output.add(length).write(digit) };
        bits >>= 6;
        length += 1;
    }
    unsafe { output.add(length).write(0) };
    output.cast()
}

unsafe fn convert<T>(
    input: *const T,
    end: *mut *mut T,
    unit: impl Fn(T) -> i32,
    whitespace: fn(i32) -> bool,
    base: c_int,
    maximum: u64,
    signed: bool,
) -> u64 {
    let Some(result) = scan(|index| unit(unsafe { input.add(index).read() }), whitespace, base, maximum, signed) else {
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
    unsafe { convert(input, end, |byte| i32::from(byte as u8), byte_whitespace, base, c_long::MAX as u64, true) as c_long }
}

/// # Safety
/// `input` must be a readable C string. A non-null `end` must be writable.
#[no_mangle]
pub unsafe extern "C" fn strtoll(input: *const c_char, end: *mut *mut c_char, base: c_int) -> c_longlong {
    unsafe { convert(input, end, |byte| i32::from(byte as u8), byte_whitespace, base, c_longlong::MAX as u64, true) as c_longlong }
}

/// # Safety
/// `input` must be a readable C string. A non-null `end` must be writable.
#[no_mangle]
pub unsafe extern "C" fn strtoul(input: *const c_char, end: *mut *mut c_char, base: c_int) -> c_ulong {
    unsafe { convert(input, end, |byte| i32::from(byte as u8), byte_whitespace, base, c_ulong::MAX as u64, false) as c_ulong }
}

/// # Safety
/// `input` must be a readable C string. A non-null `end` must be writable.
#[no_mangle]
pub unsafe extern "C" fn strtoull(input: *const c_char, end: *mut *mut c_char, base: c_int) -> c_ulonglong {
    unsafe { convert(input, end, |byte| i32::from(byte as u8), byte_whitespace, base, c_ulonglong::MAX, false) as c_ulonglong }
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

/// # Safety
/// `input` must be a readable NUL-terminated wide string. A non-null `end` must be writable.
#[no_mangle]
pub unsafe extern "C" fn wcstol(
    input: *const Wchar,
    end: *mut *mut Wchar,
    base: c_int,
) -> c_long {
    unsafe { convert(input, end, |wide| wide, wide_whitespace, base, c_long::MAX as u64, true) as c_long }
}

/// # Safety
/// `input` must be a readable NUL-terminated wide string. A non-null `end` must be writable.
#[no_mangle]
pub unsafe extern "C" fn wcstoll(
    input: *const Wchar,
    end: *mut *mut Wchar,
    base: c_int,
) -> c_longlong {
    unsafe { convert(input, end, |wide| wide, wide_whitespace, base, c_longlong::MAX as u64, true) as c_longlong }
}

/// # Safety
/// `input` must be a readable NUL-terminated wide string. A non-null `end` must be writable.
#[no_mangle]
pub unsafe extern "C" fn wcstoul(
    input: *const Wchar,
    end: *mut *mut Wchar,
    base: c_int,
) -> c_ulong {
    unsafe { convert(input, end, |wide| wide, wide_whitespace, base, c_ulong::MAX as u64, false) as c_ulong }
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
    unsafe { convert(input, end, |wide| wide, wide_whitespace, base, c_ulonglong::MAX, false) }
}
