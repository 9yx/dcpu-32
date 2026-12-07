//! Cursor-relative edits through the Curses window API.
use core::ffi::{c_char, c_int};

use crate::ffi::{__dcpu_mb_cur_max, mbrtowc, wcwidth, MbState, Wchar};

use super::{cells_mut, edit_window, finish_edit, status, wmove, CChar, Cell, Window, RENDITION_MASK, ERR, OK};
use super::wide::{combine, COMPLEX_CHARACTERS};

unsafe fn write_cells<T>(
    window: *mut Window, input: *const T, count: c_int, decode: impl Fn(T) -> Result<Option<Cell>, ()>,
) -> c_int {
    let address = window;
    let Some(window) = (unsafe { window.as_mut() }) else {
        return ERR;
    };
    if input.is_null() || count < -1 {
        return ERR;
    }
    let cells = unsafe { cells_mut(window.cells, window.grid) };
    let grid = window.grid;
    let mut col = grid.col;
    let mut ok = true;
    for index in 0..usize::try_from(count).unwrap_or(grid.cols) {
        if col == grid.cols { break; }
        match decode(unsafe { input.add(index).read() }) {
            Ok(Some(cell)) => {
                if col + cell.columns() > grid.cols { break; }
                grid.write_cell(cells, grid.row, col, cell);
                col += cell.columns();
            }
            Ok(None) => break,
            Err(()) => {
                ok = false;
                break;
            }
        }
    }
    if col != grid.col {
        window.changed(window.grid.row..window.grid.row + 1);
    }
    unsafe { finish_edit(address, status(ok)) }
}

#[no_mangle]
pub unsafe extern "C" fn waddchnstr(window: *mut Window, input: *const u32, count: c_int) -> c_int {
    unsafe { write_cells(window, input, count, |cell| Ok((cell != 0).then_some(Cell::narrow(cell & (RENDITION_MASK | 0xff))))) }
}

#[no_mangle]
pub unsafe extern "C" fn wadd_wchnstr(window: *mut Window, input: *const CChar, count: c_int) -> c_int {
    unsafe { write_cells(window, input, count, CChar::to_cell) }
}

#[no_mangle]
pub unsafe extern "C" fn mvwaddchnstr(
    window: *mut Window, row: c_int, col: c_int, input: *const u32, count: c_int,
) -> c_int {
    if unsafe { wmove(window, row, col) } == ERR {
        return ERR;
    }
    unsafe { waddchnstr(window, input, count) }
}

#[no_mangle]
pub unsafe extern "C" fn mvwadd_wchnstr(
    window: *mut Window, row: c_int, col: c_int, input: *const CChar, count: c_int,
) -> c_int {
    if unsafe { wmove(window, row, col) } == ERR {
        return ERR;
    }
    unsafe { wadd_wchnstr(window, input, count) }
}

#[no_mangle]
pub unsafe extern "C" fn wdelch(window: *mut Window) -> c_int {
    let address = window;
    let Some(window) = (unsafe { window.as_mut() }) else {
        return ERR;
    };
    window.delete_at_cursor();
    unsafe { finish_edit(address, OK) }
}

#[no_mangle]
pub unsafe extern "C" fn mvwdelch(window: *mut Window, row: c_int, col: c_int) -> c_int {
    if unsafe { wmove(window, row, col) } == ERR {
        return ERR;
    }
    unsafe { wdelch(window) }
}

#[no_mangle]
pub unsafe extern "C" fn winsch(window: *mut Window, cell: u32) -> c_int {
    unsafe { edit_window(window, |win| win.insert_display(Cell::narrow(cell))) }
}

#[no_mangle]
pub unsafe extern "C" fn mvwinsch(window: *mut Window, row: c_int, col: c_int, cell: u32) -> c_int {
    if unsafe { wmove(window, row, col) } == ERR {
        return ERR;
    }
    unsafe { winsch(window, cell) }
}

