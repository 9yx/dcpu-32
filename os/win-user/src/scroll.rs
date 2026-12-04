use dcpu32_gdi::{DcHandle, Gdi, Region, RegionKind, Rop3, SurfaceSnapshot};

use crate::{
    paint::with_client_dc, rects::offset_rect, windows::origin, Error, Point, Rect, User,
    WindowHandle, MAX_WINDOWS, WM_MOVE,
};

#[derive(Clone, Copy, Debug)]
pub struct ScrollWindowSpec {
    /// Device units. Positive coordinates move content right and down.
    pub delta: Point,
    /// Client rectangle to move. None also moves children and the owned caret.
    pub area: Option<Rect>,
    /// Client rectangle limiting the affected pixels. None uses the client area.
    pub clip: Option<Rect>,
}

#[derive(Clone, Copy)]
struct ChildMove {
    handle: WindowHandle,
    old: Rect,
    new: Rect,
}

impl User {
    /// Scroll the window in the desktop surface selected into dc.
    /// Invalidate pixels that are uncovered or lack a valid visible source.
    #[inline(never)]
    pub fn scroll_window(
        &mut self,
        window: WindowHandle,
        spec: ScrollWindowSpec,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
    ) -> Result<(), Error> {
        let client = self.get_client_rect(window)?;
        if spec.delta == Point::default() {
            return Ok(());
        }
        if spec.area.is_none() {
            return self.scroll_window_with_children(window, spec, client, gdi, dc);
        }
        self.scroll_window_area(window, spec, client, &[], gdi, dc)
    }

    // A clipped scroll never moves children. Keep this array off its stack,
    // particularly when a frame scrollbar calls into EDIT during dispatch.
    #[inline(never)]
    fn scroll_window_with_children(
        &mut self, window: WindowHandle, spec: ScrollWindowSpec, client: Rect,
        gdi: &mut Gdi<'_>, dc: DcHandle,
    ) -> Result<(), Error> {
        let moved = self.scroll_child_positions(window, spec.delta)?;
        self.scroll_window_area(window, spec, client, &moved, gdi, dc)
    }

    #[inline(never)]
    fn scroll_window_area(
        &mut self, window: WindowHandle, spec: ScrollWindowSpec, client: Rect,
        moved: &[Option<ChildMove>], gdi: &mut Gdi<'_>, dc: DcHandle,
    ) -> Result<(), Error> {
        let area = spec.area.unwrap_or(client).intersection(client);
        let affected = area.intersection(spec.clip.unwrap_or(client));
        let whole = spec.area.is_none();
        if affected.is_empty() && !whole {
            return Ok(());
        }
        let screen_origin = origin(self.client_screen_rect(window)?);
        let mut copied = self.visible_region(window)?;
        self.clip_scroll_copy(
            window,
            screen_origin,
            area,
            affected,
            spec.delta,
            &mut copied,
        )?;
        let damage =
            self.scroll_damage(window, screen_origin, affected, &copied, whole, moved)?;
        copy_screen_pixels(gdi, dc, &copied, spec.delta, None)?;
        let repaint = damage.kind() != RegionKind::Empty;
        let node = self.window_mut(window)?;
        node.damage = damage;
        node.erase = repaint;
        self.new_message |= repaint;
        self.discard_copied_caret(dc, copied.rectangles());
        if whole {
            self.move_caret_with_scroll(window, spec.delta);
        } else if let Some(image) = self.caret_image(window) {
            if !image.rect.intersection(affected).is_empty() {
                self.invalidate_rect_or_client(window, image.rect);
            }
        }
        self.apply_scroll_child_positions(window, moved)?;
        Ok(())
    }

    // Compute compositor visibility before entering this frame. Several
    // temporary regions here share the guest's 64 KiB stack with the caller.
    #[inline(never)]
    fn clip_scroll_copy(
        &self,
        window: WindowHandle,
        screen_origin: Point,
        area: Rect,
        affected: Rect,
        delta: Point,
        visible: &mut Region,
    ) -> Result<(), Error> {
        let overlap = shifted_intersection(area, delta, affected);
        if overlap.is_empty() || visible.kind() == RegionKind::Empty {
            *visible = Region::EMPTY;
            return Ok(());
        }
        let bounds = Rect::new(
            coord(i64::from(overlap.left) - i64::from(delta.x))?,
            coord(i64::from(overlap.top) - i64::from(delta.y))?,
            coord(i64::from(overlap.right) - i64::from(delta.x))?,
            coord(i64::from(overlap.bottom) - i64::from(delta.y))?,
        );
        let mut source = *visible;
        source.intersect_rect(translate(bounds, screen_origin)?);
        remove_scroll_damage(
            &mut source,
            &self.window(window)?.damage,
            screen_origin,
            bounds,
            self.caret_image(window).map(|caret| caret.rect),
        )?;
        *visible = visible.intersection(&source.offset(delta)?)?;
        Ok(())
    }

    #[inline(never)]
    fn scroll_damage(
        &self,
        window: WindowHandle,
        screen_origin: Point,
        affected: Rect,
        copied: &Region,
        whole: bool,
        moved: &[Option<ChildMove>],
    ) -> Result<Region, Error> {
        let mut damage = Region::rectangle(affected);
        if copied.kind() != RegionKind::Empty {
            let reverse = Point::new(
                coord(-i64::from(screen_origin.x))?,
                coord(-i64::from(screen_origin.y))?,
            );
            for &rect in copied.rectangles() {
                subtract_scroll_rect(&mut damage, rect, reverse)?;
            }
        }
        let pending = &self.window(window)?.damage;
        if pending.kind() != RegionKind::Empty {
            if whole {
                merge_exterior_scroll_damage(&mut damage, pending, affected)?;
            } else if damage.kind() == RegionKind::Empty {
                damage = *pending;
            } else if damage.kind() != RegionKind::Simple
                || !pending.rectangles().iter().all(|rect| rect.intersection(damage.bounds()) == *rect)
            {
                merge_scroll_damage(&mut damage, pending)?;
            }
        }
        let client = self.get_client_rect(window)?;
        for child in moved.iter().flatten() {
            add_scroll_damage(&mut damage, child.old.intersection(client))?;
        }
        Ok(damage)
    }

