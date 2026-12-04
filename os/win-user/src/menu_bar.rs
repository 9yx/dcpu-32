use dcpu32_gdi::{BackgroundMode, ColorRef, DcHandle, Error as GdiError, Gdi, Object, Rop3};

use crate::{
    menus::{MenuBarSizes, Menus, MAX_ITEMS},
    Error, GrayString, MenuBreak, MenuHandle, MenuItem, MenuSelector,
    Point, Rect, User, Window, WindowHandle, COLOR_MENU, COLOR_MENUTEXT, COLOR_WINDOWFRAME,
    GRAY_PATTERN, SIZEFULLSCREEN, SIZENORMAL, WM_COMMAND, WM_MOVE, WM_SIZE,
};

pub(crate) const BAR_HEIGHT: i32 = 18;
pub(crate) const CELL_WIDTH: i32 = 8;
pub(crate) const PADDING: i32 = 5;
// CDMAGDA.DRV RT_BITMAP 0x7ff8, loaded into DS:041C by USER 04:042A.
pub(crate) const MENU_CHECK_WIDTH: i32 = 16;
pub(crate) const MENU_CHECK_HEIGHT: i32 = 16;
// CDMAGDA.DRV OEMBIN 1, word 9, loaded into DS:044E at USER 04:0351.
pub(crate) const OEM_MENU_BOTTOM_MARGIN: i32 = 1;
const SYSTEM_BOX_WIDTH: i32 = 20;

#[derive(Clone, Copy)]
pub(crate) struct PendingMenuLayout {
    pub(crate) frame_size: Point,
    pub(crate) height: i32,
    pub(crate) apply_on_show: bool,
    pub(crate) use_cached_cells: bool,
}

pub(crate) fn rect_size(rect: Rect) -> Point {
    Point::new(rect.right - rect.left, rect.bottom - rect.top)
}

impl<'a> MenuItem<'a> {
    pub(crate) fn label_parts(self) -> (&'a [u8], &'a [u8]) {
        let label = &self.label[..crate::menu_character_index(self.label, 0) as usize];
        let tab = crate::menu_character_index(label, 9) as usize;
        (&label[..tab], label.get(tab + 1..).unwrap_or_default())
    }

    /// USER.364 measures the menu caption before its shortcut or returns the bitmap size.
    pub fn content_extent(self, gdi: &Gdi<'_>, dc: DcHandle) -> Result<Point, GdiError> {
        if let Some(bitmap) = self.kind.bitmap() {
            return match bitmap.source {
                crate::menus::MenuBitmapSource::Local(handle) => {
                    crate::MenuBitmap::new(gdi, handle).map(|bitmap| bitmap.size)
                        .map_err(|_| GdiError::InvalidHandle)
                }
                _ => Ok(bitmap.size),
            };
        }
        let metrics = gdi.text_metrics(dc)?;
        let height = i32::try_from(u64::from(metrics.height) + u64::from(metrics.external_leading))
            .map_err(|_| GdiError::Overflow)?;
        Ok(Point::new(crate::buffered_text_extent(gdi, dc, self.label_parts().0)?.x, height))
    }

    fn bar_width(self) -> i32 {
        self.kind.bitmap().map_or_else(|| self.label_parts().0.len() as i32 * CELL_WIDTH + 2 * PADDING, |bitmap| bitmap.size.x.saturating_add(MENU_CHECK_WIDTH))
    }
}

#[inline(never)]
fn render_menu_bitmap(
    gdi: &mut Gdi<'_>,
    dc: DcHandle,
    handle: dcpu32_gdi::BitmapHandle,
    destination: Rect,
) -> Result<(), dcpu32_gdi::Error> {
    if destination.is_empty() {
        return Ok(());
    }
    let source = gdi.create_compatible_dc()?;
    // OEM 02:025A skips an unselectable bitmap. After BitBlt it also
    // returns success regardless of the driver's copy result (02:02C2).
    if gdi.select_bitmap(source, handle).is_ok() {
        let _ = gdi.bit_blt(dc, destination, source, Point::default(), Rop3::SRCCOPY);
    }
    gdi.delete_dc(source)
}

