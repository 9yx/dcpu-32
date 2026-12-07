//! Terminal rendition capabilities and per-window attributes.
use core::{ffi::{c_int, c_short, c_void}, ptr};

use crate::{allocator::Buffer, ffi::putchar, EINVAL};

use super::{
    border::LineChars, cells_mut, color::{pair_bits, pair_number, window_pair, ColorState},
    screen, termattrs::terminal, wmove, Terminal, Window,
    ATTRIBUTES, A_ALTCHARSET, A_BOLD, A_REVERSE, A_STANDOUT, A_UNDERLINE, COLOR_MASK, ERR, OK, RENDITIONS,
};
use super::super::terminfo::{cur_term, emit_bytes, Delay};

type VideoOutput = unsafe extern "C" fn(c_int) -> c_int;

struct RenditionCommands {
    bytes: Buffer<u8>,
    ends: Buffer<usize>,
    delay: Delay,
}

impl RenditionCommands {
    fn push(&mut self, sequence: &[u8]) -> Result<(), u32> {
        if !sequence.is_empty() {
            self.bytes.extend(sequence)?;
            self.ends.extend(&[self.bytes.len()])?;
        }
        Ok(())
    }

    fn optional(&mut self, terminal: &Terminal, code: &[u8]) -> Result<(), u32> {
        self.push(terminal.capability(code).unwrap_or_default())
    }

    fn prepare(
        terminal: &mut Terminal, colors: Option<&ColorState>, attributes: u32, pair: c_short,
    ) -> Result<Self, u32> {
        let mut result = Self { bytes: Buffer::new(), ends: Buffer::new(), delay: Delay::new(Some(terminal)) };
        let flag = |bit| i32::from(attributes & bit != 0);
        let mut sequence = [0; 256];
        let modes = [
            flag(A_STANDOUT), flag(A_UNDERLINE), flag(A_REVERSE), 0, 0, flag(A_BOLD), 0, 0, flag(A_ALTCHARSET),
        ];
        if let Some(length) = terminal.expand_capability(b"sgr", modes, &mut sequence).filter(|&length| length != 0) {
            result.push(&sequence[..length])?;
        } else {
            result.optional(terminal, b"rmacs")?;
            if let Some(reset) = terminal.capability(b"sgr0").filter(|bytes| !bytes.is_empty()) {
                result.push(reset)?;
            } else {
                result.optional(terminal, b"rmso")?;
                result.optional(terminal, b"rmul")?;
            }
            for (bit, code) in RENDITIONS.into_iter().chain([(A_ALTCHARSET, b"smacs".as_slice())]) {
                if flag(bit) != 0 {
                    result.optional(terminal, code)?;
                }
            }
        }
        if pair == 0 {
            result.optional(terminal, b"op")?;
        } else if let Some(colors) = colors {
            for (code, index) in colors.commands(pair).ok_or(EINVAL)? {
                let length = terminal.expand_capability(code, [index, 0, 0, 0, 0, 0, 0, 0, 0], &mut sequence)
                    .filter(|&length| length != 0).ok_or(EINVAL)?;
                result.push(&sequence[..length])?;
            }
        } else {
            if terminal.numeric_capability(b"pairs").is_some_and(|count| i32::from(pair) >= count) {
                return Err(EINVAL);
            }
            let length = terminal.expand_capability(b"scp", [i32::from(pair), 0, 0, 0, 0, 0, 0, 0, 0], &mut sequence)
                .filter(|&length| length != 0).ok_or(EINVAL)?;
            result.push(&sequence[..length])?;
        }
        Ok(result)
    }

    unsafe fn emit(mut self, output: VideoOutput) -> c_int {
        let mut start = 0;
        for &end in self.ends.iter() {
            if unsafe { emit_bytes(&self.bytes[start..end], 1, &mut self.delay, output) } == ERR {
                return ERR;
            }
            start = end;
        }
        OK
    }
}

#[no_mangle]
pub unsafe extern "C" fn vid_puts(
    attributes: u32, pair: c_short, options: *mut c_void, output: Option<VideoOutput>,
) -> c_int {
    let Some(output) = output.filter(|_| pair >= 0 && options.is_null()) else {
        return ERR;
    };
    let current = unsafe { cur_term };
    let commands = if let Some(screen) = (unsafe { screen() })
        .filter(|screen| current.is_null() || ptr::eq(current, &screen.terminal))
    {
        RenditionCommands::prepare(&mut screen.terminal, screen.colors.as_ref(), attributes, pair)
    } else {
        let Some(terminal) = (unsafe { current.as_mut() }) else { return ERR };
        RenditionCommands::prepare(terminal, None, attributes, pair)
    };
    // The callback may itself call Curses or destroy the current terminal.
    commands.map_or(ERR, |commands| unsafe { commands.emit(output) })
}

#[no_mangle]
pub unsafe extern "C" fn vid_attr(attributes: u32, pair: c_short, options: *mut c_void) -> c_int {
    unsafe { vid_puts(attributes, pair, options, Some(putchar)) }
}

#[no_mangle]
pub unsafe extern "C" fn vidputs(attributes: u32, output: Option<VideoOutput>) -> c_int {
    unsafe { vid_puts(attributes, pair_number(attributes), ptr::null_mut(), output) }
}

#[no_mangle]
pub unsafe extern "C" fn vidattr(attributes: u32) -> c_int {
    unsafe { vidputs(attributes, Some(putchar)) }
}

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
    let address = window;
    let Some(window) = (unsafe { window.as_mut() }) else {
        return ERR;
    };
    if count < -1 || !window_pair(pair) || !options.is_null() {
        return ERR;
    }
    let grid = window.grid;
    let range = grid.cursor_range(count);
    if !range.is_empty() {
        let cells = unsafe { cells_mut(window.cells, grid) };
        let start = range.start - usize::from(grid.col > 0 && cells[range.start].is_trail());
        for cell in &mut cells[start..range.end] {
            if !cell.is_trail() {
                cell.packed = (cell.packed & (0xff | super::WIDTH_MASK)) | (attributes & ATTRIBUTES) | pair_bits(pair);
            }
        }
        window.changed(window.grid.row..window.grid.row + 1);
        return unsafe { super::finish_edit(address, OK) };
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
    let Some(terminal) = (unsafe { terminal() }) else {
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
