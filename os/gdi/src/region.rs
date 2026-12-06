use crate::metafile::{Command as MetafileCommand, RecordedBrush, RegionData, RegionRecord};
use crate::raster::clipped_bounds;
use crate::shapes::in_ellipse;
use crate::{BrushHandle, ColorRef, DcHandle, Error, FillMode, Gdi, Point, Rect, RegionHandle};

const MAX_RECTS: usize = 320;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum CombineMode {
    And = 1,
    Or = 2,
    Xor = 3,
    Diff = 4,
    Copy = 5,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum RegionKind {
    Empty = 1,
    Simple = 2,
    Complex = 3,
}

#[derive(Clone, Copy)]
pub(crate) enum RegionDraw<B> {
    Fill(B),
    Frame(B, Point),
    Paint,
    Invert,
}

impl<B> RegionDraw<B> {
    pub(crate) fn brush(self) -> Option<B> {
        match self {
            Self::Fill(brush) | Self::Frame(brush, _) => Some(brush),
            Self::Paint | Self::Invert => None,
        }
    }

    pub(crate) fn map_brush<T>(
        self,
        map: impl FnOnce(B) -> Result<T, Error>,
    ) -> Result<RegionDraw<T>, Error> {
        Ok(match self {
            Self::Fill(brush) => RegionDraw::Fill(map(brush)?),
            Self::Frame(brush, size) => RegionDraw::Frame(map(brush)?, size),
            Self::Paint => RegionDraw::Paint,
            Self::Invert => RegionDraw::Invert,
        })
    }
}

/// An exact finite union of disjoint, half-open rectangles.
#[derive(Clone, Copy, Debug)]
pub struct Region {
    rects: [Rect; MAX_RECTS],
    len: usize,
}

impl Region {
    pub const RECTANGLE_LIMIT: usize = MAX_RECTS;

    pub const EMPTY: Self = Self {
        rects: [Rect::new(0, 0, 0, 0); MAX_RECTS],
        len: 0,
    };

    pub fn rectangle(rect: Rect) -> Self {
        let mut region = Self::EMPTY;
        region.set_rectangle(rect);
        region
    }

    /// Replace the geometry without moving a full backing array onto the stack.
    pub fn set_rectangle(&mut self, rect: Rect) {
        self.rects[0] = rect;
        self.len = usize::from(!rect.is_empty());
    }

    pub fn ellipse(rect: Rect) -> Result<Self, Error> {
        let bounds = rect.normalized();
        if bounds.is_empty() {
            return Ok(Self::EMPTY);
        }
        let middle = midpoint(bounds.top, bounds.bottom);
        let mut region = Self::EMPTY;
        // Within either half the span changes monotonically. Jump straight to
        // the next change, including for very tall, thin ellipses.
        for (start, end) in [(bounds.top, middle), (middle, bounds.bottom)] {
            let mut y = start;
            while y < end {
                let left = ellipse_left(bounds, y);
                let next = first_true(y + 1, end, |y| ellipse_left(bounds, y) != left);
                if let Some(left) = left {
                    let right = i64::from(bounds.left) + i64::from(bounds.right) - i64::from(left);
                    region.push(Rect::new(left, y, right as i32, next))?;
                }
                y = next;
            }
        }
        Ok(region)
    }

    pub fn polygon(points: &[Point], mode: FillMode) -> Result<Self, Error> {
        if points.len() < 3 {
            return Err(Error::InvalidParameter);
        }
        let mut y = points.iter().map(|p| p.y).min().unwrap();
        let bottom = points.iter().map(|p| p.y).max().unwrap();
        let mut region = Self::EMPTY;
        // Limit work even if changing edge positions cancel out in every band.
        for _ in 0..MAX_RECTS * 16 {
            if y == bottom {
                return Ok(region);
            }
            let edges = points.iter().zip(points.iter().cycle().skip(1));
            let mut next_y = bottom;
            for (&a, &b) in edges.clone() {
                let (top, end) = ordered_edge(a, b);
                if y < top.y {
                    next_y = next_y.min(top.y);
                } else if y < end.y {
                    let x = edge_x(top, end, y);
                    let limit = end.y.min(next_y);
                    next_y = first_true(y + 1, limit, |y| edge_x(top, end, y) != x);
                }
            }

            let mut previous = None;
            let mut winding = 0i64;
            loop {
                let mut next = None;
                let mut weight = 0i64;
                for (&a, &b) in edges.clone() {
                    let (top, end) = ordered_edge(a, b);
                    if !(top.y..end.y).contains(&y) {
                        continue;
                    }
                    let x = edge_x(top, end, y);
                    if previous.is_some_and(|left| left >= x) {
                        continue;
                    }
                    let direction = if a.y < b.y { 1 } else { -1 };
                    if next.is_none_or(|next| next > x) {
                        next = Some(x);
                        weight = direction;
                    } else if next == Some(x) {
                        weight += direction;
                    }
                }
                let Some(x) = next else { break };
                let filled = match mode {
                    FillMode::Alternate => winding & 1 != 0,
                    FillMode::Winding => winding != 0,
                };
                if let Some(left) = previous.filter(|_| filled) {
                    region.push(Rect::new(left, y, x, next_y))?;
                }
                winding += weight;
                previous = Some(x);
            }
            y = next_y;
        }
        if y == bottom {
            Ok(region)
        } else {
            Err(Error::Capacity)
        }
    }

    pub fn rectangles(&self) -> &[Rect] {
        &self.rects[..self.len]
    }

    /// Form a region from nonempty, nonoverlapping rectangles.
    #[inline(never)]
    pub fn from_disjoint_rects(rects: impl Iterator<Item = Rect>) -> Result<Self, Error> {
        let mut region = Self::EMPTY;
        region.load_disjoint_rects(rects)?;
        Ok(region)
    }

    /// Replace the geometry from nonempty, nonoverlapping rectangles.
    /// On invalid input the region retains the valid prefix.
    pub fn load_disjoint_rects(
        &mut self,
        rects: impl Iterator<Item = Rect>,
    ) -> Result<(), Error> {
        self.len = 0;
        for rect in rects {
            if self.len == MAX_RECTS || rect.is_empty() || self.intersects(rect) {
                return Err(Error::InvalidParameter);
            }
            self.rects[self.len] = rect;
            self.len += 1;
        }
        Ok(())
    }

    pub fn bounds(&self) -> Rect {
        self.rectangles()
            .iter()
            .fold(Rect::default(), |bounds, rect| bounds.bounds(*rect))
    }

    pub fn kind(&self) -> RegionKind {
        if self.len == 0 {
            RegionKind::Empty
        } else if self.area() == self.bounds().area() {
            RegionKind::Simple
        } else {
            RegionKind::Complex
        }
    }

    pub fn contains(&self, point: Point) -> bool {
        self.rectangles().iter().any(|rect| rect.contains(point))
    }

    pub fn intersects(&self, rect: Rect) -> bool {
        self.rectangles()
            .iter()
            .any(|part| !part.intersection(rect).is_empty())
    }

    pub fn offset(&self, delta: Point) -> Result<Self, Error> {
        let mut result = *self;
        result.offset_in_place(delta)?;
        Ok(result)
    }

    pub fn offset_in_place(&mut self, delta: Point) -> Result<(), Error> {
        // The bounding edges are the extrema of all member rectangles.
        // Check them first so an overflow leaves the region unchanged.
        self.bounds().offset(delta)?;
        for rect in &mut self.rects[..self.len] {
            *rect = rect.offset(delta)?;
        }
        Ok(())
    }

    #[inline(never)]
    pub(crate) fn effective_clip(
        application: Option<&Self>,
        visible: Option<&Self>,
        origin: Point,
        surface: Rect,
    ) -> Result<Self, Error> {
        let mut result = Self::EMPTY;
        let whole = [surface];
        let source = application.map_or(&whole[..], Self::rectangles);
        let desktop = visible.map_or(&whole[..], Self::rectangles);
        let shift = if application.is_some() {
            origin
        } else {
            Point::default()
        };
        let translate = |value: i32, delta: i32, min: i32, max: i32| {
            (i64::from(value) + i64::from(delta)).clamp(i64::from(min), i64::from(max)) as i32
        };
        for rect in source {
            let physical = Rect::new(
                translate(rect.left, shift.x, surface.left, surface.right),
                translate(rect.top, shift.y, surface.top, surface.bottom),
                translate(rect.right, shift.x, surface.left, surface.right),
                translate(rect.bottom, shift.y, surface.top, surface.bottom),
            );
            if !physical.is_empty() {
                for &window in desktop {
                    result.push(physical.intersection(window))?;
                }
            }
        }
        Ok(result)
    }

    pub fn combine(&self, other: &Self, mode: CombineMode) -> Result<Self, Error> {
        match mode {
            CombineMode::Copy => Ok(*self),
            CombineMode::Diff => self.difference(other),
            CombineMode::And => self.intersection(other),
            CombineMode::Or => self.union(other),
            CombineMode::Xor => self.symmetric_difference(other),
        }
    }

    // Keep the temporary region storage of each Boolean operation in its own
    // frame, so nested clipping stays within the guest's 64 KiB native stack.
    #[inline(never)]
    pub fn intersection(&self, other: &Self) -> Result<Self, Error> {
        let mut result = Self::EMPTY;
        for &left in self.rectangles() {
            for &right in other.rectangles() {
                result.push(left.intersection(right))?;
            }
        }
        Ok(result)
    }

    pub fn intersect_rect(&mut self, clip: Rect) {
        let mut count = 0;
        for index in 0..self.len {
            let rect = self.rects[index].intersection(clip);
            if !rect.is_empty() {
                self.rects[count] = rect;
                count += 1;
            }
        }
        self.len = count;
    }

    #[inline(never)]
    pub fn union(&self, other: &Self) -> Result<Self, Error> {
        // Keep only one subtraction buffer live across the guest call.
        let mut remainder = *other;
        remainder.subtract(self)?;
        self.append_disjoint(&remainder)
    }

    /// Append a separate region without allocating temporary regions.
    pub fn extend_disjoint(&mut self, other: &Self) -> Result<(), Error> {
        let length = self.len + other.len;
        if length > MAX_RECTS {
            return Err(Error::Capacity);
        }
        if other.rectangles().iter().any(|&rect| self.intersects(rect)) {
            return Err(Error::InvalidParameter);
        }
        self.rects[self.len..length].copy_from_slice(other.rectangles());
        self.len = length;
        Ok(())
    }

    #[inline(never)]
    fn symmetric_difference(&self, other: &Self) -> Result<Self, Error> {
        let mut left = *self;
        let mut right = *other;
        left.subtract(other)?;
        right.subtract(self)?;
        left.append_disjoint(&right)
    }

    #[inline(never)]
    pub fn difference(&self, other: &Self) -> Result<Self, Error> {
        let mut current = *self;
        current.subtract(other)?;
        Ok(current)
    }

    fn subtract(&mut self, other: &Self) -> Result<(), Error> {
        for &cut in other.rectangles() {
            self.exclude_rect(cut)?;
        }
        Ok(())
    }

    #[inline(never)]
    pub fn difference_rect(&self, cut: Rect) -> Result<Self, Error> {
        let mut next = Self::EMPTY;
        self.write_difference_rect(cut, &mut next)?;
        Ok(next)
    }

    /// Remove a rectangle while leaving the original region intact on error.
    #[inline(never)]
    pub fn exclude_rect(&mut self, cut: Rect) -> Result<(), Error> {
        let mut next = Self::EMPTY;
        self.write_difference_rect(cut, &mut next)?;
        *self = next;
        Ok(())
    }

    fn write_difference_rect(&self, cut: Rect, next: &mut Self) -> Result<(), Error> {
        for &rect in self.rectangles() {
            let overlap = rect.intersection(cut);
            if overlap.is_empty() {
                next.push(rect)?;
                continue;
            }
            next.push(Rect::new(rect.left, rect.top, rect.right, overlap.top))?;
            next.push(Rect::new(
                rect.left,
                overlap.bottom,
                rect.right,
                rect.bottom,
            ))?;
            next.push(Rect::new(
                rect.left,
                overlap.top,
                overlap.left,
                overlap.bottom,
            ))?;
            next.push(Rect::new(
                overlap.right,
                overlap.top,
                rect.right,
                overlap.bottom,
            ))?;
        }
        Ok(())
    }

    fn inset(&self, thickness_x: u32, thickness_y: u32) -> Result<Self, Error> {
        if thickness_x == 0 && thickness_y == 0 {
            return Ok(*self);
        }
        let bounds = self.bounds();
        let x = i64::from(thickness_x);
        let y = i64::from(thickness_y);
        let left = i64::from(bounds.left) + x;
        let top = i64::from(bounds.top) + y;
        let right = i64::from(bounds.right) - x;
        let bottom = i64::from(bounds.bottom) - y;
        if left >= right || top >= bottom {
            return Ok(Self::EMPTY);
        }
        // A point is interior when its entire stroke-sized neighborhood lies
        // inside the region. Sweep and expand the holes one band at a time.
        let mut interior = Self::rectangle(Rect::new(
            left as i32,
            top as i32,
            right as i32,
            bottom as i32,
        ));
        let mut row = bounds.top;
        while row < bounds.bottom && interior.len != 0 {
            let next_row = self.rectangles().iter().fold(bounds.bottom, |next, rect| {
                if rect.top > row {
                    next.min(rect.top)
                } else if rect.bottom > row {
                    next.min(rect.bottom)
                } else {
                    next
                }
            });
            let mut column = bounds.left;
            while column < bounds.right {
                let next = self
                    .rectangles()
                    .iter()
                    .filter(|rect| rect.left >= column && (rect.top..rect.bottom).contains(&row))
                    .min_by_key(|rect| rect.left);
                let end = next.map_or(bounds.right, |rect| rect.left);
                if column < end {
                    let cut = Rect::new(
                        (i64::from(column) - x).max(left) as i32,
                        (i64::from(row) - y).max(top) as i32,
                        (i64::from(end) + x).min(right) as i32,
                        (i64::from(next_row) + y).min(bottom) as i32,
                    );
                    if !cut.is_empty() {
                        interior = interior.difference_rect(cut)?;
                    }
                }
                column = next.map_or(bounds.right, |rect| rect.right);
            }
            row = next_row;
        }
        Ok(interior)
    }

    fn append_disjoint(&self, other: &Self) -> Result<Self, Error> {
        let mut result = *self;
        for &rect in other.rectangles() {
            result.push(rect)?;
        }
        Ok(result)
    }

    fn push(&mut self, mut rect: Rect) -> Result<(), Error> {
        if rect.is_empty() {
            return Ok(());
        }
        let mut i = 0;
        while i < self.len {
            let other = self.rects[i];
            let (left, right) = (rect.left == other.left, rect.right == other.right);
            let (top, bottom) = (rect.top == other.top, rect.bottom == other.bottom);
            if (left && right && (rect.bottom == other.top || rect.top == other.bottom))
                || (top && bottom && (rect.right == other.left || rect.left == other.right))
            {
                rect = rect.bounds(other);
                self.len -= 1;
                self.rects[i] = self.rects[self.len];
                i = 0;
            } else {
                i += 1;
            }
        }
        *self.rects.get_mut(self.len).ok_or(Error::Capacity)? = rect;
        self.len += 1;
        Ok(())
    }

    fn area(&self) -> u64 {
        self.rectangles().iter().map(|rect| rect.area()).sum()
    }
}

impl PartialEq for Region {
    fn eq(&self, other: &Self) -> bool {
        let common: u64 = self
            .rectangles()
            .iter()
            .map(|left| {
                other
                    .rectangles()
                    .iter()
                    .map(|right| left.intersection(*right).area())
                    .sum::<u64>()
            })
            .sum();
        self.area() == common && other.area() == common
    }
}
impl Eq for Region {}

fn midpoint(left: i32, right: i32) -> i32 {
    (i64::from(left) + (i64::from(right) - i64::from(left)) / 2) as i32
}

fn first_true(mut start: i32, mut end: i32, mut matches: impl FnMut(i32) -> bool) -> i32 {
    while start < end {
        let middle = midpoint(start, end);
        if matches(middle) {
            end = middle;
        } else {
            start = middle + 1;
        }
    }
    start
}

fn ellipse_left(bounds: Rect, y: i32) -> Option<i32> {
    let center = midpoint(bounds.left, bounds.right);
    in_ellipse(bounds, Point::new(center, y)).then(|| {
        first_true(bounds.left, center, |x| {
            in_ellipse(bounds, Point::new(x, y))
        })
    })
}

fn ordered_edge(a: Point, b: Point) -> (Point, Point) {
    if a.y < b.y {
        (a, b)
    } else {
        (b, a)
    }
}

fn edge_x(top: Point, bottom: Point, y: i32) -> i32 {
    let height = u64::from(top.y.abs_diff(bottom.y));
    let offset = u64::from(top.y.abs_diff(y));
    let width = u64::from(top.x.abs_diff(bottom.x));
    let product = width * offset;
    let delta = if top.x <= bottom.x {
        product.div_ceil(height) as i64
    } else {
        -((product / height) as i64)
    };
    (i64::from(top.x) + delta) as i32
}

impl Gdi<'_> {
    pub fn create_elliptic_rgn(&mut self, rect: Rect) -> Result<RegionHandle, Error> {
        self.add_region(Region::ellipse(rect)?)
    }

    pub fn create_elliptic_rgn_indirect(&mut self, rect: &Rect) -> Result<RegionHandle, Error> {
        self.create_elliptic_rgn(*rect)
    }

    pub fn create_rect_rgn_indirect(&mut self, rect: &Rect) -> Result<RegionHandle, Error> {
        self.create_rect_rgn(*rect)
    }

    pub fn create_polygon_rgn(
        &mut self,
        points: &[Point],
        mode: FillMode,
    ) -> Result<RegionHandle, Error> {
        self.add_region(Region::polygon(points, mode)?)
    }

    pub fn equal_rgn(&self, left: RegionHandle, right: RegionHandle) -> Result<bool, Error> {
        Ok(self.region(left)? == self.region(right)?)
    }

    pub fn rgn_box(&self, region: RegionHandle) -> Result<(RegionKind, Rect), Error> {
        let region = self.region(region)?;
        Ok((region.kind(), region.bounds()))
    }

    pub fn fill_rgn(
        &mut self,
        dc: DcHandle,
        region: RegionHandle,
        brush: BrushHandle,
    ) -> Result<(), Error> {
        self.region_draw(dc, region, RegionDraw::Fill(brush))
    }

    pub fn paint_rgn(&mut self, dc: DcHandle, region: RegionHandle) -> Result<(), Error> {
        self.region_draw(dc, region, RegionDraw::Paint)
    }

    pub fn invert_rgn(&mut self, dc: DcHandle, region: RegionHandle) -> Result<(), Error> {
        self.region_draw(dc, region, RegionDraw::Invert)
    }

    pub fn frame_rgn(
        &mut self,
        dc: DcHandle,
        region: RegionHandle,
        brush: BrushHandle,
        width: i32,
        height: i32,
    ) -> Result<(), Error> {
        self.region_draw(
            dc,
            region,
            RegionDraw::Frame(brush, Point::new(width, height)),
        )
    }

    #[inline(never)] // Keep the region snapshot off the caller's stack frame.
    fn region_draw(
        &mut self,
        dc: DcHandle,
        handle: RegionHandle,
        draw: RegionDraw<BrushHandle>,
    ) -> Result<(), Error> {
        let region = *self.region(handle)?;
        if self.metafiles.is_recording(dc) {
            let paint = draw.brush().map(|brush| self.brush(brush)).transpose()?;
            let draw = draw.map_brush(|brush| {
                Ok(RecordedBrush::snapshot(
                    brush,
                    self.log_brush(brush)?,
                    paint.as_ref().unwrap(),
                ))
            })?;
            let record = RegionRecord::Draw(RegionData::Rectangles(region.rectangles()), draw);
            self.metafiles.record(dc, MetafileCommand::Region(record))?;
            return Ok(());
        }
        self.apply_region_draw(dc, &region, draw)
    }

    pub(crate) fn apply_region_draw(
        &mut self,
        dc: DcHandle,
        region: &Region,
        draw: RegionDraw<BrushHandle>,
    ) -> Result<(), Error> {
        match draw {
            RegionDraw::Paint => {
                self.draw_region(dc, region, &Region::EMPTY, Some(self.state(dc)?.brush))
            }
            RegionDraw::Invert => self.draw_region(dc, region, &Region::EMPTY, None),
            RegionDraw::Fill(brush) => self.draw_region(dc, region, &Region::EMPTY, Some(brush)),
            RegionDraw::Frame(brush, size) => self.frame_region(dc, region, brush, size),
        }
    }

    #[inline(never)] // Only the FrameRgn path needs an inset region.
    fn frame_region(
        &mut self,
        dc: DcHandle,
        region: &Region,
        brush: BrushHandle,
        size: Point,
    ) -> Result<(), Error> {
        let mapping = self.mapping(dc)?;
        let origin = mapping.logical_to_device(Point::new(0, 0))?;
        let end = mapping.logical_to_device(size)?;
        let interior = region.inset(origin.x.abs_diff(end.x), origin.y.abs_diff(end.y))?;
        self.draw_region(dc, region, &interior, Some(brush))
    }

    #[inline(never)] // Keep the raster workspace out of the recorder and stream loop.
    fn draw_region(
        &mut self,
        dc: DcHandle,
        region: &Region,
        excluded: &Region,
        brush: Option<BrushHandle>,
    ) -> Result<(), Error> {
        let state = self.drawing_state(dc)?;
        for &rect in region.rectangles() {
            state.mapping.map_rect(rect)?;
        }
        let mut mapped_excluded = Region::EMPTY;
        for &rect in excluded.rectangles() {
            mapped_excluded.push(state.mapping.map_rect(rect)?.normalized())?;
        }
        let target = self.target(dc)?;
        let brush = brush
            .map(|brush| {
                self.realize_brush(dc, brush, state.background)?;
                self.brush(brush)
            })
            .transpose()?;
        let size = self.size(target);
        let clip = clipped_bounds(size, &state);
        let mut pixels = self.pixels_mut(target);
        // Axis-aligned mapping preserves disjoint interiors. Validate every
        // rectangle above so a late coordinate overflow never paints a prefix.
        for &rect in region.rectangles() {
            let rect = state
                .mapping
                .map_rect(rect)
                .unwrap()
                .normalized()
                .intersection(clip);
            for y in rect.top..rect.bottom {
                for x in rect.left..rect.right {
                    let point = Point::new(x, y);
                    if !state.visible(point) || mapped_excluded.contains(point) {
                        continue;
                    }
                    let index = size.unchecked_index(point);
                    if let Some(brush) = &brush {
                        if let Some(color) = brush.pixel(point, &state) {
                            pixels.update(index, |old| state.mix_color(color, old));
                        }
                    } else {
                        pixels.update(index, |old| {
                            ColorRef::from_raw(!state.render_color(ColorRef::from_raw(old)).raw())
                                .raw()
                        });
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Mapping, Rop2};

    #[test]
    fn elliptic_region_has_exact_pixel_centres_and_accepts_a_full_hgc_extent() {
        let bounds = Rect::new(40_000, -50_000, 40_720, -49_652);
        let region = Region::ellipse(bounds).unwrap();
        let inset = region.inset(1, 1).unwrap();
        assert_eq!(region.kind(), RegionKind::Complex);
        assert!(region.rectangles().len() > 200);
        let contains = |x, y| {
            let dx = 2 * (x - bounds.left) + 1 - 720;
            let dy = 2 * (y - bounds.top) + 1 - 348;
            (i64::from(dx) * 348).pow(2) + (i64::from(dy) * 720).pow(2) <= (720i64 * 348).pow(2)
        };
        for y in bounds.top..bounds.bottom {
            for x in bounds.left..bounds.right {
                assert_eq!(
                    region.contains(Point::new(x, y)),
                    contains(x, y),
                    "({x}, {y})"
                );
                let interior = (y - 1..=y + 1).all(|y| (x - 1..=x + 1).all(|x| contains(x, y)));
                assert_eq!(inset.contains(Point::new(x, y)), interior, "({x}, {y})");
            }
        }
        let tall = Rect::new(i32::MIN, i32::MIN, i32::MIN + 1, i32::MAX);
        assert_eq!(Region::ellipse(tall), Ok(Region::rectangle(tall)));
    }

    #[test]
    fn polygon_region_uses_winding_and_skips_unchanged_wide_bands() {
        let square = [
            Point::new(0, 0),
            Point::new(8, 0),
            Point::new(8, 8),
            Point::new(0, 8),
        ];
        let twice = [
            square[0], square[1], square[2], square[3], square[0], square[1], square[2], square[3],
        ];
        assert_eq!(
            Region::polygon(&twice, FillMode::Alternate),
            Ok(Region::EMPTY)
        );
        assert_eq!(
            Region::polygon(&twice, FillMode::Winding),
            Ok(Region::rectangle(Rect::new(0, 0, 8, 8)))
        );

        let triangle = [Point::new(-4, -4), Point::new(4, -4), Point::new(0, 4)];
        let region = Region::polygon(&triangle, FillMode::Alternate).unwrap();
        for y in -5..5 {
            for x in -5..5 {
                let expected = (-4..4).contains(&y) && (y - 4..4 - y).contains(&(x * 2));
                assert_eq!(region.contains(Point::new(x, y)), expected, "({x}, {y})");
            }
        }

        let long = [
            Point::new(-2, i32::MIN),
            Point::new(8, i32::MIN),
            Point::new(8, i32::MAX),
            Point::new(-2, i32::MAX),
        ];
        assert_eq!(
            Region::polygon(&long, FillMode::Alternate),
            Ok(Region::rectangle(Rect::new(-2, i32::MIN, 8, i32::MAX)))
        );
    }

    #[test]
    fn render_compound_region_with_mapping_clip_and_distinct_rops() {
        let mut pixels = [0; 8];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(8, 1, &mut pixels).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        let region = gdi.create_rect_rgn(Rect::new(0, 0, 6, 1)).unwrap();
        let hole = gdi.create_rect_rgn(Rect::new(2, 0, 4, 1)).unwrap();
        gdi.combine_rgn(region, region, hole, crate::CombineMode::Diff)
            .unwrap();
        assert_eq!(
            gdi.rgn_box(region).unwrap(),
            (RegionKind::Complex, Rect::new(0, 0, 6, 1))
        );
        assert!(!gdi.equal_rgn(region, hole).unwrap());
        let mapping = Mapping::new(
            Point::new(0, 0),
            Point::new(1, 1),
            Point::new(1, 0),
            Point::new(1, 1),
        )
        .unwrap();
        gdi.set_mapping(dc, mapping).unwrap();
        let clip = gdi.create_rect_rgn(Rect::new(2, 0, 6, 1)).unwrap();
        gdi.select_clip_rgn(dc, Some(clip)).unwrap();
        let brush = gdi.create_solid_brush(ColorRef::rgb(255, 0, 0)).unwrap();
        let selected = gdi.create_solid_brush(ColorRef::rgb(0, 255, 0)).unwrap();
        gdi.select_brush(dc, selected).unwrap();
        gdi.fill_rgn(dc, region, brush).unwrap();
        gdi.set_rop2(dc, Rop2::XOR_PEN).unwrap();
        gdi.paint_rgn(dc, region).unwrap();
        assert_eq!(
            gdi.bitmap_pixels(bitmap).unwrap(),
            [0, 0, 0xffff, 0, 0, 0xffff, 0, 0]
        );
        gdi.invert_rgn(dc, region).unwrap();
        assert_eq!(
            gdi.bitmap_pixels(bitmap).unwrap(),
            [0, 0, 0xff0000, 0, 0, 0xff0000, 0, 0]
        );
    }

    #[test]
    fn frame_rgn_borders_holes_and_external_edges_once() {
        let mut pixels = [0; 90];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(10, 9, &mut pixels).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        let region = gdi.create_rect_rgn(Rect::new(0, 0, 10, 9)).unwrap();
        let hole = gdi.create_rect_rgn(Rect::new(4, 3, 6, 5)).unwrap();
        gdi.combine_rgn(region, region, hole, crate::CombineMode::Diff)
            .unwrap();
        let clip = gdi.create_rect_rgn(Rect::new(1, 0, 10, 9)).unwrap();
        gdi.select_clip_rgn(dc, Some(clip)).unwrap();
        gdi.set_rop2(dc, Rop2::XOR_PEN).unwrap();
        gdi.frame_rgn(dc, region, BrushHandle::WHITE, -1, 2)
            .unwrap();
        for (index, &pixel) in gdi.bitmap_pixels(bitmap).unwrap().iter().enumerate() {
            let x = index % 10;
            let y = index / 10;
            let in_hole = (4..6).contains(&x) && (3..5).contains(&y);
            let near_hole = (3..7).contains(&x) && (1..7).contains(&y);
            let exterior = x == 9 || !(2..7).contains(&y);
            let white = x != 0 && !in_hole && (near_hole || exterior);
            assert_eq!(
                pixel,
                if white { ColorRef::WHITE.raw() } else { 0 },
                "({x}, {y})"
            );
        }
        gdi.frame_rgn(dc, region, BrushHandle::WHITE, 0, 0).unwrap();
        gdi.frame_rgn(dc, region, BrushHandle::WHITE, 1, 2).unwrap();
        assert_eq!(gdi.bitmap_pixels(bitmap).unwrap(), [0; 90]);

        let wide = Region::rectangle(Rect::new(i32::MIN, i32::MIN, i32::MAX, i32::MAX));
        assert_eq!(wide.inset(i32::MIN.unsigned_abs(), 0), Ok(Region::EMPTY));
    }
}
