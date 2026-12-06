//! RECTL uses the low y coordinate for the bottom edge. The shared rectangle
//! algebra only needs ordered intervals, so it operates directly in GPI units.
use core::cell::{Cell, Ref, RefCell};
use crate::{Point, Rect};
use dcpu32_gdi as raster;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Region(raster::Region);

pub use raster::RegionKind;

/// CRGN values exported by the 16-bit Presentation Manager interface.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(i32)]
pub enum CombineMode {
    Or = 1,
    Copy = 2,
    Xor = 4,
    And = 6,
    Diff = 7,
}

impl From<CombineMode> for raster::CombineMode {
    fn from(mode: CombineMode) -> Self {
        match mode {
            CombineMode::Or => Self::Or,
            CombineMode::Copy => Self::Copy,
            CombineMode::Xor => Self::Xor,
            CombineMode::And => Self::And,
            CombineMode::Diff => Self::Diff,
        }
    }
}

impl From<Rect> for raster::Rect {
    fn from(r: Rect) -> Self {
        Self::new(r.left, r.bottom, r.right, r.top)
    }
}

impl From<raster::Rect> for Rect {
    fn from(r: raster::Rect) -> Self {
        Self::new(r.left, r.top, r.right, r.bottom)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Coverage {
    Outside,
    Partial,
    Inside,
}

/// OS/2 1.1 RGNRECT fields use sixteen-bit words.
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RegionRectControl {
    pub start: u16,
    pub count: u16,
    pub returned: u16,
    pub direction: u16,
}

impl Region {
    pub const RECTANGLE_LIMIT: usize = raster::Region::RECTANGLE_LIMIT;
    pub const EMPTY: Self = Self(raster::Region::EMPTY);

    /// Replace this region directly, keeping the valid prefix on error.
    pub fn load_disjoint_rects(&mut self, rects: impl Iterator<Item = Rect>) -> Result<(), raster::Error> {
        self.0.load_disjoint_rects(rects.map(Into::into))
    }


    pub fn from_disjoint_rects(rects: impl Iterator<Item = Rect>) -> Result<Self, raster::Error> {
        raster::Region::from_disjoint_rects(rects.map(Into::into)).map(Self)
    }

    pub fn from_rects(rects: &[Rect]) -> Result<Self, raster::Error> {
        match rects {
            [] => Ok(Self::default()),
            [rect] => Ok(Self(raster::Region::rectangle((*rect).into()))),
            _ => Self::union_rects(rects),
        }
    }

    // Only multi-rectangle regions need scratch storage for Boolean operations.
    #[inline(never)]
    fn union_rects(rects: &[Rect]) -> Result<Self, raster::Error> {
        let mut region = raster::Region::rectangle(rects[0].into());
        for &rect in &rects[1..] {
            region = region.union(&raster::Region::rectangle(rect.into()))?;
        }
        Ok(Self(region))
    }

    pub fn combine(
        &self,
        other: &Self,
        mode: impl Into<raster::CombineMode>,
    ) -> Result<Self, raster::Error> {
        self.0.combine(&other.0, mode.into()).map(Self)
    }

    pub fn offset(&self, delta: Point) -> Result<Self, raster::Error> {
        self.0
            .offset(raster::Point::new(delta.x, delta.y))
            .map(Self)
    }

    pub fn rectangles(&self) -> impl Iterator<Item = Rect> + '_ {
        self.0.rectangles().iter().copied().map(Rect::from)
    }

    pub fn query_rectangles(
        &self,
        bounds: Option<Rect>,
        control: &mut RegionRectControl,
        out: &mut [Rect],
    ) -> GpiResult<()> {
        if control.start == 0
            || control.count == 0
            || !(1..=4).contains(&control.direction)
            || usize::from(control.count) > out.len()
        {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let top_down = control.direction <= 2;
        let left_to_right = control.direction % 2 == 1;
        let candidates = || {
            self.rectangles()
                .filter_map(|r| match bounds {
                    Some(limit) => r.intersection(limit),
                    None => Some(r),
                })
                .map(|r| {
                    // Complement reverses the signed ordering, even at i32::MIN.
                    let y = if top_down { !r.top } else { r.bottom };
                    let x = if left_to_right { r.left } else { !r.right };
                    ((y, x), r)
                })
        };
        let mut previous = None;
        let mut returned = 0usize;
        for index in 1..=usize::from(control.start) - 1 + usize::from(control.count) {
            let Some((key, r)) = candidates()
                .filter(|(k, _)| previous.is_none_or(|last| *k > last))
                .min_by_key(|(k, _)| *k)
            else {
                break;
            };
            previous = Some(key);
            if index >= usize::from(control.start) {
                out[returned] = r;
                returned += 1;
            }
        }
        control.returned = returned as u16;
        Ok(())
    }

    pub fn bounds(&self) -> Rect {
        self.0.bounds().into()
    }
    pub fn kind(&self) -> RegionKind {
        self.0.kind()
    }

    pub fn contains(&self, p: Point) -> bool {
        self.0.contains(raster::Point::new(p.x, p.y))
    }

    pub fn coverage(&self, rect: Rect) -> Coverage {
        let rect: raster::Rect = rect.into();
        let area: u64 = self
            .0
            .rectangles()
            .iter()
            .map(|r| r.intersection(rect).area())
            .sum();
        if area == 0 {
            Coverage::Outside
        } else if area == rect.area() {
            Coverage::Inside
        } else {
            Coverage::Partial
        }
    }
}

/// Native HRGN. A live handle belongs to the device on which it was created.
#[derive(Debug)]
pub struct RegionHandle {
    device: Cell<Option<core::num::NonZeroU32>>,
    region: RefCell<Region>,
}

impl RegionHandle {
    /// Borrow the geometry of a live HRGN through a window-system call with no HPS argument.
    pub fn window_region(&self) -> GpiResult<Ref<'_, Region>> {
        if self.device.get().is_none() {
            return Err(GpiError::INVALID_HANDLE);
        }
        self.region.try_borrow().map_err(|_| GpiError::INVALID_HANDLE)
    }
    /// Replace the geometry of a live HRGN through a window-system call with no HPS argument.
    pub fn replace_window_region(&self, replacement: &mut Region) -> GpiResult<RegionKind> {
        if self.device.get().is_none() {
            return Err(GpiError::INVALID_HANDLE);
        }
        let mut destination = self.region.try_borrow_mut().map_err(|_| GpiError::INVALID_HANDLE)?;
        core::mem::swap(&mut *destination, replacement);
        Ok(destination.kind())
    }

    fn replace(&self, rects: &[Rect]) -> GpiResult<()> {
        let mut region = self.region.try_borrow_mut().map_err(|_| GpiError::INVALID_HANDLE)?;
        match rects {
            [] => region.0.set_rectangle(raster::Rect::new(0, 0, 0, 0)),
            [r] => region.0.set_rectangle((*r).into()),
            _ => Self::replace_complex(&mut region, rects)?,
        }
        Ok(())
    }

    #[inline(never)]
    fn replace_complex(region: &mut Region, rects: &[Rect]) -> GpiResult<()> {
        *region = Region::union_rects(rects).map_err(region_error)?;
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(crate) enum ClipRegion<'a> {
    Borrowed(&'a Region),
    Handle(&'a RegionHandle),
}

impl ClipRegion<'_> {
    pub(crate) fn with_region<T>(selection: Option<Self>, use_region: impl FnOnce(Option<&Region>) -> T) -> T {
        match selection {
            Some(Self::Borrowed(region)) => use_region(Some(region)),
            Some(Self::Handle(handle)) if handle.device.get().is_some() =>
                use_region(Some(&handle.region.borrow())),
            _ => use_region(None),
        }
    }
}

#[derive(Clone, Copy)]
pub enum ClipEdit {
    Intersect(Rect),
    Exclude(Rect),
    Offset(Point),
}

fn region_error(error: raster::Error) -> GpiError {
    match error {
        raster::Error::Capacity => GpiError::CAPACITY,
        _ => GpiError::INVALID_PARAMETER,
    }
}

impl Default for Region {
    fn default() -> Self {
        Self::EMPTY
    }
}

use crate::{transform::Space, Gpi, GpiError, GpiResult};

impl<'a> Gpi<'a> {
    pub fn create_region(&mut self, rects: &[Rect]) -> GpiResult<RegionHandle> {
        use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
        static LAST_DEVICE: AtomicU32 = AtomicU32::new(0);

        let owner = match self.region_device {
            Some(id) => id,
            None => {
                let previous = LAST_DEVICE
                    .fetch_update(Relaxed, Relaxed, |id| id.checked_add(1))
                    .map_err(|_| GpiError::CAPACITY)?;
                let id = core::num::NonZeroU32::new(previous + 1).unwrap();
                self.region_device = Some(id);
                id
            }
        };
        let handle = RegionHandle {
            device: Cell::new(Some(owner)),
            region: RefCell::new(Region::default()),
        };
        handle.replace(rects)?;
        Ok(handle)
    }

    fn validate_region_handle(&self, handle: &RegionHandle) -> GpiResult<()> {
        if self.region_device.is_none() || handle.device.get() != self.region_device {
            return Err(GpiError::INVALID_HANDLE);
        }
        Ok(())
    }

    fn validate_unselected_region(&self, handle: &RegionHandle) -> GpiResult<()> {
        self.validate_region_handle(handle)?;
        if self.clip_region_handle().is_some_and(|selected| core::ptr::eq(selected, handle)) {
            return Err(GpiError::INVALID_HANDLE);
        }
        Ok(())
    }

    pub fn resolve_region<'r>(&self, handle: &'r RegionHandle) -> GpiResult<Ref<'r, Region>> {
        self.validate_unselected_region(handle)?;
        handle.region.try_borrow().map_err(|_| GpiError::INVALID_HANDLE)
    }

    pub fn set_region(&self, handle: &RegionHandle, rects: &[Rect]) -> GpiResult<()> {
        self.validate_unselected_region(handle)?;
        handle.replace(rects)
    }

    #[inline(never)]
    pub fn offset_region(&self, handle: &RegionHandle, delta: Point) -> GpiResult<()> {
        self.validate_unselected_region(handle)?;
        let mut region = handle.region.try_borrow_mut().map_err(|_| GpiError::INVALID_HANDLE)?;
        region.0.offset_in_place(raster::Point::new(delta.x, delta.y)).map_err(region_error)
    }

    /// None selects the destination as a source, without aliasing a writable handle.
    #[inline(never)]
    pub fn combine_regions(
        &self, dest: &RegionHandle, first: Option<&RegionHandle>, second: Option<&RegionHandle>,
        mode: CombineMode,
    ) -> GpiResult<RegionKind> {
        let current = self.resolve_region(dest)?;
        let first = match first {
            Some(handle) => Some(self.resolve_region(handle)?),
            None => None,
        };
        let second = match (mode, second) {
            (CombineMode::Copy, _) | (_, None) => None,
            (_, Some(handle)) => Some(self.resolve_region(handle)?),
        };
        let region = first.as_deref().unwrap_or(&current)
            .combine(second.as_deref().unwrap_or(&current), mode).map_err(region_error)?;
        drop((first, second, current));
        let kind = region.kind();
        *dest.region.try_borrow_mut().map_err(|_| GpiError::INVALID_HANDLE)? = region;
        Ok(kind)
    }

    pub fn destroy_region(&self, handle: &RegionHandle) -> GpiResult<()> {
        self.validate_unselected_region(handle)?;
        handle.device.set(None);
        Ok(())
    }

    pub fn clip_region_handle(&self) -> Option<&'a RegionHandle> {
        match self.state.region {
            Some(ClipRegion::Handle(handle)) if handle.device.get().is_some() => Some(handle),
            _ => None,
        }
    }