impl Window {
    fn use_cached_menu_cells(&self, frame: Rect) -> bool {
        self.pending_menu_layout.is_some_and(|layout| {
            layout.use_cached_cells && layout.frame_size == rect_size(frame)
        })
    }

    pub(crate) fn snapshot_menu_bar_cells(&self, frame: Rect, menus: &Menus) -> [Rect; MAX_ITEMS] {
        let mut cells = [Rect::default(); MAX_ITEMS];
        let width = frame.right - frame.left;
        for (index, rect, _) in menus.bar_items(
            self.menu, self.system_box_width(width), width, self.use_cached_menu_cells(frame),
        ) {
            cells[index as usize] = rect;
        }
        cells
    }

    pub(crate) fn menu_layout_applies_on_show(&self) -> bool {
        self.pending_menu_layout.is_some_and(|layout| layout.apply_on_show)
    }

    pub(crate) fn finish_deferred_menu_layout(&mut self) {
        if self.menu_layout_applies_on_show() {
            self.pending_menu_layout = None;
        }
    }

    pub(crate) fn menu_bar_height_at(&self, rect: Rect, menus: &Menus) -> i32 {
        if let Some(layout) = self.pending_menu_layout.filter(|layout| layout.frame_size == rect_size(rect)) {
            return layout.height;
        }
        self.current_menu_bar_height_at(rect, menus)
    }

    pub(crate) fn current_menu_bar_height_at(&self, rect: Rect, menus: &Menus) -> i32 {
        if self.menu.is_some() || self.system_menu_enabled {
            let width = rect.right - rect.left;
            let items = menus.bar_items(self.menu, self.system_box_width(width), width, false);
            let height = items.map(|(_, cell, _)| cell.bottom).max().unwrap_or_default();
            let height = if menus.has_measured_menu_bar(self.menu) {
                let min_row = if self.system_menu_enabled { BAR_HEIGHT - OEM_MENU_BOTTOM_MARGIN } else { 0 };
                height.max(min_row).saturating_add(OEM_MENU_BOTTOM_MARGIN)
            } else {
                height.max(BAR_HEIGHT)
            };
            height.min(rect.bottom - rect.top)
        } else {
            0
        }
    }

    fn system_box_width(&self, width: i32) -> i32 {
        if self.system_menu_enabled {
            width.min(SYSTEM_BOX_WIDTH)
        } else {
            0
        }
    }
}

impl Menus {
    fn bar_items(
        &self,
        menu: Option<MenuHandle>,
        mut left: i32,
        width: i32,
        use_cache: bool,
    ) -> impl Iterator<Item = (u32, Rect, MenuItem<'_>)> {
        let mut top = 0_i32;
        let measured_bar = self.has_measured_menu_bar(menu);
        let mut row_height = if left > 0 && !measured_bar { BAR_HEIGHT } else { 0 };
        let cached = use_cache.then(|| self.frozen_menu_cells(menu)).flatten();
        self.menu_bar_items(menu).enumerate().map(move |(index, (item, break_before, measured))| {
            if let Some(cells) = cached {
                return (index as u32, cells[index], item);
            }
            let size = measured.unwrap_or_else(|| {
                let height = item.kind.bitmap().map_or(BAR_HEIGHT, |bitmap| {
                    BAR_HEIGHT.max(bitmap.size.y.saturating_add(1))
                });
                Point::new(item.bar_width(), height)
            });
            let Point { x: item_width, y: height } = size;
            let can_wrap = if measured_bar { index != 0 } else { left > 0 };
            if break_before != MenuBreak::None || (can_wrap && left.saturating_add(item_width) > width) {
                let preceding_height = if row_height == 0 { height } else { row_height };
                top = top.saturating_add(preceding_height);
                row_height = 0;
                left = 0;
            }
            row_height = row_height.max(height);
            let right = left.saturating_add(item_width);
            let rect = Rect::new(left.min(width), top, right.min(width), top.saturating_add(height));
            left = if measured_bar { right } else { right.min(width) };
            (index as u32, rect, item)
        })
    }
}

