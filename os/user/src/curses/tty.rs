//! C ABI and POSIX terminal adapter for the screen model.
use core::{ffi::{c_char, c_int}, fmt, mem::size_of, ops::Range, ptr, slice};

use crate::{
    ffi::{__dcpu_mb_cur_max, free, malloc, mbrtowc, MbState},
    poll::{poll, PollFd, POLLIN},
    termios::{Termios, ECHO, ECHONL, ICANON, TCIFLUSH, TCSANOW, VERASE, VMIN, VTIME},
    tcflush, tcgetattr, tcsetattr,
};

use super::{
    input::{Input, KeyMap, KEY_BACKSPACE, KEY_LEFT},
    screen::{stage_columns, with_color_fallback, Cell, Grid, Placement, Viewport, BLANK, BLANK_CELL, COLOR_MASK, WIDTH_MASK},
    terminfo::{padding::{parts, Part}, Delay, Terminal},
};

mod alerts;
mod border;
mod color;
mod copy;
mod cursor;
mod edit;
mod formatted;
mod key_names;
mod line;
mod mode;
mod pad;
mod read;
mod rendition;
mod session;
mod slk;
mod storage;
mod termattrs;
mod wide;
mod window;
pub use alerts::*;
pub use border::*;
pub use color::*;
pub use copy::*;
pub use cursor::*;
pub use edit::*;
pub use formatted::*;
pub use key_names::*;
pub use line::*;
pub use mode::*;
pub use pad::*;
pub use read::*;
pub use rendition::*;
pub use session::*;
pub use slk::*;
pub use storage::*;
pub use termattrs::*;
pub use wide::*;
pub use window::*;

const ERR: c_int = -1;
const OK: c_int = 0;
const A_BOLD: u32 = 1 << 8;
const A_REVERSE: u32 = 1 << 9;
const A_UNDERLINE: u32 = 1 << 10;
const A_STANDOUT: u32 = 1 << 11;
const A_ALTCHARSET: u32 = 1 << 12;
const ATTRIBUTES: u32 = A_BOLD | A_REVERSE | A_UNDERLINE | A_STANDOUT | A_ALTCHARSET;
const RENDITION_MASK: u32 = ATTRIBUTES | COLOR_MASK;
const RENDITIONS: [(u32, &[u8]); 4] = [
    (A_BOLD, b"bold"), (A_UNDERLINE, b"smul"), (A_REVERSE, b"rev"), (A_STANDOUT, b"smso"),
];

pub struct Window {
    grid: Grid,
    placement: Placement,
    cells: *mut Cell,
    parent: *mut Self,
    owner: *mut Screen,
    physical: bool,
    parent_origin: (usize, usize),
    first_child: *mut Self,
    next_sibling: *mut Self,
    attributes: u32,
    timeout: c_int,
    keypad: bool,
    no_escape_timeout: bool,
    clear_on_refresh: bool,
    leave_cursor: bool,
    sync_on_change: bool,
    immediate: bool,
    line_edits: bool,
    char_edits: bool,
    dirty: *mut bool,
}

impl Window {
    fn allocate(grid: Grid, placement: Placement, owner: *mut Screen) -> *mut Self {
        let cells = allocate_cells(grid);
        if cells.is_null() {
            return ptr::null_mut();
        }
        let window = Self::with_cells(grid, placement, cells, owner, ptr::null_mut(), (0, 0));
        if window.is_null() {
            unsafe { free(cells.cast()) };
        } else {
            unsafe {
                (*window).next_sibling = (*owner).windows;
                (*owner).windows = window;
            }
        }
        window
    }

    fn with_cells(
        grid: Grid, placement: Placement, cells: *mut Cell, owner: *mut Screen, parent: *mut Self,
        parent_origin: (usize, usize),
    ) -> *mut Self {
        let Some(bytes) = size_of::<Self>().checked_add(grid.rows) else {
            return ptr::null_mut();
        };
        let window = malloc(bytes).cast::<Self>();
        if window.is_null() {
            return window;
        }
        unsafe {
            // The row flags belong to this window even when its cells are shared.
            let dirty = window.add(1).cast::<bool>();
            dirty.write_bytes(1, grid.rows);
            window.write(Self {
                grid, placement, cells, owner, physical: false, parent, parent_origin, first_child: ptr::null_mut(),
                next_sibling: ptr::null_mut(), attributes: 0,
                timeout: -1, keypad: false, no_escape_timeout: false, clear_on_refresh: false,
                leave_cursor: false, sync_on_change: false, immediate: false,
                line_edits: false, char_edits: true, dirty,
            });
        }
        window
    }

    fn dirty_lines(&self) -> &[bool] {
        unsafe { slice::from_raw_parts(self.dirty, self.grid.rows) }
    }

    fn dirty_lines_mut(&mut self) -> &mut [bool] {
        unsafe { slice::from_raw_parts_mut(self.dirty, self.grid.rows) }
    }

    fn changed(&mut self, rows: Range<usize>) {
        if !rows.is_empty() {
            self.dirty_lines_mut()[rows].fill(true);
            self.sync_change();
        }
    }

    unsafe fn release(window: *mut Self) {
        unsafe {
            let mut link = if let Some(parent) = (*window).parent.as_mut() {
                &mut parent.first_child
            } else {
                free((*window).cells.cast());
                &mut (*(*window).owner).windows
            };
            while *link != window {
                link = &mut (**link).next_sibling;
            }
            *link = (*window).next_sibling;
            free(window.cast());
        }
    }

    fn put(&mut self, cell: u32) -> c_int {
        let cells = unsafe { cells_mut(self.cells, self.grid) };
        let mut changed = 0..0;
        let ok = self.grid.put(cells, self.styled(cell), &mut changed);
        self.changed(changed);
        status(ok)
    }

    fn put_display(&mut self, cell: Cell) -> c_int {
        status(self.place_display(cell).completed)
    }

    fn place_display(&mut self, mut cell: Cell) -> super::screen::CellWrite {
        let cells = unsafe { cells_mut(self.cells, self.grid) };
        let mut changed = 0..0;
        cell.packed = self.styled(cell.packed) | (cell.packed & WIDTH_MASK);
        let result = self.grid.place_cell(cells, cell, &mut changed);
        self.changed(changed);
        result
    }

