use dcpu32_gdi::{BackgroundMode, DcHandle, Gdi, MapMode, Region, RegionKind};

use crate::{
    rects::{frame_edges, FRAME_STROKE},
    windows::origin,
    Error, Message, MessageFilter, Point, Rect, StaticKind, User, WindowHandle,
    COLOR_ACTIVECAPTION, COLOR_BACKGROUND, COLOR_CAPTIONTEXT, COLOR_INACTIVECAPTION,
    COLOR_WINDOWFRAME, WM_ERASEBKGND, WM_PAINT, WS_CAPTION, WS_DLGFRAME,
};

pub struct Paint {
    origin: Point,
    visible: Region,
    /// Clipped update bounds in client coordinates.
    pub rect: Rect,
    pub erase_background: bool,
}

/// Identifies one successful BeginPaint call and its client drawing context.
#[derive(Debug)]
pub struct PaintSession {
    window: WindowHandle,
    serial: u32,
    dc: DcHandle,
    display: DcHandle,
    restore_caret: bool,
    pub rect: Rect,
    /// The client must erase the background as part of this paint.
    pub erase_background: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct ActivePaint {
    pub(crate) dc: DcHandle,
    pub(crate) serial: u32,
    default_erase: bool,
}

impl PaintSession {
    pub const fn dc(&self) -> DcHandle {
        self.dc
    }
}

impl Paint {
    pub fn visible_region(&self) -> &Region {
        &self.visible
    }
}

impl User {
    /// Mark part of the client area for repaint. None refers to all of it.
    pub fn invalidate_rect(
        &mut self,
        handle: WindowHandle,
        rect: Option<Rect>,
        erase: bool,
    ) -> Result<(), Error> {
        if let Some(rect) = rect {
            return self.invalidate_rgn(handle, &Region::rectangle(rect), erase);
        }
        let window = self.window_mut(handle)?;
        let bounds = window.client_rect();
        if !bounds.is_empty() {
            window.damage = Region::rectangle(bounds);
            window.erase |= erase;
            self.new_message = true;
        }
        Ok(())
    }

    pub fn invalidate_rgn(
        &mut self,
        handle: WindowHandle,
        region: &Region,
        erase: bool,
    ) -> Result<(), Error> {
        let window = self.window_mut(handle)?;
        let mut region = *region;
        region.intersect_rect(window.client_rect());
        if region.kind() != RegionKind::Empty {
            window.damage = window.damage.union(&region)?;
            window.erase |= erase;
            self.new_message = true;
        }
        Ok(())
    }

    pub fn validate_rect(
        &mut self,
        handle: WindowHandle,
        rect: Option<Rect>,
    ) -> Result<(), Error> {
        self.validate_rgn(handle, rect.map(Region::rectangle).as_ref())
    }

    pub fn validate_rgn(
        &mut self,
        handle: WindowHandle,
        region: Option<&Region>,
    ) -> Result<(), Error> {
        let window = self.window_mut(handle)?;
        window.damage = match region {
            Some(region) => window.damage.difference(region)?,
            None => Region::EMPTY,
        };
        if window.damage.kind() == RegionKind::Empty {
            window.erase = false;
        }
        Ok(())
    }

    pub fn get_update_rect(&self, handle: WindowHandle) -> Result<Option<Rect>, Error> {
        let rect = self.window(handle)?.damage.bounds();
        Ok((!rect.is_empty()).then_some(rect))
    }

    #[inline(never)]
    pub(crate) fn invalidate_caret(&mut self, handle: WindowHandle, rect: Rect) {
        if self.invalidate_rect(handle, Some(rect), true).is_err() {
            if let Ok(window) = self.window_mut(handle) {
                window.damage = Region::rectangle(window.client_rect());
                window.erase = true;
                self.new_message = true;
            }
        }
    }

    /// Visible client area in screen coordinates. The compositor clips every
    /// child to its ancestors and every window to its siblings above it.
    pub fn visible_region(&self, handle: WindowHandle) -> Result<Region, Error> {
        self.visible_window_region(handle, self.client_screen_rect(handle)?)
    }

