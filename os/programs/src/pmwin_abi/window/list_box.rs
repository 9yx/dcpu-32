use core::{ffi::CStr, ptr};

use dcpu32_gpi::Rect;
use dcpu32_user::allocator::Buffer;
use dcpu32_win_user::pmwin::{
    ClassInfo, CreateWindow, OwnerItem, Paint, RectL, Thread, WindowPos, DT_VCENTER, HWND_DESKTOP,
    HWND_TOP, QW_OWNER, SPTR_ARROW, SWP_HIDE, SWP_MOVE, SWP_SHOW, SWP_SIZE, WM_ADJUSTWINDOWPOS,
    WM_CHAR, WM_CREATE, WM_DRAWITEM, WM_ENABLE, WM_MEASUREITEM, WM_PAINT,
    WM_SETFOCUS, WM_SHOW, WM_SIZE,
    LIT_END, LIT_ERROR, LIT_FIRST, LIT_MEMERROR, LIT_NONE, LIT_SORTASCENDING, LIT_SORTDESCENDING,
    LM_DELETEALL, LM_DELETEITEM, LM_INSERTITEM, LM_QUERYITEMCOUNT, LM_QUERYITEMHANDLE,
    LM_QUERYITEMTEXT, LM_QUERYITEMTEXTLENGTH, LM_QUERYSELECTION, LM_QUERYTOPINDEX, LM_SEARCHSTRING,
    LM_SELECTITEM, LM_SETITEMHANDLE, LM_SETITEMHEIGHT, LM_SETITEMTEXT, LM_SETTOPINDEX, LN_ENTER,
    LN_KILLFOCUS, LN_SCROLL, LN_SELECT, LN_SETFOCUS, LSS_CASESENSITIVE, LSS_PREFIX, LSS_SUBSTRING,
    LS_HORZSCROLL, LS_MULTIPLESEL, LS_NOADJUSTPOS, LS_OWNERDRAW,
};

use super::{
    alloc::{boxed::Box, vec::Vec}, begin_paint, create_window, end_paint, invalidate_rect,
    is_window_enabled, query_sys_value, query_window, query_window_ushort, set_focus,
    set_window_pos, WINDOWS, WS_VISIBLE,
};
use super::super::{draw_border, draw_text, fill_rect, send_window};
use super::scrollbar::{WM_HSCROLL, WM_VSCROLL};

pub(super) const CLASS: ClassInfo = ClassInfo { proc: Some(procedure), style: 4, window_data: 0 };

const WM_CONTROL: u16 = 0x30;
const WM_MOUSEMOVE: u32 = 0x70;
const WM_BUTTON1DOWN: u32 = 0x71;
const WM_BUTTON1DBLCLK: u32 = 0x73;
const WINDOW: i32 = -20;
const WINDOW_FRAME: i32 = -19;
const WINDOW_TEXT: i32 = -17;
const MAX_COUNT: usize = i16::MAX as usize;
const VERTICAL: u16 = 0xc001;
const HORIZONTAL: u16 = 0xc002;

struct Item {
    text: Buffer<u8>,
    handle: u32,
    selected: bool,
    painted_selection: Option<bool>,
}

pub(super) struct State {
    items: Vec<Item>,
    style: u32,
    top: usize,
    left: usize,
    cursor: usize,
    item_height: i32,
    scrollbar_size: (i32, i32),
    vertical: u32,
    horizontal: u32,
    focused: bool,
}

impl State {
    fn new(style: u32) -> Self {
        Self {
            items: Vec::new(), style, top: 0, left: 0, cursor: 0,
            item_height: crate::gpi_window_dc::system_font_cell().y,
            scrollbar_size: (0, 0), vertical: 0, horizontal: 0, focused: false,
        }
    }

    fn multiple(&self) -> bool { self.style & LS_MULTIPLESEL != 0 }

