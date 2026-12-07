//! Curses terminal queries backed by the current terminfo and POSIX TTY.

use core::{ffi::{c_char, c_int}, ptr};

use super::{screen, Terminal, ERR};
use super::super::terminfo::cur_term;

unsafe fn screen_terminal() -> Option<&'static Terminal> {
    unsafe { screen() }.map(|screen| &screen.terminal)
}

pub(super) unsafe fn terminal() -> Option<&'static Terminal> {
    unsafe { screen_terminal().or_else(|| cur_term.as_ref()) }
}

#[no_mangle]
pub unsafe extern "C" fn termname() -> *mut c_char {
    unsafe { cur_term.as_ref().or_else(|| screen_terminal()) }
        .map_or(ptr::null_mut(), |terminal| terminal.name().as_ptr().cast_mut().cast())
}

#[no_mangle]
pub unsafe extern "C" fn longname() -> *mut c_char {
    unsafe { screen_terminal() }
        .map_or(ptr::null_mut(), |terminal| terminal.long_name().as_ptr().cast_mut().cast())
}

#[no_mangle]
pub unsafe extern "C" fn baudrate() -> c_int {
    unsafe { terminal() }.and_then(Terminal::output_baud).map_or(ERR, |speed| speed as c_int)
}

fn has(terminal: &Terminal, code: &[u8]) -> bool {
    terminal.capability(code).is_some_and(|sequence| !sequence.is_empty())
}

#[no_mangle]
pub unsafe extern "C" fn has_ic() -> bool {
    unsafe { terminal() }.is_some_and(|terminal| {
        let has = |code| has(terminal, code);
        (has(b"ich1") || has(b"ich") || has(b"smir") && has(b"rmir"))
            && (has(b"dch1") || has(b"dch"))
    })
}

#[no_mangle]
pub unsafe extern "C" fn has_il() -> bool {
    unsafe { terminal() }.is_some_and(|terminal| {
        let has = |code| has(terminal, code);
        let direct = (has(b"il1") || has(b"il")) && (has(b"dl1") || has(b"dl"));
        let scrolling = has(b"csr") && (has(b"ind") || has(b"indn")) && (has(b"ri") || has(b"rin"));
        direct || scrolling
    })
}