impl User {
    pub(crate) fn freeze_menu_bar_height(&mut self, window: WindowHandle) -> Result<(), Error> {
        let node = self.window(window)?;
        let area = node.frame_content_bounds(node.rect);
        let layout = PendingMenuLayout {
            frame_size: rect_size(area), height: node.menu_bar_height_at(area, &self.menus),
            apply_on_show: false,
            use_cached_cells: false,
        };
        let node = self.window_mut(window)?;
        node.pending_menu_layout.get_or_insert(layout);
        Ok(())
    }

    pub(crate) fn with_measured_menu_bar<T>(
        &mut self,
        window: WindowHandle,
        measurement: Option<(MenuHandle, MenuBarSizes)>,
        apply: impl FnOnce(&mut Self) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let Some((menu, sizes)) = measurement else { return apply(self) };
        let pending = self.window(window)?.pending_menu_layout;
        if self.get_menu(window)? == Some(menu) {
            self.freeze_menu_bar_height(window)?;
        }
        let previous = self.menus.replace_bar_sizes(menu, sizes)?;
        let result = apply(self);
        if result.is_err() {
            let _ = self.menus.replace_bar_sizes(menu, previous);
            if let Ok(node) = self.window_mut(window) {
                node.pending_menu_layout = pending;
            }
        }
        result
    }

    #[inline(never)]
    pub(crate) fn commit_menu_layout(
        &mut self,
        window: WindowHandle,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        self.check_client_layout_change(window)?;
        if self.is_iconic(window) || self.window(window)?.class.is_none() {
            let pending = self.window_mut(window)?.pending_menu_layout.take();
            if let Err(error) = self.validate_child_geometry(window) {
                self.window_mut(window)?.pending_menu_layout = pending;
                return Err(error);
            }
            if pending.is_some() {
                self.invalidate_desktop();
            }
            return Ok(());
        }
        let outer = self.get_window_rect(window)?;
        let pending = self.window_mut(window)?.pending_menu_layout.take();
        let default = self.window(window)?.default_client_bounds_at(outer, &self.menus);
        self.window_mut(window)?.pending_menu_layout = pending;
        let client = self.request_client_override_with_default(window, outer, default)?;
        if self.get_window_rect(window)? != outer {
            return Ok(());
        }
        let node = self.window(window)?;
        let (pending, old_client) = (node.pending_menu_layout, node.client_override);
        if pending.is_none() && client == old_client {
            return Ok(());
        }
        let mut source = display.as_ref().and_then(|(_, dc)| self.capture_client_pixels(window, *dc).ok());
        let node = self.window_mut(window)?;
        node.pending_menu_layout = None;
        node.client_override = client;
        if let Err(error) = self.validate_child_geometry(window) {
            let node = self.window_mut(window)?;
            node.pending_menu_layout = pending;
            node.client_override = old_client;
            return Err(error);
        }
        self.invalidate_desktop();
        if let (Some(source), Some((gdi, dc))) = (&mut source, display) {
            // A failed copy leaves the client eligible for an ordinary repaint.
            let _ = self.preserve_client_pixels(window, source, gdi, dc, None);
        }
        Ok(())
    }

    pub(crate) fn notify_menu_layout(&mut self, window: WindowHandle) -> Result<(), Error> {
        let node = self.window(window)?;
        if node.notifying_menu_layout || node.class.is_none() || node.parent != WindowHandle::DESKTOP
            || node.destroying || node.icon_rect.is_some() || !self.is_window_content_displayed(window)
        {
            return Ok(());
        }
        let client = self.client_screen_rect(window)?;
        self.window_mut(window)?.notifying_menu_layout = true;
        self.notify_point(window, WM_MOVE, Point::new(client.left, client.top));
        if self.is_window_content_displayed(window) && !self.is_iconic(window) {
            let client = self.get_client_rect(window)?;
            let mode = if self.is_fullscreen(window) { SIZEFULLSCREEN } else { SIZENORMAL };
            self.notify_point_with_parameter(window, WM_SIZE, mode, rect_size(client));
        }
        if let Ok(node) = self.window_mut(window) {
            node.notifying_menu_layout = false;
        }
        Ok(())
    }

