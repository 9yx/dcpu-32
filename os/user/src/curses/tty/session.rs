//! Screen ownership, stream selection, and the process-wide Curses bindings.

use core::{ffi::{c_char, CStr}, mem::size_of, ptr, sync::atomic::{AtomicBool, Ordering::Relaxed}};

use crate::ffi::{fflush, fileno, File};

use super::{
    allocate_cells, border, color, curscr, free, malloc, screen, slk, stdscr, tcgetattr,
    Grid, Input, Placement, Screen, Terminal, Termios, Window, COLS, ECHO, ECHONL, ICANON, LINES,
    OK, SCREEN, VMIN, VTIME,
};
use super::super::terminfo::cur_term;

type LineInit = unsafe extern "C" fn(*mut Window, i32) -> i32;

#[derive(Clone, Copy)]
struct Ripoff {
    top: bool,
    init: LineInit,
}

static mut RIPOFFS: [Option<Ripoff>; 5] = [None; 5];
static FILTER: AtomicBool = AtomicBool::new(false);

#[no_mangle]
pub extern "C" fn filter() {
    FILTER.store(true, Relaxed);
}

#[no_mangle]
pub extern "C" fn nofilter() {
    FILTER.store(false, Relaxed);
}

fn physical_line(screen: *mut Screen, row: usize, cols: usize) -> *mut Window {
    let line = Grid::new(1, cols).unwrap();
    let window = Window::allocate(line, Placement::Window(row, 0), screen);
    if let Some(win) = unsafe { window.as_mut() } {
        win.physical = true;
    }
    window
}

#[no_mangle]
pub unsafe extern "C" fn ripoffline(line: i32, init: Option<LineInit>) -> i32 {
    if let Some(init) = init.filter(|_| line != 0) {
        let queue = unsafe { &mut *ptr::addr_of_mut!(RIPOFFS) };
        if let Some(slot) = queue.iter_mut().find(|slot| slot.is_none()) {
            *slot = Some(Ripoff { top: line > 0, init });
        }
    }
    OK
}

unsafe fn select(next: *mut Screen) -> *mut Screen {
    let previous = unsafe { ptr::replace(ptr::addr_of_mut!(SCREEN), next) };
    unsafe {
        if let Some(screen) = next.as_mut() {
            stdscr = screen.standard;
            curscr = screen.visible;
            LINES = screen.area.rows as i32;
            COLS = screen.area.cols as i32;
            cur_term = ptr::addr_of_mut!(screen.terminal);
            color::publish(screen);
        } else {
            stdscr = ptr::null_mut();
            curscr = ptr::null_mut();
            LINES = 0;
            COLS = 0;
            color::clear_globals();
        }
    }
    previous
}

