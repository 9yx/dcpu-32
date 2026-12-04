use dcpu32_gdi::{BackgroundMode, DcHandle, Gdi, MapMode, Region, RegionKind, SurfaceSnapshot};

use crate::{
    menu_bar::rect_size,
    rects::{frame_edges, FRAME_STROKE},
    windows::origin,
    Error, Message, MessageFilter, Point, Rect, StaticKind, User, WindowHandle,
    COLOR_ACTIVECAPTION, COLOR_BACKGROUND, COLOR_CAPTIONTEXT, COLOR_INACTIVECAPTION,
    COLOR_WINDOWFRAME, MAX_WINDOWS, WM_ERASEBKGND, WM_NCPAINT, WM_PAINT, WS_CAPTION, WS_DLGFRAME,
};

/// Options for the OEM update-region operations on a window tree.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct UpdateOptions {
    /// Subtract the area from pending damage. Otherwise, add it.
    pub validate: bool,
    pub children: bool,
    pub non_client: bool,
    pub erase: bool,
}

pub struct Paint {
    origin: Point,
    visible: Region,
    /// Clipped update bounds in client coordinates.
    pub rect: Rect,
    pub erase_background: bool,
}

pub(crate) struct ClientPixels {
    pub(crate) origin: Point,
    pub(crate) size: Point,
    pub(crate) valid: Region,
}

/// Paint in window coordinates with the DC clipped to the visible frame.
pub type NonClientPaintProc = fn(
    &User, WindowHandle, &mut Gdi<'_>, DcHandle, &Paint,
) -> Result<(), dcpu32_gdi::Error>;

#[derive(Clone, Copy)]
pub(crate) struct NonClientPaintRequest {
    window: WindowHandle,
    default_frame: bool,
    custom: Option<NonClientPaintProc>,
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
    pub(crate) update: Region,
}

#[derive(Clone, Copy)]
pub(crate) struct EraseRequest {
    window: WindowHandle,
    dc: u32,
    brush: Option<EraseBrush>,
    dialog_only: bool,
}

#[derive(Clone, Copy)]
enum EraseBrush {
    Class,
    Dialog,
    ListBox,
}

impl PaintSession {
    pub const fn window(&self) -> WindowHandle {
        self.window
    }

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
    /// Observe the direct display updates that do not leave a WM_PAINT pending.
    pub fn take_display_redraw(&mut self) -> bool {
        core::mem::take(&mut self.display_redraw)
    }

    /// Check that the supplied paint session still owns its client DC.
    pub fn is_paint_active(&self, paint: &PaintSession) -> bool {
        self.window(paint.window).is_ok_and(|window| {
            window.paint_session.is_some_and(|active| active.dc == paint.dc && active.serial == paint.serial)
        })
    }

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
        let bounds = self.get_client_rect(handle)?;
        let window = self.window_mut(handle)?;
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
        let mut region = *region;
        region.intersect_rect(self.get_client_rect(handle)?);
        let window = self.window_mut(handle)?;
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

    /// Query pending damage and optionally erase its background before returning.
    /// Erasing leaves the damage available to WM_PAINT and BeginPaint.
    pub fn get_update_rect_with_erase(
        &mut self,
        window: WindowHandle,
        erase: bool,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
    ) -> Result<Option<Rect>, Error> {
        let node = self.window(window)?;
        if erase && node.erase {
            self.erase_pending_update(window, gdi, display)?;
        }
        self.get_update_rect(window)
    }

    fn erase_pending_update(
        &mut self,
        window: WindowHandle,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
    ) -> Result<(), Error> {
        let dc = self.get_update_erase_dc(window, gdi, display)?;
        let result = self.erase_update_region(window, gdi, display, dc);
        let release = self.release_update_erase_dc(window, dc, gdi);
        result.and(release)
    }

    #[inline(never)]
    fn erase_update_region(
        &mut self,
        window: WindowHandle,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
        dc: DcHandle,
    ) -> Result<(), Error> {
        // The OEM update DC uses normal client visibility when the region
        // is empty but the background erase flag is still pending.
        let empty = self.window(window)?.damage.rectangles().is_empty();
        let paint = self.paint_info(window, empty)?;
        gdi.bind_display_view(dc, paint.origin, &paint.visible, false)?;
        let restore_caret = self.caret_overlaps_paint(window, display, paint.origin, &paint.visible);
        if restore_caret {
            self.remove_painted_caret(gdi, display)?;
        }
        let pending_erase = self.erase_paint_background(window, dc, paint.rect, gdi, display);
        let caret = if restore_caret {
            self.paint_caret(window, gdi, display)
        } else {
            Ok(())
        };
        if !pending_erase? {
            if let Ok(node) = self.window_mut(window) {
                node.erase = false;
            }
        }
        caret
    }

    /// Combine a client rectangle with pending damage. A missing rectangle
    /// covers the whole client area. A missing window invalidates this desktop.
    pub fn comp_update_rect(
        &mut self,
        window: Option<WindowHandle>,
        rect: Option<Rect>,
        options: UpdateOptions,
    ) -> Result<(), Error> {
        let Some(window) = window else {
            self.invalidate_desktop();
            return Ok(());
        };
        let clipped = rect
            .map(|rect| self.get_client_rect(window).map(|bounds| bounds.intersection(rect)))
            .transpose()?;
        if clipped.is_some_and(Rect::is_empty) {
            return Ok(());
        }
        self.comp_update(window, clipped.as_ref().map(core::slice::from_ref), options)
    }

    /// USER.125 invalidates the rectangle in the named window and its descendants.
    pub fn invalidate_rect_oem(
        &mut self,
        window: Option<WindowHandle>,
        rect: Option<Rect>,
        erase: bool,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
    ) -> Result<(), Error> {
        let options = UpdateOptions { children: true, erase, ..UpdateOptions::default() };
        self.comp_update_rect_oem(window, rect, options, gdi, display)
    }

    /// USER.127 subtracts the rectangle in the named window and its descendants.
    pub fn validate_rect_oem(
        &mut self,
        window: Option<WindowHandle>,
        rect: Option<Rect>,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
    ) -> Result<(), Error> {
        let options = UpdateOptions { validate: true, children: true, ..UpdateOptions::default() };
        self.comp_update_rect_oem(window, rect, options, gdi, display)
    }