    fn insert_display(&mut self, mut cell: Cell) -> c_int {
        let cells = unsafe { cells_mut(self.cells, self.grid) };
        let mut changed = 0..0;
        cell.packed = self.styled(cell.packed) | (if cell.is_wide() { cell.packed & WIDTH_MASK } else { 0 });
        let ok = self.grid.insert_display_cell(cells, cell, &mut changed);
        self.changed(changed);
        status(ok)
    }

    fn delete_at_cursor(&mut self) {
        let cells = unsafe { cells_mut(self.cells, self.grid) };
        self.grid.delete_cell(cells);
        self.changed(self.grid.row..self.grid.row + 1);
    }

    fn styled(&self, cell: u32) -> u32 {
        with_color_fallback((cell & (RENDITION_MASK | 0xff)) | (self.attributes & ATTRIBUTES), self.attributes)
    }

    fn set_background(&mut self, cell: u32, apply: bool) {
        let rendition = cell & RENDITION_MASK;
        let background = match cell as u8 {
            0 => Cell::narrow(rendition | BLANK),
            byte @ b' '..=b'~' => Cell::narrow(rendition | u32::from(byte)),
            _ => Cell::narrow(rendition).with_glyph(self.grid.background),
        };
        self.change_background(background, apply);
    }

    fn change_background(&mut self, background: Cell, apply: bool) {
        let old = core::mem::replace(&mut self.grid.background, background);
        self.attributes = (self.attributes & !(old.packed & ATTRIBUTES)) | (background.packed & ATTRIBUTES);
        if apply {
            let cells = unsafe { cells_mut(self.cells, self.grid) };
            let mut changed = 0..0;
            self.grid.apply_background(cells, old, &mut changed);
            self.changed(changed);
        }
    }
}

fn allocate_cells(grid: Grid) -> *mut Cell {
    let count = grid.storage_len();
    let Some(bytes) = count.checked_mul(size_of::<Cell>()) else {
        return ptr::null_mut();
    };
    let cells = if bytes <= isize::MAX as usize { malloc(bytes).cast::<Cell>() } else { ptr::null_mut() };
    if !cells.is_null() {
        unsafe { cells_mut(cells, grid).fill(BLANK_CELL) };
    }
    cells
}

unsafe fn cells_mut<'a>(cells: *mut Cell, grid: Grid) -> &'a mut [Cell] {
    unsafe { slice::from_raw_parts_mut(cells, grid.storage_len()) }
}

pub struct Screen {
    terminal: Terminal,
    input_fd: c_int,
    input_tty: bool,
    typeahead_fd: c_int,
    line_chars: border::LineChars,
    colors: Option<color::ColorState>,
    labels: Option<slk::Labels>,
    key_map: Option<KeyMap>,
    grid: Grid,
    area: Grid,
    top: usize,
    pending: *mut Cell,
    redraw: *mut bool,
    char_edits: *mut bool,
    line_edits: bool,
    visible: *mut Window,
    standard: *mut Window,
    windows: *mut Window,
    cursor: Option<(usize, usize)>,
    cursor_visibility: Option<c_int>,
    shell: Termios,
    program: Termios,
    saved: Option<Termios>,
    applied: Termios,
    active: bool,
    newline: bool,
    meta_input: Option<bool>,
    echo: bool,
    application_keys: Option<bool>,
    input: Input,
    clear: bool,
    painted: Option<crate::client::TerminalOutputState>,
    inherited: bool,
}

// Curses publishes the selected screen through process-wide C globals.
// Applications serialize screen selection and calls using those globals.
static mut SCREEN: *mut Screen = ptr::null_mut();

#[no_mangle]
pub static mut stdscr: *mut Window = ptr::null_mut();
#[no_mangle]
pub static mut curscr: *mut Window = ptr::null_mut();
#[no_mangle]
pub static mut LINES: c_int = 0;
#[no_mangle]
pub static mut COLS: c_int = 0;

unsafe fn screen() -> Option<&'static mut Screen> {
    unsafe { SCREEN.as_mut() }
}

fn status(ok: bool) -> c_int {
    if ok { OK } else { ERR }
}

fn write_all(fd: c_int, mut bytes: &[u8]) -> fmt::Result {
    while !bytes.is_empty() {
        let written = crate::write(fd, bytes).map_err(|_| fmt::Error)?;
        if written == 0 {
            return Err(fmt::Error);
        }
        bytes = &bytes[written..];
    }
    Ok(())
}

impl Screen {
    fn output_state(&self) -> Option<crate::client::TerminalOutputState> {
        if self.terminal.capability(b"rmcup").is_some_and(|bytes| !bytes.is_empty())
            && self.terminal.boolean_capability(b"nrrmc")
        {
            return None;
        }
        crate::client::terminal_output_state(self.terminal.output_fd()).ok()
    }

    fn resume(&mut self) -> Result<(), u32> {
        if !self.active {
            self.install_mode(self.program)?;
            if self.meta_input.is_some_and(|enabled| self.emit_meta(enabled).is_err()) {
                let _ = self.install_mode(self.shell);
                return Err(crate::EIO);
            }
            if let Some(visibility) = self.cursor_visibility {
                if self.emit_cursor_visibility(visibility).is_err() {
                    let _ = self.install_mode(self.shell);
                    return Err(crate::EIO);
                }
            }
            if let Some(colors) = &self.colors {
                if colors.restore_palette(&mut self.terminal).is_err() {
                    let mut output = Output::new(&self.terminal);
                    let _ = colors.restore_defaults(&self.terminal, &mut output).and_then(|_| output.flush());
                    let _ = self.install_mode(self.shell);
                    return Err(crate::EIO);
                }
            }
            self.clear = true;
            if let Some(labels) = &mut self.labels {
                labels.resume();
            }
            self.active = true;
        }
        Ok(())
    }

    fn cursor_capability(&self, visibility: c_int) -> Option<&[u8]> {
        let name = [b"civis", b"cnorm", b"cvvis"].get(visibility as usize)?;
        self.terminal.capability(*name).filter(|bytes| !bytes.is_empty())
    }

    fn emit_cursor_visibility(&self, visibility: c_int) -> fmt::Result {
        let capability = self.cursor_capability(visibility).ok_or(fmt::Error)?;
        let mut output = Output::new(&self.terminal);
        output.capability(capability, 1)?;
        output.flush()
    }

