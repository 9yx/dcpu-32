use crate::context::{Size, State};
use crate::metafile::{Command as MetafileCommand, PathData};
use core::cmp::Ordering;

use crate::raster::{clipped_bounds, line_steps, raster_line_steps};
use crate::surface::RasterColors;
use crate::{ColorRef, DcHandle, Error, FillMode, Gdi, PenStyle, Point, Rect};

#[path = "arcs.rs"]
mod arcs;
#[path = "curve_outline.rs"]
mod curve_outline;

impl Gdi<'_> {
    pub fn ellipse(&mut self, dc: DcHandle, rect: Rect) -> Result<(), Error> {
        if self.metafiles.record(dc, MetafileCommand::Ellipse(rect))? {
            return Ok(());
        }
        let mapping = self.drawing_mapping(dc)?;
        if rect.is_empty() {
            return Ok(());
        }
        let device = mapping.map_rect(rect)?.normalized();
        self.fill_shape(dc, RoundedRect::ellipse(device))
    }

    /// Corner extents are the logical width and height of the corner ellipse.
    pub fn round_rect(&mut self, dc: DcHandle, rect: Rect, corner: Point) -> Result<(), Error> {
        if self
            .metafiles
            .record(dc, MetafileCommand::RoundRect(rect, corner))?
        {
            return Ok(());
        }
        let mapping = self.drawing_mapping(dc)?;
        if rect.is_empty() {
            return Ok(());
        }
        let device = mapping.map_rect(rect)?.normalized();
        let extent = mapping.map_delta(corner)?;
        let width = extent
            .x
            .unsigned_abs()
            .min(device.left.abs_diff(device.right));
        let height = extent
            .y
            .unsigned_abs()
            .min(device.top.abs_diff(device.bottom));
        if width == 0 || height == 0 {
            return self.rectangle(dc, rect);
        }
        self.fill_shape(
            dc,
            RoundedRect {
                bounds: device,
                corner: (width, height),
            },
        )
    }

    fn fill_shape(&mut self, dc: DcHandle, shape: RoundedRect) -> Result<(), Error> {
        let state = self.drawing_state(dc)?;
        if shape.bounds.is_empty() {
            return Ok(());
        }
        let pen = self.log_pen(state.pen)?;
        let extent = self.wide_pen_extent(dc, &state, pen)?;
        let wide = extent
            .map(|extent| CurveStroke::new(shape, extent))
            .transpose()?;
        let brush = self.brush(state.brush)?;
        let target = self.target(dc)?;
        let size = self.size(target);
        let bounds = wide
            .as_ref()
            .map_or(shape.bounds, |stroke| stroke.outer.bounds);
        let draw = bounds.intersection(clipped_bounds(size, &state));
        let mut pixels = self.pixels_mut(target);
        let styled_thin_rgb =
            wide.is_none() && !matches!(pen.style, PenStyle::Solid | PenStyle::Null);
        if state.raster_colors != RasterColors::Rgb || styled_thin_rgb {
            let scanline_extent =
                extent.or_else(|| (pen.style == PenStyle::Null).then_some((0, 0)));
            if let Some(extent) = scanline_extent {
                curve_outline::draw_scanlines(
                    wide.as_ref().map_or(shape, |stroke| stroke.outer),
                    extent,
                    &state,
                    pen,
                    brush,
                    size,
                    draw,
                    &mut pixels,
                );
            } else {
                curve_outline::draw(shape, &state, pen, brush, size, draw, &mut pixels);
            }
            return Ok(());
        }
        for y in draw.top..draw.bottom {
            for x in draw.left..draw.right {
                let point = Point::new(x, y);
                if !state.visible(point) {
                    continue;
                }
                let color = if let Some(stroke) = &wide {
                    if stroke.covers(point) {
                        Some(pen.color)
                    } else if stroke.inner.contains(point) {
                        brush.pixel(point, &state)
                    } else {
                        None
                    }
                } else if !shape.contains(point) {
                    None
                } else if pen.style != PenStyle::Null && shape_edge(point, |p| shape.contains(p)) {
                    Some(pen.color)
                } else {
                    brush.pixel(point, &state)
                };
                if let Some(color) = color {
                    pixels.update(size.unchecked_index(point), |old| {
                        state.mix_color(color, old)
                    });
                }
            }
        }
        Ok(())
    }

    /// A closed polygon with the current fill mode, pen, and brush.
    /// Scratch holds one mapped device-space point per logical vertex.
    pub fn polygon(
        &mut self,
        dc: DcHandle,
        points: &[Point],
        scratch: &mut [Point],
    ) -> Result<(), Error> {
        if points.len() < 3 {
            return Err(Error::InvalidParameter);
        }
        if self
            .metafiles
            .record(dc, MetafileCommand::Polygon(PathData::Points(points)))?
        {
            return Ok(());
        }
        let state = self.drawing_state(dc)?;
        let mapped = scratch
            .get_mut(..points.len())
            .ok_or(Error::ScratchTooSmall)?;
        for (device, &logical) in mapped.iter_mut().zip(points) {
            *device = state.mapping.logical_to_device(logical)?;
        }
        self.draw_mapped_polygon(dc, &state, mapped.iter().copied())
    }

    #[inline(never)]
    pub(crate) fn replay_polygon(
        &mut self,
        dc: DcHandle,
        points: impl Iterator<Item = Point> + Clone,
    ) -> Result<(), Error> {
        let state = self.drawing_state(dc)?;
        let mapping = state.mapping;
        for point in points.clone() {
            mapping.logical_to_device(point)?;
        }
        self.draw_mapped_polygon(
            dc,
            &state,
            points.map(|point| mapping.logical_to_device(point).unwrap()),
        )
    }

    fn draw_mapped_polygon(
        &mut self,
        dc: DcHandle,
        state: &State,
        mapped: impl Iterator<Item = Point> + Clone,
    ) -> Result<(), Error> {
        let pen = self.log_pen(state.pen)?;
        let wide = self.wide_pen(dc, state, pen)?;
        let brush = self.brush(state.brush)?;
        let target = self.target(dc)?;
        let size = self.size(target);
        let clip = clipped_bounds(size, state);
        let first = mapped.clone().next().ok_or(Error::InvalidParameter)?;
        let mut left = first.x;
        let mut top = first.y;
        let mut right = left;
        let mut bottom = top;
        for point in mapped.clone().skip(1) {
            left = left.min(point.x);
            top = top.min(point.y);
            right = right.max(point.x);
            bottom = bottom.max(point.y);
        }
        let bounds = Rect::new(left, top, right.saturating_add(1), bottom.saturating_add(1));
        let rect = wide
            .as_ref()
            .map_or(bounds, |pen| pen.bounds(bounds))
            .intersection(clip);
        let outline_path = mapped.clone().chain(core::iter::once(first));
        let mut pixels = self.pixels_mut(target);
        for y in rect.top..rect.bottom {
            for x in rect.left..rect.right {
                let point = Point::new(x, y);
                if !state.visible(point) {
                    continue;
                }
                if wide
                    .as_ref()
                    .is_some_and(|pen| pen.covers(point, outline_path.clone()))
                {
                    pixels.update(size.unchecked_index(point), |old| {
                        state.mix_color(pen.color, old)
                    });
                    continue;
                }
                let mut outline = None;
                let mut phase: u32 = 0;
                let mut winding = 0i64;
                for (from, to) in mapped
                    .clone()
                    .zip(mapped.clone().skip(1).chain(core::iter::once(first)))
                {
                    if wide.is_none() && pen.style != PenStyle::Null {
                        if let Some(step) = raster_line_step_at(point, from, to) {
                            outline = Some(phase.wrapping_add(step));
                            break;
                        }
                        phase = phase.wrapping_add(line_steps(from, to));
                    }
                    if from.y <= y && to.y > y && cross(from, to, point) == Ordering::Greater {
                        winding += 1;
                    } else if from.y > y && to.y <= y && cross(from, to, point) == Ordering::Less {
                        winding -= 1;
                    }
                }
                let filled = match state.fill_mode {
                    FillMode::Alternate => winding & 1 != 0,
                    FillMode::Winding => winding != 0,
                };
                let color = if let Some(phase) = outline {
                    pen.raster_ink(phase, state)
                } else if filled {
                    brush.pixel(point, state)
                } else {
                    None
                };
                if let Some(color) = color {
                    pixels.update(size.unchecked_index(point), |old| {
                        state.mix_color(color, old)
                    });
                }
            }
        }
        Ok(())
    }

    /// Fill an area bounded by pixels exactly equal to `boundary`.
    ///
    /// Visited storage uses one bit per target pixel and the work queue needs
    /// one u32 index per pixel. Scratch capacity is checked before any drawing.
    /// Recording returns zero. Playback uses the destination's current brush.
    pub fn flood_fill(
        &mut self,
        dc: DcHandle,
        start: Point,
        boundary: ColorRef,
        visited: &mut [u32],
        queue: &mut [u32],
    ) -> Result<u32, Error> {
        if self
            .metafiles
            .record(dc, MetafileCommand::FloodFill(start, boundary))?
        {
            return Ok(0);
        }
        self.draw_flood_fill(dc, start, boundary, FillScratch::Separate(visited, queue))?
            .ok_or(Error::InvalidParameter)
    }

    fn draw_flood_fill(
        &mut self,
        dc: DcHandle,
        start: Point,
        boundary: ColorRef,
        scratch: FillScratch<'_>,
    ) -> Result<Option<u32>, Error> {
        let state = self.drawing_state(dc)?;
        let brush = self.brush(state.brush)?;
        let target = self.target(dc)?;
        let size = self.size(target);
        let boundary = state.render_color(boundary);
        let origin = state.mapping.logical_to_device(start)?;
        let clip = clipped_bounds(size, &state);
        if !clip.contains(origin) || !state.visible(origin) {
            return Ok(None);
        }
        let start = size.unchecked_index(origin);
        let area = fill_area(size)?;
        let (visited, queue) = match scratch {
            FillScratch::Separate(visited, queue) => (visited, queue),
            FillScratch::Combined(words) => words
                .split_at_mut_checked(area.div_ceil(32))
                .ok_or(Error::ScratchTooSmall)?,
        };
        let visited = visited
            .get_mut(..area.div_ceil(32))
            .ok_or(Error::ScratchTooSmall)?;
        let queue = queue.get_mut(..area).ok_or(Error::ScratchTooSmall)?;
        let mut pixels = self.pixels_mut(target);
        if state.render_color(ColorRef::from_raw(pixels.read(start))) == boundary {
            return Ok(Some(0));
        }

        visited.fill(0);
        visited[start / 32] |= 1 << (start % 32);
        queue[0] = start as u32;
        let (mut read, mut pending) = (0, 1);
        let width = size.width as usize;
        while read < pending {
            let index = queue[read] as usize;
            read += 1;
            let x = (index % width) as i32;
            let y = (index / width) as i32;
            let point = Point::new(x, y);
            if let Some(color) = brush.pixel(point, &state) {
                pixels.update(index, |old| state.mix_color(color, old));
            }
            for neighbor in [
                Point::new(x - 1, y),
                Point::new(x + 1, y),
                Point::new(x, y - 1),
                Point::new(x, y + 1),
            ] {
                if !clip.contains(neighbor) || !state.visible(neighbor) {
                    continue;
                }
                let index = size.unchecked_index(neighbor);
                let bit = 1 << (index % 32);
                if visited[index / 32] & bit != 0
                    || state.render_color(ColorRef::from_raw(pixels.read(index))) == boundary
                {
                    continue;
                }
                visited[index / 32] |= bit;
                queue[pending] = index as u32;
                pending += 1;
            }
        }
        Ok(Some(read as u32))
    }

    #[inline(never)]
    pub(crate) fn replay_flood_fill(
        &mut self,
        dc: DcHandle,
        start: Point,
        boundary: ColorRef,
        scratch: &mut [u32],
    ) -> Result<(), Error> {
        self.draw_flood_fill(dc, start, boundary, FillScratch::Combined(scratch))
            .map(|_| ())
    }
}

