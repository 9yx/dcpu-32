use core::{ffi::CStr, ops::Range};

use dcpu32_gpi::Gpi;
use dcpu32_user::allocator::Buffer;
use dcpu32_user::ninep::pm_queue::SV_INSERTMODE;
use dcpu32_win_user::pmwin::{
    ClassInfo, ClipboardBuffer, ClipboardInput, ClipboardOutput, CreateWindow, Paint, RectL, Thread,
    WindowParams, CFI_POINTER, CURSOR_FLASH, CURSOR_FRAME, CURSOR_SETPOS, DT_VCENTER, HWND_DESKTOP, QW_OWNER, WM_CHAR, WM_CREATE,
    WM_ENABLE, WM_PAINT, WM_QUERYDLGCODE, WM_QUERYWINDOWPARAMS, WM_SETFOCUS, WM_SETWINDOWPARAMS,
    WM_SHOW, WM_SIZE, WPM_TEXT,
};
use dcpu32_win_user::Point;

use super::{
    alloc::boxed::Box, begin_paint, create_cursor, destroy_cursor, dialog, end_paint, frame,
    invalidate_rect, is_window_enabled, is_window_visible, query_capture, query_focus, query_sys_value, query_window,
    query_window_rect, query_window_ulong, query_window_ushort, set_capture, set_focus, set_window_bits,
    set_sys_value, show_cursor, WINDOWS,
};
use super::super::{clipboard, draw_border, draw_text, fill_rect, send_window};

const ES_ALIGN: u32 = 3;
const ES_AUTOSCROLL: u32 = 4;
const ES_MARGIN: u32 = 8;
const ES_AUTOTAB: u32 = 0x10;
const ES_READONLY: u32 = 0x20;
const ES_UNREADABLE: u32 = 0x80;
const EM_QUERYCHANGED: u32 = 0x0140;
const EM_QUERYSEL: u32 = 0x0141;
const EM_SETSEL: u32 = 0x0142;
const EM_SETTEXTLIMIT: u32 = 0x0143;
const EM_CUT: u32 = 0x0144;
const EM_COPY: u32 = 0x0145;
const EM_CLEAR: u32 = 0x0146;
const EM_PASTE: u32 = 0x0147;
const EM_QUERYFIRSTCHAR: u32 = 0x0148;
const EM_SETFIRSTCHAR: u32 = 0x0149;
const EM_QUERYREADONLY: u32 = 0x014a;
const EM_SETREADONLY: u32 = 0x014b;
const EM_SETINSERTMODE: u32 = 0x014c;
const EN_SETFOCUS: u16 = 1;
const EN_KILLFOCUS: u16 = 2;
const EN_CHANGE: u16 = 4;
const EN_SCROLL: u16 = 8;
const EN_MEMERROR: u16 = 16;
const EN_OVERFLOW: u16 = 32;
const EN_INSERTMODETOGGLE: u16 = 64;
const WM_CONTROL: u16 = 0x30;
const WM_MOUSEMOVE: u32 = 0x70;
const WM_BUTTON1DOWN: u32 = 0x71;
const WM_BUTTON1UP: u32 = 0x72;
const CF_TEXT: u16 = 1;
const WINDOW: i32 = -20;
const WINDOW_FRAME: i32 = -19;
const WINDOW_TEXT: i32 = -17;
const MAX_TEXT: usize = i16::MAX as usize;

pub(super) const CONTROL_BYTES: usize = 8;
pub(super) const CLASS: ClassInfo = ClassInfo { proc: Some(procedure), style: 4, window_data: 0 };

