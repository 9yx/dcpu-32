//! Restartable and legacy character conversions for the selected LC_CTYPE.

use core::ffi::{c_char, c_int};
use core::ptr;
use core::sync::atomic::{AtomicU32, Ordering};

use crate::{encoding::multibyte::{decode, encode}, EILSEQ};

use super::{locale::uses_utf8, wctype::{Wint, WEOF}};

pub type Wchar = c_int;

#[repr(transparent)]
#[derive(Default)]
pub struct MbState {
    value: u32,
}

const ERROR: usize = usize::MAX;
const INCOMPLETE: usize = usize::MAX - 1;
const SURROGATE_PENDING: usize = usize::MAX - 2;
const SURROGATE: u32 = 1 << 31;

fn invalid_sequence() -> usize {
    super::failure(EILSEQ as c_int);
    ERROR
}

#[no_mangle]
pub extern "C" fn btowc(byte: c_int) -> Wint {
    u8::try_from(byte).ok()
        .filter(|byte| byte.is_ascii() || !uses_utf8())
        .map_or(WEOF, Wint::from)
}

#[no_mangle]
pub extern "C" fn wctob(wc: Wint) -> c_int {
    u8::try_from(wc).ok()
        .filter(|byte| byte.is_ascii() || !uses_utf8())
        .map_or(-1, c_int::from)
}

#[no_mangle]
pub unsafe extern "C" fn mbsinit(state: *const MbState) -> c_int {
    c_int::from(state.is_null() || unsafe { (*state).value == 0 })
}

// NULL conversion states are private to each interface. Explicit states can
// be shared by successive calls as specified by the C API.
unsafe fn with_state<T>(
    state: *mut MbState, internal: &AtomicU32, commit: bool, action: impl FnOnce(&mut u32) -> T,
) -> T {
    let mut value = if state.is_null() {
        internal.load(Ordering::Relaxed)
    } else {
        unsafe { (*state).value }
    };
    let result = action(&mut value);
    if commit {
        if state.is_null() {
            internal.store(value, Ordering::Relaxed);
        } else {
            unsafe { (*state).value = value };
        }
    }
    result
}

unsafe fn decode_character<T>(
    output: *mut T, input: *const c_char, count: usize, state: &mut u32,
    map: impl FnOnce(char, &mut u32) -> T,
) -> usize {
    let (output, input, count) = if input.is_null() {
        (ptr::null_mut(), c"".as_ptr(), 1)
    } else {
        (output, input, count)
    };
    let mut consumed = 0;
    match decode(uses_utf8(), state, || {
        if consumed == count {
            return Ok(None);
        }
        let byte = unsafe { input.cast::<u8>().add(consumed).read() };
        consumed += 1;
        Ok(Some(byte))
    }) {
        Ok(Some(character)) => {
            let value = map(character, state);
            if !output.is_null() {
                unsafe { output.write(value) };
            }
            if character == '\0' { 0 } else { consumed }
        }
        Ok(None) => INCOMPLETE,
        Err(_) => invalid_sequence(),
    }
}

#[no_mangle]
pub unsafe extern "C" fn mbrlen(input: *const c_char, n: usize, state: *mut MbState) -> usize {
    static INTERNAL: AtomicU32 = AtomicU32::new(0);
    unsafe {
        with_state(state, &INTERNAL, true, |state| {
            decode_character(ptr::null_mut(), input, n, state, |_, _| ())
        })
    }
}

#[no_mangle]
pub unsafe extern "C" fn mbrtowc(
    output: *mut Wchar, input: *const c_char, n: usize, state: *mut MbState,
) -> usize {
    static INTERNAL: AtomicU32 = AtomicU32::new(0);
    unsafe {
        with_state(state, &INTERNAL, true, |state| {
            decode_character(output, input, n, state, |character, _| character as Wchar)
        })
    }
}

unsafe fn encode_character(output: *mut c_char, wc: Wchar) -> usize {
    let mut buffer = [0; 4];
    let Some(bytes) = encode(uses_utf8(), wc, &mut buffer) else { return invalid_sequence() };
    unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), output.cast::<u8>(), bytes.len()) };
    bytes.len()
}

