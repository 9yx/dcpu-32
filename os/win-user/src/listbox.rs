use dcpu32_gdi::{BackgroundMode, ColorRef, DcHandle, Gdi, Rop3};

use crate::{
    messages::CONTROL_REPEAT_TIMER,
    scrollbar::{vertical_scrollbar_rect, ScrollBar},
    Class, ClassHandle, Error, Message, Name, Point, Rect, ScrollOrientation, User, WindowHandle,
    MAX_CLASS_NAME_BYTES, MAX_TITLE_BYTES, SB_BOTTOM, SB_LINEDOWN, SB_LINEUP, SB_PAGEDOWN,
    SB_PAGEUP, SB_THUMBPOSITION, SB_THUMBTRACK, SB_TOP, WM_CHAR, WM_KEYDOWN, WM_KILLFOCUS,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_SETFOCUS, WM_SETREDRAW,
    WM_SIZE, WM_TIMER, WM_USER, WM_VSCROLL,
};

pub const LB_DELETESTRING: u32 = WM_USER + 3;
pub const LB_RESETCONTENT: u32 = WM_USER + 5;
pub const LB_SETSEL: u32 = WM_USER + 6;
pub const LB_SETCURSEL: u32 = WM_USER + 7;
pub const LB_GETSEL: u32 = WM_USER + 8;
pub const LB_GETCURSEL: u32 = WM_USER + 9;
pub const LB_GETTEXTLEN: u32 = WM_USER + 11;
pub const LB_GETCOUNT: u32 = WM_USER + 12;
pub const LB_ERR: i32 = -1;
pub const LBN_ERRSPACE: i32 = -2;
pub const LBN_SELCHANGE: i32 = 1;
pub const LBN_DBLCLK: i32 = 2;
pub const MAX_LIST_ITEMS: usize = 32;

pub(crate) const LISTBOX_CLASS: (Name<MAX_CLASS_NAME_BYTES>, Class) = (
    Name::literal(b"LISTBOX"),
    Class {
        procedure: listbox_window_proc,
    },
);

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ListBoxStyle {
    pub notify: bool,
    pub sorted: bool,
    pub multiple: bool,
    pub no_redraw: bool,
    pub vertical_scroll: bool,
}

#[derive(Clone, Copy)]
pub struct ListBoxSpec {
    pub parent: WindowHandle,
    pub rect: Rect,
    pub visible: bool,
    pub id: u32,
    pub style: ListBoxStyle,
}

pub(crate) struct ListBox {
    window: WindowHandle,
    style: ListBoxStyle,
    items: [ListItem; MAX_LIST_ITEMS],
    len: usize,
    cursor: Option<usize>,
    selected: u32,
    first: usize,
    rows: usize,
    row_height: i32,
    drag: Option<SelectionDrag>,
}

#[derive(Clone, Copy)]
struct SelectionDrag {
    anchor: usize,
    row: Option<usize>,
    range: bool,
    select: bool,
    double_click: bool,
    point: Point,
    delay: u32,
}