    fn set_application_keys(&mut self, enabled: bool) -> fmt::Result {
        if self.application_keys != Some(enabled) {
            if self.terminal.capability(b"smkx").is_none_or(<[u8]>::is_empty)
                || self.terminal.capability(b"rmkx").is_none_or(<[u8]>::is_empty)
            {
                return Ok(());
            }
            self.application_keys = None;
            let mut output = Output::new(&self.terminal);
            output.optional(&self.terminal, if enabled { b"smkx" } else { b"rmkx" }, 1)?;
            output.flush()?;
            self.application_keys = Some(enabled);
        }
        Ok(())
    }

    fn paint(&mut self) -> fmt::Result {
        self.resume().map_err(|_| fmt::Error)?;
        let typeahead_fd = self.typeahead_fd;
        if input_pending(typeahead_fd, 0) {
            return Ok(());
        }
        let before = self.output_state();
        let previous = self.painted.take();
        let current = unsafe { &mut *self.visible };
        let confirmed = before.is_some() && previous == before && !current.dirty_lines().contains(&true);
        if core::mem::take(&mut self.inherited) && !confirmed {
            self.clear = true;
        }
        let pending = unsafe { slice::from_raw_parts(self.pending, self.grid.rows * self.grid.cols) };
        let visible = unsafe { cells_mut(current.cells, current.grid) };
        let redraw = unsafe { slice::from_raw_parts_mut(self.redraw, self.grid.storage_len()) };
        let char_edits = unsafe { slice::from_raw_parts_mut(self.char_edits, self.grid.rows) };
        if let Some(row) = self.labels.as_ref().and_then(slk::Labels::forced_row) {
            visible[self.grid.row_range(row)].fill(Cell::narrow(u32::MAX));
        }
        let mut physical_cursor = (current.grid.row, current.grid.col);
        let mut output = Output::new(&self.terminal);
        let mut sequence = [0; 256];
        let repaint = self.clear || current.clear_on_refresh;
        let filtered = self.terminal.is_filtered();
        let mut rewrite_line = false;
        if repaint {
            if self.line_chars.supported() {
                output.optional(&self.terminal, b"rmacs", 1)?;
                output.optional(&self.terminal, b"enacs", 1)?;
            }
            output.optional(&self.terminal, b"sgr0", 1)?;
            if filtered {
                if let Some(erase) = self.terminal.capability(b"el").filter(|bytes| !bytes.is_empty()) {
                    output.optional(&self.terminal, b"home", 1)?;
                    output.capability(erase, 1)?;
                    visible.fill(BLANK_CELL);
                    redraw.fill(false);
                } else {
                    rewrite_line = true;
                }
            } else {
                let clear = self.terminal.capability(b"clear").ok_or(fmt::Error)?;
                output.capability(clear, self.grid.rows as u32)?;
                visible.fill(BLANK_CELL);
                redraw.fill(false);
            }
            physical_cursor = (0, 0);
        } else if confirmed && self.line_edits && !filtered && !redraw.contains(&true) {
            if let Some(row) = shift_terminal_lines(
                &mut self.terminal, &mut output, self.grid, pending, visible,
            )? {
                physical_cursor = (row, 0);
            }
        }
        let mut attributes = None;
        let mut colored = false;
        let mut alternate = false;
        let mut deferred = false;
        let mut checked_bytes = 0;
        let mut geometry_matches = None;
        let supports_attributes = self.terminal.capability(b"sgr0").is_some_and(|bytes| !bytes.is_empty());
        let can_shift_chars = confirmed && !repaint && !filtered && supports_attributes && char_edits.contains(&true)
            && !self.terminal.boolean_capability(b"in")
            && self.terminal.numeric_capability(b"xmc").unwrap_or(0) == 0
            && (!self.terminal.boolean_capability(b"bce")
                || self.terminal.capability(b"op").is_some_and(|bytes| !bytes.is_empty()));
        for (row, ((wanted, shown), damaged)) in pending.chunks_exact(self.grid.cols)
            .zip(visible.chunks_exact_mut(self.grid.cols))
            .zip(redraw.chunks_exact_mut(self.grid.cols)).enumerate()
        {
            if typeahead_fd >= 0 && row != 0 && row % 5 == 0
                && (output.length != 0 || output.written != checked_bytes)
            {
                output.flush()?;
                checked_bytes = output.written;
                if input_pending(typeahead_fd, 0) {
                    deferred = true;
                    break;
                }
            }
            let allow_shift = core::mem::take(&mut char_edits[row]);
            if can_shift_chars && allow_shift && !damaged.contains(&true) {
                if let Some(col) = shift_terminal_chars(
                    &mut self.terminal, &mut output, self.grid, row, wanted, shown, &mut geometry_matches,
                )? {
                    physical_cursor = (row, col);
                    attributes = None;
                    colored = false;
                    alternate = false;
                }
            }
            let passes = if filtered {
                // A carriage return plus a prefix rewrite works even on a
                // terminal with neither horizontal addressing nor backspace.
                let changed_end = if rewrite_line {
                    wanted.len()
                } else {
                    wanted.iter().zip(shown.iter()).zip(damaged.iter())
                        .rposition(|((cell, old), &damaged)| damaged || !display_matches(cell, old))
                        .map_or(0, |col| col + 1)
                };
                let caret = self.cursor.map(|(_, col)| col - usize::from(wanted[col].is_trail()));
                let first = caret.map_or(changed_end, |col| changed_end.max(col));
                [Some(first).filter(|&end| end != 0 || caret.is_some()), caret.filter(|&col| col < first)]
            } else {
                [Some(wanted.len()), None]
            };
            for limit in passes.into_iter().flatten() {
                if filtered {
                    output.optional(&self.terminal, b"home", 1)?;
                    physical_cursor = (0, 0);
                }
                let mut end = 0;
                while end < limit {
                    let width = wanted[end].columns();
                    if !filtered && !display_changed(wanted, shown, damaged, end) {
                        end += width;
                        continue;
                    }
                    if !filtered {
                        output.cursor(&mut self.terminal, (row, end), &mut sequence)?;
                    }
                    while end < limit {
                        if !filtered && !display_changed(wanted, shown, damaged, end) {
                            break;
                        }
                        let cell = display_cell(wanted[end]);
                        let style = cell.packed & (RENDITION_MASK & !A_ALTCHARSET);
                        if supports_attributes && attributes != Some(style) {
                            if alternate {
                                output.optional(&self.terminal, b"rmacs", 1)?;
                                alternate = false;
                            }
                            output.optional(&self.terminal, b"sgr0", 1)?;
                            if colored {
                                output.optional(&self.terminal, b"op", 1)?;
                            }
                            for (flag, code) in RENDITIONS {
                                if style & flag != 0 {
                                    output.optional(&self.terminal, code, 1)?;
                                }
                            }
                            colored = if let Some(colors) = &self.colors {
                                colors.emit(style, &mut self.terminal, &mut output, &mut sequence)?
                            } else {
                                false
                            };
                            attributes = Some(style);
                        }
                        let (byte, new_alternate) = if cell.is_wide() { (0, false) } else { self.line_chars.encode(cell.packed) };
                        if new_alternate != alternate {
                            let code: &[u8] = if new_alternate { b"smacs" } else { b"rmacs" };
                            output.optional(&self.terminal, code, 1)?;
                            alternate = new_alternate;
                        }
                        if cell.is_wide() {
                            for code in cell.text.into_iter().take_while(|&code| code != 0) {
                                let mut utf8 = [0; 4];
                                let character = char::from_u32(code).ok_or(fmt::Error)?;
                                for &byte in character.encode_utf8(&mut utf8).as_bytes() {
                                    output.write_byte(byte)?;
                                }
                            }
                        } else {
                            output.write_byte(byte)?;
                        }
                        shown[end] = cell;
                        damaged[end] = false;
                        if cell.columns() == 2 {
                            shown[end + 1] = wanted[end + 1];
                            damaged[end + 1] = false;
                        }
                        end += cell.columns();
                    }
                    physical_cursor = (row, end.min(self.grid.cols - 1));
                }
            }
        }
        if alternate {
            output.optional(&self.terminal, b"rmacs", 1)?;
        }
        if attributes.is_some() {
            output.optional(&self.terminal, b"sgr0", 1)?;
            if colored {
                output.optional(&self.terminal, b"op", 1)?;
            }
        }
        if !deferred {
            if let Some(labels) = &self.labels {
                labels.emit(&mut self.terminal, &mut output)?;
            }
            if let Some(cursor) = self.cursor.filter(|_| !filtered) {
                output.cursor(&mut self.terminal, cursor, &mut sequence)?;
                physical_cursor = cursor;
            }
        }
        output.flush()?;
        if !deferred {
            if let Some(labels) = &mut self.labels {
                labels.mark_emitted();
            }
        }
        if let Some(before) = before.filter(|_| !deferred && output.preserves_byte_count && (repaint || confirmed)) {
            // Curses normally emits printable cells and escape sequences.
            // Output processing and any other write invalidate byte equality.
            self.painted = self.output_state().filter(|after| {
                after.device == before.device
                    && before.generation.checked_add(output.written) == Some(after.generation)
            });
        }
        current.dirty_lines_mut().fill(false);
        current.grid.move_to(physical_cursor.0, physical_cursor.1);
        current.clear_on_refresh = false;
        self.clear = false;
        Ok(())
    }
}