    pub fn select_clip_region(
        &mut self, handle: Option<&'a RegionHandle>,
    ) -> GpiResult<(RegionKind, Option<&'a RegionHandle>)> {
        let kind = if let Some(handle) = handle {
            self.validate_region_handle(handle)?;
            handle.region.borrow().kind()
        } else {
            RegionKind::Simple
        };
        let previous = self.clip_region_handle();
        self.state.region = handle.map(ClipRegion::Handle);
        Ok((kind, previous))
    }

    /// Select an engine clip, releasing a different previously selected handle.
    pub fn select_owned_clip_region(&mut self, next: Option<&'a RegionHandle>) -> GpiResult<RegionKind> {
        let geometry = next.map(|handle| {
            self.validate_region_handle(handle)?;
            handle.window_region()
        }).transpose()?;
        self.surface.refresh_window()?;
        let kind = self.clip_box_for_region(Space::Device, geometry.as_deref())?.0;
        drop(geometry);
        let previous = self.clip_region_handle();
        self.state.region = next.map(ClipRegion::Handle);
        if let Some(previous) = previous.filter(|previous| next.is_none_or(|next| !core::ptr::eq(*previous, next))) {
            self.destroy_region(previous)?;
        }
        Ok(kind)
    }

    /// An implicit clip takes its handle from application storage on the first edit.
    pub fn edit_clip_region(
        &mut self, edit: ClipEdit, storage: Option<&'a RegionHandle>,
    ) -> GpiResult<RegionKind> {
        self.apply_clip_edit(edit, storage, false)
    }