    fn insert(&mut self, index: i16, bytes: &[u8]) -> i16 {
        let count = self.items.len();
        let position = match index {
            LIT_END => count,
            LIT_SORTASCENDING => self.items.iter().position(|item| &item.text[..] > bytes).unwrap_or(count),
            LIT_SORTDESCENDING => self.items.iter().position(|item| &item.text[..] < bytes).unwrap_or(count),
            index if index >= 0 && index as usize <= count => index as usize,
            _ => return LIT_ERROR,
        };
        if bytes.len() > MAX_COUNT { return LIT_ERROR; }
        let mut text = Buffer::new();
        if count == MAX_COUNT || text.extend(bytes).is_err() || self.items.try_reserve(1).is_err() {
            return LIT_MEMERROR;
        }
        self.items.insert(position, Item { text, handle: 0, selected: false, painted_selection: None });
        if count != 0 {
            self.cursor += usize::from(position <= self.cursor);
            self.top += usize::from(position <= self.top && self.top != 0);
        }
        position as i16
    }

    fn delete(&mut self, index: usize) -> i16 {
        if index >= self.items.len() { return LIT_ERROR; }
        self.items.remove(index);
        let last = self.items.len().saturating_sub(1);
        self.top = (self.top - usize::from(index < self.top)).min(last);
        self.cursor = (self.cursor - usize::from(index < self.cursor)).min(last);
        self.items.len() as i16
    }

    fn select(&mut self, index: usize, selected: bool) -> bool {
        let changed = self.items[index].selected != selected;
        if selected && !self.multiple() {
            if let Some(previous) = self.items.iter_mut().find(|item| item.selected) {
                previous.selected = false;
            }
        }
        self.items[index].selected = selected;
        changed
    }

    fn visible_cursor(&mut self, rows: usize) {
        self.top = self.top.clamp(self.cursor.saturating_sub(rows.max(1) - 1), self.cursor);
    }

    fn search(&self, flags: u16, start: i16, pattern: &[u8]) -> i16 {
        let count = self.items.len();
        if count == 0 { return LIT_NONE; }
        let start = match start {
            LIT_FIRST => 0,
            index if index >= 0 && (index as usize) < count => index as usize,
            _ => return LIT_ERROR,
        };
        let mode = flags & (LSS_SUBSTRING | LSS_PREFIX);
        if mode == LSS_SUBSTRING | LSS_PREFIX { return LIT_ERROR; }
        let same = |text: &[u8]| {
            if flags & LSS_CASESENSITIVE != 0 { text == pattern }
            else { text.eq_ignore_ascii_case(pattern) }
        };
        (start..count).chain(0..start).find(|&index| {
            let text = &self.items[index].text[..];
            match mode {
                LSS_SUBSTRING => pattern.is_empty() || text.windows(pattern.len()).any(same),
                LSS_PREFIX => text.get(..pattern.len()).is_some_and(same),
                _ => same(text),
            }
        }).map_or(LIT_NONE, |index| index as i16)
    }
}

fn with_list<T>(hwnd: u32, action: impl FnOnce(&mut State) -> T) -> Option<T> {
    WINDOWS.with_table(|table| {
        let window = table.procedures.iter_mut().flatten().find(|window| window.hwnd == hwnd)?;
        Some(action(window.list_box.as_mut()?))
    }).flatten()
}

pub(super) fn local_pointer_message(message: u32) -> bool {
    matches!(message, LM_INSERTITEM | LM_SETITEMTEXT | LM_QUERYITEMTEXT | LM_SEARCHSTRING)
}

fn result(value: i16) -> usize { value as isize as usize }

fn notify(thread: &mut Thread<'_>, hwnd: u32, code: u16) {
    let owner = query_window(thread, hwnd, QW_OWNER, 0);
    if owner != 0 && owner != hwnd {
        let id = query_window_ushort(thread, hwnd, -1);
        send_window(thread, owner, WM_CONTROL, usize::from(id) | (usize::from(code) << 16), hwnd as usize);
    }
}