    pub(crate) fn visible_window_region(
        &self,
        handle: WindowHandle,
        bounds: Rect,
    ) -> Result<Region, Error> {
        if !self.is_window_visible(handle) {
            return Ok(Region::EMPTY);
        }
        let mut visible = Region::rectangle(bounds);
        let client = self.client_screen_rect(handle)?;
        for child in self
            .children(handle)
            .filter(|&child| self.is_window_visible(child))
        {
            self.subtract_window(&mut visible, child, client)?;
        }
        let mut child = handle;
        while child != WindowHandle::DESKTOP && visible.kind() != RegionKind::Empty {
            let parent = self.window(child)?.parent;
            let client = self.client_screen_rect(parent)?;
            visible.intersect_rect(client);
            for sibling in self
                .children(parent)
                .rev()
                .take_while(|&candidate| candidate != child)
            {
                if self.is_window_visible(sibling) {
                    self.subtract_window(&mut visible, sibling, client)?;
                }
            }
            child = parent;
        }
        Ok(visible)
    }

    #[inline(never)]
    fn subtract_window(
        &self,
        visible: &mut Region,
        cover: WindowHandle,
        client: Rect,
    ) -> Result<(), Error> {
        let rect = self.get_window_rect(cover)?;
        let node = self.window(cover)?;
        let parts = node
            .button
            .and_then(|button| button.group_coverage(rect))
            .or_else(|| {
                matches!(node.static_kind, Some(StaticKind::Frame(_)))
                    .then(|| frame_edges(rect))
            });
        if let Some(parts) = parts {
            for edge in parts
                .into_iter()
                .map(|edge| edge.intersection(client))
                .filter(|edge| !edge.is_empty())
            {
                *visible = visible.difference_rect(edge)?;
            }
        } else {
            *visible = visible.difference_rect(rect.intersection(client))?;
        }
        Ok(())
    }

    pub fn begin_paint(&mut self, handle: WindowHandle) -> Result<Paint, Error> {
        let paint = self.paint_info(handle)?;
        self.validate_rect(handle, None)?;
        Ok(paint)
    }

    /// Acquire the selected class DC policy and restrict drawing to the
    /// visible update region until the matching EndPaint.
    #[inline(never)]
    pub fn begin_paint_dc(
        &mut self,
        handle: WindowHandle,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
    ) -> Result<PaintSession, Error> {
        let window = self.window(handle)?;
        if window.paint_session.is_some() {
            return Err(dcpu32_gdi::Error::InUse.into());
        }
        if window.frame_style != 0 && window.non_client_dirty {
            self.paint_non_client(handle, gdi, display)?;
        }
        let serial = self.next_paint_session;
        let next_serial = serial.checked_add(1).ok_or(Error::Capacity)?;
        let dc = self.get_dc(Some(handle), gdi, display)?;
        let (rect, needs_erase, restore_caret) =
            match self.configure_paint_dc(handle, gdi, dc, display) {
                Ok(configured) => configured,
                Err(error) => {
                    self.release_dc_lease(Some(handle), dc, gdi)?;
                    return Err(error);
                }
            };
        self.next_paint_session = next_serial;
        self.window_mut(handle)?.paint_session = Some(ActivePaint {
            dc,
            serial,
            default_erase: false,
        });
        let erase_background = if needs_erase && !rect.is_empty() {
            self.erase_paint_background(handle, dc, rect, gdi)?
        } else {
            false
        };
        if !self.is_window(handle) {
            self.end_retired_paint(handle, dc, serial, gdi)?;
            return Err(Error::InvalidWindow);
        }
        Ok(PaintSession {
            window: handle,
            serial,
            dc,
            display,
            restore_caret,
            rect,
            erase_background,
        })
    }

    pub(crate) fn request_default_erase(&mut self, window: WindowHandle, dc: u32) {
        if let Ok(node) = self.window_mut(window) {
            if let Some(active) = &mut node.paint_session {
                if active.dc.raw() == dc {
                    active.default_erase = true;
                }
            }
        }
    }