    /// USER.316 clips the request to the outer frame before combining it with
    /// each client's update area. A null HWND refreshes the desktop.
    pub fn comp_update_rect_oem(
        &mut self,
        window: Option<WindowHandle>,
        rect: Option<Rect>,
        options: UpdateOptions,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
    ) -> Result<(), Error> {
        let Some(window) = window else {
            return self.redraw_desktop_oem(gdi, display);
        };
        let rect = rect.map(|rect| self.clip_oem_update_rect(window, rect)).transpose()?;
        if rect.is_some_and(Rect::is_empty) {
            return Ok(());
        }
        self.comp_update_from(window, rect.as_ref().map(core::slice::from_ref), Point::default(), options)
    }

    /// Convert an OEM rectangle to screen coordinates and clip it to the source frame.
    pub fn clip_oem_update_rect(&self, window: WindowHandle, rect: Rect) -> Result<Rect, Error> {
        let frame = self.get_window_rect(window)?;
        let client = self.client_screen_rect(window)?;
        Ok(Rect::new(
            rect.left.saturating_add(client.left),
            rect.top.saturating_add(client.top),
            rect.right.saturating_add(client.left),
            rect.bottom.saturating_add(client.top),
        ).intersection(frame))
    }

    /// Apply a screen-space update to one window. Return whether to visit its children.
    pub fn apply_session_window_update(
        &mut self, window: WindowHandle, rect: Option<Rect>, options: UpdateOptions,
    ) -> Result<bool, Error> {
        if !self.accepts_tree_update(window)? {
            return Ok(false);
        }
        self.apply_update_region(
            window, rect.as_ref().map(core::slice::from_ref), Point::default(), options, options.non_client,
        )?;
        Ok(true)
    }

    #[inline(never)]
    fn redraw_desktop_oem(&mut self, gdi: &mut Gdi<'_>, display: DcHandle) -> Result<(), Error> {
        let desktop = WindowHandle::DESKTOP;
        let filled = self.fill_oem_desktop(gdi, display);
        if filled.is_ok() {
            self.discard_painted_caret();
            self.display_redraw = true;
        }
        let surface = filled.is_ok().then_some((gdi, display));
        let refresh = self.refresh_window_tree_oem(desktop, surface);
        filled?;
        refresh
    }

    // Drop the screen region before nested frame and erase callbacks use the guest stack.
    #[inline(never)]
    fn fill_oem_desktop(&self, gdi: &mut Gdi<'_>, display: DcHandle) -> Result<(), Error> {
        let bounds = self.get_client_rect(WindowHandle::DESKTOP)?;
        with_client_dc(gdi, display, Point::default(), &Region::rectangle(bounds), |gdi, dc| {
            self.fill_desktop_background(gdi, dc, bounds)
        }).map_err(Into::into)
    }

    /// Refresh the owner-local frame and background, leaving client paint queued.
    pub fn refresh_window_tree_oem(
        &mut self,
        root: WindowHandle,
        surface: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        self.comp_update(root, None, UpdateOptions {
            children: true, non_client: true, erase: true, ..UpdateOptions::default()
        })?;
        let scope = (root != WindowHandle::DESKTOP).then_some(root);
        self.invalidate_cached_dcs(scope);
        let Some((gdi, display)) = surface else { return Ok(()) };
        self.refresh_display_dcs(scope, gdi, display)?;
        let painted_root = core::iter::once(root).filter(|&window| window != WindowHandle::DESKTOP);
        let order = self.order;
        for handle in painted_root.chain(order.into_iter().flatten().filter(|&window| window != root)) {
            if handle != root && scope.is_some() && !self.is_descendant(root, handle) {
                continue;
            }
            if self.is_window_content_displayed(handle) && self.window(handle)?.non_client_dirty
                && !self.window(handle)?.non_client_painting
            {
                self.paint_non_client(handle, gdi, display)?;
            }
            if self.is_window_content_displayed(handle) && self.window(handle)?.erase {
                self.erase_pending_update(handle, gdi, display)?;
            }
        }
        self.display_redraw = true;
        Ok(())
    }

    /// Combine a region in the named window's client coordinates. Descendants
    /// each clip the same screen-space region to their own client bounds.
    pub fn comp_update_rgn(
        &mut self,
        window: WindowHandle,
        region: Option<&Region>,
        options: UpdateOptions,
    ) -> Result<(), Error> {
        self.comp_update(window, region.map(Region::rectangles), options)
    }

    /// USER.126 invalidates the region in the named window and its descendants.
    pub fn invalidate_rgn_oem(
        &mut self,
        window: WindowHandle,
        region: Option<&Region>,
        erase: bool,
    ) -> Result<(), Error> {
        self.comp_update_rgn(window, region, UpdateOptions { children: true, erase, ..UpdateOptions::default() })
    }

    /// USER.128 subtracts the region from the named window and its descendants.
    pub fn validate_rgn_oem(
        &mut self,
        window: WindowHandle,
        region: Option<&Region>,
    ) -> Result<(), Error> {
        self.comp_update_rgn(window, region, UpdateOptions { validate: true, children: true, ..UpdateOptions::default() })
    }

    fn comp_update(
        &mut self,
        window: WindowHandle,
        rects: Option<&[Rect]>,
        options: UpdateOptions,
    ) -> Result<(), Error> {
        let source = origin(self.client_screen_rect(window)?);
        self.comp_update_from(window, rects, source, options)
    }

    fn accepts_tree_update(&self, handle: WindowHandle) -> Result<bool, Error> {
        let node = self.window(handle)?;
        Ok(node.visible && !node.destroying
            && (node.icon_rect.is_none() || self.class_icon(handle).is_none()))
    }

    fn comp_update_from(
        &mut self, window: WindowHandle, rects: Option<&[Rect]>, source: Point, options: UpdateOptions,
    ) -> Result<(), Error> {
        let mut pending = [WindowHandle::DESKTOP; MAX_WINDOWS];
        pending[0] = window;
        let mut count = 1;
        while count != 0 {
            count -= 1;
            let handle = pending[count];
            if !self.accepts_tree_update(handle)? {
                continue;
            }
            let non_client = options.non_client || (!options.validate && handle != window);
            self.apply_update_region(handle, rects, source, options, non_client)?;
            if options.children {
                for child in self.children(handle) {
                    pending[count] = child;
                    count += 1;
                }
            }
        }
        Ok(())
    }