fn initialize(thread: &mut Thread<'_>, hwnd: u32, second: usize) -> bool {
    let Some(create) = (unsafe { (second as *const CreateWindow).as_ref() }) else { return false; };
    let mut list = State::new(create.style);
    list.scrollbar_size = (query_sys_value(HWND_DESKTOP, 22), query_sys_value(HWND_DESKTOP, 23));
    if create.style & LS_OWNERDRAW != 0 && create.owner != 0 && create.owner != hwnd {
        let height = send_window(thread, create.owner, WM_MEASUREITEM as u16, create.id as u16 as usize, 0) as i16;
        if height > 0 { list.item_height = i32::from(height); }
    }
    WINDOWS.with_table(|table| {
        let Some(window) = table.procedures.iter_mut().flatten().find(|window| window.hwnd == hwnd)
        else { return false; };
        window.list_box = Some(list);
        true
    }).unwrap_or(false)
}

struct Layout {
    bounds: RectL,
    items: RectL,
    rows: usize,
    columns: usize,
    longest: usize,
    bar_width: i32,
    bar_height: i32,
}

impl Layout {
    fn new((width, height): (i32, i32), list: &State) -> Self {
        let client_width = (width - 2).max(0);
        let client_height = (height - 2).max(0);
        let cell = crate::gpi_window_dc::system_font_cell();
        let longest = if list.style & LS_HORZSCROLL != 0 {
            list.items.iter().map(|item| item.text.len()).max().unwrap_or(0)
        } else { 0 };
        let v = list.scrollbar_size.0.clamp(0, client_width);
        let h = list.scrollbar_size.1.clamp(0, client_height);
        let bar_width = v;
        let bar_height = if longest > ((client_width - bar_width - 2).max(0) / cell.x) as usize { h } else { 0 };
        let items = RectL::new(1, 1 + bar_height, 1 + client_width - bar_width, 1 + client_height);
        Self {
            bounds: RectL::new(0, 0, width, height), items,
            rows: ((items.top - items.bottom + if list.style & LS_NOADJUSTPOS != 0 { list.item_height - 1 } else { 0 })
                / list.item_height) as usize,
            columns: ((items.right - items.left - 2).max(0) / cell.x) as usize,
            longest, bar_width, bar_height,
        }
    }

    fn horizontal_max(&self) -> usize { self.longest.saturating_sub(self.columns) }
}

fn dimensions(thread: &Thread<'_>, hwnd: u32) -> (i32, i32) {
    thread.window_position(hwnd).map_or((0, 0), |pos| (pos.width, pos.height))
}

// Each bar is a regular PM child whose messages use the queue's scalar scroll protocol.
fn sync_bar(
    thread: &mut Thread<'_>, hwnd: u32, mut bar: u32, id: u16, bounds: RectL,
    value: usize, maximum: usize, page: usize,
) -> u32 {
    let width = bounds.right - bounds.left;
    let height = bounds.top - bounds.bottom;
    let visible = width > 0 && height > 0;
    if bar == 0 {
        if !visible { return 0; }
        bar = unsafe { create_window(thread, &CreateWindow {
            presentation: ptr::null(), control: ptr::null(), id: u32::from(id), behind: HWND_TOP,
            owner: hwnd, height, width, y: bounds.bottom, x: bounds.left,
            style: WS_VISIBLE | 6 | u32::from(id == VERTICAL),
            text: ptr::null(), class: 0xffff_0008usize as *const u8, parent: hwnd,
        }) };
        if bar == 0 { return 0; }
    } else {
        set_window_pos(thread, &WindowPos {
            flags: if visible { SWP_MOVE | SWP_SIZE | SWP_SHOW } else { SWP_HIDE },
            window: bar, x: bounds.left, y: bounds.bottom, width, height, ..WindowPos::default()
        });
    }
    if visible {
        send_window(thread, bar, 0x1a0, value, maximum << 16);
        let extent = page.saturating_add(maximum).min(MAX_COUNT);
        send_window(thread, bar, 0x1a6, page.min(extent) | (extent << 16), 0);
        if is_window_enabled(thread, hwnd) == 0 { super::enable_window(thread, bar, 0); }
    }
    bar
}

