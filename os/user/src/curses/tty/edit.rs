//! Cursor-relative edits through the Curses window API.
use core::ffi::c_int;

use super::{cells_mut, status, wmove, CChar, Window, ATTRIBUTES, ERR, OK};

unsafe fn write_cells<T>(
    window: *mut Window, input: *const T, count: c_int, decode: impl Fn(T) -> Result<Option<u32>, ()>,
) -> c_int {
    let Some(window) = (unsafe { window.as_mut() }) else {
        return ERR;
    };
    if input.is_null() || count < -1 {
        return ERR;
    }
    let cells = unsafe { cells_mut(window.cells, window.grid) };
    let mut changed = false;
    let mut ok = true;
    for (index, target) in cells[window.grid.cursor_range(count)].iter_mut().enumerate() {
        match decode(unsafe { input.add(index).read() }) {
            Ok(Some(cell)) => {
                changed |= *target != cell;
                *target = cell;
            }
            Ok(None) => break,
            Err(()) => {
                ok = false;
                break;
            }
        }
    }
    if changed {
        window.changed(window.grid.row..window.grid.row + 1);
    }
    status(ok)
}

#[no_mangle]
pub unsafe extern "C" fn waddchnstr(window: *mut Window, input: *const u32, count: c_int) -> c_int {
    unsafe { write_cells(window, input, count, |cell| Ok((cell != 0).then_some(cell & (ATTRIBUTES | 0xff)))) }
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
    let Some(window) = (unsafe { window.as_mut() }) else {
        return ERR;
    };
    let cells = unsafe { cells_mut(window.cells, window.grid) };
    window.grid.delete_cell(cells);
    window.changed(window.grid.row..window.grid.row + 1);
    OK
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
    let Some(window) = (unsafe { window.as_mut() }) else {
        return ERR;
    };
    let cells = unsafe { cells_mut(window.cells, window.grid) };
    let mut dirty = 0..0;
    let ok = window.grid.insert_cell(cells, (cell & (ATTRIBUTES | 0xff)) | window.attributes, &mut dirty);
    window.changed(dirty);
    status(ok)
}

#[no_mangle]
pub unsafe extern "C" fn mvwinsch(window: *mut Window, row: c_int, col: c_int, cell: u32) -> c_int {
    if unsafe { wmove(window, row, col) } == ERR {
        return ERR;
    }
    unsafe { winsch(window, cell) }
}

#[no_mangle]
pub unsafe extern "C" fn winsdelln(window: *mut Window, lines: c_int) -> c_int {
    let Some(window) = (unsafe { window.as_mut() }) else {
        return ERR;
    };
    let cells = unsafe { cells_mut(window.cells, window.grid) };
    let dirty = window.grid.edit_lines(cells, lines);
    window.changed(dirty);
    OK
}

#[no_mangle]
pub unsafe extern "C" fn wdeleteln(window: *mut Window) -> c_int {
    unsafe { winsdelln(window, -1) }
}

#[no_mangle]
pub unsafe extern "C" fn winsertln(window: *mut Window) -> c_int {
    unsafe { winsdelln(window, 1) }
}