pub(super) struct EntryField {
    anchor: usize,
    cursor: usize,
    first: usize,
    limit: usize,
    changed: bool,
    focused: bool,
    caret: Option<Caret>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Caret {
    position: Point,
    size: Point,
    clip: RectL,
    flags: u32,
}

impl EntryField {
    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.cursor)..self.anchor.max(self.cursor)
    }

    fn visible_first(&mut self, columns: usize, style: u32) -> bool {
        let previous = self.first;
        if style & (ES_ALIGN | ES_AUTOSCROLL) != ES_AUTOSCROLL {
            self.first = 0;
        } else if self.cursor < self.first {
            self.first = self.cursor;
        } else if self.cursor >= self.first + columns {
            self.first = self.cursor.saturating_sub(columns.saturating_sub(1));
        }
        self.first != previous
    }
}

fn with_entry<T>(
    hwnd: u32, action: impl FnOnce(&mut EntryField, &mut Buffer<u8>) -> T,
) -> Option<T> {
    WINDOWS.with_table(|table| {
        let window = table.procedures.iter_mut().flatten().find(|window| window.hwnd == hwnd)?;
        Some(action(window.entry_field.as_mut()?, window.title.as_mut()?))
    }).flatten()
}

fn line(bytes: &[u8]) -> &[u8] {
    let end = bytes.iter().position(|&b| matches!(b, b'\r' | b'\n' | 0)).unwrap_or(bytes.len());
    &bytes[..end]
}

fn grow_text(text: &mut Buffer<u8>, length: usize, byte: u8) -> Result<(), u32> {
    let previous = text.len();
    let block = [byte; 128];
    while text.len() < length {
        let count = (length - text.len()).min(block.len());
        if let Err(error) = text.extend(&block[..count]) {
            text.truncate(previous);
            return Err(error);
        }
    }
    Ok(())
}

fn initialize(hwnd: u32, control: usize, create: &CreateWindow) -> bool {
    let (limit, anchor, cursor) = if control == 0 {
        (32, 0, 0)
    } else {
        let words = control as *const u16;
        // Native ENTRYFDATA is a length followed by three 16-bit fields.
        if usize::from(unsafe { words.read_unaligned() }) < CONTROL_BYTES { return false; }
        let [_, limit, anchor, cursor] = unsafe { (control as *const [u16; 4]).read_unaligned() };
        (usize::from(limit).min(MAX_TEXT), usize::from(anchor), usize::from(cursor))
    };
    let bytes = if create.text.is_null() { &[][..] }
        else { line(unsafe { CStr::from_ptr(create.text.cast()) }.to_bytes()) };
    let mut title = Buffer::new();
    if title.extend(&bytes[..bytes.len().min(limit)]).is_err() { return false; }
    WINDOWS.with_table(|table| {
        let Some(window) = table.procedures.iter_mut().flatten().find(|window| window.hwnd == hwnd)
        else { return false; };
        window.entry_field = Some(EntryField {
            anchor: anchor.min(title.len()), cursor: cursor.min(title.len()), first: 0, limit,
            changed: false, focused: false, caret: None,
        });
        window.title = Some(title);
        true
    }).unwrap_or(false)
}

fn notify(thread: &mut Thread<'_>, hwnd: u32, code: u16) {
    let owner = query_window(thread, hwnd, QW_OWNER, 0);
    if owner != 0 && owner != hwnd {
        let id = query_window_ushort(thread, hwnd, -1);
        let parameter = usize::from(id) | (usize::from(code) << 16);
        send_window(thread, owner, WM_CONTROL, parameter, hwnd as usize);
    }
}

fn refresh(thread: &mut Thread<'_>, hwnd: u32) {
    let style = query_window_ulong(thread, hwnd, -2);
    let width = thread.window_position(hwnd).map_or(0, |position| position.width);
    let side = if style & ES_MARGIN != 0 { 2 } else { 0 };
    let cell = crate::gpi_window_dc::system_font_cell().x;
    let columns = ((width - 2 * side).max(0) / cell).max(1) as usize;
    let scrolled = with_entry(hwnd, |field, _| field.visible_first(columns, style)).unwrap_or(false);
    invalidate_rect(thread, hwnd, None, 0);
    update_caret(thread, hwnd, style);
    if scrolled { notify(thread, hwnd, EN_SCROLL); }
}