fn refresh(thread: &mut Thread<'_>, hwnd: u32) {
    let size = dimensions(thread, hwnd);
    let Some((layout, top, left, count, vertical, horizontal)) = with_list(hwnd, |list| {
        let layout = Layout::new(size, list);
        list.left = list.left.min(layout.horizontal_max());
        (layout, list.top, list.left, list.items.len(), list.vertical, list.horizontal)
    }) else { return; };
    let area = layout.items;
    let rows = layout.rows.max(1).min(MAX_COUNT);
    let columns = layout.columns.max(1).min(MAX_COUNT);
    let last_top = count.saturating_sub(rows).max(top);
    let vertical = sync_bar(thread, hwnd, vertical, VERTICAL,
        RectL::new(area.right, area.bottom, area.right + layout.bar_width, area.top),
        top, last_top, rows);
    let horizontal = sync_bar(thread, hwnd, horizontal, HORIZONTAL,
        RectL::new(area.left, area.bottom - layout.bar_height, area.right, area.bottom),
        left, layout.horizontal_max(), columns);
    with_list(hwnd, |list| { list.vertical = vertical; list.horizontal = horizontal; });
    invalidate_rect(thread, hwnd, None, 0);
}

fn scroll(thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize) -> usize {
    let vertical = message == WM_VSCROLL;
    if first as u16 != if vertical { VERTICAL } else { HORIZONTAL } { return 0; }
    let size = dimensions(thread, hwnd);
    let changed = with_list(hwnd, |list| {
        let layout = Layout::new(size, list);
        let (offset, page, max) = if vertical {
            let last = list.items.len().saturating_sub(layout.rows.max(1)).max(list.top);
            (&mut list.top, layout.rows, last)
        } else {
            (&mut list.left, layout.columns, layout.horizontal_max())
        };
        let next = match (second >> 16) as u16 {
            1 => offset.saturating_sub(1),
            2 => offset.saturating_add(1),
            3 => offset.saturating_sub(page.max(1)),
            4 => offset.saturating_add(page.max(1)),
            5 | 6 => usize::from(second as u16),
            _ => return false,
        }.min(max);
        core::mem::replace(offset, next) != next
    }).unwrap_or(false);
    if changed {
        refresh(thread, hwnd);
        notify(thread, hwnd, LN_SCROLL);
    }
    0
}

fn choose(thread: &mut Thread<'_>, hwnd: u32, pointer: Option<usize>, key: u16, character: Option<u8>) {
    let size = dimensions(thread, hwnd);
    let selected = with_list(hwnd, |list| {
        let last = list.items.len().checked_sub(1)?;
        let layout = Layout::new(size, list);
        let index = if let Some(point) = pointer {
            let x = i32::from(point as i16);
            let y = i32::from((point >> 16) as i16);
            let area = layout.items;
            if !(area.left..area.right).contains(&x) || !(area.bottom..area.top).contains(&y) {
                return None;
            }
            list.top + ((area.top - 1 - y) / list.item_height) as usize
        } else {
            match key {
                0x10 => list.cursor,
                0x11 => list.cursor.saturating_sub(layout.rows.max(1)),
                0x12 => list.cursor.saturating_add(layout.rows.max(1)).min(last),
                0x13 => last,
                0x14 => 0,
                0x16 => list.cursor.saturating_sub(1),
                0x18 => list.cursor.saturating_add(1).min(last),
                _ => {
                    let byte = character?;
                    let match_index = list.search(LSS_PREFIX, ((list.cursor + 1) % (last + 1)) as i16, &[byte]);
                    usize::try_from(match_index).ok()?
                }
            }
        };
        if index > last { return None; }
        list.cursor = index;
        let old_top = list.top;
        list.visible_cursor(layout.rows);
        let changed = if list.multiple() {
            if pointer.is_some() || key == 0x10 { list.select(index, !list.items[index].selected) }
            else if character.is_some() { list.select(index, true) }
            else { false }
        } else {
            list.select(index, true)
        };
        Some((changed, list.top != old_top))
    }).flatten();
    if let Some((changed, scrolled)) = selected {
        refresh(thread, hwnd);
        if scrolled { notify(thread, hwnd, LN_SCROLL); }
        if changed { notify(thread, hwnd, LN_SELECT); }
    }
}

