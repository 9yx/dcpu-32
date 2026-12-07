//! Stdio adapter for portable Curses window snapshots.

use core::{ffi::{c_char, c_int}, ptr, slice};

use crate::client::TerminalOutputState;
use crate::ffi::{fclose, flockfile, fopen, fread, funlockfile, fwrite, File};

use super::{allocate_cells, cells_mut, display_cell, free, screen, status, Grid, Placement, Screen, Window, ERR, OK, RENDITION_MASK, SCREEN};
use super::super::snapshot::{
    Snapshot, CLEAR, HEADER_SIZE, IMMEDIATE, KEYPAD, LEAVE_CURSOR, LINE_EDITS, NO_CHAR_EDITS, NO_ESCAPE_TIMEOUT,
    PHYSICAL, SYNC,
};

const CELL_MASK: u32 = RENDITION_MASK | 0xff;
const BLOCK_CELLS: usize = 64;
const OUTPUT_TRAILER: &[u8; 8] = b"DC32TTY1";

fn encode_output(state: TerminalOutputState) -> [u8; 20] {
    let mut trailer = [0; 20];
    trailer[..8].copy_from_slice(OUTPUT_TRAILER);
    trailer[8..16].copy_from_slice(&state.device.to_le_bytes());
    trailer[16..].copy_from_slice(&state.generation.to_le_bytes());
    trailer
}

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
        (window.sync_on_change, SYNC), (window.physical, PHYSICAL), (window.immediate, IMMEDIATE),
        (window.line_edits, LINE_EDITS),
        (!window.char_edits, NO_CHAR_EDITS),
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

unsafe fn read_header(screen: Grid, area: Grid, stream: *mut File) -> Option<Snapshot> {
    let mut header = [0; HEADER_SIZE];
    if !unsafe { read(stream, &mut header) } {
        return None;
    }
    Snapshot::decode(&header, screen, area, RENDITION_MASK)
}

unsafe fn read_window(screen: Grid, area: Grid, stream: *mut File, owner: *mut Screen) -> Option<*mut Window> {
    let snapshot = unsafe { read_header(screen, area, stream) }?;
    let result = Window::allocate(snapshot.grid, snapshot.placement, owner);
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
    window.immediate = snapshot.options & IMMEDIATE != 0;
    window.line_edits = snapshot.options & LINE_EDITS != 0;
    window.char_edits = snapshot.options & NO_CHAR_EDITS == 0;
    window.physical = snapshot.options & PHYSICAL != 0;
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
    let result = unsafe { read_window(screen.grid, screen.area, stream, SCREEN) };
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
    let visible = unsafe { &*screen.visible };
    let displayed = unsafe { slice::from_raw_parts(visible.cells, grid.storage_len()) };
    let painted = screen.painted.filter(|&painted| {
        !screen.clear && !visible.clear_on_refresh
            && !visible.dirty_lines().contains(&true)
            && screen.cursor == Some((visible.grid.row, visible.grid.col))
            && cells.iter().zip(displayed).all(|(&wanted, &shown)| display_cell(wanted) == shown)
            && screen.output_state() == Some(painted)
    });
    let written = unsafe { write_snapshot(&snapshot, cells, stream) }
        && painted.is_none_or(|state| unsafe { write(stream, &encode_output(state)) });
    let closed = unsafe { fclose(stream) } == 0;
    status(written && closed)
}

unsafe fn restore(filename: *const c_char, virtual_screen: bool, physical_screen: bool) -> c_int {
    let Some(screen) = (unsafe { screen() }) else { return ERR };
    let stream = unsafe { fopen(filename, c"rb".as_ptr()) };
    if stream.is_null() {
        return ERR;
    }

    let header = unsafe { read_header(screen.grid, screen.grid, stream) }.filter(|snapshot| {
        matches!(snapshot.placement, Placement::Window(0, 0))
            && (snapshot.grid.rows, snapshot.grid.cols) == (screen.grid.rows, screen.grid.cols)
    });
    let Some(snapshot) = header else {
        unsafe { fclose(stream) };
        return ERR;
    };
    let cells = allocate_cells(screen.grid);
    let read = !cells.is_null() && unsafe { read_cells(cells_mut(cells, screen.grid), stream) };
    let mut trailer = [0; 20];
    let has_output = read && physical_screen && unsafe { self::read(stream, &mut trailer) };
    let closed = unsafe { fclose(stream) } == 0;
    if !read || !closed {
        unsafe { free(cells.cast()) };
        return ERR;
    }

    let cursor = (snapshot.options & LEAVE_CURSOR == 0).then_some((snapshot.grid.row, snapshot.grid.col));
    if physical_screen {
        let current = has_output.then(|| screen.output_state()).flatten()
            .filter(|&state| screen.active && cursor.is_some() && encode_output(state) == trailer);
        screen.painted = current;
        screen.inherited = current.is_some();
        screen.clear = current.is_none();
        if let Some((row, col)) = cursor.filter(|_| current.is_some()) {
            let visible = unsafe { &mut *screen.visible };
            let displayed = unsafe { cells_mut(visible.cells, visible.grid) };
            let saved = unsafe { slice::from_raw_parts(cells, screen.grid.storage_len()) };
            for (shown, &cell) in displayed.iter_mut().zip(saved) {
                *shown = display_cell(cell);
            }
            visible.grid.move_to(row, col);
            visible.dirty_lines_mut().fill(false);
            visible.clear_on_refresh = false;
        }
    }
    let release = if virtual_screen {
        screen.cursor = cursor;
        screen.line_edits = false;
        unsafe { slice::from_raw_parts_mut(screen.char_edits, screen.grid.rows) }.fill(false);
        core::mem::replace(&mut screen.pending, cells)
    } else {
        cells
    };
    unsafe { free(release.cast()) };
    OK
}

#[no_mangle]
pub unsafe extern "C" fn scr_restore(filename: *const c_char) -> c_int {
    unsafe { restore(filename, true, false) }
}

#[no_mangle]
pub unsafe extern "C" fn scr_init(filename: *const c_char) -> c_int {
    unsafe { restore(filename, false, true) }
}

#[no_mangle]
pub unsafe extern "C" fn scr_set(filename: *const c_char) -> c_int {
    unsafe { restore(filename, true, true) }
}
