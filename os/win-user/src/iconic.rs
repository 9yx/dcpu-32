use dcpu32_gdi::{BackgroundMode, ColorRef, DcHandle, Gdi, Rop3};

use crate::windows::origin;
use crate::{
    draw_text, Error, Point, Rect, TextFormat, TextVertical, TileColumn, User, WindowHandle,
    MAX_WINDOWS, SIZEFULLSCREEN, SIZEICONIC, SIZENORMAL, SIZEZOOMHIDE, SIZEZOOMSHOW, WM_MOVE,
    WM_SHOWWINDOW, WM_SIZE,
};

const ICON_WIDTH: i32 = 80;
pub(crate) const ICON_HEIGHT: i32 = 28;
pub(crate) const ICON_GLYPH_WIDTH: i32 = 11;
pub(crate) const ICON_GLYPH_HEIGHT: i32 = 12;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShowWindowMode {
    Hide,
    Open,
    Icon,
    Fullscreen,
    OpenWithoutActivation,
    IconSlot(u8),
    Column(TileColumn),
    /// Open the hidden window in the indicated tiled window's place.
    Swap(WindowHandle),
}

#[derive(Clone, Copy)]
pub(crate) struct Zoom {
    pub(crate) window: WindowHandle,
    pub(crate) normal: Rect,
}

impl User {
    pub fn is_iconic(&self, window: WindowHandle) -> bool {
        self.window(window)
            .is_ok_and(|node| node.icon_rect.is_some())
    }

    pub fn is_fullscreen(&self, window: WindowHandle) -> bool {
        self.zoom.is_some_and(|zoom| zoom.window == window)
    }

    pub(crate) fn visible_fullscreen_window(&self) -> Option<WindowHandle> {
        let zoom = self.zoom?;
        self.window(zoom.window)
            .is_ok_and(|node| node.visible && !node.destroying)
            .then_some(zoom.window)
    }

    /// Apply an application display command and return the previous visibility flag.
    pub fn show_window_mode(
        &mut self,
        window: WindowHandle,
        mode: ShowWindowMode,
    ) -> Result<bool, Error> {
        self.check_application_window(window)?;
        let node = self.window(window)?;
        if node.class.is_none() || node.destroying {
            return Err(Error::InvalidWindow);
        }
        let previous = node.visible;
        let tiled = node.parent == WindowHandle::DESKTOP && !node.popup;
        match mode {
            ShowWindowMode::Hide if !tiled => {
                self.show_window(window, false)?;
            }
            ShowWindowMode::Hide => {}
            ShowWindowMode::Open => self.show_open_window(window, true)?,
            ShowWindowMode::OpenWithoutActivation => self.show_open_window(window, false)?,
            ShowWindowMode::Fullscreen if tiled => self.show_fullscreen(window)?,
            ShowWindowMode::Icon if tiled => {
                self.close_window(window)?;
                self.show_window(window, true)?;
            }
            ShowWindowMode::IconSlot(slot) if tiled => {
                let icon = self.icon_bounds(slot).ok_or(Error::InvalidParameter)?;
                if !self.icon_slot_available(window, icon) {
                    return Err(Error::Capacity);
                }
                self.place_icon(window, icon)?;
                self.show_window(window, true)?;
            }
            ShowWindowMode::Swap(incumbent) if tiled => {
                self.swap_tiled_window(window, incumbent, false)?
            }
            ShowWindowMode::Column(column) if tiled => {
                if !previous {
                    self.open_in_column(window, column, true)?;
                }
            }
            _ => return Err(Error::Unsupported),
        }
        Ok(previous)
    }

    /// Make a tiled window iconic, or hide a popup window.
    pub fn close_window(&mut self, window: WindowHandle) -> Result<bool, Error> {
        self.check_application_window(window)?;
        let node = self.window(window)?;
        if node.class.is_none() || node.destroying {
            return Err(Error::InvalidWindow);
        }
        if node.parent != WindowHandle::DESKTOP || node.icon_rect.is_some() {
            return Ok(false);
        }
        if node.popup {
            return self.show_window(window, false);
        }

        let icon = self.free_icon_bounds(window)?;
        self.place_icon(window, icon)?;
        Ok(true)
    }