fn items_message(
    thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize,
) -> usize {
    let index = first as i16 as usize;
    let item_number = first as i16;
    let high = (first >> 16) as i16;
    let text = || {
        (second != 0).then(|| unsafe { CStr::from_ptr(second as *const core::ffi::c_char) }.to_bytes())
    };
    let default = if matches!(message, LM_INSERTITEM | LM_DELETEITEM | LM_SEARCHSTRING) {
        result(LIT_ERROR)
    } else if matches!(message, LM_QUERYSELECTION | LM_QUERYTOPINDEX) {
        result(LIT_NONE)
    } else {
        0
    };
    let size = if matches!(message, LM_SELECTITEM | LM_SETTOPINDEX) { dimensions(thread, hwnd) } else { (0, 0) };
    let mut selection_changed = false;
    let (answer, redraw) = with_list(hwnd, |list| {
        let count = list.items.len();
        match message {
            LM_QUERYITEMCOUNT => (count, false),
            LM_INSERTITEM => {
                let position = text().map_or(LIT_ERROR, |bytes| list.insert(item_number, bytes));
                (result(position), position >= 0)
            }
            LM_DELETEITEM => {
                let remaining = list.delete(index);
                (result(remaining), remaining >= 0)
            }
            LM_DELETEALL => {
                list.items.clear();
                list.top = 0;
                list.left = 0;
                list.cursor = 0;
                (1, true)
            }
            LM_QUERYITEMHANDLE => (list.items.get(index).map_or(0, |item| item.handle as usize), false),
            LM_SETITEMHANDLE if index < count => {
                list.items[index].handle = second as u32;
                (1, list.style & LS_OWNERDRAW != 0)
            }
            LM_QUERYITEMTEXTLENGTH => (list.items.get(index).map_or(result(LIT_ERROR), |item| item.text.len()), false),
            LM_QUERYITEMTEXT if high > 0 && second != 0 => {
                let text = list.items.get(index).map_or(&[][..], |item| &item.text[..]);
                let length = text.len().min(high as usize - 1);
                unsafe {
                    ptr::copy(text.as_ptr(), second as *mut u8, length);
                    (second as *mut u8).add(length).write(0);
                }
                (length, false)
            }
            LM_SETITEMTEXT if index < count => {
                let mut replacement = Buffer::new();
                if let Some(bytes) = text() {
                    if bytes.len() <= MAX_COUNT && replacement.extend(bytes).is_ok() {
                        list.items[index].text = replacement;
                        return (1, true);
                    }
                }
                (0, false)
            }
            LM_SEARCHSTRING => (result(text().map_or(LIT_ERROR, |bytes| list.search(first as u16, high, bytes))), false),
            LM_QUERYSELECTION => {
                let start = if !list.multiple() || item_number == LIT_FIRST { 0 }
                    else { index.saturating_add(1) };
                let selected = list.items.get(start..).and_then(|items| items.iter().position(|item| item.selected));
                (selected.map_or(result(LIT_NONE), |position| start + position), false)
            }
            LM_SELECTITEM if item_number == LIT_NONE => {
                if !list.multiple() && second as u16 == 0 {
                    if let Some(item) = list.items.iter_mut().find(|item| item.selected) {
                        item.selected = false;
                        selection_changed = true;
                    }
                }
                (1, selection_changed)
            }
            LM_SELECTITEM if index < count => {
                let selected = second as u16 != 0;
                selection_changed = list.select(index, selected);
                if selected {
                    list.cursor = index;
                    list.visible_cursor(Layout::new(size, list).rows);
                }
                (1, true)
            }
            LM_QUERYTOPINDEX => (if count == 0 { result(LIT_NONE) } else { list.top }, false),
            LM_SETTOPINDEX if index <= count => {
                let rows = Layout::new(size, list).rows.max(1);
                list.top = index.min(count.saturating_sub(rows).max(list.top));
                (1, true)
            }
            LM_SETITEMHEIGHT if item_number > 0 => {
                list.item_height = i32::from(item_number);
                (1, true)
            }
            _ => (default, false),
        }
    }).unwrap_or((default, false));
    if redraw { refresh(thread, hwnd); }
    if selection_changed { notify(thread, hwnd, LN_SELECT); }
    answer
}

