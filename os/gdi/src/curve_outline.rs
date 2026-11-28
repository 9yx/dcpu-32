use super::RoundedRect;
use crate::context::{Brush, Size, State};
use crate::raster::raster_line_steps;
use crate::surface::{DrawPixels, RasterColors, EGA_PEN_ASPECT};
use crate::{LogPen, PenStyle, Point, Rect};
use core::ops::Range;

#[derive(Clone, Copy)]
struct PenMetric {
    horizontal: u64,
    vertical: u64,
    diagonal: u64,
    style_step: u64,
}

impl PenMetric {
    fn for_raster(colors: RasterColors) -> Self {
        // GDI.EXE segment 22 advances the mask by fractions of a style step.
        let [horizontal, vertical, diagonal, style_step] = match colors {
            RasterColors::Monochrome => [11, 16, 19, 38],
            RasterColors::Ega => EGA_PEN_ASPECT,
            RasterColors::Rgb => [1; 4],
        }
        .map(u64::from);
        Self {
            horizontal,
            vertical,
            diagonal,
            style_step,
        }
    }

    fn axis_distance(self, dx: u64, dy: u64, diagonals: u64) -> u64 {
        self.horizontal * (dx - diagonals)
            + self.vertical * (dy - diagonals)
            + self.diagonal * diagonals
    }

    fn distance(self, from: Point, to: Point) -> u64 {
        let dx = u64::from(from.x.abs_diff(to.x));
        let dy = u64::from(from.y.abs_diff(to.y));
        self.axis_distance(dx, dy, dx.min(dy))
    }
}

