use super::{
    curve_outline::Scanlines, in_ellipse, point_on_raster_line, shape_edge, CurveStroke,
    RoundedRect,
};
use crate::metafile::Command as MetafileCommand;
use crate::raster::clipped_bounds;
use crate::surface::RasterColors;
use crate::{DcHandle, Error, Gdi, PenStyle, Point, Rect};

#[path = "sector_scanlines.rs"]
mod sector_scanlines;
use sector_scanlines::ProjectedSector;

impl Gdi<'_> {
    /// Draw a counterclockwise elliptical arc using the current pen.
    /// The two logical points define rays from the ellipse center. Direction
    /// is counterclockwise on the device.
    pub fn arc(&mut self, dc: DcHandle, rect: Rect, start: Point, end: Point) -> Result<(), Error> {
        if self
            .metafiles
            .record(dc, MetafileCommand::Arc(rect, start, end))?
        {
            return Ok(());
        }
        self.elliptical_sector(dc, rect, start, end, false)
    }

    /// Draw the elliptical arc and its radii with the pen and fill with the brush.
    /// Scanline devices draw a diameter when the two vertical rays coincide.
    pub fn pie(&mut self, dc: DcHandle, rect: Rect, start: Point, end: Point) -> Result<(), Error> {
        if self
            .metafiles
            .record(dc, MetafileCommand::Pie(rect, start, end))?
        {
            return Ok(());
        }
        self.elliptical_sector(dc, rect, start, end, true)
    }

    fn elliptical_sector(
        &mut self,
        dc: DcHandle,
        rect: Rect,
        start: Point,
        end: Point,
        pie: bool,
    ) -> Result<(), Error> {
        let state = self.drawing_state(dc)?;
        if rect.is_empty() {
            return Ok(());
        }
        let mapping = state.mapping;
        let rect = mapping.map_rect(rect)?.normalized();
        if rect.is_empty() {
            return Ok(());
        }
        let start = mapping.logical_to_device(start)?;
        let end = mapping.logical_to_device(end)?;
        let pen = self.log_pen(state.pen)?;
        if pen.style == PenStyle::Null && !pie {
            return Ok(());
        }
        let extent = self.wide_pen_extent(dc, &state, pen)?;
        let wide = extent
            .map(|extent| CurveStroke::new(RoundedRect::ellipse(rect), extent))
            .transpose()?;
        let thickness = if pen.style == PenStyle::Null {
            (0, 0)
        } else {
            extent.unwrap_or((1, 1))
        };
        let scanlines = (state.raster_colors != RasterColors::Rgb).then(|| {
            let outer = wide
                .as_ref()
                .map_or(RoundedRect::ellipse(rect), |stroke| stroke.outer);
            Scanlines::new(outer, thickness)
        });
        let wide_radii = extent
            .filter(|_| pie)
            .map(|(width, height)| crate::wide_pen::WidePen::new(width, u64::from(height)));
        let brush = self.brush(state.brush)?;
        let target = self.target(dc)?;
        let size = self.size(target);
        let bounds = match (&wide, &wide_radii) {
            (_, Some(radii)) => radii.bounds(rect),
            (Some(stroke), None) => stroke.outer.bounds,
            (None, None) => rect,
        };
        let draw = bounds.intersection(clipped_bounds(size, &state));
        if draw.is_empty() {
            return Ok(());
        }

        // The OEM GDI uses the midpoint of the first and last pixel indices.
        let center = Point::new(
            ((i64::from(rect.left) + i64::from(rect.right) - 1) / 2) as i32,
            ((i64::from(rect.top) + i64::from(rect.bottom) - 1) / 2) as i32,
        );
        let points = (start, end);
        let start = Ray::new(center, start).or_right();
        let end = Ray::new(center, end).or_right();
        let determinant = start.cross(end);
        let full = determinant == 0
            && start.x.signum() == end.x.signum()
            && start.y.signum() == end.y.signum();
        if let Some(scanlines) = &scanlines {
            let device_bounds = wide.as_ref().map_or(rect, |stroke| stroke.outer.bounds);
            let projection = ProjectedSector::new(device_bounds, center, points, thickness);
            if let Some(sector) = projection {
                let ink = (pen.style != PenStyle::Null).then_some(pen.color);
                let mut pixels = self.pixels_mut(target);
                for y in draw.top..draw.bottom {
                    sector.for_each_run(y, scanlines.sector_row(y), pie, |fill, run| {
                        for x in run.start.max(draw.left)..run.end.min(draw.right) {
                            let point = Point::new(x, y);
                            if !state.visible(point) {
                                continue;
                            }
                            let color = if fill {
                                brush.pixel(point, &state)
                            } else {
                                ink
                            };
                            if let Some(color) = color {
                                pixels.update(size.unchecked_index(point), |old| {
                                    state.mix_color(color, old)
                                });
                            }
                        }
                    });
                }
                return Ok(());
            }
        }
        let end_boundary = Ray {
            x: -end.x,
            y: -end.y,
        };
        let outline_limits =
            extent
                .filter(|_| scanlines.is_some())
                .map_or((0, 0), |(width, height)| {
                    let half = (width / 2, height / 2);
                    (start.outline_limit(half), end_boundary.outline_limit(half))
                });
        let in_sweep = |ray, (start_limit, end_limit)| {
            if full {
                return true;
            }
            // Device Y grows down, so a negative determinant denotes a
            // counterclockwise sweep of less than half a circle.
            let from_start = start.cross(ray) <= start_limit;
            let until_end = end_boundary.cross(ray) <= end_limit;
            if determinant > 0 {
                from_start || until_end
            } else {
                from_start && until_end
            }
        };
        let vertical_diameter = (pie && full && start.x == 0 && scanlines.is_some()).then(|| {
            // A vertical diameter uses the physical pen width, with the
            // extra column of an even width on the left.
            let width = i64::from(extent.map_or(1, |(width, _)| width));
            let left = i64::from(center.x) - width / 2;
            left..left + width
        });
        let (start_pixel, end_pixel) = if full && (!pie || vertical_diameter.is_some()) {
            (center, center)
        } else {
            (
                start.ellipse_endpoint(rect, center),
                end.ellipse_endpoint(rect, center),
            )
        };
        let radii_path = [start_pixel, center, end_pixel];
        let ellipse = |point| in_ellipse(rect, point);
        let mut pixels = self.pixels_mut(target);
        for y in draw.top..draw.bottom {
            let row = scanlines.as_ref().map(|curve| curve.row(y));
            for x in draw.left..draw.right {
                let point = Point::new(x, y);
                if !state.visible(point) {
                    continue;
                }
                let radial_outline =
                    if let (Some(diameter), Some((outside, _))) = (&vertical_diameter, &row) {
                        diameter.contains(&i64::from(x)) && outside.contains(&x)
                    } else if wide.is_some() {
                        wide_radii
                            .as_ref()
                            .is_some_and(|radii| radii.covers(point, radii_path.into_iter()))
                    } else {
                        ((!full || pie) && (point == start_pixel || point == end_pixel)
                            || pie
                                && (point_on_raster_line(point, center, start_pixel)
                                    || point_on_raster_line(point, center, end_pixel)))
                            && ellipse(point)
                    };
                let (border, interior) = if let Some((outside, inside)) = &row {
                    (
                        outside.contains(&x) && !inside.contains(&x),
                        inside.contains(&x),
                    )
                } else if let Some(stroke) = &wide {
                    (stroke.covers(point), pie && stroke.inner.contains(point))
                } else {
                    let interior = ellipse(point);
                    (
                        pen.style != PenStyle::Null && interior && shape_edge(point, ellipse),
                        interior,
                    )
                };
                let ray = Ray::new(center, point);
                let arc_outline = border && in_sweep(ray, outline_limits);
                let color = if pen.style != PenStyle::Null && (radial_outline || arc_outline) {
                    Some(pen.color)
                } else if pie && interior && in_sweep(ray, (0, 0)) {
                    brush.pixel(point, &state)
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BrushHandle, ColorRef, Mapping, PenHandle, Rop2};

    #[test]
    fn coincident_hercules_arc_rays_match_oem_full_scanlines() {
        let fixture = include_bytes!("../tests/fixtures/win101-oem-full-arcs.bin");
        let mut storage = [0; 128];
        let mut gdi = Gdi::new();
        let profile = gdi.create_ic(crate::DeviceProfile::Hercules).unwrap();
        let dc = gdi.create_compatible_dc_from(profile).unwrap();
        let bitmap = gdi
            .create_packed_bitmap(32, 32, 1, 1, &mut storage)
            .unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        gdi.select_brush(dc, BrushHandle::WHITE).unwrap();
        for (width, expected) in [0, 3, 5].into_iter().zip(fixture.chunks_exact(128)) {
            let pen = gdi
                .create_styled_pen(PenStyle::Solid, width, ColorRef::WHITE)
                .unwrap();
            gdi.select_pen(dc, pen).unwrap();
            for end in [Point::new(30, 11), Point::new(33, 11)] {
                gdi.set_bitmap_bits(bitmap, &[0; 128]).unwrap();
                gdi.arc(dc, Rect::new(2, 2, 29, 21), Point::new(30, 11), end)
                    .unwrap();
                let mut actual = [0; 128];
                gdi.get_bitmap_bits(bitmap, &mut actual).unwrap();
                assert_eq!(
                    actual.as_slice(),
                    expected,
                    "width {width}, endpoint {end:?}"
                );
            }
        }
    }

    #[test]
    fn wide_hercules_arc_ends_match_oem_scanlines() {
        let fixture = include_bytes!("../tests/fixtures/win101-oem-wide-arc-ends.bin");
        let vectors = [
            (12, 0),
            (10, -5),
            (0, -9),
            (-10, -5),
            (-12, 0),
            (-10, 5),
            (0, 9),
            (10, 5),
        ];
        let pairs =
            (0..8)
                .map(|start| (start, (start + 1) % 8))
                .chain([(0, 3), (1, 6), (5, 2), (7, 4)]);
        let point = |(x, y)| Point::new(15 + x, 11 + y);
        let cases = pairs
            .map(|(start, end)| {
                (
                    3,
                    Rect::new(2, 2, 29, 21),
                    point(vectors[start]),
                    point(vectors[end]),
                )
            })
            .chain([3, 4, 5].map(|width| {
                (
                    width,
                    Rect::new(2, 2, 29, 27),
                    Point::new(30, 14),
                    Point::new(16, 0),
                )
            }));
        let mut storage = [0; 128];
        let mut gdi = Gdi::new();
        let profile = gdi.create_ic(crate::DeviceProfile::Hercules).unwrap();
        let dc = gdi.create_compatible_dc_from(profile).unwrap();
        let bitmap = gdi
            .create_packed_bitmap(32, 32, 1, 1, &mut storage)
            .unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        for (index, ((width, bounds, start, end), expected)) in
            cases.zip(fixture.chunks_exact(128)).enumerate()
        {
            let pen = gdi
                .create_styled_pen(PenStyle::Solid, width, ColorRef::WHITE)
                .unwrap();
            gdi.select_pen(dc, pen).unwrap();
            gdi.set_bitmap_bits(bitmap, &[0; 128]).unwrap();
            gdi.arc(dc, bounds, start, end).unwrap();
            let mut actual = [0; 128];
            gdi.get_bitmap_bits(bitmap, &mut actual).unwrap();
            for (y, (a, e)) in actual
                .chunks_exact(4)
                .zip(expected.chunks_exact(4))
                .enumerate()
            {
                assert_eq!(a, e, "OEM wide arc {index}, row {y}");
            }
        }
    }

    #[test]
    fn hercules_horizontal_sector_ray_order_matches_oem_scanlines() {
        let fixture = include_bytes!("../tests/fixtures/win101-oem-horizontal-sector-rays.bin");
        let mut storage = [0; 512];
        let mut gdi = Gdi::new();
        let profile = gdi.create_ic(crate::DeviceProfile::Hercules).unwrap();
        let dc = gdi.create_compatible_dc_from(profile).unwrap();
        let bitmap = gdi
            .create_packed_bitmap(64, 64, 1, 1, &mut storage)
            .unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        gdi.set_background_color(dc, ColorRef::BLACK).unwrap();

        let suites = [
            [
                (Rect::new(2, 2, 29, 21), 12, 8),
                (Rect::new(34, 2, 61, 21), 40, 44),
                (Rect::new(2, 34, 29, 53), 12, -4),
                (Rect::new(34, 34, 61, 53), -4, -12),
            ],
            [
                (Rect::new(-17, 5, 10, 22), -1, -2),
                (Rect::new(34, 6, 61, 28), 55, 60),
                (Rect::new(4, 34, 17, 46), 16, 23),
                (Rect::new(34, 34, 59, 49), 42, 38),
            ],
        ];
        let mut images = fixture.chunks_exact(512);
        let draw = |gdi: &mut Gdi<'_>, cases: [(Rect, i32, i32); 4], pie| {
            for (bounds, from, to) in cases {
                let y = (bounds.top + bounds.bottom - 1) / 2;
                let from = Point::new(from, y);
                let to = Point::new(to, y);
                if pie {
                    gdi.pie(dc, bounds, from, to).unwrap();
                } else {
                    gdi.arc(dc, bounds, from, to).unwrap();
                }
            }
        };
        for (suite, cases) in suites.into_iter().enumerate() {
            for (pie, filled) in [(false, false), (true, false), (true, true)] {
                let (brush, color) = if filled {
                    (BrushHandle::WHITE, ColorRef::BLACK)
                } else {
                    (BrushHandle::NULL, ColorRef::WHITE)
                };
                gdi.select_brush(dc, brush).unwrap();
                for width in [0, 2] {
                    let pen = gdi
                        .create_styled_pen(PenStyle::Solid, width, color)
                        .unwrap();
                    gdi.select_pen(dc, pen).unwrap();
                    gdi.set_bitmap_bits(bitmap, &[0; 512]).unwrap();
                    draw(&mut gdi, cases, pie);
                    let mut actual = [0; 512];
                    gdi.get_bitmap_bits(bitmap, &mut actual).unwrap();
                    let expected = images.next().unwrap();
                    for (y, (a, e)) in actual
                        .chunks_exact(8)
                        .zip(expected.chunks_exact(8))
                        .enumerate()
                    {
                        assert_eq!(
                            a, e,
                            "OEM suite {suite}, Pie {pie}, fill {filled}, width {width}, row {y}"
                        );
                    }
                    gdi.select_pen(dc, PenHandle::BLACK).unwrap();
                    gdi.delete_object(crate::Object::Pen(pen)).unwrap();
                }
            }
        }
        gdi.select_pen(dc, PenHandle::NULL).unwrap();
        gdi.select_brush(dc, BrushHandle::WHITE).unwrap();
        gdi.set_bitmap_bits(bitmap, &[0; 512]).unwrap();
        draw(&mut gdi, suites[0], true);
        let mut actual = [0; 512];
        gdi.get_bitmap_bits(bitmap, &mut actual).unwrap();
        let expected = images.next().unwrap();
        for (y, (a, e)) in actual
            .chunks_exact(8)
            .zip(expected.chunks_exact(8))
            .enumerate()
        {
            assert_eq!(a, e, "OEM null-pen Pie row {y}");
        }
        assert!(images.next().is_none());
    }

    type HorizontalCases = [(Rect, i32, i32); 4];

    fn compare_horizontal_sectors(
        fixture: &[u8],
        suites: impl IntoIterator<Item = (HorizontalCases, [i32; 3], bool, bool)>,
    ) {
        let mut storage = [0; 512];
        let mut gdi = Gdi::new();
        let profile = gdi.create_ic(crate::DeviceProfile::Hercules).unwrap();
        let dc = gdi.create_compatible_dc_from(profile).unwrap();
        let bitmap = gdi
            .create_packed_bitmap(64, 64, 1, 1, &mut storage)
            .unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        gdi.set_background_color(dc, ColorRef::BLACK).unwrap();
        let mut images = fixture.chunks_exact(512);

        for (cases, widths, pie, filled) in suites {
            let (brush, color) = if filled {
                (BrushHandle::WHITE, ColorRef::BLACK)
            } else {
                (BrushHandle::NULL, ColorRef::WHITE)
            };
            gdi.select_brush(dc, brush).unwrap();
            for width in widths {
                let pen = gdi
                    .create_styled_pen(PenStyle::Solid, width, color)
                    .unwrap();
                gdi.select_pen(dc, pen).unwrap();
                gdi.set_bitmap_bits(bitmap, &[0; 512]).unwrap();
                for (bounds, start, end) in cases {
                    let y = (bounds.top + bounds.bottom - 1) / 2;
                    let start = Point::new(start, y);
                    let end = Point::new(end, y);
                    if pie {
                        gdi.pie(dc, bounds, start, end).unwrap();
                    } else {
                        gdi.arc(dc, bounds, start, end).unwrap();
                    }
                }
                let mut actual = [0; 512];
                gdi.get_bitmap_bits(bitmap, &mut actual).unwrap();
                let expected = images.next().unwrap();
                for (y, (a, e)) in actual
                    .chunks_exact(8)
                    .zip(expected.chunks_exact(8))
                    .enumerate()
                {
                    assert_eq!(a, e, "OEM wide horizontal Pie {pie}, fill {filled}, width {width}, row {y}, cases {cases:?}");
                }
                gdi.select_pen(dc, PenHandle::BLACK).unwrap();
                gdi.delete_object(crate::Object::Pen(pen)).unwrap();
            }
        }
        assert!(images.next().is_none());
    }

    #[test]
    fn hercules_wide_horizontal_sector_rays_match_oem_scanlines() {
        let fixture = include_bytes!("../tests/fixtures/win101-oem-wide-horizontal-rays.bin");
        let regular = [19, 20].into_iter().flat_map(|height| {
            let cases = core::array::from_fn(|q| {
                let (x, y) = [(0, 0), (32, 0), (0, 32), (32, 32)][q];
                let (start, end) = [(12, 8), (44, 44), (20, 23), (44, -4)][q];
                (Rect::new(x + 6, y + 6, x + 26, y + 6 + height), start, end)
            });
            [false, true].map(|pie| (cases, [4, 5, 7], pie, false))
        });
        let varied = [
            (Rect::new(-16, 7, 10, 22), -1, -2),
            (Rect::new(36, 4, 60, 28), 40, 44),
            (Rect::new(5, 36, 28, 50), 18, 25),
            (Rect::new(43, 44, 49, 51), 44, 40),
        ];
        let skinny = core::array::from_fn(|q| {
            let (x, y) = [(0, 0), (32, 0), (0, 32), (32, 32)][q];
            let q = q as i32;
            (
                Rect::new(x + 11, y + 9, x + 13 + 2 * q, y + 20 + q),
                x + 23,
                x + 23,
            )
        });
        compare_horizontal_sectors(
            fixture,
            regular.chain([
                (varied, [4, 5, 7], false, false),
                (varied, [4, 5, 7], true, false),
                (varied, [4, 5, 7], true, true),
                (skinny, [7, 10, 13], false, false),
            ]),
        );
    }

    #[test]
    fn hercules_even_horizontal_rays_match_oem_scanline_endpoints() {
        let fixture = include_bytes!("../tests/fixtures/win101-oem-even-horizontal-rays.bin");
        let suites = [
            (
                [
                    (Rect::new(-21, 6, 9, 25), -1, -5),
                    (Rect::new(38, 6, 58, 26), 41, 46),
                    (Rect::new(-23, 38, 12, 55), -5, -1),
                    (Rect::new(36, 37, 59, 58), 55, 59),
                ],
                [3, 6, 8],
            ),
            (
                [
                    (Rect::new(6, 6, 26, 26), 12, 8),
                    (Rect::new(38, 7, 57, 22), 43, 37),
                    (Rect::new(6, 38, 24, 56), 10, 12),
                    (Rect::new(36, 38, 54, 59), 50, 54),
                ],
                [3, 6, 8],
            ),
            (
                [
                    (Rect::new(10, 9, 23, 19), 13, 12),
                    (Rect::new(47, 8, 57, 18), 48, 49),
                    (Rect::new(9, 40, 16, 48), 10, 8),
                    (Rect::new(44, 41, 49, 45), 45, 44),
                ],
                [3, 6, 8],
            ),
            (
                [
                    (Rect::new(6, 5, 25, 24), -5, -8),
                    (Rect::new(38, 7, 57, 26), 42, 32),
                    (Rect::new(4, 36, 30, 62), 11, 11),
                    (Rect::new(38, 40, 59, 54), 47, 45),
                ],
                [9, 12, 15],
            ),
            (
                [
                    (Rect::new(8, 6, 22, 10), 10, 13),
                    (Rect::new(38, 5, 53, 10), 44, 43),
                    (Rect::new(12, 40, 21, 47), 13, 14),
                    (Rect::new(42, 40, 47, 45), 47, 49),
                ],
                [9, 12, 15],
            ),
            (
                [
                    (Rect::new(4, 8, 25, 18), 20, 18),
                    (Rect::new(39, 6, 54, 16), 50, 48),
                    (Rect::new(5, 36, 23, 60), 5, 4),
                    (Rect::new(38, 33, 55, 58), 31, 37),
                ],
                [3, 6, 8],
            ),
        ];
        compare_horizontal_sectors(
            fixture,
            suites.into_iter().flat_map(|(cases, widths)| {
                [
                    (cases, widths, false, false),
                    (cases, widths, true, false),
                    (cases, widths, true, true),
                ]
            }),
        );
    }

    #[test]
    fn hercules_oblique_sectors_match_oem_scanlines() {
        let fixture = include_bytes!("../tests/fixtures/win101-oem-oblique-sectors.bin");
        let suites = [
            (
                [
                    (Rect::new(6, 6, 26, 25), (11, -4), (3, -7)),
                    (Rect::new(38, 6, 58, 26), (8, -9), (-3, -4)),
                    (Rect::new(6, 38, 27, 56), (11, -2), (1, 4)),
                    (Rect::new(36, 37, 59, 58), (7, 8), (8, -2)),
                ],
                [1, 4, 6],
            ),
            (
                [
                    (Rect::new(6, 6, 26, 26), (11, 7), (-5, 3)),
                    (Rect::new(38, 7, 57, 22), (-8, -2), (4, 7)),
                    (Rect::new(6, 38, 24, 56), (-8, 2), (-3, -10)),
                    (Rect::new(36, 38, 54, 59), (-7, 6), (-1, -8)),
                ],
                [1, 3, 8],
            ),
            (
                [
                    (Rect::new(6, 6, 26, 26), (12, 8), (3, 2)),
                    (Rect::new(38, 7, 57, 22), (15, -10), (3, -2)),
                    (Rect::new(6, 38, 24, 56), (-8, -2), (-4, -1)),
                    (Rect::new(36, 38, 54, 59), (7, 4), (-7, -4)),
                ],
                [1, 4, 6],
            ),
            (
                [
                    (Rect::new(10, 9, 23, 19), (-2, -3), (-4, 3)),
                    (Rect::new(47, 8, 57, 18), (4, -2), (-9, -3)),
                    (Rect::new(9, 40, 16, 48), (5, 2), (-4, 8)),
                    (Rect::new(44, 41, 49, 45), (-1, 3), (1, -4)),
                ],
                [3, 6, 8],
            ),
            (
                [
                    (Rect::new(6, 5, 25, 24), (-16, -9), (-9, -6)),
                    (Rect::new(38, 7, 57, 26), (-6, -2), (-7, 4)),
                    (Rect::new(4, 36, 30, 62), (-8, -12), (8, 12)),
                    (Rect::new(38, 40, 59, 54), (5, 7), (-3, -6)),
                ],
                [9, 12, 15],
            ),
            (
                [
                    (Rect::new(6, 5, 25, 24), (0, -9), (7, -6)),
                    (Rect::new(38, 7, 57, 26), (-6, 0), (-7, 4)),
                    (Rect::new(4, 36, 30, 62), (-8, -12), (8, 0)),
                    (Rect::new(38, 40, 59, 54), (5, 7), (0, -6)),
                ],
                [3, 6, 8],
            ),
            (
                [
                    (Rect::new(5, 5, 6, 6), (4, -1), (-1, -4)),
                    (Rect::new(37, 5, 39, 6), (4, 0), (0, -3)),
                    (Rect::new(5, 37, 6, 39), (-3, 2), (2, 3)),
                    (Rect::new(37, 37, 39, 39), (3, 0), (-4, 0)),
                ],
                [1, 3, 6],
            ),
            (
                [
                    (Rect::new(5, 5, 13, 6), (-4, -2), (2, -3)),
                    (Rect::new(37, 5, 44, 7), (-6, -2), (6, 2)),
                    (Rect::new(5, 37, 6, 46), (-5, 4), (4, -2)),
                    (Rect::new(37, 37, 39, 46), (0, -6), (0, 6)),
                ],
                [1, 3, 6],
            ),
        ];
        let mut storage = [0; 512];
        let mut gdi = Gdi::new();
        let profile = gdi.create_ic(crate::DeviceProfile::Hercules).unwrap();
        let dc = gdi.create_compatible_dc_from(profile).unwrap();
        let bitmap = gdi
            .create_packed_bitmap(64, 64, 1, 1, &mut storage)
            .unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        gdi.set_background_color(dc, ColorRef::BLACK).unwrap();
        let mut images = fixture.chunks_exact(512);

        for (suite, (cases, widths)) in suites.into_iter().enumerate() {
            let solid = PenStyle::Solid;
            let extra = (suite < 4).then_some([
                (true, true, PenStyle::Null, Rop2::COPY_PEN),
                (true, true, solid, Rop2::XOR_PEN),
            ]);
            for (pie, fill, style, rop) in [
                (false, false, solid, Rop2::COPY_PEN),
                (true, false, solid, Rop2::COPY_PEN),
                (true, true, solid, Rop2::COPY_PEN),
                (true, false, solid, Rop2::XOR_PEN),
            ]
            .into_iter()
            .take(if suite < 6 { 4 } else { 2 })
            .chain(extra.into_iter().flatten())
            {
                let brush = if fill {
                    BrushHandle::WHITE
                } else {
                    BrushHandle::NULL
                };
                let color = if fill && rop == Rop2::COPY_PEN {
                    ColorRef::BLACK
                } else {
                    ColorRef::WHITE
                };
                gdi.select_brush(dc, brush).unwrap();
                gdi.set_rop2(dc, rop).unwrap();
                let sizes: &[i32] = if style == PenStyle::Null {
                    &[0]
                } else {
                    &widths
                };
                for &width in sizes {
                    let pen = gdi.create_styled_pen(style, width, color).unwrap();
                    gdi.select_pen(dc, pen).unwrap();
                    gdi.set_bitmap_bits(bitmap, &[0; 512]).unwrap();
                    for (bounds, (sx, sy), (ex, ey)) in cases {
                        let x = (bounds.left + bounds.right - 1) / 2;
                        let y = (bounds.top + bounds.bottom - 1) / 2;
                        let start = Point::new(x + sx, y + sy);
                        let end = Point::new(x + ex, y + ey);
                        if pie {
                            gdi.pie(dc, bounds, start, end).unwrap();
                        } else {
                            gdi.arc(dc, bounds, start, end).unwrap();
                        }
                    }
                    let mut actual = [0; 512];
                    gdi.get_bitmap_bits(bitmap, &mut actual).unwrap();
                    for (row, (got, expected)) in actual
                        .chunks_exact(8)
                        .zip(images.next().unwrap().chunks_exact(8))
                        .enumerate()
                    {
                        assert_eq!(got, expected,
                            "suite={suite}, Pie={pie}, fill={fill}, ROP={rop:?}, pen={width}, row={row}");
                    }
                    gdi.select_pen(dc, PenHandle::BLACK).unwrap();
                    gdi.delete_object(crate::Object::Pen(pen)).unwrap();
                }
            }
        }
        assert!(images.next().is_none());
    }

    #[test]
    fn hercules_coincident_vertical_pie_rays_match_oem_diameters() {
        let fixture = include_bytes!("../tests/fixtures/win101-oem-pie-vertical-diameters.bin");
        let mut storage = [0; 128];
        let mut gdi = Gdi::new();
        let profile = gdi.create_ic(crate::DeviceProfile::Hercules).unwrap();
        let dc = gdi.create_compatible_dc_from(profile).unwrap();
        let bitmap = gdi
            .create_packed_bitmap(32, 32, 1, 1, &mut storage)
            .unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        gdi.select_brush(dc, BrushHandle::NULL).unwrap();

        let cases = [
            (Rect::new(2, 2, 29, 21), [0, 3, 5], [(11, 11), (12, 12)]),
            (Rect::new(4, 4, 29, 23), [2, 4, 6], [(3, 7); 2]),
            (Rect::new(5, 4, 29, 24), [2, 4, 6], [(3, 7); 2]),
        ];
        let mut images = fixture.chunks_exact(128);
        for (bounds, widths, lengths) in cases {
            let cx = (bounds.left + bounds.right - 1) / 2;
            let cy = (bounds.top + bounds.bottom - 1) / 2;
            for width in widths {
                let pen = gdi
                    .create_styled_pen(PenStyle::Solid, width, ColorRef::WHITE)
                    .unwrap();
                gdi.select_pen(dc, pen).unwrap();
                for (direction, (first, second)) in [-1, 1].into_iter().zip(lengths) {
                    let start = Point::new(cx, cy + direction * first);
                    let end = Point::new(cx, cy + direction * second);
                    gdi.set_bitmap_bits(bitmap, &[0; 128]).unwrap();
                    gdi.pie(dc, bounds, start, end).unwrap();
                    let mut actual = [0; 128];
                    gdi.get_bitmap_bits(bitmap, &mut actual).unwrap();
                    let expected = images.next().unwrap();
                    for (y, (a, e)) in actual
                        .chunks_exact(4)
                        .zip(expected.chunks_exact(4))
                        .enumerate()
                    {
                        assert_eq!(a, e, "OEM vertical Pie {bounds:?}, width {width}, direction {direction}, row {y}");
                    }
                    gdi.set_rop2(dc, Rop2::XOR_PEN).unwrap();
                    gdi.pie(dc, bounds, start, end).unwrap();
                    gdi.get_bitmap_bits(bitmap, &mut actual).unwrap();
                    assert_eq!(actual, [0; 128], "XOR at the diameter–contour joins");
                    gdi.set_rop2(dc, Rop2::COPY_PEN).unwrap();
                }
            }
        }
        gdi.select_brush(dc, BrushHandle::WHITE).unwrap();
        gdi.set_background_color(dc, ColorRef::BLACK).unwrap();
        for width in [0, 3, 5] {
            let pen = gdi
                .create_styled_pen(PenStyle::Solid, width, ColorRef::BLACK)
                .unwrap();
            gdi.select_pen(dc, pen).unwrap();
            gdi.set_bitmap_bits(bitmap, &[0; 128]).unwrap();
            let ray = Point::new(15, 0);
            gdi.pie(dc, Rect::new(2, 2, 29, 21), ray, ray).unwrap();
            let mut actual = [0; 128];
            gdi.get_bitmap_bits(bitmap, &mut actual).unwrap();
            assert_eq!(
                actual.as_slice(),
                images.next().unwrap(),
                "filled Pie width {width}"
            );
        }
        assert!(images.next().is_none());
    }

    #[test]
    fn wide_arc_and_pie_share_widened_ellipse_and_mix_overlapping_radii_once() {
        let mut pixels = [0; 20 * 20];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(20, 20, &mut pixels).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        let pen = gdi
            .create_styled_pen(PenStyle::Solid, 4, ColorRef::WHITE)
            .unwrap();
        gdi.select_pen(dc, pen).unwrap();
        gdi.select_brush(dc, BrushHandle::NULL).unwrap();
        gdi.set_rop2(dc, Rop2::XOR_PEN).unwrap();
        let bound = Rect::new(5, 5, 15, 15);
        let start = Point::new(20, 9);
        let end = Point::new(9, 0);
        gdi.arc(dc, bound, start, end).unwrap();
        assert_eq!(gdi.get_pixel(dc, Point::new(16, 9)), Ok(ColorRef::WHITE));
        assert_eq!(gdi.get_pixel(dc, Point::new(9, 3)), Ok(ColorRef::WHITE));
        assert_eq!(gdi.get_pixel(dc, Point::new(3, 9)), Ok(ColorRef::BLACK));
        assert_eq!(gdi.get_pixel(dc, Point::new(9, 9)), Ok(ColorRef::BLACK));

        gdi.set_bitmap_pixels(bitmap, &[0; 20 * 20]).unwrap();
        gdi.pie(dc, bound, start, end).unwrap();
        assert_eq!(gdi.get_pixel(dc, Point::new(14, 9)), Ok(ColorRef::WHITE));
        assert_eq!(gdi.get_pixel(dc, Point::new(9, 9)), Ok(ColorRef::WHITE));
        assert_eq!(gdi.get_pixel(dc, Point::new(3, 9)), Ok(ColorRef::BLACK));
    }

    #[test]
    fn arc_projects_rays_and_sweeps_counterclockwise_with_device_reflection() {
        let mut pixels = [0; 15 * 9];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(15, 9, &mut pixels).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        gdi.select_pen(dc, PenHandle::WHITE).unwrap();
        gdi.move_to(dc, Point::new(2, 2)).unwrap();
        let ellipse = Rect::new(0, 0, 15, 9);
        let start = Point::new(8, 4);
        let end = Point::new(7, -70_000);
        gdi.arc(dc, ellipse, start, end).unwrap();
        let pixel =
            |gdi: &Gdi<'_>, x: usize, y: usize| gdi.bitmap_pixels(bitmap).unwrap()[y * 15 + x];
        assert_eq!(pixel(&gdi, 14, 4), ColorRef::WHITE.raw());
        assert_eq!(pixel(&gdi, 7, 0), ColorRef::WHITE.raw());
        assert_eq!(pixel(&gdi, 12, 1), ColorRef::WHITE.raw());
        assert_eq!(pixel(&gdi, 7, 8), 0);
        assert_eq!(pixel(&gdi, 0, 4), 0);
        assert_eq!(pixel(&gdi, 8, 4), 0);
        assert_eq!(gdi.current_position(dc), Ok(Point::new(2, 2)));

        gdi.set_rop2(dc, Rop2::XOR_PEN).unwrap();
        gdi.arc(dc, ellipse, start, end).unwrap();
        let mirror = Mapping::new(
            Point::new(0, 0),
            Point::new(1, 1),
            Point::new(15, 0),
            Point::new(-1, 1),
        )
        .unwrap();
        gdi.set_mapping(dc, mirror).unwrap();
        gdi.arc(dc, ellipse, Point::new(9, 4), Point::new(8, -70_000))
            .unwrap();
        assert_eq!(pixel(&gdi, 0, 4), ColorRef::WHITE.raw());
        assert_eq!(pixel(&gdi, 7, 8), ColorRef::WHITE.raw());
        assert_eq!(pixel(&gdi, 14, 4), ColorRef::WHITE.raw());
        assert_eq!(pixel(&gdi, 7, 0), ColorRef::WHITE.raw());
        assert_eq!(pixel(&gdi, 2, 1), 0);
    }

    #[test]
    fn pie_applies_pen_and_brush_once_and_keeps_center_of_coincident_rays() {
        let mut pixels = [0; 15 * 9];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(15, 9, &mut pixels).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        let pen = gdi.create_pen(ColorRef::rgb(32, 0, 0)).unwrap();
        let brush = gdi.create_solid_brush(ColorRef::rgb(64, 0, 0)).unwrap();
        gdi.select_pen(dc, pen).unwrap();
        gdi.select_brush(dc, brush).unwrap();
        gdi.set_rop2(dc, Rop2::XOR_PEN).unwrap();
        let ellipse = Rect::new(0, 0, 15, 9);
        let start = Point::new(100, 4);
        let end = Point::new(7, 3);
        let pixel =
            |gdi: &Gdi<'_>, x: usize, y: usize| gdi.bitmap_pixels(bitmap).unwrap()[y * 15 + x];
        gdi.pie(dc, ellipse, start, end).unwrap();
        assert_eq!(pixel(&gdi, 7, 4), 32);
        assert_eq!(pixel(&gdi, 14, 4), 32);
        assert_eq!(pixel(&gdi, 7, 2), 32);
        assert_eq!(pixel(&gdi, 9, 2), 64);
        assert_eq!(pixel(&gdi, 9, 5), 0);
        gdi.pie(dc, ellipse, start, end).unwrap();
        assert!(gdi.bitmap_pixels(bitmap).unwrap().iter().all(|&p| p == 0));

        let coincident = Point::new(8, 4);
        gdi.pie(dc, ellipse, start, coincident).unwrap();
        assert_eq!(pixel(&gdi, 7, 8), 32);
        assert_eq!(pixel(&gdi, 0, 4), 32);
        assert_eq!(pixel(&gdi, 7, 4), 32);
        assert_eq!(pixel(&gdi, 13, 4), 32);
        assert_eq!(pixel(&gdi, 12, 5), 64);
        gdi.pie(dc, ellipse, start, coincident).unwrap();
        assert!(gdi.bitmap_pixels(bitmap).unwrap().iter().all(|&p| p == 0));

        gdi.select_brush(dc, BrushHandle::NULL).unwrap();
        gdi.ellipse(dc, ellipse).unwrap();
        gdi.arc(dc, ellipse, start, coincident).unwrap();
        assert!(gdi.bitmap_pixels(bitmap).unwrap().iter().all(|&p| p == 0));
    }

    #[test]
    fn wide_pie_projects_and_clips_without_coordinate_narrowing() {
        let mut pixels = [0; 4];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(2, 2, &mut pixels).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        gdi.select_pen(dc, PenHandle::NULL).unwrap();
        gdi.intersect_clip_rect(dc, Rect::new(1, 1, 2, 2)).unwrap();
        gdi.pie(
            dc,
            Rect::new(i32::MIN, i32::MIN, i32::MAX, i32::MAX),
            Point::new(i32::MAX, 0),
            Point::new(i32::MAX, 0),
        )
        .unwrap();
        assert_eq!(
            gdi.bitmap_pixels(bitmap),
            Ok([0, 0, 0, ColorRef::WHITE.raw()].as_slice())
        );
    }
}

#[derive(Clone, Copy)]
struct Ray {
    x: i64,
    y: i64,
}

impl Ray {
    fn new(center: Point, point: Point) -> Self {
        Self {
            x: i64::from(point.x) - i64::from(center.x),
            y: i64::from(point.y) - i64::from(center.y),
        }
    }

    fn or_right(self) -> Self {
        if self.x == 0 && self.y == 0 {
            Self { x: 1, y: 0 }
        } else {
            self
        }
    }

    fn cross(self, other: Self) -> i128 {
        i128::from(self.x) * i128::from(other.y) - i128::from(self.y) * i128::from(other.x)
    }

    fn outline_limit(self, (half_width, half_height): (u32, u32)) -> i128 {
        // Wide scanlines extend the ray by the pen's projected half-width.
        // The OEM horizontal boundary includes its extra rows only to the left.
        if self.y == 0 {
            i128::from((-self.x).max(0)) * i128::from(half_height)
        } else {
            i128::from(self.y.abs()) * i128::from(half_width)
                + i128::from(self.x.abs()) * i128::from(half_height)
        }
    }

    fn ellipse_endpoint(self, rect: Rect, center: Point) -> Point {
        let x_major = self.x.unsigned_abs() >= self.y.unsigned_abs();
        let (major, minor, origin, first, end) = if x_major {
            (self.x, self.y, center.x, rect.left, rect.right)
        } else {
            (self.y, self.x, center.y, rect.top, rect.bottom)
        };
        let limit = if major > 0 {
            i64::from(end) - i64::from(origin) - 1
        } else {
            i64::from(origin) - i64::from(first)
        } as u64;
        let at = |step: u64| -> Option<Point> {
            let divisor = major.unsigned_abs();
            // Both factors fit in u32. Their product plus the rounding term
            // still fits u64, even for the full range of signed coordinates.
            let across = (step * minor.unsigned_abs() + divisor / 2) / divisor;
            let main = step as i64 * major.signum();
            let side = across as i64 * minor.signum();
            let (x, y) = if x_major { (main, side) } else { (side, main) };
            Some(Point::new(
                i32::try_from(i64::from(center.x) + x).ok()?,
                i32::try_from(i64::from(center.y) + y).ok()?,
            ))
        };

        // Moving along the ray increases distance from the center. Find its
        // last in-ellipse pixel before rasterizing the radius.
        let (mut first, mut end) = (0, limit + 1);
        let mut last = center;
        while first + 1 < end {
            let middle = (first + end) / 2;
            if let Some(point) = at(middle).filter(|&point| in_ellipse(rect, point)) {
                last = point;
                first = middle;
            } else {
                end = middle;
            }
        }
        last
    }
}