    #[inline(never)]
    fn erase_paint_background(
        &mut self,
        handle: WindowHandle,
        dc: DcHandle,
        rect: Rect,
        gdi: &mut Gdi<'_>,
    ) -> Result<bool, Error> {
        if handle == WindowHandle::DESKTOP {
            gdi.fill_solid_rect(dc, rect, self.get_sys_color(COLOR_BACKGROUND))?;
            return Ok(false);
        }
        if self.send_message(handle, WM_ERASEBKGND, dc.raw(), 0)? != 0 {
            return Ok(false);
        }
        let default_erase = self
            .window(handle)
            .ok()
            .and_then(|node| node.paint_session)
            .is_some_and(|active| active.default_erase);
        if default_erase {
            if let Some(brush) = self.class_background_brush(handle) {
                return Ok(!gdi
                    .erase_client_background(dc, rect, brush)
                    .unwrap_or(false));
            }
        }
        Ok(true)
    }

    #[inline(never)]
    fn configure_paint_dc(
        &mut self,
        handle: WindowHandle,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        display: DcHandle,
    ) -> Result<(Rect, bool, bool), Error> {
        let paint = self.paint_info(handle)?;
        let restore_caret =
            self.caret_overlaps_paint(handle, display, paint.origin, &paint.visible);
        if restore_caret {
            self.remove_painted_caret(gdi, display)?;
        }
        if let Err(error) = gdi.bind_display_view(dc, paint.origin, &paint.visible, false) {
            if restore_caret {
                let _ = self.paint_caret(handle, gdi, display);
            }
            return Err(error.into());
        }
        self.validate_rect(handle, None)?;
        Ok((paint.rect, paint.erase_background, restore_caret))
    }

    /// Complete one painting session. Persistent DC drawing attributes survive.
    pub fn end_paint(&mut self, paint: &PaintSession, gdi: &mut Gdi<'_>) -> Result<(), Error> {
        let Ok(window) = self.window(paint.window) else {
            return self.end_retired_paint(paint.window, paint.dc, paint.serial, gdi);
        };
        if !window
            .paint_session
            .is_some_and(|active| active.dc == paint.dc && active.serial == paint.serial)
        {
            return Err(Error::InvalidParameter);
        }
        if gdi.dc_from_raw(paint.dc.raw()).is_ok() {
            self.restore_paint_visibility(paint.window, paint.dc, gdi)?;
        }
        let released = self.release_dc_lease(Some(paint.window), paint.dc, gdi)?;
        self.window_mut(paint.window)?.paint_session = None;
        if !released {
            return Err(dcpu32_gdi::Error::InvalidHandle.into());
        }
        if paint.restore_caret {
            if let Err(error) = self.paint_caret(paint.window, gdi, paint.display) {
                if let Some(caret) = self.caret_image(paint.window) {
                    self.invalidate_caret(paint.window, caret.rect);
                }
                return Err(error);
            }
        }
        Ok(())
    }