    /// Edit the engine clip and report the resulting effective device complexity.
    pub fn edit_device_clip_region(
        &mut self, edit: ClipEdit, storage: Option<&'a RegionHandle>,
    ) -> GpiResult<RegionKind> {
        self.apply_clip_edit(edit, storage, true)
    }

    #[inline(never)]
    fn apply_clip_edit(
        &mut self, edit: ClipEdit, storage: Option<&'a RegionHandle>, device_complexity: bool,
    ) -> GpiResult<RegionKind> {
        let handle = self.clip_region_handle().or(storage).ok_or(GpiError::INVALID_HANDLE)?;
        self.validate_region_handle(handle)?;
        if device_complexity {
            self.surface.refresh_window()?;
        }
        let result = Region(match edit {
            ClipEdit::Intersect(rect) => self.clip_intersection(rect),
            ClipEdit::Exclude(rect) => self.clip_exclusion(rect)?,
            ClipEdit::Offset(delta) => self.clip_offset(delta)?,
        });
        let kind = if device_complexity {
            self.clip_box_for_region(Space::Device, Some(&result))?.0
        } else {
            result.kind()
        };
        *handle.region.try_borrow_mut().map_err(|_| GpiError::INVALID_HANDLE)? = result;
        self.state.region = Some(ClipRegion::Handle(handle));
        Ok(kind)
    }