    #[inline(never)]
    pub(crate) fn render_menu_content<'a>(
        &self,
        gdi: &mut Gdi<'a>,
        dc: DcHandle,
        item: MenuItem<'_>,
        cell: Rect,
        origin: Point,
        arrow: Option<Point>,
        shortcut_offset: Option<(i32, i32)>,
    ) -> Result<(), GdiError> {
        let ink = self.get_sys_color(COLOR_MENUTEXT);
        let draw = |gdi: &mut Gdi<'a>, target, origin: Point, clip: Rect, arrow: Option<Point>, color| {
            gdi.set_text_color(target, color)?;
            if let Some(bitmap) = item.kind.bitmap() {
                // USER 02:0278 takes y directly from the menu item's rectangle.
                let left = clip.left.saturating_add(MENU_CHECK_WIDTH);
                let area = Rect::new(
                    left, clip.top,
                    left.saturating_add(bitmap.size.x), clip.top.saturating_add(bitmap.size.y),
                );
                let destination = area.intersection(clip);
                match bitmap.source {
                    crate::menus::MenuBitmapSource::Local(handle) => {
                        return render_menu_bitmap(gdi, target, handle, destination);
                    }
                    source => {
                        self.draw_shared_system_menu_bitmap(source, gdi, target, destination);
                        return Ok(());
                    }
                }
            }
            if item.label.is_empty() && arrow.is_none() {
                return Ok(());
            }
            // USER 02:04F0 adds tmExternalLeading to the row origin.
            let leading = i32::try_from(gdi.text_metrics(target)?.external_leading).map_err(|_| GdiError::Overflow)?;
            let origin = Point::new(origin.x, origin.y.saturating_add(leading));
            if !item.label.is_empty() {
                let label = &item.label[..crate::menu_character_index(item.label, 0) as usize];
                let tab = crate::menu_character_index(label, 9) as usize;
                let backspace = crate::menu_character_index(label, 8) as usize;
                let suffix = label.get(tab + 1..).unwrap_or_default();
                let edge = arrow.map_or(clip.right - PADDING, |point| point.x);
                let (aligned_edge, suffix_x) = if let Some((prefix, gap)) = shortcut_offset {
                    let end = origin.x.saturating_add(prefix);
                    (end, end.saturating_add(gap))
                } else if suffix.is_empty() {
                    (edge, edge)
                } else {
                    let x = edge.saturating_sub(crate::buffered_text_extent(gdi, target, suffix)?.x);
                    (x.saturating_sub(CELL_WIDTH), x)
                };
                if backspace == label.len() {
                    crate::buffered_text_out(gdi, target, origin, &label[..tab])?;
                } else if backspace != 0 {
                    crate::buffered_text_out(gdi, target, origin, &label[..backspace])?;
                    if backspace + 1 < tab {
                        let aligned = &label[backspace + 1..tab];
                        let width = crate::buffered_text_extent(gdi, target, aligned)?.x;
                        crate::buffered_text_out(gdi, target, Point::new(aligned_edge.saturating_sub(width), origin.y), aligned)?;
                    }
                }
                if !suffix.is_empty() {
                    crate::buffered_text_out(gdi, target, Point::new(suffix_x, origin.y), suffix)?;
                }
            }
            if let Some(arrow) = arrow {
                gdi.text_out(target, Point::new(arrow.x, origin.y), b">")?;
            }
            Ok(())
        };

        // OEM 02:00FB compares both availability bits with MF_GRAYED.
        let grayed = item.availability == crate::MenuAvailability::Grayed;
        if grayed {
            let mut workspace = gdi.replace_mono_workspace(None);
            if workspace.is_some() {
                let masked = (|| {
                    let font = gdi.selected_font_handle(dc)?;
                    let brush = gdi.create_solid_brush(ink)?;
                    let size = Point::new(cell.right - cell.left, cell.bottom - cell.top);
                    let local = |point: Point| Point::new(point.x - cell.left, point.y - cell.top);
                    let mut output = |gdi: &mut Gdi<'a>, memory, _: &[u8], _| {
                        if let Some(font) = font {
                            gdi.select_font(memory, font)?;
                        }
                        gdi.set_background_mode(memory, BackgroundMode::Transparent)?;
                        draw(gdi, memory, local(origin), Rect::new(0, 0, size.x, size.y), arrow.map(local), ColorRef::BLACK)?;
                        Ok(true)
                    };
                    let result = self.gray_string(
                        gdi, dc, dc,
                        GrayString { data: &[], count: 1, origin: Point::new(cell.left, cell.top), size, brush: Some(brush) },
                        Some(&mut output), &mut workspace,
                    );
                    let released = gdi.delete_object(Object::Brush(brush));
                    result.and_then(|painted| released.map(|()| painted))
                })();
                let _ = gdi.replace_mono_workspace(workspace);
                match masked {
                    Ok(true) => return Ok(()),
                    Ok(false) | Err(GdiError::Capacity | GdiError::ScratchTooSmall) => (),
                    Err(error) => return Err(error),
                }
            }
        }
        gdi.set_background_color(dc, self.get_sys_color(COLOR_MENU))?;
        draw(gdi, dc, origin, cell, arrow, ink)?;
        if grayed {
            gdi.pattern_mask_blt(dc, cell, GRAY_PATTERN, Rop3::from_index(0xfa))?;
        }
        Ok(())
    }

    pub fn menu_bar_bounds(&self, window: WindowHandle) -> Result<Rect, Error> {
        let mut bounds = self.get_window_rect(window)?;
        let node = self.window(window)?;
        let height = if node.icon_rect.is_some() {
            0
        } else {
            bounds = node.frame_content_bounds(bounds);
            node.menu_bar_height_at(bounds, &self.menus)
        };
        bounds.bottom = bounds.top + height;
        Ok(bounds)
    }

    pub(crate) fn system_menu_cell(
        &self,
        window: WindowHandle,
    ) -> Result<Option<Rect>, Error> {
        let mut bounds = self.menu_bar_bounds(window)?;
        let width = self
            .window(window)?
            .system_box_width(bounds.right - bounds.left);
        bounds.right = bounds.left + width;
        bounds.bottom = bounds.top + BAR_HEIGHT.min(bounds.bottom - bounds.top);
        Ok((!bounds.is_empty()).then_some(bounds))
    }

    pub(crate) fn system_menu_at(&self, window: WindowHandle, screen: Point) -> bool {
        self.system_menu_cell(window)
            .ok()
            .flatten()
            .is_some_and(|cell| cell.contains(screen))
            && self.window_from_point(screen) == Some(window)
    }

    pub fn menu_bar_item_at(
        &self,
        window: WindowHandle,
        screen: Point,
    ) -> Result<Option<u32>, Error> {
        self.window(window)?;
        if self.window_from_point(screen) != Some(window) {
            return Ok(None);
        }
        self.menu_item_in_bar(window, screen)
    }

    fn menu_item_in_bar(
        &self,
        window: WindowHandle,
        screen: Point,
    ) -> Result<Option<u32>, Error> {
        let Some(menu) = self.get_menu(window)? else {
            return Ok(None);
        };
        let bounds = self.menu_bar_bounds(window)?;
        if !bounds.contains(screen) {
            return Ok(None);
        }
        if self.client_screen_rect(window)?.contains(screen) {
            return Ok(None);
        }
        let point = Point::new(screen.x - bounds.left, screen.y - bounds.top);
        let width = bounds.right - bounds.left;
        let node = self.window(window)?;
        Ok(self.menus
            .bar_items(
                Some(menu),
                node.system_box_width(width),
                width,
                node.use_cached_menu_cells(node.frame_content_bounds(node.rect)),
            )
            .find_map(|(index, rect, item)| {
                (rect.contains(point) && !item.kind.is_separator()).then_some(index)
            }))
    }

    pub(crate) fn activate_menu_bar_at(
        &mut self,
        window: WindowHandle,
        screen: Point,
        display: crate::menu_popup::MenuDisplay<'_, '_>,
    ) -> Result<bool, Error> {
        let Some(position) = self.menu_item_in_bar(window, screen)? else {
            return Ok(false);
        };
        let menu = self.get_menu(window)?.ok_or(Error::InvalidMenu)?;
        let item = self.menu_item(menu, MenuSelector::Position(position))?;
        if item.kind.popup().is_some() {
            self.open_menu_popup(window, position, display)?;
        } else if let Some(command) = item.kind.command() {
            if self.initialize_accelerator_menu(window, command)? {
                self.send_message(window, WM_COMMAND, command, 0)?;
            }
        } else {
            return Ok(false);
        }
        Ok(true)
    }

    pub(crate) fn menu_bar_cell(
        &self,
        window: WindowHandle,
        menu: MenuHandle,
        position: u32,
    ) -> Result<Option<Rect>, Error> {
        let bounds = self.menu_bar_bounds(window)?;
        let width = bounds.right - bounds.left;
        let node = self.window(window)?;
        Ok(self.menus
            .bar_items(
                Some(menu),
                node.system_box_width(width),
                width,
                node.menu == Some(menu) && node.use_cached_menu_cells(node.frame_content_bounds(node.rect)),
            )
            .find(|(index, _, _)| *index == position)
            .and_then(|(_, cell, _)| {
                let available = bounds.bottom - bounds.top;
                if cell.top >= available || cell.is_empty() {
                    return None;
                }
                Some(Rect::new(
                    bounds.left + cell.left,
                    bounds.top + cell.top,
                    bounds.left + cell.right,
                    bounds.top + cell.bottom.min(available),
                ))
            }))
    }

    pub(crate) fn render_menu_bar(
        &self,
        window: &Window,
        bounds: Rect,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
    ) -> Result<(), dcpu32_gdi::Error> {
        let background = self.get_sys_color(COLOR_MENU);
        let ink = self.get_sys_color(COLOR_MENUTEXT);
        gdi.set_background_mode(dc, BackgroundMode::Transparent)?;
        gdi.set_background_color(dc, background)?;
        let separator_top = bounds.bottom - OEM_MENU_BOTTOM_MARGIN;
        gdi.fill_device_brush_rect(dc, bounds, background, Point::default())?;
        gdi.fill_device_brush_rect(
            dc,
            Rect { top: separator_top, ..bounds },
            self.get_sys_color(COLOR_WINDOWFRAME),
            Point::default(),
        )?;
        let system_width = window.system_box_width(bounds.right);
        if system_width > 0 {
            let selected = self
                .menu_popup
                .is_some_and(|popup| popup.owner == window.handle && popup.bar_item.is_none());
            if selected {
                gdi.fill_solid_rect(
                    dc,
                    Rect::new(0, 0, system_width, BAR_HEIGHT.min(separator_top)),
                    ink,
                )?;
            }
            if system_width >= 12 && bounds.bottom >= 10 {
                let color = if selected { background } else { ink };
                gdi.fill_solid_rect(dc, Rect::new(4, 6, system_width - 4, 9), color)?;
            }
        }
        let Some(menu) = window.menu else {
            return Ok(());
        };
        let content = Rect { bottom: separator_top, ..bounds };
        let use_cache = window.use_cached_menu_cells(window.frame_content_bounds(window.rect));
        for (index, item_rect, item) in self.menus.bar_items(Some(menu), system_width, bounds.right, use_cache) {
            let cell = item_rect.intersection(content);
            if cell.is_empty() || cell.right - cell.left <= PADDING {
                continue;
            }
            let highlighted = self.menu_item_highlighted(menu, index)
                || self
                    .menu_popup
                    .is_some_and(|popup| popup.bar_item == Some((menu, index)));
            let bitmap = item.kind.bitmap();
            if bitmap.is_none() && item.label.is_empty() {
                continue;
            }
            self.render_menu_content(gdi, dc, item, cell, Point::new(cell.left + PADDING, cell.top), None, None)?;
            if highlighted {
                gdi.pat_blt(dc, cell, Rop3::DSTINVERT)?;
            }
        }
        Ok(())
    }
}
