//! Read a single window line, clipped at both the window edge and the caller's limit.
use core::{ffi::{c_char, c_int}, slice};

use crate::ffi::Wchar;

use super::{wmove, CChar, Window, ERR, OK};

impl Window {
    pub(super) fn cursor_line(&self, count: c_int) -> &[u32] {
        let grid = self.grid;
        let remaining = grid.cols - grid.col;
        let count = usize::try_from(count).unwrap_or(remaining).min(remaining);
        unsafe { slice::from_raw_parts(self.cells.add(grid.offset(grid.row, grid.col)), count) }
    }
}

unsafe fn extract<T>(
    window: *const Window, output: *mut T, count: c_int, convert: impl Fn(u32) -> T,
) -> Option<c_int> {
    let window = unsafe { window.as_ref() }?;
    if output.is_null() {
        return None;
    }
    let cells = window.cursor_line(count);
    for (index, &cell) in cells.iter().enumerate() {
        unsafe { output.add(index).write(convert(cell)) };
    }
    unsafe { output.add(cells.len()).write(convert(0)) };
    Some(cells.len() as c_int)
}

#[no_mangle]
pub unsafe extern "C" fn winch(window: *mut Window) -> u32 {
    unsafe { window.as_ref() }.map_or(ERR as u32, |window| window.cursor_line(1)[0])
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
    unsafe { extract(window, output, count, |cell| cell) }.map_or(ERR, |_| OK)
}

#[no_mangle]
pub unsafe extern "C" fn win_wchnstr(window: *mut Window, output: *mut CChar, count: c_int) -> c_int {
    unsafe { extract(window, output, count, CChar::from_cell) }.map_or(ERR, |_| OK)
}

#[no_mangle]
pub unsafe extern "C" fn winnstr(window: *mut Window, output: *mut c_char, count: c_int) -> c_int {
    if count == 0 {
        return ERR;
    }
    unsafe { extract(window, output, count, |cell| cell as u8 as c_char) }.unwrap_or(ERR)
}

#[no_mangle]
pub unsafe extern "C" fn winnwstr(window: *mut Window, output: *mut Wchar, count: c_int) -> c_int {
    if count == 0 {
        return ERR;
    }
    unsafe { extract(window, output, count, |cell| Wchar::from(cell as u8)) }.unwrap_or(ERR)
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