    pub(crate) fn swap_tiled_window(
        &mut self,
        replacement: WindowHandle,
        incumbent: WindowHandle,
        from_drag: bool,
    ) -> Result<(), Error> {
        self.check_application_window(incumbent)?;
        let old = self.window(incumbent)?;
        if old.class.is_none() || old.destroying {
            return Err(Error::InvalidWindow);
        }
        if old.popup || old.parent != WindowHandle::DESKTOP {
            return Err(Error::Unsupported);
        }
        let new = self.window(replacement)?;
        let was_visible = new.visible;
        if (was_visible && !(from_drag && new.icon_rect.is_some()))
            || !old.visible
            || old.icon_rect.is_some()
        {
            return Ok(());
        }
        let bounds = old.rect;
        let previous = new.rect;
        let tiled = old.tiled;
        let icon = match new.icon_rect {
            Some(icon) => icon,
            None => self.free_icon_bounds(incumbent)?,
        };
        let zoom = self.zoom.filter(|zoom| zoom.window == incumbent);
        self.validate_window_move(replacement, bounds)?;
        if let Some(zoom) = zoom {
            self.validate_window_move(replacement, zoom.normal)?;
            self.leave_fullscreen(incumbent)?;
            self.zoom = Some(Zoom {
                window: replacement,
                normal: zoom.normal,
            });
        }

        self.window_mut(incumbent)?.icon_rect = Some(icon);
        let new = self.window_mut(replacement)?;
        new.rect = bounds;
        new.tiled = tiled;
        new.visible = true;
        new.icon_rect = None;
        let index = |window| {
            self.order
                .iter()
                .position(|&item| item == Some(window))
                .unwrap()
        };
        let (replacement_index, incumbent_index) = (index(replacement), index(incumbent));
        self.order.swap(replacement_index, incumbent_index);
        self.bring_window_to_top(incumbent)?;
        self.release_unavailable_input();

        if self.is_iconic(incumbent) {
            self.notify_display_size(incumbent, SIZEICONIC);
        }
        if !was_visible
            && self
                .window(replacement)
                .is_ok_and(|node| node.visible && !node.destroying)
        {
            let _ = self.send_message(replacement, WM_SHOWWINDOW, 1, 0);
        }
        if self.window(replacement).is_ok_and(|node| {
            node.visible && !node.destroying && node.icon_rect.is_none() && node.rect == bounds
        }) {
            if origin(previous) != origin(bounds) {
                self.notify_point(replacement, WM_MOVE, origin(bounds));
            }
            self.notify_display_size(
                replacement,
                if self.is_fullscreen(replacement) {
                    SIZEFULLSCREEN
                } else {
                    SIZENORMAL
                },
            );
            self.activate_display_window(replacement)?;
        }
        Ok(())
    }

    pub(crate) fn place_icon(
        &mut self,
        window: WindowHandle,
        icon: Rect,
    ) -> Result<(), Error> {
        let mut layout = self.tiled_removal(window)?;
        let previous_zoom = self
            .visible_fullscreen_window()
            .filter(|&owner| owner == window);
        self.leave_fullscreen(window)?;
        let was_iconic = self.is_iconic(window);
        self.window_mut(window)?.icon_rect = Some(icon);
        if let Some(layout) = &mut layout {
            layout.commit(self);
        }
        self.bring_window_to_top(window)?;
        self.release_unavailable_input();
        if previous_zoom.is_some() {
            self.notify_zoom_change(previous_zoom);
        }
        if !was_iconic && self.is_iconic(window) {
            self.notify_display_size(window, SIZEICONIC);
        }
        if let Some(layout) = &layout {
            layout.notify(self);
        }
        Ok(())
    }

    /// Restore an iconic window to its retained bounds and show it.
    pub fn open_icon(&mut self, window: WindowHandle) -> Result<bool, Error> {
        self.check_application_window(window)?;
        let node = self.window(window)?;
        if node.destroying {
            return Err(Error::InvalidWindow);
        }
        if node.icon_rect.is_none() {
            return Ok(false);
        }
        self.show_open_window(window, true)?;
        Ok(true)
    }

    fn show_open_window(&mut self, window: WindowHandle, activate: bool) -> Result<(), Error> {
        let node = self.window(window)?;
        if node.tiled && (!node.visible || node.icon_rect.is_some()) {
            return self.reopen_tiled_window(window, activate);
        }
        let top_level = node.parent == WindowHandle::DESKTOP;
        if top_level && !node.popup {
            if let Some(zoom) = self.zoom {
                self.restore_fullscreen(zoom.window)?;
            }
        }
        if !self.is_window(window) {
            return Ok(());
        }
        let was_iconic = self.window_mut(window)?.icon_rect.take().is_some();
        if was_iconic || activate && top_level {
            self.bring_window_to_top(window)?;
        }
        self.show_window(window, true)?;
        if was_iconic && !self.is_iconic(window) && !self.is_fullscreen(window) {
            self.notify_display_size(window, SIZENORMAL);
        }
        if activate && top_level {
            self.activate_display_window(window)?;
        }
        Ok(())
    }