enum FillScratch<'a> {
    Separate(&'a mut [u32], &'a mut [u32]),
    Combined(&'a mut [u32]),
}

fn fill_area(size: Size) -> Result<usize, Error> {
    let area = u32::try_from(u64::from(size.width as u32) * u64::from(size.height as u32))
        .map_err(|_| Error::Overflow)?;
    usize::try_from(area).map_err(|_| Error::Overflow)
}

#[derive(Clone, Copy)]
struct RoundedRect {
    bounds: Rect,
    corner: (u32, u32),
}

impl RoundedRect {
    fn ellipse(bounds: Rect) -> Self {
        Self {
            bounds,
            corner: (
                bounds.left.abs_diff(bounds.right),
                bounds.top.abs_diff(bounds.bottom),
            ),
        }
    }

    fn contains(self, point: Point) -> bool {
        let rect = self.bounds;
        if !rect.contains(point) {
            return false;
        }
        let (width, height) = self.corner;
        if (width, height)
            == (
                rect.left.abs_diff(rect.right),
                rect.top.abs_diff(rect.bottom),
            )
        {
            return in_ellipse(rect, point);
        }
        if width == 0 || height == 0 {
            return true;
        }
        let corner_origin = |center: i32, start: i32, end: i32, diameter: u32| {
            let (center, start, end, diameter) = (
                i64::from(center),
                i64::from(start),
                i64::from(end),
                i64::from(diameter),
            );
            if center < start + diameter / 2 {
                Some(start)
            } else if center >= end - diameter / 2 {
                Some(end - diameter)
            } else {
                None
            }
        };
        let Some(x) = corner_origin(point.x, rect.left, rect.right, width) else {
            return true;
        };
        let Some(y) = corner_origin(point.y, rect.top, rect.bottom, height) else {
            return true;
        };
        in_ellipse(
            Rect::new(
                x as i32,
                y as i32,
                (x + i64::from(width)) as i32,
                (y + i64::from(height)) as i32,
            ),
            point,
        )
    }

