//! Curses line editing over the keypad decoder and POSIX character conversions.

use core::{ffi::{c_char, c_int}, ptr};

use crate::{
    allocator::Buffer,
    ffi::{__dcpu_mb_cur_max, btowc, free, grow_buffer, mbrtowc, wcwidth, MbState, Wchar, Wint, WEOF},
    termios::{ICANON, ICRNL, VEOF, VEOL, VERASE, VKILL, VMIN, VTIME},
    tcgetattr,
};

use super::{
    super::input::{KEY_BACKSPACE, KEY_ENTER, KEY_LEFT},
    cells_mut, Cell, CChar, Grid, read_continuation, read_key, screen, wmove, wrefresh, Placement, Window, ERR, OK,
};

pub(super) enum InputValue {
    Character { code: Wchar, bytes: [u8; 4], length: usize },
    Key(c_int),
}

pub(super) unsafe fn read_value(window: *mut Window) -> Option<InputValue> {
    let first = match unsafe { read_key(window) } {
        value @ 0..=255 => value as u8,
        value @ 256..=c_int::MAX => return Some(InputValue::Key(value)),
        _ => return None,
    };
    let mut bytes = [first, 0, 0, 0];
    let mut state = MbState::default();
    let mut code = 0;
    for (index, byte) in bytes.iter_mut().enumerate() {
        if index != 0 {
            *byte = unsafe { read_continuation(window) }?;
        }
        match unsafe { mbrtowc(&mut code, ptr::from_ref(byte).cast(), 1, &mut state) } {
            usize::MAX => return None,
            count if count == usize::MAX - 1 => continue,
            _ => return Some(InputValue::Character { code, bytes, length: index + 1 }),
        }
    }
    None
}

pub(super) struct LineBuffer {
    address: *mut u8,
    capacity: usize,
}

impl LineBuffer {
    pub(super) unsafe fn read(window: *mut Window) -> Option<Self> {
        let (address, capacity) = unsafe { grow_buffer(ptr::null_mut(), 1) }.ok()?;
        let mut buffer = Self { address, capacity };
        (unsafe { read_line(window, Destination::Growing(&mut buffer), isize::MAX as usize - 1) } == OK)
            .then_some(buffer)
    }

    pub(super) fn as_ptr(&self) -> *const c_char {
        self.address.cast()
    }

    fn reserve(&mut self, needed: usize) -> Option<*mut u8> {
        if needed > self.capacity {
            (self.address, self.capacity) = unsafe { grow_buffer(self.address, needed) }.ok()?;
        }
        Some(self.address)
    }
}

impl Drop for LineBuffer {
    fn drop(&mut self) {
        unsafe { free(self.address.cast()) };
    }
}

enum Destination<'a> {
    Bytes(*mut u8),
    Wide(*mut Wint),
    Growing(&'a mut LineBuffer),
}

impl Destination<'_> {
    fn byte_output(&self) -> Option<*mut u8> {
        match *self {
            Self::Bytes(output) => Some(output),
            Self::Growing(ref buffer) => Some(buffer.address),
            Self::Wide(_) => None,
        }
    }

    unsafe fn terminate(&self, length: usize) {
        if let Self::Wide(output) = *self {
            unsafe { output.add(length).write(0) };
        } else if let Some(output) = self.byte_output() {
            unsafe { output.add(length).write(0) };
        }
    }

    unsafe fn append(&mut self, at: usize, code: Wchar, bytes: &[u8]) -> Option<usize> {
        if let Self::Wide(output) = *self {
            unsafe { output.add(at).write(code as Wint) };
            return Some(at + 1);
        }
        let end = at + bytes.len();
        let output = match self {
            Self::Growing(buffer) => buffer.reserve(end + 1)?,
            _ => self.byte_output()?,
        };
        unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), output.add(at), bytes.len()) };
        Some(end)
    }

    unsafe fn previous(&self, mut length: usize) -> usize {
        length = length.saturating_sub(1);
        if let Some(output) = self.byte_output() {
            // UTF-8 is the only supported charmap with multibyte characters.
            if __dcpu_mb_cur_max() > 1 {
                while length > 0 && unsafe { output.add(length).read() } & 0xc0 == 0x80 {
                    length -= 1;
                }
            }
        }
        length
    }
}

#[derive(Clone, Copy)]
struct EchoEdit {
    input: usize,
    before: (usize, usize),
    cell: (usize, usize),
    // A non-spacing character changes an existing glyph. Undo only that change.
    previous: Option<Cell>,
}

struct LineEcho {
    edits: Buffer<EchoEdit>,
    blocked: Option<usize>,
}

fn scroll_position(grid: Grid, (row, col): (usize, usize), lines: usize) -> Option<(usize, usize)> {
    let top = grid.scroll_top();
    let bottom = grid.scroll_bottom();
    if (top..=bottom).contains(&row) {
        (row - top >= lines).then(|| (row - lines, col))
    } else {
        Some((row, col))
    }
}

