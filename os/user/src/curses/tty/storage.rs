//! Stdio adapter for portable Curses window snapshots.

use core::{ffi::{c_char, c_int}, ptr, slice};

use crate::client::TerminalOutputState;
use crate::ffi::{fclose, flockfile, fopen, fread, funlockfile, fwrite, File};

use super::{allocate_cells, cells_mut, display_cell, free, screen, status, Cell, Grid, Placement, Screen, Window, ERR, OK, RENDITION_MASK, SCREEN};
use super::super::screen::{logical_cell, COMPLEX_CHARACTERS, WIDTH_MASK, WIDE_LEAD, WIDE_TRAIL};
use super::super::snapshot::{
    Snapshot, CLEAR, HEADER_SIZE, IMMEDIATE, KEYPAD, LEAVE_CURSOR, LINE_EDITS, NO_CHAR_EDITS, NO_ESCAPE_TIMEOUT,
    PHYSICAL, SPARSE_WIDE_CELLS, SYNC, WIDE_BACKGROUND, WIDE_CELLS,
};

const CELL_MASK: u32 = RENDITION_MASK | 0xff;
const BLOCK_CELLS: usize = 64;
const TEXT_SIZE: usize = COMPLEX_CHARACTERS * 4;
const WIDE_SIZE: usize = 4 + TEXT_SIZE;
const HAS_TEXT: u32 = 1 << 31;
const OUTPUT_TRAILER: &[u8; 8] = b"DC32TTY1";

fn snapshot_cell(line: &[Cell], col: usize, background: Cell) -> Cell {
    let cell = line[col];
    if cell.packed & WIDTH_MASK != 0 { logical_cell(line, col, background) } else { cell }
}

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

unsafe fn write_snapshot(snapshot: &Snapshot, cells: &[Cell], stream: *mut File) -> bool {
    let wide = (0..snapshot.grid.rows).any(|row| {
        cells[snapshot.grid.row_range(row)].iter().any(|cell| cell.is_wide() || cell.is_trail())
    });
    let snapshot = Snapshot {
        options: snapshot.options | if wide { SPARSE_WIDE_CELLS } else { 0 },
        ..*snapshot
    };
    if !unsafe { write(stream, &snapshot.encode()) } {
        return false;
    }

    let mut buffer = [0; BLOCK_CELLS * 4];
    let background = snapshot.grid.background;
    if background.is_wide() {
        let mut text = [0; TEXT_SIZE];
        encode_text(background, &mut text);
        if !unsafe { write(stream, &text) } { return false; }
    }
    for row in 0..snapshot.grid.rows {
        let line = &cells[snapshot.grid.row_range(row)];
        for (index, chunk) in line.chunks(BLOCK_CELLS).enumerate() {
            let bytes = &mut buffer[..chunk.len() * 4];
            for (offset, output) in bytes.chunks_exact_mut(4).enumerate() {
                let cell = snapshot_cell(line, index * BLOCK_CELLS + offset, background);
                let packed = cell.packed | if cell.is_wide() { HAS_TEXT } else { 0 };
                output.copy_from_slice(&packed.to_le_bytes());
            }
            if !unsafe { write(stream, bytes) } {
                return false;
            }
        }
    }
    !wide || unsafe { write_wide_text(snapshot.grid, cells, stream) }
}

unsafe fn write_wide_text(grid: Grid, cells: &[Cell], stream: *mut File) -> bool {
    let mut buffer = [0; BLOCK_CELLS * TEXT_SIZE];
    let mut used = 0;
    for row in 0..grid.rows {
        let line = &cells[grid.row_range(row)];
        for col in 0..line.len() {
            let cell = snapshot_cell(line, col, grid.background);
            if !cell.is_wide() { continue; }
            encode_text(cell, &mut buffer[used..used + TEXT_SIZE]);
            used += TEXT_SIZE;
            if used == buffer.len() {
                if !unsafe { write(stream, &buffer) } { return false; }
                used = 0;
            }
        }
    }
    used == 0 || unsafe { write(stream, &buffer[..used]) }
}

fn valid_wide_cell(cell: Cell) -> bool {
    if cell.is_trail() {
        return cell == Cell::narrow(WIDE_TRAIL);
    }
    if !cell.is_wide() && cell.packed & WIDTH_MASK != 0 { return false; }
    let mut ended = false;
    for (index, code) in cell.text.into_iter().enumerate() {
        if code == 0 {
            ended = true;
            continue;
        }
        if ended || cell.packed & 0xff != 0
            || char::from_u32(code).and_then(crate::ffi::unicode_columns) != Some(if index == 0 { cell.columns() } else { 0 })
        {
            return false;
        }
    }
    true
}