    pub(crate) fn activate_display_window(
        &mut self,
        window: WindowHandle,
    ) -> Result<(), Error> {
        if self.is_window_visible(window)
            && self.is_window_enabled(window)
            && !self.is_iconic(window)
        {
            self.set_active_window(Some(window))?;
        }
        Ok(())
    }

    fn show_fullscreen(&mut self, window: WindowHandle) -> Result<(), Error> {
        if self.is_fullscreen(window) {
            self.show_window(window, true)?;
            return self.activate_display_window(window);
        }
        let node = self.window(window)?;
        if node.tiled && (!node.visible || node.icon_rect.is_some()) {
            self.reopen_tiled_window(window, false)?;
        }
        let bounds = self.get_client_rect(WindowHandle::DESKTOP)?;
        self.validate_window_move(window, bounds)?;
        if let Some(zoom) = self.zoom {
            self.restore_fullscreen(zoom.window)?;
            self.validate_window_move(window, bounds)?;
        }
        if self.is_fullscreen(window) {
            return Ok(());
        }
        if self.zoom.is_some() {
            return Err(dcpu32_gdi::Error::InUse.into());
        }
        let node = self.window_mut(window)?;
        if node.destroying {
            return Err(Error::InvalidWindow);
        }
        let normal = core::mem::replace(&mut node.rect, bounds);
        node.icon_rect = None;
        self.zoom = Some(Zoom { window, normal });
        self.bring_window_to_top(window)?;
        self.set_window_visibility(window, true, None)?;
        if self.is_fullscreen(window) {
            self.notify_display_size(window, SIZEFULLSCREEN);
            if self.is_fullscreen(window) {
                self.activate_display_window(window)?;
            }
        }
        Ok(())
    }

    pub(crate) fn toggle_fullscreen(&mut self, window: WindowHandle) -> Result<(), Error> {
        if self.is_fullscreen(window) {
            self.restore_fullscreen(window)?;
        } else {
            self.show_window_mode(window, ShowWindowMode::Fullscreen)?;
        }
        Ok(())
    }

    fn leave_fullscreen(&mut self, window: WindowHandle) -> Result<(), Error> {
        if let Some(zoom) = self.zoom.filter(|zoom| zoom.window == window) {
            self.validate_window_move(window, zoom.normal)?;
            self.window_mut(window)?.rect = zoom.normal;
            self.zoom = None;
        }
        Ok(())
    }

    pub(crate) fn restore_fullscreen(&mut self, window: WindowHandle) -> Result<(), Error> {
        let previous_zoom = self.visible_fullscreen_window();
        self.leave_fullscreen(window)?;
        self.invalidate_desktop();
        self.notify_zoom_change(previous_zoom);
        if !self.is_fullscreen(window) && !self.is_iconic(window) {
            self.notify_display_size(window, SIZENORMAL);
        }
        Ok(())
    }

    pub(crate) fn notify_zoom_change(&mut self, previous: Option<WindowHandle>) {
        let (window, event) = match (previous, self.visible_fullscreen_window()) {
            (None, Some(window)) => (window, SIZEZOOMHIDE),
            (Some(window), None) => (window, SIZEZOOMSHOW),
            _ => return,
        };
        for peer in self.order.into_iter().flatten().rev() {
            let fullscreen = self.visible_fullscreen_window();
            if fullscreen.is_some() != (event == SIZEZOOMHIDE) {
                break;
            }
            if peer != window
                && Some(peer) != fullscreen
                && self.window(peer).is_ok_and(|node| {
                    node.parent == WindowHandle::DESKTOP
                        && node.class.is_some()
                        && node.visible
                        && !node.destroying
                        && !node.popup
                        && node.icon_rect.is_none()
                })
            {
                self.notify_display_size(peer, event);
            }
        }
    }

    pub(crate) fn has_iconic_owner(&self, mut owner: Option<WindowHandle>) -> bool {
        while let Some(window) = owner.and_then(|window| self.window(window).ok()) {
            if window.icon_rect.is_some() {
                return true;
            }
            owner = window.owner;
        }
        false
    }

