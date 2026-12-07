//! Soft-key label state and presentation over the selected terminal.

use core::{ffi::{c_char, c_int, c_short, c_void}, fmt, ptr};

use crate::ffi::{wctob, Wchar};

use super::{
    cells_mut, doupdate, screen, wattr_off, wattr_on, wattr_set, wattroff, wattron, wattrset,
    wcolor_set, wnoutrefresh, Output, Terminal, Window, A_STANDOUT, Cell, BLANK_CELL, ERR, OK,
};

const COUNT: usize = 8;
const WIDTH: usize = 8;

#[derive(Clone, Copy)]
pub(super) enum Format {
    ThreeTwoThree,
    FourFour,
}

static mut NEXT_FORMAT: Option<Format> = None;

#[no_mangle]
pub unsafe extern "C" fn slk_init(format: c_int) -> c_int {
    let format = match format {
        0 => Format::ThreeTwoThree,
        1 => Format::FourFour,
        _ => return ERR,
    };
    unsafe { NEXT_FORMAT = Some(format) };
    OK
}

pub(super) unsafe fn pending_format() -> Option<Format> {
    unsafe { NEXT_FORMAT }
}

pub(super) unsafe fn clear_format() {
    unsafe { NEXT_FORMAT = None };
}

#[derive(Clone, Copy)]
struct Label {
    text: [u8; WIDTH + 1],
    justify: i32,
}

impl Label {
    const EMPTY: Self = Self { text: [0; WIDTH + 1], justify: 0 };

    fn field(self, width: usize) -> [u8; WIDTH] {
        let length = self.text.iter().position(|&byte| byte == 0).unwrap_or(WIDTH).min(width);
        let spare = width - length;
        let start = match self.justify {
            1 => spare / 2,
            2 => spare,
            _ => 0,
        };
        let mut field = [b' '; WIDTH];
        field[start..start + length].copy_from_slice(&self.text[..length]);
        field
    }
}

#[derive(PartialEq, Eq)]
struct HardwareFrame {
    fields: [[u8; WIDTH]; COUNT],
    visible: bool,
}

enum Backend {
    Line { window: *mut Window, format: Format, redraw: bool },
    Hardware { width: usize, frame: Option<HardwareFrame>, dirty: bool },
}

pub(super) struct Labels {
    entries: [Label; COUNT],
    backend: Backend,
    visible: bool,
    force: bool,
}

impl Labels {
    pub(super) fn hardware(terminal: &Terminal) -> Option<Self> {
        if terminal.numeric_capability(b"nlab")? < COUNT as i32
            || terminal.capability(b"pln").is_none_or(<[u8]>::is_empty)
        {
            return None;
        }
        let width = terminal.numeric_capability(b"lw").unwrap_or(WIDTH as i32).clamp(1, WIDTH as i32) as usize;
        Some(Self::new(Backend::Hardware { width, frame: None, dirty: false }))
    }

    pub(super) unsafe fn line(window: *mut Window, format: Format) -> Self {
        unsafe {
            (*window).leave_cursor = true;
            (*window).attributes = A_STANDOUT;
        }
        Self::new(Backend::Line { window, format, redraw: false })
    }

    fn new(backend: Backend) -> Self {
        Self { entries: [Label::EMPTY; COUNT], backend, visible: true, force: false }
    }

    pub(super) fn emit(&self, terminal: &mut Terminal, output: &mut Output) -> fmt::Result {
        let Backend::Hardware { width, frame: Some(frame), dirty: true } = &self.backend else {
            return Ok(());
        };
        if !frame.visible && terminal.capability(b"rmln").is_some_and(|bytes| !bytes.is_empty()) {
            return output.optional(terminal, b"rmln", 1);
        }
        let mut sequence = [0; 256];
        for (index, field) in frame.fields.iter().enumerate() {
            let length = terminal.expand_label((index + 1) as i32, &field[..*width], &mut sequence).ok_or(fmt::Error)?;
            output.capability(&sequence[..length], 1)?;
        }
        if frame.visible {
            output.optional(terminal, b"smln", 1)?;
        }
        Ok(())
    }