    // Keep region storage off the traversal stack. Erase is replaced by a
    // whole-client invalidation and starts afresh for a new partial region.
    #[inline(never)]
    fn apply_update_region(
        &mut self,
        window: WindowHandle,
        rects: Option<&[Rect]>,
        source: Point,
        options: UpdateOptions,
        non_client: bool,
    ) -> Result<(), Error> {
        let node = self.window(window)?;
        let keep_erase = if rects.is_some() {
            !node.damage.rectangles().is_empty()
        } else {
            options.validate
        };
        let erase = (keep_erase && node.erase) || options.erase;
        if let Some(rects) = rects {
            let destination = origin(self.client_screen_rect(window)?);
            let bounds = self.get_client_rect(window)?;
            let x = i64::from(source.x) - i64::from(destination.x);
            let y = i64::from(source.y) - i64::from(destination.y);
            let clip = |edge: i32, delta: i64, size: i32| {
                (i64::from(edge) + delta).clamp(0, i64::from(size.max(0))) as i32
            };
            let local = Region::from_disjoint_rects(
                rects.iter()
                    .map(|rect| Rect::new(
                        clip(rect.left, x, bounds.right),
                        clip(rect.top, y, bounds.bottom),
                        clip(rect.right, x, bounds.right),
                        clip(rect.bottom, y, bounds.bottom),
                    ))
                    .filter(|rect| !rect.is_empty()),
            )?;
            if options.validate {
                self.validate_rgn(window, Some(&local))?;
            } else {
                self.invalidate_rgn(window, &local, options.erase)?;
            }
        } else if options.validate {
            self.validate_rgn(window, None)?;
        } else {
            self.invalidate_rect(window, None, options.erase)?;
        }
        let node = self.window_mut(window)?;
        node.erase = erase;
        if !node.damage.rectangles().is_empty() {
            node.non_client_dirty |= non_client && node.has_non_client();
            self.new_message = true;
        }
        Ok(())
    }