fn shift_terminal_lines(
    terminal: &mut Terminal, output: &mut Output, grid: Grid, pending: &[Cell], visible: &mut [Cell],
) -> Result<Option<usize>, fmt::Error> {
    let cols = grid.cols;
    let split = visible.len() - cols;
    let equal = |wanted: &[Cell], shown: &[Cell]| wanted.iter().zip(shown).all(|(cell, old)| display_matches(cell, old));
    let changed_rows = pending.chunks_exact(cols).zip(visible.chunks_exact(cols))
        .filter(|(wanted, shown)| !equal(wanted, shown)).take(2).count();
    if grid.rows < 3 || changed_rows < 2 {
        return Ok(None);
    }
    let up = equal(&pending[..split], &visible[cols..]);
    if !up && !equal(&pending[cols..], &visible[..split]) {
        return Ok(None);
    }
    if !terminal_geometry_matches(terminal, grid) {
        return Ok(None);
    }

    let bottom = grid.rows - 1;
    let mut region = [0; 256];
    let Some(region_len) = terminal.expand_capability(b"csr", [0, bottom as i32, 0, 0, 0, 0, 0, 0, 0], &mut region)
        .filter(|&length| length != 0) else { return Ok(None) };
    let (multiple, single, index): (&[u8], &[u8], &[u8]) =
        if up { (b"dl", b"dl1", b"ind") } else { (b"il", b"il1", b"ri") };
    let mut command = [0; 256];
    let direct = terminal.expand_capability(multiple, [1, 0, 0, 0, 0, 0, 0, 0, 0], &mut command)
        .filter(|&length| length != 0);
    let has_single = terminal.capability(single).is_some_and(|bytes| !bytes.is_empty());
    let row = if up && direct.is_none() && !has_single { bottom } else { 0 };
    let mut cursor = [0; 256];
    let Some(cursor_len) = terminal.cursor(row as i32, 0, &mut cursor).filter(|&length| length != 0) else {
        return Ok(None);
    };
    let exposed_row = if up { bottom } else { 0 };
    let mut exposed_cursor = [0; 256];
    let Some(exposed_len) = terminal.cursor(exposed_row as i32, 0, &mut exposed_cursor).filter(|&length| length != 0) else {
        return Ok(None);
    };
    let Some(erase) = terminal.capability(b"el").filter(|bytes| !bytes.is_empty()) else {
        return Ok(None);
    };
    let Some(command) = direct.map(|length| &command[..length])
        .or_else(|| terminal.capability(single).filter(|bytes| !bytes.is_empty()))
        .or_else(|| terminal.capability(index).filter(|bytes| !bytes.is_empty())) else {
        return Ok(None);
    };
    output.capability(&region[..region_len], grid.rows as u32)?;
    output.capability(&cursor[..cursor_len], 1)?;
    output.capability(command, grid.rows as u32)?;
    output.capability(&exposed_cursor[..exposed_len], 1)?;
    output.optional(terminal, b"sgr0", 1)?;
    output.optional(terminal, b"op", 1)?;
    // Erase retained display memory and ensure the new row has default rendition.
    output.capability(erase, 1)?;
    let exposed = if up {
        visible.copy_within(cols.., 0);
        split..visible.len()
    } else {
        visible.copy_within(..split, cols);
        0..cols
    };
    visible[exposed].fill(BLANK_CELL);
    Ok(Some(exposed_row))
}

fn terminal_geometry_matches(terminal: &Terminal, grid: Grid) -> bool {
    crate::tcgetwinsize(terminal.output_fd()).is_ok_and(|size| {
        usize::from(size.ws_row) == grid.rows && usize::from(size.ws_col) == grid.cols
    })
}

