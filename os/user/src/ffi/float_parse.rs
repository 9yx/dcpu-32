//! C adapters for byte and wide floating-point conversion.

use core::{ffi::{c_char, CStr}, ops::Range, ptr, slice};

use crate::{
    float_parse::{self, Format},
    ENOMEM, ERANGE,
};

use super::{
    ctype::byte_whitespace, failure, free, malloc, multibyte::Wchar, wide_strings::wcslen,
    locale::numeric_locale, wctype::wide_whitespace,
};

/// # Safety
/// Input must point to a readable NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn atof(input: *const c_char) -> f64 {
    unsafe { strtod(input, ptr::null_mut()) }
}

unsafe fn convert<T: Copy + Into<i32> + PartialEq>(
    input: *const T,
    end: *mut *mut T,
    text: &[T],
    radix: &[T],
    whitespace: fn(i32) -> bool,
    format: Format,
    decimal: impl FnOnce(Format, &[T], Option<Range<usize>>) -> Result<Option<u64>, u32>,
) -> u64 {
    let mut consumed = 0;
    let mut bits = 0;
    if let Some(token) = float_parse::subject(text, radix, whitespace) {
        let subject = token.decimal();
        let end = token.end;
        if let Some((value, range)) = format.bits(token, || match {
            let (span, point) = subject?;
            decimal(format, &text[span], point)
        } {
            Ok(value) => value,
            Err(error) => {
                failure(error as i32);
                None
            }
        }) {
            bits = value;
            consumed = end;
            if range {
                failure(ERANGE as i32);
            }
        }
    }
    if !end.is_null() {
        unsafe { end.write(input.add(consumed).cast_mut()) };
    }
    bits
}

unsafe fn narrow(input: *const c_char, end: *mut *mut c_char, format: Format) -> u64 {
    let Some(input_c) = (!input.is_null()).then(|| unsafe { CStr::from_ptr(input) }) else {
        failure(super::EFAULT);
        return 0;
    };
    let radix = numeric_locale().radix.to_bytes();
    unsafe { convert(input.cast::<u8>(), end.cast(), input_c.to_bytes(), radix, byte_whitespace, format, byte_decimal) }
}

pub(super) fn byte_decimal(format: Format, text: &[u8], radix: Option<Range<usize>>) -> Result<Option<u64>, u32> {
    if radix.as_ref().is_none_or(|point| &text[point.clone()] == b".") {
        return Ok(format.decimal(text));
    }
    normalized_decimal(format, text, radix)
}

pub(super) fn normalized_decimal<T: Copy + Into<i32>>(
    format: Format, text: &[T], radix: Option<Range<usize>>,
) -> Result<Option<u64>, u32> {
    let (head, point, tail) = match radix {
        Some(point) => (&text[..point.start], b".".as_slice(), &text[point.end..]),
        None => (text, b"".as_slice(), &[][..]),
    };
    let ascii = |&value: &T| value.into() as u8;
    let normalized = head.iter().map(ascii).chain(point.iter().copied()).chain(tail.iter().map(ascii));
    let length = head.len() + point.len() + tail.len();
    let mut stack = [0; 128];
    if length <= stack.len() {
        for (dst, src) in stack.iter_mut().zip(normalized) {
            *dst = src;
        }
        return Ok(format.decimal(&stack[..length]));
    }
    let buffer = malloc(length).cast::<u8>();
    if buffer.is_null() {
        return Err(ENOMEM);
    }
    for (index, src) in normalized.enumerate() {
        unsafe { buffer.add(index).write(src) };
    }
    let result = format.decimal(unsafe { slice::from_raw_parts(buffer, length) });
    unsafe { free(buffer.cast()) };
    Ok(result)
}

unsafe fn wide(input: *const Wchar, end: *mut *mut Wchar, format: Format) -> u64 {
    if input.is_null() {
        failure(super::EFAULT);
        return 0;
    }
    let text = unsafe { slice::from_raw_parts(input, wcslen(input)) };
    let radix = [numeric_locale().radix_character as Wchar];
    unsafe { convert(input, end, text, &radix, wide_whitespace, format, normalized_decimal) }
}

macro_rules! float_entry {
    ($name:ident, $adapter:ident, $character:ty, $value:ty, $format:ident) => {
        /// # Safety
        /// Input must point to a readable NUL-terminated string.
        /// A non-null end pointer must be writable and may not alias input.
        #[no_mangle]
        pub unsafe extern "C" fn $name(input: *const $character, end: *mut *mut $character) -> $value {
            <$value>::from_bits(unsafe { $adapter(input, end, Format::$format) } as _)
        }
    };
}

float_entry!(strtof, narrow, c_char, f32, Single);
float_entry!(strtod, narrow, c_char, f64, Double);
float_entry!(strtold, narrow, c_char, f64, Double);
float_entry!(wcstof, wide, Wchar, f32, Single);
float_entry!(wcstod, wide, Wchar, f64, Double);
float_entry!(wcstold, wide, Wchar, f64, Double);
