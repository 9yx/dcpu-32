use dcpu32_gdi::{DcHandle, Gdi, MapMode, Region, RegionKind};

use crate::{
    static_control::frame_edges, windows::origin, Error, Message, MessageFilter, Point, Rect,
    StaticKind, User, WindowHandle, WM_PAINT,
};

pub struct Paint {
    origin: Point,
    visible: Region,
    /// Clipped update bounds in client coordinates.
    pub rect: Rect,
    pub erase_background: bool,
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
        let bounds = self.get_client_rect(handle)?;
        self.invalidate_rgn(handle, &Region::rectangle(rect.unwrap_or(bounds)), erase)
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
        }
        Ok(())
    }

    pub fn validate_rect(&mut self, handle: WindowHandle, rect: Option<Rect>) -> Result<(), Error> {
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
            }
        }
    }

    /// Visible client area in screen coordinates. The compositor clips every
    /// child to its ancestors and every window to its siblings above it.
    pub fn visible_region(&self, handle: WindowHandle) -> Result<Region, Error> {
        self.visible_window_region(handle, self.client_screen_rect(handle)?)
    }

    fn visible_window_region(&self, handle: WindowHandle, bounds: Rect) -> Result<Region, Error> {
        if !self.is_window_visible(handle) {
            return Ok(Region::EMPTY);
        }
        let mut visible = Region::rectangle(bounds);
        for child in self
            .children(handle)
            .filter(|&child| self.is_window_visible(child))
        {
            self.subtract_window(&mut visible, child)?;
        }
        let mut child = handle;
        while child != WindowHandle::DESKTOP && visible.kind() != RegionKind::Empty {
            let parent = self.window(child)?.parent;
            visible.intersect_rect(self.client_screen_rect(parent)?);
            for sibling in self
                .children(parent)
                .rev()
                .take_while(|&candidate| candidate != child)
            {
                if self.is_window_visible(sibling) {
                    self.subtract_window(&mut visible, sibling)?;
                }
            }
            child = parent;
        }
        Ok(visible)
    }

    #[inline(never)]
    fn subtract_window(&self, visible: &mut Region, cover: WindowHandle) -> Result<(), Error> {
        let rect = self.get_window_rect(cover)?;
        if matches!(self.window(cover)?.static_kind, Some(StaticKind::Frame(_))) {
            for edge in frame_edges(rect)
                .into_iter()
                .filter(|edge| !edge.is_empty())
            {
                *visible = visible.difference_rect(edge)?;
            }
        } else {
            *visible = visible.difference_rect(rect)?;
        }
        Ok(())
    }

    pub fn begin_paint(&mut self, handle: WindowHandle) -> Result<Paint, Error> {
        let paint = self.paint_info(handle)?;
        self.validate_rect(handle, None)?;
        Ok(paint)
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
        if let Some(popup) = self.menu_popup.filter(|popup| popup.window == handle) {
            let bounds = self.get_client_rect(handle)?;
            return self.paint_client(handle, gdi, dc, |user, gdi, dc, _| {
                user.render_menu_popup(popup, bounds, gdi, dc)
            });
        }
        if self.window(handle)?.menu_dirty {
            self.draw_menu_bar(handle, gdi, dc)?;
        }
        if self.window(handle)?.edit.is_some() {
            self.prepare_edit_paint(handle, gdi, dc)?;
            return self.paint_client(handle, gdi, dc, |user, gdi, dc, paint| {
                user.render_edit(handle, gdi, dc, paint.rect)
            });
        }
        if self.window(handle)?.button.is_some() {
            let bounds = self.get_client_rect(handle)?;
            return self.paint_client(handle, gdi, dc, |user, gdi, dc, _| {
                user.render_button(handle, bounds, gdi, dc)
            });
        }
        if let Some(kind) = self.window(handle)?.static_kind {
            let bounds = self.get_client_rect(handle)?;
            return self.paint_client(handle, gdi, dc, |user, gdi, dc, _| {
                user.render_static(handle, kind, bounds, gdi, dc)
            });
        }
        if self.window(handle)?.class == Some(crate::ClassHandle::LISTBOX) {
            if !self.listbox_redraw(handle) {
                return Ok(());
            }
            let bounds = self.get_client_rect(handle)?;
            self.prepare_listbox_paint(handle, gdi, dc, bounds)?;
            return self.paint_client(handle, gdi, dc, |user, gdi, dc, _| {
                user.render_listbox(handle, bounds, gdi, dc)
            });
        }
        if let Some(scrollbar) = self.window(handle)?.scrollbar {
            let bounds = self.get_client_rect(handle)?;
            let focused = self.get_focus() == Some(handle);
            return self.paint_client(handle, gdi, dc, |_, gdi, dc, _| {
                scrollbar.render(bounds, focused, gdi, dc)
            });
        }
        self.paint_client(handle, gdi, dc, |_, gdi, dc, paint| draw(gdi, dc, paint))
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
        let caret = self
            .caret_image(handle)
            .filter(|image| !image.rect.intersection(paint.rect).is_empty());
        if paint.visible.kind() != RegionKind::Empty {
            paint.erase_background |= caret.is_some();
            paint_to_dc(gdi, dc, &paint, |gdi, dc, paint| draw(self, gdi, dc, paint))?;
            if let Some(caret) = caret {
                paint_to_dc(gdi, dc, &paint, |gdi, dc, paint| {
                    caret.draw(gdi, dc, paint.rect)
                })?;
            }
        }
        self.validate_rect(handle, None)
    }

    pub fn update_window(&mut self, handle: WindowHandle) -> Result<(), Error> {
        self.window(handle)?;
        if !self.is_window_visible(handle) {
            return Ok(());
        }
        if self.window(handle)?.menu_dirty || self.get_update_rect(handle)?.is_some() {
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
        for window in self.windows.iter_mut().flatten() {
            window.damage = Region::rectangle(window.client_rect());
            window.erase = true;
            window.menu_dirty = window.menu.is_some() || window.system_menu_enabled;
        }
    }

    pub(crate) fn paint_message(&self, filter: MessageFilter) -> Option<Message> {
        core::iter::once(WindowHandle::DESKTOP)
            .chain(self.order.iter().copied().flatten())
            .filter(|&handle| {
                self.is_window_visible(handle)
                    && self.listbox_redraw(handle)
                    && self.window(handle).is_ok_and(|window| {
                        window.menu_dirty || window.damage.kind() != RegionKind::Empty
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
        self.window_mut(handle)?.menu_dirty = false;
        Ok(())
    }
}

// Keep the region translation's temporaries off the stack while walking the
// window tree. Both operations use the GDI region type with inline storage.
#[inline(never)]
fn intersect_damage(visible: &Region, damage: &Region, origin: Point) -> Result<Region, Error> {
    Ok(visible.intersection(&damage.offset(origin)?)?)
}

fn paint_to_dc(
    gdi: &mut Gdi<'_>,
    dc: DcHandle,
    paint: &Paint,
    draw: impl FnOnce(&mut Gdi<'_>, DcHandle, &Paint) -> Result<(), dcpu32_gdi::Error>,
) -> Result<(), dcpu32_gdi::Error> {
    let origin = gdi.dc_origin(dc)?;
    let saved = gdi.save_dc(dc)?;
    if let Err(error) = gdi.save_vis_rgn(dc) {
        gdi.restore_dc(dc, saved)?;
        return Err(error);
    }
    let draw_result = (|| {
        gdi.select_clip_rgn(dc, None)?;
        gdi.set_dc_origin(dc, paint.origin)?;
        gdi.select_vis_region(dc, Some(&paint.visible))?;
        gdi.set_map_mode(dc, MapMode::Text)?;
        gdi.set_viewport_origin(dc, Point::new(0, 0))?;
        gdi.set_window_origin(dc, Point::new(0, 0))?;
        draw(gdi, dc, paint)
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
