//! Soft-key label state and presentation over the selected terminal.

use core::{ffi::{c_char, c_int, c_short, c_void}, fmt, ptr};

use crate::ffi::{__dcpu_mb_cur_max, mbrtowc, wcrtomb, wcwidth, MbState, Wchar};

use super::{
    cells_mut, doupdate, screen, wattr_off, wattr_on, wattr_set, wattroff, wattron, wattrset,
    wcolor_set, wnoutrefresh, Output, Terminal, Window, A_STANDOUT, Cell, BLANK_CELL, ERR, OK,
    wide::{combine, CChar, COMPLEX_CHARACTERS},
};
use super::super::screen::WIDE_TRAIL;

const COUNT: usize = 8;
const WIDTH: usize = 8;
const TEXT_BYTES: usize = WIDTH * COMPLEX_CHARACTERS * 4 + 1;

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
    cells: [Cell; WIDTH],
    length: usize,
    text: [u8; TEXT_BYTES],
    justify: i32,
}

impl Label {
    const EMPTY: Self = Self {
        cells: [BLANK_CELL; WIDTH],
        length: 0,
        text: [0; TEXT_BYTES],
        justify: 0,
    };

    fn field(&self, width: usize) -> [Cell; WIDTH] {
        let mut columns = 0;
        let mut length = 0;
        for glyph in &self.cells[..self.length] {
            if columns + glyph.columns() > width { break; }
            columns += glyph.columns();
            length += 1;
        }
        let spare = width - columns;
        let mut start = match self.justify {
            1 => spare / 2,
            2 => spare,
            _ => 0,
        };
        let mut field = [BLANK_CELL; WIDTH];
        for &glyph in &self.cells[..length] {
            field[start] = glyph;
            if glyph.columns() == 2 {
                field[start + 1] = Cell::narrow(WIDE_TRAIL);
            }
            start += glyph.columns();
        }
        field
    }
}

fn encode_cells(
    cells: &[Cell], output: &mut [u8; TEXT_BYTES],
    mut encode: impl FnMut(Wchar, &mut [u8; 4]) -> Option<usize>,
) -> Option<usize> {
    let mut length = 0;
    for &cell in cells.iter().filter(|cell| !cell.is_trail()) {
        for &character in CChar::from_display(cell).characters() {
            let mut bytes = [0; 4];
            let size = encode(character, &mut bytes)?;
            output[length..length + size].copy_from_slice(&bytes[..size]);
            length += size;
        }
    }
    output[length] = 0;
    Some(length)
}

#[derive(PartialEq, Eq)]
struct HardwareFrame {
    fields: [[u8; TEXT_BYTES]; COUNT],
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
    fn hardware_width(terminal: &Terminal) -> Option<usize> {
        if terminal.numeric_capability(b"nlab")? < COUNT as i32
            || terminal.capability(b"pln").is_none_or(<[u8]>::is_empty)
        {
            return None;
        }
        Some(terminal.numeric_capability(b"lw").unwrap_or(WIDTH as i32).clamp(1, WIDTH as i32) as usize)
    }

    pub(super) fn hardware(terminal: &Terminal) -> Option<Self> {
        let width = Self::hardware_width(terminal)?;
        Some(Self::new(Backend::Hardware { width, frame: None, dirty: false }))
    }