impl LineEcho {
    fn new() -> Self {
        Self { edits: Buffer::new(), blocked: None }
    }

    fn scroll(&mut self, grid: Grid, lines: usize) {
        if lines == 0 {
            return;
        }
        let mut kept = 0;
        for index in 0..self.edits.len() {
            let mut edit = self.edits[index];
            if let Some(position) = scroll_position(grid, edit.cell, lines) {
                edit.cell = position;
                edit.before = scroll_position(grid, edit.before, lines).unwrap_or((grid.scroll_top(), 0));
                self.edits[kept] = edit;
                kept += 1;
            }
        }
        self.edits.truncate(kept);
    }

    fn append(&mut self, window: &mut Window, character: Wchar, input: usize) -> bool {
        if self.blocked.is_some() {
            return true;
        }
        let grid = window.grid;
        let before = (grid.row, grid.col);
        if wcwidth(character) == 0 {
            if let Some((row, col)) = self.edits.last().map(|edit| edit.cell) {
                if let Ok(Some(previous)) = super::wide::append_marks(window, row, col, &[character]) {
                    return self.edits.extend(&[EchoEdit { input, before, cell: (row, col), previous: Some(previous) }]).is_ok();
                }
            }
            return true;
        }
        let cell = match wcwidth(character) {
            1 | 2 => CChar::new(character, 0, 0).to_cell().ok().flatten(),
            _ => None,
        }.filter(|cell| cell.columns() <= grid.cols).unwrap_or(Cell::narrow(u32::from(b'?')));
        let written = window.place_display(cell);
        self.scroll(grid, written.scrolled);
        if !written.completed {
            self.blocked = Some(input);
        }
        if let Some(cell) = written.position {
            let before = scroll_position(grid, before, written.scrolled).unwrap_or((grid.scroll_top(), 0));
            self.edits.extend(&[EchoEdit { input, before, cell, previous: None }]).is_ok()
        } else {
            true
        }
    }

    fn erase(&mut self, window: &mut Window, length: usize) {
        if self.blocked.is_some_and(|input| input >= length) {
            self.blocked = None;
        }
        while let Some(edit) = self.edits.last().copied().filter(|edit| edit.input >= length) {
            let grid = window.grid;
            let cells = unsafe { cells_mut(window.cells, grid) };
            let (row, col) = edit.cell;
            grid.write_cell(cells, row, col, edit.previous.unwrap_or(Cell::narrow(grid.background)));
            window.changed(row..row + 1);
            window.grid.move_to(edit.before.0, edit.before.1);
            self.edits.truncate(self.edits.len() - 1);
        }
    }
}

unsafe fn read_line(
    window: *mut Window, mut destination: Destination<'_>, limit: usize,
) -> c_int {
    let Some(window_ref) = (unsafe { window.as_ref() }) else { return ERR };
    unsafe { destination.terminate(0) };
    let Some(screen_ref) = (unsafe { screen() }) else { return ERR };
    if window_ref.owner != unsafe { super::SCREEN } {
        return ERR;
    }
    let mut echo = screen_ref.echo.then(LineEcho::new);
    if screen_ref.resume().is_err() {
        return ERR;
    }
    let Ok(original) = screen_ref.input_mode() else { return ERR };
    let canonical = original.c_lflag & ICANON != 0;
    let controls = original.c_cc;
    if canonical {
        let mut editing = original;
        editing.c_lflag &= !ICANON;
        editing.c_iflag &= !ICRNL;
        editing.c_cc[VMIN] = 1;
        editing.c_cc[VTIME] = 0;
        if screen_ref.install_mode(editing).is_err() {
            return ERR;
        }
    } else {
        screen_ref.applied = original;
    }
    let mut length = 0;
    let mut first_too_large = false;
    let result = loop {
        let Some(value) = (unsafe { read_value(window) }) else { break ERR };
        let (code, bytes, size) = match value {
            InputValue::Key(KEY_ENTER) => break OK,
            InputValue::Key(KEY_BACKSPACE | KEY_LEFT) => (0, [0; 4], 0),
            InputValue::Key(_) => continue,
            InputValue::Character { code, bytes, length } => (code, bytes, length),
        };
        let control = (size == 1 && bytes[0] != 0).then_some(bytes[0]);
        if matches!(code, 10 | 13)
            || canonical && control.is_some_and(|byte| [controls[VEOF], controls[VEOL]].contains(&byte))
        {
            break OK;
        }
        if size == 0 || control == Some(controls[VERASE]) {
            length = unsafe { destination.previous(length) };
            if let Some(echo) = &mut echo {
                echo.erase(unsafe { &mut *window }, length);
            }
        } else if control == Some(controls[VKILL]) {
            length = 0;
            if let Some(echo) = &mut echo {
                echo.erase(unsafe { &mut *window }, 0);
            }
        } else if code != 0 {
            let units = if matches!(destination, Destination::Wide(_)) { 1 } else { size };
            if units > limit - length {
                first_too_large |= length == 0;
                continue;
            }
            let Some(end) = (unsafe { destination.append(length, code, &bytes[..size]) }) else { break ERR };
            let at = length;
            length = end;
            unsafe { destination.terminate(length) };
            if let Some(echo) = &mut echo {
                if !echo.append(unsafe { &mut *window }, code, at) { break ERR; }
            }
            continue;
        }
        unsafe { destination.terminate(length) };
    };

    if canonical && !unsafe { screen() }.is_some_and(|screen| screen.install_mode(original).is_ok()) {
        return ERR;
    }
    if echo.is_some() {
        if result == OK {
            unsafe { (*window).put(u32::from(b'\n')) };
        }
        if !matches!(unsafe { (*window).placement }, Placement::Pad(_)) {
            unsafe { wrefresh(window) };
        }
    }
    if result == OK && first_too_large && length == 0 && matches!(destination, Destination::Bytes(_)) {
        ERR
    } else {
        result
    }
}

