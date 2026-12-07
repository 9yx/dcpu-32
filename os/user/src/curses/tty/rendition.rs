//! Terminal rendition capabilities and per-window attributes.
use core::{ffi::{c_int, c_short, c_void}, ptr};

use super::super::terminfo::cur_term;
use super::{
    border::LineChars, cells_mut, color::{pair_bits, pair_number, window_pair}, screen, wmove, Window,
    ATTRIBUTES, A_ALTCHARSET, A_STANDOUT, COLOR_MASK, ERR, OK, RENDITIONS,
};

#[no_mangle]
pub unsafe extern "C" fn wattrset(window: *mut Window, attributes: c_int) -> c_int {
    unsafe { wattr_set(window, attributes as u32, pair_number(attributes as u32), ptr::null_mut()) }
}

#[no_mangle]
pub unsafe extern "C" fn wattr_set(
    window: *mut Window, attributes: u32, pair: c_short, options: *mut c_void,
) -> c_int {
    let Some(window) = (unsafe { window.as_mut() }) else {
        return ERR;
    };
    if !window_pair(pair) || !options.is_null() {
        return ERR;
    }
    window.attributes = (attributes & ATTRIBUTES) | pair_bits(pair);
    OK
}

#[no_mangle]
pub unsafe extern "C" fn wattr_get(
    window: *mut Window, attributes: *mut u32, pair: *mut c_short, options: *mut c_void,
) -> c_int {
    let Some(window) = (unsafe { window.as_ref() }) else {
        return ERR;
    };
    if !options.is_null() {
        return ERR;
    }
    if !attributes.is_null() {
        unsafe { attributes.write(window.attributes & ATTRIBUTES) };
    }
    if !pair.is_null() {
        unsafe { pair.write(pair_number(window.attributes)) };
    }
    OK
}

#[no_mangle]
pub unsafe extern "C" fn wattr_on(window: *mut Window, attributes: u32, options: *mut c_void) -> c_int {
    let Some(window) = (unsafe { window.as_mut() }) else {
        return ERR;
    };
    if !options.is_null() {
        return ERR;
    }
    window.attributes |= attributes & ATTRIBUTES;
    OK
}

#[no_mangle]
pub unsafe extern "C" fn wattr_off(window: *mut Window, attributes: u32, options: *mut c_void) -> c_int {
    let Some(window) = (unsafe { window.as_mut() }) else {
        return ERR;
    };
    if !options.is_null() {
        return ERR;
    }
    window.attributes &= !attributes;
    OK
}

#[no_mangle]
pub unsafe extern "C" fn wcolor_set(window: *mut Window, pair: c_short, options: *mut c_void) -> c_int {
    let Some(window) = (unsafe { window.as_mut() }) else {
        return ERR;
    };
    if !window_pair(pair) || !options.is_null() {
        return ERR;
    }
    window.attributes = (window.attributes & ATTRIBUTES) | pair_bits(pair);
    OK
}

#[no_mangle]
pub unsafe extern "C" fn wattron(window: *mut Window, attributes: c_int) -> c_int {
    let pair = pair_number(attributes as u32);
    if pair != 0 && unsafe { wcolor_set(window, pair, ptr::null_mut()) } == ERR {
        return ERR;
    }
    unsafe { wattr_on(window, attributes as u32, ptr::null_mut()) }
}

#[no_mangle]
pub unsafe extern "C" fn wattroff(window: *mut Window, attributes: c_int) -> c_int {
    if attributes as u32 & COLOR_MASK != 0 && unsafe { wcolor_set(window, 0, ptr::null_mut()) } == ERR {
        return ERR;
    }
    unsafe { wattr_off(window, attributes as u32, ptr::null_mut()) }
}

#[no_mangle]
pub unsafe extern "C" fn wstandout(window: *mut Window) -> c_int {
    if unsafe { wattron(window, A_STANDOUT as c_int) } == OK { 1 } else { ERR }
}

#[no_mangle]
pub unsafe extern "C" fn wstandend(window: *mut Window) -> c_int {
    if unsafe { wattrset(window, 0) } == OK { 1 } else { ERR }
}

#[no_mangle]
pub unsafe extern "C" fn wchgat(
    window: *mut Window, count: c_int, attributes: u32, pair: c_short, options: *const c_void,
) -> c_int {
    let Some(window) = (unsafe { window.as_mut() }) else {
        return ERR;
    };
    if count < -1 || !window_pair(pair) || !options.is_null() {
        return ERR;
    }
    let range = window.grid.cursor_range(count);
    if !range.is_empty() {
        let cells = unsafe { cells_mut(window.cells, window.grid) };
        for cell in &mut cells[range] {
            *cell = (*cell & 0xff) | (attributes & ATTRIBUTES) | pair_bits(pair);
        }
        window.changed(window.grid.row..window.grid.row + 1);
    }
    OK
}

#[no_mangle]
pub unsafe extern "C" fn mvwchgat(
    window: *mut Window, row: c_int, col: c_int, count: c_int, attributes: u32,
    pair: c_short, options: *const c_void,
) -> c_int {
    if unsafe { wmove(window, row, col) } == ERR {
        return ERR;
    }
    unsafe { wchgat(window, count, attributes, pair, options) }
}

#[no_mangle]
pub unsafe extern "C" fn termattrs() -> u32 {
    let terminal = unsafe { screen() }.map(|screen| &screen.terminal)
        .or_else(|| unsafe { cur_term.as_ref() });
    let Some(terminal) = terminal else {
        return 0;
    };
    let supports = |code| terminal.capability(code).is_some_and(|sequence| !sequence.is_empty());
    let alternate = if LineChars::new(terminal).supported() { A_ALTCHARSET } else { 0 };
    if !supports(b"sgr0") {
        return alternate;
    }
    RENDITIONS.into_iter().filter(|&(_, code)| supports(code)).fold(alternate, |mask, (attr, _)| mask | attr)
}

#[no_mangle]
pub unsafe extern "C" fn term_attrs() -> u32 {
    unsafe { termattrs() }
}