fn caret_geometry(thread: &Thread<'_>, hwnd: u32, style: u32) -> Option<Caret> {
    let mut bounds = RectL::EMPTY;
    if query_window_rect(thread, hwnd, Some(&mut bounds)) == 0 { return None; }
    let margin = if style & ES_MARGIN != 0 { 2 } else { 0 };
    let clip = RectL::new(margin, margin, bounds.right - margin, bounds.top - margin);
    if clip.right <= clip.left || clip.top <= clip.bottom { return None; }
    let cell = crate::gpi_window_dc::system_font_cell();
    let insert = query_sys_value(HWND_DESKTOP, SV_INSERTMODE) != 0;
    with_entry(hwnd, |field, text| {
        if !field.selection().is_empty() || field.cursor < field.first { return None; }
        let start = text_origin(style, bounds.right, text.len(), cell.x);
        let x = start + (field.cursor - field.first) as i32 * cell.x;
        if x >= clip.right { return None; }
        let y = ((bounds.top - cell.y) / 2).max(clip.bottom);
        let width = if insert { 1 } else { cell.x };
        Some(Caret {
            position: Point::new(x, y),
            size: Point::new(width, cell.y.min(clip.top - y)),
            clip,
            flags: CURSOR_FLASH | if insert { 0 } else { CURSOR_FRAME },
        })
    }).flatten()
}

#[inline(never)]
fn update_caret(thread: &Thread<'_>, hwnd: u32, style: u32) {
    let Some((focused, previous)) = with_entry(hwnd, |field, _| (field.focused, field.caret))
    else { return; };
    let next = if focused && is_window_visible(thread, hwnd) != 0 && is_window_enabled(thread, hwnd) != 0 {
        caret_geometry(thread, hwnd, style)
    } else { None };
    if next == previous { return; }
    let applied = match next {
        Some(caret) => {
            let moved = previous.is_some_and(|old| {
                old.size == caret.size && old.clip == caret.clip && old.flags == caret.flags
                    && create_cursor(thread, hwnd, &caret.position, &caret.size, CURSOR_SETPOS, None) != 0
            });
            if moved {
                Some(caret)
            } else if create_cursor(thread, hwnd, &caret.position, &caret.size, caret.flags, Some(&caret.clip)) == 0 {
                None
            } else if show_cursor(thread, hwnd, 1) != 0 {
                Some(caret)
            } else {
                destroy_cursor(thread, hwnd);
                None
            }
        }
        None => {
            destroy_cursor(thread, hwnd);
            None
        }
    };
    with_entry(hwnd, |field, _| field.caret = applied);
}

enum EditRange<'a> {
    Selection, All, Before, After, Overtype,
    Cut { selection: Range<usize>, bytes: &'a [u8] },
}

#[inline(never)]
fn replace(thread: &mut Thread<'_>, hwnd: u32, range: EditRange<'_>, insert: &[u8]) -> bool {
    let input = line(insert);
    let result = with_entry(hwnd, |field, text| {
        let mut selected = field.selection();
        match range {
            EditRange::All => selected = 0..text.len(),
            EditRange::Before if selected.is_empty() => selected.start = selected.start.saturating_sub(1),
            EditRange::After if selected.is_empty() => selected.end = (selected.end + 1).min(text.len()),
            EditRange::Overtype if selected.is_empty() => {
                selected.end = (selected.end + input.len()).min(text.len());
            }
            EditRange::Cut { selection, bytes } if selection != selected || &text[selected.clone()] != bytes => {
                // Clipboard callbacks may have edited the field or moved the selection.
                return Err(0);
            }
            _ => {}
        }
        let previous = text.len();
        let length = previous - selected.len() + input.len();
        if length > MAX_TEXT || length > field.limit && !input.is_empty() {
            return Err(EN_OVERFLOW);
        }
        let changed = &text[selected.clone()] != input;
        if changed {
            grow_text(text, length, 0).map_err(|_| EN_MEMERROR)?;
            let end = selected.start + input.len();
            text.copy_within(selected.end..previous, end);
            text[selected.start..end].copy_from_slice(input);
            text.truncate(length);
            field.changed = true;
        }
        field.cursor = selected.start + input.len();
        field.anchor = field.cursor;
        Ok(changed)
    });
    match result {
        Some(Ok(changed)) => {
            refresh(thread, hwnd);
            if changed { notify(thread, hwnd, EN_CHANGE); }
            true
        }
        Some(Err(event)) if event != 0 => { notify(thread, hwnd, event); false }
        _ => false,
    }
}

