//! Copy rectangular sets of cells without changing window modes or cursor positions.
use core::{ffi::c_int, slice};

use crate::allocator::Buffer;
use super::{finish_edit, Cell, Window, ERR, OK};
use super::super::screen::{clear_split_pairs, logical_cell, BLANK_CELL};

fn copy_line(
    source: &[Cell], target: &mut [Cell], source_col: usize, target_col: usize, count: usize,
    source_background: Cell, target_background: Cell, overlay: bool,
) -> bool {
    let source_end = source_col + count;
    let target_end = target_col + count;
    let extend_left = source_col > 0 && target_col > 0
        && source[source_col].is_trail() && source[source_col - 1].columns() == 2;
    let extend_right = source_end < source.len() && target_end < target.len()
        && source[source_end - 1].columns() == 2 && source[source_end].is_trail();
    let source = &source[source_col - usize::from(extend_left)..source_end + usize::from(extend_right)];
    let start = target_col - usize::from(extend_left);
    let mut col = 0;
    let mut changed = false;
    while col < source.len() {
        let mut cell = logical_cell(source, col, target_background);
        let clipped = cell != source[col];
        if overlay && !clipped && cell.same_glyph(&source_background) {
            col += 1;
            continue;
        }
        if cell.same_glyph(&BLANK_CELL) {
            cell = cell.with_glyph(target_background);
        }
        let width = cell.columns();
        let left = start + col;
        let right = left + width;
        if target[left] != cell || width == 2 && target[left + 1] != source[col + 1] {
            clear_split_pairs(target, left, right, target_background);
            target[left] = cell;
            if width == 2 { target[left + 1] = source[col + 1]; }
            changed = true;
        }
        col += width;
    }
    changed
}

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
    let Some((_, source_offset)) = source_window.grid.subgrid(rows, cols, source_row, source_col) else {
        return ERR;
    };
    let Some((_, target_offset)) = target_window.grid.subgrid(rows, cols, top, left) else {
        return ERR;
    };
    let source_cells = source_window.cells;
    let target_cells = target_window.cells;
    let source_grid = source_window.grid;
    let target_grid = target_window.grid;
    let (source_row, source_col) = (source_row as usize, source_col as usize);
    let (top, left, rows, cols) = (top as usize, left as usize, rows as usize, cols as usize);
    let first = source_col.saturating_sub(1);
    let last = (source_col + cols + 1).min(source_grid.cols);
    let mut scratch = Buffer::new();
    let target_window = unsafe { &mut *destination };

    // Visit overlapping rows in memmove order. Save the input row segment before
    // changing the target, since a glyph can also touch the adjacent columns.
    let reverse = unsafe { target_cells.add(target_offset).addr() > source_cells.add(source_offset).addr() };
    let mut changed = false;
    for index in 0..rows {
        let row = if reverse { rows - 1 - index } else { index };
        let source = unsafe {
            slice::from_raw_parts(source_cells.add(source_grid.offset(source_row + row, first)), last - first)
        };
        scratch.truncate(0);
        if scratch.extend(source).is_err() { return ERR; }
        let target = unsafe {
            slice::from_raw_parts_mut(target_cells.add(target_grid.offset(top + row, 0)), target_grid.cols)
        };
        if copy_line(&scratch, target, source_col - first, left, cols,
            source_grid.background, target_grid.background, overlay != 0)
        {
            target_window.dirty_lines_mut()[top + row] = true;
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
