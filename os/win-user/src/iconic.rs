use dcpu32_gdi::{BackgroundMode, BrushHandle, ColorRef, DcHandle, Gdi, Rop3};

use crate::{rects::fill_rect, windows::origin};
use crate::{
    draw_text, Error, Message, Name, Point, Rect, TextFormat, TextVertical, TileColumn, User, WindowHandle,
    SIZEFULLSCREEN, SIZEICONIC, SIZENORMAL, SIZEZOOMHIDE, SIZEZOOMSHOW, WM_MOVE,
    SW_OTHERUNZOOM, SW_OTHERZOOM, WM_PAINT, WM_QUERYOPEN, WM_SHOWWINDOW, WM_SIZE,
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
        self.window(window).is_ok_and(crate::Window::is_iconic)
    }

    pub fn is_fullscreen(&self, window: WindowHandle) -> bool {
        self.zoom.is_some_and(|zoom| zoom.window == window)
    }

    /// Return the current visible fullscreen window in this USER instance.
    pub fn visible_fullscreen_window(&self) -> Option<WindowHandle> {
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
        self.show_window_mode_impl(window, mode, None)
    }

    /// Apply a display command with pixel preservation for tiled reflow.
    pub fn show_window_mode_on_display(
        &mut self,
        window: WindowHandle,
        mode: ShowWindowMode,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
    ) -> Result<bool, Error> {
        self.with_icon_band_redraw(gdi, display, |user, gdi, dc| {
            user.show_window_mode_impl(window, mode, Some((gdi, dc)))
        })
    }

    fn show_window_mode_impl(
        &mut self,
        window: WindowHandle,
        mode: ShowWindowMode,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<bool, Error> {
        self.check_application_window(window)?;
        self.check_client_layout_change(window)?;
        let node = self.window(window)?;
        if node.class.is_none() || node.destroying {
            return Err(Error::InvalidWindow);
        }
        let previous = node.visible;
        let tiled = !node.is_child_window() && !node.popup;
        match mode {
            ShowWindowMode::Hide if !tiled => {
                self.show_window(window, false)?;
            }
            ShowWindowMode::Hide => {}
            ShowWindowMode::Open => self.show_open_window(window, true, display)?,
            ShowWindowMode::OpenWithoutActivation => self.show_open_window(window, false, display)?,
            ShowWindowMode::Fullscreen if tiled => self.show_fullscreen(window, display)?,
            ShowWindowMode::Icon if tiled => {
                self.close_window_impl(window, display)?;
                self.show_window(window, true)?;
            }
            ShowWindowMode::IconSlot(slot) if tiled => {
                let icon = self.icon_bounds(slot).ok_or(Error::InvalidParameter)?;
                if !self.icon_slot_available(window, icon) {
                    return Err(Error::Capacity);
                }
                self.place_icon(window, icon, display)?;
                self.show_window(window, true)?;
            }
            ShowWindowMode::Swap(incumbent) if tiled => {
                self.swap_tiled_window(window, incumbent, false)?
            }
            ShowWindowMode::Column(column) if tiled => {
                if !previous {
                    self.open_in_column(window, column, true, display)?;
                }
            }
            _ => return Err(Error::Unsupported),
        }
        Ok(previous)
    }

    /// Make a tiled window iconic, or hide a popup window.
    pub fn close_window(&mut self, window: WindowHandle) -> Result<bool, Error> {
        self.close_window_impl(window, None)
    }

    /// Close a window and preserve clean client pixels of surviving tiles.
    pub fn close_window_on_display(
        &mut self,
        window: WindowHandle,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
    ) -> Result<bool, Error> {
        self.with_icon_band_redraw(gdi, display, |user, gdi, dc| {
            user.close_window_impl(window, Some((gdi, dc)))
        })
    }

    pub(crate) fn close_window_impl(
        &mut self,
        window: WindowHandle,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<bool, Error> {
        self.check_application_window(window)?;
        self.check_client_layout_change(window)?;
        let node = self.window(window)?;
        if node.class.is_none() || node.destroying {
            return Err(Error::InvalidWindow);
        }
        if node.is_child_window() || node.is_iconic() {
            return Ok(false);
        }
        if node.popup {
            return self.show_window(window, false);
        }

        if !self.notify_before_visibility_change(window, false)? || self.is_iconic(window) {
            return Ok(false);
        }
        let icon = self.free_icon_bounds(window)?;
        self.place_icon(window, icon, display)?;
        Ok(true)
    }

    pub(crate) fn swap_tiled_window(
        &mut self,
        replacement: WindowHandle,
        incumbent: WindowHandle,
        from_drag: bool,
    ) -> Result<(), Error> {
        self.check_application_window(incumbent)?;
        self.check_client_layout_change(replacement)?;
        self.check_client_layout_change(incumbent)?;
        let old = self.window(incumbent)?;
        if old.class.is_none() || old.destroying {
            return Err(Error::InvalidWindow);
        }
        if old.popup || old.is_child_window() {
            return Err(Error::Unsupported);
        }
        let new = self.window(replacement)?;
        let was_visible = new.visible;
        let was_iconic = new.icon_rect.is_some();
        if (was_visible && !(from_drag && new.icon_rect.is_some()))
            || !old.visible
            || old.icon_rect.is_some()
        {
            return Ok(());
        }
        if !self.notify_before_visibility_change(replacement, true)? {
            return Ok(());
        }
        let Ok(old) = self.window(incumbent) else {
            return Ok(());
        };
        let new = self.window(replacement)?;
        if old.destroying || !old.visible || old.icon_rect.is_some()
            || new.visible != was_visible || new.icon_rect.is_some() != was_iconic
        {
            return Ok(());
        }
        let bounds = old.rect;
        let previous = origin(self.client_screen_rect(replacement)?);
        let old_origin = origin(self.client_screen_rect(incumbent)?);
        let old_children = self.snapshot_descendant_origins(incumbent);
        let new_children = self.snapshot_descendant_origins(replacement);
        let tiled = old.tiled;
        let icon = match new.icon_rect {
            Some(icon) => icon,
            None => self.free_icon_bounds(incumbent)?,
        };
        let zoom = self.zoom.filter(|zoom| zoom.window == incumbent);
        if let Some(zoom) = zoom {
            self.validate_window_move(replacement, zoom.normal)?;
        }
        self.validate_icon_placement(incumbent, icon)?;
        let client = self.prepare_display_client(replacement, bounds)?;
        if let Some(zoom) = zoom {
            self.leave_fullscreen(incumbent)?;
            self.zoom = Some(Zoom {
                window: replacement,
                ..zoom
            });
        }

        self.set_icon_bounds(incumbent, icon)?;
        let new = self.window_mut(replacement)?;
        new.replace_rect(bounds);
        new.client_override = client;
        new.tiled = tiled;
        new.visible = true;
        new.set_icon_placement(None);
        let index = |window| {
            self.order
                .iter()
                .position(|&item| item == Some(window))
                .unwrap()
        };
        let (replacement_index, incumbent_index) = (index(replacement), index(incumbent));
        self.order.swap(replacement_index, incumbent_index);
        self.bring_window_to_top(incumbent)?;
        let committed_origin = origin(self.client_screen_rect(replacement)?);
        self.notify_owned_popups(incumbent, false);
        if !was_visible || was_iconic {
            self.notify_owned_popups(replacement, true);
        }
        self.release_unavailable_input();

        if self.is_iconic(incumbent) {
            self.notify_display_size(incumbent, SIZEICONIC);
        }
        if self.window(replacement).is_ok_and(|node| {
            node.visible && !node.destroying && node.icon_rect.is_none() && node.rect == bounds
        }) {
            if previous != committed_origin && self.client_to_screen(replacement, Point::default()) == Ok(committed_origin) {
                self.notify_point(replacement, WM_MOVE, committed_origin);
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
        self.notify_descendant_moves(&old_children, old_origin, origin(icon));
        self.notify_descendant_moves(&new_children, previous, committed_origin);
        Ok(())
    }

    pub(crate) fn place_icon(
        &mut self,
        window: WindowHandle,
        icon: Rect,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        self.check_client_layout_change(window)?;
        self.validate_icon_placement(window, icon)?;
        let previous_origin = origin(self.client_screen_rect(window)?);
        let descendants = self.snapshot_descendant_origins(window);
        let mut layout = self.tiled_removal(window)?;
        if let Some(layout) = &mut layout {
            layout.prepare(self)?;
        }
        let previous_zoom = self
            .visible_fullscreen_window()
            .filter(|&owner| owner == window);
        let was_iconic = self.is_iconic(window);
        let place = |user: &mut Self| -> Result<(), Error> {
            user.leave_fullscreen(window)?;
            user.set_icon_bounds(window, icon)
        };
        if let Some(layout) = &mut layout {
            layout.with_preserved_pixels(self, display, |layout, user| {
                place(user)?;
                layout.commit(user);
                user.bring_window_to_top(window)
            })?;
        } else {
            place(self)?;
            self.bring_window_to_top(window)?;
        }
        if !was_iconic {
            self.notify_owned_popups(window, false);
        }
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
        self.notify_descendant_moves(&descendants, previous_origin, origin(icon));
        Ok(())
    }

    /// Restore an iconic window to its retained bounds and show it.
    pub fn open_icon(&mut self, window: WindowHandle) -> Result<bool, Error> {
        self.open_icon_impl(window, None)
    }

    /// Restore an icon and preserve clean client pixels of existing tiles.
    pub fn open_icon_on_display(
        &mut self,
        window: WindowHandle,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
    ) -> Result<bool, Error> {
        self.with_icon_band_redraw(gdi, display, |user, gdi, dc| {
            user.open_icon_impl(window, Some((gdi, dc)))
        })
    }

    pub(crate) fn open_icon_impl(
        &mut self,
        window: WindowHandle,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<bool, Error> {
        self.check_application_window(window)?;
        self.check_client_layout_change(window)?;
        let node = self.window(window)?;
        if node.destroying {
            return Err(Error::InvalidWindow);
        }
        if !node.is_iconic() {
            return Ok(false);
        }
        self.show_open_window(window, true, display)?;
        Ok(true)
    }

    pub(crate) fn query_icon_open(&mut self, window: WindowHandle) -> bool {
        let Ok(node) = self.window_mut(window) else {
            return false;
        };
        if !node.is_iconic() || node.destroying || node.querying_icon_open {
            return false;
        }
        node.querying_icon_open = true;
        let accepted = self.send_message(window, WM_QUERYOPEN, 0, 0).is_ok_and(|value| value != 0);
        let Ok(node) = self.window_mut(window) else {
            return false;
        };
        node.querying_icon_open = false;
        accepted && node.is_iconic() && !node.destroying
    }

    fn show_open_window(
        &mut self,
        window: WindowHandle,
        activate: bool,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        let node = self.window(window)?;
        if node.tiled && (!node.visible || node.icon_rect.is_some()) {
            return self.reopen_tiled_window(window, activate, display);
        }
        let top_level = !node.is_child_window();
        if top_level && !node.popup {
            if let Some(zoom) = self.zoom {
                self.restore_fullscreen(zoom.window, display)?;
            }
        }
        let Ok(node) = self.window(window) else {
            return Ok(());
        };
        let was_iconic = node.is_iconic();
        let restored = if node.icon_rect.is_some() {
            let previous = origin(self.client_screen_rect(window)?);
            let descendants = self.snapshot_descendant_origins(window);
            let client = self.prepare_display_client(window, node.rect)?;
            let node = self.window_mut(window)?;
            node.set_icon_placement(None);
            node.finish_deferred_menu_layout();
            node.client_override = client;
            Some((previous, origin(self.client_screen_rect(window)?), descendants))
        } else {
            self.window_mut(window)?.set_icon_placement(None);
            None
        };
        if was_iconic || activate && top_level {
            self.bring_window_to_top(window)?;
        }
        let previous = self.show_window(window, true)?;
        if was_iconic && previous {
            self.notify_owned_popups(window, true);
        }
        if was_iconic && !self.is_iconic(window) && !self.is_fullscreen(window) {
            self.notify_display_size(window, SIZENORMAL);
        }
        if let Some((previous, committed, descendants)) = restored {
            self.notify_descendant_moves(&descendants, previous, committed);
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
        if self.is_window_content_displayed(window)
            && self.is_input_enabled(window)
            && !self.is_iconic(window)
        {
            self.set_active_window(Some(window))?;
        }
        Ok(())
    }

    fn show_fullscreen(
        &mut self,
        window: WindowHandle,
        mut display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        if self.is_fullscreen(window) {
            self.show_window(window, true)?;
            return self.activate_display_window(window);
        }
        let node = self.window(window)?;
        if node.tiled && (!node.visible || node.icon_rect.is_some()) {
            self.reopen_tiled_window(window, false, None)?;
        }
        let bounds = self.get_client_rect(WindowHandle::DESKTOP)?;
        if let Some(zoom) = self.zoom {
            self.validate_window_move(window, bounds)?;
            let restore_display = display.as_mut().map(|(gdi, dc)| (&mut **gdi, *dc));
            self.restore_fullscreen(zoom.window, restore_display)?;
        }
        if self.is_fullscreen(window) {
            return Ok(());
        }
        if self.zoom.is_some() {
            return Err(dcpu32_gdi::Error::InUse.into());
        }
        if self.window(window)?.destroying {
            return Err(Error::InvalidWindow);
        }
        let was_iconic = self.is_iconic(window);
        let previous_origin = origin(self.client_screen_rect(window)?);
        let descendants = self.snapshot_descendant_origins(window);
        let client = self.prepare_display_client(window, bounds)?;
        let previous = self.with_preserved_client_pixels(window, display, |user| {
            let node = user.window_mut(window)?;
            let normal = node.replace_rect(bounds);
            node.finish_deferred_menu_layout();
            node.client_override = client;
            node.set_icon_placement(None);
            user.zoom = Some(Zoom { window, normal });
            user.raise_window(window)?;
            user.update_window_visibility(window, true)
        })?;
        let fullscreen_client = self.client_screen_rect(window)?;
        self.notify_window_visibility(window, true, previous, None);
        if was_iconic && previous {
            self.notify_owned_popups(window, true);
        }
        self.notify_fullscreen_geometry(window, previous_origin, fullscreen_client, true, &descendants);
        if self.is_fullscreen(window) {
            self.activate_display_window(window)?;
        }
        Ok(())
    }

    /// Toggle fullscreen while preserving the visible, clean client pixels.
    pub fn toggle_fullscreen_on_display(
        &mut self,
        window: WindowHandle,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
    ) -> Result<(), Error> {
        self.toggle_fullscreen_impl(window, Some((gdi, display)))
    }

    pub(crate) fn toggle_fullscreen_impl(
        &mut self,
        window: WindowHandle,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        if self.is_fullscreen(window) {
            self.restore_fullscreen(window, display)?;
        } else {
            self.show_window_mode_impl(window, ShowWindowMode::Fullscreen, display)?;
        }
        Ok(())
    }

    fn leave_fullscreen(&mut self, window: WindowHandle) -> Result<(), Error> {
        if let Some(zoom) = self.zoom.filter(|zoom| zoom.window == window) {
            self.validate_window_move(window, zoom.normal)?;
            self.window_mut(window)?.replace_rect(zoom.normal);
            self.zoom = None;
        }
        Ok(())
    }

    pub(crate) fn restore_fullscreen(
        &mut self,
        window: WindowHandle,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        self.check_client_layout_change(window)?;
        if self.is_fullscreen(window) && self.normal_columns_need_refit() {
            return self.restore_refitted_fullscreen(window, display);
        }
        self.restore_fullscreen_with_layout(window, display, None)
    }

    pub(crate) fn restore_fullscreen_with_layout(
        &mut self,
        window: WindowHandle,
        mut display: Option<(&mut Gdi<'_>, DcHandle)>,
        mut layout: Option<&mut crate::tiling::Layout>,
    ) -> Result<(), Error> {
        let previous_zoom = self.visible_fullscreen_window();
        let restored = if let Some(zoom) = self.zoom.filter(|zoom| zoom.window == window) {
            let previous_origin = origin(self.client_screen_rect(window)?);
            let descendants = self.snapshot_descendant_origins(window);
            let normal = layout.as_ref().and_then(|layout| layout.window_bounds(window)).unwrap_or(zoom.normal);
            let client = self.prepare_display_client(window, normal)?;
            let surface = display.as_mut().map(|(gdi, dc)| (&mut **gdi, *dc));
            self.with_preserved_client_pixels(window, surface, |user| {
                let node = user.window_mut(window)?;
                node.replace_rect(normal);
                node.client_override = client;
                user.zoom = None;
                if let Some(layout) = &mut layout {
                    layout.commit(user);
                } else {
                    user.invalidate_desktop();
                }
                Ok(())
            })?;
            Some((previous_origin, self.client_screen_rect(window)?, descendants))
        } else {
            self.invalidate_desktop();
            None
        };
        if let Some(layout) = layout {
            layout.notify(self);
        }
        self.notify_zoom_change(previous_zoom);
        if let Some((previous_origin, client, descendants)) = restored {
            if let Some((gdi, dc)) = display.filter(|_| previous_zoom == Some(window)) {
                self.erase_exposed_layout_background(false, gdi, dc);
            }
            self.notify_fullscreen_geometry(window, previous_origin, client, false, &descendants);
        } else if !self.is_fullscreen(window) && !self.is_iconic(window) {
            self.notify_display_size(window, SIZENORMAL);
        }
        Ok(())
    }

    fn notify_fullscreen_geometry(
        &mut self,
        window: WindowHandle,
        previous_origin: Point,
        committed: Rect,
        fullscreen: bool,
        descendants: &[Option<(WindowHandle, Point)>],
    ) {
        use crate::menu_bar::rect_size;

        let current_client = |user: &Self| {
            if user.is_fullscreen(window) != fullscreen || user.is_iconic(window) {
                return None;
            }
            user.client_screen_rect(window).ok()
        };
        let position = origin(committed);
        if position != previous_origin && current_client(self).is_some_and(|rect| origin(rect) == position) {
            self.notify_point(window, WM_MOVE, position);
        }
        if current_client(self).is_some_and(|rect| rect_size(rect) == rect_size(committed)) {
            let mode = if fullscreen { SIZEFULLSCREEN } else { SIZENORMAL };
            self.notify_display_size(window, mode);
        }
        if current_client(self).is_some_and(|rect| origin(rect) == position) {
            self.notify_descendant_moves(descendants, previous_origin, position);
        }
    }

    pub(crate) fn notify_zoom_change(&mut self, previous: Option<WindowHandle>) {
        let _ = self.sync_session_top_level();
        let fullscreen = self.visible_fullscreen_window();
        let (window, event) = match (previous, fullscreen) {
            (None, Some(window)) => (window, SIZEZOOMHIDE),
            (Some(window), None) => (window, SIZEZOOMSHOW),
            _ => return,
        };
        let show = fullscreen.is_none();
        let reason = if show { SW_OTHERUNZOOM } else { SW_OTHERZOOM };
        for popup in self.order.into_iter().flatten().rev() {
            if self.visible_fullscreen_window() != fullscreen {
                return;
            }
            if self.window(popup).is_ok_and(|node| {
                node.popup && !node.destroying && node.visible != show
                    && node.owner.is_some_and(|owner| {
                        owner != window && (!show || self.popup_owner_allows_unzoom(owner))
                    })
            }) {
                let _ = self.send_message(popup, WM_SHOWWINDOW, u32::from(show), reason);
            }
        }
        for peer in self.order.into_iter().flatten().rev() {
            if self.visible_fullscreen_window() != fullscreen {
                break;
            }
            if self.window(peer).is_ok_and(|node| {
                !node.is_child_window()
                    && node.class.is_some()
                    && node.visible
                    && !node.destroying
                    && !node.popup
                    && node.icon_rect.is_none()
            }) {
                self.notify_peer_size(peer, Some(window), event);
            }
        }
    }

    fn popup_owner_allows_unzoom(&self, mut owner: WindowHandle) -> bool {
        while let Ok(node) = self.window(owner) {
            let link = if node.popup { node.owner } else { Some(node.parent) };
            // OEM walks popup/child links and stops before an ordinary top-level window.
            if let Some(next) = link.filter(|&next| {
                self.window(next).is_ok_and(|node| node.popup || node.is_child_window())
            }) {
                owner = next;
            } else {
                return !node.destroying && (node.icon_rect.is_none() || !node.enabled);
            }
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

    pub fn icon_window_at_slot(&self, slot: u32) -> Option<WindowHandle> {
        self.icon_occupant(self.icon_bounds(u8::try_from(slot).ok()?)?)
    }

    /// Immediately draw an occupied icon slot, or fill it with the desktop background.
    /// Keep the window's pending paint region and the display DC's drawing state.
    pub fn repaint_icon_slot(
        &self,
        window: WindowHandle,
        erase_only: bool,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
    ) -> Result<bool, Error> {
        let Some(slot) = self.window(window)?.icon_rect else {
            return Ok(false);
        };
        let visible = self.visible_window_region(window, slot)?;
        if visible.rectangles().is_empty() {
            return Ok(false);
        }
        let client = self.get_client_rect(window)?;
        crate::paint::with_client_dc(gdi, display, origin(slot), &visible, |gdi, dc| {
            self.draw_icon_slot(window, erase_only, client, gdi, dc)
        })?;
        Ok(true)
    }

    pub(crate) fn draw_icon_slot(
        &self,
        window: WindowHandle,
        erase_only: bool,
        bounds: Rect,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
    ) -> Result<(), dcpu32_gdi::Error> {
        if erase_only {
            self.fill_desktop_background(gdi, dc, bounds)
        } else {
            self.render_window_icon(window, bounds, gdi, dc)
        }
    }

    fn icon_occupant(&self, rect: Rect) -> Option<WindowHandle> {
        self.windows.iter().flatten()
            .find(|node| node.icon_rect == Some(rect))
            .map(|node| node.handle)
    }

    fn icon_slot_available(&self, window: WindowHandle, rect: Rect) -> bool {
        self.icon_occupant(rect).is_none_or(|occupant| occupant == window)
    }

    pub fn icon_band_height(&self) -> i32 {
        self.icon_band_allocation(None).0
    }

    pub(crate) fn icon_band_height_after_open(&self, window: WindowHandle) -> i32 {
        self.icon_band_allocation(Some(window)).0
    }

    fn icon_band_allocation(&self, incoming: Option<WindowHandle>) -> (i32, bool) {
        let desktop = self.get_client_rect(WindowHandle::DESKTOP).unwrap();
        let (count, rows) = self.icon_band(desktop, incoming);
        // OEM 04:0C22 reserves one row before the first participating window.
        let rows = rows.max(u32::from(!self.icon_band_has_participated));
        (rows as i32 * ICON_HEIGHT.min(desktop.bottom), count != 0)
    }

    pub(crate) fn update_icon_band(&mut self) {
        let (height, participating) = self.icon_band_allocation(None);
        self.icon_band_has_participated |= participating;
        if height != self.last_icon_band_height {
            self.last_icon_band_height = height;
            self.icon_band_resized = true;
            self.invalidate_cached_dcs(None);
        }
    }

    /// Report a change in the allocated icon rows since the previous read.
    pub fn take_icon_band_resize(&mut self) -> bool {
        core::mem::take(&mut self.icon_band_resized)
    }

    pub(crate) fn with_icon_band_redraw<T>(
        &mut self,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
        apply: impl FnOnce(&mut Self, &mut Gdi<'_>, DcHandle) -> T,
    ) -> T {
        let previous = self.last_icon_band_height;
        let result = apply(self, gdi, display);
        if self.last_icon_band_height != previous {
            let _ = self.redraw_icon_band_rows(previous, gdi, display);
        }
        result
    }

    #[inline(never)]
    fn redraw_icon_band_rows(&self, previous: i32, gdi: &mut Gdi<'_>, display: DcHandle) -> Result<(), Error> {
        let desktop = self.get_client_rect(WindowHandle::DESKTOP)?;
        let height = self.last_icon_band_height;
        let top = desktop.bottom - previous.max(height);
        let bottom = desktop.bottom - (height - ICON_HEIGHT).max(0);
        let exposed = Rect::new(desktop.left, top, desktop.right, bottom);
        self.paint_exposed_desktop(gdi, display, exposed)
    }

    /// Paint the first row of the icon-area window with the supplied brush.
    /// The window DC supplies its screen origin and visibility clipping.
    pub fn paint_icon_area_row(
        &mut self,
        icon_area: WindowHandle,
        row_height: i32,
        brush: BrushHandle,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
    ) -> Result<(), Error> {
        let mut row = self.get_client_rect(icon_area)?;
        if row_height <= 0 {
            return Err(Error::InvalidParameter);
        }
        row.bottom = row.top.checked_add(row_height).ok_or(Error::InvalidParameter)?;
        let dc = self.get_window_dc(icon_area, gdi, display)?;
        let draw = fill_rect(gdi, dc, row, brush);
        let release = self.release_dc_by_handle(dc, gdi);
        draw.and(release.map(|_| ()))
    }

    /// Handle messages for the separate window that displays an icon's title.
    /// The caller supplies the source window and the localized untitled label.
    pub fn icon_name_window_proc(
        &mut self,
        message: Message,
        source: WindowHandle,
        untitled: &[u8],
        gdi: &mut Gdi<'_>,
        display: DcHandle,
    ) -> Result<i32, Error> {
        if message.id != WM_PAINT {
            return Ok(self.def_window_proc_on_display(message, gdi, display));
        }
        let label = message.window.ok_or(Error::InvalidWindow)?;
        let window = self.window(label)?;
        if window.paint_session.is_some() || window.non_client_painting {
            return Err(dcpu32_gdi::Error::InUse.into());
        }
        let mut title = [0; 63];
        let text = self.icon_name(source, untitled, &mut title)?;
        self.paint_client(label, gdi, display, |_, gdi, dc, _| {
            crate::buffered_text_out(gdi, dc, Point::new(3, 1), text)
        })?;
        Ok(1)
    }

    /// Create a transient icon-name window above a displayed icon, without activation.
    pub fn show_icon_name(
        &mut self,
        source: WindowHandle,
        untitled: &[u8],
        gdi: &Gdi<'_>,
        display: DcHandle,
    ) -> Result<WindowHandle, Error> {
        let source_window = self.window(source)?;
        let icon = source_window.icon_rect.ok_or(Error::InvalidWindow)?;
        if source_window.preparing_destroy || !self.is_window_displayed(source) {
            return Err(Error::InvalidWindow);
        }
        let fallback = Name::new(untitled)?;
        let mut title = [0; 63];
        let extent = crate::buffered_text_extent(gdi, display, self.icon_name(source, untitled, &mut title)?)?;
        let desktop = self.get_client_rect(WindowHandle::DESKTOP)?;
        let width = extent.x.saturating_add(8).clamp(1, desktop.right);
        let height = extent.y.saturating_add(3).clamp(1, desktop.bottom);
        let left = (icon.left + (icon.right - icon.left) / 2 - width / 2)
            .clamp(desktop.left, desktop.right - width);
        let top = icon.top.saturating_sub(height).saturating_sub(1)
            .clamp(desktop.top, desktop.bottom - height);
        let bounds = Rect::new(left, top, left + width, top + height);

        self.hide_icon_name()?;
        let label = self.insert_system_window(crate::ClassHandle::ICON_NAME, bounds, fallback)?;
        let window = self.window_mut(label)?;
        window.owner = Some(source);
        window.visible = true;
        window.popup = true;
        self.icon_name_window = Some(label);
        self.invalidate_rect(label, None, true)?;
        Ok(label)
    }

    /// Dismiss the transient icon-name window and expose the underlying desktop.
    pub fn hide_icon_name(&mut self) -> Result<(), Error> {
        if let Some(label) = self.icon_name_window {
            self.destroy_window(label)?;
        }
        Ok(())
    }

    /// Read USER's localized untitled icon name from RT_STRING entry zero.
    pub fn load_icon_name_resources(&mut self, resources: &crate::resources::Resources<'_>) -> Result<(), Error> {
        let mut text = [0; 256];
        let length = crate::resources::load_string(resources, 0, &mut text)
            .map_err(|_| Error::InvalidResource)? as usize;
        if length == 0 {
            return Err(Error::InvalidResource);
        }
        self.untitled_icon_name = Name::new(&text[..length])?;
        Ok(())
    }

    pub(crate) fn track_icon_name(
        &mut self,
        message: Message,
        display: Option<(&Gdi<'_>, DcHandle)>,
    ) {
        let shift = self.cursor.modifiers.shift || self.get_key_state(crate::VK_SHIFT) < 0;
        let source = message.window.filter(|&window| {
            shift && self.capture.is_none() && self.is_iconic(window)
                && self.is_window_displayed(window) && self.is_input_enabled(window)
                && self.system_modal_allows(window)
                && self.get_window_rect(window).is_ok_and(|bounds| bounds.contains(message.screen_point))
        });
        let named = self.icon_name_window.and_then(|label| self.window(label).ok()?.owner);
        if source == named {
            return;
        }
        if let (Some(source), Some((gdi, dc))) = (source, display) {
            let untitled = self.untitled_icon_name;
            if self.show_icon_name(source, untitled.as_bytes(), gdi, dc).is_ok() {
                return;
            }
        }
        let _ = self.hide_icon_name();
    }

    fn icon_name<'a>(
        &self,
        source: WindowHandle,
        untitled: &'a [u8],
        title: &'a mut [u8; 63],
    ) -> Result<&'a [u8], Error> {
        let length = self.get_window_text_into(source, title)? as usize;
        Ok(if length == 0 { untitled } else { &title[..length] })
    }

    /// OEM slot arithmetic accepts horizontal coordinates outside the icon band.
    pub fn icon_slot_at_point(&self, point: Point) -> Option<i32> {
        let desktop = self.get_client_rect(WindowHandle::DESKTOP).ok()?;
        let height = self.icon_band_height();
        if height == 0 {
            return None;
        }
        Self::icon_grid_index(desktop, desktop.bottom - height, point)
    }

    fn icon_grid_index(desktop: Rect, top: i32, point: Point) -> Option<i32> {
        if point.y < top {
            return None;
        }
        let width = ICON_WIDTH.min(desktop.right);
        let height = ICON_HEIGHT.min(desktop.bottom);
        let rows = (desktop.bottom - top) / height;
        let row = i64::from(rows - 1) - (i64::from(point.y) - i64::from(top)) / i64::from(height);
        let index = row * i64::from(desktop.right / width) + i64::from(point.x / width);
        i32::try_from(index).ok().filter(|&value| value != -1)
    }

    pub(crate) fn icon_drop_bounds(&self, window: WindowHandle, point: Point) -> Option<Rect> {
        let desktop = self.get_client_rect(WindowHandle::DESKTOP).ok()?;
        if !desktop.contains(point) {
            return None;
        }
        let height = ICON_HEIGHT.min(desktop.bottom);
        let index = Self::icon_grid_index(desktop, desktop.bottom % height, point)?;
        let icon = self.icon_bounds(u8::try_from(index).ok()?)?;
        (icon.contains(point)
            && self.icon_slot_available(window, icon)
            && self.window(window).ok()?.icon_rect != Some(icon))
        .then_some(icon)
    }

    fn set_icon_bounds(&mut self, window: WindowHandle, icon: Rect) -> Result<(), Error> {
        let desktop = self.get_client_rect(WindowHandle::DESKTOP)?;
        let slot = Self::icon_grid_index(desktop, icon.top, origin(icon))
            .and_then(|index| u8::try_from(index).ok())
            .ok_or(Error::InvalidParameter)?;
        let node = self.window_mut(window)?;
        node.set_icon_placement(Some(icon));
        node.last_icon_slot = slot;
        Ok(())
    }

    fn icon_band(&self, desktop: Rect, incoming: Option<WindowHandle>) -> (u32, u32) {
        let height = ICON_HEIGHT.min(desktop.bottom);
        let columns = (desktop.right / ICON_WIDTH.min(desktop.right)) as u32;
        let mut count = 0u32;
        let mut rows = 0;
        for peer in self.windows.iter().flatten() {
            if peer.participates_in_icon_band() || incoming == Some(peer.handle) {
                count += 1;
            }
            if let Some(icon) = peer.icon_rect.filter(|_| incoming != Some(peer.handle)) {
                rows = rows.max(((desktop.bottom - icon.top) / height) as u32);
            }
        }
        let rows = rows.max(count.div_ceil(columns)).min((desktop.bottom / height) as u32);
        (count, rows)
    }

    pub(crate) fn release_icon_band_window(
        &mut self, window: WindowHandle,
    ) -> Option<[Option<(WindowHandle, Point)>; crate::MAX_WINDOWS]> {
        if !self.window(window).unwrap().participates_in_icon_band() {
            return None;
        }
        let desktop = self.get_client_rect(WindowHandle::DESKTOP).unwrap();
        let columns = (desktop.right / ICON_WIDTH.min(desktop.right)) as u32;
        let (count, rows) = self.icon_band(desktop, None);
        let capacity = rows * columns;
        let retained = capacity - columns;
        if count - 1 != retained || retained == 0 || retained >= 128 {
            return None;
        }

        // OEM 09:057D fills low holes with surviving tail icons, in slot order.
        self.window_mut(window).unwrap().set_icon_placement(None);
        let mut tail = retained..capacity.min(128);
        let mut moves = [None; crate::MAX_WINDOWS];
        let mut remaining = moves.iter_mut();
        let mut changed = false;
        for slot in 0..retained {
            if self.icon_window_at_slot(slot).is_some() {
                continue;
            }
            let Some(handle) = tail.find_map(|slot| self.icon_window_at_slot(slot)) else { break };
            let bounds = self.icon_bounds(slot as u8).unwrap();
            if self.validate_icon_placement(handle, bounds).is_ok() {
                self.set_icon_bounds(handle, bounds).unwrap();
                self.collect_descendant_origins(handle, &mut remaining);
                changed = true;
            }
        }
        changed.then_some(moves)
    }

    fn free_icon_bounds(&self, window: WindowHandle) -> Result<Rect, Error> {
        let node = self.window(window)?;
        let desktop = self.get_client_rect(WindowHandle::DESKTOP)?;
        let width = ICON_WIDTH.min(desktop.right);
        let (_, rows) = self.icon_band(desktop, Some(window));
        let capacity = (rows * (desktop.right / width) as u32).min(128) as i32;
        let available = |slot: i32| {
            self.icon_bounds(slot as u8).filter(|&rect| self.icon_slot_available(window, rect))
        };
        let remembered = i32::from(node.last_icon_slot);
        if remembered < capacity {
            if let Some(icon) = available(remembered) {
                return Ok(icon);
            }
        }
        let start = if node.tiled {
            (node.rect.left.max(0) as u32).div_ceil(width as u32) as i32 % capacity
        } else {
            0
        };
        (0..capacity)
            .find_map(|offset| available((start + offset) % capacity))
            .ok_or(Error::Capacity)
    }

    /// USER.373, the enumeration callback for size notifications to other windows.
    pub fn notify_peer_size(
        &mut self, peer: WindowHandle, excluded: Option<WindowHandle>, size: u32,
    ) -> bool {
        if Some(peer) != excluded {
            self.notify_display_size(peer, size);
        }
        true
    }

    pub(crate) fn notify_display_size(&mut self, window: WindowHandle, size: u32) {
        if let Ok(rect) = self.get_client_rect(window) {
            let mut message = Message::window(window, WM_SIZE, size, 0);
            message.client_point = Point::new(rect.right, rect.bottom);
            let _ = self.send_local_message(message, None);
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

impl crate::Window {
    pub(crate) fn is_iconic(&self) -> bool {
        self.style_metadata & crate::WS_ICONIC != 0
    }

    pub(crate) fn set_icon_placement(&mut self, bounds: Option<Rect>) {
        self.icon_rect = bounds;
        self.style_metadata &= !crate::WS_ICONIC;
        if bounds.is_some() {
            self.style_metadata |= crate::WS_ICONIC;
        }
    }

    fn participates_in_icon_band(&self) -> bool {
        self.class.is_some() && !self.is_child_window() && !self.popup
            && (self.visible || self.icon_rect.is_some())
    }
}