    /// Exclude a window's update region from the presentation space's clip.
    /// The destination is application-owned, as for the native clip-edit exports.
    pub fn exclude_window_update_region(
        &mut self, damage: &Region, whole_window: bool, destination: Option<&'a RegionHandle>, work: &mut Region,
    ) -> GpiResult<RegionKind> {
        if !whole_window && damage.kind() == RegionKind::Empty {
            return self.query_clip_box().map(|(kind, _)| kind);
        }
        let destination = destination.ok_or(GpiError::INVALID_HANDLE)?;
        self.validate_unselected_region(destination)?;
        if whole_window {
            work.0.set_rectangle(raster::Rect::default());
        } else {
            ClipRegion::with_region(self.state.region, |selected| {
                if let Some(selected) = selected {
                    work.0.load_disjoint_rects(selected.0.rectangles().iter().copied())
                } else {
                    work.0.set_rectangle(self.surface.raster_bounds().into());
                    Ok(())
                }
            }).map_err(region_error)?;
            for &rect in damage.0.rectangles() {
                work.0.exclude_rect(rect).map_err(region_error)?;
            }
        }
        let kind = destination.replace_window_region(work)?;
        self.state.region = Some(ClipRegion::Handle(destination));
        Ok(kind)
    }

    fn selected_region(&self) -> raster::Region {
        ClipRegion::with_region(self.state.region, |region| {
            region.map(|r| r.0).unwrap_or_else(|| {
                raster::Region::rectangle(self.surface.raster_bounds().into())
            })
        })
    }