fn shift_terminal_chars(
    terminal: &mut Terminal, output: &mut Output, grid: Grid, row: usize, wanted: &[Cell],
    shown: &mut [Cell], geometry_matches: &mut Option<bool>,
) -> Result<Option<usize>, fmt::Error> {
    if wanted.iter().chain(shown.iter()).any(|cell| cell.packed & WIDTH_MASK != 0) {
        return Ok(None);
    }
    let mut changes = wanted.iter().zip(shown.iter()).enumerate()
        .filter(|(_, (wanted, shown))| !display_matches(wanted, shown));
    let Some((start, _)) = changes.next() else { return Ok(None) };
    // The cursor, rendition resets and edit command can cost more than a short rewrite.
    if changes.nth(22).is_none() {
        return Ok(None);
    }
    let last = grid.cols - 1;
    let equal = |wanted: &[Cell], shown: &[Cell]| wanted.iter().zip(shown).all(|(cell, old)| display_matches(cell, old));
    let insert = equal(&wanted[start + 1..], &shown[start..last]);
    if !insert && !equal(&wanted[start..last], &shown[start + 1..]) {
        return Ok(None);
    }
    let (multiple, single, modes): (&[u8], &[u8], &[&[u8]]) = if insert {
        (b"ich", b"ich1", &[b"smir", b"rmir", b"ip"])
    } else {
        (b"dch", b"dch1", &[b"smdc", b"rmdc"])
    };
    if modes.iter().any(|mode| terminal.capability(mode).is_some_and(|bytes| !bytes.is_empty())) {
        return Ok(None);
    }
    let mut command = [0; 256];
    let repeated = terminal.expand_capability(multiple, [1, 0, 0, 0, 0, 0, 0, 0, 0], &mut command)
        .filter(|&length| length != 0);
    if repeated.is_none() && terminal.capability(single).is_none_or(<[u8]>::is_empty) {
        return Ok(None);
    }
    if !*geometry_matches.get_or_insert_with(|| terminal_geometry_matches(terminal, grid)) {
        return Ok(None);
    }
    let mut cursor = [0; 256];
    let Some(cursor_len) = terminal.cursor(row as i32, start as i32, &mut cursor).filter(|&n| n != 0) else {
        return Ok(None);
    };
    let mut exposed = [0; 256];
    let tail = if insert {
        None
    } else {
        let Some(length) = terminal.cursor(row as i32, last as i32, &mut exposed).filter(|&n| n != 0) else {
            return Ok(None);
        };
        let Some(erase) = terminal.capability(b"el").filter(|bytes| !bytes.is_empty()) else {
            return Ok(None);
        };
        Some((&exposed[..length], erase))
    };
    let Some(command) = repeated.map(|length| &command[..length]).or_else(|| terminal.capability(single)) else {
        return Ok(None);
    };
    output.optional(terminal, b"rmacs", 1)?;
    output.optional(terminal, b"sgr0", 1)?;
    output.optional(terminal, b"op", 1)?;
    output.capability(&cursor[..cursor_len], 1)?;
    output.capability(command, 1)?;
    if let Some((cursor, erase)) = tail {
        output.capability(cursor, 1)?;
        output.capability(erase, 1)?;
        shown.copy_within(start + 1.., start);
        shown[last] = BLANK_CELL;
        Ok(Some(last))
    } else {
        shown.copy_within(start..last, start + 1);
        shown[start] = BLANK_CELL;
        Ok(Some(start))
    }
}

fn display_cell(cell: Cell) -> Cell {
    if cell.is_wide() || cell.is_trail() {
        cell
    } else {
        Cell::narrow(display_narrow(cell.packed))
    }
}

fn display_narrow(cell: u32) -> u32 {
    if matches!(cell as u8, b' '..=b'~') { cell } else { (cell & RENDITION_MASK) | BLANK }
}

fn display_matches(wanted: &Cell, shown: &Cell) -> bool {
    if wanted.is_wide() || wanted.is_trail() {
        wanted == shown
    } else {
        !shown.is_wide() && display_narrow(wanted.packed) == shown.packed
    }
}

fn display_changed(wanted: &[Cell], shown: &[Cell], damaged: &[bool], col: usize) -> bool {
    damaged[col] || !display_matches(&wanted[col], &shown[col])
        || wanted[col].columns() == 2 && (damaged[col + 1] || !display_matches(&wanted[col + 1], &shown[col + 1]))
}

struct Output {
    fd: c_int,
    bytes: [u8; 256],
    length: usize,
    written: u32,
    preserves_byte_count: bool,
    delay: Delay,
}

impl Output {
    fn new(terminal: &Terminal) -> Self {
        Self {
            fd: terminal.output_fd(), bytes: [0; 256], length: 0, written: 0,
            preserves_byte_count: true, delay: Delay::new(Some(terminal)),
        }
    }

    fn flush(&mut self) -> fmt::Result {
        write_all(self.fd, &self.bytes[..self.length])?;
        self.written = self.written.saturating_add(self.length as u32);
        self.length = 0;
        Ok(())
    }