fn selection(thread: &mut Thread<'_>, hwnd: u32, anchor: usize, cursor: usize) -> usize {
    let found = with_entry(hwnd, |field, text| {
        field.anchor = anchor.min(text.len());
        field.cursor = cursor.min(text.len());
    }).is_some();
    if found { refresh(thread, hwnd); }
    usize::from(found)
}

fn character(thread: &mut Thread<'_>, hwnd: u32, first: usize, second: usize, style: u32) -> usize {
    const KEY_UP: usize = 0x0040;
    const CHAR: usize = 0x0001;
    const VIRTUAL: usize = 0x0002;
    const SHIFT: usize = 0x0008;
    const CONTROL_OR_ALT: usize = 0x0030;
    if first & KEY_UP != 0 || is_window_enabled(thread, hwnd) == 0 { return 0; }
    if first & VIRTUAL != 0 {
        let key = (second >> 16) as u16;
        match key {
            0x13..=0x15 | 0x17 => {
                let Some((anchor, cursor)) = with_entry(hwnd, |field, text| {
                    let range = field.selection();
                    let extend = first & SHIFT != 0;
                    let cursor = match key {
                        0x13 => text.len(),
                        0x14 => 0,
                        0x15 if !extend && !range.is_empty() => range.start,
                        0x17 if !extend && !range.is_empty() => range.end,
                        0x15 => field.cursor.saturating_sub(1),
                        _ => (field.cursor + 1).min(text.len()),
                    };
                    (if extend { field.anchor } else { cursor }, cursor)
                }) else { return 0; };
                return selection(thread, hwnd, anchor, cursor);
            }
            0x05 | 0x1b if style & ES_READONLY == 0 => {
                let range = if key == 0x05 { EditRange::Before } else { EditRange::After };
                return usize::from(replace(thread, hwnd, range, &[]));
            }
            0x1a if style & ES_READONLY == 0 => {
                if with_entry(hwnd, |_, _| ()).is_none() { return 0; }
                let previous = query_sys_value(HWND_DESKTOP, SV_INSERTMODE);
                if set_sys_value(HWND_DESKTOP, SV_INSERTMODE, i32::from(previous == 0)) == 0 {
                    return 0;
                }
                refresh(thread, hwnd);
                notify(thread, hwnd, EN_INSERTMODETOGGLE);
                return 1;
            }
            _ => {}
        }
    }
    let byte = second as u16;
    if first & (CHAR | CONTROL_OR_ALT) == CHAR && (0x20..=0xff).contains(&byte)
        && byte != 0x7f && style & ES_READONLY == 0
    {
        let buffer = [byte as u8; 255];
        let repeat = ((first >> 16) as u8).max(1) as usize;
        let tab = style & ES_AUTOTAB != 0 && with_entry(hwnd, |field, text| {
            field.focused && field.cursor == text.len() && field.selection().is_empty()
                && text.len() + repeat == field.limit
        }).unwrap_or(false);
        let range = if query_sys_value(HWND_DESKTOP, SV_INSERTMODE) != 0 {
            EditRange::Selection
        } else {
            EditRange::Overtype
        };
        let changed = replace(thread, hwnd, range, &buffer[..repeat]);
        if changed && tab && query_focus(thread, HWND_DESKTOP, 0) == hwnd {
            dialog::forward_character(thread, hwnd, VIRTUAL, 0x0006_0000);
        }
        return usize::from(changed);
    }
    dialog::forward_character(thread, hwnd, first, second)
}