    fn select_result(&mut self, result: raster::Region, storage: &'a mut Region) -> RegionKind {
        let kind = result.kind();
        storage.0 = result;
        self.set_clip_region(Some(storage));
        kind
    }

    pub fn intersect_clip_rectangle(
        &mut self,
        rect: Rect,
        storage: &'a mut Region,
    ) -> GpiResult<RegionKind> {
        let result = self.clip_intersection(rect);
        Ok(self.select_result(result, storage))
    }

    fn clip_intersection(&self, rect: Rect) -> raster::Region {
        let mut result = self.selected_region();
        result.intersect_rect(rect.into());
        result
    }

    pub fn exclude_clip_rectangle(
        &mut self,
        rect: Rect,
        storage: &'a mut Region,
    ) -> GpiResult<RegionKind> {
        let result = self.clip_exclusion(rect)?;
        Ok(self.select_result(result, storage))
    }

    fn clip_exclusion(&self, rect: Rect) -> GpiResult<raster::Region> {
        self.selected_region().difference_rect(rect.into()).map_err(region_error)
    }

    pub fn offset_clip_region(
        &mut self,
        delta: Point,
        storage: &'a mut Region,
    ) -> GpiResult<RegionKind> {
        let result = self.clip_offset(delta)?;
        Ok(self.select_result(result, storage))
    }

    fn clip_offset(&self, delta: Point) -> GpiResult<raster::Region> {
        let a = self.to_device(Point::default())?;
        let b = self.to_device(delta)?;
        let offset = raster::Point::new(
            b.x.checked_sub(a.x).ok_or(GpiError::INVALID_PARAMETER)?,
            b.y.checked_sub(a.y).ok_or(GpiError::INVALID_PARAMETER)?,
        );
        self.selected_region().offset(offset).map_err(region_error)
    }

    fn visible_spans(
        &self,
        rect: Rect,
        span: &mut impl FnMut(Rect) -> GpiResult<()>,
    ) -> GpiResult<()> {
        #[cfg(feature = "pm-paint")]
        if let Some(window) = &self.surface.window {
            let Some(rect) = rect.intersection(self.surface.raster_bounds()) else { return Ok(()); };
            return window.for_visible_parts(self.surface.physical_rect(rect), |part| {
                self.visible_damage_spans(self.surface.virtual_rect(part), span)
            });
        }
        self.visible_damage_spans(rect, span)
    }

    fn visible_damage_spans(
        &self, rect: Rect, span: &mut impl FnMut(Rect) -> GpiResult<()>,
    ) -> GpiResult<()> {
        if let Some(update_region) = self.paint_damage_clip() {
            for part in update_region.rectangles() {
                if let Some(overlap) = rect.intersection(part) {
                    self.visible_clip_spans(overlap, span)?;
                }
            }
            return Ok(());
        }
        self.visible_clip_spans(rect, span)
    }