unsafe fn create(term: Option<&CStr>, input_fd: i32, output_fd: i32) -> Option<*mut Screen> {
    let (shell, input_tty) = match tcgetattr(input_fd) {
        Ok(attrs) => (attrs, true),
        Err(crate::ENOTTY) => (Termios::INITIAL, false),
        Err(_) => return None,
    };
    let mut terminal = unsafe { Terminal::load(term, output_fd) }.ok()?;
    if FILTER.load(Relaxed) {
        terminal.filter();
        if terminal.capability(b"home").is_none_or(<[u8]>::is_empty) {
            return None;
        }
    } else if terminal.capability(b"clear").is_none_or(<[u8]>::is_empty)
        || !terminal.validates_cursor(&mut [0; 256])
    {
        return None;
    }
    let (rows, cols) = terminal.dimensions();
    let grid = Grid::new(rows, cols)?;
    let label_format = unsafe { slk::pending_format() };
    let labels = label_format.and_then(|_| slk::Labels::hardware(&terminal));
    let label_rows = usize::from(label_format.is_some() && labels.is_none() && rows > 1);
    let reservations = unsafe { RIPOFFS };
    let count = reservations.iter().flatten().count().min(5 - label_rows).min(rows - label_rows - 1);
    let top = reservations.iter().flatten().take(count).filter(|entry| entry.top).count();
    let area = Grid::new(rows - count - label_rows, cols)?;

    let mut program = shell;
    program.c_lflag &= !(ICANON | ECHO | ECHONL);
    program.c_iflag &= !crate::termios::ICRNL;
    program.c_cc[VMIN] = 1;
    program.c_cc[VTIME] = 0;
    let flags = grid.storage_len().checked_add(grid.rows)?;
    let bytes = size_of::<Screen>().checked_add(flags)?;
    if bytes > isize::MAX as usize {
        return None;
    }
    let address = malloc(bytes).cast::<Screen>();
    let address = core::ptr::NonNull::new(address)?.as_ptr();
    unsafe {
        let redraw = address.add(1).cast::<bool>();
        let char_edits = redraw.add(grid.storage_len());
        redraw.write_bytes(0, flags);
        address.write(Screen {
            key_map: terminal.key_map(), line_chars: border::LineChars::new(&terminal),
            terminal, input_fd, input_tty, typeahead_fd: input_fd, colors: None, labels,
            grid, area, top, pending: allocate_cells(grid), redraw, char_edits, line_edits: false,
            visible: ptr::null_mut(), standard: ptr::null_mut(), windows: ptr::null_mut(),
            cursor: Some((0, 0)), cursor_visibility: None, shell, program, saved: None, applied: shell,
            active: false, newline: true, meta_input: None, echo: true, application_keys: Some(false),
            input: Input::new(), clear: true, painted: None, inherited: false,
        });
        (*address).standard = Window::allocate(area, Placement::Window(0, 0), address);
        (*address).visible = Window::allocate(grid, Placement::Window(0, 0), address);
        if let Some(format) = label_format.filter(|_| label_rows != 0) {
            let window = physical_line(address, rows - 1, cols);
            if window.is_null() {
                delscreen(address);
                return None;
            }
            (*address).labels = Some(slk::Labels::line(window, format));
        }
        if (*address).pending.is_null() || (*address).standard.is_null() || (*address).visible.is_null()
            || (*address).resume().is_err()
        {
            delscreen(address);
            return None;
        }
        (*(*address).visible).physical = true;
        select(address);
        RIPOFFS = [None; 5];
        slk::clear_format();
    }
    let (mut front, mut back) = (0, rows - label_rows);
    for (index, entry) in reservations.into_iter().flatten().enumerate() {
        let window = if index < count {
            let row = if entry.top {
                let row = front;
                front += 1;
                row
            } else {
                back -= 1;
                back
            };
            physical_line(address, row, cols)
        } else {
            ptr::null_mut()
        };
        unsafe { (entry.init)(window, cols as i32) };
    }
    Some(address)
}

#[no_mangle]
pub unsafe extern "C" fn initscr() -> *mut Window {
    if let Some(current) = unsafe { screen() } {
        return if current.resume().is_ok() { current.standard } else { ptr::null_mut() };
    }
    if !matches!(crate::isatty(1), Ok(true)) {
        return ptr::null_mut();
    }
    unsafe { create(None, 0, 1) }.map_or(ptr::null_mut(), |screen| unsafe { (*screen).standard })
}

#[no_mangle]
pub unsafe extern "C" fn newterm(term: *const c_char, output: *mut File, input: *mut File) -> *mut Screen {
    let (input_fd, output_fd) = unsafe { (fileno(input), fileno(output)) };
    if input_fd < 0 || output_fd < 0 || unsafe { fflush(output) } != 0 {
        return ptr::null_mut();
    }
    let term = (!term.is_null()).then(|| unsafe { CStr::from_ptr(term) });
    unsafe { create(term, input_fd, output_fd) }.unwrap_or(ptr::null_mut())
}

#[no_mangle]
pub unsafe extern "C" fn set_term(next: *mut Screen) -> *mut Screen {
    if next.is_null() {
        return ptr::null_mut();
    }
    unsafe { select(next) }
}

#[no_mangle]
pub unsafe extern "C" fn delscreen(old: *mut Screen) {
    if old.is_null() {
        return;
    }
    unsafe {
        if old == SCREEN {
            select(ptr::null_mut());
        }
        if cur_term == ptr::addr_of_mut!((*old).terminal) {
            cur_term = screen().map_or(ptr::null_mut(), |current| ptr::addr_of_mut!(current.terminal));
        }
        let mut window = (*old).windows;
        while !window.is_null() {
            let child = (*window).first_child;
            if !child.is_null() {
                window = child;
            } else {
                let parent = (*window).parent;
                let next = if parent.is_null() { (*window).next_sibling } else { parent };
                Window::release(window);
                window = next;
            }
        }
        free((*old).pending.cast());
        ptr::drop_in_place(old);
        free(old.cast());
    }
}
