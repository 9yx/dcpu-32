//! Read a single window line, clipped at both the window edge and the caller's limit.
use core::{ffi::{c_char, c_int}, ptr, slice};

use crate::ffi::{MbState, Wchar, wcrtomb};

use super::{wmove, CChar, Cell, Window, ERR, OK};
use super::super::screen::logical_cell;

impl Window {
    fn cursor_line(&self) -> &[Cell] {
        let line = self.grid.row_range(self.grid.row);
        unsafe { slice::from_raw_parts(self.cells.add(line.start), line.len()) }
    }

    fn first_character(&self, row: &[Cell]) -> usize {
        let col = self.grid.col;
        col - usize::from(logical_cell(row, col, self.grid.background).is_trail())
    }

    fn line_characters(&self) -> impl Iterator<Item = Cell> + '_ {
        let row = self.cursor_line();
        let start = self.first_character(row);
        (start..row.len()).map(move |col| logical_cell(row, col, self.grid.background))
            .filter(|cell| !cell.is_trail())
    }

    pub(super) fn cell_at_cursor(&self) -> Cell {
        let row = self.cursor_line();
        logical_cell(row, self.first_character(row), self.grid.background)
    }
}

unsafe fn extract<T>(
    window: *const Window, output: *mut T, count: c_int, convert: impl Fn(Cell) -> T,
) -> Option<c_int> {
    let window = unsafe { window.as_ref() }?;
    if output.is_null() {
        return None;
    }
    let maximum = usize::try_from(count).unwrap_or(usize::MAX);
    let mut length = 0;
    for cell in window.line_characters().take(maximum) {
        unsafe { output.add(length).write(convert(cell)) };
        length += 1;
    }
    unsafe { output.add(length).write(convert(Cell::narrow(0))) };
    Some(length as c_int)
}

#[no_mangle]
pub unsafe extern "C" fn winch(window: *mut Window) -> u32 {
    unsafe { window.as_ref() }.map_or(ERR as u32, |window| window.cell_at_cursor().legacy())
}

#[no_mangle]
pub unsafe extern "C" fn mvwinch(window: *mut Window, row: c_int, col: c_int) -> u32 {
    if unsafe { wmove(window, row, col) } == ERR {
        return ERR as u32;
    }
    unsafe { winch(window) }
}

#[no_mangle]
pub unsafe extern "C" fn winchnstr(window: *mut Window, output: *mut u32, count: c_int) -> c_int {
    unsafe { extract(window, output, count, Cell::legacy) }.map_or(ERR, |_| OK)
}

#[no_mangle]
pub unsafe extern "C" fn win_wchnstr(window: *mut Window, output: *mut CChar, count: c_int) -> c_int {
    unsafe { extract(window, output, count, CChar::from_display) }.map_or(ERR, |_| OK)
}

#[no_mangle]
pub unsafe extern "C" fn winnstr(window: *mut Window, output: *mut c_char, count: c_int) -> c_int {
    let Some(window) = (unsafe { window.as_ref() }) else { return ERR };
    if output.is_null() || count == 0 {
        return ERR;
    }
    let limit = usize::try_from(count).unwrap_or(usize::MAX);
    let mut length = 0;
    let mut ok = true;
    let mut state = MbState::default();
    'cells: for cell in window.line_characters() {
        if length == limit {
            break;
        }
        if !cell.is_wide() {
            unsafe { output.add(length).write(cell.packed as u8 as c_char) };
            length += 1;
            continue;
        }
        for code in cell.text.into_iter().take_while(|&code| code != 0) {
            if length == limit {
                break 'cells;
            }
            let mut buffer = [0; 4];
            let size = unsafe { wcrtomb(buffer.as_mut_ptr().cast(), code as Wchar, &mut state) };
            let Some(bytes) = buffer.get(..size) else {
                ok = false;
                break 'cells;
            };
            if size > limit - length {
                ok = length != 0;
                break 'cells;
            }
            unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), output.add(length).cast(), size) };
            length += size;
        }
    }
    unsafe { output.add(length).write(0) };
    if ok { length as c_int } else { ERR }
}

#[no_mangle]
pub unsafe extern "C" fn winnwstr(window: *mut Window, output: *mut Wchar, count: c_int) -> c_int {
    if count == 0 {
        return ERR;
    }
    let Some(window) = (unsafe { window.as_ref() }) else { return ERR };
    if output.is_null() {
        return ERR;
    }
    let limit = usize::try_from(count).unwrap_or(usize::MAX);
    let mut length = 0;
    'cells: for cell in window.line_characters() {
        let base = cell.character();
        let text = if cell.is_wide() { &cell.text[..] } else { core::slice::from_ref(&base) };
        for &code in text.iter().take_while(|&&code| code != 0) {
            if length == limit {
                break 'cells;
            }
            unsafe { output.add(length).write(code as Wchar) };
            length += 1;
        }
    }
    unsafe { output.add(length).write(0) };
    length as c_int
}

macro_rules! move_and_read {
    ($name:ident, $read:ident, $element:ty) => {
        #[no_mangle]
        pub unsafe extern "C" fn $name(
            window: *mut Window, row: c_int, col: c_int, output: *mut $element, count: c_int,
        ) -> c_int {
            if unsafe { wmove(window, row, col) } == ERR {
                return ERR;
            }
            unsafe { $read(window, output, count) }
        }
    };
}

move_and_read!(mvwinchnstr, winchnstr, u32);
move_and_read!(mvwin_wchnstr, win_wchnstr, CChar);
move_and_read!(mvwinnstr, winnstr, c_char);
move_and_read!(mvwinnwstr, winnwstr, Wchar);