#[inline(never)]
fn paint(thread: &mut Thread<'_>, hwnd: u32) -> usize {
    let size = dimensions(thread, hwnd);
    let Some((layout, height, left, top, owner_draw, count)) = with_list(hwnd, |list| {
        (Layout::new(size, list), list.item_height, list.left, list.top,
            list.style & LS_OWNERDRAW != 0, list.items.len())
    }) else { return 0; };
    let owner = if owner_draw { query_window(thread, hwnd, QW_OWNER, 0) } else { 0 };
    let id = if owner != 0 { query_window_ushort(thread, hwnd, -1) } else { 0 };
    let enabled = is_window_enabled(thread, hwnd) != 0;

    let draw = |thread: &mut Thread<'_>, ps: &mut dcpu32_gpi::Gpi<'_>| {
        fill_rect(Some(ps), Some(&layout.bounds), WINDOW);
        draw_border(thread, Some(ps), Some(&layout.bounds), 1, 1, WINDOW_FRAME, WINDOW, 0);
        let area = layout.items;
        let rows = ((area.top - area.bottom + height - 1) / height) as usize;
        for (row, index) in (top..count).take(rows).enumerate() {
            let y = area.top - row as i32 * height;
            let rect = RectL::new(area.left, y - height, area.right, y);
            let clipped = Rect::new(rect.left, rect.bottom.max(area.bottom), rect.right, rect.top);
            if clipped.left >= clipped.right || clipped.bottom >= clipped.top { break; }
            let Ok(saved) = ps.save() else { break; };
            if ps.set_clip(clipped).is_ok() {
                let selected = with_list(hwnd, |list| {
                    let item = list.items.get_mut(index)?;
                    let previous = item.painted_selection.replace(item.selected).unwrap_or(item.selected);
                    Some((item.selected, previous, item.handle))
                }).flatten();
                let drawn = if let Some((selected, previous, handle)) = selected.filter(|_| owner != 0 && owner != hwnd) {
                    let mut item = OwnerItem {
                        window: hwnd, presentation_space: ptr::from_mut(ps).cast(),
                        state: u16::from(selected), old_state: u16::from(previous),
                        attributes: 0, old_attributes: 0, rect, id: index as u16, handle,
                    };
                    send_window(thread, owner, WM_DRAWITEM as u16, usize::from(id), ptr::from_mut(&mut item) as usize) != 0
                } else { false };
                let _ = ps.restore(saved);
                if !drawn { paint_item(thread, ps, hwnd, index, left, rect, clipped, enabled); }
            } else {
                let _ = ps.restore(saved);
            }
        }
    };
    if owner_draw {
        let mut slot = Box::write(Box::new_uninit(), dcpu32_gpi::device::CachedWindowPs::default());
        let mut painting = Paint::cached(&mut slot);
        if begin_paint(thread, hwnd, &mut painting, None) == 0 { return 0; }
        draw(thread, painting.presentation_space());
        end_paint(thread, &mut painting);
    } else {
        super::paint_opaque(thread, hwnd, |thread, ps, _| draw(thread, ps));
    }
    0
}

