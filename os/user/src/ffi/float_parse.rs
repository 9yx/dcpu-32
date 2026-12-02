//! C adapters for byte and wide floating-point conversion.

use core::{ffi::{c_char, CStr}, ptr, slice};

use crate::{
    float_parse::{self, Format},
    ENOMEM, ERANGE,
};

use super::{failure, free, malloc, multibyte::Wchar, wide_strings::wcslen};

/// # Safety
/// Input must point to a readable NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn atof(input: *const c_char) -> f64 {
    unsafe { strtod(input, ptr::null_mut()) }
}

unsafe fn convert<T: Copy + Into<i32>>(
    input: *const T,
    end: *mut *mut T,
    text: &[T],
    format: Format,
    decimal: impl FnOnce(Format, &[T]) -> Option<u64>,
) -> u64 {
    let mut consumed = 0;
    let mut bits = 0;
    if let Some(token) = float_parse::subject(text) {
        let span = token.start..token.end;
        let end = token.end;
        if let Some((value, range)) = format.bits(token, || decimal(format, &text[span])) {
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
    unsafe { convert(input.cast::<u8>(), end.cast(), input_c.to_bytes(), format, Format::decimal) }
}

pub(super) fn wide_decimal(format: Format, text: &[Wchar]) -> Result<Option<u64>, u32> {
    // The subject scanner has already limited decimal tokens to ASCII.
    let mut stack = [0; 128];
    if text.len() <= stack.len() {
        for (dst, &src) in stack.iter_mut().zip(text) {
            *dst = src as u8;
        }
        return Ok(format.decimal(&stack[..text.len()]));
    }
    let buffer = malloc(text.len()).cast::<u8>();
    if buffer.is_null() {
        return Err(ENOMEM);
    }
    for (index, &src) in text.iter().enumerate() {
        unsafe { buffer.add(index).write(src as u8) };
    }
    let result = format.decimal(unsafe { slice::from_raw_parts(buffer, text.len()) });
    unsafe { free(buffer.cast()) };
    Ok(result)
}

unsafe fn wide(input: *const Wchar, end: *mut *mut Wchar, format: Format) -> u64 {
    if input.is_null() {
        failure(super::EFAULT);
        return 0;
    }
    let text = unsafe { slice::from_raw_parts(input, wcslen(input)) };
    unsafe { convert(input, end, text, format, |format, text| match wide_decimal(format, text) {
        Ok(value) => value,
        Err(error) => {
            failure(error as i32);
            None
        }
    }) }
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