    #[inline(never)]
    pub(crate) fn invalidate_rect_or_client(&mut self, handle: WindowHandle, rect: Rect) {
        if self.invalidate_rect(handle, Some(rect), true).is_err() {
            if let Ok(bounds) = self.get_client_rect(handle) {
                let window = self.window_mut(handle).unwrap();
                window.damage = Region::rectangle(bounds);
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

    /// Enumerate opaque child geometry for the frame rendered by this process.
    pub fn base_frame_children(
        &mut self, mut visit: impl FnMut(crate::SessionWindow, Rect) -> Result<(), Error>,
    ) -> Result<(), Error> {
        self.sync_session_top_level()?;
        for handle in self.order.into_iter().flatten() {
            let window = self.window(handle)?;
            if window.parent == WindowHandle::DESKTOP || !self.is_window_displayed(handle) {
                continue;
            }
            let mut bounds = self.get_window_rect(handle)?;
            let mut child = handle;
            let mut local = true;
            while child != WindowHandle::DESKTOP {
                let node = self.window(child)?;
                if node.session_parent.is_some()
                    || node.parent == WindowHandle::DESKTOP && (!node.session_ready || node.is_input_transparent())
                {
                    local = false;
                    break;
                }
                child = node.parent;
                bounds = bounds.intersection(self.client_screen_rect(child)?);
            }
            if !local || bounds.is_empty() {
                continue;
            }
            let parts = self.window_coverage(handle, self.get_window_rect(handle)?)?;
            let identity = self.session_window(handle)?;
            for rect in parts.into_iter().map(|rect| rect.intersection(bounds)).filter(|rect| !rect.is_empty()) {
                visit(identity, rect)?;
            }
        }
        self.sync_session_top_level()
    }

    #[inline(never)]
    pub(crate) fn capture_client_pixels(
        &self,
        handle: WindowHandle,
        display: DcHandle,
    ) -> Result<ClientPixels, Error> {
        let mut valid = Region::EMPTY;
        let bounds = self.capture_client_region(handle, display, &mut valid)?;
        Ok(ClientPixels { origin: origin(bounds), size: rect_size(bounds), valid })
    }

    #[inline(never)]
    pub(crate) fn with_preserved_client_pixels<T>(
        &mut self,
        handle: WindowHandle,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
        apply: impl FnOnce(&mut Self) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let Some((gdi, dc)) = display else {
            return apply(self);
        };
        let source = if self.is_iconic(handle) {
            None
        } else {
            self.capture_client_pixels(handle, dc).ok()
        };
        let result = apply(self)?;
        if let Some(mut source) = source {
            let _ = self.preserve_client_pixels(handle, &mut source, gdi, dc, None);
        }
        self.refresh_display_dcs(None, gdi, dc)?;
        Ok(result)
    }

    #[inline(never)]
    pub(crate) fn capture_client_region(
        &self,
        handle: WindowHandle,
        display: DcHandle,
        valid: &mut Region,
    ) -> Result<Rect, Error> {
        let bounds = self.client_screen_rect(handle)?;
        let size = rect_size(bounds);
        let local = Rect::new(0, 0, size.x, size.y);
        let window = self.window(handle)?;
        if window.paint_session.is_some()
            || (window.damage.kind() == RegionKind::Simple && window.damage.bounds() == local)
            || !self.is_window_displayed(handle)
        {
            valid.intersect_rect(Rect::default());
            return Ok(bounds);
        }
        *valid = Region::rectangle(bounds);
        self.clip_window_visibility(handle, valid)?;
        if valid.kind() != RegionKind::Empty {
            crate::scroll::remove_scroll_damage(valid, &window.damage, origin(bounds), local, None)?;
            if let Some(caret) = self.painted_caret_region(display) {
                for &rect in caret.rectangles() {
                    crate::scroll::subtract_scroll_rect(valid, rect, Point::default())?;
                }
            }
        }
        Ok(bounds)
    }

    #[inline(never)]
    pub(crate) fn preserve_client_pixels(
        &mut self,
        handle: WindowHandle,
        source: &mut ClientPixels,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
        snapshot: Option<&SurfaceSnapshot<'_>>,
    ) -> Result<(), Error> {
        if source.valid.kind() == RegionKind::Empty {
            return Ok(());
        }
        let bounds = self.client_screen_rect(handle)?;
        if self.class_requires_redraw(handle, source.size, rect_size(bounds))? {
            return Ok(());
        }
        let destination = origin(bounds);
        let subtract = |a: i32, b: i32| a.checked_sub(b).ok_or(Error::InvalidParameter);
        let delta = Point::new(
            subtract(destination.x, source.origin.x)?,
            subtract(destination.y, source.origin.y)?,
        );
        let reverse = Point::new(subtract(0, destination.x)?, subtract(0, destination.y)?);
        self.clip_client_copy(handle, &mut source.valid, delta, gdi.dc_surface_bounds(display)?)?;
        if source.valid.kind() == RegionKind::Empty {
            return Ok(());
        }
        if delta != Point::default() {
            crate::scroll::copy_screen_pixels(gdi, display, &source.valid, delta, snapshot)?;
        }
        self.validate_copied_client_pixels(handle, &source.valid, reverse)
    }

    // Keep temporary regions off the guest stack during the GDI copy.
    #[inline(never)]
    fn clip_client_copy(
        &self,
        handle: WindowHandle,
        valid: &mut Region,
        delta: Point,
        bounds: Rect,
    ) -> Result<(), Error> {
        if !self.is_window_displayed(handle) {
            valid.intersect_rect(Rect::default());
            return Ok(());
        }
        valid.intersect_rect(bounds);
        *valid = valid.offset(delta)?;
        valid.intersect_rect(bounds.intersection(self.client_screen_rect(handle)?));
        self.clip_window_visibility(handle, valid)?;
        Ok(())
    }

    #[inline(never)]
    fn validate_copied_client_pixels(
        &mut self,
        handle: WindowHandle,
        copied: &Region,
        reverse: Point,
    ) -> Result<(), Error> {
        self.validate_rgn(handle, Some(&copied.offset(reverse)?))
    }

    pub(crate) fn visible_window_region(
        &self,
        handle: WindowHandle,
        bounds: Rect,
    ) -> Result<Region, Error> {
        if !self.is_window_displayed(handle) {
            return Ok(Region::EMPTY);
        }
        let mut visible = Region::rectangle(bounds);
        self.clip_window_visibility(handle, &mut visible)?;
        Ok(visible)
    }

    #[inline(never)]
    fn clip_window_visibility(
        &self,
        handle: WindowHandle,
        visible: &mut Region,
    ) -> Result<(), Error> {
        let client = self.client_screen_rect(handle)?;
        for child in self
            .children(handle)
            .filter(|&child| self.is_window_displayed(child))
        {
            self.subtract_window(visible, child, client)?;
        }
        let mut child = handle;
        while child != WindowHandle::DESKTOP && visible.kind() != RegionKind::Empty {
            let node = self.window(child)?;
            if let Some(parent) = node.session_parent {
                visible.intersect_rect(parent.client);
            }
            let parent = node.parent;
            let client = self.client_screen_rect(parent)?;
            visible.intersect_rect(client);
            for sibling in self
                .children(parent)
                .rev()
                .take_while(|&candidate| candidate != child)
            {
                if self.is_window_displayed(sibling) {
                    self.subtract_window(visible, sibling, client)?;
                }
            }
            child = parent;
        }
        Ok(())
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
        let client = node.session_parent.map_or(client, |parent| client.intersection(parent.client));
        let parts = self.window_coverage(cover, rect)?;
        for edge in parts.into_iter().map(|edge| edge.intersection(client)).filter(|edge| !edge.is_empty()) {
            visible.exclude_rect(edge)?;
        }
        Ok(())
    }

    fn window_coverage(&self, handle: WindowHandle, rect: Rect) -> Result<[Rect; 4], Error> {
        let node = self.window(handle)?;
        Ok(node
            .button
            .and_then(|button| button.group_coverage(rect))
            .or_else(|| {
                matches!(node.static_kind, Some(StaticKind::Frame(_)))
                    .then(|| frame_edges(rect))
            })
            .unwrap_or([rect, Rect::default(), Rect::default(), Rect::default()]))
    }

    pub fn begin_paint(&mut self, handle: WindowHandle) -> Result<Paint, Error> {
        let paint = self.paint_info(handle, false)?;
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
        if window.paint_session.is_some() || window.non_client_painting {
            return Err(dcpu32_gdi::Error::InUse.into());
        }
        if window.has_non_client() && window.non_client_dirty {
            self.paint_non_client(handle, gdi, display)?;
        }
        let serial = self.next_paint_session;
        let next_serial = serial.checked_add(1).ok_or(Error::Capacity)?;
        let dc = self.get_dc(Some(handle), gdi, display)?;
        let update = self.window(handle)?.damage;
        let (rect, needs_erase, restore_caret) =
            match self.configure_paint_dc(handle, gdi, dc, display) {
                Ok(configured) => configured,
                Err(error) => {
                    self.release_dc_lease(Some(handle), dc, gdi)?;
                    return Err(error);
                }
            };
        self.next_paint_session = next_serial;
        self.window_mut(handle)?.paint_session = Some(ActivePaint { dc, serial, update });
        let erase_background = if needs_erase && !rect.is_empty() {
            self.erase_paint_background(handle, dc, rect, gdi, display)?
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

    pub(crate) fn default_erase_background(
        &mut self,
        window: WindowHandle,
        dc: u32,
        gdi: Option<&mut Gdi<'_>>,
    ) -> i32 {
        if self.defer_background_erase(window, dc, EraseBrush::Class) {
            return 0;
        }
        let Some(gdi) = gdi else { return 0 };
        let (Ok(dc), Ok(rect)) = (gdi.dc_from_raw(dc), self.get_client_rect(window)) else {
            return 0;
        };
        i32::from(self.erase_class_background(window, dc, rect, gdi))
    }

    pub(crate) fn defer_dialog_erase(&mut self, window: WindowHandle, dc: u32) {
        self.defer_background_erase(window, dc, EraseBrush::Dialog);
    }

    pub(crate) fn defer_listbox_erase(&mut self, window: WindowHandle, dc: u32) {
        self.defer_background_erase(window, dc, EraseBrush::ListBox);
    }

    pub(crate) fn dispatch_dialog_erase_on_display(
        &mut self,
        window: WindowHandle,
        message: Message,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
    ) -> Result<i32, Error> {
        let previous = self.erase_request.replace(EraseRequest {
            window,
            dc: message.wparam,
            brush: None,
            dialog_only: true,
        });
        let result = self.dispatch_local_message(message, Some((&mut *gdi, display)));
        let request = core::mem::replace(&mut self.erase_request, previous);
        let result = result?;
        if result != 0 || !matches!(request.and_then(|request| request.brush), Some(EraseBrush::Dialog)) {
            return Ok(result);
        }
        let (Ok(dc), Ok(rect)) = (gdi.dc_from_raw(message.wparam), self.get_client_rect(window)) else {
            return Ok(0);
        };
        Ok(i32::from(self.erase_dialog_background(window, dc, rect, gdi).is_ok()))
    }

    fn defer_background_erase(&mut self, window: WindowHandle, dc: u32, brush: EraseBrush) -> bool {
        let Some(request) = self.erase_request.as_mut().filter(|request| {
            request.window == window && request.dc == dc
                && (!request.dialog_only || matches!(brush, EraseBrush::Dialog))
        }) else { return false };
        request.brush = Some(brush);
        true
    }

    fn erase_class_background(
        &self,
        window: WindowHandle,
        dc: DcHandle,
        rect: Rect,
        gdi: &mut Gdi<'_>,
    ) -> bool {
        match self.class_background(window) {
            Some(crate::windows::ClassBackground::Brush(raw)) => gdi.brush_from_raw(raw)
                .and_then(|brush| gdi.erase_client_background(dc, rect, brush))
                .unwrap_or(false),
            Some(crate::windows::ClassBackground::SystemColor(index)) => gdi
                .erase_client_background_color(dc, rect, self.get_sys_color(index))
                .unwrap_or(false),
            None => false,
        }
    }

    #[inline(never)]
    fn erase_paint_background(
        &mut self,
        handle: WindowHandle,
        dc: DcHandle,
        rect: Rect,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
    ) -> Result<bool, Error> {
        if handle == WindowHandle::DESKTOP {
            self.fill_desktop_background(gdi, dc, rect)?;
            return Ok(false);
        }
        let previous = self.erase_request.replace(EraseRequest {
            window: handle,
            dc: dc.raw(),
            brush: None,
            dialog_only: false,
        });
        let display = self.is_iconic(handle).then_some((&mut *gdi, display));
        let result = self.send_local_message(
            Message::window(handle, WM_ERASEBKGND, dc.raw(), 0),
            display,
        );
        let request = core::mem::replace(&mut self.erase_request, previous);
        if result? != 0 {
            return Ok(false);
        }
        Ok(match request.and_then(|request| request.brush) {
            Some(EraseBrush::Class) => !self.erase_class_background(handle, dc, rect, gdi),
            Some(EraseBrush::Dialog) => self.erase_dialog_background(handle, dc, rect, gdi).is_err(),
            Some(EraseBrush::ListBox) => self.erase_listbox_background(handle, gdi, dc).is_err(),
            None => true,
        })
    }

    #[inline(never)]
    fn configure_paint_dc(
        &mut self,
        handle: WindowHandle,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        display: DcHandle,
    ) -> Result<(Rect, bool, bool), Error> {
        let paint = self.paint_info(handle, false)?;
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
                    self.invalidate_rect_or_client(paint.window, caret.rect);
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
        if window.paint_session.is_some() || window.non_client_painting {
            return Err(dcpu32_gdi::Error::InUse.into());
        }
        if self.icon_name_window == Some(handle) {
            let source = window.owner.ok_or(Error::InvalidWindow)?;
            let fallback = *self.caption_name(window);
            return self.icon_name_window_proc(
                Message::window(handle, WM_PAINT, 0, 0), source, fallback.as_bytes(), gdi, dc,
            ).map(|_| ());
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
        if self.window(handle)?.edit.as_ref().is_some_and(|edit| !edit.redraw) {
            return Ok(());
        }
        if self.is_iconic(handle) {
            let bounds = self.get_client_rect(handle)?;
            let dragging = self.window_move.is_some_and(|tracking| tracking.iconic && tracking.window == handle);
            self.paint_client(handle, gdi, dc, |user, gdi, dc, _| {
                user.draw_icon_slot(handle, dragging, bounds, gdi, dc)
            })?;
            self.window_mut(handle)?.non_client_dirty = false;
            return Ok(());
        }
        if let Some(popup) = self.tracked_popup_window(handle) {
            let bounds = self.get_client_rect(handle)?;
            return self.paint_client(handle, gdi, dc, |user, gdi, dc, _| {
                user.render_menu_popup(popup, bounds, gdi, dc)
            });
        }
        let kind = self.control_color_kind(handle);
        if self.window(handle)?.dialog.is_some() && kind != Some(crate::ControlColor::MessageBox) {
            self.get_update_rect_with_erase(handle, true, gdi, dc)?;
            return self.paint_client(handle, gdi, dc, |_, gdi, dc, paint| draw(gdi, dc, paint));
        }
        if self.window(handle)?.class == Some(crate::ClassHandle::LISTBOX) {
            return self.paint_listbox_client(handle, gdi, dc, false);
        }
        let colors = if let Some(kind) = kind
            .filter(|_| self.is_window_content_displayed(handle) && self.listbox_redraw(handle))
            .filter(|_| self.get_update_rect(handle).ok().flatten().is_some())
        {
            gdi.dc_from_raw(dc.raw())?;
            let colors = self.control_paint(handle, kind, gdi, dc)?;
            if !self.is_window_content_displayed(handle) {
                return Ok(());
            }
            colors
        } else {
            self.default_control_paint()
        };
        if let Some(edit) = &self.window(handle)?.edit {
            if !edit.redraw {
                return Ok(());
            }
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
            return self.paint_client(handle, gdi, dc, |user, gdi, dc, paint| {
                if kind == StaticKind::UserItem {
                    if paint.erase_background {
                        colors.erase(gdi, dc, paint.rect)?;
                    }
                    draw(gdi, dc, paint)
                } else {
                    user.render_static(handle, kind, bounds, gdi, dc, colors)
                }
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
                user.fill_desktop_background(gdi, dc, paint.rect)?;
            }
            draw(gdi, dc, paint)
        })
    }

    /// USER.330 erases a screen rectangle after applying tile and popup visibility.
    pub fn erase_tiled_background(
        &self, rect: Rect, gdi: &mut Gdi<'_>, display: DcHandle,
    ) -> Result<(), Error> {
        let mut visible = Region::EMPTY;
        if !self.popup_visibility_before(None, &mut visible)? {
            visible.set_rectangle(rect.intersection(self.tiled_area()));
            self.clip_window_visibility(WindowHandle::DESKTOP, &mut visible)?;
        }
        with_client_dc(gdi, display, Point::default(), &visible, |gdi, dc| {
            self.fill_desktop_background(gdi, dc, rect)
        })?;
        Ok(())
    }

    /// USER.380 selects screen visibility above the specified top-level popup.
    /// No active popups or stopping at the first one preserves the DC's region.
    pub fn select_popup_visibility(
        &self, gdi: &mut Gdi<'_>, dc: DcHandle, stop: Option<WindowHandle>,
    ) -> Result<(), Error> {
        let mut region = Region::EMPTY;
        if self.popup_visibility_before(stop, &mut region)? {
            gdi.select_vis_region(dc, Some(&region))?;
        }
        Ok(())
    }

    pub(crate) fn popup_visibility_before(
        &self, stop: Option<WindowHandle>, visible: &mut Region,
    ) -> Result<bool, Error> {
        if !self.any_popup() {
            return Ok(false);
        }
        let mut popups = self.children(WindowHandle::DESKTOP).rev().filter(|&child| {
            self.window(child).is_ok_and(|node| node.popup && !node.is_child_window()
                && node.session_parent.is_none()
                && node.icon_rect.is_none())
        }).peekable();
        if popups.peek().copied() == stop {
            return Ok(false);
        }
        visible.set_rectangle(self.get_client_rect(WindowHandle::DESKTOP)?);
        for popup in popups.take_while(|&window| Some(window) != stop) {
            if !self.is_window_displayed(popup) {
                continue;
            }
            visible.exclude_rect(self.get_window_rect(popup)?)?;
            if visible.kind() == RegionKind::Empty {
                break;
            }
        }
        Ok(true)
    }

    pub(crate) fn paint_exposed_desktop(
        &self, gdi: &mut Gdi<'_>, display: DcHandle, rect: Rect,
    ) -> Result<(), Error> {
        if rect.is_empty() {
            return Ok(());
        }
        let visible = self.visible_window_region(WindowHandle::DESKTOP, rect)?;
        with_client_dc(gdi, display, Point::default(), &visible, |gdi, dc| {
            self.fill_desktop_background(gdi, dc, rect)
        })?;
        Ok(())
    }

    pub(crate) fn fill_desktop_background(
        &self,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        rect: Rect,
    ) -> Result<(), dcpu32_gdi::Error> {
        let color = match self.class_background(WindowHandle::DESKTOP) {
            Some(crate::windows::ClassBackground::Brush(raw)) => {
                return gdi.erase_client_background(dc, rect, gdi.brush_from_raw(raw)?).map(|_| ());
            }
            Some(crate::windows::ClassBackground::SystemColor(index)) => self.get_sys_color(index),
            None => self.get_sys_color(COLOR_BACKGROUND),
        };
        gdi.fill_device_brush_rect(dc, rect, color, Point::default())
    }

    // Keep the client's inline region workspace out of the menu text path.
    #[inline(never)]
    pub(crate) fn paint_client(
        &mut self,
        handle: WindowHandle,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        draw: impl FnOnce(&Self, &mut Gdi<'_>, DcHandle, &Paint) -> Result<(), dcpu32_gdi::Error>,
    ) -> Result<(), Error> {
        self.paint_client_if_drawn(handle, gdi, dc, |user, gdi, dc, paint| {
            draw(user, gdi, dc, paint).map(|()| true)
        })
    }

    fn paint_client_if_drawn<E: Into<Error> + From<dcpu32_gdi::Error>>(
        &mut self,
        handle: WindowHandle,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        draw: impl FnOnce(&mut Self, &mut Gdi<'_>, DcHandle, &Paint) -> Result<bool, E>,
    ) -> Result<(), Error> {
        let mut paint = self.paint_info(handle, false)?;
        if paint.visible.kind() != RegionKind::Empty {
            let restore_caret =
                self.caret_overlaps_paint(handle, dc, paint.origin, &paint.visible);
            if restore_caret {
                self.remove_painted_caret(gdi, dc)?;
                paint.erase_background = true;
            } else if self.menu_popup.is_some_and(|popup| popup.is_dropdown() && popup.window == handle) {
                self.discard_copied_caret(dc, paint.visible.rectangles());
            }
            let drawn = with_client_dc_result(gdi, dc, paint.origin, &paint.visible, |gdi, dc| {
                draw(self, gdi, dc, &paint)
            });
            let caret = if restore_caret {
                self.paint_caret(handle, gdi, dc)
            } else {
                Ok(())
            };
            let complete = drawn.map_err(Into::into)?;
            caret?;
            if !complete {
                return Ok(());
            }
        }
        self.validate_rect(handle, None)
    }

    #[inline(never)]
    pub(crate) fn paint_listbox_client(
        &mut self, handle: WindowHandle, gdi: &mut Gdi<'_>, dc: DcHandle, keep_thumb: bool,
    ) -> Result<(), Error> {
        let window = self.window(handle)?;
        if window.paint_session.is_some() || window.non_client_painting {
            return Err(dcpu32_gdi::Error::InUse.into());
        }
        if !self.listbox_redraw(handle) || !self.is_window_content_displayed(handle) {
            return Ok(());
        }
        let bounds = self.get_client_rect(handle)?;
        self.prepare_listbox_paint(handle, gdi, dc, bounds, keep_thumb)?;
        self.paint_client_if_drawn(handle, gdi, dc, |user, gdi, dc, _| {
            user.render_listbox(handle, bounds, gdi, dc)
        })
    }

    pub fn update_window(&mut self, handle: WindowHandle) -> Result<(), Error> {
        self.update_window_impl(handle, None)
    }

    /// Synchronously deliver pending paint messages with the desktop surface available.
    pub fn update_window_on_display(
        &mut self, handle: WindowHandle, gdi: &mut Gdi<'_>, dc: DcHandle,
    ) -> Result<(), Error> {
        self.update_window_impl(handle, Some((gdi, dc)))
    }

    fn update_window_impl(
        &mut self, handle: WindowHandle, mut display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        self.window(handle)?;
        if !self.is_window_displayed(handle) {
            return Ok(());
        }
        if self.window(handle)?.paint_session.is_none()
            && (self.window(handle)?.non_client_dirty
                || self.get_update_rect(handle)?.is_some())
        {
            let display = display.as_mut().map(|(gdi, dc)| (&mut **gdi, *dc));
            self.send_local_message(Message::window(handle, WM_PAINT, 0, 0), display)?;
        }
        let children = self.order;
        for child in children.into_iter().flatten() {
            if self
                .window(child)
                .is_ok_and(|window| window.parent == handle)
            {
                let display = display.as_mut().map(|(gdi, dc)| (&mut **gdi, *dc));
                self.update_window_impl(child, display)?;
            }
        }
        Ok(())
    }

    fn paint_info(&self, handle: WindowHandle, whole_client: bool) -> Result<Paint, Error> {
        let window = self.window(handle)?;
        let origin = origin(self.client_screen_rect(handle)?);
        let visible = self.visible_region(handle)?;
        let visible = if whole_client {
            visible
        } else {
            intersect_damage(&visible, &window.damage, origin)?
        };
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
        self.update_icon_band();
        // A topology change may expose areas of any window, including the
        // desktop itself. Visibility still bounds all writes during painting.
        self.discard_painted_caret();
        self.new_message = true;
        for window in self.windows.iter_mut().flatten() {
            window.damage = Region::rectangle(window.client_rect(&self.menus));
            window.erase = true;
            window.non_client_dirty = window.has_non_client();
        }
    }

    #[inline(never)]
    pub(crate) fn invalidate_moved_conversion_window(
        &mut self,
        handle: WindowHandle,
        previous: Rect,
        current: Rect,
        display: DcHandle,
    ) -> Result<(), Error> {
        let client = self.get_client_rect(handle)?;
        let window = self.window_mut(handle)?;
        window.damage.intersect_rect(client);
        if window.damage.kind() == RegionKind::Empty {
            window.erase = false;
        }
        if !self.is_window_content_displayed(handle) {
            return Ok(());
        }
        let changed = [previous, current];
        self.discard_copied_caret(display, &changed);
        self.invalidate_exposed_impl(previous, true);
        self.invalidate_exposed(current);
        Ok(())
    }

    pub(crate) fn invalidate_exposed(&mut self, bounds: Rect) {
        self.invalidate_exposed_impl(bounds, false);
    }

    #[inline(never)]
    fn invalidate_exposed_impl(&mut self, bounds: Rect, defer_child_frames: bool) {
        for handle in core::iter::once(WindowHandle::DESKTOP).chain(self.order.into_iter().flatten()) {
            if !self.is_window_displayed(handle) {
                continue;
            }
            let Ok(outer) = self.get_window_rect(handle) else {
                continue;
            };
            let mut exposed = bounds.intersection(outer);
            let mut child = handle;
            while child != WindowHandle::DESKTOP && !exposed.is_empty() {
                let parent = self.window(child).unwrap().parent;
                let Ok(client) = self.client_screen_rect(parent) else {
                    exposed = Rect::default();
                    break;
                };
                exposed = exposed.intersection(client);
                child = parent;
            }
            if exposed.is_empty() {
                continue;
            }
            let Ok(client) = self.client_screen_rect(handle) else {
                continue;
            };
            let local = exposed.intersection(client);
            if !local.is_empty() {
                self.invalidate_rect_or_client(handle, Rect::new(
                    local.left - client.left,
                    local.top - client.top,
                    local.right - client.left,
                    local.bottom - client.top,
                ));
            }
            if exposed != local || (defer_child_frames && self.window(handle)
                .is_ok_and(crate::Window::is_child_window))
            {
                let window = self.window_mut(handle).unwrap();
                if window.has_non_client() {
                    window.non_client_dirty = true;
                    self.new_message = true;
                }
            }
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

    /// Run custom frame drawing for the current WM_NCPAINT. If the window
    /// procedure also calls DefWindowProc, the default frame is drawn first.
    pub fn set_non_client_paint(
        &mut self,
        handle: WindowHandle,
        draw: NonClientPaintProc,
    ) -> Result<(), Error> {
        let request = self.non_client_paint_request.as_mut()
            .filter(|request| request.window == handle)
            .ok_or(Error::InvalidParameter)?;
        request.custom = Some(draw);
        Ok(())
    }

    pub(crate) fn request_default_non_client_paint(&mut self, handle: WindowHandle) {
        if let Some(request) = self.non_client_paint_request.as_mut()
            .filter(|request| request.window == handle)
        {
            request.default_frame = true;
        } else if let Ok(window) = self.window_mut(handle) {
            if window.has_non_client() {
                window.non_client_dirty = true;
                self.new_message = true;
            }
        }
    }

    /// Paint the moved popup first, then the dirty top-level frames intersecting
    /// its old bounds. Descendant and client damage use normal paint delivery.
    pub(crate) fn paint_moved_popup_frames(
        &mut self,
        moved: WindowHandle,
        previous: Rect,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
    ) -> Result<(), Error> {
        let order = self.order;
        for handle in core::iter::once(moved)
            .chain(order.into_iter().rev().flatten().filter(|&handle| handle != moved))
        {
            if handle != moved && (self.window_move.is_some() || self.menu_popup.is_some()) {
                continue;
            }
            if self.window(handle).is_ok_and(|window| {
                !window.is_child_window()
                    && window.non_client_dirty
                    && !window.non_client_painting
            }) && self.is_window_content_displayed(handle)
                && (handle == moved || self.get_window_rect(handle)
                    .is_ok_and(|bounds| !bounds.intersection(previous).is_empty()))
            {
                let erase = self.paint_non_client(handle, gdi, display)?;
                if erase && handle != moved && self.is_window_content_displayed(handle) {
                    self.window_mut(handle)?.erase = true;
                    self.erase_pending_update(handle, gdi, display)?;
                }
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn paint_non_client(
        &mut self,
        handle: WindowHandle,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
    ) -> Result<bool, Error> {
        let window = self.window(handle)?;
        if window.non_client_painting {
            return Err(dcpu32_gdi::Error::InUse.into());
        }
        if !window.has_non_client() || !self.is_window_content_displayed(handle) {
            return Ok(false);
        }
        let window = self.window_mut(handle)?;
        window.non_client_painting = true;
        window.non_client_dirty = false;
        let previous = self.non_client_paint_request.replace(NonClientPaintRequest {
            window: handle,
            default_frame: false,
            custom: None,
        });
        let result = self.send_message(handle, WM_NCPAINT, 0, 0);
        let request = core::mem::replace(&mut self.non_client_paint_request, previous).unwrap();
        let result = result.and_then(|value| {
            if self.is_window_content_displayed(handle) && self.window(handle)?.has_non_client() {
                if request.default_frame {
                    self.paint_default_frame(handle, gdi, dc)?;
                }
                if let Some(draw) = request.custom {
                    self.paint_custom_frame(handle, gdi, dc, draw)?;
                }
            }
            Ok(value != 0)
        });
        if let Ok(window) = self.window_mut(handle) {
            window.non_client_painting = false;
            if result.is_err() && window.has_non_client() {
                window.non_client_dirty = true;
                self.new_message = true;
            }
        }
        result
    }

    #[inline(never)]
    fn paint_default_frame(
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
        self.paint_menu_bar(handle, gdi, dc)
    }

    #[inline(never)]
    pub(crate) fn visible_frame_region(
        &self,
        handle: WindowHandle,
        bounds: Rect,
        exclude_client: bool,
    ) -> Result<Region, Error> {
        let mut visible = self.visible_window_region(handle, bounds)?;
        if exclude_client || self.window(handle)?.client_override.is_some() {
            visible.exclude_rect(self.client_screen_rect(handle)?)?;
        }
        Ok(visible)
    }

    #[inline(never)]
    fn paint_custom_frame(
        &self,
        handle: WindowHandle,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        draw: NonClientPaintProc,
    ) -> Result<(), Error> {
        let bounds = self.get_window_rect(handle)?;
        let visible = self.visible_frame_region(handle, bounds, true)?;
        if visible.kind() != RegionKind::Empty {
            let origin = origin(bounds);
            let rect = visible.bounds();
            let paint = Paint {
                origin,
                visible,
                rect: Rect::new(rect.left - origin.x, rect.top - origin.y, rect.right - origin.x, rect.bottom - origin.y),
                erase_background: false,
            };
            paint_to_dc(gdi, dc, &paint, |gdi, dc, paint| draw(self, handle, gdi, dc, paint))?;
        }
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
        let frame = node.scroll_frame(self.get_window_rect(handle)?, &self.menus);
        let colors = crate::control_color::ControlPaint {
            text: self.get_sys_color(crate::COLOR_WINDOWTEXT),
            background: self.get_sys_color(crate::COLOR_WINDOW),
            brush: None,
        };
        for (bar, bounds) in node.frame_scrollbars.into_iter().zip(frame.bars) {
            let Some(bar) = bar.filter(|_| !bounds.is_empty()) else {
                continue;
            };
            let visible = self.visible_frame_region(handle, bounds, false)?;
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
            let visible = self.visible_frame_region(handle, corner, false)?;
            if visible.kind() != RegionKind::Empty {
                with_client_dc(gdi, dc, origin(corner), &visible, |gdi, dc| {
                    let local = Rect::new(
                        0,
                        0,
                        corner.right - corner.left,
                        corner.bottom - corner.top,
                    );
                    crate::scrollbar::draw_scroll_corner(gdi, dc, local, colors, node.frame_style & crate::WS_SIZEBOX != 0)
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
        let visible = self.visible_frame_region(handle, bounds, false)?;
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
                    let title = self.caption_name(node).as_bytes();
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
        if !filter.includes_id(WM_PAINT) {
            return None;
        }
        let mut current_process = None;
        self.paint_window_order()
            .filter(|&handle| {
                self.is_window_displayed(handle)
                    && self.listbox_redraw(handle)
                    && self.window(handle).is_ok_and(|window| {
                        window.paint_session.is_none()
                            && (window.non_client_dirty
                                || (window.damage.kind() != RegionKind::Empty
                                    && window.edit.as_ref().is_none_or(|edit| edit.redraw)))
                    })
            })
            .map(|handle| Message::window(handle, WM_PAINT, 0, 0))
            .filter(|&message| self.matches(message, filter))
            .find(|message| {
                let Some(session) = self.window_session else { return true };
                let mut handle = message.window;
                while let Some(window) = handle.and_then(|handle| self.window(handle).ok()) {
                    if let Some(owner) = window.session_window {
                        return *current_process.get_or_insert_with(|| (session.process)().ok()) == Some(owner.process);
                    }
                    // Unpublished child controls belong to the containing window.
                    handle = (window.parent != WindowHandle::DESKTOP).then_some(window.parent);
                }
                true
            })
    }

    #[inline(never)]
    pub fn draw_menu_bar(
        &mut self,
        handle: WindowHandle,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
    ) -> Result<(), Error> {
        self.draw_menu_bar_with_metrics(handle, gdi, dc, false)
    }

    #[inline(never)]
    fn draw_menu_bar_with_metrics(
        &mut self,
        handle: WindowHandle,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        oem: bool,
    ) -> Result<(), Error> {
        if self.window(handle)?.non_client_painting {
            return Err(dcpu32_gdi::Error::InUse.into());
        }
        let previous_bounds = self.client_screen_rect(handle)?;
        let descendants = self.snapshot_descendant_origins(handle);
        let measurement = self.get_menu(handle)?.filter(|_| oem)
            .and_then(|menu| self.menus.measure_oem_bar_sizes(menu, gdi, dc).ok().map(|sizes| (menu, sizes)));
        if oem {
            self.invalidate_cached_dcs(Some(handle));
        }
        self.with_measured_menu_bar(handle, measurement, |user| {
            user.commit_menu_layout(handle, Some((gdi, dc)))
        })?;
        let committed_origin = self.publish_changed_client_bounds(handle, previous_bounds)?;
        if oem {
            let _ = self.refresh_display_dcs(None, gdi, dc);
        }
        let paint = self.paint_committed_menu_layout(handle, gdi, dc, oem);
        if !oem {
            paint?;
        }
        self.notify_descendant_moves(&descendants, origin(previous_bounds), committed_origin);
        paint
    }

    /// USER.160 accepts an invisible or iconic window without updating its frame.
    pub fn draw_menu_bar_oem(
        &mut self,
        handle: WindowHandle,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
    ) -> bool {
        let Ok(node) = self.window(handle) else { return false };
        if node.class.is_none() || node.is_child_window() || node.destroying {
            return false;
        }
        if self.is_window_visible(handle) {
            // The common OEM helper overwrites AX with 1 after the frame update.
            let _ = self.draw_menu_bar_with_metrics(handle, gdi, dc, true);
        }
        true
    }

    pub(crate) fn paint_committed_menu_layout(
        &mut self,
        handle: WindowHandle,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        notify_after_failure: bool,
    ) -> Result<(), Error> {
        if self.is_window_content_displayed(handle) && !self.is_iconic(handle) {
            let paint = self.paint_non_client(handle, gdi, dc);
            if (paint.is_ok() || notify_after_failure) && self.is_window(handle) {
                self.notify_menu_layout(handle)?;
            }
            paint?;
        }
        Ok(())
    }

    #[inline(never)]
    pub(crate) fn paint_menu_bar(
        &mut self,
        handle: WindowHandle,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
    ) -> Result<(), Error> {
        let bounds = self.menu_bar_bounds(handle)?;
        if !bounds.is_empty() {
            let window = self.window(handle)?;
            let visible = self.visible_frame_region(handle, bounds, false)?;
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
        Ok(())
    }
}

// Keep the region translation's temporaries off the stack while walking the
// window tree. Both operations use the GDI region type with inline storage.
#[inline(never)]
pub(crate) fn intersect_damage(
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
    with_client_dc_result(gdi, dc, client_origin, visible, draw)
}

fn with_client_dc_result<T, E: From<dcpu32_gdi::Error>>(
    gdi: &mut Gdi<'_>,
    dc: DcHandle,
    client_origin: Point,
    visible: &Region,
    draw: impl FnOnce(&mut Gdi<'_>, DcHandle) -> Result<T, E>,
) -> Result<T, E> {
    let origin = gdi.dc_origin(dc)?;
    let saved = gdi.save_dc(dc)?;
    if let Err(error) = gdi.save_vis_rgn(dc) {
        gdi.restore_dc(dc, saved)?;
        return Err(error.into());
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
    let result = draw_result?;
    reset_clip?;
    restore_origin?;
    restore_state?;
    restore_visible?;
    Ok(result)
}
