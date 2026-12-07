//! Wide Curses ABI and adaptation to the byte-cell screen.

use core::{ffi::{c_int, c_short, c_void}, ptr};

use crate::ffi::{iswcntrl, wcrtomb, wcwidth, wctob, MbState, Wchar, Wint};

use super::{
    color::{pair_bits, pair_number, window_pair}, echo_input, line::{read_value, InputValue},
    edit_window, echo_edit, screen, status, wbkgd, wbkgdset,
    winsch, wmove, Window, ATTRIBUTES, ERR, OK,
};

const KEY_CODE_YES: c_int = 0x100;
pub(super) const COMPLEX_CHARACTERS: usize = 6;

#[derive(Clone, Copy)]
#[repr(C)]
pub struct CChar {
    characters: [Wchar; COMPLEX_CHARACTERS],
    attributes: u32,
    pair: c_short,
}

impl CChar {
    pub(super) fn characters(&self) -> &[Wchar] {
        let length = self.characters.iter().position(|&wc| wc == 0).unwrap_or(self.characters.len());
        &self.characters[..length]
    }

    pub(super) const fn new(character: Wchar, attributes: u32, pair: c_short) -> Self {
        Self { characters: [character, 0, 0, 0, 0, 0], attributes, pair }
    }

    pub(super) fn from_cell(cell: u32) -> Self {
        Self::new(Wchar::from(cell as u8), cell & ATTRIBUTES, pair_number(cell))
    }

    pub(super) fn to_cell(self) -> Result<Option<u32>, ()> {
        if self.characters[0] == 0 {
            return Ok(None);
        }
        let byte = wctob(self.characters[0] as Wint);
        if !window_pair(self.pair) || self.characters[1] != 0 || byte == -1 {
            return Err(());
        }
        Ok(Some(byte as u32 | (self.attributes & ATTRIBUTES) | pair_bits(self.pair)))
    }

    fn background(self) -> Option<u32> {
        let byte = wctob(self.characters[0] as Wint);
        (window_pair(self.pair) && self.characters[1] == 0 && matches!(byte, 0 | 32..=126))
            .then_some(byte as u32 | (self.attributes & ATTRIBUTES) | pair_bits(self.pair))
    }
}

#[no_mangle]
pub unsafe extern "C" fn wbkgrndset(window: *mut Window, input: *const CChar) {
    if let Some(background) = unsafe { input.as_ref() }.and_then(|cell| cell.background()) {
        unsafe { wbkgdset(window, background) };
    }
}

#[no_mangle]
pub unsafe extern "C" fn wbkgrnd(window: *mut Window, input: *const CChar) -> c_int {
    let Some(background) = unsafe { input.as_ref() }.and_then(|cell| cell.background()) else {
        return ERR;
    };
    unsafe { wbkgd(window, background) }
}

#[no_mangle]
pub unsafe extern "C" fn wgetbkgrnd(window: *mut Window, output: *mut CChar) -> c_int {
    let (Some(window), Some(output)) = (unsafe { window.as_ref() }, unsafe { output.as_mut() }) else {
        return ERR;
    };
    let background = window.grid.background;
    *output = CChar::from_cell(background);
    OK
}

#[no_mangle]
pub unsafe extern "C" fn setcchar(
    output: *mut CChar, characters: *const Wchar, attributes: u32, pair: c_short,
    options: *const c_void,
) -> c_int {
    if output.is_null() || characters.is_null() || pair < 0 || !options.is_null() {
        return ERR;
    }
    let first = unsafe { characters.read() };
    let control = first != 0 && iswcntrl(first as Wint) != 0;
    if first != 0 && !control && wcwidth(first) < 0 {
        return ERR;
    }
    let mut value = CChar::new(first, attributes, pair);
    if first != 0 {
        for index in 1.. {
            let character = unsafe { characters.add(index).read() };
            if character == 0 {
                break;
            }
            if control || wcwidth(character) != 0 {
                return ERR;
            }
            if let Some(slot) = value.characters.get_mut(index) {
                *slot = character;
            }
        }
    }
    unsafe { output.write(value) };
    OK
}

#[no_mangle]
pub unsafe extern "C" fn getcchar(
    input: *const CChar, characters: *mut Wchar, attributes: *mut u32, pair: *mut c_short,
    options: *mut c_void,
) -> c_int {
    if input.is_null() || !options.is_null() {
        return ERR;
    }
    let value = unsafe { input.read() };
    let text = value.characters();
    if characters.is_null() {
        return (text.len() + 1) as c_int;
    }
    if attributes.is_null() || pair.is_null() {
        return ERR;
    }
    unsafe {
        ptr::copy_nonoverlapping(text.as_ptr(), characters, text.len());
        characters.add(text.len()).write(0);
        attributes.write(value.attributes);
        pair.write(value.pair);
    }
    OK
}

fn put(window: &mut Window, character: Wchar, attributes: u32) -> c_int {
    let byte = wctob(character as Wint);
    match byte {
        8 | 9 | 10 | 13 | 32..=126 => window.put(byte as u32 | attributes),
        0..=31 | 127 => {
            if window.put(u32::from(b'^') | attributes) == ERR {
                return ERR;
            }
            window.put((byte as u32 ^ 0x40) | attributes)
        }
        _ => ERR,
    }
}