    fn visible_clip_spans(
        &self,
        rect: Rect,
        span: &mut impl FnMut(Rect) -> GpiResult<()>,
    ) -> GpiResult<()> {
        let Some(r) = rect.intersection(self.drawable_bounds()) else {
            return Ok(());
        };
        if self.state.clip_path.is_none() && self.state.device_limits.is_none() {
            return span(r);
        }
        let r = if let Some(path) = self.state.clip_path {
            let Some(overlap) = r.intersection(path.bounds) else {
                return Ok(());
            };
            overlap
        } else {
            r
        };
        for y in r.bottom..r.top {
            let mut start = None;
            for x in r.left..r.right {
                if self.inside_clip_shapes(Point::new(x, y)) {
                    start.get_or_insert(x);
                } else if let Some(left) = start.take() {
                    span(Rect::new(left, y, x, y + 1))?;
                }
            }
            if let Some(left) = start {
                span(Rect::new(left, y, r.right, y + 1))?;
            }
        }
        Ok(())
    }

    pub fn rect_visible(&self, rect: Rect) -> GpiResult<Coverage> {
        self.surface.refresh_window()?;
        if rect.is_empty() {
            return Ok(Coverage::Outside);
        }
        let mut corners = [
            Point::new(rect.left, rect.bottom),
            Point::new(rect.right, rect.bottom),
            Point::new(rect.right, rect.top),
            Point::new(rect.left, rect.top),
        ];
        self.convert(Space::World, Space::Device, &mut corners)?;
        let points = corners.map(|p| raster::Point::new(p.x, p.y));
        let shape = raster::Region::polygon(&points, raster::FillMode::Alternate)
            .map_err(|_| GpiError::CAPACITY)?;
        let mut total = 0u64;
        let mut visible = 0u64;
        let mut add = |r: Rect| {
            visible += raster::Rect::from(r).area();
            Ok(())
        };
        ClipRegion::with_region(self.state.region, |region| -> GpiResult<()> {
            for r in shape.rectangles() {
                total += r.area();
                if let Some(region) = region {
                    for part in region.rectangles() {
                        if let Some(overlap) = part.intersection((*r).into()) {
                            self.visible_spans(overlap, &mut add)?;
                        }
                    }
                } else {
                    self.visible_spans((*r).into(), &mut add)?;
                }
            }
            Ok(())
        })?;
        Ok(if visible == 0 {
            Coverage::Outside
        } else if visible == total {
            Coverage::Inside
        } else {
            Coverage::Partial
        })
    }

    #[cfg(feature = "pm-paint")]
    pub fn raster_window(&self) -> Option<u32> {
        self.surface.window.as_ref()?.window()
    }

    /// Copy the service-owned visibility into a new region owned by this device.
    #[cfg(feature = "pm-paint")]
    pub fn create_visible_window_region(&mut self) -> GpiResult<Option<RegionHandle>> {
        let Some(window) = self.surface.window.clone().filter(|window| window.window().is_some()) else {
            return Ok(None);
        };
        window.refresh()?;
        let mut region = self.create_region(&[])?;
        window.copy_visibility(region.region.get_mut(), |part| self.surface.virtual_rect(part))?;
        Ok(Some(region))
    }

    #[cfg(feature = "pm-paint")]
    pub fn device_clip_bounds(&self) -> GpiResult<Rect> {
        self.surface.refresh_window()?;
        let mut bounds = None::<Rect>;
        self.for_clip_spans(&mut |rect| {
            bounds = Some(bounds.map_or(rect, |current| current.enclosing(rect)));
            Ok(())
        })?;
        Ok(bounds.unwrap_or_default())
    }

    #[cfg(feature = "pm-paint")]
    pub fn visit_device_clip(&self, mut visit: impl FnMut(Rect) -> GpiResult<()>) -> GpiResult<()> {
        self.surface.refresh_window()?;
        self.for_clip_spans(&mut visit)
    }

    fn for_clip_spans(&self, span: &mut impl FnMut(Rect) -> GpiResult<()>) -> GpiResult<()> {
        ClipRegion::with_region(self.state.region, |region| self.for_region_spans(region, span))
    }

    fn for_region_spans(&self, region: Option<&Region>, span: &mut impl FnMut(Rect) -> GpiResult<()>) -> GpiResult<()> {
        if let Some(region) = region {
            for rect in region.rectangles() {
                self.visible_spans(rect, span)?;
            }
            Ok(())
        } else {
            self.visible_spans(self.active_device_clip(), span)
        }
    }

