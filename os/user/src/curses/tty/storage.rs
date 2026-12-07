//! Stdio adapter for portable Curses window snapshots.

use core::{ffi::{c_char, c_int}, ptr, slice};

use crate::ffi::{fclose, flockfile, fopen, fread, funlockfile, fwrite, File};

use super::{allocate_cells, cells_mut, free, screen, status, Grid, Placement, Window, ERR, OK, RENDITION_MASK};
use super::super::snapshot::{Snapshot, CLEAR, HEADER_SIZE, KEYPAD, LEAVE_CURSOR, NO_ESCAPE_TIMEOUT, SYNC};

const CELL_MASK: u32 = RENDITION_MASK | 0xff;
const BLOCK_CELLS: usize = 64;

unsafe fn write(stream: *mut File, bytes: &[u8]) -> bool {
    unsafe { fwrite(bytes.as_ptr().cast(), 1, bytes.len(), stream) == bytes.len() }
}

unsafe fn read(stream: *mut File, bytes: &mut [u8]) -> bool {
    unsafe { fread(bytes.as_mut_ptr().cast(), 1, bytes.len(), stream) == bytes.len() }
}

unsafe fn write_window(window: &Window, stream: *mut File) -> bool {
    let options = [
        (window.keypad, KEYPAD), (window.no_escape_timeout, NO_ESCAPE_TIMEOUT),
        (window.clear_on_refresh, CLEAR), (window.leave_cursor, LEAVE_CURSOR),
        (window.sync_on_change, SYNC),
    ].into_iter().filter(|(enabled, _)| *enabled).fold(0, |flags, (_, bit)| flags | bit);
    let snapshot = Snapshot {
        grid: window.grid, placement: window.placement, attributes: window.attributes, timeout: window.timeout, options,
    };
    let cells = unsafe { slice::from_raw_parts(window.cells, window.grid.storage_len()) };
    unsafe { write_snapshot(&snapshot, cells, stream) }
}

unsafe fn write_snapshot(snapshot: &Snapshot, cells: &[u32], stream: *mut File) -> bool {
    if !unsafe { write(stream, &snapshot.encode()) } {
        return false;
    }

    let mut buffer = [0; BLOCK_CELLS * 4];
    for row in 0..snapshot.grid.rows {
        for chunk in cells[snapshot.grid.row_range(row)].chunks(BLOCK_CELLS) {
            let bytes = &mut buffer[..chunk.len() * 4];
            for (output, cell) in bytes.chunks_exact_mut(4).zip(chunk) {
                output.copy_from_slice(&cell.to_le_bytes());
            }
            if !unsafe { write(stream, bytes) } {
                return false;
            }
        }
    }
    true
}

unsafe fn read_cells(cells: &mut [u32], stream: *mut File) -> bool {
    let mut buffer = [0; BLOCK_CELLS * 4];
    for chunk in cells.chunks_mut(BLOCK_CELLS) {
        let bytes = &mut buffer[..chunk.len() * 4];
        if !unsafe { read(stream, bytes) } {
            return false;
        }
        for (cell, input) in chunk.iter_mut().zip(bytes.chunks_exact(4)) {
            let value = u32::from_le_bytes(input.try_into().unwrap());
            if value & !CELL_MASK != 0 {
                return false;
            }
            *cell = value;
        }
    }
    true
}

unsafe fn read_header(screen: Grid, stream: *mut File) -> Option<Snapshot> {
    let mut header = [0; HEADER_SIZE];
    if !unsafe { read(stream, &mut header) } {
        return None;
    }
    Snapshot::decode(&header, screen, RENDITION_MASK)
}

unsafe fn read_window(screen: Grid, stream: *mut File) -> Option<*mut Window> {
    let snapshot = unsafe { read_header(screen, stream) }?;
    let result = Window::allocate(snapshot.grid, snapshot.placement);
    let window = unsafe { result.as_mut() }?;
    if !unsafe { read_cells(cells_mut(window.cells, window.grid), stream) } {
        unsafe { Window::release(result) };
        return None;
    }
    window.attributes = snapshot.attributes;
    window.timeout = snapshot.timeout;
    window.keypad = snapshot.options & KEYPAD != 0;
    window.no_escape_timeout = snapshot.options & NO_ESCAPE_TIMEOUT != 0;
    window.clear_on_refresh = snapshot.options & CLEAR != 0;
    window.leave_cursor = snapshot.options & LEAVE_CURSOR != 0;
    window.sync_on_change = snapshot.options & SYNC != 0;
    Some(result)
}

#[no_mangle]
pub unsafe extern "C" fn putwin(window: *mut Window, stream: *mut File) -> c_int {
    let Some(window) = (unsafe { window.as_ref() }) else { return ERR };
    if stream.is_null() {
        return ERR;
    }
    unsafe { flockfile(stream) };
    let result = unsafe { write_window(window, stream) };
    unsafe { funlockfile(stream) };
    status(result)
}

#[no_mangle]
pub unsafe extern "C" fn getwin(stream: *mut File) -> *mut Window {
    let Some(screen) = (unsafe { screen() }) else { return ptr::null_mut() };
    if stream.is_null() {
        return ptr::null_mut();
    }
    unsafe { flockfile(stream) };
    let result = unsafe { read_window(screen.grid, stream) };
    unsafe { funlockfile(stream) };
    result.unwrap_or(ptr::null_mut())
}

#[no_mangle]
pub unsafe extern "C" fn scr_dump(filename: *const c_char) -> c_int {
    let Some(screen) = (unsafe { screen() }) else { return ERR };
    let stream = unsafe { fopen(filename, c"wb".as_ptr()) };
    if stream.is_null() {
        return ERR;
    }

    let mut grid = screen.grid;
    let options = if let Some((row, col)) = screen.cursor {
        grid.move_to(row, col);
        0
    } else {
        LEAVE_CURSOR
    };
    let snapshot = Snapshot { grid, placement: Placement::Window(0, 0), attributes: 0, timeout: -1, options };
    let cells = unsafe { slice::from_raw_parts(screen.pending, grid.storage_len()) };
    let written = unsafe { write_snapshot(&snapshot, cells, stream) };
    let closed = unsafe { fclose(stream) } == 0;
    status(written && closed)
}

#[no_mangle]
pub unsafe extern "C" fn scr_restore(filename: *const c_char) -> c_int {
    let Some(screen) = (unsafe { screen() }) else { return ERR };
    let stream = unsafe { fopen(filename, c"rb".as_ptr()) };
    if stream.is_null() {
        return ERR;
    }

    let header = unsafe { read_header(screen.grid, stream) }.filter(|snapshot| {
        matches!(snapshot.placement, Placement::Window(0, 0))
            && (snapshot.grid.rows, snapshot.grid.cols) == (screen.grid.rows, screen.grid.cols)
    });
    let Some(snapshot) = header else {
        unsafe { fclose(stream) };
        return ERR;
    };
    let cells = allocate_cells(screen.grid);
    let read = !cells.is_null() && unsafe { read_cells(cells_mut(cells, screen.grid), stream) };
    let closed = unsafe { fclose(stream) } == 0;
    if !read || !closed {
        unsafe { free(cells.cast()) };
        return ERR;
    }

    let old = core::mem::replace(&mut screen.pending, cells);
    unsafe { free(old.cast()) };
    screen.cursor = (snapshot.options & LEAVE_CURSOR == 0).then_some((snapshot.grid.row, snapshot.grid.col));
    OK
}