fn clipboard_edit(thread: &mut Thread<'_>, hwnd: u32, message: u32, style: u32) -> usize {
    if (message != EM_COPY && style & ES_READONLY != 0)
        || (message != EM_PASTE && style & ES_UNREADABLE != 0)
    {
        return 0;
    }
    let owned = super::super::owner().is_some_and(|owner| thread.clipboard_descriptor(owner).is_some());
    if !owned && clipboard::open_clipboard(thread, 0) == 0 { return 0; }
    let mut bytes = Buffer::new();
    let mut copied = None;
    let transfer = if message == EM_PASTE {
        let size = unsafe { clipboard::query_data(thread, 0, CF_TEXT, ClipboardOutput::Size) } as usize;
        size != 0 && size <= MAX_TEXT + 1 && grow_text(&mut bytes, size, 0).is_ok()
            && unsafe { clipboard::query_data(thread, 0, CF_TEXT, ClipboardOutput::Bytes(ClipboardBuffer::new(&mut bytes))) }
                as usize == size
    } else {
        let selected = with_entry(hwnd, |field, text| {
            let selection = field.selection();
            if selection.is_empty() || bytes.extend(&text[selection.clone()]).is_err()
                || bytes.extend(&[0]).is_err()
            {
                return false;
            }
            copied = Some(selection);
            true
        }).unwrap_or(false);
        selected && clipboard::empty_clipboard(thread, 0) != 0 && unsafe {
            clipboard::set_data(thread, 0, &mut ClipboardInput::Bytes { bytes: bytes.as_ptr(), length: bytes.len() },
                CF_TEXT, CFI_POINTER)
        } != 0
    };
    if !owned { clipboard::close_clipboard(thread, 0); }
    if !transfer { return 0; }
    match message {
        EM_PASTE => usize::from(replace(thread, hwnd, EditRange::Selection, &bytes)),
        EM_CUT => {
            let Some(selection) = copied else { return 0; };
            let range = EditRange::Cut { selection, bytes: &bytes[..bytes.len() - 1] };
            usize::from(replace(thread, hwnd, range, &[]))
        }
        _ => 1,
    }
}