pub(super) fn draw(
    shape: RoundedRect,
    state: &State,
    pen: LogPen,
    brush: Brush,
    size: Size,
    clip: Rect,
    pixels: &mut DrawPixels<'_>,
) {
    if clip.is_empty() {
        return;
    }
    let metric = PenMetric::for_raster(state.raster_colors);
    let contour = Contour::new(shape, metric);
    for y in clip.top..clip.bottom {
        let row_clip = Rect::new(clip.left, y, clip.right, y + 1);
        let interior = if matches!(brush, Brush::Null) {
            None
        } else {
            contour.interior(y)
        };
        if let Some((left, right)) = interior {
            for x in left.max(clip.left)..right.min(clip.right) {
                let point = Point::new(x, y);
                if state.visible(point) {
                    if let Some(color) = brush.pixel(point, state) {
                        pixels.update(size.unchecked_index(point), |old| {
                            state.mix_color(color, old)
                        });
                    }
                }
            }
        }
        contour.segments(y, |from, to, prefix| {
            raster_line_steps(row_clip, from, to, |point, _| {
                if state.visible(point) {
                    let phase = (prefix + metric.distance(from, point)) / metric.style_step;
                    if let Some(color) = pen.raster_ink((phase & 7) as u32, state) {
                        pixels.update(size.unchecked_index(point), |old| {
                            state.mix_color(color, old)
                        });
                    }
                }
            });
        });
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_scanlines(
    shape: RoundedRect,
    (width, height): (u32, u32),
    state: &State,
    pen: LogPen,
    brush: Brush,
    size: Size,
    clip: Rect,
    pixels: &mut DrawPixels<'_>,
) {
    let outline = (pen.style != PenStyle::Null).then_some(pen.color);
    if clip.is_empty() || outline.is_none() && matches!(brush, Brush::Null) {
        return;
    }
    let curve = Scanlines::new(shape, (width, height));
    for y in clip.top..clip.bottom {
        let (outside, inside) = curve.row(y);
        for x in outside.start.max(clip.left)..outside.end.min(clip.right) {
            let point = Point::new(x, y);
            if !state.visible(point) {
                continue;
            }
            let color = if inside.contains(&x) {
                brush.pixel(point, state)
            } else {
                outline
            };
            if let Some(color) = color {
                pixels.update(size.unchecked_index(point), |old| {
                    state.mix_color(color, old)
                });
            }
        }
    }
}

pub(super) struct Scanlines {
    bounds: Rect,
    outer: Radius,
    inner: Radius,
    pen_height: u64,
}

impl Scanlines {
    pub(super) fn new(shape: RoundedRect, (width, height): (u32, u32)) -> Self {
        let outer = Radius {
            horizontal: u64::from(shape.corner.0.div_ceil(2)),
            vertical: u64::from(shape.corner.1.div_ceil(2)),
        };
        let inner = Radius {
            // The OEM squares the signed horizontal radius after subtracting
            // the pen thickness, even when the pen exceeds the diameter.
            horizontal: outer.horizontal.abs_diff(u64::from(width)),
            vertical: outer.vertical.saturating_sub(u64::from(height)),
        };
        Self {
            bounds: shape.bounds,
            outer,
            inner,
            pen_height: u64::from(height),
        }
    }

    pub(super) fn row(&self, y: i32) -> (Range<i32>, Range<i32>) {
        self.row_bounds(y, false)
    }

    // Sector spans use the center boundaries to split an unfilled rim.
    pub(super) fn sector_row(&self, y: i32) -> (Range<i32>, Range<i32>) {
        self.row_bounds(y, true)
    }

    fn row_bounds(&self, y: i32, keep_center: bool) -> (Range<i32>, Range<i32>) {
        if !(self.bounds.top..self.bounds.bottom).contains(&y) {
            return (0..0, 0..0);
        }
        let offset = u64::from(
            y.abs_diff(self.bounds.top)
                .min(y.abs_diff(self.bounds.bottom - 1)),
        );
        let last = self.outer.vertical - 1;
        let row = offset.min(last);
        let (left, right) = self.outer.span(self.bounds, self.outer.reach(row + 1));
        // The previous outer span limits the inner span between adjacent rows.
        let cut = (row + 1)
            .checked_sub(self.pen_height)
            .map_or(0, |inner_row| {
                self.inner.reach(inner_row).min(self.outer.reach(row))
            });
        let inside = if keep_center || offset > last || cut != 0 {
            let (left, right) = self.outer.span(self.bounds, cut);
            left..right
        } else {
            0..0
        };
        (left..right, inside)
    }
}

#[derive(Clone, Copy)]
struct Radius {
    horizontal: u64,
    vertical: u64,
}

impl Radius {
    fn span(self, bounds: Rect, reach: u64) -> (i32, i32) {
        let inset = (self.horizontal - reach) as i64;
        let left = i64::from(bounds.left) + inset;
        let right = i64::from(bounds.right) - inset;
        (left as i32, right as i32)
    }

    // The OEM scan conversion advances one row into the corner and chooses
    // the first x at or outside the ellipse. Compute that x directly.
    fn reach(self, row: u64) -> u64 {
        if self.horizontal == 0 || row == 0 {
            return 0;
        }
        let vertical = row * (2 * self.vertical - row);
        if self.horizontal * self.vertical <= u64::from(u16::MAX) {
            // The full squared term fits in one native word at Hercules resolution.
            let squared = (self.horizontal as u32).pow(2) * vertical as u32;
            let b = self.vertical as u32;
            return u64::from(((squared - 1).isqrt() + b) / b);
        }
        let a = u128::from(self.horizontal);
        let b = u128::from(self.vertical);
        let squared = a * a * u128::from(vertical);
        (((squared - 1).isqrt() + b) / b) as u64
    }

    fn slope_one(self) -> u64 {
        let a = u128::from(self.horizontal);
        let b = u128::from(self.vertical);
        // The maximum of reach(y) - y is at y = b - b² / sqrt(a²+b²).
        self.vertical - (b.pow(4) / (a * a + b * b)).isqrt() as u64
    }
}

struct Contour {
    bounds: Rect,
    outer: Radius,
    inner: Radius,
    metric: PenMetric,
    peak: u64,
    first_step: u64,
    length: u64,
}

impl Contour {
    fn new(shape: RoundedRect, metric: PenMetric) -> Self {
        let radius = |corner, extent| (u64::from(corner) + 1).min(u64::from(extent)).div_ceil(2);
        let outer = Radius {
            horizontal: radius(
                shape.corner.0,
                shape.bounds.right.abs_diff(shape.bounds.left),
            ),
            vertical: radius(
                shape.corner.1,
                shape.bounds.bottom.abs_diff(shape.bounds.top),
            ),
        };
        let inner = Radius {
            horizontal: outer.horizontal - 1,
            vertical: outer.vertical - 1,
        };
        let mut contour = Self {
            bounds: shape.bounds,
            outer,
            inner,
            metric,
            peak: 0,
            first_step: 0,
            length: 0,
        };
        if inner.horizontal != 0 && inner.vertical != 0 {
            // The visible outline is bounded by the lesser of two corner
            // reaches. Its maximum rise relative to y occurs at either
            // tangent of slope one, at the intersection, or at an endpoint.
            let a = (u128::from(outer.horizontal) * u128::from(inner.vertical)).pow(2);
            let b = (u128::from(inner.horizontal) * u128::from(outer.vertical)).pow(2);
            let crossing = if b > a {
                let twice_b = 2 * u128::from(outer.vertical);
                twice_b.saturating_sub(2 * b / (b - a)) as u64
            } else {
                0
            };
            contour.peak = [
                1,
                inner.vertical,
                outer.slope_one(),
                inner.slope_one(),
                crossing,
            ]
            .into_iter()
            .flat_map(|row| [row.saturating_sub(1), row])
            .map(|row| row.clamp(1, inner.vertical))
            .max_by_key(|&row| contour.rise(row))
            .unwrap();
            let dx = contour.sides(0).0.abs_diff(contour.sides(1).0);
            contour.first_step = metric.axis_distance(u64::from(dx), 1, u64::from(dx != 0));
        }
        contour.length = contour.prefix(inner.vertical);
        contour
    }

    fn inner_reach(&self, row: u64) -> u64 {
        self.outer.reach(row).min(self.inner.reach(row))
    }

    fn rise(&self, row: u64) -> i64 {
        self.inner_reach(row) as i64 - row as i64
    }

    fn sides(&self, row: u64) -> (i32, i32) {
        if row != 0 {
            let reach = self.inner_reach(row);
            if reach != 0 {
                let (left, right) = self.outer.span(self.bounds, reach);
                return (left - 1, right);
            }
        }
        let (left, right) = self.outer.span(self.bounds, self.outer.reach(row + 1));
        (left, right - 1)
    }

    fn interior(&self, y: i32) -> Option<(i32, i32)> {
        let (top, bottom) = self.row_indices(y);
        let row = top.min(bottom);
        let reach = self.inner_reach(row.min(self.inner.vertical));
        (row > self.inner.vertical || reach != 0).then(|| self.outer.span(self.bounds, reach))
    }

    fn row_indices(&self, y: i32) -> (u64, u64) {
        (
            u64::from(y.abs_diff(self.bounds.top)),
            u64::from(y.abs_diff(self.bounds.bottom - 1)),
        )
    }

    fn prefix(&self, row: u64) -> u64 {
        if row == 0 {
            return 0;
        }
        if self.peak == 0 {
            return self.metric.vertical * row;
        }
        let start_reach = self.inner_reach(1);
        let dx = self.inner_reach(row) - start_reach;
        // The corner reach is concave. All x steps beyond the first step
        // per row occur before the peak of reach(y) - y. This skips clipped
        // prefixes without visiting every preceding row.
        let excess = (self.rise(row.min(self.peak)) - (start_reach as i64 - 1)) as u64;
        self.first_step + self.metric.axis_distance(dx, row - 1, dx - excess)
    }

    fn point(&self, row: u64, right: bool, bottom: bool) -> Point {
        let (l, r) = self.sides(row);
        let y = if bottom {
            i64::from(self.bounds.bottom - 1) - row as i64
        } else {
            i64::from(self.bounds.top) + row as i64
        };
        Point::new(if right { r } else { l }, y as i32)
    }

    fn segments(&self, y: i32, mut emit: impl FnMut(Point, Point, u64)) {
        let last = self.inner.vertical;
        let top_left = self.point(0, false, false);
        let top_right = self.point(0, true, false);
        let bottom_left = self.point(0, false, true);
        let bottom_right = self.point(0, true, true);
        let l_top = self.point(last, false, false);
        let l_bottom = self.point(last, false, true);
        let r_top = self.point(last, true, false);
        let r_bottom = self.point(last, true, true);
        let (top, bottom) = self.row_indices(y);
        let horizontal = self.metric.distance(top_right, top_left);
        let vertical = self.metric.distance(l_top, l_bottom);
        let corner = self.length;
        let mut line = |from: Point, to: Point, at| {
            if (from.y.min(to.y)..=from.y.max(to.y)).contains(&y) {
                emit(from, to, at);
            }
        };
        line(top_right, top_left, 0);
        self.corner_segments(top, false, false, true, horizontal, &mut line);
        line(l_top, l_bottom, horizontal + corner);
        self.corner_segments(
            bottom,
            false,
            true,
            false,
            horizontal + corner + vertical,
            &mut line,
        );
        line(
            bottom_left,
            bottom_right,
            horizontal + 2 * corner + vertical,
        );
        let second_side = 2 * horizontal + 2 * corner + vertical;
        self.corner_segments(bottom, true, true, true, second_side, &mut line);
        line(r_bottom, r_top, second_side + corner);
        self.corner_segments(
            top,
            true,
            false,
            false,
            second_side + corner + vertical,
            &mut line,
        );
    }

    fn corner_segments(
        &self,
        row: u64,
        right: bool,
        bottom: bool,
        forward: bool,
        offset: u64,
        emit: &mut impl FnMut(Point, Point, u64),
    ) {
        let last = self.inner.vertical;
        if row > last || last == 0 {
            return;
        }
        let prior = row.saturating_sub(1);
        let following = (row + 1).min(last);
        let edges = if forward {
            [(prior, row), (row, following)]
        } else {
            [(following, row), (row, prior)]
        };
        for (from, to) in edges {
            if from != to {
                let phase = if forward {
                    self.prefix(from)
                } else {
                    self.length - self.prefix(from)
                };
                emit(
                    self.point(from, right, bottom),
                    self.point(to, right, bottom),
                    offset + phase,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BackgroundMode, BrushHandle, ColorRef, Gdi, PenStyle};

    #[test]
    fn thin_hercules_curves_match_oem_solid_dash_and_dot_pixels() {
        let mut bytes = [0; 64 * 4];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_packed_bitmap(64, 32, 1, 1, &mut bytes).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        gdi.select_brush(dc, BrushHandle::NULL).unwrap();
        gdi.set_background_mode(dc, BackgroundMode::Transparent)
            .unwrap();
        let fixtures = include_bytes!("../tests/fixtures/win101-oem-curve-outlines.bin");
        for (style, expected) in [PenStyle::Solid, PenStyle::Dash, PenStyle::Dot]
            .into_iter()
            .zip(fixtures.chunks_exact(256))
        {
            let pen = gdi.create_styled_pen(style, 0, ColorRef::WHITE).unwrap();
            gdi.select_pen(dc, pen).unwrap();
            for clip in [false, true] {
                let clip_rect = Rect::new(4, 6, 56, 22);
                gdi.save_dc(dc).unwrap();
                if clip {
                    gdi.intersect_clip_rect(dc, clip_rect).unwrap();
                }
                gdi.set_bitmap_bits(bitmap, &[0; 256]).unwrap();
                gdi.ellipse(dc, Rect::new(2, 2, 29, 21)).unwrap();
                gdi.round_rect(dc, Rect::new(34, 2, 61, 28), Point::new(10, 12))
                    .unwrap();
                let mut actual = [0; 256];
                assert_eq!(gdi.get_bitmap_bits(bitmap, &mut actual), Ok(256));
                for y in 0..32 {
                    for x in 0..64 {
                        let index = (y * 8 + x / 8) as usize;
                        let mask = 0x80 >> (x & 7);
                        let keep = !clip || clip_rect.contains(Point::new(x, y));
                        assert_eq!(
                            actual[index] & mask != 0,
                            keep && expected[index] & mask != 0,
                            "{style:?} at ({x}, {y}), clip {clip}"
                        );
                    }
                }
                gdi.restore_dc(dc, -1).unwrap();
            }
        }
    }

    #[test]
    fn null_pen_curves_fill_the_oem_scanline_intervals() {
        let mut bytes = [0; 256];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_packed_bitmap(64, 32, 1, 1, &mut bytes).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        gdi.select_pen(dc, crate::PenHandle::NULL).unwrap();
        gdi.select_brush(dc, BrushHandle::WHITE).unwrap();
        gdi.ellipse(dc, Rect::new(2, 2, 29, 21)).unwrap();
        gdi.round_rect(dc, Rect::new(34, 2, 61, 28), Point::new(10, 12))
            .unwrap();
        let mut actual = [0; 256];
        gdi.get_bitmap_bits(bitmap, &mut actual).unwrap();
        assert_eq!(
            &actual,
            include_bytes!("../tests/fixtures/win101-oem-null-pen-curves.bin")
        );
    }

    #[test]
    fn planar_ega_curves_use_the_oem_distance_in_each_color_plane() {
        let mut bytes = [0; 3 * 256];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_packed_bitmap(64, 32, 3, 1, &mut bytes).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        for (index, expected) in (40..=46).step_by(2).zip([38, 48, 61, 122]) {
            assert_eq!(gdi.get_device_caps(dc, index), Ok(expected));
        }
        gdi.select_brush(dc, BrushHandle::NULL).unwrap();
        gdi.set_background_color(dc, ColorRef::rgb(0, 255, 0))
            .unwrap();
        let fixture = include_bytes!("../tests/fixtures/win101-ega-curve-phase.bin");
        let solid = &fixture[..256];
        for (style, expected) in [PenStyle::Dash, PenStyle::Dot]
            .into_iter()
            .zip(fixture[256..].chunks_exact(256))
        {
            let pen = gdi
                .create_styled_pen(style, 0, ColorRef::rgb(255, 0, 255))
                .unwrap();
            gdi.select_pen(dc, pen).unwrap();
            for background in [BackgroundMode::Transparent, BackgroundMode::Opaque] {
                gdi.set_background_mode(dc, background).unwrap();
                gdi.set_bitmap_bits(bitmap, &[0; 3 * 256]).unwrap();
                gdi.ellipse(dc, Rect::new(2, 2, 29, 21)).unwrap();
                gdi.round_rect(dc, Rect::new(34, 2, 61, 28), Point::new(10, 12))
                    .unwrap();
                let mut actual = [0; 3 * 256];
                gdi.get_bitmap_bits(bitmap, &mut actual).unwrap();
                assert_eq!(&actual[..256], expected);
                assert_eq!(&actual[512..], expected);
                for i in 0..256 {
                    let gap = if background == BackgroundMode::Opaque {
                        solid[i] & !expected[i]
                    } else {
                        0
                    };
                    assert_eq!(actual[256 + i], gap, "background byte {i}");
                }
            }
        }
    }

    #[test]
    fn rgb_curves_advance_dot_phase_one_step_per_pixel() {
        let mut pixels = [0; 64 * 32];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(64, 32, &mut pixels).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        gdi.select_brush(dc, BrushHandle::NULL).unwrap();
        gdi.set_background_mode(dc, BackgroundMode::Transparent)
            .unwrap();
        let color = ColorRef::rgb(0x12, 0x34, 0x56);
        let pen = gdi.create_styled_pen(PenStyle::Dot, 0, color).unwrap();
        gdi.select_pen(dc, pen).unwrap();
        gdi.ellipse(dc, Rect::new(2, 2, 29, 21)).unwrap();
        gdi.round_rect(dc, Rect::new(34, 2, 61, 28), Point::new(10, 12))
            .unwrap();
        for x in 0..64 {
            let marked =
                (9..=21).contains(&x) && x % 2 == 1 || (36..=58).contains(&x) && x % 2 == 0;
            let expected = if marked { color } else { ColorRef::BLACK };
            assert_eq!(gdi.get_pixel(dc, Point::new(x, 2)), Ok(expected), "x {x}");
        }
    }

    #[test]
    fn wide_hercules_curves_match_oem_scanlines() {
        let mut bytes = [0; 256];
        let mut gdi = Gdi::new();
        let info = gdi.create_ic(crate::DeviceProfile::Hercules).unwrap();
        let dc = gdi.create_compatible_dc_from(info).unwrap();
        let bitmap = gdi.create_packed_bitmap(64, 32, 1, 1, &mut bytes).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        let fixtures = include_bytes!("../tests/fixtures/win101-oem-wide-curves.bin");
        for (case, expected) in fixtures.chunks_exact(256).enumerate() {
            let width = 3 + (case % 3) as i32;
            let (pen_color, brush, mode) = if case < 3 {
                (
                    ColorRef::WHITE,
                    BrushHandle::NULL,
                    BackgroundMode::Transparent,
                )
            } else {
                (ColorRef::BLACK, BrushHandle::WHITE, BackgroundMode::Opaque)
            };
            let pen = gdi
                .create_styled_pen(PenStyle::Solid, width, pen_color)
                .unwrap();
            gdi.select_pen(dc, pen).unwrap();
            gdi.select_brush(dc, brush).unwrap();
            gdi.set_background_mode(dc, mode).unwrap();
            gdi.set_background_color(dc, ColorRef::BLACK).unwrap();
            gdi.set_bitmap_bits(bitmap, &[0; 256]).unwrap();
            gdi.ellipse(dc, Rect::new(2, 2, 29, 21)).unwrap();
            gdi.round_rect(dc, Rect::new(34, 2, 61, 28), Point::new(10, 12))
                .unwrap();
            let mut actual = [0; 256];
            assert_eq!(gdi.get_bitmap_bits(bitmap, &mut actual), Ok(256));
            assert_eq!(
                actual.as_slice(),
                expected,
                "pen width {width}, case {case}"
            );
        }
    }

    #[test]
    fn opaque_dashed_hercules_curves_match_oem_fills_and_tiny_extents() {
        let mut bytes = [0; 512];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_packed_bitmap(64, 64, 1, 1, &mut bytes).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        gdi.select_brush(dc, BrushHandle::WHITE).unwrap();
        gdi.set_background_mode(dc, BackgroundMode::Opaque).unwrap();
        gdi.set_background_color(dc, ColorRef::BLACK).unwrap();
        let pen = gdi
            .create_styled_pen(PenStyle::Dash, 0, ColorRef::WHITE)
            .unwrap();
        gdi.select_pen(dc, pen).unwrap();
        for rect in [
            Rect::new(2, 2, 29, 21),
            Rect::new(2, 34, 3, 35),
            Rect::new(5, 34, 6, 40),
            Rect::new(8, 34, 14, 35),
            Rect::new(16, 34, 18, 36),
            Rect::new(20, 34, 26, 40),
        ] {
            gdi.ellipse(dc, rect).unwrap();
        }
        for (rect, corners) in [
            (Rect::new(34, 2, 61, 28), Point::new(10, 12)),
            (Rect::new(30, 34, 40, 43), Point::new(10, 9)),
            (Rect::new(44, 34, 54, 43), Point::new(1, 5)),
        ] {
            gdi.round_rect(dc, rect, corners).unwrap();
        }
        let expected = include_bytes!("../tests/fixtures/win101-oem-filled-curves.bin");
        let mut actual = [0; 512];
        assert_eq!(gdi.get_bitmap_bits(bitmap, &mut actual), Ok(512));
        assert_eq!(&actual, expected);
    }

    #[test]
    fn skipped_corner_prefixes_match_a_step_by_step_walk() {
        for width in 1..52 {
            for height in 1..43 {
                let shape = RoundedRect::ellipse(Rect::new(-5, -3, width - 5, height - 3));
                let metric = PenMetric::for_raster(RasterColors::Monochrome);
                let contour = Contour::new(shape, metric);
                let mut expected = 0;
                for row in 1..=contour.inner.vertical {
                    expected += metric.distance(
                        contour.point(row - 1, false, false),
                        contour.point(row, false, false),
                    );
                    assert_eq!(contour.prefix(row), expected, "{width}x{height}, row {row}");
                }
            }
        }
    }

    #[test]
    fn full_i32_ellipse_keeps_a_styled_edge_in_a_small_clip() {
        let mut bytes = [0; 48];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_packed_bitmap(8, 24, 1, 1, &mut bytes).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        gdi.select_brush(dc, BrushHandle::NULL).unwrap();
        gdi.set_background_mode(dc, BackgroundMode::Transparent)
            .unwrap();
        let pen = gdi
            .create_styled_pen(PenStyle::Dash, 0, ColorRef::WHITE)
            .unwrap();
        gdi.select_pen(dc, pen).unwrap();
        gdi.ellipse(dc, Rect::new(i32::MIN, i32::MIN, 4, i32::MAX))
            .unwrap();
        let mut actual = [0; 48];
        gdi.get_bitmap_bits(bitmap, &mut actual).unwrap();
        let lit = actual
            .chunks_exact(2)
            .filter(|row| *row == [0x10, 0])
            .count();
        assert!((1..24).contains(&lit), "{actual:02x?}");
        assert!(actual
            .chunks_exact(2)
            .all(|row| row == [0, 0] || row == [0x10, 0]));
    }
}