impl SelectionDrag {
    fn selection(self, old: u32) -> u32 {
        let Some(row) = self.row else {
            return old;
        };
        if !self.range {
            return 1 << row;
        }
        let low = self.anchor.min(row);
        let high = self.anchor.max(row);
        let mask = (u32::MAX << low) & (u32::MAX >> (MAX_LIST_ITEMS - 1 - high));
        if self.select {
            old | mask
        } else {
            old & !mask
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ListItem {
    pub(crate) text: Name<MAX_TITLE_BYTES>,
    pub(crate) directory: bool,
}

impl ListItem {
    pub(crate) const EMPTY: Self = Self {
        text: Name::EMPTY,
        directory: false,
    };
}

impl ListBox {
    fn last_page(&self) -> usize {
        self.len.saturating_sub(self.rows)
    }

    fn cursor_visible(&self) -> bool {
        self.cursor
            .is_some_and(|index| (self.first..self.first + self.rows).contains(&index))
    }

    fn clamp_view(&mut self, reveal_cursor: bool) {
        if reveal_cursor {
            self.reveal_cursor();
        } else {
            self.first = self.first.min(self.last_page());
        }
    }

    fn reveal_cursor(&mut self) {
        self.first = self.first.min(self.last_page());
        if let Some(cursor) = self.cursor {
            self.first = self
                .first
                .min(cursor)
                .max((cursor + 1).saturating_sub(self.rows));
        }
    }

    fn contains(&self, index: u32) -> Result<usize, Error> {
        let index = index as usize;
        if index >= self.len {
            return Err(Error::InvalidParameter);
        }
        Ok(index)
    }

    fn row_at(&self, bounds: Rect, point: Point) -> Option<usize> {
        if !bounds.contains(point) {
            return None;
        }
        let offset = (point.y / self.row_height) as usize;
        let row = self.first + offset;
        (offset < self.rows && row < self.len).then_some(row)
    }
}

impl User {
    #[inline(never)]
    pub fn create_listbox(&mut self, spec: ListBoxSpec) -> Result<WindowHandle, Error> {
        if self.window(spec.parent)?.class.is_none() {
            return Err(Error::InvalidWindow);
        }
        let slot = self
            .lists
            .iter()
            .position(Option::is_none)
            .ok_or(Error::Capacity)?;
        let window = self.insert_window(
            Some(ClassHandle::LISTBOX),
            spec.parent,
            spec.rect,
            Name::EMPTY,
        )?;
        self.window_mut(window)?.control_id = Some(spec.id);
        if spec.style.vertical_scroll {
            self.window_mut(window)?.scrollbar =
                Some(ScrollBar::new(ScrollOrientation::Vertical, 0));
        }
        let rows = (self.get_client_rect(window)?.bottom / 14).max(1) as usize;
        self.lists[slot] = Some(ListBox {
            window,
            style: spec.style,
            items: [ListItem::EMPTY; MAX_LIST_ITEMS],
            len: 0,
            cursor: None,
            selected: 0,
            first: 0,
            rows,
            row_height: 14,
            drag: None,
        });
        if spec.visible {
            self.show_window(window, true)?;
        }
        Ok(window)
    }

    fn listbox(&self, window: WindowHandle) -> Result<&ListBox, Error> {
        self.lists
            .iter()
            .flatten()
            .find(|list| list.window == window)
            .ok_or(Error::InvalidWindow)
    }

    fn listbox_mut(&mut self, window: WindowHandle) -> Result<&mut ListBox, Error> {
        self.lists
            .iter_mut()
            .flatten()
            .find(|list| list.window == window)
            .ok_or(Error::InvalidWindow)
    }

    pub(crate) fn release_listbox(&mut self, window: WindowHandle) {
        if let Some(slot) = self
            .lists
            .iter_mut()
            .find(|slot| slot.as_ref().is_some_and(|list| list.window == window))
        {
            *slot = None;
        }
    }

    pub(crate) fn listbox_capture_lost(&mut self, window: WindowHandle) {
        if let Ok(list) = self.listbox_mut(window) {
            if list.drag.take().is_some() {
                let _ = self.cancel_window_timer(window, CONTROL_REPEAT_TIMER);
                let _ = self.invalidate_listbox(window);
            }
        }
    }

    fn cancel_listbox_drag(&mut self, window: WindowHandle) -> Result<(), Error> {
        if self.listbox(window)?.drag.is_some() {
            self.release_capture();
        }
        Ok(())
    }

    pub(crate) fn listbox_redraw(&self, window: WindowHandle) -> bool {
        self.listbox(window)
            .map_or(true, |list| !list.style.no_redraw)
    }

    /// Typed LB_ADDSTRING. The sorted style uses case-insensitive ANSI ASCII order.
    pub fn add_listbox_string(&mut self, window: WindowHandle, text: &[u8]) -> Result<u32, Error> {
        self.add_listbox_item(
            window,
            ListItem {
                text: Name::new(text)?,
                directory: false,
            },
        )
    }

    pub(crate) fn add_listbox_item(
        &mut self,
        window: WindowHandle,
        item: ListItem,
    ) -> Result<u32, Error> {
        let list = self.listbox(window)?;
        let text = item.text.as_bytes();
        let index = if list.style.sorted {
            list.items[..list.len]
                .iter()
                .position(|item| {
                    item.text
                        .as_bytes()
                        .iter()
                        .map(u8::to_ascii_lowercase)
                        .cmp(text.iter().map(u8::to_ascii_lowercase))
                        .is_gt()
                })
                .unwrap_or(list.len)
        } else {
            list.len
        };
        self.insert_listbox_item(window, Some(index as u32), item)
    }

    /// Typed LB_INSERTSTRING. A missing index appends, regardless of sort style.
    pub fn insert_listbox_string(
        &mut self,
        window: WindowHandle,
        index: Option<u32>,
        text: &[u8],
    ) -> Result<u32, Error> {
        self.insert_listbox_item(
            window,
            index,
            ListItem {
                text: Name::new(text)?,
                directory: false,
            },
        )
    }

    fn insert_listbox_item(
        &mut self,
        window: WindowHandle,
        index: Option<u32>,
        item: ListItem,
    ) -> Result<u32, Error> {
        let list = self.listbox(window)?;
        let index = index.map_or(list.len, |i| i as usize);
        if index > list.len {
            return Err(Error::InvalidParameter);
        }
        if list.len == MAX_LIST_ITEMS {
            if list.style.notify {
                self.notify_control(window, LBN_ERRSPACE);
            }
            return Err(Error::Capacity);
        }
        self.cancel_listbox_drag(window)?;
        let list = self.listbox_mut(window)?;
        let reveal = list.cursor_visible();
        list.items.copy_within(index..list.len, index + 1);
        list.items[index] = item;
        let lower = (1u32 << index) - 1;
        list.selected = (list.selected & lower) | ((list.selected & !lower) << 1);
        list.cursor = list
            .cursor
            .map(|cursor| cursor + usize::from(cursor >= index));
        list.len += 1;
        list.clamp_view(reveal);
        self.invalidate_listbox(window)?;
        Ok(index as u32)
    }

    pub fn delete_listbox_string(
        &mut self,
        window: WindowHandle,
        index: u32,
    ) -> Result<u32, Error> {
        let index = self.listbox(window)?.contains(index)?;
        self.cancel_listbox_drag(window)?;
        let list = self.listbox_mut(window)?;
        let reveal = list.cursor_visible();
        list.items.copy_within(index + 1..list.len, index);
        list.len -= 1;
        let bit = 1u32 << index;
        let lower = bit - 1;
        list.selected = (list.selected & lower) | ((list.selected & !(lower | bit)) >> 1);
        list.cursor = list
            .cursor
            .and_then(|cursor| (cursor != index).then(|| cursor - usize::from(cursor > index)));
        list.clamp_view(reveal);
        let count = list.len as u32;
        self.invalidate_listbox(window)?;
        Ok(count)
    }

    pub fn get_listbox_text(
        &self,
        window: WindowHandle,
        index: u32,
        output: &mut [u8],
    ) -> Result<u32, Error> {
        let list = self.listbox(window)?;
        let index = list.contains(index)?;
        Ok(crate::resources::copy_c_string(
            list.items[index].text.as_bytes(),
            output,
        ))
    }

    /// Typed LB_SELECTSTRING. Search after start, wrapping through the list.
    pub fn select_listbox_string(
        &mut self,
        window: WindowHandle,
        start: Option<u32>,
        prefix: &[u8],
    ) -> Result<Option<u32>, Error> {
        let list = self.listbox(window)?;
        if list.style.multiple {
            return Err(Error::InvalidParameter);
        }
        let start = start
            .map(|index| list.contains(index))
            .transpose()?
            .map_or(0, |index| index + 1);
        let index = (start..list.len).chain(0..start).find(|&index| {
            list.items[index]
                .text
                .as_bytes()
                .get(..prefix.len())
                .is_some_and(|lead| lead.eq_ignore_ascii_case(prefix))
        });
        if let Some(index) = index {
            self.select_listbox_row(window, Some(index), false)?;
        }
        Ok(index.map(|index| index as u32))
    }

    fn invalidate_listbox(&mut self, window: WindowHandle) -> Result<(), Error> {
        self.sync_listbox_scrollbar(window)?;
        if self.listbox_redraw(window) {
            self.invalidate_rect(window, None, true)?;
        }
        Ok(())
    }

    fn sync_listbox_scrollbar(&mut self, window: WindowHandle) -> Result<(), Error> {
        let list = self.listbox(window)?;
        if list.style.vertical_scroll {
            let first = list.first as i32;
            let max = list.last_page() as i32;
            if self.get_scroll_range(window)? != (0, max) {
                self.set_scroll_range(window, 0, max, false)?;
            }
            self.set_scroll_pos(window, first, false)?;
        }
        Ok(())
    }

    fn listbox_content_rect(&self, window: WindowHandle, mut bounds: Rect) -> Result<Rect, Error> {
        if self
            .window(window)?
            .scrollbar
            .is_some_and(ScrollBar::is_active)
        {
            bounds.right = vertical_scrollbar_rect(bounds).left;
        }
        Ok(bounds)
    }

    pub(crate) fn listbox_len(&self, window: WindowHandle) -> Result<usize, Error> {
        Ok(self.listbox(window)?.len)
    }

    pub(crate) fn current_listbox_item(
        &self,
        window: WindowHandle,
    ) -> Result<Option<ListItem>, Error> {
        let list = self.listbox(window)?;
        Ok(list
            .cursor
            .filter(|_| !list.style.multiple)
            .map(|index| list.items[index]))
    }

    pub(crate) fn reset_listbox(&mut self, window: WindowHandle) -> Result<(), Error> {
        self.cancel_listbox_drag(window)?;
        let list = self.listbox_mut(window)?;
        list.len = 0;
        list.cursor = None;
        list.selected = 0;
        list.first = 0;
        self.invalidate_listbox(window)
    }

    fn select_listbox_row(
        &mut self,
        window: WindowHandle,
        index: Option<usize>,
        user_input: bool,
    ) -> Result<(), Error> {
        let list = self.listbox_mut(window)?;
        let old = list.selected;
        list.cursor = index;
        if !list.style.multiple {
            list.selected = index.map_or(0, |index| 1u32 << index);
        }
        let notify = user_input && list.style.notify && old != list.selected;
        list.reveal_cursor();
        self.invalidate_listbox(window)?;
        if notify {
            self.notify_control(window, LBN_SELCHANGE);
        }
        Ok(())
    }

    fn toggle_listbox_row(&mut self, window: WindowHandle, index: usize) -> Result<(), Error> {
        let list = self.listbox_mut(window)?;
        if !list.style.multiple {
            return self.select_listbox_row(window, Some(index), true);
        }
        list.cursor = Some(index);
        list.selected ^= 1u32 << index;
        list.reveal_cursor();
        let notify = list.style.notify;
        self.invalidate_listbox(window)?;
        if notify {
            self.notify_control(window, LBN_SELCHANGE);
        }
        Ok(())
    }

    fn start_listbox_drag(&mut self, window: WindowHandle, message: Message) -> Result<(), Error> {
        self.set_focus(Some(window))?;
        if self.get_focus() != Some(window)
            || !self.is_window_enabled(window)
            || !self.is_window_visible(window)
        {
            return Ok(());
        }
        let bounds = self.listbox_content_rect(window, self.get_client_rect(window)?)?;
        let list = self.listbox(window)?;
        if list.drag.is_some() {
            return Ok(());
        }
        if let Some(row) = list.row_at(bounds, message.client_point) {
            let range = list.style.multiple && message.modifiers.shift;
            let drag = SelectionDrag {
                anchor: row,
                row: Some(row),
                range,
                select: !range || list.selected & (1 << row) == 0,
                double_click: message.id == WM_LBUTTONDBLCLK,
                point: message.client_point,
                delay: 0,
            };
            self.set_capture(window)?;
            self.listbox_mut(window)?.drag = Some(drag);
            self.invalidate_listbox(window)?;
        }
        Ok(())
    }

    fn track_listbox_drag(
        &mut self,
        window: WindowHandle,
        point: Point,
        tick: bool,
    ) -> Result<(), Error> {
        let bounds = self.listbox_content_rect(window, self.get_client_rect(window)?)?;
        let list = self.listbox_mut(window)?;
        let Some(mut drag) = list.drag else {
            return Ok(());
        };
        let old_delay = drag.delay;
        let old_row = drag.row;
        let old_first = list.first;
        drag.point = point;
        drag.delay = 0;
        if !(bounds.left..bounds.right).contains(&point.x) {
            drag.row = None;
        } else if (bounds.top..bounds.bottom).contains(&point.y) {
            drag.row = list.row_at(bounds, point);
        } else {
            let above = point.y < bounds.top;
            if tick {
                list.first = if above {
                    list.first.saturating_sub(1)
                } else {
                    (list.first + 1).min(list.last_page())
                };
            }
            let can_scroll = if above {
                list.first != 0
            } else {
                list.first < list.last_page()
            };
            if tick || !can_scroll {
                let row = if above {
                    list.first
                } else {
                    (list.first + list.rows).min(list.len) - 1
                };
                drag.row = Some(row);
            }
            if can_scroll {
                let distance = if above {
                    bounds.top.abs_diff(point.y)
                } else {
                    point.y.abs_diff(bounds.bottom) + 1
                };
                drag.delay = 400u32.saturating_sub(distance.saturating_mul(16)).max(1);
            }
        }
        list.drag = Some(drag);
        let repaint = old_row != drag.row || old_first != list.first;
        if drag.delay != old_delay {
            if drag.delay == 0 {
                self.cancel_window_timer(window, CONTROL_REPEAT_TIMER)?;
            } else {
                let _ = self.arm_window_timer(window, CONTROL_REPEAT_TIMER, drag.delay);
            }
        }
        if repaint {
            self.invalidate_listbox(window)?;
        }
        Ok(())
    }

    fn finish_listbox_drag(&mut self, window: WindowHandle, point: Point) -> Result<(), Error> {
        self.track_listbox_drag(window, point, false)?;
        let list = self.listbox(window)?;
        let drag = list.drag.ok_or(Error::InvalidParameter)?;
        let notify = list.style.notify;
        self.release_capture();
        if let Some(row) = drag.row {
            let list = self.listbox_mut(window)?;
            list.selected = drag.selection(list.selected);
            list.cursor = Some(row);
            list.reveal_cursor();
            self.invalidate_listbox(window)?;
            if notify {
                self.notify_control(window, LBN_SELCHANGE);
                if drag.double_click {
                    self.notify_control(window, LBN_DBLCLK);
                }
            }
        }
        Ok(())
    }

    fn dispatch_listbox(
        &mut self,
        window: WindowHandle,
        message: Message,
    ) -> Result<Option<i32>, Error> {
        if self.dispatch_embedded_scrollbar(window, message)? {
            return Ok(Some(0));
        }
        let list = self.listbox(window)?;
        let index = message.wparam;
        match message.id {
            crate::WM_GETDLGCODE => return Ok(Some(crate::DLG_WANTARROWS)),
            LB_GETCOUNT => return Ok(Some(list.len as i32)),
            LB_GETTEXTLEN => return Ok(Some(list.items[list.contains(index)?].text.len as i32)),
            LB_GETCURSEL => {
                return Ok(Some(if list.style.multiple {
                    LB_ERR
                } else {
                    list.cursor.map_or(LB_ERR, |index| index as i32)
                }));
            }
            LB_GETSEL => {
                return Ok(Some(i32::from(
                    list.selected & (1u32 << list.contains(index)?) != 0,
                )))
            }
            LB_SETCURSEL if !list.style.multiple => {
                let index = (index != u32::MAX)
                    .then(|| list.contains(index))
                    .transpose()?;
                self.select_listbox_row(window, index, false)?;
                return Ok(Some(index.map_or(LB_ERR, |index| index as i32)));
            }
            LB_SETSEL if list.style.multiple => {
                let bits = match message.lparam {
                    -1 if list.len == MAX_LIST_ITEMS => u32::MAX,
                    -1 => (1u32 << list.len) - 1,
                    index => 1u32 << list.contains(index as u32)?,
                };
                let list = self.listbox_mut(window)?;
                if message.wparam == 0 {
                    list.selected &= !bits;
                } else {
                    list.selected |= bits;
                }
                self.invalidate_listbox(window)?;
            }
            LB_SETCURSEL | LB_SETSEL => return Ok(Some(LB_ERR)),
            LB_DELETESTRING => return Ok(Some(self.delete_listbox_string(window, index)? as i32)),
            LB_RESETCONTENT => self.reset_listbox(window)?,
            WM_SETREDRAW => {
                self.listbox_mut(window)?.style.no_redraw = message.wparam == 0;
                self.invalidate_listbox(window)?;
            }
            WM_SETFOCUS | WM_KILLFOCUS => self.invalidate_listbox(window)?,
            WM_SIZE => {
                let height = self.get_client_rect(window)?.bottom;
                self.update_listbox_rows(window, height, list.row_height)?;
            }
            WM_VSCROLL if message.source_window.is_none() && self.is_window_enabled(window) => {
                let max = list.last_page();
                let next = match message.wparam {
                    SB_LINEUP => list.first.saturating_sub(1),
                    SB_LINEDOWN => list.first + 1,
                    SB_PAGEUP => list.first.saturating_sub(list.rows),
                    SB_PAGEDOWN => list.first + list.rows,
                    SB_TOP => 0,
                    SB_BOTTOM => max,
                    SB_THUMBTRACK | SB_THUMBPOSITION => message.lparam.max(0) as usize,
                    _ => return Ok(Some(0)),
                };
                let first = next.min(max);
                if first != list.first {
                    self.listbox_mut(window)?.first = first;
                    self.invalidate_listbox(window)?;
                }
            }
            WM_KEYDOWN if list.len != 0 && self.is_window_enabled(window) => {
                let cursor = list.cursor.unwrap_or(0);
                let last = list.len - 1;
                let next = match message.wparam {
                    0x23 => last,
                    0x24 => 0,
                    0x25 | 0x26 => cursor.saturating_sub(1),
                    0x27 | 0x28 => list.cursor.map_or(0, |index| (index + 1).min(last)),
                    0x21 => cursor.saturating_sub(list.rows),
                    0x22 => (cursor + list.rows).min(last),
                    0x20 => {
                        self.toggle_listbox_row(window, cursor)?;
                        return Ok(Some(0));
                    }
                    _ => return Ok(None),
                };
                self.select_listbox_row(window, Some(next), true)?;
            }
            WM_CHAR
                if (0x21..=0xff).contains(&message.wparam) && self.is_window_enabled(window) =>
            {
                if !list.style.multiple {
                    let old = list.cursor;
                    let notify = list.style.notify;
                    let selected = self.select_listbox_string(
                        window,
                        old.map(|index| index as u32),
                        &[message.wparam as u8],
                    )?;
                    if notify && selected.is_some() && selected != old.map(|index| index as u32) {
                        self.notify_control(window, LBN_SELCHANGE);
                    }
                }
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK if self.is_window_enabled(window) => {
                self.start_listbox_drag(window, message)?;
            }
            WM_MOUSEMOVE if list.drag.is_some() => {
                self.track_listbox_drag(window, message.client_point, false)?;
            }
            WM_TIMER if message.wparam == CONTROL_REPEAT_TIMER => {
                if let Some(drag) = list.drag.filter(|drag| drag.delay != 0) {
                    self.track_listbox_drag(window, drag.point, true)?;
                }
            }
            WM_LBUTTONUP if list.drag.is_some() => {
                self.finish_listbox_drag(window, message.client_point)?
            }
            _ => return Ok(None),
        }
        Ok(Some(0))
    }

    pub(crate) fn prepare_listbox_paint(
        &mut self,
        window: WindowHandle,
        gdi: &Gdi<'_>,
        dc: DcHandle,
        bounds: Rect,
    ) -> Result<(), Error> {
        let row_height = gdi.text_metrics(dc)?.height.clamp(1, i32::MAX as u32) as i32;
        self.update_listbox_rows(window, bounds.bottom, row_height)
    }

    fn update_listbox_rows(
        &mut self,
        window: WindowHandle,
        height: i32,
        row_height: i32,
    ) -> Result<(), Error> {
        let list = self.listbox_mut(window)?;
        let reveal = list.cursor_visible();
        list.row_height = row_height;
        list.rows = (height / row_height).max(1) as usize;
        list.clamp_view(reveal);
        self.sync_listbox_scrollbar(window)
    }

    pub(crate) fn render_listbox(
        &self,
        window: WindowHandle,
        bounds: Rect,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
    ) -> Result<(), dcpu32_gdi::Error> {
        let list = self.listbox(window).unwrap();
        let scrollbar = self
            .window(window)
            .unwrap()
            .scrollbar
            .filter(|bar| bar.is_active());
        let strip = scrollbar.map(|_| vertical_scrollbar_rect(bounds));
        let mut bounds = bounds;
        if let Some(strip) = strip {
            bounds.right = strip.left;
        }
        gdi.pat_blt(dc, bounds, Rop3::WHITENESS)?;
        gdi.set_background_mode(dc, BackgroundMode::Transparent)?;
        let selection = list
            .drag
            .map_or(list.selected, |drag| drag.selection(list.selected));
        let cursor = list.drag.map_or(list.cursor, |drag| drag.row);
        for index in list.first..list.len.min(list.first + list.rows) {
            let y = (index - list.first) as i32 * list.row_height;
            let selected = selection & (1u32 << index) != 0;
            if selected {
                gdi.pat_blt(
                    dc,
                    Rect::new(0, y, bounds.right, y.saturating_add(list.row_height)),
                    Rop3::BLACKNESS,
                )?;
            }
            gdi.set_text_color(
                dc,
                if selected {
                    ColorRef::WHITE
                } else {
                    ColorRef::BLACK
                },
            )?;
            gdi.text_out(dc, Point::new(2, y), list.items[index].text.as_bytes())?;
            if self.get_focus() == Some(window) && cursor == Some(index) {
                gdi.pat_blt(
                    dc,
                    Rect::new(
                        bounds.right - 1,
                        y,
                        bounds.right,
                        y.saturating_add(list.row_height),
                    ),
                    if selected {
                        Rop3::WHITENESS
                    } else {
                        Rop3::BLACKNESS
                    },
                )?;
            }
        }
        if let Some((bar, strip)) = scrollbar.zip(strip) {
            gdi.offset_viewport_origin(dc, Point::new(strip.left, strip.top))?;
            bar.render(
                Rect::new(0, 0, strip.right - strip.left, strip.bottom - strip.top),
                false,
                gdi,
                dc,
            )?;
        }
        Ok(())
    }
}

fn listbox_window_proc(user: &mut User, message: Message) -> i32 {
    let Some(window) = message.window else {
        return LB_ERR;
    };
    match user.dispatch_listbox(window, message) {
        Ok(Some(result)) => result,
        Ok(None) => user.def_window_proc(message),
        Err(_) => LB_ERR,
    }
}
