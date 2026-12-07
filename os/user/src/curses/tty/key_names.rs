//! Printable names for Curses key codes and locale characters.

use core::{ffi::{c_char, c_int}, ptr};

use crate::ffi::{btowc, iswcntrl, iswprint, wcrtomb, MbState, Wchar, Wint};

use super::{screen, wide::{CChar, COMPLEX_CHARACTERS}};
use super::super::input::{key_label, KEY_F0};

const fn ascii_names() -> [[u8; 3]; 128] {
    let mut names = [[0; 3]; 128];
    let mut byte = 0;
    while byte < names.len() {
        names[byte] = if byte < 32 || byte == 127 {
            [b'^', byte as u8 ^ 0x40, 0]
        } else {
            [byte as u8, 0, 0]
        };
        byte += 1;
    }
    names
}

static ASCII: [[u8; 3]; 128] = ascii_names();
const UNKNOWN: &core::ffi::CStr = c"UNKNOWN KEY";

// Curses calls on a screen, including functions returning scratch strings,
// are serialized by the caller.
static mut KEY_TEXT: [u8; 10] = [0; 10];
static mut WIDE_TEXT: [Wchar; COMPLEX_CHARACTERS + 1] = [0; COMPLEX_CHARACTERS + 1];

fn ascii(byte: u8) -> &'static [u8] {
    let bytes = &ASCII[usize::from(byte)];
    let size = if bytes[1] == 0 { 1 } else { 2 };
    &bytes[..size]
}

unsafe fn name(bytes: &[u8]) -> *mut c_char {
    let text = ptr::addr_of_mut!(KEY_TEXT).cast::<u8>();
    unsafe {
        ptr::copy_nonoverlapping(bytes.as_ptr(), text, bytes.len());
        text.add(bytes.len()).write(0);
    }
    text.cast()
}

fn ascii_name(byte: u8) -> *mut c_char {
    ASCII[usize::from(byte)].as_ptr().cast_mut().cast()
}

fn byte_prints(byte: u8) -> bool {
    iswprint(btowc(c_int::from(byte))) != 0
}

#[no_mangle]
pub unsafe extern "C" fn unctrl(cell: u32) -> *mut c_char {
    let byte = cell as u8;
    if byte < 128 {
        return ascii_name(byte);
    }
    if byte_prints(byte) {
        return unsafe { name(&[byte]) };
    }
    let suffix = ascii(byte & 0x7f);
    let mut meta = [b'M', b'-', 0, 0];
    meta[2..2 + suffix.len()].copy_from_slice(suffix);
    unsafe { name(&meta[..2 + suffix.len()]) }
}

#[no_mangle]
pub unsafe extern "C" fn keyname(key: c_int) -> *mut c_char {
    if let Ok(byte) = u8::try_from(key) {
        if byte < 128 {
            return ascii_name(byte);
        }
        if byte_prints(byte) {
            return unsafe { name(&[byte]) };
        }
        if unsafe { screen() }.is_some_and(|screen| screen.meta_input == Some(true)) {
            let suffix = ascii(byte & 0x7f);
            let mut meta = [b'-', 0, 0];
            meta[1..1 + suffix.len()].copy_from_slice(suffix);
            return unsafe { name(&meta[..1 + suffix.len()]) };
        }
    } else if let Some(label) = key_label(key) {
        return label.as_ptr().cast_mut().cast();
    } else if (KEY_F0..KEY_F0 + 64).contains(&key) {
        let number = (key - KEY_F0) as u8;
        let mut label = *b"KEY_F(00)";
        if number < 10 {
            label[6] = b'0' + number;
            label[7] = b')';
            return unsafe { name(&label[..8]) };
        }
        label[6] = b'0' + number / 10;
        label[7] = b'0' + number % 10;
        return unsafe { name(&label) };
    }
    UNKNOWN.as_ptr().cast_mut()
}

fn wide_control(character: Wchar, bytes: &mut [u8; 3]) -> Option<&[u8]> {
    match character {
        0..=31 | 127 => Some(ascii(character as u8)),
        0x80..=0x9f if iswcntrl(character as Wint) != 0 => {
            *bytes = [b'~', b'^', b'@' + (character as u8 & 31)];
            Some(bytes)
        }
        _ => None,
    }
}

#[no_mangle]
pub unsafe extern "C" fn key_name(character: Wchar) -> *mut c_char {
    let mut controls = [0; 3];
    if let Some(bytes) = wide_control(character, &mut controls) {
        return unsafe { name(bytes) };
    }
    if iswprint(character as Wint) != 0 {
        let mut bytes = [0u8; 4];
        let mut state = MbState::default();
        let length = unsafe { wcrtomb(bytes.as_mut_ptr().cast(), character, &mut state) };
        return bytes.get(..length).map_or(ptr::null_mut(), |bytes| unsafe { name(bytes) });
    }
    UNKNOWN.as_ptr().cast_mut()
}

#[no_mangle]
pub unsafe extern "C" fn wunctrl(input: *const CChar) -> *mut Wchar {
    let Some(input) = (unsafe { input.as_ref() }) else { return ptr::null_mut() };
    let characters = input.characters();
    let mut controls = [0; 3];
    let result = ptr::addr_of_mut!(WIDE_TEXT).cast::<Wchar>();
    if let Some(bytes) = wide_control(characters.first().copied().unwrap_or(0), &mut controls) {
        for (index, &byte) in bytes.iter().enumerate() {
            unsafe { result.add(index).write(Wchar::from(byte)) };
        }
        unsafe { result.add(bytes.len()).write(0) };
    } else {
        if !characters.iter().all(|&value| iswprint(value as Wint) != 0) {
            return ptr::null_mut();
        }
        unsafe {
            ptr::copy_nonoverlapping(characters.as_ptr(), result, characters.len());
            result.add(characters.len()).write(0);
        }
    }
    result
}