    /// Enclose the visible device pels in world coordinates. Convert every
    /// contributing span, so a shear of a disconnected region stays tight.
    pub fn query_clip_box(&self) -> GpiResult<(RegionKind, Rect)> {
        self.clip_box_in(Space::World)
    }

    /// Return the effective visible bounds in half-open device coordinates.
    pub fn query_device_clip_box(&self) -> GpiResult<(RegionKind, Rect)> {
        self.clip_box_in(Space::Device)
    }

    fn clip_box_in(&self, coordinates: Space) -> GpiResult<(RegionKind, Rect)> {
        self.surface.refresh_window()?;
        ClipRegion::with_region(self.state.region, |region| self.clip_box_for_region(coordinates, region))
    }

    fn clip_box_for_region(&self, coordinates: Space, region: Option<&Region>) -> GpiResult<(RegionKind, Rect)> {
        let mut world = None::<Rect>;
        let mut device = None::<Rect>;
        let mut count = 0u64;
        let mut span = |r: Rect| -> GpiResult<()> {
            let extend = |bounds: &mut Option<Rect>, r: Rect| {
                *bounds = Some(bounds.map_or(r, |b| b.enclosing(r)));
            };
            extend(&mut device, r);
            count += raster::Rect::from(r).area();
            if coordinates == Space::World {
                for x in [r.left, r.right] {
                    for y in [r.bottom, r.top] {
                        let p = self.convert_point(Space::Device, Space::World, Point::new(x, y))?;
                        extend(&mut world, Rect::new(p.x, p.y, p.x, p.y));
                    }
                }
            }
            Ok(())
        };
        self.for_region_spans(region, &mut span)?;
        let kind = match device {
            None => RegionKind::Empty,
            Some(d) if raster::Rect::from(d).area() == count => RegionKind::Simple,
            _ => RegionKind::Complex,
        };
        Ok((kind, world.or(device).unwrap_or_default()))
    }
}


#[cfg(test)]
mod update_exclusion_tests {
    use super::{Region, RegionKind};
    use crate::{Gpi, Point, Rect, Rgb};

    #[test]
    fn window_update_exclusion_replaces_the_clip_and_preserves_the_previous_handle() {
        let mut pixels = [0; 24];
        let mut ps = Gpi::new(&mut pixels, 6, 4, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
        let initial = ps.create_region(&[Rect::new(1, 0, 6, 4)]).unwrap();
        let changed = ps.create_region(&[]).unwrap();
        let empty = ps.create_region(&[]).unwrap();
        let mut work = Region::EMPTY;
        let update = Region::from_disjoint_rects([Rect::new(2, 0, 4, 4)].into_iter()).unwrap();

        assert_eq!(ps.exclude_window_update_region(&Region::EMPTY, false, None, &mut work), Ok(RegionKind::Simple));
        assert!(ps.clip_region_handle().is_none());
        ps.select_clip_region(Some(&initial)).unwrap();
        assert_eq!(ps.exclude_window_update_region(&update, false, Some(&changed), &mut work), Ok(RegionKind::Complex));
        assert!(core::ptr::eq(ps.clip_region_handle().unwrap(), &changed));
        assert_eq!(ps.resolve_region(&initial).unwrap().bounds(), Rect::new(1, 0, 6, 4));
        assert_eq!(ps.pel_at(Point::new(1, 1)), Ok(Rgb::BLACK));
        assert!(ps.pel_at(Point::new(3, 1)).is_err());
        assert_eq!(ps.pel_at(Point::new(5, 1)), Ok(Rgb::BLACK));
        assert_eq!(ps.exclude_window_update_region(&update, true, Some(&empty), &mut work), Ok(RegionKind::Empty));
        assert!(ps.pel_at(Point::new(5, 1)).is_err());
    }
}
