//! Curses line drawing and the terminfo alternate character set.
use core::{ffi::c_int, ptr};

use super::{cells_mut, wmove, CChar, Cell, Terminal, Window, A_ALTCHARSET, ERR, OK};

const SYMBOLS: [(u8, u8); 25] = [
    (b'l', b'+'), (b'm', b'+'), (b'k', b'+'), (b'j', b'+'), (b'u', b'+'),
    (b't', b'+'), (b'v', b'+'), (b'w', b'+'), (b'q', b'-'), (b'x', b'|'),
    (b'n', b'+'), (b'o', b'-'), (b's', b'_'), (b'`', b'+'), (b'a', b':'),
    (b'f', b'\''), (b'g', b'#'), (b'~', b'o'), (b',', b'<'), (b'+', b'>'),
    (b'.', b'v'), (b'-', b'^'), (b'h', b'#'), (b'i', b'#'), (b'0', b'#'),
];

const fn wide_symbols() -> [CChar; SYMBOLS.len()] {
    let mut cells = [CChar::new(0, 0, 0); SYMBOLS.len()];
    let mut index = 0;
    while index < cells.len() {
        cells[index] = CChar::new(SYMBOLS[index].0 as i32, A_ALTCHARSET, 0);
        index += 1;
    }
    cells
}

static WIDE_SYMBOLS: [CChar; SYMBOLS.len()] = wide_symbols();

#[no_mangle]
pub extern "C" fn __dcpu32_wacs(symbol: c_int) -> *const CChar {
    SYMBOLS.iter().position(|&(key, _)| i32::from(key) == symbol)
        .map_or(ptr::null(), |index| &WIDE_SYMBOLS[index])
}

pub(super) struct LineChars {
    mapped: [u8; 128],
    supported: bool,
}

impl LineChars {
    pub(super) fn new(terminal: &Terminal) -> Self {
        let mut mapped = [0; 128];
        let has_modes = [b"smacs", b"rmacs"].into_iter().all(|capability| {
            terminal.capability(capability).is_some_and(|sequence| !sequence.is_empty())
        });
        if has_modes {
            if let Some(pairs) = terminal.capability(b"acsc") {
                for pair in pairs.chunks_exact(2) {
                    if pair[0] < 128 && matches!(pair[1], b' '..=b'~') {
                        mapped[pair[0] as usize] = pair[1];
                    }
                }
            }
        }
        let supported = SYMBOLS.iter().any(|&(key, _)| mapped[key as usize] != 0);
        Self { mapped, supported }
    }

    pub(super) fn supported(&self) -> bool {
        self.supported
    }

    pub(super) fn encode(&self, cell: u32) -> (u8, bool) {
        let key = cell as u8;
        if cell & A_ALTCHARSET == 0 {
            return (key, false);
        }
        let mapped = self.mapped.get(key as usize).copied().unwrap_or(0);
        if mapped != 0 {
            return (mapped, true);
        }
        let byte = SYMBOLS.iter().find(|&&(symbol, _)| symbol == key)
            .map_or(key, |&(_, fallback)| fallback);
        (byte, false)
    }
}

fn narrow(cell: u32) -> Option<Cell> {
    (cell != 0).then_some(Cell::narrow(cell))
}

fn drawn(window: &Window, cell: Option<Cell>, default: u8) -> Cell {
    let mut cell = cell.unwrap_or_else(|| Cell::narrow(u32::from(default) | A_ALTCHARSET));
    cell.packed = window.styled(cell.packed) | (cell.packed & super::WIDTH_MASK);
    window.grid.render_cell(cell)
}

fn draw_border(window: &mut Window, input: [Option<Cell>; 8]) -> c_int {
    if input.iter().flatten().any(|cell| cell.columns() != 1) { return ERR; }
    let [left, right, top, bottom, tl, tr, bl, br] =
        core::array::from_fn(|index| drawn(window, input[index], b"xxqqlkmj"[index]));
    let grid = window.grid;
    let cells = unsafe { cells_mut(window.cells, grid) };
    let (last_row, last_col) = (grid.rows - 1, grid.cols - 1);
    cells[grid.row_range(0)].fill(top);
    cells[grid.row_range(last_row)].fill(bottom);
    for row in 1..last_row {
        grid.write_cell(cells, row, 0, left);
        grid.write_cell(cells, row, last_col, right);
    }
    cells[0] = tl;
    cells[last_col] = tr;
    cells[grid.offset(last_row, 0)] = bl;
    cells[grid.offset(last_row, last_col)] = br;
    window.changed(0..grid.rows);
    OK
}