    pub(super) fn mark_emitted(&mut self) {
        match &mut self.backend {
            Backend::Hardware { dirty, .. } => *dirty = false,
            Backend::Line { redraw, .. } => *redraw = false,
        }
    }

    pub(super) fn forced_row(&self) -> Option<usize> {
        if let Backend::Line { window, redraw: true, .. } = self.backend {
            Some(unsafe { (*window).placement.origin().0 })
        } else {
            None
        }
    }

    pub(super) fn resume(&mut self) {
        if let Backend::Hardware { frame, dirty, .. } = &mut self.backend {
            *dirty = frame.is_some();
        }
    }
}

fn label_index(number: c_int) -> Option<usize> {
    (1..=COUNT as c_int).contains(&number).then(|| (number - 1) as usize)
}

fn set_label(number: c_int, justify: c_int, mut character: impl FnMut(usize) -> c_int) -> c_int {
    let Some(index) = label_index(number) else { return ERR };
    if !(0..=2).contains(&justify) {
        return ERR;
    }
    let Some(labels) = unsafe { screen() }.and_then(|screen| screen.labels.as_mut()) else { return ERR };
    let mut start = 0;
    while character(start) == i32::from(b' ') {
        start += 1;
    }
    let mut label = Label { justify, ..Label::EMPTY };
    let mut length = 0;
    while length < WIDTH {
        let value = character(start + length);
        match value {
            0 => break,
            32..=126 => label.text[length] = value as u8,
            _ => return ERR,
        }
        length += 1;
    }
    while length != 0 && label.text[length - 1] == b' ' {
        length -= 1;
        label.text[length] = 0;
    }
    labels.entries[index] = label;
    OK
}

#[no_mangle]
pub unsafe extern "C" fn slk_set(number: c_int, text: *const c_char, justify: c_int) -> c_int {
    set_label(number, justify, |index| {
        if text.is_null() { 0 } else { i32::from(unsafe { text.add(index).read() } as u8) }
    })
}

#[no_mangle]
pub unsafe extern "C" fn slk_wset(number: c_int, text: *const Wchar, justify: c_int) -> c_int {
    set_label(number, justify, |index| {
        if text.is_null() { return 0; }
        let wc = unsafe { text.add(index).read() };
        if wc == 0 { 0 } else { wctob(wc as u32) }
    })
}

#[no_mangle]
pub unsafe extern "C" fn slk_label(number: c_int) -> *mut c_char {
    let Some(index) = label_index(number) else { return ptr::null_mut() };
    unsafe { screen() }.and_then(|screen| screen.labels.as_mut())
        .map_or(ptr::null_mut(), |labels| labels.entries[index].text.as_mut_ptr().cast())
}

