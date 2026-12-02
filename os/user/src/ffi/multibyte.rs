//! Restartable and legacy character conversions for the built-in POSIX locale.

use core::ffi::{c_char, c_int};
use core::ptr;
use core::sync::atomic::{AtomicU32, Ordering};

use crate::{encoding::encode_wide, EILSEQ};

use super::wctype::{Wint, WEOF};

pub type Wchar = c_int;

#[repr(C)]
#[derive(Default)]
pub struct MbState {
    pending_high: u32,
}

const ERROR: usize = usize::MAX;
const INCOMPLETE: usize = usize::MAX - 1;

fn invalid_sequence() -> usize {
    super::failure(EILSEQ as c_int);
    ERROR
}

#[no_mangle]
pub extern "C" fn btowc(byte: c_int) -> Wint {
    u8::try_from(byte).map_or(WEOF, Wint::from)
}

#[no_mangle]
pub extern "C" fn wctob(wc: Wint) -> c_int {
    u8::try_from(wc).map_or(-1, c_int::from)
}

/// # Safety
/// A non-null state points to an initialized conversion state.
#[no_mangle]
pub unsafe extern "C" fn mbsinit(state: *const MbState) -> c_int {
    c_int::from(state.is_null() || unsafe { (*state).pending_high == 0 })
}

unsafe fn decode_character<T: From<u8>>(output: *mut T, input: *const c_char, count: usize) -> usize {
    if input.is_null() {
        return 0;
    }
    if count == 0 {
        return INCOMPLETE;
    }
    let byte = unsafe { input.cast::<u8>().read() };
    if !output.is_null() {
        unsafe { output.write(T::from(byte)) };
    }
    usize::from(byte != 0)
}

/// # Safety
/// Non-null input is readable for one byte if n is nonzero.
#[no_mangle]
pub unsafe extern "C" fn mbrlen(input: *const c_char, n: usize, _state: *mut MbState) -> usize {
    unsafe { decode_character(ptr::null_mut::<Wchar>(), input, n) }
}

/// # Safety
/// Non-null input is readable for one byte if n is nonzero. When a character
/// is converted, non-null output must be writable and aligned for Wchar.
#[no_mangle]
pub unsafe extern "C" fn mbrtowc(
    output: *mut Wchar, input: *const c_char, n: usize, _state: *mut MbState,
) -> usize {
    unsafe { decode_character(output, input, n) }
}

unsafe fn encode_character(output: *mut c_char, wc: Wchar) -> usize {
    let Some(byte) = encode_wide(wc) else { return invalid_sequence() };
    unsafe { output.cast::<u8>().write(byte) };
    1
}

/// # Safety
/// Non-null output must be writable for at least one byte.
#[no_mangle]
pub unsafe extern "C" fn wcrtomb(output: *mut c_char, wc: Wchar, _state: *mut MbState) -> usize {
    if output.is_null() { 1 } else { unsafe { encode_character(output, wc) } }
}

/// # Safety
/// Non-null input is readable for one byte if n is nonzero. A non-null
/// output is writable for one UTF-16 code unit.
#[no_mangle]
pub unsafe extern "C" fn mbrtoc16(
    output: *mut u16, input: *const c_char, n: usize, _state: *mut MbState,
) -> usize {
    unsafe { decode_character(output, input, n) }
}

/// # Safety
/// As for mbrtoc16, with a UTF-32 output code unit.
#[no_mangle]
pub unsafe extern "C" fn mbrtoc32(
    output: *mut u32, input: *const c_char, n: usize, _state: *mut MbState,
) -> usize {
    unsafe { decode_character(output, input, n) }
}

/// # Safety
/// Non-null output is writable for one byte and a non-null state is initialized
/// and exclusively accessible to this conversion.
#[no_mangle]
pub unsafe extern "C" fn c16rtomb(output: *mut c_char, unit: u16, state: *mut MbState) -> usize {
    static INTERNAL: AtomicU32 = AtomicU32::new(0);
    let unit = if output.is_null() { 0 } else { unit };
    let high = (0xd800..=0xdbff).contains(&unit);
    let next = if high { u32::from(unit) } else { 0 };
    let previous = if state.is_null() {
        INTERNAL.swap(next, Ordering::Relaxed)
    } else {
        unsafe { ptr::replace(&raw mut (*state).pending_high, next) }
    };
    if previous != 0 {
        // Every supplementary character is outside the single-byte locale.
        return invalid_sequence();
    }
    if high { return 0; }
    unsafe { wcrtomb(output, i32::from(unit), state) }
}

/// # Safety
/// A non-null output is writable for one byte.
#[no_mangle]
pub unsafe extern "C" fn c32rtomb(output: *mut c_char, unit: u32, state: *mut MbState) -> usize {
    unsafe { wcrtomb(output, unit as Wchar, state) }
}