#[no_mangle]
pub unsafe extern "C" fn wborder(
    window: *mut Window, left: u32, right: u32, top: u32, bottom: u32, tl: u32, tr: u32, bl: u32, br: u32,
) -> c_int {
    unsafe { super::edit_window(window, |win| draw_border(win, [left, right, top, bottom, tl, tr, bl, br].map(narrow))) }
}

#[no_mangle]
pub unsafe extern "C" fn wborder_set(
    window: *mut Window, left: *const CChar, right: *const CChar, top: *const CChar,
    bottom: *const CChar, tl: *const CChar, tr: *const CChar, bl: *const CChar, br: *const CChar,
) -> c_int {
    unsafe {
        super::edit_window(window, |win| {
            let mut cells = [None; 8];
            for (cell, input) in cells.iter_mut().zip([left, right, top, bottom, tl, tr, bl, br]) {
                let Ok(value) = decode(input) else {
                    return ERR;
                };
                *cell = value;
            }
            draw_border(win, cells)
        })
    }
}

#[no_mangle]
pub unsafe extern "C" fn r#box(window: *mut Window, vertical: u32, horizontal: u32) -> c_int {
    unsafe { wborder(window, vertical, vertical, horizontal, horizontal, 0, 0, 0, 0) }
}

#[no_mangle]
pub unsafe extern "C" fn box_set(window: *mut Window, vertical: *const CChar, horizontal: *const CChar) -> c_int {
    let missing = ptr::null();
    unsafe { wborder_set(window, vertical, vertical, horizontal, horizontal, missing, missing, missing, missing) }
}

unsafe fn decode(cell: *const CChar) -> Result<Option<Cell>, ()> {
    match unsafe { cell.as_ref() } {
        Some(cell) => cell.to_cell(),
        None => Ok(None),
    }
}

unsafe fn line(window: *mut Window, cell: Option<Cell>, count: c_int, vertical: bool) -> c_int {
    let address = window;
    let (Some(window), Ok(count)) = (unsafe { window.as_mut() }, usize::try_from(count)) else {
        return ERR;
    };
    if count == 0 {
        return OK;
    }
    let cell = drawn(window, cell, if vertical { b'x' } else { b'q' });
    let grid = window.grid;
    let width = cell.columns();
    if grid.col + width > grid.cols { return ERR; }
    let cells = unsafe { cells_mut(window.cells, grid) };
    let rows = if vertical {
        let rows = grid.row..grid.row + count.min(grid.rows - grid.row);
        for row in rows.clone() {
            grid.write_cell(cells, row, grid.col, cell);
        }
        rows
    } else {
        let count = count.min(grid.cols - grid.col);
        for offset in 0..count / width {
            let col = grid.col + offset * width;
            grid.write_cell(cells, grid.row, col, cell);
        }
        grid.row..grid.row + 1
    };
    window.changed(rows);
    unsafe { super::finish_edit(address, OK) }
}

macro_rules! lines {
    ($base:ident, $wide:ident, $move_base:ident, $move_wide:ident, $vertical:expr) => {
        #[no_mangle]
        pub unsafe extern "C" fn $base(window: *mut Window, cell: u32, count: c_int) -> c_int {
            unsafe { line(window, narrow(cell), count, $vertical) }
        }

        #[no_mangle]
        pub unsafe extern "C" fn $wide(window: *mut Window, cell: *const CChar, count: c_int) -> c_int {
            unsafe { decode(cell) }.map_or(ERR, |cell| unsafe { line(window, cell, count, $vertical) })
        }

        #[no_mangle]
        pub unsafe extern "C" fn $move_base(
            window: *mut Window, row: c_int, col: c_int, cell: u32, count: c_int,
        ) -> c_int {
            if unsafe { wmove(window, row, col) } == ERR {
                return ERR;
            }
            unsafe { $base(window, cell, count) }
        }

        #[no_mangle]
        pub unsafe extern "C" fn $move_wide(
            window: *mut Window, row: c_int, col: c_int, cell: *const CChar, count: c_int,
        ) -> c_int {
            if unsafe { wmove(window, row, col) } == ERR {
                return ERR;
            }
            unsafe { $wide(window, cell, count) }
        }
    };
}

lines!(whline, whline_set, mvwhline, mvwhline_set, false);
lines!(wvline, wvline_set, mvwvline, mvwvline_set, true);
