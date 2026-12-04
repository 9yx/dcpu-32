use dcpu32_gdi::{BackgroundMode, DcHandle, Gdi, Rop3};

use crate::{
    menu_bar::{BAR_HEIGHT, CELL_WIDTH, MENU_CHECK_WIDTH, OEM_MENU_BOTTOM_MARGIN, PADDING},
    menus::MAX_ITEMS, messages::is_input,
    Error, MenuAvailability, MenuBreak, MenuHandle, MenuItem, MenuSelector, Message, Name,
    Point, Rect, User, WindowHandle, WM_CHAR, WM_COMMAND, WM_INITMENU, WM_INITMENUPOPUP,
    WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP,
    WM_SYSCHAR, WM_SYSCOMMAND, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

// CDMAGDA.DRV RT_BITMAP 0x7ff8. Zero bits paint the menu foreground.
const CHECKMARK: [u16; 16] = [
    0xfff7, 0xfff7, 0xffe7, 0xffef, 0xffcf, 0xf7df, 0xf39f, 0xf9bf,
    0xfc3f, 0xfe7f, 0xffff, 0xffff, 0xffff, 0xffff, 0xffff, 0xffff,
];
const COLUMN_GAP: i32 = 1;
const MENU_CANCEL: u32 = 0x001b;
const MENU_LEFT: u32 = 0x4b00;
const MENU_UP: u32 = 0x4800;
const MENU_RIGHT: u32 = 0x4d00;
const MENU_DOWN: u32 = 0x5000;
const MENU_ALT: u32 = 0x4d01;
const MENU_ENTER: u32 = 0x0d;
const VK_MENU: u32 = 0x12;

/// Convert a virtual key to the OEM menu action word (USER.469).
pub const fn vk_convert(virtual_key: u32) -> u32 {
    match virtual_key {
        0x03 | 0x1b => MENU_CANCEL,
        VK_MENU => MENU_ALT,
        0x25 => MENU_LEFT,
        0x26 => MENU_UP,
        0x27 => MENU_RIGHT,
        0x28 => MENU_DOWN,
        _ => 0,
    }
}

fn menu_key_action(message: Message) -> u32 {
    match message.id {
        WM_KEYDOWN | WM_SYSKEYDOWN if message.wparam == MENU_ENTER => MENU_ENTER,
        WM_KEYDOWN | WM_SYSKEYDOWN if message.wparam != VK_MENU => vk_convert(message.wparam),
        WM_SYSKEYUP if message.wparam == VK_MENU => vk_convert(message.wparam),
        _ => 0,
    }
}

pub(crate) type MenuDisplay<'gdi, 'surface> = Option<(&'gdi Gdi<'surface>, DcHandle)>;

#[derive(Clone, Copy, Default)]
struct PopupItemMetrics {
    prefix: i32,
    suffix: i32,
    height: i32,
}

pub(crate) struct PopupMetrics {
    items: [PopupItemMetrics; MAX_ITEMS],
    shortcut_gap: i32,
}

fn popup_item_widths(item: MenuItem<'_>) -> (i32, i32) {
    if item.kind.is_separator() {
        return (MENU_CHECK_WIDTH, 0);
    }
    if let Some(bitmap) = item.kind.bitmap() {
        // OEM 03:0066 and 03:0B7B reserve one checkmark on each side.
        return (bitmap.size.x.saturating_add(2 * MENU_CHECK_WIDTH), 0);
    }
    let (label, shortcut) = item.label_parts();
    let prefix = label.len() as i32 * CELL_WIDTH + 2 * (CELL_WIDTH + PADDING);
    let suffix = if shortcut.is_empty() { 0 } else { (1 + shortcut.len() as i32) * CELL_WIDTH };
    (prefix, suffix)
}

#[derive(Clone, Copy)]
pub(crate) struct Popup {
    pub(crate) owner: WindowHandle,
    pub(crate) window: WindowHandle,
    pub(crate) bar_item: Option<(MenuHandle, u32)>,
    pub(crate) menu: MenuHandle,
    selected: Option<u32>,
}

pub(crate) struct PopupParent {
    popup: Popup,
    metrics: Option<PopupMetrics>,
}

impl Popup {
    pub(crate) fn is_dropdown(self) -> bool {
        self.window != self.owner
    }
}

impl User {
    pub(crate) fn open_menu_popup(
        &mut self,
        owner: WindowHandle,
        position: u32,
        display: MenuDisplay<'_, '_>,
    ) -> Result<(), Error> {
        if !self.can_open_popup(owner) {
            return Ok(());
        }
        let Some(root) = self.get_menu(owner)? else {
            return Ok(());
        };
        self.send_message(owner, WM_INITMENU, root.raw(), 0)?;
        self.open_bar_item(owner, position, display)
    }

    pub(crate) fn open_keyboard_menu(
        &mut self, owner: WindowHandle, character: u32, display: MenuDisplay<'_, '_>,
    ) -> Result<(), Error> {
        if character == u32::from(b' ') {
            return self.open_system_menu(owner, display);
        }
        if let Some(position) = self.get_menu(owner)?.and_then(|menu| self.menu_initial(menu, None, character)) {
            self.open_menu_popup(owner, position, display)?;
        }
        Ok(())
    }

    fn open_bar_item(
        &mut self, owner: WindowHandle, position: u32, display: MenuDisplay<'_, '_>,
    ) -> Result<(), Error> {
        if !self.can_open_popup(owner) {
            return Ok(());
        }
        let Some(root) = self.get_menu(owner).ok().flatten() else {
            return Ok(());
        };
        let Ok(item) = self.menu_item(root, MenuSelector::Position(position)) else {
            return Ok(());
        };
        if item.availability != MenuAvailability::Enabled {
            return Ok(());
        }
        let Some(menu) = item.kind.popup() else {
            if item.kind.command().is_some() && self.menu_bar_cell(owner, root, position)?.is_some() {
                self.set_capture(owner)?;
                self.menu_popup = Some(Popup {
                    owner,
                    window: owner,
                    menu: root,
                    bar_item: Some((root, position)),
                    selected: None,
                });
                self.invalidate_tracked_bar(owner);
            }
            return Ok(());
        };
        self.send_message(owner, WM_INITMENUPOPUP, menu.raw(), position as i32)?;
        if !self.can_open_popup(owner)
            || self.get_menu(owner)? != Some(root)
            || self.enabled_popup(root, position) != Some(menu)
        {
            return Ok(());
        }
        let Some(cell) = self.menu_bar_cell(owner, root, position)? else {
            return Ok(());
        };
        self.show_menu_popup(owner, menu, Some((root, position)), cell, None, display)
    }

    pub(crate) fn open_system_menu(
        &mut self, owner: WindowHandle, display: MenuDisplay<'_, '_>,
    ) -> Result<(), Error> {
        self.open_system_popup(owner, true, display)
    }

    fn open_system_popup(
        &mut self, owner: WindowHandle, initialize: bool, display: MenuDisplay<'_, '_>,
    ) -> Result<(), Error> {
        if !self.can_open_popup(owner) {
            return Ok(());
        }
        let node = self.window(owner)?;
        if node.parent != WindowHandle::DESKTOP {
            if let Some(cell) = self.system_menu_cell(owner)? {
                let menu = self.child_system_menu()?;
                self.show_menu_popup(owner, menu, None, cell, None, display)?;
            }
            return Ok(());
        }
        if !node.system_menu_enabled {
            return Ok(());
        }
        let initial = match self.tracking_system_menu(owner) {
            Some(menu) => menu,
            None => self.default_system_menu()?,
        };
        if let Some(submenu) = self.get_sub_menu(initial, 0)? {
            self.update_system_menu_commands(owner, submenu)?;
        }
        if initialize {
            self.send_message(owner, WM_INITMENU, initial.raw(), 0)?;
        }
        if !self.can_open_popup(owner) {
            return Ok(());
        }
        let Some(root) = self.tracking_system_menu(owner) else {
            return Ok(());
        };
        let Some(menu) = self.get_sub_menu(root, 0)? else {
            return Ok(());
        };
        self.send_message(owner, WM_INITMENUPOPUP, menu.raw(), 1 << 16)?;
        if !self.can_open_popup(owner) || self.tracking_system_menu(owner) != Some(root)
            || self.get_sub_menu(root, 0)? != Some(menu)
        {
            return Ok(());
        }
        let Some(cell) = self.system_menu_cell(owner)? else {
            return Ok(());
        };
        self.show_menu_popup(owner, menu, None, cell, None, display)
    }

    fn can_open_popup(&self, owner: WindowHandle) -> bool {
        self.capture.is_none() && self.is_window_displayed(owner) && self.is_input_enabled(owner)
    }

    fn show_menu_popup(
        &mut self,
        owner: WindowHandle,
        menu: MenuHandle,
        bar_item: Option<(MenuHandle, u32)>,
        cell: Rect,
        parent: Option<Popup>,
        display: MenuDisplay<'_, '_>,
    ) -> Result<(), Error> {
        let parent_slot = parent.map(|_| {
            self.popup_parents.iter().position(Option::is_none).ok_or(Error::Capacity)
        }).transpose()?;
        self.sync_shared_system_menu_layout(menu)?;
        let metrics = self.measure_popup_items(menu, display)?;
        self.menus.set_frozen_menu_cells(menu, None)?;
        let (mut width, mut height) = (0, 0);
        for (_, cell, _, _) in self.layout_popup_cells(menu, metrics.as_ref(), None) {
            width = width.max(cell.right);
            height = height.max(cell.bottom);
        }
        if height == 0 {
            return Ok(());
        }
        if metrics.is_some() {
            height = height.saturating_add(OEM_MENU_BOTTOM_MARGIN);
        }
        let desktop = self.get_client_rect(WindowHandle::DESKTOP)?;
        width = width.min(desktop.right);
        height = height.min(desktop.bottom);
        let (left, top) = if let Some(parent) = parent {
            let frame = self.get_window_rect(parent.window)?;
            let left = if frame.right <= desktop.right - width {
                frame.right
            } else {
                frame.left.saturating_sub(width)
            };
            (left, cell.top)
        } else {
            let top = if cell.bottom <= desktop.bottom - height {
                cell.bottom
            } else {
                cell.top.saturating_sub(height)
            };
            (cell.left, top)
        };
        let left = left.clamp(0, desktop.right - width);
        let top = top.clamp(0, desktop.bottom - height);
        let bounds = Rect::new(left, top, left + width, top + height);
        let window = self.insert_system_window(crate::ClassHandle::MENU, bounds, Name::EMPTY)?;
        let node = self.window_mut(window)?;
        node.visible = true;
        node.popup = true;
        if let Err(error) = self.publish_capture(window) {
            let _ = self.destroy_window(window);
            return Err(error);
        }
        if let Some((parent, slot)) = parent.zip(parent_slot) {
            let index = self.order.iter().position(|&entry| entry == Some(window)).unwrap();
            let end = self.order.iter().position(Option::is_none).unwrap();
            self.order.copy_within(index + 1..end, index);
            self.order[end - 1] = Some(window);
            self.popup_parents[slot] = Some(PopupParent { popup: parent, metrics: self.popup_metrics.take() });
        }
        self.menu_popup = Some(Popup {
            owner,
            window,
            bar_item,
            menu,
            selected: None,
        });
        self.popup_metrics = metrics;
        self.capture_mode = 2;
        self.capture = Some(window);
        self.invalidate_rect(window, None, true)?;
        self.finish_session_window(window)
    }

    /// Cancel tracking and release capture. The result reports whether menu tracking ended.
    pub fn end_menu(&mut self) -> bool {
        let Some(popup) = self.menu_popup else {
            self.release_capture();
            return false;
        };
        if popup.is_dropdown() {
            return self.destroy_window(popup.window).is_ok();
        }
        self.menu_popup = None;
        self.popup_metrics = None;
        if self.capture == Some(popup.owner) {
            self.release_capture();
        }
        self.invalidate_tracked_bar(popup.owner);
        true
    }

    pub(crate) fn tracked_popup_window(&self, window: WindowHandle) -> Option<Popup> {
        self.menu_popup.filter(|popup| popup.window == window && popup.is_dropdown())
            .or_else(|| self.popup_parents.iter().flatten()
                .find(|parent| parent.popup.window == window).map(|parent| parent.popup))
    }

    pub(crate) fn tracked_popup_for_menu(&self, menu: MenuHandle) -> Option<Popup> {
        self.menu_popup.filter(|popup| popup.menu == menu)
            .or_else(|| self.popup_parents.iter().flatten()
                .find(|parent| parent.popup.menu == menu).map(|parent| parent.popup))
    }

    fn popup_metrics_for_menu(&self, menu: MenuHandle) -> Option<&PopupMetrics> {
        if self.menu_popup.is_some_and(|popup| popup.menu == menu && popup.is_dropdown()) {
            self.popup_metrics.as_ref()
        } else {
            self.popup_parents.iter().flatten().find(|parent| parent.popup.menu == menu)
                .and_then(|parent| parent.metrics.as_ref())
        }
    }

    pub(crate) fn remove_tracked_popup(&mut self, window: WindowHandle) {
        if self.tracked_popup_window(window).is_none() {
            return;
        }
        let active = self.menu_popup.take();
        self.popup_metrics = None;
        let parents = core::mem::replace(&mut self.popup_parents, [const { None }; crate::MAX_WINDOWS]);
        if let Some(active) = active.filter(|popup| popup.window != window) {
            let _ = self.destroy_window(active.window);
        }
        for parent in parents.into_iter().rev().flatten().filter(|parent| parent.popup.window != window) {
            let _ = self.destroy_window(parent.popup.window);
        }
    }

    fn return_to_parent_popup(&mut self, popup: Popup) -> Result<bool, Error> {
        let Some(slot) = self.popup_parents.iter().rposition(Option::is_some) else { return Ok(false) };
        let metrics = self.popup_metrics.take();
        self.menu_popup = None;
        if let Err(error) = self.destroy_window(popup.window) {
            self.menu_popup = Some(popup);
            self.popup_metrics = metrics;
            return Err(error);
        }
        let parent = self.popup_parents[slot].take().unwrap();
        if let Err(error) = self.publish_capture(parent.popup.window) {
            self.menu_popup = Some(parent.popup);
            self.popup_metrics = parent.metrics;
            self.end_menu();
            return Err(error);
        }
        self.capture = Some(parent.popup.window);
        self.capture_mode = 2;
        self.menu_popup = Some(parent.popup);
        self.popup_metrics = parent.metrics;
        Ok(true)
    }

    fn open_nested_popup(
        &mut self, popup: Popup, position: u32, display: MenuDisplay<'_, '_>,
    ) -> Result<bool, Error> {
        let Some(menu) = self.enabled_popup(popup.menu, position) else { return Ok(false) };
        let Some(cell) = self.popup_cells(popup.menu)
            .find_map(|(index, cell, _, _)| (index == position).then_some(cell)) else { return Ok(false) };
        if cell.is_empty() {
            return Ok(false);
        }
        self.select_popup_item(popup, Some(position))?;
        let flags = position as i32 | if popup.bar_item.is_none() { 1 << 16 } else { 0 };
        self.send_message(popup.owner, WM_INITMENUPOPUP, menu.raw(), flags)?;
        self.sync_shared_system_menu_structure(popup.menu)?;
        let Some(parent) = self.menu_popup.filter(|parent| parent.window == popup.window
            && parent.selected.is_some_and(|selected| self.enabled_popup(parent.menu, selected) == Some(menu)))
        else { return Ok(true) };
        if self.capture != Some(parent.window) {
            return Ok(true);
        }
        let frame = self.get_window_rect(parent.window)?;
        let anchor = Rect::new(frame.left + cell.left, frame.top + cell.top,
            frame.left + cell.right, frame.top + cell.bottom);
        self.show_menu_popup(parent.owner, menu, parent.bar_item, anchor, Some(parent), display)?;
        Ok(true)
    }

    fn invalidate_tracked_bar(&mut self, owner: WindowHandle) {
        if let Ok(window) = self.window_mut(owner) {
            window.non_client_dirty = true;
            self.new_message = true;
        }
    }

    pub(crate) fn cancel_unavailable_menu(&mut self) {
        if self.menu_popup.is_some_and(|popup| {
            self.capture != Some(popup.window)
                || !self.is_window_content_displayed(popup.owner)
                || !self.is_input_enabled(popup.owner)
                || !self.is_window_content_displayed(popup.window)
                || !self.is_input_enabled(popup.window)
        }) {
            self.end_menu();
        }
    }

    fn enabled_popup(&self, menu: MenuHandle, position: u32) -> Option<MenuHandle> {
        let item = self
            .popup_item_at_index(menu, position)
            .ok()??;
        if item.availability == MenuAvailability::Enabled {
            item.kind.popup()
        } else {
            None
        }
    }

    fn popup_cells(
        &self,
        menu: MenuHandle,
    ) -> impl Iterator<Item = (u32, Rect, MenuItem<'_>, MenuBreak)> {
        let metrics = self.popup_metrics_for_menu(menu);
        let cached = self.menus.frozen_menu_cells(Some(menu));
        self.layout_popup_cells(menu, metrics, cached)
    }

    pub(crate) fn snapshot_open_popup_cells(&self, menu: MenuHandle) -> Option<[Rect; MAX_ITEMS]> {
        if !self.menu_popup.is_some_and(|popup| popup.is_dropdown() && popup.menu == menu)
            && !self.popup_parents.iter().flatten().any(|parent| parent.popup.menu == menu)
        {
            return None;
        }
        let mut cells = [Rect::default(); MAX_ITEMS];
        for (index, rect, _, _) in self.popup_cells(menu) {
            cells[index as usize] = rect;
        }
        Some(cells)
    }

    pub(crate) fn update_edited_menu_tracking(
        &mut self, menu: MenuHandle, len: usize, index: usize, inserting: bool, deleting: bool,
    ) {
        let Some(mut popup) = self.menu_popup else { return };
        let index = index as u32;
        let shift = |position: u32| {
            if inserting && index <= position {
                Some(position + 1)
            } else if deleting && index == position {
                None
            } else {
                Some(position - u32::from(deleting && index < position))
            }
        };
        for slot in 0..self.popup_parents.len() {
            let Some(parent) = self.popup_parents[slot].as_ref().filter(|parent| parent.popup.menu == menu)
            else { continue };
            let child = self.popup_parents.get(slot + 1).and_then(Option::as_ref)
                .map_or(popup.menu, |next| next.popup.menu);
            let selected = parent.popup.selected.and_then(shift)
                .filter(|&position| self.enabled_popup(menu, position) == Some(child));
            if selected.is_none() {
                self.end_menu();
                return;
            }
            let parent = self.popup_parents[slot].as_mut().unwrap();
            parent.popup.selected = selected;
            if let Some(metrics) = parent.metrics.as_mut() {
                crate::menus::edit_cached_menu_slots(&mut metrics.items, len, index as usize, inserting, deleting);
            }
            let window = parent.popup.window;
            let _ = self.invalidate_rect(window, None, true);
        }
        if let Some((root, position)) = popup.bar_item.filter(|&(root, _)| root == menu) {
            let Some(position) = shift(position).filter(|&position| {
                if inserting || deleting || index != position {
                    return true;
                }
                if popup.is_dropdown() {
                    let menu = self.popup_parents[0].as_ref().map_or(popup.menu, |parent| parent.popup.menu);
                    self.enabled_popup(root, position) == Some(menu)
                } else {
                    self.popup_item_at_index(root, position).ok().flatten().is_some_and(|item| {
                        item.availability == MenuAvailability::Enabled && item.kind.command().is_some()
                    })
                }
            }) else {
                self.end_menu();
                return;
            };
            popup.bar_item = Some((root, position));
            self.invalidate_tracked_bar(popup.owner);
        }
        if popup.is_dropdown() && popup.menu == menu {
            popup.selected = popup.selected.and_then(shift).filter(|&position| {
                self.menus.items(Some(menu)).nth(position as usize)
                    .is_some_and(|(item, _)| !item.kind.is_separator())
            });
            if let Some(metrics) = &mut self.popup_metrics {
                crate::menus::edit_cached_menu_slots(
                    &mut metrics.items, len, index as usize, inserting, deleting,
                );
            }
            // Tracking holds a live popup window, so invalidating its client cannot fail.
            let _ = self.invalidate_rect(popup.window, None, true);
        }
        self.menu_popup = Some(popup);
    }

    fn measure_popup_items(
        &self, menu: MenuHandle, display: MenuDisplay<'_, '_>,
    ) -> Result<Option<PopupMetrics>, Error> {
        let Some((gdi, dc)) = display else { return Ok(None) };
        if !gdi.has_system_font() && gdi.selected_font_handle(dc)?.is_none() {
            return Ok(None);
        }
        let mut items = [PopupItemMetrics::default(); MAX_ITEMS];
        let shortcut_gap = crate::buffered_text_extent(gdi, dc, b"0")?.x.max(0);
        for ((item, _), size) in self.menus.items(Some(menu)).zip(&mut items) {
            if item.kind.is_separator() {
                size.height = CHECKMARK.len() as i32;
                continue;
            }
            let extent = item.kind.bitmap().map(|bitmap| bitmap.size)
                .map_or_else(|| item.content_extent(gdi, dc), Ok)?;
            let shortcut = item.label_parts().1;
            size.height = extent.y;
            size.prefix = extent.x.max(0).saturating_add(MENU_CHECK_WIDTH);
            if !shortcut.is_empty() {
                let width = crate::buffered_text_extent(gdi, dc, shortcut)?.x.max(0);
                size.suffix = width.saturating_add(shortcut_gap);
            }
        }
        Ok(Some(PopupMetrics { items, shortcut_gap }))
    }

    fn layout_popup_cells<'a>(
        &'a self,
        menu: MenuHandle,
        metrics: Option<&'a PopupMetrics>,
        cached: Option<&'a [Rect; MAX_ITEMS]>,
    ) -> impl Iterator<Item = (u32, Rect, MenuItem<'a>, MenuBreak)> {
        let mut items = self.menus.items(Some(menu)).enumerate();
        let (mut left, mut top, mut right) = (0_i32, 0_i32, 0_i32);
        core::iter::from_fn(move || {
            let (index, (item, break_before)) = items.next()?;
            if let Some(cells) = cached {
                return Some((index as u32, cells[index], item, break_before));
            }
            let widths = |index, item| match metrics {
                Some(metrics) => {
                    let size: PopupItemMetrics = metrics.items[index];
                    (size.prefix, size.suffix)
                }
                None => popup_item_widths(item),
            };
            if index == 0 || break_before != MenuBreak::None {
                if break_before != MenuBreak::None {
                    let preceding = match (index, metrics.is_some()) {
                        (0, true) => MENU_CHECK_WIDTH,
                        (0, false) => CELL_WIDTH,
                        _ => right,
                    };
                    left = preceding.saturating_add(COLUMN_GAP);
                }
                let (prefix, suffix) = items.clone()
                    .take_while(|(_, (_, next_break))| *next_break == MenuBreak::None)
                    .map(|(index, (item, _))| widths(index, item))
                    .fold(widths(index, item), |(left, right), (prefix, suffix)| {
                        (left.max(prefix), right.max(suffix))
                    });
                right = left.saturating_add(prefix).saturating_add(suffix);
                if metrics.is_some() {
                    right = right.saturating_add(MENU_CHECK_WIDTH);
                }
                top = 0;
            }
            let height = if let Some(metrics) = metrics {
                metrics.items[index].height
            } else if item.kind.is_separator() {
                CHECKMARK.len() as i32
            } else {
                item.kind.bitmap().map_or(BAR_HEIGHT, |bitmap| bitmap.size.y)
            };
            let bottom = top.saturating_add(height);
            let cell = Rect::new(left, top, right, bottom);
            top = bottom;
            Some((index as u32, cell, item, break_before))
        })
    }

    pub(crate) fn popup_highlight_cell(
        &self, popup: Popup, window: WindowHandle, position: u32,
    ) -> Result<Option<Rect>, Error> {
        if popup.window == window && popup.selected == Some(position) { return Ok(None); }
        let bounds = self.client_screen_rect(window)?;
        Ok(self.popup_cells(popup.menu)
            .find(|(index, _, item, _)| *index == position && !item.kind.is_separator())
            .map(|(_, rect, _, _)| Rect::new(
                bounds.left.saturating_add(rect.left), bounds.top.saturating_add(rect.top),
                bounds.left.saturating_add(rect.right), bounds.top.saturating_add(rect.bottom),
            ).intersection(bounds)))
    }

    pub(crate) fn popup_receives_input(&self, message: &Message) -> bool {
        is_input(message.id) && self.menu_popup.is_some_and(|popup| message.window == Some(popup.window))
    }

    pub(crate) fn dispatch_menu_popup(
        &mut self,
        message: Message,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<bool, Error> {
        let Some(popup) = self.menu_popup else {
            return Ok(false);
        };
        if !popup.is_dropdown() {
            return self.dispatch_bar_command(popup, message, display);
        }
        let root = self.popup_parents[0].as_ref().map_or(popup.menu, |parent| parent.popup.menu);
        self.sync_shared_system_menu_structure(root)?;
        let Some(popup) = self.menu_popup else { return Ok(true) };
        let bounds = self.get_window_rect(popup.window)?;
        let point = message.screen_point;
        let inside = bounds.contains(point) && self.window_from_point(point) == Some(popup.window);
        let menu_display = display.as_ref().map(|(gdi, dc)| (&**gdi, *dc));
        if !inside && matches!(message.id, WM_MOUSEMOVE | WM_LBUTTONDOWN)
            && self.switch_menu_at(popup, point, menu_display)?
        {
            return Ok(true);
        }
        if !inside && matches!(message.id, WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP) {
            if let Some(window) = self.window_from_point(point).filter(|window| {
                self.popup_parents.iter().flatten().any(|parent| parent.popup.window == *window)
            }) {
                while let Some(active) = self.menu_popup.filter(|active| active.window != window) {
                    if !self.return_to_parent_popup(active)? {
                        break;
                    }
                }
                return self.dispatch_menu_popup(message, display);
            }
        }
        let position = if inside {
            let local = Point::new(point.x - bounds.left, point.y - bounds.top);
            self.popup_cells(popup.menu)
                .find_map(|(index, cell, _, _)| cell.contains(local).then_some(index))
        } else {
            None
        };
        match message.id {
            WM_MOUSEMOVE => self.select_popup_item(popup, position)?,
            WM_LBUTTONDOWN if inside => self.select_popup_item(popup, position)?,
            WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
                self.end_menu();
            }
            WM_LBUTTONUP if inside => self.invoke_popup_item(popup, position, display)?,
            WM_CHAR | WM_SYSCHAR => {
                if let Some(next) = self.menu_initial(popup.menu, popup.selected, message.wparam) {
                    self.select_popup_item(popup, Some(next))?;
                }
            }
            WM_LBUTTONUP | WM_RBUTTONUP | WM_KEYUP => {}
            WM_KEYDOWN | WM_SYSKEYDOWN | WM_SYSKEYUP => match menu_key_action(message) {
                MENU_CANCEL => {
                    if !self.return_to_parent_popup(popup)? {
                        self.end_menu();
                    }
                }
                MENU_ENTER | MENU_ALT => self.invoke_popup_item(popup, popup.selected, display)?,
                MENU_LEFT => {
                    if !self.return_to_parent_popup(popup)? {
                        self.move_popup_horizontal(popup, false, menu_display)?;
                    }
                }
                MENU_RIGHT => {
                    let opened = match popup.selected {
                        Some(position) => self.open_nested_popup(popup, position, menu_display)?,
                        None => false,
                    };
                    if !opened {
                        self.move_popup_horizontal(popup, true, menu_display)?;
                    }
                }
                action @ (MENU_UP | MENU_DOWN) => {
                    let items = self.menus.items(Some(popup.menu)).enumerate().filter_map(|(index, (item, _))| {
                        (!item.kind.is_separator()).then_some(index as u32)
                    });
                    let position = if action == MENU_UP {
                        items
                            .clone()
                            .filter(|&index| popup.selected.is_some_and(|current| index < current))
                            .last()
                            .or_else(|| items.last())
                    } else {
                        items
                            .clone()
                            .find(|&index| popup.selected.is_none_or(|current| index > current))
                            .or_else(|| items.into_iter().next())
                    };
                    self.select_popup_item(popup, position)?;
                }
                _ => {}
            },
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn switch_menu_at(
        &mut self, popup: Popup, point: Point, display: MenuDisplay<'_, '_>,
    ) -> Result<bool, Error> {
        if self.system_menu_at(popup.owner, point) {
            return self.switch_system_box(popup, display);
        }
        match self.menu_bar_item_at(popup.owner, point)? {
            Some(next) => self.switch_bar_item(popup, next, display),
            None => Ok(false),
        }
    }

    fn switch_system_box(&mut self, popup: Popup, display: MenuDisplay<'_, '_>) -> Result<bool, Error> {
        if popup.bar_item.is_none() || self.window(popup.owner)?.parent != WindowHandle::DESKTOP
            || self.system_menu_cell(popup.owner)?.is_none()
        {
            return Ok(false);
        }
        if self.end_menu() {
            self.open_system_popup(popup.owner, false, display)?;
        }
        Ok(true)
    }

    fn switch_bar_item(
        &mut self, popup: Popup, next: u32, display: MenuDisplay<'_, '_>,
    ) -> Result<bool, Error> {
        if popup.bar_item.is_none() && self.window(popup.owner)?.parent != WindowHandle::DESKTOP {
            return Ok(false);
        }
        let Some(root) = self.get_menu(popup.owner)? else {
            return Ok(false);
        };
        if popup.bar_item == Some((root, next)) {
            return Ok(false);
        }
        let item = self.menu_item(root, MenuSelector::Position(next))?;
        if item.availability != MenuAvailability::Enabled || item.kind.is_separator() {
            return Ok(false);
        }
        if self.end_menu() && self.can_open_popup(popup.owner)
            && self.get_menu(popup.owner).ok().flatten() == Some(root)
        {
            self.open_bar_item(popup.owner, next, display)?;
        }
        Ok(true)
    }

    fn move_popup_horizontal(
        &mut self, popup: Popup, right: bool, display: MenuDisplay<'_, '_>,
    ) -> Result<(), Error> {
        let current_cell = self.popup_cells(popup.menu)
            .find(|(index, _, _, _)| Some(*index) == popup.selected)
            .map(|(_, rect, _, _)| rect);
        if let Some(current) = current_cell {
            let adjacent = self.popup_cells(popup.menu)
                .filter(|(_, rect, item, _)| {
                    !item.kind.is_separator()
                        && if right { rect.left > current.left } else { rect.left < current.left }
                })
                .min_by_key(|(_, rect, _, _)| {
                    (rect.left.abs_diff(current.left), rect.top.abs_diff(current.top))
                })
                .map(|(index, _, _, _)| index);
            if adjacent.is_some() {
                return self.select_popup_item(popup, adjacent);
            }
        }

        if self.popup_parents[0].is_some()
            || self.window(popup.owner)?.parent != WindowHandle::DESKTOP && popup.bar_item.is_none()
        {
            return Ok(());
        }
        // The system box precedes all numbered application items.
        let current = popup.bar_item.map_or(0, |(_, index)| index + 1);
        let root = self.get_menu(popup.owner)?;
        let has_system_box = current != 0 && self.window(popup.owner)?.parent == WindowHandle::DESKTOP
            && self.system_menu_cell(popup.owner)?.is_some();
        let candidates = has_system_box.then_some(0).into_iter().chain(
            self.menus.items(root).enumerate().filter_map(|(index, (item, _))| {
                let slot = index as u32 + 1;
                (slot != current && item.availability == MenuAvailability::Enabled && !item.kind.is_separator())
                    .then_some(slot)
            }),
        );
        let next = if right {
            candidates.min_by_key(|&slot| (slot < current, slot))
        } else {
            candidates.min_by_key(|&slot| (slot > current, core::cmp::Reverse(slot)))
        };
        match next {
            Some(0) => { self.switch_system_box(popup, display)?; }
            Some(slot) => { self.switch_bar_item(popup, slot - 1, display)?; }
            None => {}
        }
        Ok(())
    }

    fn dispatch_bar_command(
        &mut self,
        tracking: Popup,
        message: Message,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<bool, Error> {
        let Some((root, selected)) = tracking.bar_item else {
            return Ok(false);
        };
        let position = if matches!(message.id, WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP) {
            self.menu_bar_item_at(tracking.owner, message.screen_point)?
        } else {
            None
        };
        let menu_display = display.as_ref().map(|(gdi, dc)| (&**gdi, *dc));
        match message.id {
            WM_MOUSEMOVE | WM_LBUTTONDOWN => {
                if !self.switch_menu_at(tracking, message.screen_point, menu_display)?
                    && position.is_none() && message.id == WM_LBUTTONDOWN
                {
                    self.end_menu();
                }
            }
            WM_LBUTTONUP if position == Some(selected) => self.invoke_popup_item(tracking, Some(selected), display)?,
            WM_LBUTTONUP | WM_RBUTTONDOWN => { self.end_menu(); }
            WM_KEYDOWN | WM_SYSKEYDOWN | WM_SYSKEYUP => match menu_key_action(message) {
                MENU_ENTER | MENU_ALT => self.invoke_popup_item(tracking, Some(selected), display)?,
                MENU_CANCEL => { self.end_menu(); }
                action @ (MENU_LEFT | MENU_RIGHT) => {
                    self.move_popup_horizontal(tracking, action == MENU_RIGHT, menu_display)?;
                }
                _ => {}
            },
            WM_CHAR | WM_SYSCHAR => {
                if let Some(next) = self.menu_initial(root, Some(selected), message.wparam) {
                    self.switch_bar_item(tracking, next, menu_display)?;
                }
            }
            WM_KEYUP | WM_RBUTTONUP => {}
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn menu_initial(&self, menu: MenuHandle, current: Option<u32>, character: u32) -> Option<u32> {
        let key = crate::fold_window_caption_byte(u8::try_from(character).ok()?);
        self.menus.items(Some(menu)).enumerate().filter_map(|(index, (item, _))| {
            if item.kind.bitmap().is_some() || item.kind.is_separator() {
                return None;
            }
            let initial = item.label.iter().copied().find(|&byte| byte != b' ')?;
            (crate::fold_window_caption_byte(initial) == key).then_some(index as u32)
        }).min_by_key(|&index| (current.is_some_and(|current| index <= current), index))
    }

    fn select_popup_item(&mut self, popup: Popup, position: Option<u32>) -> Result<(), Error> {
        let selected = position.filter(|&index| {
            self.popup_item_at_index(popup.menu, index)
                .ok().flatten().is_some_and(|item| !item.kind.is_separator())
        });
        if popup.selected != selected {
            self.menu_popup.as_mut().unwrap().selected = selected;
            self.invalidate_rect(popup.window, None, true)?;
        }
        Ok(())
    }

    fn invoke_popup_item(
        &mut self,
        popup: Popup,
        position: Option<u32>,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        if let Some(position) = position {
            let Some(item) = self.popup_item_at_index(popup.menu, position)? else { return Ok(()) };
            if item.availability == MenuAvailability::Enabled {
                if item.kind.popup().is_some() && popup.is_dropdown() {
                    let menu_display = display.as_ref().map(|(gdi, dc)| (&**gdi, *dc));
                    self.open_nested_popup(popup, position, menu_display)?;
                    return Ok(());
                }
                if let Some(command) = item.kind.command() {
                    if !self.end_menu() {
                        return Ok(());
                    }
                    let id = if popup.bar_item.is_some() {
                        WM_COMMAND
                    } else {
                        WM_SYSCOMMAND
                    };
                    let message = self.stamp(Message::window(popup.owner, id, command, 0));
                    self.dispatch_local_message(message, display)?;
                }
            }
        }
        Ok(())
    }

    pub(crate) fn render_menu_popup(
        &self,
        popup: Popup,
        bounds: Rect,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
    ) -> Result<(), dcpu32_gdi::Error> {
        let background = self.get_sys_color(crate::COLOR_MENU);
        let ink = self.get_sys_color(crate::COLOR_MENUTEXT);
        let frame = self.get_sys_color(crate::COLOR_WINDOWFRAME);
        gdi.set_background_mode(dc, BackgroundMode::Transparent)?;
        gdi.set_background_color(dc, background)?;
        gdi.fill_solid_rect(dc, bounds, background)?;
        let metrics = self.popup_metrics_for_menu(popup.menu);
        let shared_items = self.shared_system_menu_order(popup.menu).ok().flatten();
        let mut shortcut_offset = None;
        for (index, layout, mut item, break_before) in self.popup_cells(popup.menu) {
            if layout == Rect::default() {
                continue;
            }
            let mut highlighted = self.menu_item_highlighted(popup.menu, index);
            if let Some(slot) = self.shared_system_menu_slot(popup.menu, index) {
                if let Some(items) = &shared_items {
                    let Some(entry) = items.iter().flatten().find(|entry| entry.id as usize == slot) else {
                        continue;
                    };
                    item.apply_shared_flags(entry.item.flags);
                    let Some(kind) = self.system_popup_item_kind(popup.menu, index, entry.item, slot) else {
                        continue;
                    };
                    item.kind = kind;
                    item.label = entry.item.label(slot);
                    highlighted = entry.item.flags & crate::MF_HILITE != 0;
                }
            }
            if index == 0 || break_before != MenuBreak::None {
                let column = core::iter::once(item).chain(
                    self.menus.items(Some(popup.menu)).skip(index as usize + 1)
                        .take_while(|(_, br)| *br == MenuBreak::None).map(|(item, _)| item)
                );
                shortcut_offset = if let Some(metrics) = metrics {
                    let mut prefix = 0;
                    let mut has_shortcut = false;
                    for (size, _) in metrics.items[index as usize..].iter().zip(column) {
                        prefix = prefix.max(size.prefix);
                        has_shortcut |= size.suffix != 0;
                    }
                    has_shortcut.then_some((prefix.saturating_sub(MENU_CHECK_WIDTH), metrics.shortcut_gap))
                } else if column.clone().any(|entry| !entry.label_parts().1.is_empty()) {
                    let prefix = column.map(|entry| entry.content_extent(gdi, dc).map(|size| size.x))
                        .try_fold(0, |width: i32, value| value.map(|v| width.max(v)))?;
                    // OEM measures the single digit at USER.367 for the shortcut gap.
                    Some((prefix, crate::buffered_text_extent(gdi, dc, b"0")?.x))
                } else { None };
            }
            if break_before == MenuBreak::Divider {
                let divider = Rect::new(layout.left - COLUMN_GAP, 0, layout.left, bounds.bottom)
                    .intersection(bounds);
                if !divider.is_empty() {
                    gdi.fill_solid_rect(dc, divider, frame)?;
                }
            }
            let cell = layout.intersection(bounds);
            if cell.is_empty() {
                continue;
            }
            let top = layout.top;
            let text_inset = if metrics.is_some() { MENU_CHECK_WIDTH } else { PADDING + CELL_WIDTH };
            if item.kind.is_separator() {
                let y = top + (layout.bottom - top) / 2;
                let line = Rect::new(cell.left, y, cell.right, y.saturating_add(1)).intersection(cell);
                if !line.is_empty() {
                    gdi.fill_solid_rect(dc, line, frame)?;
                }
                continue;
            }
            let selected = popup.selected == Some(index) || highlighted;
            if item.checked {
                let center = top + (layout.bottom - top - CHECKMARK.len() as i32).max(0) / 2;
                for (row, bits) in CHECKMARK.iter().enumerate() {
                    let y = center + row as i32;
                    for column in 0..MENU_CHECK_WIDTH {
                        if bits & (0x8000 >> column) == 0 {
                            let x = layout.left + column;
                            let pixel = Rect::new(x, y, x + 1, y + 1).intersection(cell);
                            if !pixel.is_empty() {
                                gdi.fill_solid_rect(dc, pixel, ink)?;
                            }
                        }
                    }
                }
            }
            let arrow = item.kind.popup().map(|_| Point::new(layout.right - CELL_WIDTH - PADDING, top));
            self.render_menu_content(gdi, dc, item, cell, Point::new(layout.left.saturating_add(text_inset), top), arrow, shortcut_offset)?;
            if selected {
                gdi.pat_blt(dc, cell, Rop3::DSTINVERT)?;
            }
        }
        Ok(())
    }
}