    fn write_byte(&mut self, byte: u8) -> fmt::Result {
        if self.length == self.bytes.len() {
            self.flush()?;
        }
        self.bytes[self.length] = byte;
        self.length += 1;
        self.preserves_byte_count &= !matches!(byte, b'\r' | b'\n');
        Ok(())
    }
    fn capability(&mut self, sequence: &[u8], lines: u32) -> fmt::Result {
        for part in parts(sequence, lines) {
            match part {
                Part::Bytes(bytes) => {
                    for &byte in bytes {
                        self.write_byte(byte)?;
                    }
                }
                Part::Delay { micros, mandatory } => {
                    if self.delay.required(micros, mandatory) {
                        self.flush()?;
                        Delay::sleep(u64::from(micros)).map_err(|_| fmt::Error)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn optional(&mut self, terminal: &Terminal, code: &[u8], lines: u32) -> fmt::Result {
        if let Some(sequence) = terminal.capability(code) {
            self.capability(sequence, lines)?;
        }
        Ok(())
    }

    fn cursor(&mut self, terminal: &mut Terminal, (row, col): (usize, usize), buffer: &mut [u8]) -> fmt::Result {
        let length = terminal.cursor(row as i32, col as i32, buffer).filter(|&length| length != 0).ok_or(fmt::Error)?;
        self.capability(&buffer[..length], 1)
    }
}

#[no_mangle]
pub unsafe extern "C" fn endwin() -> c_int {
    let Some(screen) = (unsafe { screen() }).filter(|screen| screen.active) else {
        return ERR;
    };
    if screen.install_mode(screen.shell).is_err() {
        return ERR;
    }
    screen.active = false;
    let rows = screen.grid.rows;
    let keys = screen.set_application_keys(false);
    let meta = if screen.meta_input == Some(true) { screen.emit_meta(false) } else { Ok(()) };
    let visibility = if matches!(screen.cursor_visibility, Some(0 | 2)) && screen.cursor_capability(1).is_some() {
        screen.emit_cursor_visibility(1)
    } else {
        Ok(())
    };
    let mut output = Output::new(&screen.terminal);
    let cursor = (|| {
        if screen.line_chars.supported() {
            output.optional(&screen.terminal, b"rmacs", 1)?;
        }
        output.optional(&screen.terminal, b"sgr0", 1)?;
        if let Some(colors) = &screen.colors {
            colors.restore_defaults(&screen.terminal, &mut output)?;
        }
        output.cursor(&mut screen.terminal, (rows - 1, 0), &mut [0; 256])?;
        output.write_byte(b'\r')?;
        output.write_byte(b'\n')?;
        output.flush()
    })();
    status(keys.and(meta).and(visibility).and(cursor).is_ok())
}

#[no_mangle]
pub unsafe extern "C" fn isendwin() -> bool {
    unsafe { screen() }.is_some_and(|screen| !screen.active)
}

#[no_mangle]
pub unsafe extern "C" fn newwin(rows: c_int, cols: c_int, row: c_int, col: c_int) -> *mut Window {
    let Some(screen) = (unsafe { screen() }) else {
        return ptr::null_mut();
    };
    let Some((grid, _)) = screen.area.subgrid(rows, cols, row, col) else {
        return ptr::null_mut();
    };
    Window::allocate(grid.packed(), Placement::Window(row as usize, col as usize), unsafe { SCREEN })
}

#[no_mangle]
pub unsafe extern "C" fn delwin(window: *mut Window) -> c_int {
    let Some(win) = (unsafe { window.as_ref() }) else { return ERR };
    let owner = unsafe { &*win.owner };
    if window == owner.standard || window == owner.visible || !win.first_child.is_null() {
        return ERR;
    }
    unsafe { Window::release(window) };
    OK
}

#[no_mangle]
pub unsafe extern "C" fn wmove(window: *mut Window, row: c_int, col: c_int) -> c_int {
    status(unsafe { window.as_mut() }.is_some_and(|window| window.grid.move_to(row as usize, col as usize)))
}

#[no_mangle]
pub unsafe extern "C" fn waddch(window: *mut Window, cell: u32) -> c_int {
    unsafe { edit_window(window, |win| win.put(cell)) }
}

#[no_mangle]
pub unsafe extern "C" fn mvwaddch(window: *mut Window, row: c_int, col: c_int, cell: u32) -> c_int {
    if unsafe { wmove(window, row, col) } == ERR {
        return ERR;
    }
    unsafe { waddch(window, cell) }
}

unsafe fn finish_edit(window: *mut Window, result: c_int) -> c_int {
    let win = unsafe { &*window };
    if win.immediate && win.owner == unsafe { SCREEN } && matches!(win.placement, Placement::Window(..))
        && win.dirty_lines().contains(&true)
    {
        let refreshed = unsafe { wrefresh(window) };
        if result == OK {
            return refreshed;
        }
    }
    result
}

unsafe fn edit_window(window: *mut Window, edit: impl FnOnce(&mut Window) -> c_int) -> c_int {
    let Some(win) = (unsafe { window.as_mut() }) else { return ERR };
    let result = edit(win);
    unsafe { finish_edit(window, result) }
}

#[no_mangle]
pub unsafe extern "C" fn immedok(window: *mut Window, enabled: bool) {
    if let Some(window) = unsafe { window.as_mut() } {
        window.immediate = enabled;
    }
}

unsafe fn echo_edit(window: *mut Window, edit: impl FnOnce(&mut Window) -> c_int) -> c_int {
    let Some(win) = (unsafe { window.as_mut() }) else { return ERR };
    if edit(win) == ERR {
        return unsafe { finish_edit(window, ERR) };
    }
    unsafe { wrefresh(window) }
}

#[no_mangle]
pub unsafe extern "C" fn wechochar(window: *mut Window, cell: u32) -> c_int {
    unsafe { echo_edit(window, |win| win.put(cell)) }
}

#[no_mangle]
pub unsafe extern "C" fn waddnstr(window: *mut Window, text: *const c_char, count: c_int) -> c_int {
    if text.is_null() {
        return ERR;
    }
    unsafe {
        edit_window(window, |win| {
            let limit = usize::try_from(count).unwrap_or(usize::MAX);
            let mut index = 0;
            let mut state = MbState::default();
            while index < limit {
                let byte = text.add(index).read() as u8;
                if byte == 0 {
                    break;
                }
                if byte.is_ascii() {
                    if win.put(u32::from(byte)) == ERR {
                        return ERR;
                    }
                    index += 1;
                    continue;
                }
                let mut character = 0;
                let length = mbrtowc(&mut character, text.add(index), (limit - index).min(__dcpu_mb_cur_max()), &mut state);
                if length == usize::MAX - 1 {
                    break;
                }
                if length == usize::MAX || wide::put(win, CChar::new(character, 0, 0)) == ERR {
                    return ERR;
                }
                index += length;
            }
            OK
        })
    }
}

#[no_mangle]
pub unsafe extern "C" fn mvwaddnstr(
    window: *mut Window, row: c_int, col: c_int, text: *const c_char, count: c_int,
) -> c_int {
    if unsafe { wmove(window, row, col) } == ERR {
        return ERR;
    }
    unsafe { waddnstr(window, text, count) }
}

#[no_mangle]
pub unsafe extern "C" fn wbkgdset(window: *mut Window, background: u32) {
    if let Some(window) = unsafe { window.as_mut() } {
        window.set_background(background, false);
    }
}

#[no_mangle]
pub unsafe extern "C" fn wbkgd(window: *mut Window, background: u32) -> c_int {
    unsafe { edit_window(window, |win| { win.set_background(background, true); OK }) }
}

#[no_mangle]
pub unsafe extern "C" fn getbkgd(window: *mut Window) -> u32 {
    unsafe { window.as_ref() }.map_or(ERR as u32, |window| window.grid.background.legacy())
}

#[no_mangle]
pub unsafe extern "C" fn werase(window: *mut Window) -> c_int {
    unsafe { edit_window(window, erase) }
}

#[no_mangle]
pub unsafe extern "C" fn wclear(window: *mut Window) -> c_int {
    unsafe { edit_window(window, |win| { win.clear_on_refresh = true; erase(win) }) }
}

fn erase(window: &mut Window) -> c_int {
    window.grid.move_to(0, 0);
    clear_from_cursor(window, true)
}

fn clear_from_cursor(window: &mut Window, to_bottom: bool) -> c_int {
    let cells = unsafe { cells_mut(window.cells, window.grid) };
    let mut changed = 0..0;
    window.grid.clear_from_cursor(cells, to_bottom, &mut changed);
    window.changed(changed);
    OK
}

#[no_mangle]
pub unsafe extern "C" fn wclrtoeol(window: *mut Window) -> c_int {
    unsafe { edit_window(window, |win| clear_from_cursor(win, false)) }
}

#[no_mangle]
pub unsafe extern "C" fn wclrtobot(window: *mut Window) -> c_int {
    unsafe { edit_window(window, |win| clear_from_cursor(win, true)) }
}

#[no_mangle]
pub unsafe extern "C" fn clearok(window: *mut Window, enabled: bool) -> c_int {
    let Some(window) = (unsafe { window.as_mut() }) else {
        return ERR;
    };
    window.clear_on_refresh = enabled;
    OK
}

#[no_mangle]
pub unsafe extern "C" fn idlok(window: *mut Window, enabled: bool) -> c_int {
    let Some(win) = (unsafe { window.as_mut() }) else {
        return ERR;
    };
    win.line_edits = enabled;
    if !enabled {
        unsafe { (*win.owner).line_edits = false };
    }
    OK
}

#[no_mangle]
pub unsafe extern "C" fn idcok(window: *mut Window, enabled: bool) {
    if let Some(win) = unsafe { window.as_mut() } {
        win.char_edits = enabled;
        if !enabled {
            let screen = unsafe { &mut *win.owner };
            unsafe { slice::from_raw_parts_mut(screen.char_edits, screen.grid.rows) }.fill(false);
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn leaveok(window: *mut Window, enabled: bool) -> c_int {
    let Some(window) = (unsafe { window.as_mut() }) else {
        return ERR;
    };
    window.leave_cursor = enabled;
    OK
}

#[no_mangle]
pub unsafe extern "C" fn curs_set(visibility: c_int) -> c_int {
    let Some(screen) = (unsafe { screen() }) else {
        return ERR;
    };
    if screen.cursor_capability(visibility).is_none()
        || (screen.active && Some(visibility) != screen.cursor_visibility && screen.emit_cursor_visibility(visibility).is_err())
    {
        return ERR;
    }
    screen.cursor_visibility.replace(visibility).unwrap_or(1)
}

#[no_mangle]
pub unsafe extern "C" fn scrollok(window: *mut Window, enabled: bool) -> c_int {
    let Some(window) = (unsafe { window.as_mut() }) else {
        return ERR;
    };
    window.grid.scroll_enabled = enabled;
    OK
}

#[no_mangle]
pub unsafe extern "C" fn wsetscrreg(window: *mut Window, top: c_int, bottom: c_int) -> c_int {
    status(unsafe { window.as_mut() }
        .is_some_and(|window| window.grid.set_scroll_region(top as usize, bottom as usize)))
}

#[no_mangle]
pub unsafe extern "C" fn wscrl(window: *mut Window, lines: c_int) -> c_int {
    unsafe {
        edit_window(window, |win| {
            let cells = cells_mut(win.cells, win.grid);
            let mut changed = 0..0;
            let ok = win.grid.scroll(cells, lines, &mut changed);
            win.changed(changed);
            status(ok)
        })
    }
}

#[no_mangle]
pub unsafe extern "C" fn setscrreg(top: c_int, bottom: c_int) -> c_int {
    unsafe { wsetscrreg(stdscr, top, bottom) }
}

#[no_mangle]
pub unsafe extern "C" fn scrl(lines: c_int) -> c_int {
    unsafe { wscrl(stdscr, lines) }
}

#[no_mangle]
pub unsafe extern "C" fn scroll(window: *mut Window) -> c_int {
    unsafe { wscrl(window, 1) }
}

#[no_mangle]
pub unsafe extern "C" fn wnoutrefresh(window: *mut Window) -> c_int {
    let Some(screen) = (unsafe { screen() }) else {
        return ERR;
    };
    if window == screen.visible {
        // Keep the staged frame and force its repaint.
        screen.clear = true;
        return OK;
    }
    let Some(window) = (unsafe { window.as_mut() }) else {
        return ERR;
    };
    if window.owner != unsafe { SCREEN } {
        return ERR;
    }
    let Placement::Window(row, col) = window.placement else {
        return ERR;
    };
    let row = row + if window.physical { 0 } else { screen.top };
    screen.line_edits = window.line_edits && (row, col) == (0, 0)
        && window.grid.rows == screen.grid.rows && window.grid.cols == screen.grid.cols;
    window.sync_down();
    let pending = unsafe { cells_mut(screen.pending, screen.grid) };
    let char_edits = unsafe { slice::from_raw_parts_mut(screen.char_edits, screen.grid.rows) };
    let grid = window.grid;
    let allow_char_edits = window.char_edits && col == 0 && grid.cols == screen.grid.cols;
    let cells = unsafe { slice::from_raw_parts(window.cells, grid.storage_len()) };
    for (offset, dirty) in window.dirty_lines_mut().iter_mut().enumerate() {
        if core::mem::take(dirty) {
            char_edits[row + offset] = allow_char_edits;
            let line = &cells[grid.row_range(offset)];
            stage_columns(&mut pending[screen.grid.row_range(row + offset)], col, line, grid.background);
        }
    }
    screen.cursor = (!window.leave_cursor).then_some((row + window.grid.row, col + window.grid.col));
    screen.clear |= core::mem::take(&mut window.clear_on_refresh);
    OK
}

#[no_mangle]
pub unsafe extern "C" fn doupdate() -> c_int {
    let Some(screen) = (unsafe { screen() }) else {
        return ERR;
    };
    if screen.paint().is_err() {
        screen.clear = true;
        return ERR;
    }
    OK
}

#[no_mangle]
pub unsafe extern "C" fn wrefresh(window: *mut Window) -> c_int {
    if unsafe { wnoutrefresh(window) } == ERR {
        return ERR;
    }
    unsafe { doupdate() }
}

#[no_mangle]
pub unsafe extern "C" fn typeahead(fd: c_int) -> c_int {
    let Some(screen) = (unsafe { screen() }) else {
        return ERR;
    };
    if fd != -1 && crate::fcntl(fd, crate::F_GETFD, 0).is_err() {
        return ERR;
    }
    screen.typeahead_fd = fd;
    OK
}

unsafe fn set_echo(enabled: bool) -> c_int {
    let Some(screen) = (unsafe { screen() }) else {
        return ERR;
    };
    screen.echo = enabled;
    OK
}

#[no_mangle]
pub unsafe extern "C" fn echo() -> c_int {
    unsafe { set_echo(true) }
}

#[no_mangle]
pub unsafe extern "C" fn noecho() -> c_int {
    unsafe { set_echo(false) }
}

#[no_mangle]
pub unsafe extern "C" fn wtimeout(window: *mut Window, timeout: c_int) {
    if let Some(window) = unsafe { window.as_mut() } {
        window.timeout = timeout;
    }
}

#[no_mangle]
pub unsafe extern "C" fn nodelay(window: *mut Window, enabled: bool) -> c_int {
    if window.is_null() {
        return ERR;
    }
    unsafe { wtimeout(window, if enabled { 0 } else { -1 }) };
    OK
}

#[no_mangle]
pub unsafe extern "C" fn keypad(window: *mut Window, enabled: bool) -> c_int {
    let Some(window) = (unsafe { window.as_mut() }) else {
        return ERR;
    };
    window.keypad = enabled;
    OK
}

#[no_mangle]
pub unsafe extern "C" fn notimeout(window: *mut Window, enabled: bool) -> c_int {
    let Some(window) = (unsafe { window.as_mut() }) else {
        return ERR;
    };
    window.no_escape_timeout = enabled;
    OK
}

#[no_mangle]
pub unsafe extern "C" fn ungetch(value: c_int) -> c_int {
    status(value != ERR && unsafe { screen() }.is_some_and(|screen| screen.input.push(value)))
}

#[no_mangle]
pub unsafe extern "C" fn flushinp() -> c_int {
    let Some(screen) = (unsafe { screen() }) else {
        return ERR;
    };
    if screen.input_tty {
        let _ = tcflush(screen.input_fd, TCIFLUSH);
    }
    screen.input.discard();
    OK
}

fn input_pending(fd: c_int, timeout: c_int) -> bool {
    let mut ready = [PollFd::new(fd, POLLIN)];
    fd >= 0 && matches!(poll(&mut ready, timeout), Ok(1)) && ready[0].revents & POLLIN != 0
}

fn read_byte(fd: c_int, timeout: c_int) -> Option<u8> {
    if timeout >= 0 && !input_pending(fd, timeout) {
        return None;
    }
    let mut byte = [0];
    (crate::read(fd, &mut byte) == Ok(1)).then_some(byte[0])
}

unsafe fn read_key(window: *mut Window) -> c_int {
    let Some((timeout, keypad, no_escape_timeout, is_pad)) = (unsafe { window.as_ref() })
        .filter(|window| window.owner == unsafe { SCREEN })
        .map(|window| (window.timeout, window.keypad, window.no_escape_timeout, matches!(window.placement, Placement::Pad(_))))
    else {
        return ERR;
    };
    if !is_pad && unsafe { wrefresh(window) } == ERR {
        return ERR;
    }
    let Some(screen) = (unsafe { screen() }) else {
        return ERR;
    };
    if screen.resume().is_err() || screen.set_application_keys(keypad).is_err() {
        return ERR;
    }
    let escape_timeout = if no_escape_timeout { -1 } else { 100 };
    let timeout = screen.input_timeout(timeout);
    let fd = screen.input_fd;
    screen.input.read(
        keypad, screen.key_map.as_ref(), timeout, escape_timeout, screen.newline, |wait| read_byte(fd, wait),
    ).unwrap_or(ERR)
}

// The first byte has already prepared the window and selected its terminal modes.
unsafe fn read_continuation(window: *mut Window) -> Option<u8> {
    let timeout = unsafe { window.as_ref() }?.timeout;
    let screen = unsafe { screen() }?;
    let timeout = screen.input_timeout(timeout);
    let fd = screen.input_fd;
    screen.input.read_continuation(timeout, |wait| read_byte(fd, wait))
}

unsafe fn echo_input(window: *mut Window, input: &line::InputValue) {
    let (Some(win), Some(screen)) = (unsafe { window.as_mut() }, unsafe { screen() }) else {
        return;
    };
    if !screen.echo {
        return;
    }
    let erase = match input {
        line::InputValue::Key(key) => win.keypad && matches!(*key, KEY_BACKSPACE | KEY_LEFT),
        line::InputValue::Character { bytes, length, .. } => {
            *length == 1 && bytes[0] != 0 && (bytes[0] == 8
                || screen.input_mode().is_ok_and(|mode| mode.c_cc[VERASE] == bytes[0]))
        }
    };
    if erase {
        if win.grid.col == 0 {
            unsafe { beep() };
            return;
        }
        win.grid.col -= 1;
        win.delete_at_cursor();
    } else if let line::InputValue::Character { code, length, .. } = input {
        if *length == 1 {
            win.put(*code as u32);
        } else if wide::put(win, CChar::new(*code, 0, 0)) == ERR {
            return;
        }
    } else {
        return;
    }
    if !matches!(win.placement, Placement::Pad(_)) {
        unsafe { wrefresh(window) };
    }
}

#[no_mangle]
pub unsafe extern "C" fn wgetch(window: *mut Window) -> c_int {
    let key = unsafe { read_key(window) };
    if key != ERR {
        let input = match u8::try_from(key) {
            Ok(byte) => line::InputValue::Character { code: key, bytes: [byte, 0, 0, 0], length: 1 },
            Err(_) => line::InputValue::Key(key),
        };
        unsafe { echo_input(window, &input) };
    }
    key
}

#[no_mangle]
pub unsafe extern "C" fn mvwgetch(window: *mut Window, row: c_int, col: c_int) -> c_int {
    if unsafe { wmove(window, row, col) } == ERR {
        return ERR;
    }
    unsafe { wgetch(window) }
}