// A null destination measures conversion without committing the source cursor.
unsafe fn convert<I: Copy, O: Copy>(
    output: *mut O,
    source: *mut *const I,
    input_limit: usize,
    capacity: usize,
    mapping: impl Fn(I) -> Option<(O, bool)>,
) -> usize {
    if source.is_null() {
        return 0;
    }
    let input = unsafe { source.read() };
    if input.is_null() {
        return 0;
    }
    let store = !output.is_null();
    let limit = if store { capacity.min(input_limit) } else { input_limit };
    for count in 0..limit {
        let current = unsafe { input.add(count) };
        let Some((value, end)) = mapping(unsafe { current.read() }) else {
            if store {
                unsafe { source.write(current) };
            }
            return invalid_sequence();
        };
        if store {
            unsafe { output.add(count).write(value) };
        }
        if end {
            if store {
                unsafe { source.write(ptr::null()) };
            }
            return count;
        }
    }
    if store {
        unsafe { source.write(input.add(limit)) };
    }
    limit
}

unsafe fn bytes_to_wide(
    output: *mut Wchar, source: *mut *const c_char, input_limit: usize, capacity: usize,
) -> usize {
    unsafe {
        convert(output, source, input_limit, capacity, |byte| {
            Some((Wchar::from(byte as u8), byte == 0))
        })
    }
}

unsafe fn wide_to_bytes(
    output: *mut c_char, source: *mut *const Wchar, input_limit: usize, capacity: usize,
) -> usize {
    unsafe {
        convert(output, source, input_limit, capacity, |wc| {
            encode_wide(wc).map(|byte| (byte as c_char, byte == 0))
        })
    }
}

/// # Safety
/// The source cursor is readable and writable, the input is readable through
/// NUL or the output limit. A null destination measures the full input.
/// Non-null output is writable and aligned for capacity elements.
#[no_mangle]
pub unsafe extern "C" fn mbsrtowcs(
    output: *mut Wchar, source: *mut *const c_char, capacity: usize, _state: *mut MbState,
) -> usize {
    unsafe { bytes_to_wide(output, source, usize::MAX, capacity) }
}

/// # Safety
/// As for mbsrtowcs, with input readable up to nmc bytes at most.
#[no_mangle]
pub unsafe extern "C" fn mbsnrtowcs(
    output: *mut Wchar, source: *mut *const c_char, nmc: usize, capacity: usize, _state: *mut MbState,
) -> usize {
    unsafe { bytes_to_wide(output, source, nmc, capacity) }
}

/// # Safety
/// The source cursor is readable and writable, the input is aligned and
/// readable through NUL or the output limit, and any destination is writable.
#[no_mangle]
pub unsafe extern "C" fn wcsrtombs(
    output: *mut c_char, source: *mut *const Wchar, capacity: usize, _state: *mut MbState,
) -> usize {
    unsafe { wide_to_bytes(output, source, usize::MAX, capacity) }
}

/// # Safety
/// As for wcsrtombs, with input readable up to nwc wide characters at most.
#[no_mangle]
pub unsafe extern "C" fn wcsnrtombs(
    output: *mut c_char, source: *mut *const Wchar, nwc: usize, capacity: usize, _state: *mut MbState,
) -> usize {
    unsafe { wide_to_bytes(output, source, nwc, capacity) }
}

unsafe fn legacy_decode(output: *mut Wchar, input: *const c_char, n: usize) -> c_int {
    let length = unsafe { decode_character(output, input, n) };
    if length == INCOMPLETE { -1 } else { length as c_int }
}

/// # Safety
/// Non-null input is readable for one byte if n is nonzero.
#[no_mangle]
pub unsafe extern "C" fn mblen(input: *const c_char, n: usize) -> c_int {
    unsafe { legacy_decode(ptr::null_mut(), input, n) }
}

/// # Safety
/// Pointers have the same requirements as those of mbrtowc.
#[no_mangle]
pub unsafe extern "C" fn mbtowc(output: *mut Wchar, input: *const c_char, n: usize) -> c_int {
    unsafe { legacy_decode(output, input, n) }
}

/// # Safety
/// Non-null output must be writable for at least one byte.
#[no_mangle]
pub unsafe extern "C" fn wctomb(output: *mut c_char, wc: Wchar) -> c_int {
    if output.is_null() { 0 } else { (unsafe { encode_character(output, wc) }) as c_int }
}

/// # Safety
/// Input must be readable through NUL or capacity, and any destination writable,
/// aligned and separate from the input.
#[no_mangle]
pub unsafe extern "C" fn mbstowcs(
    output: *mut Wchar, mut input: *const c_char, capacity: usize,
) -> usize {
    unsafe { bytes_to_wide(output, &mut input, usize::MAX, capacity) }
}

/// # Safety
/// Input must be aligned and readable through NUL or capacity, and any
/// destination writable and separate from the input.
#[no_mangle]
pub unsafe extern "C" fn wcstombs(
    output: *mut c_char, mut input: *const Wchar, capacity: usize,
) -> usize {
    unsafe { wide_to_bytes(output, &mut input, usize::MAX, capacity) }
}