fn edit_character(index: usize) -> Option<u8> {
    let attrs = unsafe { screen() }.map_or_else(|| tcgetattr(0), |screen| screen.input_mode()).ok()?;
    let byte = attrs.c_cc[index];
    (byte != 0).then_some(byte)
}

unsafe fn wide_edit_character(output: *mut Wchar, index: usize) -> c_int {
    if output.is_null() {
        return ERR;
    }
    let Some(value) = edit_character(index).map(|byte| btowc(c_int::from(byte))) else { return ERR };
    if value == WEOF {
        return ERR;
    }
    unsafe { output.write(value as Wchar) };
    OK
}

#[no_mangle]
pub extern "C" fn erasechar() -> c_char {
    edit_character(VERASE).unwrap_or(0) as c_char
}

#[no_mangle]
pub extern "C" fn killchar() -> c_char {
    edit_character(VKILL).unwrap_or(0) as c_char
}

#[no_mangle]
pub unsafe extern "C" fn erasewchar(output: *mut Wchar) -> c_int {
    unsafe { wide_edit_character(output, VERASE) }
}

#[no_mangle]
pub unsafe extern "C" fn killwchar(output: *mut Wchar) -> c_int {
    unsafe { wide_edit_character(output, VKILL) }
}

#[no_mangle]
pub unsafe extern "C" fn wgetnstr(window: *mut Window, output: *mut c_char, count: c_int) -> c_int {
    if output.is_null() || count <= 0 {
        return ERR;
    }
    unsafe { read_line(window, Destination::Bytes(output.cast()), (count - 1) as usize) }
}

#[no_mangle]
pub unsafe extern "C" fn wgetstr(window: *mut Window, output: *mut c_char) -> c_int {
    if output.is_null() {
        return ERR;
    }
    unsafe { read_line(window, Destination::Bytes(output.cast()), isize::MAX as usize - 1) }
}

#[no_mangle]
pub unsafe extern "C" fn mvwgetnstr(
    window: *mut Window, row: c_int, col: c_int, output: *mut c_char, count: c_int,
) -> c_int {
    if unsafe { wmove(window, row, col) } == ERR { ERR } else { unsafe { wgetnstr(window, output, count) } }
}

#[no_mangle]
pub unsafe extern "C" fn mvwgetstr(window: *mut Window, row: c_int, col: c_int, output: *mut c_char) -> c_int {
    if unsafe { wmove(window, row, col) } == ERR { ERR } else { unsafe { wgetstr(window, output) } }
}

#[no_mangle]
pub unsafe extern "C" fn wgetn_wstr(window: *mut Window, output: *mut Wint, count: c_int) -> c_int {
    if output.is_null() || count < 0 {
        return ERR;
    }
    unsafe { read_line(window, Destination::Wide(output), count as usize) }
}

#[no_mangle]
pub unsafe extern "C" fn wget_wstr(window: *mut Window, output: *mut Wint) -> c_int {
    if output.is_null() {
        return ERR;
    }
    let limit = isize::MAX as usize / core::mem::size_of::<Wint>() - 1;
    unsafe { read_line(window, Destination::Wide(output), limit) }
}

#[no_mangle]
pub unsafe extern "C" fn mvwgetn_wstr(
    window: *mut Window, row: c_int, col: c_int, output: *mut Wint, count: c_int,
) -> c_int {
    if unsafe { wmove(window, row, col) } == ERR { ERR } else { unsafe { wgetn_wstr(window, output, count) } }
}

#[no_mangle]
pub unsafe extern "C" fn mvwget_wstr(window: *mut Window, row: c_int, col: c_int, output: *mut Wint) -> c_int {
    if unsafe { wmove(window, row, col) } == ERR { ERR } else { unsafe { wget_wstr(window, output) } }
}