    /// Set up a GDI DC for the client and restore its previous mapping, clip
    /// and selected objects when painting finishes. Keep pending damage on
    /// graphics failure so that the caller can retry after fixing the device.
    /// The client redraws damaged pixels, including the background when
    /// requested, before USER draws its caret over the result.
    pub fn paint(
        &mut self,
        handle: WindowHandle,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        draw: impl FnOnce(&mut Gdi<'_>, DcHandle, &Paint) -> Result<(), dcpu32_gdi::Error>,
    ) -> Result<(), Error> {
        let window = self.window(handle)?;
        if window.paint_session.is_some() {
            return Err(dcpu32_gdi::Error::InUse.into());
        }
        if window.icon_rect.is_none() && window.non_client_dirty {
            self.paint_non_client(handle, gdi, dc)?;
        }
        self.paint_content(handle, gdi, dc, draw)
    }

    // Keep the client's inline GDI workspace out of frame and menu painting.
    #[inline(never)]
    fn paint_content(
        &mut self,
        handle: WindowHandle,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        draw: impl FnOnce(&mut Gdi<'_>, DcHandle, &Paint) -> Result<(), dcpu32_gdi::Error>,
    ) -> Result<(), Error> {
        if self.is_iconic(handle) {
            let bounds = self.get_client_rect(handle)?;
            self.paint_client(handle, gdi, dc, |user, gdi, dc, _| {
                user.render_window_icon(handle, bounds, gdi, dc)
            })?;
            self.window_mut(handle)?.non_client_dirty = false;
            return Ok(());
        }
        if let Some(popup) = self.menu_popup.filter(|popup| popup.window == handle) {
            let bounds = self.get_client_rect(handle)?;
            return self.paint_client(handle, gdi, dc, |user, gdi, dc, _| {
                user.render_menu_popup(popup, bounds, gdi, dc)
            });
        }
        let kind = self.control_color_kind(handle);
        let colors = if let Some(kind) = kind
            .filter(|_| self.is_window_visible(handle) && self.listbox_redraw(handle))
            .filter(|_| self.get_update_rect(handle).ok().flatten().is_some())
        {
            gdi.dc_from_raw(dc.raw())?;
            let colors = self.control_paint(handle, kind, gdi, dc)?;
            if !self.is_window_visible(handle) {
                return Ok(());
            }
            colors
        } else {
            self.default_control_paint()
        };
        if self.window(handle)?.edit.is_some() {
            self.prepare_edit_paint(handle, gdi, dc)?;
            return self.paint_client(handle, gdi, dc, |user, gdi, dc, paint| {
                user.render_edit(handle, gdi, dc, paint.rect, colors)
            });
        }
        if self
            .window(handle)?
            .button
            .is_some_and(|button| button.kind != crate::ButtonKind::UserDefined)
        {
            let bounds = self.get_client_rect(handle)?;
            self.prepare_group_box_paint(handle, gdi, dc)?;
            return self.paint_client(handle, gdi, dc, |user, gdi, dc, _| {
                user.render_button(handle, bounds, gdi, dc, colors)
            });
        }
        if let Some(kind) = self.window(handle)?.static_kind {
            let bounds = self.get_client_rect(handle)?;
            return self.paint_client(handle, gdi, dc, |user, gdi, dc, _| {
                user.render_static(handle, kind, bounds, gdi, dc, colors)
            });
        }
        if self.window(handle)?.class == Some(crate::ClassHandle::LISTBOX) {
            if !self.listbox_redraw(handle) {
                return Ok(());
            }
            let bounds = self.get_client_rect(handle)?;
            self.prepare_listbox_paint(handle, gdi, dc, bounds)?;
            return self.paint_client(handle, gdi, dc, |user, gdi, dc, _| {
                user.render_listbox(handle, bounds, gdi, dc, colors)
            });
        }
        if let Some(scrollbar) = self.window(handle)?.scrollbar {
            let bounds = self.get_client_rect(handle)?;
            let focused = self.get_focus() == Some(handle);
            return self.paint_client(handle, gdi, dc, |user, gdi, dc, _| {
                scrollbar.render(user, bounds, focused, gdi, dc, colors)
            });
        }
        if kind == Some(crate::ControlColor::MessageBox) {
            let bounds = self.get_client_rect(handle)?;
            return self.paint_client(handle, gdi, dc, |user, gdi, dc, paint| {
                user.render_message_box(handle, bounds, gdi, dc, colors, paint)
            });
        }
        self.paint_client(handle, gdi, dc, |user, gdi, dc, paint| {
            if handle == WindowHandle::DESKTOP && paint.erase_background {
                gdi.fill_solid_rect(dc, paint.rect, user.get_sys_color(COLOR_BACKGROUND))?;
            }
            if kind == Some(crate::ControlColor::Dialog) && paint.erase_background {
                colors.erase(gdi, dc, paint.rect)?;
                gdi.set_text_color(dc, colors.text)?;
                gdi.set_background_color(dc, colors.background)?;
            }
            draw(gdi, dc, paint)
        })
    }

    // Keep the client's inline region workspace out of the menu text path.
    #[inline(never)]
    fn paint_client(
        &mut self,
        handle: WindowHandle,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        draw: impl FnOnce(&Self, &mut Gdi<'_>, DcHandle, &Paint) -> Result<(), dcpu32_gdi::Error>,
    ) -> Result<(), Error> {
        let mut paint = self.paint_info(handle)?;
        if paint.visible.kind() != RegionKind::Empty {
            let restore_caret =
                self.caret_overlaps_paint(handle, dc, paint.origin, &paint.visible);
            if restore_caret {
                self.remove_painted_caret(gdi, dc)?;
                paint.erase_background = true;
            }
            let drawn =
                paint_to_dc(gdi, dc, &paint, |gdi, dc, paint| draw(self, gdi, dc, paint));
            let caret = if restore_caret {
                self.paint_caret(handle, gdi, dc)
            } else {
                Ok(())
            };
            drawn?;
            caret?;
        }
        self.validate_rect(handle, None)
    }

    pub fn update_window(&mut self, handle: WindowHandle) -> Result<(), Error> {
        self.window(handle)?;
        if !self.is_window_visible(handle) {
            return Ok(());
        }
        if self.window(handle)?.paint_session.is_none()
            && (self.window(handle)?.non_client_dirty
                || self.get_update_rect(handle)?.is_some())
        {
            self.send_message(handle, WM_PAINT, 0, 0)?;
        }
        let children = self.order;
        for child in children.into_iter().flatten() {
            if self
                .window(child)
                .is_ok_and(|window| window.parent == handle)
            {
                self.update_window(child)?;
            }
        }
        Ok(())
    }

    fn paint_info(&self, handle: WindowHandle) -> Result<Paint, Error> {
        let window = self.window(handle)?;
        let origin = origin(self.client_screen_rect(handle)?);
        let visible = self.visible_region(handle)?;
        let visible = intersect_damage(&visible, &window.damage, origin)?;
        let rect = visible.bounds();
        let rect = if rect.is_empty() {
            rect
        } else {
            Rect::new(
                rect.left - origin.x,
                rect.top - origin.y,
                rect.right - origin.x,
                rect.bottom - origin.y,
            )
        };
        Ok(Paint {
            origin,
            visible,
            rect,
            erase_background: window.erase,
        })
    }

    pub(crate) fn invalidate_desktop(&mut self) {
        // A topology change may expose areas of any window, including the
        // desktop itself. Visibility still bounds all writes during painting.
        self.discard_painted_caret();
        self.new_message = true;
        for window in self.windows.iter_mut().flatten() {
            window.damage = Region::rectangle(window.client_rect());
            window.erase = true;
            window.non_client_dirty = window.has_non_client();
        }
    }

    pub(crate) fn invalidate_caption(&mut self, handle: WindowHandle) {
        if let Ok(node) = self.window_mut(handle) {
            if node.frame_style & WS_DLGFRAME != 0 && node.icon_rect.is_none() {
                node.non_client_dirty = true;
                self.new_message = true;
            }
        }
    }

    #[inline(never)]
    fn paint_non_client(
        &mut self,
        handle: WindowHandle,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
    ) -> Result<(), Error> {
        let style = self.window(handle)?.frame_style;
        if style & (crate::WS_CAPTION | crate::WS_SIZEBOX) != 0 {
            self.draw_window_frame(handle, gdi, dc)?;
        }
        if style & (crate::WS_HSCROLL | crate::WS_VSCROLL) != 0 {
            self.draw_frame_scrollbars(handle, gdi, dc)?;
        }
        self.draw_menu_bar(handle, gdi, dc)?;
        self.window_mut(handle)?.non_client_dirty = false;
        Ok(())
    }

    #[inline(never)]
    fn draw_frame_scrollbars(
        &self,
        handle: WindowHandle,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
    ) -> Result<(), Error> {
        let node = self.window(handle)?;
        let frame = node.scroll_frame(self.get_window_rect(handle)?);
        let colors = crate::control_color::ControlPaint {
            text: self.get_sys_color(crate::COLOR_WINDOWTEXT),
            background: self.get_sys_color(crate::COLOR_WINDOW),
            brush: None,
        };
        for (bar, bounds) in node.frame_scrollbars.into_iter().zip(frame.bars) {
            let Some(bar) = bar.filter(|_| !bounds.is_empty()) else {
                continue;
            };
            let visible = self.visible_window_region(handle, bounds)?;
            if visible.kind() != RegionKind::Empty {
                with_client_dc(gdi, dc, origin(bounds), &visible, |gdi, dc| {
                    let local = Rect::new(
                        0,
                        0,
                        bounds.right - bounds.left,
                        bounds.bottom - bounds.top,
                    );
                    bar.render(self, local, false, gdi, dc, colors)
                })?;
            }
        }
        let corner = frame.corner;
        if !corner.is_empty() {
            let visible = self.visible_window_region(handle, corner)?;
            if visible.kind() != RegionKind::Empty {
                with_client_dc(gdi, dc, origin(corner), &visible, |gdi, dc| {
                    let local = Rect::new(
                        0,
                        0,
                        corner.right - corner.left,
                        corner.bottom - corner.top,
                    );
                    gdi.fill_solid_rect(dc, local, colors.background)?;
                    if node.frame_style & crate::WS_SIZEBOX != 0
                        && local.right > 4
                        && local.bottom > 4
                    {
                        let glyph = Rect::new(2, 2, local.right - 2, local.bottom - 2);
                        for edge in frame_edges(glyph) {
                            gdi.fill_solid_rect(dc, edge, colors.text)?;
                        }
                    }
                    Ok(())
                })?;
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn draw_window_frame(
        &self,
        handle: WindowHandle,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
    ) -> Result<(), Error> {
        let node = self.window(handle)?;
        let bounds = self.get_window_rect(handle)?;
        let inner = node.frame_content_bounds(bounds);
        let visible = self.visible_window_region(handle, bounds)?;
        if visible.kind() == RegionKind::Empty {
            return Ok(());
        }
        with_client_dc(gdi, dc, origin(bounds), &visible, |gdi, dc| {
            let right = bounds.right - bounds.left;
            let bottom = bounds.bottom - bounds.top;
            let inner = Rect::new(
                inner.left - bounds.left,
                inner.top - bounds.top,
                inner.right - bounds.left,
                inner.bottom - bounds.top,
            );
            let caption_color = if node.non_client_active {
                COLOR_ACTIVECAPTION
            } else {
                COLOR_INACTIVECAPTION
            };
            let frame = self.get_sys_color(if node.frame_style & WS_CAPTION == WS_DLGFRAME {
                caption_color
            } else {
                COLOR_WINDOWFRAME
            });
            for edge in [
                Rect::new(0, 0, right, inner.top),
                Rect::new(0, inner.bottom, right, bottom),
                Rect::new(0, inner.top, inner.left, inner.bottom),
                Rect::new(inner.right, inner.top, right, inner.bottom),
            ]
            .into_iter()
            .filter(|edge| !edge.is_empty())
            {
                gdi.fill_solid_rect(dc, edge, frame)?;
            }
            if node.frame_style & WS_CAPTION == WS_CAPTION {
                let mut caption = Rect::new(
                    FRAME_STROKE,
                    FRAME_STROKE,
                    inner.right,
                    inner.top - FRAME_STROKE,
                );
                if !caption.is_empty() {
                    gdi.fill_solid_rect(dc, caption, self.get_sys_color(caption_color))?;
                    if let Some(cell) = node.caption_size_box(Rect::new(0, 0, right, bottom)) {
                        caption.right = cell.left;
                        let ink = self.get_sys_color(COLOR_CAPTIONTEXT);
                        let inset = 3.min((cell.right - cell.left - 1) / 2);
                        let glyph = Rect::new(
                            cell.left + inset,
                            cell.top + 3,
                            cell.right - inset,
                            cell.bottom - 3,
                        );
                        if !glyph.is_empty() {
                            for edge in frame_edges(glyph) {
                                gdi.fill_solid_rect(dc, edge, ink)?;
                            }
                        }
                    }
                    if caption.is_empty() {
                        return Ok(());
                    }
                    let title = node.title.as_bytes();
                    if let Ok(size) = gdi.text_extent(dc, title) {
                        let x = caption.left + (caption.right - caption.left - size.x) / 2;
                        let y = caption.top + (caption.bottom - caption.top - size.y) / 2;
                        gdi.intersect_clip_rect(dc, caption)?;
                        gdi.set_background_mode(dc, BackgroundMode::Transparent)?;
                        gdi.set_text_color(dc, self.get_sys_color(COLOR_CAPTIONTEXT))?;
                        gdi.text_out(dc, Point::new(x, y), title)?;
                    }
                }
            }
            Ok(())
        })?;
        Ok(())
    }

    pub(crate) fn paint_message(&self, filter: MessageFilter) -> Option<Message> {
        core::iter::once(WindowHandle::DESKTOP)
            .chain(self.order.iter().copied().flatten())
            .filter(|&handle| {
                self.is_window_visible(handle)
                    && self.listbox_redraw(handle)
                    && self.window(handle).is_ok_and(|window| {
                        window.paint_session.is_none()
                            && (window.non_client_dirty
                                || window.damage.kind() != RegionKind::Empty)
                    })
            })
            .map(|handle| Message::window(handle, WM_PAINT, 0, 0))
            .find(|&message| self.matches(message, filter))
    }

    #[inline(never)]
    pub fn draw_menu_bar(
        &mut self,
        handle: WindowHandle,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
    ) -> Result<(), Error> {
        let bounds = self.menu_bar_bounds(handle)?;
        if !bounds.is_empty() {
            let window = self.window(handle)?;
            let visible = self.visible_window_region(handle, bounds)?;
            let width = bounds.right - bounds.left;
            let height = bounds.bottom - bounds.top;
            if visible.kind() != RegionKind::Empty {
                let paint = Paint {
                    origin: origin(bounds),
                    visible,
                    rect: Rect::new(0, 0, width, height),
                    erase_background: true,
                };
                paint_to_dc(gdi, dc, &paint, |gdi, dc, paint| {
                    self.render_menu_bar(window, paint.rect, gdi, dc)
                })?;
            }
        }
        let node = self.window_mut(handle)?;
        if node.frame_style == 0 {
            node.non_client_dirty = false;
        }
        Ok(())
    }
}

// Keep the region translation's temporaries off the stack while walking the
// window tree. Both operations use the GDI region type with inline storage.
#[inline(never)]
fn intersect_damage(
    visible: &Region,
    damage: &Region,
    origin: Point,
) -> Result<Region, Error> {
    Ok(visible.intersection(&damage.offset(origin)?)?)
}

fn paint_to_dc(
    gdi: &mut Gdi<'_>,
    dc: DcHandle,
    paint: &Paint,
    draw: impl FnOnce(&mut Gdi<'_>, DcHandle, &Paint) -> Result<(), dcpu32_gdi::Error>,
) -> Result<(), dcpu32_gdi::Error> {
    with_client_dc(gdi, dc, paint.origin, &paint.visible, |gdi, dc| {
        draw(gdi, dc, paint)
    })
}

pub(crate) fn with_client_dc(
    gdi: &mut Gdi<'_>,
    dc: DcHandle,
    client_origin: Point,
    visible: &Region,
    draw: impl FnOnce(&mut Gdi<'_>, DcHandle) -> Result<(), dcpu32_gdi::Error>,
) -> Result<(), dcpu32_gdi::Error> {
    let origin = gdi.dc_origin(dc)?;
    let saved = gdi.save_dc(dc)?;
    if let Err(error) = gdi.save_vis_rgn(dc) {
        gdi.restore_dc(dc, saved)?;
        return Err(error);
    }
    let draw_result = (|| {
        gdi.select_clip_rgn(dc, None)?;
        gdi.set_dc_origin(dc, client_origin)?;
        gdi.select_vis_region(dc, Some(visible))?;
        gdi.set_map_mode(dc, MapMode::Text)?;
        gdi.set_viewport_origin(dc, Point::new(0, 0))?;
        gdi.set_window_origin(dc, Point::new(0, 0))?;
        draw(gdi, dc)
    })();
    let reset_clip = gdi.select_clip_rgn(dc, None);
    let restore_origin = gdi.set_dc_origin(dc, origin);
    let restore_state = gdi.restore_dc(dc, saved);
    let restore_visible = gdi.restore_vis_rgn(dc);
    draw_result?;
    reset_clip?;
    restore_origin?;
    restore_state?;
    restore_visible?;
    Ok(())
}