    pub(super) fn matches_terminal(&self, terminal: &Terminal) -> bool {
        match self.backend {
            Backend::Hardware { width, .. } => Self::hardware_width(terminal) == Some(width),
            Backend::Line { .. } => true,
        }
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
        let Backend::Hardware { frame: Some(frame), dirty: true, .. } = &self.backend else {
            return Ok(());
        };
        if !frame.visible && terminal.capability(b"rmln").is_some_and(|bytes| !bytes.is_empty()) {
            return output.optional(terminal, b"rmln", 1);
        }
        let mut sequence = [0; 256 + TEXT_BYTES];
        for (index, field) in frame.fields.iter().enumerate() {
            let field = field.split(|&byte| byte == 0).next().unwrap_or_default();
            let length = terminal.expand_label((index + 1) as i32, field, &mut sequence).ok_or(fmt::Error)?;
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

fn set_label(number: c_int, justify: c_int, mut next: impl FnMut() -> Result<Option<Wchar>, ()>) -> c_int {
    let Some(index) = label_index(number) else { return ERR };
    if !(0..=2).contains(&justify) {
        return ERR;
    }
    let Some(labels) = unsafe { screen() }.and_then(|screen| screen.labels.as_mut()) else { return ERR };
    let mut label = Label { justify, ..Label::EMPTY };
    let mut columns = 0;
    loop {
        let character = match next() {
            Ok(Some(character)) => character,
            Ok(None) => break,
            Err(()) if columns == WIDTH => break,
            Err(()) => return ERR,
        };
        let width = match wcwidth(character) {
            0 if label.length != 0 => {
                let last = &mut label.cells[label.length - 1];
                *last = combine(*last, &[character]);
                continue;
            }
            _ if columns == WIDTH => break,
            width @ (1 | 2) => width as usize,
            _ => return ERR,
        };
        if label.length == 0 && character == Wchar::from(b' ') { continue; }
        if columns + width > WIDTH { break; }
        let Ok(Some(cell)) = CChar::new(character, 0, 0).to_cell() else {
            return ERR;
        };
        label.cells[label.length] = cell;
        label.length += 1;
        columns += width;
    }
    while label.length > 0 && label.cells[label.length - 1] == BLANK_CELL {
        label.length -= 1;
    }
    labels.entries[index] = label;
    OK
}

#[no_mangle]
pub unsafe extern "C" fn slk_set(number: c_int, mut text: *const c_char, justify: c_int) -> c_int {
    let mut state = MbState::default();
    let max_bytes = __dcpu_mb_cur_max();
    set_label(number, justify, || {
        if text.is_null() { return Ok(None); }
        let mut character = 0;
        match unsafe { mbrtowc(&mut character, text, max_bytes, &mut state) } {
            0 => Ok(None),
            usize::MAX => Err(()),
            length if length == usize::MAX - 1 => Err(()),
            length => {
                text = unsafe { text.add(length) };
                Ok(Some(character))
            }
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn slk_wset(number: c_int, mut text: *const Wchar, justify: c_int) -> c_int {
    set_label(number, justify, || {
        if text.is_null() { return Ok(None); }
        let character = unsafe { text.read() };
        if character == 0 { return Ok(None); }
        text = unsafe { text.add(1) };
        Ok(Some(character))
    })
}

#[no_mangle]
pub unsafe extern "C" fn slk_label(number: c_int) -> *mut c_char {
    let Some(index) = label_index(number) else { return ptr::null_mut() };
    let Some(labels) = unsafe { screen() }.and_then(|screen| screen.labels.as_mut()) else {
        return ptr::null_mut();
    };
    let label = &mut labels.entries[index];
    let mut state = MbState::default();
    if encode_cells(&label.cells[..label.length], &mut label.text, |character, bytes| {
        let length = unsafe { wcrtomb(bytes.as_mut_ptr().cast(), character, &mut state) };
        (length <= bytes.len()).then_some(length)
    }).is_none() {
        return ptr::null_mut();
    }
    label.text.as_mut_ptr().cast()
}

fn render_row(cells: &mut [Cell], entries: &[Label; COUNT], format: Format, attributes: u32) {
    let groups = match format {
        Format::ThreeTwoThree => [3, 5],
        Format::FourFour => [4, COUNT],
    };
    let width = (cells.len().saturating_sub(groups.iter().filter(|&&boundary| boundary < COUNT).count()) / COUNT)
        .clamp(1, WIDTH);
    let spare = cells.len().saturating_sub(COUNT * width);
    let gaps = if groups[1] == COUNT { [spare, 0] } else { [spare / 2, spare - spare / 2] };
    let mut start = 0;
    for (index, label) in entries.iter().enumerate() {
        if start >= cells.len() { break; }
        let visible = width.min(cells.len() - start);
        let field = label.field(visible);
        for (cell, mut glyph) in cells[start..].iter_mut().zip(field[..visible].iter().copied()) {
            if !glyph.is_trail() {
                glyph.packed |= attributes;
            }
            *cell = glyph;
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
            let mut fields = [[0; TEXT_BYTES]; COUNT];
            for (output, label) in fields.iter_mut().zip(&labels.entries) {
                if labels.visible {
                    if encode_cells(&label.field(*width)[..*width], output, |character, bytes| {
                        Some(char::from_u32(character as u32)?.encode_utf8(bytes).len())
                    }).is_none() {
                        return ERR;
                    }
                } else {
                    output[..*width].fill(b' ');
                }
            }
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
                render_row(cells, &labels.entries, *format, line.attributes);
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