unsafe fn read_cells(cells: &mut [Cell], stream: *mut File, options: u32, cols: usize) -> bool {
    let fixed = options & WIDE_CELLS != 0;
    let sparse = options & SPARSE_WIDE_CELLS != 0;
    let size = if fixed { WIDE_SIZE } else { 4 };
    let mask = CELL_MASK | if fixed || sparse { WIDTH_MASK } else { 0 } | if sparse { HAS_TEXT } else { 0 };
    let mut buffer = [0; BLOCK_CELLS * WIDE_SIZE];
    for chunk in cells.chunks_mut(BLOCK_CELLS) {
        let bytes = &mut buffer[..chunk.len() * size];
        if !unsafe { read(stream, bytes) } {
            return false;
        }
        for (cell, input) in chunk.iter_mut().zip(bytes.chunks_exact(size)) {
            let mut value = Cell::narrow(u32::from_le_bytes(input[..4].try_into().unwrap()));
            decode_text(&mut value, &input[4..]);
            if value.packed & !mask != 0 || fixed && !valid_wide_cell(value)
                || sparse && value.packed & (WIDTH_MASK | HAS_TEXT) == WIDE_LEAD
                || sparse && value.packed & WIDE_TRAIL != 0 && value != Cell::narrow(WIDE_TRAIL)
            {
                return false;
            }
            *cell = value;
        }
    }
    if sparse && !unsafe { read_wide_text(cells, stream) } { return false; }
    !(fixed || sparse) || cells.chunks_exact(cols).all(|row| row.iter().enumerate().all(|(col, &cell)| {
        cell.packed & WIDTH_MASK == 0 || cell == logical_cell(row, col, super::BLANK_CELL)
    }))
}

fn decode_text(cell: &mut Cell, input: &[u8]) {
    for (code, word) in cell.text.iter_mut().zip(input.chunks_exact(4)) {
        *code = u32::from_le_bytes(word.try_into().unwrap());
    }
}

unsafe fn read_wide_text(cells: &mut [Cell], stream: *mut File) -> bool {
    let mut remaining = cells.iter().filter(|cell| cell.packed & HAS_TEXT != 0).count();
    let mut marked = cells.iter_mut().filter(|cell| cell.packed & HAS_TEXT != 0);
    let mut buffer = [0; BLOCK_CELLS * TEXT_SIZE];
    while remaining != 0 {
        let count = remaining.min(BLOCK_CELLS);
        let bytes = &mut buffer[..count * TEXT_SIZE];
        if !unsafe { read(stream, bytes) } { return false; }
        for (text, cell) in bytes.chunks_exact(TEXT_SIZE).zip(marked.by_ref()) {
            cell.packed &= !HAS_TEXT;
            decode_text(cell, text);
            if !cell.is_wide() || !valid_wide_cell(*cell) { return false; }
        }
        remaining -= count;
    }
    true
}

unsafe fn read_header(screen: Grid, area: Grid, stream: *mut File) -> Option<Snapshot> {
    let mut header = [0; HEADER_SIZE];
    if !unsafe { read(stream, &mut header) } {
        return None;
    }
    let mut snapshot = Snapshot::decode(&header, screen, area, RENDITION_MASK)?;
    if snapshot.options & WIDE_BACKGROUND != 0 {
        let mut text = [0; TEXT_SIZE];
        if !unsafe { read(stream, &mut text) } { return None; }
        let mut background = snapshot.grid.background;
        background.packed &= !0xff;
        decode_text(&mut background, &text);
        if !background.is_wide() || !valid_wide_cell(background) { return None; }
        snapshot.grid.background = background;
    }
    Some(snapshot)
}

fn encode_text(cell: Cell, output: &mut [u8]) {
    for (word, code) in output.chunks_exact_mut(4).zip(cell.text) {
        word.copy_from_slice(&code.to_le_bytes());
    }
}

unsafe fn read_window(screen: Grid, area: Grid, stream: *mut File, owner: *mut Screen) -> Option<*mut Window> {
    let snapshot = unsafe { read_header(screen, area, stream) }?;
    let result = Window::allocate(snapshot.grid, snapshot.placement, owner);
    let window = unsafe { result.as_mut() }?;
    if !unsafe { read_cells(cells_mut(window.cells, window.grid), stream, snapshot.options, window.grid.cols) } {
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
    let read = !cells.is_null() && unsafe { read_cells(cells_mut(cells, screen.grid), stream, snapshot.options, screen.grid.cols) };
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