    fn resize(self, margin: (i64, i64), corner_delta: (i64, i64)) -> Result<Self, Error> {
        let (x, y) = margin;
        let rect = self.bounds;
        if i64::from(rect.right) - i64::from(rect.left) + 2 * x <= 0
            || i64::from(rect.bottom) - i64::from(rect.top) + 2 * y <= 0
        {
            return Ok(Self::ellipse(Rect::new(0, 0, 0, 0)));
        }
        let signed = |value| i32::try_from(value).map_err(|_| Error::Overflow);
        let bounds = Rect::new(
            signed(i64::from(rect.left) - x)?,
            signed(i64::from(rect.top) - y)?,
            signed(i64::from(rect.right) + x)?,
            signed(i64::from(rect.bottom) + y)?,
        );
        let corner_size = |original: u32, delta: i64, start: i32, end: i32| {
            (i64::from(original) + delta).clamp(0, (i64::from(end) - i64::from(start)).max(0))
                as u32
        };
        Ok(Self {
            bounds,
            corner: (
                corner_size(self.corner.0, corner_delta.0, bounds.left, bounds.right),
                corner_size(self.corner.1, corner_delta.1, bounds.top, bounds.bottom),
            ),
        })
    }
}

struct CurveStroke {
    outer: RoundedRect,
    inner: RoundedRect,
}