    fn icon_bounds(&self, slot: u8) -> Option<Rect> {
        let desktop = self.get_client_rect(WindowHandle::DESKTOP).ok()?;
        if slot >= 128 {
            return None;
        }
        let slot = i32::from(slot);
        let width = ICON_WIDTH.min(desktop.right);
        let height = ICON_HEIGHT.min(desktop.bottom);
        let columns = desktop.right / width;
        let rows = desktop.bottom / height;
        if slot / columns >= rows {
            return None;
        }
        let x = (slot % columns) * width;
        let bottom = desktop.bottom - (slot / columns) * height;
        Some(Rect::new(x, bottom - height, x + width, bottom))
    }

    fn icon_slot_available(&self, window: WindowHandle, rect: Rect) -> bool {
        !self
            .windows
            .iter()
            .flatten()
            .any(|node| node.handle != window && node.icon_rect == Some(rect))
    }

    pub(crate) fn icon_drop_bounds(&self, window: WindowHandle, point: Point) -> Option<Rect> {
        let desktop = self.get_client_rect(WindowHandle::DESKTOP).ok()?;
        if !desktop.contains(point) {
            return None;
        }
        let width = ICON_WIDTH.min(desktop.right);
        let height = ICON_HEIGHT.min(desktop.bottom);
        let row = (desktop.bottom - 1 - point.y) / height;
        let index =
            i64::from(row) * i64::from(desktop.right / width) + i64::from(point.x / width);
        let icon = self.icon_bounds(u8::try_from(index).ok()?)?;
        (icon.contains(point)
            && self.icon_slot_available(window, icon)
            && self.window(window).ok()?.icon_rect != Some(icon))
        .then_some(icon)
    }

    fn free_icon_bounds(&self, window: WindowHandle) -> Result<Rect, Error> {
        (0..MAX_WINDOWS as u8)
            .filter_map(|slot| self.icon_bounds(slot))
            .find(|&icon| self.icon_slot_available(window, icon))
            .ok_or(Error::Capacity)
    }

    fn notify_display_size(&mut self, window: WindowHandle, size: u32) {
        if let Ok(rect) = self.get_client_rect(window) {
            self.notify_point_with_parameter(
                window,
                WM_SIZE,
                size,
                Point::new(rect.right, rect.bottom),
            );
        }
    }

    pub(crate) fn render_window_icon(
        &self,
        window: WindowHandle,
        bounds: Rect,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
    ) -> Result<(), dcpu32_gdi::Error> {
        gdi.pat_blt(dc, bounds, Rop3::WHITENESS)?;
        let highlighted = self
            .window(window)
            .map_err(|_| dcpu32_gdi::Error::InvalidHandle)?
            .non_client_active;
        let border = if highlighted { 2 } else { 1 };
        let interior = Rect::new(border, border, bounds.right - border, bounds.bottom - border);
        if !interior.is_empty() {
            gdi.pat_blt(dc, interior, Rop3::BLACKNESS)?;
        }
        let caption_left = if let Some(icon) = self.class_icon(window) {
            let size = icon.dimensions();
            let max_side = (bounds.bottom - 4).clamp(0, 24);
            let width = size.x.min(max_side);
            let height = size.y.min(max_side);
            let image = Rect::new(3, 2, 3 + width, 2 + height).intersection(bounds);
            if !image.is_empty() {
                icon.draw(gdi, dc, image)?;
            }
            7 + width
        } else {
            let mark = Rect::new(4, 5, 4 + ICON_GLYPH_WIDTH, 5 + ICON_GLYPH_HEIGHT);
            gdi.pat_blt(dc, mark.intersection(bounds), Rop3::WHITENESS)?;
            gdi.pat_blt(
                dc,
                Rect::new(mark.left + 1, mark.top + 2, mark.right - 1, mark.bottom - 1)
                    .intersection(bounds),
                Rop3::BLACKNESS,
            )?;
            19
        };
        let caption = Rect::new(caption_left, 2, bounds.right - 2, bounds.bottom - 2);
        if !caption.is_empty() && gdi.text_metrics(dc).is_ok() {
            gdi.set_text_color(dc, ColorRef::WHITE)?;
            gdi.set_background_mode(dc, BackgroundMode::Transparent)?;
            let title = self
                .get_window_text(window)
                .map_err(|_| dcpu32_gdi::Error::InvalidHandle)?;
            draw_text(
                gdi,
                dc,
                caption,
                title,
                TextFormat {
                    single_line: true,
                    vertical: TextVertical::Center,
                    ..TextFormat::default()
                },
            )?;
        }
        Ok(())
    }
}