pub(in crate::pmwin_abi) extern "C" fn procedure(
    thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize,
) -> usize {
    match message {
        WM_CREATE => {
            let Some(create) = (unsafe { (second as *const CreateWindow).as_ref() }) else { return 1; };
            usize::from(!initialize(hwnd, first, create))
        }
        WM_QUERYDLGCODE => 1,
        WM_PAINT => paint(thread, hwnd),
        WM_ENABLE | WM_SHOW | WM_SIZE => { refresh(thread, hwnd); 0 }
        WM_SETFOCUS => {
            let focused = second as u16 != 0;
            if with_entry(hwnd, |field, _| core::mem::replace(&mut field.focused, focused)) == Some(!focused) {
                refresh(thread, hwnd);
                notify(thread, hwnd, if focused { EN_SETFOCUS } else { EN_KILLFOCUS });
            }
            0
        }
        WM_QUERYWINDOWPARAMS => {
            let Some(params) = (unsafe { (first as *mut WindowParams).as_mut() }) else { return 0; };
            let result = frame::control_text_params(thread, hwnd, message, params).unwrap_or(false);
            if result { with_entry(hwnd, |field, _| field.changed = false); }
            usize::from(result)
        }
        WM_SETWINDOWPARAMS => {
            let Some(params) = (unsafe { (first as *const WindowParams).as_ref() }) else { return 0; };
            if params.status & WPM_TEXT == 0 { return 0; }
            let bytes = if params.text.is_null() { &[][..] }
                else { unsafe { CStr::from_ptr(params.text.cast()) }.to_bytes() };
            usize::from(replace(thread, hwnd, EditRange::All, bytes))
        }
        EM_QUERYCHANGED => with_entry(hwnd, |field, _| usize::from(core::mem::take(&mut field.changed))).unwrap_or(0),
        EM_QUERYSEL => with_entry(hwnd, |field, _| {
            let range = field.selection();
            range.start | (range.end << 16)
        }).unwrap_or(0),
        EM_SETSEL => selection(thread, hwnd, usize::from(first as u16), usize::from((first >> 16) as u16)),
        EM_SETTEXTLIMIT => {
            let limit = first as i16;
            if limit < 0 { return 0; }
            let installed = with_entry(hwnd, |field, text| {
                let previous = text.len();
                if grow_text(text, limit as usize, 0).is_err() { return false; }
                text.truncate(previous);
                field.limit = limit as usize;
                true
            });
            if installed == Some(false) { notify(thread, hwnd, EN_MEMERROR); }
            usize::from(installed == Some(true))
        }
        EM_QUERYFIRSTCHAR => with_entry(hwnd, |field, _| field.first).unwrap_or(0),
        EM_SETFIRSTCHAR => {
            let style = query_window_ulong(thread, hwnd, -2);
            if style & (ES_ALIGN | ES_AUTOSCROLL) != ES_AUTOSCROLL || (first as i16) < 0 { return 0; }
            if with_entry(hwnd, |field, text| field.first = usize::from(first as u16).min(text.len())).is_none() {
                return 0;
            }
            invalidate_rect(thread, hwnd, None, 0);
            update_caret(thread, hwnd, style);
            notify(thread, hwnd, EN_SCROLL);
            1
        }
        EM_QUERYREADONLY => usize::from(query_window_ulong(thread, hwnd, -2) & ES_READONLY != 0),
        EM_SETREADONLY => {
            if with_entry(hwnd, |_, _| ()).is_none() { return 0; }
            let previous = query_window_ulong(thread, hwnd, -2) & ES_READONLY != 0;
            let bits = if first as u16 == 0 { 0 } else { ES_READONLY };
            set_window_bits(thread, hwnd, -2, bits, ES_READONLY);
            refresh(thread, hwnd);
            usize::from(previous)
        }
        EM_SETINSERTMODE => {
            if with_entry(hwnd, |_, _| ()).is_none() { return 0; }
            let previous = query_sys_value(HWND_DESKTOP, SV_INSERTMODE);
            if set_sys_value(HWND_DESKTOP, SV_INSERTMODE, i32::from(first as u16 != 0)) == 0 {
                return 0;
            }
            refresh(thread, hwnd);
            usize::from(previous != 0)
        }
        EM_CLEAR if query_window_ulong(thread, hwnd, -2) & ES_READONLY == 0 => {
            usize::from(replace(thread, hwnd, EditRange::Selection, &[]))
        }
        EM_CUT | EM_COPY | EM_PASTE => {
            let style = query_window_ulong(thread, hwnd, -2);
            clipboard_edit(thread, hwnd, message, style)
        }
        WM_CHAR => {
            let style = query_window_ulong(thread, hwnd, -2);
            character(thread, hwnd, first, second, style)
        }
        WM_BUTTON1DOWN | WM_MOUSEMOVE | WM_BUTTON1UP => {
            if message == WM_MOUSEMOVE {
                super::pointer::set_for_window(thread, hwnd, dcpu32_win_user::pmwin::SPTR_TEXT);
            }
            let start = message == WM_BUTTON1DOWN;
            if start && is_window_enabled(thread, hwnd) != 0 {
                set_focus(thread, HWND_DESKTOP, hwnd);
                set_capture(thread, HWND_DESKTOP, hwnd);
            }
            if query_capture(thread, HWND_DESKTOP, 0) != hwnd { return 0; }
            let style = query_window_ulong(thread, hwnd, -2);
            let cell = crate::gpi_window_dc::system_font_cell().x;
            let width = thread.window_position(hwnd).map_or(0, |window| window.width);
            let x = i32::from(first as i16);
            let result = with_entry(hwnd, |field, text| {
                let origin = text_origin(style, width, text.len(), cell);
                let offset = ((x - origin + cell / 2).div_euclid(cell)).max(0) as usize;
                let cursor = (field.first + offset).min(text.len());
                (if start { cursor } else { field.anchor }, cursor)
            });
            if let Some((anchor, cursor)) = result { selection(thread, hwnd, anchor, cursor); }
            if message == WM_BUTTON1UP { set_capture(thread, HWND_DESKTOP, 0); }
            0
        }
        _ => super::def_window_proc(thread, hwnd, message, first, second),
    }
}