    fn scroll_child_positions(
        &self,
        window: WindowHandle,
        delta: Point,
    ) -> Result<[Option<ChildMove>; MAX_WINDOWS], Error> {
        for handle in self.order.into_iter().flatten() {
            if self.is_descendant(window, handle) {
                translate(self.get_window_rect(handle)?, delta)?;
            }
        }
        let mut moved = [None; MAX_WINDOWS];
        for (slot, child) in moved.iter_mut().zip(self.children(window)) {
            let old = self.window(child)?.rect;
            *slot = Some(ChildMove {
                handle: child,
                old,
                new: translate(old, delta)?,
            });
        }
        Ok(moved)
    }

    fn apply_scroll_child_positions(
        &mut self,
        window: WindowHandle,
        moved: &[Option<ChildMove>],
    ) -> Result<(), Error> {
        if moved.first().is_none_or(Option::is_none) {
            return Ok(());
        }
        self.new_message = true;
        for child in moved.iter().flatten() {
            self.window_mut(child.handle)?.replace_rect(child.new);
        }
        for handle in self.order.into_iter().flatten() {
            if self.is_descendant(window, handle) {
                let bounds = self.get_client_rect(handle)?;
                let node = self.window_mut(handle)?;
                node.damage = Region::rectangle(bounds);
                node.erase = true;
                node.non_client_dirty = node.has_non_client();
            }
        }
        if self
            .menu_popup
            .is_some_and(|popup| self.is_descendant(window, popup.owner))
        {
            self.end_menu();
        }
        for child in moved.iter().flatten() {
            if self
                .window(child.handle)
                .is_ok_and(|node| node.rect == child.new && !node.destroying)
            {
                self.notify_point(child.handle, WM_MOVE, origin(child.new));
            }
        }
        Ok(())
    }
}

#[inline(never)]
pub(crate) fn remove_scroll_damage(
    source: &mut Region,
    damage: &Region,
    screen_origin: Point,
    bounds: Rect,
    caret: Option<Rect>,
) -> Result<(), Error> {
    for rect in damage.rectangles().iter().copied().chain(caret) {
        let overlap = rect.intersection(bounds);
        subtract_scroll_rect(source, overlap, screen_origin)?;
    }
    Ok(())
}

#[inline(never)]
pub(crate) fn subtract_scroll_rect(region: &mut Region, rect: Rect, offset: Point) -> Result<(), Error> {
    if !rect.is_empty() {
        region.exclude_rect(translate(rect, offset)?)?;
    }
    Ok(())
}

#[inline(never)]
fn merge_scroll_damage(damage: &mut Region, pending: &Region) -> Result<(), Error> {
    *damage = damage.union(pending)?;
    Ok(())
}

#[inline(never)]
fn merge_exterior_scroll_damage(damage: &mut Region, pending: &Region, affected: Rect) -> Result<(), Error> {
    let exterior = pending.difference_rect(affected)?;
    merge_scroll_damage(damage, &exterior)
}

#[inline(never)]
fn add_scroll_damage(damage: &mut Region, rect: Rect) -> Result<(), Error> {
    if !rect.is_empty() {
        *damage = damage.union(&Region::rectangle(rect))?;
    }
    Ok(())
}

#[inline(never)]
pub(crate) fn copy_screen_pixels(
    gdi: &mut Gdi<'_>,
    dc: DcHandle,
    copied: &Region,
    delta: Point,
    snapshot: Option<&SurfaceSnapshot<'_>>,
) -> Result<(), Error> {
    if copied.kind() != RegionKind::Empty {
        let bounds = copied.bounds();
        let source = Point::new(
            coord(i64::from(bounds.left) - i64::from(delta.x))?,
            coord(i64::from(bounds.top) - i64::from(delta.y))?,
        );
        with_client_dc(gdi, dc, Point::default(), copied, |gdi, dc| {
            if let Some(snapshot) = snapshot {
                gdi.copy_surface_snapshot(dc, bounds, source, snapshot)
            } else {
                gdi.bit_blt(dc, bounds, dc, source, Rop3::SRCCOPY)
            }
        })?;
    }
    Ok(())
}

fn translate(mut rect: Rect, delta: Point) -> Result<Rect, Error> {
    offset_rect(&mut rect, delta.x, delta.y)?;
    Ok(rect)
}

fn coord(value: i64) -> Result<i32, Error> {
    i32::try_from(value).map_err(|_| Error::InvalidParameter)
}

fn shifted_intersection(rect: Rect, delta: Point, clip: Rect) -> Rect {
    if rect.is_empty() || clip.is_empty() {
        return Rect::default();
    }
    let shift = |position, delta, lo, hi| {
        (i64::from(position) + i64::from(delta)).clamp(i64::from(lo), i64::from(hi)) as i32
    };
    Rect::new(
        shift(rect.left, delta.x, clip.left, clip.right),
        shift(rect.top, delta.y, clip.top, clip.bottom),
        shift(rect.right, delta.x, clip.left, clip.right),
        shift(rect.bottom, delta.y, clip.top, clip.bottom),
    )
}