fn render_row(cells: &mut [Cell], entries: [Label; COUNT], format: Format, attributes: u32) {
    let groups = match format {
        Format::ThreeTwoThree => [3, 5],
        Format::FourFour => [4, COUNT],
    };
    let width = (cells.len().saturating_sub(groups.iter().filter(|&&boundary| boundary < COUNT).count()) / COUNT)
        .clamp(1, WIDTH);
    let spare = cells.len().saturating_sub(COUNT * width);
    let gaps = if groups[1] == COUNT { [spare, 0] } else { [spare / 2, spare - spare / 2] };
    let mut start = 0;
    for (index, label) in entries.into_iter().enumerate() {
        if start >= cells.len() { break; }
        let field = label.field(width);
        for (cell, byte) in cells[start..].iter_mut().zip(field[..width].iter().copied()) {
            *cell = Cell::narrow(u32::from(byte) | attributes);
        }
        start += width;
        for (boundary, gap) in groups.into_iter().zip(gaps) {
            if index + 1 == boundary {
                start += gap;
            }
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn slk_noutrefresh() -> c_int {
    let Some(screen) = (unsafe { screen() }) else { return ERR };
    let Some(labels) = screen.labels.as_mut() else { return ERR };
    match &mut labels.backend {
        Backend::Hardware { width, frame, dirty } => {
            let fields = if labels.visible {
                labels.entries.map(|label| label.field(*width))
            } else {
                [[b' '; WIDTH]; COUNT]
            };
            let next = HardwareFrame { fields, visible: labels.visible };
            *dirty |= labels.force || frame.as_ref() != Some(&next);
            *frame = Some(next);
            labels.force = false;
            OK
        }
        Backend::Line { window, format, redraw } => {
            let window = *window;
            let line = unsafe { &mut *window };
            let cells = unsafe { cells_mut(line.cells, line.grid) };
            cells.fill(BLANK_CELL);
            if labels.visible {
                render_row(cells, labels.entries, *format, line.attributes);
            }
            *redraw |= core::mem::take(&mut labels.force);
            line.changed(0..1);
            let cursor = screen.cursor;
            let result = unsafe { wnoutrefresh(window) };
            if let Some(screen) = unsafe { super::screen() } {
                screen.cursor = cursor;
            }
            result
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn slk_refresh() -> c_int {
    if unsafe { slk_noutrefresh() } == ERR { ERR } else { unsafe { doupdate() } }
}

unsafe fn visibility(visible: bool) -> c_int {
    let Some(labels) = unsafe { screen() }.and_then(|screen| screen.labels.as_mut()) else { return ERR };
    labels.visible = visible;
    labels.force = true;
    unsafe { slk_refresh() }
}

#[no_mangle]
pub unsafe extern "C" fn slk_clear() -> c_int {
    unsafe { visibility(false) }
}

#[no_mangle]
pub unsafe extern "C" fn slk_restore() -> c_int {
    unsafe { visibility(true) }
}

#[no_mangle]
pub unsafe extern "C" fn slk_touch() -> c_int {
    let Some(labels) = unsafe { screen() }.and_then(|screen| screen.labels.as_mut()) else { return ERR };
    labels.force = true;
    OK
}

fn rendition(options: *mut c_void, apply: impl FnOnce(*mut Window) -> c_int) -> c_int {
    let Some(labels) = unsafe { screen() }.and_then(|screen| screen.labels.as_ref()) else { return ERR };
    if !options.is_null() {
        return ERR;
    }
    match labels.backend {
        Backend::Line { window, .. } => apply(window),
        Backend::Hardware { .. } => OK,
    }
}

#[no_mangle]
pub unsafe extern "C" fn slk_attroff(attributes: u32) -> c_int {
    rendition(ptr::null_mut(), |win| unsafe { wattroff(win, attributes as c_int) })
}

#[no_mangle]
pub unsafe extern "C" fn slk_attron(attributes: u32) -> c_int {
    rendition(ptr::null_mut(), |win| unsafe { wattron(win, attributes as c_int) })
}

#[no_mangle]
pub unsafe extern "C" fn slk_attrset(attributes: u32) -> c_int {
    rendition(ptr::null_mut(), |win| unsafe { wattrset(win, attributes as c_int) })
}

#[no_mangle]
pub unsafe extern "C" fn slk_attr_off(attributes: u32, options: *mut c_void) -> c_int {
    rendition(options, |win| unsafe { wattr_off(win, attributes, options) })
}

#[no_mangle]
pub unsafe extern "C" fn slk_attr_on(attributes: u32, options: *mut c_void) -> c_int {
    rendition(options, |win| unsafe { wattr_on(win, attributes, options) })
}

#[no_mangle]
pub unsafe extern "C" fn slk_attr_set(attributes: u32, pair: c_short, options: *mut c_void) -> c_int {
    rendition(options, |win| unsafe { wattr_set(win, attributes, pair, options) })
}

#[no_mangle]
pub unsafe extern "C" fn slk_color(pair: c_short) -> c_int {
    rendition(ptr::null_mut(), |win| unsafe { wcolor_set(win, pair, ptr::null_mut()) })
}
