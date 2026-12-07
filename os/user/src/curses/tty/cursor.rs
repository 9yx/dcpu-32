//! Virtual cursor access and immediate terminfo motion.

use core::{ffi::c_int, fmt};

use super::{screen, Output, Terminal, ERR, OK};
use super::super::terminfo::cur_term;

#[no_mangle]
pub unsafe extern "C" fn __dcpu32_getsyx(row: *mut c_int, col: *mut c_int) {
    let (y, x) = unsafe { screen() }.and_then(|screen| screen.cursor)
        .map_or((-1, -1), |(y, x)| (y as c_int, x as c_int));
    if let Some(row) = unsafe { row.as_mut() } {
        *row = y;
    }
    if let Some(col) = unsafe { col.as_mut() } {
        *col = x;
    }
}

#[no_mangle]
pub unsafe extern "C" fn setsyx(row: c_int, col: c_int) {
    let Some(screen) = (unsafe { screen() }) else { return };
    if (row, col) == (-1, -1) {
        screen.cursor = None;
    } else if (row as usize) < screen.grid.rows && (col as usize) < screen.grid.cols {
        screen.cursor = Some((row as usize, col as usize));
    }
}

fn parameter(value: c_int) -> [c_int; 9] {
    [value, 0, 0, 0, 0, 0, 0, 0, 0]
}

// Plan both axes before writing so a missing second capability leaves the
// terminal untouched. A single-step sequence can be emitted repeatedly.
fn axis(
    terminal: &mut Terminal, old: c_int, new: c_int, [position, forward, step, reverse, back]: [&[u8]; 5],
    buffer: &mut [u8],
) -> Option<(usize, usize)> {
    if old == new {
        return Some((0, 0));
    }
    if let Some(length) = terminal.expand_capability(position, parameter(new), buffer).filter(|&n| n != 0) {
        return Some((length, 1));
    }
    if old < 0 {
        return None;
    }
    let delta = new - old;
    let (multiple, single) = if delta > 0 { (forward, step) } else { (reverse, back) };
    let count = delta.abs();
    if let Some(length) = terminal.expand_capability(multiple, parameter(count), buffer).filter(|&n| n != 0) {
        return Some((length, 1));
    }
    let sequence = terminal.capability(single).filter(|bytes| !bytes.is_empty())?;
    buffer.get_mut(..sequence.len())?.copy_from_slice(sequence);
    Some((sequence.len(), count as usize))
}

fn move_terminal(terminal: &mut Terminal, old: (c_int, c_int), new: (c_int, c_int)) -> fmt::Result {
    let mut output = Output::new(terminal);
    let mut vertical = [0; 256];
    if let Some(length) = terminal.cursor(new.0, new.1, &mut vertical).filter(|&n| n != 0) {
        output.capability(&vertical[..length], 1)?;
    } else {
        let mut horizontal = [0; 256];
        let (height, rows) = axis(terminal, old.0, new.0, [b"vpa", b"cud", b"cud1", b"cuu", b"cuu1"], &mut vertical)
            .ok_or(fmt::Error)?;
        let (width, cols) = axis(terminal, old.1, new.1, [b"hpa", b"cuf", b"cuf1", b"cub", b"cub1"], &mut horizontal)
            .ok_or(fmt::Error)?;
        for _ in 0..rows {
            output.capability(&vertical[..height], 1)?;
        }
        for _ in 0..cols {
            output.capability(&horizontal[..width], 1)?;
        }
    }
    output.flush()
}

fn contained(point: (c_int, c_int), rows: usize, cols: usize) -> bool {
    (point.0 as usize) < rows && (point.1 as usize) < cols
}

fn motion(terminal: &mut Terminal, old: (c_int, c_int), new: (c_int, c_int), rows: usize, cols: usize) -> c_int {
    if !contained(new, rows, cols) {
        return ERR;
    }
    if old == new {
        return OK;
    }
    // Unknown or out-of-range old coordinates require absolute motion on that axis.
    let old = (
        if (old.0 as usize) < rows { old.0 } else { -1 },
        if (old.1 as usize) < cols { old.1 } else { -1 },
    );
    if move_terminal(terminal, old, new).is_ok() { OK } else { ERR }
}

#[no_mangle]
pub unsafe extern "C" fn mvcur(old_row: c_int, old_col: c_int, row: c_int, col: c_int) -> c_int {
    let old = (old_row, old_col);
    let new = (row, col);
    if let Some(screen) = unsafe { screen() } {
        let (rows, cols) = (screen.grid.rows, screen.grid.cols);
        if !contained(new, rows, cols) {
            return ERR;
        }
        if old == new {
            return OK;
        }
        let result = motion(&mut screen.terminal, old, new, rows, cols);
        if result == OK {
            unsafe { (*screen.visible).grid.move_to(row as usize, col as usize) };
        } else {
            screen.clear = true;
        }
        return result;
    }

    let Some(terminal) = (unsafe { cur_term.as_mut() }) else { return ERR };
    let size = crate::tcgetwinsize(terminal.output_fd()).ok()
        .filter(|size| size.ws_row != 0 && size.ws_col != 0)
        .map(|size| (usize::from(size.ws_row), usize::from(size.ws_col)));
    let (rows, cols) = size.unwrap_or_else(|| {
        (terminal.numeric_capability(b"lines").unwrap_or(0) as usize,
         terminal.numeric_capability(b"cols").unwrap_or(0) as usize)
    });
    motion(terminal, old, new, rows, cols)
}
