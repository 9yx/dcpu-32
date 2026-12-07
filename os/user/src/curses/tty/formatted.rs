//! Formatted Curses I/O using the guest libc formatter and scanner.

use core::{ffi::{c_char, c_int, VaList}, ptr};

use crate::ffi::{free, vasprintf, vsscanf};

use super::{line::LineBuffer, stdscr, waddnstr, wmove, Window, ERR, OK};

#[no_mangle]
pub unsafe extern "C" fn vw_printw(window: *mut Window, format: *const c_char, args: VaList<'_>) -> c_int {
    if window.is_null() || format.is_null() {
        return ERR;
    }
    let mut buffer = ptr::null_mut();
    let length = unsafe { vasprintf(&mut buffer, format, args) };
    if length < 0 {
        return ERR;
    }
    let result = unsafe { waddnstr(window, buffer, length) };
    unsafe { free(buffer.cast()) };
    result
}

#[no_mangle]
pub unsafe extern "C" fn wprintw(window: *mut Window, format: *const c_char, args: ...) -> c_int {
    unsafe { vw_printw(window, format, args) }
}

#[no_mangle]
pub unsafe extern "C" fn printw(format: *const c_char, args: ...) -> c_int {
    unsafe { vw_printw(stdscr, format, args) }
}

#[no_mangle]
pub unsafe extern "C" fn mvwprintw(
    window: *mut Window, row: c_int, col: c_int, format: *const c_char, args: ...,
) -> c_int {
    if unsafe { wmove(window, row, col) } == ERR { ERR } else { unsafe { vw_printw(window, format, args) } }
}

#[no_mangle]
pub unsafe extern "C" fn mvprintw(row: c_int, col: c_int, format: *const c_char, args: ...) -> c_int {
    let window = unsafe { stdscr };
    if unsafe { wmove(window, row, col) } == ERR { ERR } else { unsafe { vw_printw(window, format, args) } }
}

#[no_mangle]
pub unsafe extern "C" fn vw_scanw(window: *mut Window, format: *const c_char, args: VaList<'_>) -> c_int {
    if window.is_null() || format.is_null() {
        return ERR;
    }
    let Some(buffer) = (unsafe { LineBuffer::read(window) }) else { return ERR };
    if unsafe { vsscanf(buffer.as_ptr(), format, args) } < 0 { ERR } else { OK }
}

#[no_mangle]
pub unsafe extern "C" fn wscanw(window: *mut Window, format: *const c_char, args: ...) -> c_int {
    unsafe { vw_scanw(window, format, args) }
}

#[no_mangle]
pub unsafe extern "C" fn scanw(format: *const c_char, args: ...) -> c_int {
    unsafe { vw_scanw(stdscr, format, args) }
}

#[no_mangle]
pub unsafe extern "C" fn mvwscanw(
    window: *mut Window, row: c_int, col: c_int, format: *const c_char, args: ...,
) -> c_int {
    if unsafe { wmove(window, row, col) } == ERR { ERR } else { unsafe { vw_scanw(window, format, args) } }
}

#[no_mangle]
pub unsafe extern "C" fn mvscanw(row: c_int, col: c_int, format: *const c_char, args: ...) -> c_int {
    let window = unsafe { stdscr };
    if unsafe { wmove(window, row, col) } == ERR { ERR } else { unsafe { vw_scanw(window, format, args) } }
}
