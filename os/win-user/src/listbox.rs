use dcpu32_gdi::{BackgroundMode, DcHandle, FontHandle, Gdi, Object, Rop3};

use crate::{
    scrollbar::{vertical_scrollbar_rect, ScrollBar},
    Class, ClassHandle, Error, Message, Name, Point, Rect, ScrollOrientation, User, WindowHandle,
    MAX_CLASS_NAME_BYTES, MAX_TITLE_BYTES, SB_BOTTOM, SB_LINEDOWN, SB_LINEUP, SB_PAGEDOWN,
    SB_PAGEUP, SB_THUMBPOSITION, SB_THUMBTRACK, SB_TOP, WM_CHAR, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS,
    WM_ENABLE, WM_ERASEBKGND, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_SETFOCUS, WM_SETREDRAW,
    WM_SIZE, WM_SYSTIMER, WM_USER, WM_VSCROLL,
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
const LISTBOX_REPEAT_TIMER: u32 = 1;

pub(crate) const LISTBOX_CLASS: (Name<MAX_CLASS_NAME_BYTES>, Class) = (
    Name::literal(b"LISTBOX"),
    Class {
        procedure: |user, message| user.dispatch_builtin_class(ClassHandle::LISTBOX, listbox_window_proc, message),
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

impl ListBoxStyle {
    pub(crate) fn from_bits(bits: u32) -> Self {
        Self {
            notify: bits & 1 != 0,
            sorted: bits & 2 != 0,
            no_redraw: bits & 4 != 0,
            multiple: bits & 8 != 0,
            vertical_scroll: bits & crate::WS_VSCROLL != 0,
        }
    }

    fn bits(self) -> u32 {
        u32::from(self.notify) | (u32::from(self.sorted) << 1)
            | (u32::from(self.no_redraw) << 2) | (u32::from(self.multiple) << 3)
            | if self.vertical_scroll { crate::WS_VSCROLL } else { 0 }
    }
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
    keyboard: Option<KeyboardSelection>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ListBoxAppearance {
    first: usize,
    selected: u32,
    cursor: Option<usize>,
}

#[derive(Clone, Copy)]
enum KeyboardSelection {
    Row,
    Range { anchor: usize, select: bool },
}

impl KeyboardSelection {
    fn selection(self, old: u32, row: usize) -> u32 {
        match self {
            Self::Row => 1u32 << row,
            Self::Range { anchor, select } => listbox_range_selection(old, anchor, row, select),
        }
    }
}

#[derive(Clone, Copy)]
struct SelectionDrag {
    anchor: usize,
    row: Option<usize>,
    range: bool,
    select: bool,
    toggled: u32,
    double_click: bool,
    point: Point,
}

impl SelectionDrag {
    fn preview_selection(self, old: u32) -> u32 {
        self.tracked_selection(old) ^ self.toggled
    }

    fn stored_selection(self, old: u32) -> u32 {
        (if self.range { old } else { 0 }) ^ self.toggled
    }

    fn commit_selection(self, old: u32) -> u32 {
        if self.range {
            self.tracked_selection(self.stored_selection(old))
        } else {
            self.toggled | self.tracked_selection(old)
        }
    }

    fn tracked_selection(self, old: u32) -> u32 {
        if !self.range {
            return self.row.map_or(0, |row| 1 << row);
        }
        // A missing endpoint is OEM index -1. Only commit valid rows in that range.
        listbox_range_selection(old, self.anchor, self.row.unwrap_or(0), self.select)
    }
}

fn listbox_range_selection(old: u32, first: usize, last: usize, select: bool) -> u32 {
    let low = first.min(last);
    let high = first.max(last);
    let mask = (u32::MAX << low) & (u32::MAX >> (MAX_LIST_ITEMS - 1 - high));
    if select { old | mask } else { old & !mask }
}

fn listbox_insert_before(text: &[u8], current: &[u8]) -> bool {
    // OEM KERNEL.79 returns the original byte for the sign-extended high bytes.
    // The comparator accepts the candidate's NUL before ordering signed bytes.
    let text = text.iter().copied().chain([0]).map(|byte| byte.to_ascii_uppercase());
    let current = current.iter().copied().chain([0]).map(|byte| byte.to_ascii_uppercase());
    text.zip(current)
        .find(|(left, right)| left != right)
        .is_none_or(|(left, right)| left == 0 || (left as i8) < (right as i8))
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
    fn single_selection(&self) -> Option<usize> {
        (!self.style.multiple && self.selected != 0).then(|| self.selected.trailing_zeros() as usize)
    }

    fn reported_selection(&self) -> u32 {
        if let Some(drag) = self.drag.filter(|_| self.style.multiple) {
            return drag.stored_selection(self.selected);
        }
        match (self.style.multiple, self.keyboard) {
            (true, Some(KeyboardSelection::Row)) => 0,
            (true, Some(KeyboardSelection::Range { anchor, .. })) => self.selected ^ (1u32 << anchor),
            _ => self.selected,
        }
    }

    fn appearance(&self) -> ListBoxAppearance {
        let selected = match (self.drag, self.keyboard.zip(self.cursor)) {
            (Some(drag), _) => drag.preview_selection(self.selected),
            (None, Some((keyboard, row))) => keyboard.selection(self.selected, row),
            (None, None) => self.selected,
        };
        ListBoxAppearance {
            first: self.first,
            selected,
            cursor: self.drag.map_or(self.cursor, |drag| drag.row),
        }
    }

    fn find_prefix(&self, start: usize, prefix: &[u8], wrap: bool) -> Option<usize> {
        let restart = if wrap { start.min(self.len) } else { 0 };
        (start..self.len).chain(0..restart).find(|&index| {
            self.items[index].text.as_bytes().get(..prefix.len()).is_some_and(|lead| {
                lead.eq_ignore_ascii_case(prefix)
            })
        })
    }

    fn last_page(&self) -> usize {
        self.len.saturating_sub(self.rows)
    }

    fn thumb_percent(&self, span: usize) -> i32 {
        (100 * self.first).checked_div(span).unwrap_or(0) as i32
    }

    fn cursor_visible(&self) -> bool {
        self.cursor
            .is_some_and(|index| index < self.len && (self.first..self.first + self.rows).contains(&index))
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
        if let Some(cursor) = self.cursor.filter(|&index| index < self.len) {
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
        (row < self.len).then_some(row)
    }

    fn visible_end(&self, bounds: Rect) -> usize {
        let height = bounds.bottom.saturating_sub(bounds.top).max(0) as u32;
        (self.first + height.div_ceil(self.row_height as u32) as usize).min(self.len)
    }
}

impl User {
    #[inline(never)]
    pub fn create_listbox(&mut self, spec: ListBoxSpec) -> Result<WindowHandle, Error> {
        let window = self.insert_listbox(spec, false)?;
        self.finish_control_creation(window, b"", spec.visible, &[])
    }

    pub(crate) fn insert_listbox(&mut self, spec: ListBoxSpec, border: bool) -> Result<WindowHandle, Error> {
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
        let default_procedure = self.builtin_class_procedure_override(ClassHandle::LISTBOX).is_none();
        let node = self.window_mut(window)?;
        node.control_id = Some(spec.id);
        node.procedure_on_display = default_procedure.then_some(listbox_window_proc_on_display);
        if border {
            node.frame_style |= crate::WS_BORDER;
        }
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
            keyboard: None,
        });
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
                let _ = self.kill_system_timer(Some(window), LISTBOX_REPEAT_TIMER);
                let _ = self.invalidate_listbox(window);
            }
        }
    }

    fn cancel_listbox_preview(&mut self, window: WindowHandle) -> Result<(), Error> {
        let list = self.listbox_mut(window)?;
        let keyboard = list.keyboard.take().is_some();
        if list.drag.is_some() {
            self.release_capture();
        }
        if keyboard {
            self.invalidate_listbox(window)?;
        }
        Ok(())
    }

    pub(crate) fn listbox_style_bits(&self, window: WindowHandle) -> Result<u32, Error> {
        Ok(self.listbox(window)?.style.bits())
    }

    pub(crate) fn change_listbox_style(&mut self, window: WindowHandle, bits: u32) -> Result<(), Error> {
        let style = ListBoxStyle::from_bits(bits);
        let old = self.listbox(window)?.style;
        if old.multiple != style.multiple {
            self.cancel_listbox_preview(window)?;
            let list = self.listbox_mut(window)?;
            if style.multiple {
                if list.single_selection().is_some_and(|index| index >= list.len) {
                    list.selected = 0;
                }
            } else {
                list.cursor = list.cursor.filter(|&row| list.selected & (1 << row) != 0)
                    .or_else(|| (list.selected != 0).then(|| list.selected.trailing_zeros() as usize));
                list.selected = list.cursor.map_or(0, |row| 1 << row);
                list.reveal_cursor();
            }
        }
        if old.vertical_scroll != style.vertical_scroll {
            if !style.vertical_scroll && self.get_capture() == Some(window) {
                self.release_capture();
            }
            self.window_mut(window)?.scrollbar = style.vertical_scroll
                .then(|| ScrollBar::new(ScrollOrientation::Vertical, 0));
        }
        self.listbox_mut(window)?.style = style;
        self.invalidate_listbox(window)
    }

    pub(crate) fn listbox_redraw(&self, window: WindowHandle) -> bool {
        self.listbox(window)
            .map_or(true, |list| !list.style.no_redraw)
    }

    /// Typed LB_ADDSTRING. The sorted style uses the OEM ANSI insertion order.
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
        self.add_listbox_item_with_display(window, item, None)
    }

    pub fn add_listbox_string_on_display(
        &mut self, window: WindowHandle, text: &[u8], gdi: &mut Gdi<'_>, dc: DcHandle,
    ) -> Result<u32, Error> {
        self.add_listbox_item_with_display(
            window, ListItem { text: Name::new(text)?, directory: false }, Some((gdi, dc)),
        )
    }

    fn add_listbox_item_with_display(
        &mut self, window: WindowHandle, item: ListItem, display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<u32, Error> {
        self.add_listbox_item_inner(window, item, display, false)
    }

    pub(crate) fn add_listbox_directory_item(&mut self, window: WindowHandle, item: ListItem) -> Result<u32, Error> {
        self.add_listbox_item_inner(window, item, None, true)
    }

    pub(crate) fn set_listbox_directory_redraw(
        &mut self, window: WindowHandle, redraw: bool, display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        let list = self.listbox_mut(window)?;
        list.style.no_redraw = !redraw;
        if redraw {
            let first = list.first;
            self.invalidate_listbox_items(window, 0, first)?;
            if let Some((gdi, dc)) = display {
                if self.is_window_content_displayed(window) {
                    self.refresh_listbox_client_on_display(window, gdi, dc)?;
                    self.display_redraw = true;
                }
            }
        }
        Ok(())
    }

    fn add_listbox_item_inner(
        &mut self, window: WindowHandle, item: ListItem, display: Option<(&mut Gdi<'_>, DcHandle)>,
        directory_batch: bool,
    ) -> Result<u32, Error> {
        let list = self.listbox(window)?;
        let text = item.text.as_bytes();
        let index = if list.style.sorted {
            list.items[..list.len]
                .iter()
                .position(|item| listbox_insert_before(text, item.text.as_bytes()))
                .unwrap_or(list.len)
        } else {
            list.len
        };
        self.insert_listbox_item(window, Some(index as u32), item, display, directory_batch)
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
            None,
            false,
        )
    }

    pub fn insert_listbox_string_on_display(
        &mut self, window: WindowHandle, index: Option<u32>, text: &[u8], gdi: &mut Gdi<'_>, dc: DcHandle,
    ) -> Result<u32, Error> {
        self.insert_listbox_item(
            window, index, ListItem { text: Name::new(text)?, directory: false }, Some((gdi, dc)), false,
        )
    }

    fn insert_listbox_item(
        &mut self,
        window: WindowHandle,
        index: Option<u32>,
        item: ListItem,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
        directory_batch: bool,
    ) -> Result<u32, Error> {
        let list = self.listbox(window)?;
        let index = index.map_or(list.len, |i| i as usize);
        if index > list.len {
            return Err(Error::InvalidParameter);
        }
        if list.len == MAX_LIST_ITEMS {
            if list.style.notify && !directory_batch {
                self.notify_control(window, LBN_ERRSPACE);
            }
            return Err(Error::Capacity);
        }
        self.cancel_listbox_preview(window)?;
        let list = self.listbox_mut(window)?;
        let previous = list.appearance();
        list.items.copy_within(index..list.len, index + 1);
        list.items[index] = item;
        if list.style.multiple {
            let lower = (1u32 << index) - 1;
            list.selected = (list.selected & lower) | ((list.selected & !lower) << 1);
        }
        list.len += 1;
        if !directory_batch {
            self.finish_listbox_items_change(window, index, 1, previous, display)?;
        }
        Ok(index as u32)
    }

    pub fn delete_listbox_string(
        &mut self,
        window: WindowHandle,
        index: u32,
    ) -> Result<u32, Error> {
        self.delete_listbox_string_with_display(window, index, None)
    }

    fn delete_listbox_string_with_display(
        &mut self, window: WindowHandle, index: u32, display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<u32, Error> {
        let index = self.listbox(window)?.contains(index)?;
        self.cancel_listbox_preview(window)?;
        let list = self.listbox_mut(window)?;
        let previous = list.appearance();
        list.items.copy_within(index + 1..list.len, index);
        list.len -= 1;
        if list.style.multiple {
            let bit = 1u32 << index;
            let lower = bit - 1;
            list.selected = (list.selected & lower) | ((list.selected & !(lower | bit)) >> 1);
        }
        let count = list.len as u32;
        self.finish_listbox_items_change(window, index, 1, previous, display)?;
        Ok(count)
    }

    fn finish_listbox_items_change(
        &mut self, window: WindowHandle, mut index: usize, selection: usize, previous: ListBoxAppearance,
        mut display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        let list = self.listbox_mut(window)?;
        list.first = list.first.min(list.last_page());
        let repaint = !list.style.no_redraw && index <= previous.first + list.rows + 1;
        let refresh = repaint && !list.style.multiple && selection < list.len;
        if repaint {
            if let Some((gdi, dc)) = display.as_mut() {
                self.invalidate_rect(window, None, true)?;
                if self.refresh_listbox_client_on_display(window, gdi, *dc).is_ok() {
                    self.display_redraw = true;
                }
                if !self.is_window(window) {
                    return Ok(());
                }
                self.refresh_listbox_thumb_on_display(window, gdi, *dc)?;
            }
        }

        let clean = self.get_update_rect(window)?.is_none();
        let list = self.listbox_mut(window)?;
        let before_selection = list.appearance();
        if refresh && !list.style.multiple && selection < list.len {
            let selected = 1u32 << selection;
            let changed = list.selected ^ selected;
            if changed != 0 {
                index = index.min(changed.trailing_zeros() as usize);
            }
            list.selected = selected;
            list.cursor = Some(selection);
            list.reveal_cursor();
        }
        if previous.cursor != list.cursor {
            index = index.min(previous.cursor.unwrap_or(index)).min(list.cursor.unwrap_or(index));
        }
        let selection_changed = before_selection != list.appearance();
        if let Some((gdi, dc)) = display {
            if repaint && clean {
                if selection_changed {
                    return self.show_listbox_refresh_selection(window, before_selection, gdi, dc);
                }
                return Ok(());
            }
            self.invalidate_listbox_items(window, index, previous.first)?;
            self.update_listbox_on_display(window, gdi, dc);
            return Ok(());
        }
        self.invalidate_listbox_items(window, index, previous.first)
    }

    #[inline(never)]
    fn refresh_listbox_client_on_display(
        &mut self, window: WindowHandle, gdi: &mut Gdi<'_>, display: DcHandle,
    ) -> Result<(), Error> {
        if !self.listbox_redraw(window) || !self.is_window_content_displayed(window) {
            return Ok(());
        }
        if self.window(window)?.non_client_painting {
            return Err(dcpu32_gdi::Error::InUse.into());
        }
        let client = match self.get_dc(Some(window), gdi, display) {
            Ok(client) => client,
            // A bitmap DC supplied by the caller has no device display views.
            Err(Error::Graphics(dcpu32_gdi::Error::InvalidParameter)) => {
                return self.paint_listbox_client(window, gdi, display, true);
            }
            Err(error) => return Err(error),
        };
        let drawn = self.with_caret_hidden_on_display(window, gdi, display, |user, gdi, display| {
            if let Some(font) = gdi.selected_font_handle(display)? {
                gdi.select_font(client, font)?;
            }
            let bounds = user.get_client_rect(window)?;
            user.prepare_listbox_paint(window, gdi, client, bounds, true)?;
            if user.render_listbox(window, bounds, gdi, client)? {
                user.validate_rect(window, None)?;
            }
            Ok(())
        });
        let released = self.release_dc(Some(window), client, gdi);
        drawn.and(released.map(|_| ()))
    }

    #[inline(never)]
    fn refresh_listbox_thumb_on_display(
        &mut self, window: WindowHandle, gdi: &mut Gdi<'_>, dc: DcHandle,
    ) -> Result<(), Error> {
        let list = self.listbox(window)?;
        let thumb = list.thumb_percent(list.len.saturating_sub(1));
        if !self.sync_listbox_scrollbar(window, Some(thumb))? || self.get_update_rect(window)?.is_some() {
            return Ok(());
        }
        let Some(bar) = self.window(window)?.scrollbar.filter(|bar| bar.is_active()) else {
            return Ok(());
        };
        let strip = vertical_scrollbar_rect(self.get_client_rect(window)?);
        let painted = self.with_caret_hidden_on_display(window, gdi, dc, |user, gdi, dc| {
            let client = user.get_dc(Some(window), gdi, dc)?;
            let drawn = user.draw_listbox_scrollbar(bar, strip, gdi, client);
            let released = user.release_dc(Some(window), client, gdi);
            drawn?;
            released.map(|_| ())
        });
        if painted.is_err() && self.is_window(window) {
            self.invalidate_rect_or_client(window, strip);
        }
        Ok(())
    }

    #[inline(never)]
    fn show_listbox_refresh_selection(
        &mut self, window: WindowHandle, before: ListBoxAppearance, gdi: &mut Gdi<'_>, dc: DcHandle,
    ) -> Result<(), Error> {
        let list = self.listbox(window)?;
        let after = list.appearance();
        if before.first != after.first || !self.is_window_content_displayed(window)
            || !self.listbox_redraw(window)
        {
            return self.paint_listbox_change(window, before, Some((gdi, dc)));
        }
        let painted = self.with_caret_hidden_on_display(window, gdi, dc, |user, gdi, dc| {
            user.sync_listbox_caret(window)?;
            user.invert_listbox_rows(window, before.selected ^ after.selected, gdi, dc)
        });
        if painted.is_ok() {
            self.display_redraw = true;
        } else if self.is_window(window) {
            self.invalidate_rect(window, None, true)?;
            self.update_listbox_on_display(window, gdi, dc);
        }
        Ok(())
    }

    #[inline(never)]
    fn invert_listbox_rows(
        &self, window: WindowHandle, changed: u32, gdi: &mut Gdi<'_>, dc: DcHandle,
    ) -> Result<(), Error> {
        let list = self.listbox(window)?;
        let bounds = self.listbox_content_rect(window, self.get_client_rect(window)?)?;
        let origin = self.client_to_screen(window, Point::default())?;
        let visible = self.visible_region(window)?;
        crate::paint::with_client_dc(gdi, dc, origin, &visible, |gdi, dc| {
            let end = list.visible_end(bounds);
            for row in (list.first..end).filter(|row| changed & (1u32 << row) != 0) {
                let top = bounds.top + (row - list.first) as i32 * list.row_height;
                let bottom = top.saturating_add(list.row_height).min(bounds.bottom);
                gdi.pat_blt(dc, Rect::new(bounds.left, top, bounds.right, bottom), Rop3::DSTINVERT)?;
            }
            Ok(())
        })?;
        Ok(())
    }

    pub fn update_listbox_on_display(&mut self, window: WindowHandle, gdi: &mut Gdi<'_>, dc: DcHandle) {
        if self.listbox_redraw(window)
            && self.is_window_content_displayed(window)
            && self.get_update_rect(window).is_ok_and(|damage| damage.is_some())
        {
            if self.update_window_on_display(window, gdi, dc).is_ok() {
                self.display_redraw = true;
            } else if self.is_window(window) {
                let _ = self.invalidate_rect(window, None, true);
            }
        }
    }

    pub(crate) fn erase_listbox_background(
        &mut self, window: WindowHandle, gdi: &mut Gdi<'_>, dc: DcHandle,
    ) -> Result<(), Error> {
        let parent = self.get_parent(window)?;
        self.fill_window(parent, window, gdi, dc, crate::PaintBrush::Control(crate::ControlColor::ListBox))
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
        self.select_listbox_string_with_display(window, start, prefix, None)
    }

    pub fn select_listbox_string_on_display(
        &mut self,
        window: WindowHandle,
        start: Option<u32>,
        prefix: &[u8],
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
    ) -> Result<Option<u32>, Error> {
        self.select_listbox_string_with_display(window, start, prefix, Some((gdi, dc)))
    }

    fn select_listbox_string_with_display(
        &mut self,
        window: WindowHandle,
        start: Option<u32>,
        prefix: &[u8],
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<Option<u32>, Error> {
        let list = self.listbox(window)?;
        if list.style.multiple || prefix.contains(&0) {
            return Err(Error::InvalidParameter);
        }
        let start = start
            .map(|index| (index as usize).saturating_add(1))
            .filter(|&index| index < list.len)
            .unwrap_or(0);
        let index = list.find_prefix(start, prefix, true);
        self.select_listbox_row(window, index, false, display)?;
        Ok(index.map(|index| index as u32))
    }

    fn invalidate_listbox(&mut self, window: WindowHandle) -> Result<(), Error> {
        self.sync_listbox_scrollbar(window, None)?;
        if self.listbox_redraw(window) {
            self.invalidate_rect(window, None, true)?;
        }
        Ok(())
    }

    #[inline(never)]
    fn invalidate_listbox_items(
        &mut self, window: WindowHandle, index: usize, previous_first: usize,
    ) -> Result<(), Error> {
        let list = self.listbox(window)?;
        let first = list.first;
        let rows = list.rows;
        let row_height = list.row_height;
        let thumb = if first != previous_first {
            Some(list.thumb_percent(list.last_page()))
        } else if !list.style.no_redraw && (list.len == 0 || index <= first + rows + 1) {
            Some(list.thumb_percent(list.len.saturating_sub(1)))
        } else {
            None
        };
        // Expanding or collapsing the embedded bar already invalidates the whole client.
        let scrollbar_changed = self.sync_listbox_scrollbar(window, thumb)?;
        if !self.listbox_redraw(window) {
            return Ok(());
        }
        if first != previous_first {
            return self.invalidate_rect(window, None, true);
        }
        let bounds = self.get_client_rect(window)?;
        let content = self.listbox_content_rect(window, bounds)?;
        let row = index.saturating_sub(first);
        let top = content.top.saturating_add((row as i32).saturating_mul(row_height));
        if top < content.bottom {
            self.invalidate_rect_or_client(window, Rect::new(content.left, top, content.right, content.bottom));
        }
        if scrollbar_changed && content.right < bounds.right {
            self.invalidate_rect_or_client(window, vertical_scrollbar_rect(bounds));
        }
        Ok(())
    }

    fn sync_listbox_scrollbar(&mut self, window: WindowHandle, thumb: Option<i32>) -> Result<bool, Error> {
        let list = self.listbox(window)?;
        if !list.style.vertical_scroll {
            return Ok(false);
        }
        let span = list.last_page();
        let max = if span == 0 { 0 } else { 100 };
        let old_position = self.get_scroll_pos(window)?;
        let range_changed = self.get_scroll_range(window)? != (0, max);
        let position = if max == 0 {
            0
        } else {
            thumb.unwrap_or_else(|| if range_changed { list.thumb_percent(span) } else { old_position })
        };
        if range_changed {
            self.set_scroll_range(window, 0, max, false)?;
        }
        if range_changed || position != old_position {
            self.set_scroll_pos(window, position, false)?;
        }
        Ok(range_changed || position != old_position)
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
        Ok(list.single_selection().filter(|&index| index < list.len).map(|index| list.items[index]))
    }

    pub(crate) fn reset_listbox(&mut self, window: WindowHandle) -> Result<(), Error> {
        self.reset_listbox_with_display(window, None)
    }

    fn reset_listbox_with_display(
        &mut self, window: WindowHandle, display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        self.cancel_listbox_preview(window)?;
        let list = self.listbox_mut(window)?;
        let previous = list.appearance();
        list.len = 0;
        list.cursor = None;
        if list.style.multiple {
            list.selected = 0;
        }
        list.first = 0;
        self.finish_listbox_items_change(window, 0, 0, previous, display)
    }

    fn select_listbox_row(
        &mut self,
        window: WindowHandle,
        index: Option<usize>,
        user_input: bool,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        let list = self.listbox_mut(window)?;
        let previous_selection = list.selected;
        let previous = list.appearance();
        list.keyboard = None;
        if let Some(index) = index {
            list.cursor = Some(index);
            list.reveal_cursor();
        }
        if !list.style.multiple {
            list.selected = index.map_or(0, |index| 1u32 << index);
        }
        let notify = user_input && list.style.notify && previous_selection != list.selected;
        self.paint_listbox_change(window, previous, display)?;
        if notify && self.is_window(window) {
            self.notify_control(window, LBN_SELCHANGE);
        }
        Ok(())
    }

    fn preview_listbox_keyboard(
        &mut self,
        window: WindowHandle,
        index: usize,
        modifiers: crate::KeyModifiers,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        let list = self.listbox_mut(window)?;
        let previous = list.appearance();
        if list.keyboard.is_none() {
            if list.style.multiple && modifiers.shift {
                let anchor = list.cursor.unwrap_or(0).min(list.len - 1);
                let select = list.selected & (1u32 << anchor) != 0;
                list.keyboard = Some(KeyboardSelection::Range { anchor, select });
            } else if !modifiers.control {
                list.keyboard = Some(KeyboardSelection::Row);
            }
        }
        list.cursor = Some(index);
        list.reveal_cursor();
        self.paint_listbox_change(window, previous, display)
    }

    fn commit_listbox_keyboard(
        &mut self,
        window: WindowHandle,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        let list = self.listbox_mut(window)?;
        let preview = list.appearance();
        list.keyboard = None;
        list.selected = preview.selected;
        let notify = list.style.notify;
        self.paint_listbox_change(window, preview, display)?;
        if notify && self.is_window(window) {
            self.notify_control(window, LBN_SELCHANGE);
        }
        Ok(())
    }

    fn select_listbox_character_match(
        &mut self,
        window: WindowHandle,
        index: usize,
        message: &Message,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        let list = self.listbox_mut(window)?;
        if list.drag.is_some() {
            return Ok(());
        }
        let previous = list.appearance();
        let extend_range = list.style.multiple && message.modifiers.shift;
        let keyboard = list.keyboard.take();
        let commit = keyboard.is_some() || extend_range || !message.modifiers.control;
        if let Some(keyboard) = keyboard {
            list.selected = keyboard.selection(list.selected, index);
        } else if extend_range {
            let anchor = list.cursor.unwrap_or(0).min(list.len - 1);
            // The OEM keyboard gesture extends the anchor's existing selection state.
            let select = list.selected & (1u32 << anchor) != 0;
            list.selected = listbox_range_selection(list.selected, anchor, index, select);
        } else if commit {
            list.selected = 1u32 << index;
        }
        let notify = commit && list.style.notify;
        list.cursor = Some(index);
        list.reveal_cursor();
        self.paint_listbox_change(window, previous, display)?;
        if notify && self.is_window(window) {
            self.notify_control(window, LBN_SELCHANGE);
        }
        Ok(())
    }

    fn toggle_listbox_space(
        &mut self, window: WindowHandle, mut display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        let list = self.listbox(window)?;
        let previous = list.appearance();
        let Some(row) = list.drag.map_or_else(
            || Some(list.cursor.unwrap_or(0).min(list.len - 1)),
            |drag| drag.row,
        ) else {
            return Ok(());
        };
        let bit = 1u32 << row;
        let can_invert = list.keyboard.is_none() && (list.drag.is_some() || list.cursor_visible());
        let inverted = can_invert && display.as_mut().is_some_and(|(gdi, dc)| {
            self.invert_listbox_space_on_display(window, bit, gdi, *dc)
        });
        let list = self.listbox_mut(window)?;
        if let Some(drag) = &mut list.drag {
            drag.toggled ^= bit;
        } else {
            list.selected ^= bit;
            list.cursor = Some(row);
            list.reveal_cursor();
        }
        let notify = list.style.notify;
        if inverted {
            self.display_redraw = true;
        } else {
            self.paint_listbox_change(window, previous, display)?;
        }
        if notify && self.is_window(window) {
            self.notify_control(window, LBN_SELCHANGE);
        }
        Ok(())
    }

    #[inline(never)]
    fn invert_listbox_space_on_display(
        &mut self, window: WindowHandle, bit: u32, gdi: &mut Gdi<'_>, dc: DcHandle,
    ) -> bool {
        if !self.is_window_content_displayed(window) || !self.listbox_redraw(window)
            || self.get_update_rect(window) != Ok(None)
            || !self.window(window).is_ok_and(|node| {
                node.paint_session.is_none() && !node.non_client_painting && !node.non_client_dirty
            })
        {
            return false;
        }
        self.with_caret_hidden_on_display(window, gdi, dc, |user, gdi, dc| {
            user.invert_listbox_rows(window, bit, gdi, dc)
        }).is_ok()
    }

    fn start_listbox_drag(
        &mut self, window: WindowHandle, message: Message, display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        let client = self.get_client_rect(window)?;
        let bounds = self.listbox_content_rect(window, client)?;
        let list = self.listbox(window)?;
        if list.drag.is_some() || list.keyboard.is_some() || list.len == 0 || !bounds.contains(message.client_point)
            || !self.is_input_enabled(window)
            || !self.is_window_content_displayed(window)
        {
            return Ok(());
        }
        self.set_capture(window)?;
        let focus = self.set_focus(Some(window));
        if !self.tracking_owns_capture(window)? {
            return focus.map(|_| ());
        }
        if focus.is_err() || self.get_focus() != Some(window)
            || !self.is_input_enabled(window) || !self.is_window_content_displayed(window)
        {
            self.release_capture();
            return focus.map(|_| ());
        }
        let bounds = self.listbox_content_rect(window, self.get_client_rect(window)?)?;
        let list = self.listbox(window)?;
        if list.drag.is_some() {
            return Ok(());
        }
        if list.keyboard.is_some() || list.len == 0 || !bounds.contains(message.client_point) {
            self.release_capture();
            return Ok(());
        }
        let row = list.row_at(bounds, message.client_point);
        let anchor = row.unwrap_or(list.len - 1);
        let previous = list.appearance();
        let range = list.style.multiple && message.modifiers.shift;
        let drag = SelectionDrag {
            anchor,
            row,
            range,
            select: !range || list.selected & (1 << anchor) == 0,
            toggled: 0,
            double_click: message.id == WM_LBUTTONDBLCLK,
            point: message.client_point,
        };
        let list = self.listbox_mut(window)?;
        list.keyboard = None;
        list.drag = Some(drag);
        let _ = self.set_system_timer(Some(window), LISTBOX_REPEAT_TIMER, 400, None);
        self.paint_listbox_change(window, previous, display)
    }

    fn track_listbox_drag(
        &mut self,
        window: WindowHandle,
        point: Point,
        tick: bool,
        mut display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        if !self.listbox_drag_owns_capture(window, &mut display)? {
            return Ok(());
        }
        let previous = self.listbox(window)?.appearance();
        self.update_listbox_drag(window, point, tick)?;
        if self.listbox(window)?.appearance() != previous {
            self.paint_listbox_change(window, previous, display)?;
        }
        Ok(())
    }

    fn listbox_drag_owns_capture(
        &mut self, window: WindowHandle, display: &mut Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<bool, Error> {
        if self.tracking_owns_capture(window)? {
            return Ok(true);
        }
        if let Some((gdi, dc)) = display {
            self.update_listbox_on_display(window, gdi, *dc);
        }
        Ok(false)
    }

    fn update_listbox_drag(
        &mut self, window: WindowHandle, point: Point, tick: bool,
    ) -> Result<(), Error> {
        let bounds = self.listbox_content_rect(window, self.get_client_rect(window)?)?;
        let list = self.listbox_mut(window)?;
        let Some(mut drag) = list.drag else {
            return Ok(());
        };
        drag.point = point;
        if !tick && !bounds.contains(point) {
            list.drag = Some(drag);
            return Ok(());
        }
        let mut repeat_interval = None;
        if (bounds.top..=bounds.bottom).contains(&point.y) {
            drag.row = list.row_at(bounds, point);
        } else {
            let above = point.y < bounds.top;
            list.first = if above {
                list.first.saturating_sub(1)
            } else {
                (list.first + 1).min(list.last_page())
            };
            let row = if above {
                list.first
            } else {
                (list.first + list.rows).min(list.len) - 1
            };
            drag.row = (bounds.left..bounds.right).contains(&point.x).then_some(row);
            let distance = if above {
                bounds.top.abs_diff(point.y)
            } else {
                point.y.abs_diff(bounds.bottom)
            };
            repeat_interval = Some(400u32.saturating_sub(distance.saturating_mul(16)).max(1));
        }
        list.drag = Some(drag);
        if let Some(interval) = repeat_interval {
            let _ = self.set_system_timer(Some(window), LISTBOX_REPEAT_TIMER, interval, None);
        }
        Ok(())
    }

    fn finish_listbox_drag(
        &mut self, window: WindowHandle, display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        let list = self.listbox_mut(window)?;
        let previous = list.appearance();
        let drag = list.drag.take().ok_or(Error::InvalidParameter)?;
        let notify = list.style.notify;
        let released = match self.release_tracking_capture(window) {
            Ok(released) => released,
            Err(error) => {
                self.listbox_mut(window)?.drag = Some(drag);
                return Err(error);
            }
        };
        let _ = self.kill_system_timer(Some(window), LISTBOX_REPEAT_TIMER);
        if !released {
            self.invalidate_listbox(window)?;
            if let Some((gdi, dc)) = display {
                self.update_listbox_on_display(window, gdi, dc);
            }
            return Ok(());
        }
        let list = self.listbox_mut(window)?;
        list.selected = drag.commit_selection(list.selected);
        list.cursor = drag.row;
        list.reveal_cursor();
        self.paint_listbox_change(window, previous, display)?;
        if notify && self.is_window(window) {
            self.notify_control(window, LBN_SELCHANGE);
            if drag.double_click {
                self.notify_control(window, LBN_DBLCLK);
            }
        }
        Ok(())
    }

    fn dispatch_listbox(
        &mut self,
        window: WindowHandle,
        message: Message,
        mut display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<Option<i32>, Error> {
        if self.dispatch_embedded_scrollbar(window, message, &mut display)? {
            return Ok(Some(0));
        }
        let list = self.listbox(window)?;
        let index = message.wparam;
        match message.id {
            crate::WM_GETDLGCODE => return Ok(Some(crate::DLG_WANTARROWS)),
            LB_GETCOUNT => return Ok(Some(list.len as i32)),
            LB_GETTEXTLEN => return Ok(Some(list.items[list.contains(index)?].text.len as i32)),
            LB_GETCURSEL => {
                return Ok(Some(list.single_selection().map_or(LB_ERR, |index| index as i32)));
            }
            LB_GETSEL => {
                return Ok(Some(i32::from(
                    list.reported_selection() & (1u32 << list.contains(index)?) != 0,
                )))
            }
            LB_SETCURSEL if !list.style.multiple => {
                let index = (index != u32::MAX)
                    .then(|| list.contains(index))
                    .transpose()?;
                self.select_listbox_row(window, index, false, display)?;
                return Ok(Some(index.map_or(LB_ERR, |index| index as i32)));
            }
            LB_SETSEL if list.style.multiple => {
                let bits = match message.lparam {
                    -1 if list.len == MAX_LIST_ITEMS => u32::MAX,
                    -1 => (1u32 << list.len) - 1,
                    index => 1u32 << list.contains(index as u32)?,
                };
                let list = self.listbox_mut(window)?;
                let previous = list.appearance();
                list.keyboard = None;
                if message.wparam == 0 {
                    list.selected &= !bits;
                } else {
                    list.selected |= bits;
                }
                self.finish_listbox_items_change(window, 0, 0, previous, display)?;
            }
            LB_SETCURSEL | LB_SETSEL => return Ok(Some(LB_ERR)),
            LB_DELETESTRING => {
                let count = self.delete_listbox_string_with_display(window, index, display)?;
                return Ok(Some(count as i32));
            }
            LB_RESETCONTENT => {
                self.reset_listbox_with_display(window, display)?;
                return Ok(Some(0));
            }
            WM_SETREDRAW => {
                self.listbox_mut(window)?.style.no_redraw = message.wparam == 0;
                self.invalidate_listbox(window)?;
            }
            WM_ENABLE => {
                let previous = list.appearance();
                self.listbox_mut(window)?.style.no_redraw = false;
                self.finish_listbox_items_change(window, 0, 0, previous, display)?;
            }
            WM_ERASEBKGND => {
                let Some((gdi, _)) = display else {
                    if !list.style.no_redraw {
                        self.defer_listbox_erase(window, message.wparam);
                    }
                    return Ok(Some(0));
                };
                let erased = gdi.dc_from_raw(message.wparam)
                    .is_ok_and(|dc| self.erase_listbox_background(window, gdi, dc).is_ok());
                return Ok(Some(i32::from(erased)));
            }
            WM_SETFOCUS => {
                self.sync_listbox_caret(window)?;
                self.invalidate_listbox(window)?;
            }
            WM_KILLFOCUS => {
                self.destroy_owned_caret(window);
                self.invalidate_listbox(window)?;
            }
            WM_SIZE => {
                let height = self.get_client_rect(window)?.bottom;
                self.update_listbox_rows(window, height, list.row_height, false)?;
            }
            WM_VSCROLL if list.len != 0 && message.source_window.is_none() && self.is_input_enabled(window) => {
                let max = list.last_page();
                let next = match message.wparam {
                    SB_LINEUP => list.first.saturating_sub(1),
                    SB_LINEDOWN => list.first + 1,
                    SB_PAGEUP => list.first.saturating_sub(list.rows),
                    SB_PAGEDOWN => list.first + list.rows,
                    SB_TOP => 0,
                    SB_BOTTOM => max,
                    SB_THUMBPOSITION => message.lparam.clamp(0, 100) as usize * max / 100,
                    SB_THUMBTRACK => list.first,
                    _ => return Ok(Some(0)),
                };
                let first = next.min(max);
                let last = (first + list.rows - 1).min(list.len - 1);
                let cursor = list.cursor.map(|row| row.clamp(first, last));
                if first != list.first || cursor != list.cursor {
                    let previous = list.appearance();
                    let list = self.listbox_mut(window)?;
                    list.first = first;
                    list.cursor = cursor;
                    self.paint_listbox_change(window, previous, display)?;
                }
            }
            WM_KEYDOWN if list.drag.is_none() && list.len != 0 && self.is_input_enabled(window) => {
                let cursor = list.cursor.unwrap_or(0);
                let last = list.len - 1;
                let next = match message.wparam {
                    0x23 => last,
                    0x24 => 0,
                    0x25 | 0x26 => cursor.saturating_sub(1).min(last),
                    0x27 | 0x28 => (cursor + 1).min(last),
                    0x21 => cursor.saturating_sub(list.rows).min(last),
                    0x22 => (cursor + list.rows).min(last),
                    _ => return Ok(None),
                };
                if matches!(message.wparam, 0x23 | 0x24) {
                    self.select_listbox_row(window, Some(next), true, display)?;
                } else {
                    self.preview_listbox_keyboard(window, next, message.modifiers, display)?;
                }
            }
            WM_KEYUP if matches!((list.keyboard, message.wparam),
                (Some(KeyboardSelection::Row), 0x21 | 0x22 | 0x25..=0x28)
                | (Some(KeyboardSelection::Range { .. }), 0x10)) =>
            {
                self.commit_listbox_keyboard(window, display)?;
            }
            WM_CHAR if list.style.multiple && list.len != 0 && message.wparam == u32::from(b' ')
                && self.is_input_enabled(window) =>
            {
                if list.drag.is_some() && !self.listbox_drag_owns_capture(window, &mut display)? {
                    return Ok(Some(0));
                }
                self.toggle_listbox_space(window, display)?;
            }
            WM_CHAR if list.len != 0 && self.is_input_enabled(window) => {
                let index = if message.wparam == u32::from(b' ') {
                    Some(list.cursor.unwrap_or(0).min(list.len - 1))
                } else {
                    let character = match message.wparam {
                        0..=0x1f if message.modifiers.control => message.wparam as u8 + 0x40,
                        0x21..=0xff => message.wparam as u8,
                        _ => return Ok(None),
                    };
                    let start = list.cursor.map_or(0, |index| index + 1);
                    list.find_prefix(start, &[character], !message.modifiers.shift)
                };
                if let Some(index) = index {
                    self.select_listbox_character_match(window, index, &message, display)?;
                }
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK if self.is_input_enabled(window) => {
                self.start_listbox_drag(window, message, display)?;
            }
            WM_MOUSEMOVE if list.drag.is_some() => {
                self.track_listbox_drag(window, message.client_point, false, display)?;
            }
            WM_SYSTIMER if message.wparam == LISTBOX_REPEAT_TIMER => {
                if let Some(drag) = list.drag {
                    self.track_listbox_drag(window, drag.point, true, display)?;
                }
            }
            WM_LBUTTONUP if list.drag.is_some() => {
                self.finish_listbox_drag(window, display)?
            }
            _ => return Ok(None),
        }
        Ok(Some(0))
    }

    #[inline(never)]
    fn paint_listbox_change(
        &mut self, window: WindowHandle, previous: ListBoxAppearance,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        let list = self.listbox(window)?;
        let current = list.appearance();
        let first = current.first;
        let shift = previous.first as i32 - first as i32;
        let mut changed_rows = previous.selected ^ current.selected;
        if previous.cursor != current.cursor {
            changed_rows |= previous.cursor.map_or(0, |row| 1u32 << row);
            changed_rows |= current.cursor.map_or(0, |row| 1u32 << row);
        }
        let bounds = self.get_client_rect(window)?;
        let end = list.visible_end(bounds);
        let row_height = list.row_height;
        let thumb = (shift != 0).then(|| list.thumb_percent(list.last_page()));
        self.sync_listbox_scrollbar(window, thumb)?;
        if !self.listbox_redraw(window) {
            return Ok(());
        }
        let Some((gdi, dc)) = display else {
            return self.invalidate_rect(window, None, true);
        };
        let node = self.window(window)?;
        if node.paint_session.is_some() || node.non_client_painting || !self.is_window_content_displayed(window) {
            return self.invalidate_rect(window, None, true);
        }
        let rows_area = self.listbox_content_rect(window, bounds)?;
        let can_copy = !node.non_client_dirty && gdi.text_metrics(dc).is_ok_and(|metrics| {
            metrics.height.clamp(1, i32::MAX as u32) as i32 == row_height
        });
        let spec = crate::ScrollWindowSpec {
            delta: Point::new(0, shift.saturating_mul(row_height)),
            area: Some(rows_area),
            clip: None,
        };
        let painted = self.with_caret_hidden_on_display(window, gdi, dc, |user, gdi, dc| {
            if !can_copy || shift != 0 && user.scroll_window(window, spec, gdi, dc).is_err() {
                user.invalidate_rect(window, None, true)?;
            } else {
                if shift != 0 && rows_area.right < bounds.right {
                    user.invalidate_rect_or_client(window, vertical_scrollbar_rect(bounds));
                }
                for row in (first..end).filter(|row| changed_rows & (1u32 << row) != 0) {
                    let top = rows_area.top + (row - first) as i32 * row_height;
                    let bottom = top.saturating_add(row_height).min(rows_area.bottom);
                    user.invalidate_rect_or_client(window, Rect::new(rows_area.left, top, rows_area.right, bottom));
                }
            }
            user.update_window_on_display(window, gdi, dc)
        });
        if painted.is_ok() {
            self.display_redraw = true;
        } else if self.is_window(window) {
            self.invalidate_rect(window, None, true)?;
        }
        Ok(())
    }

    pub(crate) fn prepare_listbox_paint(
        &mut self,
        window: WindowHandle,
        gdi: &Gdi<'_>,
        dc: DcHandle,
        bounds: Rect,
        keep_thumb: bool,
    ) -> Result<(), Error> {
        let row_height = gdi.text_metrics(dc)?.height.clamp(1, i32::MAX as u32) as i32;
        let previous_height = self.listbox(window)?.row_height;
        self.update_listbox_rows(window, bounds.bottom, row_height, keep_thumb)?;
        if row_height != previous_height {
            self.invalidate_rect(window, None, true)?;
        }
        self.sync_listbox_caret(window)
    }

    fn sync_listbox_caret(&mut self, window: WindowHandle) -> Result<(), Error> {
        if self.get_focus() != Some(window) {
            return Ok(());
        }
        let list = self.listbox(window)?;
        let row = list.appearance().cursor.unwrap_or(0) as i32 - list.first as i32;
        let y = (row + 1).saturating_mul(list.row_height).saturating_sub(1);
        let width = self.get_client_rect(window)?.right;
        let shape = crate::CaretShape::Gray { width, height: 0 };
        let new_caret = self.caret_shape(window) != Some(shape);
        if new_caret {
            self.create_gray_caret(window, width)?;
        }
        self.set_caret_pos(Point::new(0, y))?;
        if new_caret {
            self.show_caret(Some(window));
        }
        Ok(())
    }

    fn update_listbox_rows(
        &mut self,
        window: WindowHandle,
        height: i32,
        row_height: i32,
        keep_thumb: bool,
    ) -> Result<(), Error> {
        let old_thumb = keep_thumb.then(|| self.get_scroll_pos(window).ok()).flatten();
        let list = self.listbox_mut(window)?;
        let reveal = list.cursor_visible();
        let previous = (list.first, list.rows);
        list.row_height = row_height;
        list.rows = (height / row_height).max(1) as usize;
        list.clamp_view(reveal);
        let thumb = (previous != (list.first, list.rows)).then(|| list.thumb_percent(list.last_page()));
        self.sync_listbox_scrollbar(window, old_thumb.or(thumb))?;
        Ok(())
    }

    pub(crate) fn render_listbox(
        &mut self,
        window: WindowHandle,
        bounds: Rect,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
    ) -> Result<bool, Error> {
        let (colors, owned_brush) = self.listbox_paint_brush(window, gdi, dc)?;
        let drawn = (|| {
            if !self.is_window_content_displayed(window) || !self.listbox_redraw(window) {
                return Ok(false);
            }
            gdi.set_text_color(dc, colors.text)?;
            gdi.set_background_color(dc, colors.background)?;
            let previous = colors.brush.map(|brush| gdi.select_brush(dc, brush)).transpose()?;
            let drawn = self.draw_listbox(window, bounds, gdi, dc, colors);
            let restore = previous.map(|brush| gdi.select_brush(dc, brush)).transpose();
            drawn.and_then(|complete| {
                restore?;
                Ok(complete)
            })
        })();
        let released = owned_brush.map(|brush| gdi.delete_object(Object::Brush(brush))).transpose();
        drawn.and_then(|complete| {
            released?;
            Ok(complete)
        })
    }

    fn draw_listbox(
        &mut self,
        window: WindowHandle,
        bounds: Rect,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        colors: crate::control_color::ControlPaint,
    ) -> Result<bool, Error> {
        gdi.set_background_mode(dc, BackgroundMode::Transparent)?;
        let erase = self.erase_listbox_background(window, gdi, dc);
        if !self.is_window_content_displayed(window) || !self.listbox_redraw(window) {
            return Ok(false);
        }

        let list = self.listbox(window)?;
        let scrollbar = self
            .window(window)?
            .scrollbar
            .filter(|bar| bar.is_active());
        let strip = scrollbar.map(|_| vertical_scrollbar_rect(bounds));
        let mut bounds = bounds;
        if let Some(strip) = strip {
            bounds.right = strip.left;
        }
        match erase {
            Err(Error::Graphics(dcpu32_gdi::Error::InvalidHandle)) => colors.erase(gdi, dc, bounds)?,
            result => result?,
        }
        let appearance = list.appearance();
        let enabled = self.is_window_enabled(window);
        if !enabled {
            gdi.set_text_color(dc, self.get_sys_color(crate::COLOR_WINDOWTEXT))?;
            match gdi.select_font(dc, FontHandle::SYSTEM) {
                // A host DC can have a selected FNT with no stock font catalog.
                Ok(_) | Err(dcpu32_gdi::Error::InvalidParameter) => (),
                Err(error) => return Err(error.into()),
            }
        }
        for index in list.first..list.visible_end(bounds) {
            let y = (index - list.first) as i32 * list.row_height;
            let bottom = y.saturating_add(list.row_height);
            let selected = appearance.selected & (1u32 << index) != 0;
            let origin = Point::new(2, y);
            let item = list.items[index].text.as_bytes();
            if enabled {
                gdi.text_out(dc, origin, item)?;
            } else {
                gdi.text_out_masked(dc, origin, item, crate::GRAY_PATTERN)?;
            }
            if selected {
                gdi.pat_blt(
                    dc,
                    Rect::new(bounds.left, y, bounds.right, bottom),
                    Rop3::DSTINVERT,
                )?;
            }
        }
        if let Some((bar, strip)) = scrollbar.zip(strip) {
            self.draw_listbox_scrollbar(bar, strip, gdi, dc)?;
        }
        Ok(true)
    }

    fn draw_listbox_scrollbar(
        &self, bar: ScrollBar, strip: Rect, gdi: &mut Gdi<'_>, dc: DcHandle,
    ) -> Result<(), dcpu32_gdi::Error> {
        gdi.offset_viewport_origin(dc, Point::new(strip.left, strip.top))?;
        bar.render(
            self,
            Rect::new(0, 0, strip.right - strip.left, strip.bottom - strip.top),
            false,
            gdi,
            dc,
            self.default_control_paint(),
        )
    }
}

fn listbox_window_proc(user: &mut User, message: Message) -> i32 {
    dispatch_listbox(user, message, None)
}

fn listbox_window_proc_on_display(user: &mut User, message: Message, gdi: &mut Gdi<'_>, dc: DcHandle) -> i32 {
    if message.id == crate::WM_PAINT {
        return i32::from(message.window.is_some_and(|window| {
            user.paint(window, gdi, dc, |_, _, _| Ok(())).is_ok()
        }));
    }
    if matches!(message.id, WM_VSCROLL | WM_KEYDOWN | WM_KEYUP | WM_CHAR | WM_ENABLE | WM_ERASEBKGND | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP
        | LB_DELETESTRING | LB_RESETCONTENT | LB_SETSEL | LB_SETCURSEL)
        || (message.id == WM_MOUSEMOVE && user.get_capture() == message.window)
        || (message.id == WM_SYSTIMER && message.wparam == LISTBOX_REPEAT_TIMER)
    {
        dispatch_listbox(user, message, Some((gdi, dc)))
    } else {
        user.dispatch_builtin_class(ClassHandle::LISTBOX, listbox_window_proc, message)
    }
}

fn dispatch_listbox(user: &mut User, message: Message, display: Option<(&mut Gdi<'_>, DcHandle)>) -> i32 {
    let Some(window) = message.window else {
        return LB_ERR;
    };
    match user.dispatch_listbox(window, message, display) {
        Ok(Some(result)) => result,
        Ok(None) => user.def_window_proc(message),
        Err(_) => LB_ERR,
    }
}