#[no_mangle]
pub unsafe extern "C" fn wcrtomb(output: *mut c_char, wc: Wchar, state: *mut MbState) -> usize {
    if output.is_null() {
        if !state.is_null() {
            unsafe { (*state).value = 0 };
        }
        1
    } else {
        unsafe { encode_character(output, wc) }
    }
}

#[no_mangle]
pub unsafe extern "C" fn mbrtoc16(
    output: *mut u16, input: *const c_char, n: usize, state: *mut MbState,
) -> usize {
    static INTERNAL: AtomicU32 = AtomicU32::new(0);
    unsafe {
        with_state(state, &INTERNAL, true, |state| {
            if *state & SURROGATE != 0 {
                if !output.is_null() && !input.is_null() {
                    output.write(*state as u16);
                }
                *state = 0;
                return SURROGATE_PENDING;
            }
            decode_character(output, input, n, state, |character, state| {
                let mut units = [0; 2];
                if character.encode_utf16(&mut units).len() == 2 {
                    *state = SURROGATE | u32::from(units[1]);
                }
                units[0]
            })
        })
    }
}

#[no_mangle]
pub unsafe extern "C" fn mbrtoc32(
    output: *mut u32, input: *const c_char, n: usize, state: *mut MbState,
) -> usize {
    static INTERNAL: AtomicU32 = AtomicU32::new(0);
    unsafe {
        with_state(state, &INTERNAL, true, |state| {
            decode_character(output, input, n, state, |character, _| character as u32)
        })
    }
}

#[no_mangle]
pub unsafe extern "C" fn c16rtomb(output: *mut c_char, unit: u16, state: *mut MbState) -> usize {
    static INTERNAL: AtomicU32 = AtomicU32::new(0);
    unsafe {
        with_state(state, &INTERNAL, true, |state| {
            let previous = core::mem::take(state);
            if output.is_null() {
                return if previous == 0 { 1 } else { invalid_sequence() };
            }
            if previous != 0 {
                let high = previous as u16;
                if !(0xd800..=0xdbff).contains(&high) || !(0xdc00..=0xdfff).contains(&unit) {
                    return invalid_sequence();
                }
                let scalar = 0x10000 + (u32::from(high - 0xd800) << 10) + u32::from(unit - 0xdc00);
                return encode_character(output, scalar as Wchar);
            }
            if (0xd800..=0xdbff).contains(&unit) {
                *state = SURROGATE | u32::from(unit);
                return 0;
            }
            encode_character(output, Wchar::from(unit))
        })
    }
}

#[no_mangle]
pub unsafe extern "C" fn c32rtomb(output: *mut c_char, unit: u32, state: *mut MbState) -> usize {
    unsafe { wcrtomb(output, unit as Wchar, state) }
}

// Measuring a conversion leaves both the source cursor and conversion state intact.
unsafe fn bytes_to_wide(
    output: *mut Wchar, source: *mut *const c_char, input_limit: usize, capacity: usize,
    state: &mut u32,
) -> usize {
    if source.is_null() {
        return 0;
    }
    let input = unsafe { source.read() }.cast::<u8>();
    if input.is_null() {
        return 0;
    }
    let store = !output.is_null();
    let utf8 = uses_utf8();
    let mut consumed = 0;
    let mut written = 0;
    while consumed < input_limit && (!store || written < capacity) {
        let start = consumed;
        let result = decode(utf8, state, || {
            if consumed == input_limit {
                return Ok(None);
            }
            let byte = unsafe { input.add(consumed).read() };
            consumed += 1;
            Ok(Some(byte))
        });
        match result {
            Ok(Some(character)) => {
                if store {
                    unsafe { output.add(written).write(character as Wchar) };
                }
                if character == '\0' {
                    if store {
                        unsafe { source.write(ptr::null()) };
                    }
                    return written;
                }
                written += 1;
            }
            Ok(None) => break,
            Err(_) => {
                if store {
                    unsafe { source.write(input.add(start).cast()) };
                }
                return invalid_sequence();
            }
        }
    }
    if store {
        unsafe { source.write(input.add(consumed).cast()) };
    }
    written
}