fn text_origin(style: u32, width: i32, length: usize, cell: i32) -> i32 {
    let margin = if style & ES_MARGIN != 0 { 2 } else { 0 };
    let spare = (width - 2 * margin - length as i32 * cell).max(0);
    margin + match style & ES_ALIGN { 1 => spare / 2, 2 => spare, _ => 0 }
}

#[inline(never)]
fn paint(thread: &Thread<'_>, hwnd: u32) -> usize {
    let style = query_window_ulong(thread, hwnd, -2);
    let mut bounds = RectL::EMPTY;
    if query_window_rect(thread, hwnd, Some(&mut bounds)) == 0 { return 0; }
    let mut slot = Box::write(Box::new_uninit(), dcpu32_gpi::device::CachedWindowPs::default());
    let mut painting = Paint::cached(&mut slot);
    if begin_paint(thread, hwnd, &mut painting, None) == 0 { return 0; }
    if let Some(ps) = painting.try_presentation_space() {
        fill_rect(Some(ps), Some(&bounds), WINDOW);
        if style & ES_MARGIN != 0 {
            draw_border(thread, Some(ps), Some(&bounds), 1, 1, WINDOW_FRAME, WINDOW, 0);
        }
        with_entry(hwnd, |field, text| paint_text(thread, ps, bounds, style, field, text));
    }
    end_paint(thread, &mut painting);
    update_caret(thread, hwnd, style);
    0
}

fn paint_text(thread: &Thread<'_>, ps: &mut Gpi<'_>, bounds: RectL, style: u32, field: &EntryField, text: &[u8]) {
    let cell = crate::gpi_window_dc::system_font_cell();
    let start = text_origin(style, bounds.right, text.len(), cell.x);
    let first = field.first.min(text.len());
    let end = text.len().min(first + ((bounds.right - start).max(0) / cell.x) as usize);
    let mut mask = Buffer::new();
    let shown: &[u8] = if style & ES_UNREADABLE == 0 { &text[first..end] }
        else {
            if grow_text(&mut mask, end - first, b'*').is_err() { return; }
            &mask
        };
    let clip = RectL { left: start, ..bounds };
    let write = |ps: &mut Gpi<'_>, mut rect: RectL, bytes: &[u8], ink, paper| unsafe {
        draw_text::draw_text(thread, Some(ps), bytes.len() as i32, bytes.as_ptr(), Some(&mut rect), ink, paper, DT_VCENTER);
    };
    write(ps, clip, shown, WINDOW_TEXT, WINDOW);
    if !field.focused { return; }
    let selected = field.selection();
    let from = selected.start.clamp(first, end) - first;
    let to = selected.end.clamp(first, end) - first;
    if from != to {
        let selected_rect = RectL { left: start + from as i32 * cell.x, right: start + to as i32 * cell.x, ..bounds };
        fill_rect(Some(ps), Some(&selected_rect), WINDOW_TEXT);
        write(ps, selected_rect, &shown[from..to], WINDOW, WINDOW_TEXT);
    }
}
