//! Built-in marker strike for the DCPU device, in top-down row order.
use crate::{Gpi, GpiError, GpiResult, Point, Rect};

pub(crate) const DEFAULT_MARKER_SIZE: i32 = 7;

const SYMBOLS: [[u8; 7]; 10] = [
    [0x82, 0x44, 0x28, 0x10, 0x28, 0x44, 0x82], // cross
    [0x10, 0x10, 0x10, 0xfe, 0x10, 0x10, 0x10], // plus
    [0x10, 0x28, 0x44, 0x82, 0x44, 0x28, 0x10], // diamond
    [0xfe, 0x82, 0x82, 0x82, 0x82, 0x82, 0xfe], // square
    [0x92, 0x54, 0x38, 0x10, 0x38, 0x54, 0x92], // six-point star
    [0x92, 0x54, 0x38, 0xfe, 0x38, 0x54, 0x92], // eight-point star
    [0x10, 0x38, 0x7c, 0xfe, 0x7c, 0x38, 0x10], // solid diamond
    [0xfe; 7],                                  // solid square
    [0x00, 0x00, 0x00, 0x10, 0x00, 0x00, 0x00], // dot
    [0x00, 0x38, 0x44, 0x44, 0x44, 0x38, 0x00], // small circle
];

const EGA_MARKER_SIZE: i32 = 9;

/// Half-open device limits of a bitmap cell on a separable marker axis.
fn marker_cell(axis: i128, center: i32, index: u16, count: u16, low: i32, high: i32) -> (i32, i32) {
    let count = i128::from(count);
    let length = axis.abs();
    let limit = |index: i128| {
        let numerator = length * (index * 2 - count);
        -(-numerator).div_euclid(count << 17)
    };
    let start = limit(i128::from(index));
    let end = limit(i128::from(index) + 1);
    let (start, end) = if axis > 0 { (start, end) } else { (1 - end, 1 - start) };
    let clip = |offset: i128| (i128::from(center) + offset).clamp(i128::from(low), i128::from(high)) as i32;
    (clip(start), clip(end))
}

#[cfg(test)]
#[test]
fn marker_cell_limits_match_fractional_and_reflected_sampling() {
    let clip = -19..33;
    for axis in [1i128, 65536, 7 * 65536, 9 * 65536 + 32768, 61 * 65536] {
        for direction in [-1, 1] {
            for count in [1u16, 7, 9, 23] {
                for index in 0..count {
                    let (left, right) = marker_cell(axis * direction, 5, index, count, clip.start, clip.end);
                    for x in clip.clone() {
                        let u = (i128::from(x - 5) * direction << 17) + axis;
                        let hit = (0..2 * axis).contains(&u) && u * i128::from(count) / (2 * axis) == i128::from(index);
                        assert_eq!((left..right).contains(&x), hit);
                    }
                }
            }
        }
    }
}

// OS/2 4.99 memory DC strikes measured from top to bottom, with the left pel at bit 8.
const EGA_SYMBOLS: [[u16; EGA_MARKER_SIZE as usize]; 10] = [
    [0x101, 0x082, 0x044, 0x028, 0x010, 0x028, 0x044, 0x082, 0x101],
    [0x010, 0x010, 0x010, 0x010, 0x1ff, 0x010, 0x010, 0x010, 0x010],
    [0x010, 0x028, 0x044, 0x082, 0x101, 0x082, 0x044, 0x028, 0x010],
    [0x1ff, 0x101, 0x101, 0x101, 0x101, 0x101, 0x101, 0x101, 0x1ff],
    [0x010, 0x038, 0x1ff, 0x0fe, 0x07c, 0x0fe, 0x1ff, 0x038, 0x010],
    [0x010, 0x0d6, 0x0fe, 0x07c, 0x1ff, 0x07c, 0x0fe, 0x0d6, 0x010],
    [0x010, 0x038, 0x07c, 0x0fe, 0x1ff, 0x0fe, 0x07c, 0x038, 0x010],
    [0x1ff; 9],
    [0, 0, 0, 0x038, 0x038, 0x038, 0, 0, 0],
    [0, 0, 0x038, 0x06c, 0x044, 0x06c, 0x038, 0, 0],
];

/// OS/2 1.1 MARKERBUNDLE passed to GREENTRY7 for PRIM_MARKER.
#[repr(C)]
#[derive(Default)]
pub struct MarkerBundle {
    pub color: i32,
    pub back_color: i32,
    pub mix: u16,
    pub back_mix: u16,
    pub set: u16,
    pub symbol: u16,
    pub cell: Point,
}

