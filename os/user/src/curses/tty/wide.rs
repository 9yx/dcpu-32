//! Wide Curses ABI and adaptation to the screen model.

use core::{ffi::{c_int, c_short, c_void}, ptr};

use crate::ffi::{iswcntrl, wcrtomb, wcwidth, wctob, MbState, Wchar, Wint};

use super::{
    color::{pair_bits, pair_number, window_pair}, echo_input, line::{read_value, InputValue},
    cells_mut, edit_window, echo_edit, screen, status,
    Cell, wmove, Window, ATTRIBUTES, ERR, OK,
};
use super::super::screen::{logical_cell, WIDE_LEAD};

const KEY_CODE_YES: c_int = 0x100;
pub(super) use super::super::screen::COMPLEX_CHARACTERS;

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

    pub(super) fn from_display(cell: Cell) -> Self {
        if cell.is_wide() {
            Self { characters: cell.text.map(|code| code as Wchar),
                attributes: cell.packed & ATTRIBUTES, pair: pair_number(cell.packed) }
        } else {
            Self::from_cell(cell.packed)
        }
    }

    pub(super) fn to_cell(self) -> Result<Option<Cell>, ()> {
        if !window_pair(self.pair) {
            return Err(());
        }
        if self.characters[0] == 0 {
            return Ok(None);
        }
        let packed = (self.attributes & ATTRIBUTES) | pair_bits(self.pair);
        let byte = wctob(self.characters[0] as Wint);
        if self.characters[1] == 0 && (0..128).contains(&byte) {
            return Ok(Some(Cell::narrow(packed | byte as u32)));
        }
        let width = wcwidth(self.characters[0]);
        if !matches!(width, 1 | 2) || self.characters()[1..].iter().any(|&wc| wcwidth(wc) != 0) {
            return Err(());
        }
        let packed = packed | if width == 2 { WIDE_LEAD } else { 0 };
        Ok(Some(Cell { packed, text: self.characters.map(|wc| wc as u32) }))
    }

    fn background(self, old: Cell) -> Option<Cell> {
        if !window_pair(self.pair) { return None; }
        let packed = (self.attributes & ATTRIBUTES) | pair_bits(self.pair);
        let first = self.characters[0];
        if first == 0 {
            return Some(Cell::narrow(packed | u32::from(b' ')));
        }
        match wcwidth(first) {
            0 => {
                let marks = self.characters();
                marks.iter().all(|&wc| wcwidth(wc) == 0)
                    .then(|| Cell::narrow(packed).with_glyph(combine(old, marks)))
            }
            1 => self.to_cell().ok().flatten(),
            _ => None,
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn wbkgrndset(window: *mut Window, input: *const CChar) {
    let (Some(window), Some(input)) = (unsafe { window.as_mut() }, unsafe { input.as_ref() }) else { return };
    if let Some(background) = input.background(window.grid.background) {
        window.change_background(background, false);
    }
}

#[no_mangle]
pub unsafe extern "C" fn wbkgrnd(window: *mut Window, input: *const CChar) -> c_int {
    let Some(input) = (unsafe { input.as_ref() }) else { return ERR };
    unsafe { edit_window(window, |win| {
        let Some(background) = input.background(win.grid.background) else { return ERR };
        win.change_background(background, true);
        OK
    }) }
}

#[no_mangle]
pub unsafe extern "C" fn wgetbkgrnd(window: *mut Window, output: *mut CChar) -> c_int {
    let (Some(window), Some(output)) = (unsafe { window.as_ref() }, unsafe { output.as_mut() }) else {
        return ERR;
    };
    let background = window.grid.background;
    *output = CChar::from_display(background);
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

pub(super) fn combine(mut cell: Cell, marks: &[Wchar]) -> Cell {
    if marks.is_empty() { return cell; }
    cell.text[0] = cell.character();
    cell.packed &= !0xff;
    let next = cell.text.iter().position(|&wc| wc == 0).unwrap_or(COMPLEX_CHARACTERS);
    for (slot, &wc) in cell.text[next..].iter_mut().zip(marks) {
        *slot = wc as u32;
    }
    cell
}

pub(super) fn append_marks(window: &mut Window, row: usize, col: usize, marks: &[Wchar]) -> Result<Option<Cell>, ()> {
    let grid = window.grid;
    let cells = unsafe { cells_mut(window.cells, grid) };
    let line = &cells[grid.row_range(row)];
    let background = grid.background;
    let col = col - usize::from(logical_cell(line, col, background).is_trail());
    let previous = logical_cell(line, col, background);
    let base = previous.character();
    if !matches!(wcwidth(base as Wchar), 1 | 2) || previous.packed & super::A_ALTCHARSET != 0
        || marks.iter().any(|&wc| wcwidth(wc) != 0)
    {
        return Err(());
    }
    let target = combine(previous, marks);
    if target == previous {
        return Ok(None);
    }
    grid.write_cell(cells, row, col, target);
    window.changed(row..row + 1);
    Ok(Some(previous))
}

pub(super) fn put(window: &mut Window, value: CChar) -> c_int {
    if value.characters[0] != 0 && wcwidth(value.characters[0]) == 0 {
        let grid = window.grid;
        return status(append_marks(window, grid.row, grid.col.saturating_sub(1), value.characters()).is_ok());
    }
    let cell = match value.to_cell() {
        Ok(Some(cell)) => cell,
        Ok(None) => return OK,
        Err(()) => return ERR,
    };
    if cell.is_wide() {
        return window.put_display(cell);
    }
    let packed = cell.packed;
    match packed as u8 {
        8 | 9 | 10 | 13 | 32..=126 => window.put(packed),
        control @ (0..=31 | 127) => {
            let attributes = packed & !0xff;
            if window.put(u32::from(b'^') | attributes) == ERR {
                return ERR;
            }
            window.put(u32::from(control ^ 0x40) | attributes)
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
    put(window, value)
}

#[no_mangle]
pub unsafe extern "C" fn wins_wch(window: *mut Window, input: *const CChar) -> c_int {
    let Some(value) = (unsafe { input.as_ref() }) else {
        return ERR;
    };
    unsafe { edit_window(window, |win| match value.to_cell() {
        Ok(Some(cell)) => win.insert_display(cell),
        Ok(None) => OK,
        Err(()) => ERR,
    }) }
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
                if put(win, CChar::new(character, 0, 0)) == ERR {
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
    unsafe { output.write(CChar::from_display(window.cell_at_cursor())) };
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