unsafe fn insert_string(
    window: *mut Window, mut next: impl FnMut() -> Result<Option<Wchar>, ()>,
) -> c_int {
    let address = window;
    let Some(window) = (unsafe { window.as_mut() }) else {
        return ERR;
    };
    let cells = unsafe { cells_mut(window.cells, window.grid) };
    let attributes = window.styled(0);
    let mut dirty = 0..0;
    let mut characters = core::iter::from_fn(|| next().transpose()).peekable();
    let ok = window.grid.insert_text(cells, &mut dirty, || {
        let Some(character) = characters.next().transpose()? else { return Ok(None) };
        let Some(mut cell) = CChar::new(character, 0, 0).to_cell()? else { return Ok(None) };
        if wcwidth(character) > 0 {
            let mut marks = [0; COMPLEX_CHARACTERS - 1];
            let mut len = 0;
            while let Some(&Ok(mark)) = characters.peek() {
                if wcwidth(mark) != 0 { break; }
                let _ = characters.next();
                if let Some(slot) = marks.get_mut(len) {
                    *slot = mark;
                    len += 1;
                }
            }
            cell = combine(cell, &marks[..len]);
        }
        cell.packed |= attributes;
        Ok(Some(cell))
    });
    window.changed(dirty);
    unsafe { finish_edit(address, status(ok)) }
}

#[no_mangle]
pub unsafe extern "C" fn winsnstr(window: *mut Window, text: *const c_char, count: c_int) -> c_int {
    if text.is_null() {
        return ERR;
    }
    let mut remaining = if count > 0 { count as usize } else { usize::MAX };
    let mut input = text;
    let mut state = MbState::default();
    let max_character_bytes = __dcpu_mb_cur_max();
    unsafe {
        insert_string(window, || {
            if remaining == 0 {
                return Ok(None);
            }
            let mut character = 0;
            match mbrtowc(&mut character, input, remaining.min(max_character_bytes), &mut state) {
                0 => Ok(None),
                usize::MAX => Err(()),
                length if length == usize::MAX - 1 => Ok(None),
                length => {
                    input = input.add(length);
                    remaining -= length;
                    Ok(Some(character))
                }
            }
        })
    }
}

#[no_mangle]
pub unsafe extern "C" fn wins_nwstr(window: *mut Window, text: *const Wchar, count: c_int) -> c_int {
    if text.is_null() {
        return ERR;
    }
    let mut positions = 0..if count > 0 { count as usize } else { usize::MAX };
    unsafe {
        insert_string(window, || {
            Ok(positions.next().map(|index| text.add(index).read()).filter(|&character| character != 0))
        })
    }
}

macro_rules! move_and_insert {
    ($name:ident, $insert:ident, $element:ty) => {
        #[no_mangle]
        pub unsafe extern "C" fn $name(
            window: *mut Window, row: c_int, col: c_int, input: *const $element, count: c_int,
        ) -> c_int {
            if unsafe { wmove(window, row, col) } == ERR {
                return ERR;
            }
            unsafe { $insert(window, input, count) }
        }
    };
}

move_and_insert!(mvwinsnstr, winsnstr, c_char);
move_and_insert!(mvwins_nwstr, wins_nwstr, Wchar);

#[no_mangle]
pub unsafe extern "C" fn winsdelln(window: *mut Window, lines: c_int) -> c_int {
    let address = window;
    let Some(window) = (unsafe { window.as_mut() }) else {
        return ERR;
    };
    let cells = unsafe { cells_mut(window.cells, window.grid) };
    let dirty = window.grid.edit_lines(cells, lines);
    window.changed(dirty);
    unsafe { finish_edit(address, OK) }
}

#[no_mangle]
pub unsafe extern "C" fn wdeleteln(window: *mut Window) -> c_int {
    unsafe { winsdelln(window, -1) }
}

#[no_mangle]
pub unsafe extern "C" fn winsertln(window: *mut Window) -> c_int {
    unsafe { winsdelln(window, 1) }
}