pub const SET_MASK: u32 = 0x10;
pub const SYMBOL_MASK: u32 = 0x20;
pub const BOX_MASK: u32 = 0x40;

impl crate::DeviceContext<'_> {
    fn uses_ega_markers(&self) -> bool {
        self.memory_extent.is_some() && !self.metafile_device
    }

    pub(crate) fn default_marker_box(&self) -> (i32, i32) {
        let size = if self.uses_ega_markers() {
            EGA_MARKER_SIZE
        } else {
            DEFAULT_MARKER_SIZE
        } << 16;
        (size, size)
    }
}

impl Gpi<'_> {
    pub fn set_marker(&mut self, symbol: u8) -> GpiResult<()> {
        self.apply_marker(symbol, self.attr_mode() == crate::AM_PRESERVE)
    }

    pub(super) fn apply_marker(&mut self, symbol: u8, preserve: bool) -> GpiResult<()> {
        if preserve {
            self.push_attribute(crate::SavedAttribute::MarkerSymbol(self.state.marker_symbol))?;
        }
        self.state.marker_symbol = symbol;
        Ok(())
    }

    pub fn query_marker(&self) -> u8 {
        self.state.marker_symbol
    }

    /// Width and height in 16.16 world units.
    pub fn set_marker_box(&mut self, width: i32, height: i32) -> GpiResult<()> {
        let size = Point::new(width, height);
        self.validate_marker_box(size)?;
        self.apply_marker_box(size, self.attr_mode() == crate::AM_PRESERVE)
    }

    pub(super) fn validate_marker_box(&self, size: Point) -> GpiResult<()> {
        if !self.surface.uses_ega_markers() && (size.x <= 0 || size.y <= 0) {
            return Err(GpiError::INVALID_PARAMETER);
        }
        Ok(())
    }

    pub(super) fn apply_marker_box(&mut self, size: Point, preserve: bool) -> GpiResult<()> {
        if preserve {
            let (width, height) = self.marker_box();
            self.push_attribute(crate::SavedAttribute::MarkerBox(Point::new(width, height)))?;
        }
        self.state.marker_box = (size.x, size.y);
        Ok(())
    }

    pub fn marker_box(&self) -> (i32, i32) {
        self.state.marker_box
    }

    // Transform a displacement without translations, retaining sub-pel dimensions.
    fn marker_axis(&self, mut x: i128, mut y: i128) -> GpiResult<(i128, i128)> {
        for m in [self.state.model, self.state.view, self.state.default_view] {
            let axis = |c: usize| (x * i128::from(m.0[c]) + y * i128::from(m.0[c + 3])) >> 16;
            (x, y) = (axis(0), axis(1));
        }
        let v = self.state.viewport;
        let scale = |d: i128, a: i32, b: i32, n: i32| {
            let value = d * (i128::from(b) - i128::from(a)) / i128::from(n);
            if value.abs() > (i128::from(i32::MAX) << 16) {
                return Err(GpiError::INVALID_PARAMETER);
            }
            Ok(value)
        };
        Ok((
            scale(x, v.left, v.right, self.page_size.x)?,
            scale(y, v.bottom, v.top, self.page_size.y)?,
        ))
    }

    pub fn marker(&mut self, point: Point) -> GpiResult<()> {
        let symbol = self.query_marker();
        let builtin = self.marker_set() == 0;
        if self.clip().is_empty()
            || (builtin && symbol == 64 && self.back_mix() == crate::MixMode::Leave)
        {
            return self.set_position(point);
        }
        if builtin && self.surface.uses_ega_markers() {
            return self.ega_marker(point, symbol);
        }
        let (w, h) = self.marker_box();
        if w == 0 || h == 0 {
            return self.set_position(point);
        }
        let glyph = if builtin {
            let rows = if symbol == 64 {
                &[0; 7]
            } else {
                SYMBOLS
                    .get(usize::from(symbol.max(1)) - 1)
                    .ok_or(GpiError::INVALID_PARAMETER)?
            };
            crate::font::Glyph::marker_strike(rows)
        } else {
            let (font, glyph) = self.font_set_glyph(self.marker_set(), symbol)?;
            if font.is_outline() {
                self.draw_outline_marker(point, Point::new(w, h), font, &glyph)?;
                return self.set_position(point);
            }
            glyph
        };
        let (cols, rows) = (glyph.width, glyph.height);
        let center = self.to_device(point)?;
        let (ax, ay) = self.marker_axis(i128::from(w), 0)?;
        let (bx, by) = self.marker_axis(0, i128::from(h))?;
        let det = ax * by - ay * bx;
        if det != 0 && cols != 0 && rows != 0 {
            let clip = self.clip();
            let bounds = |c: i32, a: i128, b: i128, lo: i32, hi: i32| {
                let radius = ((a.abs() + b.abs() + 131071) >> 17) as i64;
                (i64::from(c) - radius).max(i64::from(lo))
                    ..(i64::from(c) + radius + 1).min(i64::from(hi))
            };
            let xs = bounds(center.x, ax, bx, clip.left, clip.right);
            let ys = bounds(center.y, ay, by, clip.bottom, clip.top);
            let (ink, background) = self.paint_colors()?;
            let colors = [(background, self.back_mix()), (ink, self.mix())];
            let extent = Rect::new(xs.start as i32, ys.start as i32, xs.end as i32, ys.end as i32);
            if ax != 0 && by != 0 && ay == 0 && bx == 0 {
                if let Some(extent) = extent.intersection(self.drawable_bounds()) {
                    let mut rectangles = [alloc::vec::Vec::new(), alloc::vec::Vec::new()];
                    let columns: alloc::vec::Vec<_> = (0..cols).map(|col| {
                        marker_cell(ax, center.x, col, cols, extent.left, extent.right)
                    }).collect();
                    for row in 0..rows {
                        let (bottom, top) = marker_cell(by, center.y, rows - 1 - row, rows, extent.bottom, extent.top);
                        if bottom == top { continue; }
                        for (col, &(left, right)) in columns.iter().enumerate() {
                            let kind = usize::from(glyph.pixel(col as u16, row));
                            if left < right && colors[kind].1 != crate::MixMode::Leave {
                                rectangles[kind].push(Rect::new(left, bottom, right, top));
                            }
                        }
                    }
                    self.paint_bitmap_rectangles(extent, colors, &rectangles);
                }
                return self.set_position(point);
            }
            let sign = det.signum();
            let distance = det.abs();
            let range = 2 * distance;
            self.paint_bitmap_coverage(extent, colors, |p| {
                let dx = (i128::from(p.x) - i128::from(center.x)) << 17;
                let dy = (i128::from(p.y) - i128::from(center.y)) << 17;
                let u = (dx * by - dy * bx) * sign + distance;
                let v = (ax * dy - ay * dx) * sign + distance;
                if !(0..range).contains(&u) || !(0..range).contains(&v) {
                    return None;
                }
                let col = (u * i128::from(cols) / range) as u16;
                let row = rows - 1 - (v * i128::from(rows) / range) as u16;
                Some(glyph.pixel(col, row))
            });
        }
        self.set_position(point)
    }

    fn ega_marker(&mut self, point: Point, symbol: u8) -> GpiResult<()> {
        let rows = if symbol == 64 {
            &[0; EGA_MARKER_SIZE as usize]
        } else {
            EGA_SYMBOLS.get(usize::from(symbol.max(1)) - 1).ok_or(GpiError::INVALID_PARAMETER)?
        };
        let center = self.to_device(point)?;
        let size = i64::from(EGA_MARKER_SIZE);
        let left = i64::from(center.x) - size / 2;
        let bottom = i64::from(center.y) - size / 2;
        let clip = self.clip();
        let xs = left.max(i64::from(clip.left))..(left + size).min(i64::from(clip.right));
        let ys = bottom.max(i64::from(clip.bottom))..(bottom + size).min(i64::from(clip.top));
        let (ink, background) = self.paint_colors()?;
        let colors = [(background, self.back_mix()), (ink, self.mix())];
        let extent = Rect::new(xs.start as i32, ys.start as i32, xs.end as i32, ys.end as i32);
        self.paint_bitmap_coverage(extent, colors, |p| {
            let row = rows[(bottom + size - 1 - i64::from(p.y)) as usize];
            Some(row & (1 << (left + size - 1 - i64::from(p.x))) != 0)
        });
        self.set_position(point)
    }

    pub fn poly_marker(&mut self, points: &[Point]) -> GpiResult<()> {
        for &p in points {
            self.marker(p)?;
        }
        Ok(())
    }
}