fn paint_item(
    thread: &Thread<'_>, ps: &mut dcpu32_gpi::Gpi<'_>, hwnd: u32, index: usize, left: usize,
    rect: RectL, clip: Rect, enabled: bool,
) {
    let Ok(saved) = ps.save() else { return; };
    if ps.set_clip(clip).is_ok() {
        with_list(hwnd, |list| {
            let Some(item) = list.items.get(index) else { return; };
            let (mut ink, paper) = if item.selected { (WINDOW, WINDOW_TEXT) } else { (WINDOW_TEXT, WINDOW) };
            if !enabled { ink = -24; }
            let text = &item.text[left.min(item.text.len())..];
            fill_rect(Some(ps), Some(&rect), paper);
            let mut text_rect = RectL { left: rect.left + 1, ..rect };
            unsafe {
                draw_text::draw_text(thread, Some(ps), text.len() as i32, text.as_ptr(),
                    Some(&mut text_rect), ink, paper, DT_VCENTER);
            }
            if list.focused && list.cursor == index {
                draw_border(thread, Some(ps), Some(&rect), 1, 1, ink, paper, 0);
            }
        });
    }
    let _ = ps.restore(saved);
}

pub(in crate::pmwin_abi) extern "C" fn procedure(
    thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize,
) -> usize {
    match message {
        WM_CREATE => usize::from(!initialize(thread, hwnd, second)),
        WM_ADJUSTWINDOWPOS => {
            let Some(position) = (unsafe { (first as *mut WindowPos).as_mut() }) else { return 0; };
            if position.flags & SWP_SIZE == 0 { return 0; }
            with_list(hwnd, |list| {
                if list.style & LS_NOADJUSTPOS != 0 || position.height <= 2 { return 0; }
                position.height = 2 + ((position.height - 2) / list.item_height) * list.item_height;
                1
            }).unwrap_or(0)
        }
        WM_PAINT => paint(thread, hwnd),
        WM_SHOW | WM_SIZE | WM_ENABLE => { refresh(thread, hwnd); 0 }
        WM_SETFOCUS => {
            let focused = second as u16 != 0;
            if with_list(hwnd, |list| core::mem::replace(&mut list.focused, focused)) == Some(!focused) {
                invalidate_rect(thread, hwnd, None, 0);
                notify(thread, hwnd, if focused { LN_SETFOCUS } else { LN_KILLFOCUS });
            }
            0
        }
        WM_VSCROLL | WM_HSCROLL => scroll(thread, hwnd, message, first, second),
        WM_MOUSEMOVE => { super::pointer::set_for_window(thread, hwnd, SPTR_ARROW); 0 }
        WM_BUTTON1DOWN | WM_BUTTON1DBLCLK if is_window_enabled(thread, hwnd) != 0 => {
            set_focus(thread, HWND_DESKTOP, hwnd);
            if message == WM_BUTTON1DOWN {
                choose(thread, hwnd, Some(first), 0, None);
            } else if with_list(hwnd, |list| !list.items.is_empty()) == Some(true) {
                notify(thread, hwnd, LN_ENTER);
            }
            0
        }
        WM_CHAR if first & 0x40 == 0 && is_window_enabled(thread, hwnd) != 0 => {
            let key = if first & 2 != 0 { (second >> 16) as u16 } else { 0 };
            let character = (first & 1 != 0).then_some(second as u8).filter(|byte| *byte >= b' ');
            if matches!(key, 8 | 0x1e) {
                if with_list(hwnd, |list| !list.items.is_empty()) == Some(true) { notify(thread, hwnd, LN_ENTER); }
            } else {
                choose(thread, hwnd, None, key, character);
            }
            0
        }
        LM_QUERYITEMCOUNT..=LM_DELETEALL => items_message(thread, hwnd, message, first, second),
        _ => super::def_window_proc(thread, hwnd, message, first, second),
    }
}