unsafe fn wide_to_bytes(
    output: *mut c_char, source: *mut *const Wchar, input_limit: usize, capacity: usize,
) -> usize {
    if source.is_null() {
        return 0;
    }
    let input = unsafe { source.read() };
    if input.is_null() {
        return 0;
    }
    let store = !output.is_null();
    let utf8 = uses_utf8();
    let mut written = 0;
    let mut consumed = 0;
    let mut buffer = [0; 4];
    while consumed < input_limit && (!store || written < capacity) {
        let character = unsafe { input.add(consumed).read() };
        let Some(bytes) = encode(utf8, character, &mut buffer) else {
            if store {
                unsafe { source.write(input.add(consumed)) };
            }
            return invalid_sequence();
        };
        if store {
            if bytes.len() > capacity - written {
                break;
            }
            unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), output.cast::<u8>().add(written), bytes.len()) };
        }
        if character == 0 {
            if store {
                unsafe { source.write(ptr::null()) };
            }
            return written;
        }
        written += bytes.len();
        consumed += 1;
    }
    if store {
        unsafe { source.write(input.add(consumed)) };
    }
    written
}

#[no_mangle]
pub unsafe extern "C" fn mbsrtowcs(
    output: *mut Wchar, source: *mut *const c_char, capacity: usize, state: *mut MbState,
) -> usize {
    static INTERNAL: AtomicU32 = AtomicU32::new(0);
    unsafe {
        with_state(state, &INTERNAL, !output.is_null(), |state| {
            bytes_to_wide(output, source, usize::MAX, capacity, state)
        })
    }
}

#[no_mangle]
pub unsafe extern "C" fn mbsnrtowcs(
    output: *mut Wchar, source: *mut *const c_char, nmc: usize, capacity: usize, state: *mut MbState,
) -> usize {
    static INTERNAL: AtomicU32 = AtomicU32::new(0);
    unsafe {
        with_state(state, &INTERNAL, !output.is_null(), |state| {
            bytes_to_wide(output, source, nmc, capacity, state)
        })
    }
}

#[no_mangle]
pub unsafe extern "C" fn wcsrtombs(
    output: *mut c_char, source: *mut *const Wchar, capacity: usize, _state: *mut MbState,
) -> usize {
    unsafe { wide_to_bytes(output, source, usize::MAX, capacity) }
}

#[no_mangle]
pub unsafe extern "C" fn wcsnrtombs(
    output: *mut c_char, source: *mut *const Wchar, nwc: usize, capacity: usize, _state: *mut MbState,
) -> usize {
    unsafe { wide_to_bytes(output, source, nwc, capacity) }
}

unsafe fn legacy_decode(output: *mut Wchar, input: *const c_char, n: usize) -> c_int {
    let length = unsafe { decode_character(output, input, n, &mut 0, |character, _| character as Wchar) };
    if length == INCOMPLETE { -1 } else { length as c_int }
}

#[no_mangle]
pub unsafe extern "C" fn mblen(input: *const c_char, n: usize) -> c_int {
    unsafe { legacy_decode(ptr::null_mut(), input, n) }
}

#[no_mangle]
pub unsafe extern "C" fn mbtowc(output: *mut Wchar, input: *const c_char, n: usize) -> c_int {
    unsafe { legacy_decode(output, input, n) }
}

#[no_mangle]
pub unsafe extern "C" fn wctomb(output: *mut c_char, wc: Wchar) -> c_int {
    if output.is_null() { 0 } else { (unsafe { encode_character(output, wc) }) as c_int }
}

#[no_mangle]
pub unsafe extern "C" fn mbstowcs(
    output: *mut Wchar, mut input: *const c_char, capacity: usize,
) -> usize {
    unsafe { bytes_to_wide(output, &mut input, usize::MAX, capacity, &mut 0) }
}

#[no_mangle]
pub unsafe extern "C" fn wcstombs(
    output: *mut c_char, mut input: *const Wchar, capacity: usize,
) -> usize {
    unsafe { wide_to_bytes(output, &mut input, usize::MAX, capacity) }
}
