//! Copy rectangular sets of cells without changing window modes or cursor positions.
use core::{ffi::c_int, slice};

use super::{finish_edit, Cell, Window, ERR, OK};
use super::super::screen::logical_cell;

#[no_mangle]
pub unsafe extern "C" fn copywin(
    source: *const Window, destination: *mut Window, source_row: c_int, source_col: c_int,
    top: c_int, left: c_int, bottom: c_int, right: c_int, overlay: c_int,
) -> c_int {
    let (Some(source_window), Some(target_window)) =
        (unsafe { source.as_ref() }, unsafe { destination.as_ref() })
    else {
        return ERR;
    };
    if top < 0 || left < 0 || bottom < top || right < left {
        return ERR;
    }
    let (Some(rows), Some(cols)) = ((bottom - top).checked_add(1), (right - left).checked_add(1)) else {
        return ERR;
    };
    let Some((source_grid, source_offset)) = source_window.grid.subgrid(rows, cols, source_row, source_col) else {
        return ERR;
    };
    let Some((target_grid, target_offset)) = target_window.grid.subgrid(rows, cols, top, left) else {
        return ERR;
    };
    let source_cells = unsafe { source_window.cells.add(source_offset) };
    let target_cells = unsafe { target_window.cells.add(target_offset) };
    let source_background = source_window.grid.background as u8;
    let target_background = target_window.grid.background as u8;
    let target_window = unsafe { &mut *destination };

    // Overlapping views have the same backing stride. Visit the cells in descending
    // address order when the destination begins after the source, as in memmove.
    let reverse = target_cells.addr() > source_cells.addr();
    let order = |index, len| if reverse { len - 1 - index } else { index };
    let mut changed = false;
    for row in 0..target_grid.rows {
        let row = order(row, target_grid.rows);
        let mut row_changed = false;
        for col in 0..target_grid.cols {
            let col = order(col, target_grid.cols);
            let mut cell = {
                let source = unsafe {
                    slice::from_raw_parts(source_cells.add(source_grid.offset(row, 0)), source_grid.cols)
                };
                logical_cell(source, col, Cell::narrow(u32::from(source_background)))
            };
            if overlay != 0 && !cell.is_wide() && cell.packed as u8 == source_background {
                continue;
            }
            if !cell.is_wide() && cell.packed as u8 == b' ' {
                cell.packed = (cell.packed & !0xff) | u32::from(target_background);
            }
            let target = unsafe { target_cells.add(target_grid.offset(row, col)) };
            if unsafe { target.read() } != cell {
                unsafe { target.write(cell) };
                row_changed = true;
            }
        }
        if row_changed {
            target_window.dirty_lines_mut()[top as usize + row] = true;
            changed = true;
        }
    }
    if changed {
        target_window.sync_change();
        return unsafe { finish_edit(destination, OK) };
    }
    OK
}

unsafe fn overlap(source: *const Window, destination: *mut Window, overlay: c_int) -> c_int {
    let (Some(src), Some(dst)) = (unsafe { source.as_ref() }, unsafe { destination.as_ref() }) else {
        return ERR;
    };
    let ((sr, sc), (dr, dc)) = (src.placement.origin(), dst.placement.origin());
    let (top, left) = (sr.max(dr), sc.max(dc));
    let bottom = (sr + src.grid.rows).min(dr + dst.grid.rows);
    let right = (sc + src.grid.cols).min(dc + dst.grid.cols);
    if top >= bottom || left >= right {
        return ERR;
    }
    unsafe {
        copywin(source, destination, (top - sr) as c_int, (left - sc) as c_int,
            (top - dr) as c_int, (left - dc) as c_int, (bottom - dr - 1) as c_int,
            (right - dc - 1) as c_int, overlay)
    }
}

#[no_mangle]
pub unsafe extern "C" fn overlay(source: *const Window, destination: *mut Window) -> c_int {
    unsafe { overlap(source, destination, 1) }
}

#[no_mangle]
pub unsafe extern "C" fn overwrite(source: *const Window, destination: *mut Window) -> c_int {
    unsafe { overlap(source, destination, 0) }
}