#[no_mangle]
pub unsafe extern "C" fn wadd_wch(window: *mut Window, input: *const CChar) -> c_int {
    unsafe { edit_window(window, |win| put_complex(win, input)) }
}

pub(super) unsafe fn put_complex(window: &mut Window, input: *const CChar) -> c_int {
    if input.is_null() {
        return ERR;
    }
    let value = unsafe { input.read() };
    if !window_pair(value.pair) || value.characters[1] != 0 {
        return ERR;
    }
    if value.characters[0] == 0 {
        return OK;
    }
    put(window, value.characters[0], (value.attributes & ATTRIBUTES) | pair_bits(value.pair))
}

#[no_mangle]
pub unsafe extern "C" fn wins_wch(window: *mut Window, input: *const CChar) -> c_int {
    let Some(value) = (unsafe { input.as_ref() }) else {
        return ERR;
    };
    if window.is_null() || !window_pair(value.pair) || value.characters[1] != 0 {
        return ERR;
    }
    if value.characters[0] == 0 {
        return OK;
    }
    let byte = wctob(value.characters[0] as Wint);
    if byte == -1 {
        return ERR;
    }
    unsafe { winsch(window, byte as u32 | (value.attributes & ATTRIBUTES) | pair_bits(value.pair)) }
}

#[no_mangle]
pub unsafe extern "C" fn mvwins_wch(
    window: *mut Window, row: c_int, col: c_int, input: *const CChar,
) -> c_int {
    if unsafe { wmove(window, row, col) } == ERR {
        return ERR;
    }
    unsafe { wins_wch(window, input) }
}

#[no_mangle]
pub unsafe extern "C" fn waddnwstr(
    window: *mut Window, characters: *const Wchar, count: c_int,
) -> c_int {
    if characters.is_null() {
        return ERR;
    }
    unsafe {
        edit_window(window, |win| {
            for index in 0..usize::try_from(count).unwrap_or(usize::MAX) {
                let character = characters.add(index).read();
                if character == 0 {
                    break;
                }
                if put(win, character, 0) == ERR {
                    return ERR;
                }
            }
            OK
        })
    }
}

#[no_mangle]
pub unsafe extern "C" fn win_wch(window: *mut Window, output: *mut CChar) -> c_int {
    let Some(window) = (unsafe { window.as_ref() }) else {
        return ERR;
    };
    if output.is_null() {
        return ERR;
    }
    unsafe { output.write(CChar::from_cell(window.cursor_line(1)[0])) };
    OK
}

#[no_mangle]
pub unsafe extern "C" fn wget_wch(window: *mut Window, output: *mut Wint) -> c_int {
    if output.is_null() {
        return ERR;
    }
    let Some(input) = (unsafe { read_value(window) }) else {
        return ERR;
    };
    unsafe { echo_input(window, &input) };
    match input {
        InputValue::Character { code, .. } => {
            unsafe { output.write(code as Wint) };
            OK
        }
        InputValue::Key(value) => {
            unsafe { output.write(value as Wint) };
            KEY_CODE_YES
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn unget_wch(character: Wchar) -> c_int {
    let Some(screen) = (unsafe { screen() }) else { return ERR };
    let mut bytes = [0u8; 4];
    let mut state = MbState::default();
    let length = unsafe { wcrtomb(bytes.as_mut_ptr().cast(), character, &mut state) };
    status(bytes.get(..length).is_some_and(|bytes| screen.input.push_bytes(bytes)))
}

#[no_mangle]
pub unsafe extern "C" fn mvwadd_wch(
    window: *mut Window, row: c_int, col: c_int, input: *const CChar,
) -> c_int {
    if unsafe { wmove(window, row, col) } == ERR { ERR } else { unsafe { wadd_wch(window, input) } }
}

#[no_mangle]
pub unsafe extern "C" fn mvwaddnwstr(
    window: *mut Window, row: c_int, col: c_int, characters: *const Wchar, count: c_int,
) -> c_int {
    if unsafe { wmove(window, row, col) } == ERR { ERR } else { unsafe { waddnwstr(window, characters, count) } }
}

#[no_mangle]
pub unsafe extern "C" fn mvwin_wch(
    window: *mut Window, row: c_int, col: c_int, output: *mut CChar,
) -> c_int {
    if unsafe { wmove(window, row, col) } == ERR { ERR } else { unsafe { win_wch(window, output) } }
}

#[no_mangle]
pub unsafe extern "C" fn mvwget_wch(
    window: *mut Window, row: c_int, col: c_int, output: *mut Wint,
) -> c_int {
    if unsafe { wmove(window, row, col) } == ERR { ERR } else { unsafe { wget_wch(window, output) } }
}

#[no_mangle]
pub unsafe extern "C" fn wecho_wchar(window: *mut Window, input: *const CChar) -> c_int {
    unsafe { echo_edit(window, |win| put_complex(win, input)) }
}