impl CurveStroke {
    fn new(shape: RoundedRect, (width, height): (u32, u32)) -> Result<Self, Error> {
        // GDI.EXE 17:0251 and 04F5. The outside expands by half the
        // physical width. The inner radii subtract the full pen extent.
        let (width, height) = (i64::from(width), i64::from(height));
        let outer = shape.resize((width / 2, height / 2), (width, height))?;
        let inner = outer.resize((-width, -height), (-2 * width, -2 * height))?;
        Ok(Self { outer, inner })
    }

    fn covers(&self, point: Point) -> bool {
        self.outer.contains(point) && !self.inner.contains(point)
    }
}

pub(crate) fn in_ellipse(rect: Rect, point: Point) -> bool {
    if !rect.contains(point) {
        return false;
    }
    let width = u64::from(rect.left.abs_diff(rect.right));
    let height = u64::from(rect.top.abs_diff(rect.bottom));
    let dx =
        (2 * i64::from(point.x) + 1 - i64::from(rect.left) - i64::from(rect.right)).unsigned_abs();
    let dy =
        (2 * i64::from(point.y) + 1 - i64::from(rect.top) - i64::from(rect.bottom)).unsigned_abs();
    let a = u128::from(dx * height);
    let b = u128::from(dy * width);
    let radius = u128::from(width * height);
    // Use subtraction to keep the sum of two squares from overflowing.
    a * a <= radius * radius - b * b
}

fn shape_edge(point: Point, contains: impl Fn(Point) -> bool) -> bool {
    let Point { x, y } = point;
    [
        Point::new(x - 1, y),
        Point::new(x + 1, y),
        Point::new(x, y - 1),
        Point::new(x, y + 1),
    ]
    .into_iter()
    .any(|neighbor| !contains(neighbor))
}

fn point_on_raster_line(point: Point, from: Point, to: Point) -> bool {
    raster_line_step_at(point, from, to).is_some()
}

fn raster_line_step_at(point: Point, from: Point, to: Point) -> Option<u32> {
    if point.x < from.x.min(to.x)
        || point.x > from.x.max(to.x)
        || point.y < from.y.min(to.y)
        || point.y > from.y.max(to.y)
    {
        return None;
    }
    let mut found = None;
    raster_line_steps(
        Rect::new(
            point.x,
            point.y,
            point.x.saturating_add(1),
            point.y.saturating_add(1),
        ),
        from,
        to,
        |_, step| found = Some(step),
    );
    found
}

fn cross(from: Point, to: Point, point: Point) -> Ordering {
    let left = signed_product(
        i64::from(to.x) - i64::from(from.x),
        i64::from(point.y) - i64::from(from.y),
    );
    let right = signed_product(
        i64::from(to.y) - i64::from(from.y),
        i64::from(point.x) - i64::from(from.x),
    );
    match (left.0, right.0) {
        (true, true) => right.1.cmp(&left.1),
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (false, false) => left.1.cmp(&right.1),
    }
}

fn signed_product(a: i64, b: i64) -> (bool, u64) {
    // Each operand is an i32 difference, so the unsigned product fits exactly.
    let magnitude = a.unsigned_abs() * b.unsigned_abs();
    ((a < 0) != (b < 0) && magnitude != 0, magnitude)
}
