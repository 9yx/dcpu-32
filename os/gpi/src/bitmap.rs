//! GpiBitBlt works in device coordinates regardless of the modelling transform.
use crate::{point_bounds, transform::Space, DeviceContext, Gpi, GpiError, GpiResult, MixMode, Point, Rect, Rgb};
use crate::device::DriverKind;
use dcpu32_gdi::{ColorRef, Rop3};

pub mod system;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Compression {
    Or,
    And,
    Ignore,
}

pub(super) fn pel_index(bounds: Rect, point: Point) -> Option<usize> {
    if !bounds.contains(point) { return None; }
    let width = usize::try_from(i64::from(bounds.right) - i64::from(bounds.left)).ok()?;
    let row = usize::try_from(i64::from(bounds.top) - 1 - i64::from(point.y)).ok()?;
    let column = usize::try_from(i64::from(point.x) - i64::from(bounds.left)).ok()?;
    row.checked_mul(width)?.checked_add(column)
}

enum ImagePels<'a> {
    Surface(&'a DeviceContext<'a>),
    Copy(&'a [u8]),
}

struct Image<'a> {
    pels: ImagePels<'a>,
    bounds: Rect,
    palette: &'a [Rgb],
    background: Rgb,
}

impl Image<'_> {
    fn sample(&self, x: i32, y: i32, target_mono: bool, ink: Rgb, paper: Rgb) -> GpiResult<u32> {
        let index = pel_index(self.bounds, Point::new(x, y)).ok_or(GpiError::INVALID_PARAMETER)?;
        let pel = usize::from(match self.pels {
            ImagePels::Surface(surface) => surface.read_pel(index)?,
            ImagePels::Copy(pixels) => pixels[index],
        });
        let color = self.palette.get(pel).copied().unwrap_or(self.palette[0]);
        let color = match (self.palette.len() <= 2, target_mono) {
            (true, false) => {
                if pel == 1 {
                    ink
                } else {
                    paper
                }
            }
            (false, true) => {
                if color == self.background {
                    paper
                } else {
                    ink
                }
            }
            _ => color,
        };
        Ok(color.to_u32())
    }
}

enum Source<'a> {
    Surface(Image<'a>),
    Bitmap(&'a Bitmap<'a>, BitmapStyle),
}

#[derive(Clone, Copy, Default)]
struct BitmapStyle {
    colors: Option<(i32, i32)>,
    halftone: bool,
}

impl Source<'_> {
    fn bounds(&self) -> Rect {
        match self {
            Self::Surface(image) => image.bounds,
            Self::Bitmap(bitmap, _) => Rect::new(0, 0, i32::from(bitmap.info.width), i32::from(bitmap.info.height)),
        }
    }

    fn colors(&self) -> Option<(i32, i32)> {
        match self {
            Self::Bitmap(bitmap, style) if bitmap.info.bits == 1 => style.colors,
            _ => None,
        }
    }

    fn sample(&self, x: i32, y: i32, mono: bool, ink: Rgb, paper: Rgb) -> GpiResult<u32> {
        match self {
            Self::Surface(image) => image.sample(x, y, mono, ink, paper),
            Self::Bitmap(bitmap, style) => {
                let row = &bitmap.bytes[y as usize * bitmap.stride..];
                let force_one = style.halftone && (x ^ y) & 1 != 0;
                let x = x as usize;
                let rgb = if bitmap.info.bits == 1 {
                    if force_one || bitmap.info.index(row, x) == 1 {
                        ink
                    } else {
                        paper
                    }
                } else if force_one {
                    if bitmap.info.bits == 24 { Rgb::WHITE } else { bitmap.palette[bitmap.info.colors() - 1] }
                } else {
                    bitmap.info.rgb(row, x, bitmap.palette)
                };
                Ok(rgb.to_u32())
            }
        }
    }
}

impl Gpi<'_> {
    /// Fill a half-open device rectangle with a logical colour, independent of the current mix and pattern.
    pub fn fill_device_rectangle(&mut self, rect: Rect, color: i32) -> GpiResult<()> {
        if rect.is_empty() {
            return Ok(());
        }
        let pel = self.surface.pel_for(self.resolve(color)?);
        if self.fill_indexed_rectangle(rect, pel) {
            return Ok(());
        }
        self.draw_window(|ps| {
            ps.draw_device_rectangle(&mut crate::coverage::Coverage::new(), rect, |surface, index, _| {
                surface.store_pel(index, pel);
            });
            Ok(())
        })
    }

    fn fill_indexed_rectangle(&mut self, rect: Rect, pel: u8) -> bool {
        #[cfg(feature = "pm-paint")]
        if self.surface.window.is_some() {
            return false;
        }
        if self.surface.selected_bitmap.is_some() || self.surface.printer.is_some()
            || self.picking.is_some() || self.direct_pick.is_some()
            || self.state.region.is_some() || self.state.clip_path.is_some()
            || self.state.device_limits.is_some()
        {
            return false;
        }
        if !self.display_enabled {
            return true;
        }
        let Some(bounds) = self.drawable_bounds().intersection(rect) else { return true; };
        let raster = self.surface.raster_bounds();
        let stride = self.surface.width as usize;
        let pixels = &mut self.surface.pixels;
        let mut coverage = crate::coverage::Coverage::new();
        let mut fill = |part: Rect| {
            let Some(part) = bounds.intersection(part) else { return; };
            coverage.visit_device_rectangle(part, |covered| {
                let start = (raster.top - covered.top) as usize * stride;
                let end = (raster.top - covered.bottom) as usize * stride;
                let left = (covered.left - raster.left) as usize;
                let right = (covered.right - raster.left) as usize;
                for row in pixels[start..end].chunks_exact_mut(stride) {
                    row[left..right].fill(pel);
                }
            });
        };
        #[cfg(feature = "pm-paint")]
        if let Some(damage) = self.paint_damage_clip.as_deref() {
            damage.rectangles().for_each(fill);
            return true;
        }
        fill(bounds);
        true
    }

    /// Complement the stored device pels inside a half-open device rectangle.
    pub fn invert_device_rectangle(&mut self, rect: Rect) {
        let _ = self.draw_window(|ps| {
            ps.draw_device_rectangle(&mut crate::coverage::Coverage::new(), rect, |surface, index, _| {
                surface.invert_pel(index);
            });
            Ok(())
        });
    }

    /// Paint disjoint sides of a half-open device rectangle and optionally its interior.
    pub fn draw_device_border(
        &mut self, rect: Rect, sides: Point, colors: Option<(i32, i32)>,
        mix: MixMode, fill: bool, patterned: bool,
    ) -> GpiResult<()> {
        if sides.x < 0 || sides.y < 0 {
            return Err(GpiError::INVALID_PARAMETER);
        }
        if rect.is_empty() || mix == MixMode::Leave {
            return Ok(());
        }
        let interior = Rect::new(
            rect.left.saturating_add(sides.x), rect.bottom.saturating_add(sides.y),
            rect.right.saturating_sub(sides.x), rect.top.saturating_sub(sides.y),
        );
        self.draw_window(|ps| {
            let invert = mix == MixMode::Invert;
            let pattern = (patterned && !invert).then(|| ps.fill_pattern()).transpose()?;
            let (ink, paper) = if invert {
                (Rgb::BLACK, Rgb::BLACK)
            } else if let Some((ink, paper)) = colors {
                (ps.resolve(ink)?, ps.resolve_background(paper)?)
            } else {
                ps.paint_colors()?
            };
            let mut coverage = crate::coverage::Coverage::new();
            let mut draw = |rect, ink, paper| {
                ps.draw_device_rectangle(&mut coverage, rect, |surface, index, point| {
                    if invert {
                        surface.invert_pel(index);
                    } else {
                        let source = match &pattern {
                            Some(pattern) => pattern.sample(point, ink).unwrap_or(paper),
                            None => ink,
                        };
                        surface.mix_pel(point, source, mix);
                    }
                });
            };
            if interior.is_empty() {
                draw(rect, ink, paper);
            } else {
                for side in [
                    Rect::new(rect.left, rect.bottom, rect.right, interior.bottom),
                    Rect::new(rect.left, interior.top, rect.right, rect.top),
                    Rect::new(rect.left, interior.bottom, interior.left, interior.top),
                    Rect::new(interior.right, interior.bottom, rect.right, interior.top),
                ] {
                    draw(side, ink, paper);
                }
                if fill {
                    draw(interior, paper, ink);
                }
            }
            Ok(())
        })
    }

    /// Apply a monochrome AND/XOR mask in device coordinates.
    pub fn draw_device_mask(
        &mut self, rect: Rect, mut masks: impl FnMut(Point) -> (bool, bool),
    ) -> GpiResult<()> {
        let black = self.surface.pel_for(Rgb::new(0, 0, 0));
        let white = self.surface.pel_for(Rgb::new(255, 255, 255));
        self.draw_window(|ps| {
            ps.draw_device_rectangle(&mut crate::coverage::Coverage::new(), rect, |surface, index, point| {
                match masks(point) {
                    (false, false) => surface.store_pel(index, black),
                    (false, true) => surface.store_pel(index, white),
                    (true, false) => {}
                    (true, true) => { surface.invert_pel(index); }
                }
            });
            Ok(())
        })
    }

    fn draw_device_rectangle(
        &mut self, coverage: &mut crate::coverage::Coverage, rect: Rect,
        mut draw: impl FnMut(&mut DeviceContext<'_>, usize, Point),
    ) {
        let Some(bounds) = self.drawable_bounds().intersection(rect) else { return; };
        coverage.visit_device_rectangle(bounds, |covered| {
            for y in covered.bottom..covered.top {
                for x in covered.left..covered.right {
                    let point = Point::new(x, y);
                    if !self.device_visible(point) { continue; }
                    if let Some(hit) = &mut self.picking {
                        *hit = true;
                    } else {
                        self.note_pick(point);
                        if self.display_enabled {
                            if let Some(index) = self.surface.index(point) {
                                draw(&mut self.surface, index, point);
                            }
                        }
                    }
                }
            }
        });
    }

    /// Transfer from another PS, or use None for a source-independent operation.
    pub fn bit_blt(
        &mut self,
        source: Option<&Gpi<'_>>,
        points: &[Point],
        rop: u8,
        compression: Compression,
    ) -> GpiResult<()> {
        let image = source.map(|ps| -> GpiResult<_> {
            ps.surface.refresh_window()?;
            Ok(Image {
                pels: ImagePels::Surface(&ps.surface),
                bounds: ps.surface.raster_bounds(),
                palette: ps.device_palette(),
                background: ps.resolve_background(ps.background())?,
            })
        }).transpose()?;
        self.blit(
            image.map(Source::Surface),
            points,
            Rop3::from_index(rop),
            compression,
            None,
        )
    }

    /// Transfer a bitmap to a world-coordinate rectangle. Only the two target
    /// corners pass through the PS transforms. The bitmap stays in device pels.
    pub fn wc_bit_blt(
        &mut self,
        bitmap: Option<&Bitmap<'_>>,
        points: &[Point; 4],
        rop: u8,
        compression: Compression,
    ) -> GpiResult<()> {
        if let Some(recorder) = self.record_graphics()? {
            return recorder.wc_bit_blt(bitmap, points, rop, compression);
        }
        let mut points = *points;
        let mut model_target = None;
        for (stage, mut matrix) in [self.state.model, self.state.view, self.state.default_view].into_iter().enumerate() {
            // Remove rotation while retaining the length of each transformed unit axis.
            let m = &mut matrix.0;
            for i in [0, 3] {
                let x = i64::from(m[i]);
                let y = i64::from(m[i + 1]);
                let length = ((x * x) as u64 + (y * y) as u64).isqrt();
                m[i] = 0;
                m[i + 1] = 0;
                m[if i == 0 { 0 } else { 4 }] =
                    i32::try_from(length).map_err(|_| GpiError::INVALID_PARAMETER)?;
            }
            for point in &mut points[..2] {
                *point = matrix.convert(*point)?;
            }
            if stage == 0 {
                model_target = Some(Rect::new(points[0].x, points[0].y, points[1].x, points[1].y));
            }
        }
        for point in &mut points[..2] {
            *point = self.viewport_convert(*point, false)?;
        }
        self.blit(
            bitmap.map(|bitmap| Source::Bitmap(bitmap, BitmapStyle::default())),
            &points,
            Rop3::from_index(rop),
            compression,
            model_target,
        )
    }

    /// Copy a bitmap rectangle in device coordinates using PM bitmap drawing options.
    pub fn draw_device_bitmap(
        &mut self, bitmap: &Bitmap<'_>, source: Rect, destination: Rect,
        colors: Option<(i32, i32)>, invert: bool, halftone: bool,
    ) -> GpiResult<()> {
        let points = [
            Point::new(destination.left, destination.bottom), Point::new(destination.right, destination.top),
            Point::new(source.left, source.bottom), Point::new(source.right, source.top),
        ];
        let rop = if invert { 0x33 } else { 0xcc };
        self.blit(Some(Source::Bitmap(bitmap, BitmapStyle { colors, halftone })), &points,
            Rop3::from_index(rop), Compression::Ignore, None)
    }

    /// Copy within the selected bitmap. The caller supplies one byte per
    /// surface pel to preserve the original source for overlapping transfers.
    pub fn bit_blt_within(
        &mut self,
        points: &[Point],
        rop: u8,
        compression: Compression,
        scratch: &mut [u8],
    ) -> GpiResult<()> {
        let rop = Rop3::from_index(rop);
        if !rop.uses_source() {
            return self.blit(None, points, rop, compression, None);
        }
        self.surface.refresh_window()?;
        let bounds = self.surface.raster_bounds();
        let count = ((bounds.right - bounds.left) as usize).checked_mul((bounds.top - bounds.bottom) as usize)
            .ok_or(GpiError::INVALID_PARAMETER)?;
        let copy = scratch.get_mut(..count).ok_or(GpiError::INVALID_PARAMETER)?;
        let local = self.pixels();
        if local.len() == count {
            copy.copy_from_slice(local);
        } else {
            for (index, pel) in copy.iter_mut().enumerate() {
                *pel = self.surface.read_pel(index)?;
            }
        }
        // Self-blitting borrows the destination mutably; snapshot the source palette too.
        let mut palette = [Rgb::BLACK; 256];
        let palette = &mut palette[..self.device_palette().len()];
        palette.copy_from_slice(self.device_palette());
        let image = Image {
            pels: ImagePels::Copy(copy),
            bounds,
            palette,
            background: self.resolve_background(self.background())?,
        };
        self.blit(Some(Source::Surface(image)), points, rop, compression, None)
    }

    pub(super) fn model_bounds_of_device_pels(&self, device: Rect) -> GpiResult<Rect> {
        let mut corners = [
            Point::new(device.left, device.bottom),
            Point::new(device.left, device.top),
            Point::new(device.right, device.bottom),
            Point::new(device.right, device.top),
        ];
        for p in &mut corners {
            *p = self.convert_point(Space::Device, Space::Model, *p)?;
        }
        Ok(point_bounds(&corners))
    }

    fn include_blt_bounds(&mut self, device: Rect, model: Option<Rect>, rop: Rop3) -> GpiResult<()> {
        if !self.measure_boundaries()
            || device.is_empty()
            || model.is_some() && rop.index() == 0xaa
        {
            return Ok(());
        }
        self.include_user_device_bounds(Rect::new(device.left, device.bottom, device.right - 1, device.top - 1))?;
        if !self.boundary_enabled { return Ok(()); }
        let target = model.unwrap_or(device);
        if target.is_empty() {
            return Ok(());
        }
        // The transfer rectangles are half-open in their respective spaces.
        let pels = Rect::new(target.left, target.bottom, target.right - 1, target.top - 1);
        let bounds = if model.is_some() { pels } else { self.model_bounds_of_device_pels(pels)? };
        self.boundary = self.boundary.enclosing(bounds);
        Ok(())
    }

    fn blit(
        &mut self,
        image: Option<Source<'_>>,
        points: &[Point],
        rop: Rop3,
        mode: Compression,
        model_target: Option<Rect>,
    ) -> GpiResult<()> {
        self.draw_window(|ps| ps.blit_inner(image, points, rop, mode, model_target))
    }

    fn blit_inner(
        &mut self,
        image: Option<Source<'_>>,
        points: &[Point],
        rop: Rop3,
        mode: Compression,
        model_target: Option<Rect>,
    ) -> GpiResult<()> {
        if !(2..=4).contains(&points.len()) {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let dest = Rect::new(points[0].x, points[0].y, points[1].x, points[1].y);
        let width = dest
            .right
            .checked_sub(dest.left)
            .ok_or(GpiError::INVALID_PARAMETER)?;
        let height = dest
            .top
            .checked_sub(dest.bottom)
            .ok_or(GpiError::INVALID_PARAMETER)?;
        if width < 0 || height < 0 {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let source = if rop.uses_source() {
            let image = image.ok_or(GpiError::INVALID_PARAMETER)?;
            let start = *points.get(2).ok_or(GpiError::INVALID_PARAMETER)?;
            let (sw, sh) = points
                .get(3)
                .map_or((i64::from(width), i64::from(height)), |end| {
                    (
                        i64::from(end.x) - i64::from(start.x),
                        i64::from(end.y) - i64::from(start.y),
                    )
                });
            if sw < 0 || sh < 0 {
                return Err(GpiError::INVALID_PARAMETER);
            }
            if sw == 0 || sh == 0 {
                return Ok(());
            }
            Some((image, start, sw, sh))
        } else {
            None
        };
        let Some(bounds) = self.drawable_bounds().intersection(dest) else {
            return self.include_blt_bounds(dest, model_target, rop);
        };
        let pattern = if rop.uses_pattern() {
            Some(self.fill_pattern()?)
        } else {
            None
        };
        let (foreground, background) = match source.as_ref().and_then(|(image, ..)| image.colors()) {
            Some((ink, paper)) => (self.resolve(ink)?, self.resolve_background(paper)?),
            None => self.paint_colors()?,
        };
        self.include_blt_bounds(dest, model_target, rop)?;
        let visible_pel = |rect: Rect| {
            (rect.bottom..rect.top).any(|y| {
                (rect.left..rect.right).any(|x| self.device_visible(Point::new(x, y)))
            })
        };
        if let Some(hit) = self.picking {
            self.picking = Some(hit || visible_pel(bounds));
            return Ok(());
        }
        if self.direct_pick.as_ref().and_then(|pick| bounds.intersection(pick.aperture)).is_some_and(visible_pel) {
            self.record_pick();
        }
        if !self.display_enabled {
            return Ok(());
        }
        let target_mono = self.device_palette().len() <= 2;
        let span = |index: i32, origin: i32, src: i64, dst: i32, lo: i32, hi: i32| {
            let map = |i: i32| i64::from(origin) + i64::from(i) * src / i64::from(dst);
            let first = map(index);
            let last = if mode == Compression::Ignore { first + 1 } else { map(index + 1).max(first + 1) };
            let (lo, hi) = (i64::from(lo), i64::from(hi));
            (first.clamp(lo, hi) as i32..last.clamp(lo, hi) as i32, first >= lo && last <= hi)
        };
        let sample = |image: &Source<'_>, rows, cols: core::ops::Range<i32>, whole: bool| -> GpiResult<Rgb> {
            // Samples outside the source count as zero, including in AND/OR compression.
            let mut rgb = if mode == Compression::And && whole { 0xffffff } else { 0 };
            for row in rows {
                for col in cols.clone() {
                    let pel = image.sample(col, row, target_mono, foreground, background)?;
                    if mode == Compression::And { rgb &= pel; } else { rgb |= pel; }
                }
            }
            Ok(Rgb::from_u32(rgb))
        };
        let mut coverage = crate::coverage::Coverage::new();
        let mut columns = alloc::vec::Vec::new();
        let mut rows = alloc::vec::Vec::new();
        const TILE_WIDTH: i32 = 4096;
        // A wide surface uses single-row tiles to preserve write order on a source read error.
        let rows_per_band = if bounds.width() > TILE_WIDTH { 1 } else { (16_384 / bounds.width()).min(32) };
        for bottom in (bounds.bottom..bounds.top).step_by(rows_per_band as usize) {
            let top = bottom.saturating_add(rows_per_band).min(bounds.top);
            if let Some((image, start, _, sh)) = &source {
                let raster = image.bounds();
                rows.clear();
                rows.extend((bottom..top).map(|y| span(y - dest.bottom, start.y, *sh, height, raster.bottom, raster.top)));
            }
            for left in (bounds.left..bounds.right).step_by(TILE_WIDTH as usize) {
                let right = left.saturating_add(TILE_WIDTH).min(bounds.right);
                let width = (right - left) as u16;
                let height = (top - bottom) as u16;
                let size = [width, height];
                let mut error = None;
                let image = if let Some((image, start, sw, _)) = &source {
                    let raster = image.bounds();
                    columns.clear();
                    columns.extend((left..right).map(|x| {
                        span(x - dest.left, start.x, *sw, dest.width(), raster.left, raster.right)
                    }));
                    let points = (bottom..top).flat_map(|y| (left..right).map(move |x| Point::new(x, y)));
                    coverage.render_rgb_image(size, points.map(|p| {
                        if error.is_some() || !self.device_visible(p) { return None; }
                        let (ys, whole_y) = &rows[(p.y - bottom) as usize];
                        let (xs, whole_x) = &columns[(p.x - left) as usize];
                        match sample(image, ys.clone(), xs.clone(), *whole_x && *whole_y) {
                            Ok(color) => Some(color),
                            Err(failure) => {
                                error = Some(failure);
                                None
                            }
                        }
                    }))
                } else {
                    coverage.render_rectangles(core::iter::once(vello_cpu::kurbo::Rect::new(
                        0.0, 0.0, f64::from(width), f64::from(height),
                    )), [0, 0], size)
                };
                for (dy, row) in image.data().chunks_exact(usize::from(width)).enumerate() {
                    for (dx, pixel) in row.iter().enumerate() {
                        if pixel.a == 0 { continue; }
                        let p = Point::new(left + dx as i32, bottom + dy as i32);
                        if source.is_none() && !self.device_visible(p) { continue; }
                        let index = self.surface.index(p).ok_or(GpiError::INVALID_SURFACE)?;
                        // Dynamic replay XORs a mask independent of the current raster.
                        let dst = if self.dynamic_mix {
                            ColorRef::BLACK
                        } else {
                            ColorRef::from_raw(self.surface.color_at(index).to_u32())
                        };
                        let result = rop.apply(
                            ColorRef::from_raw(
                                pattern.as_ref().and_then(|pat| pat.sample(p, foreground)).unwrap_or(background).to_u32(),
                            ),
                            ColorRef::from_raw(Rgb::new(pixel.r, pixel.g, pixel.b).to_u32()),
                            dst,
                        );
                        let color = Rgb::from_u32(result.raw());
                        if self.dynamic_mix {
                            self.surface.mix_pel(p, color, MixMode::Xor);
                        } else {
                            self.surface.store_pel(index, self.surface.pel_for(color));
                        }
                    }
                }
                if let Some(error) = error { return Err(error); }
            }
        }
        Ok(())
    }
}

/// OS/2 1.x BITMAPINFOHEADER. Table entries following the twelve-byte
/// header are blue, green, red triples. All scan lines start on a DWORD.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BitmapInfo {
    pub width: u16,
    pub height: u16,
    pub bits: u16,
}

/// Borrowed raster and BGR palette from a single OS/2 1.x BM resource.
pub struct BitmapResource<'a> {
    pub info: BitmapInfo,
    pub colors: &'a [[u8; 3]],
    pub pixels: &'a [u8],
}

impl<'a> BitmapResource<'a> {
    pub fn from_module(module: &'a [u8], id: u16) -> GpiResult<Option<Self>> {
        dcpu32_ne_resources::os2::resource(module, 2, id).map_err(|_| GpiError::INVALID_PARAMETER)?
            .map(Self::parse).transpose()
    }

    pub fn parse(bytes: &'a [u8]) -> GpiResult<Self> {
        let invalid = GpiError::INVALID_PARAMETER;
        let header = bytes.get(..14).filter(|header| header.starts_with(b"BM")).ok_or(invalid)?;
        let size = u32::from_le_bytes(header[2..6].try_into().unwrap()) as usize;
        let offset = u32::from_le_bytes(header[10..14].try_into().unwrap()) as usize;
        let (metadata, pixels) = bytes.get(14..size).and_then(|body| {
            body.split_at_checked(offset.checked_sub(14)?)
        }).ok_or(invalid)?;
        let (info, length) = if metadata.starts_with(&12u32.to_le_bytes()) {
            (BitmapInfo::parse(metadata)?, 12)
        } else {
            // Early OS/2 resource compilers omitted cbFix.
            let fields = metadata.get(..8).ok_or(invalid)?;
            let mut modern = [0; 12];
            modern[..4].copy_from_slice(&12u32.to_le_bytes());
            modern[4..].copy_from_slice(fields);
            (BitmapInfo::parse(&modern)?, 8)
        };
        let palette = metadata.get(length..length + info.colors() * 3).ok_or(invalid)?;
        let pixels = pixels.get(..info.byte_len()?).ok_or(invalid)?;
        Ok(Self { info, colors: palette.as_chunks::<3>().0, pixels })
    }
}

/// Caller-owned buffers and output slot for the native bitmap resource loader.
pub struct LoadBitmap<'call, 'storage> {
    pub storage: Option<(&'storage mut [u8], &'storage mut [Rgb])>,
    pub slot: &'call mut Option<Bitmap<'storage>>,
}

impl LoadBitmap<'_, '_> {
    pub fn initialize(&mut self, ps: &Gpi<'_>, resource: BitmapResource<'_>, width: u16, height: u16) -> GpiResult<()> {
        self.initialize_for_driver(ps.surface.driver_kind(), resource, width, height)
    }

    fn initialize_for_driver(
        &mut self, driver: DriverKind, resource: BitmapResource<'_>, width: u16, height: u16,
    ) -> GpiResult<()> {
        if self.slot.is_some() {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let source = resource.info;
        let format = BitmapInfo {
            width: if width == 0 { source.width } else { width },
            height: if height == 0 { source.height } else { height },
            bits: source.bits,
        };
        let (source_stride, stride) = (source.stride()?, format.stride()?);
        let source_pixels = resource.pixels.get(..source.byte_len()?).ok_or(GpiError::INVALID_PARAMETER)?;
        let source_colors = resource.colors.get(..source.colors()).ok_or(GpiError::INVALID_PARAMETER)?;
        let size = format.byte_len()?;
        let (pixels, palette) = self.storage.as_ref().ok_or(GpiError::INVALID_PARAMETER)?;
        if pixels.len() < size || palette.len() < source_colors.len() {
            return Err(GpiError::CAPACITY);
        }

        let (pixels, palette) = self.storage.take().unwrap();
        let pixels = &mut pixels[..size];
        let palette = &mut palette[..source_colors.len()];
        for (color, &[blue, green, red]) in palette.iter_mut().zip(source_colors) {
            *color = Rgb::new(red, green, blue);
        }
        if source == format {
            pixels.copy_from_slice(source_pixels);
        } else {
            pixels.fill(0);
            for (y, row) in pixels.chunks_exact_mut(stride).enumerate() {
                let source_y = y * usize::from(source.height) / usize::from(format.height);
                let source_row = &source_pixels[source_y * source_stride..][..source_stride];
                for x in 0..usize::from(format.width) {
                    let source_x = x * usize::from(source.width) / usize::from(format.width);
                    if format.bits == 24 {
                        row[x * 3..][..3].copy_from_slice(&source_row[source_x * 3..][..3]);
                    } else {
                        format.set_index(row, x, source.index(source_row, source_x));
                    }
                }
            }
        }
        *self.slot = Some(Bitmap::from_initialized(format, palette, pixels, driver)?);
        Ok(())
    }
}

impl BitmapInfo {
    pub fn parse(bytes: &[u8]) -> GpiResult<Self> {
        let h = bytes.get(..12).ok_or(GpiError::INVALID_PARAMETER)?;
        let word = |i: usize| u16::from_le_bytes([h[i], h[i + 1]]);
        if h[..4] != 12u32.to_le_bytes() || word(8) != 1 || !matches!(word(10), 1 | 4 | 8 | 24) {
            return Err(GpiError::INVALID_PARAMETER);
        }
        Ok(Self {
            width: word(4),
            height: word(6),
            bits: word(10),
        })
    }

    fn stride(self) -> GpiResult<usize> {
        if !matches!(self.bits, 1 | 4 | 8 | 24) {
            return Err(GpiError::INVALID_PARAMETER);
        }
        Ok((usize::from(self.width) * usize::from(self.bits)).div_ceil(32) * 4)
    }

    pub(super) fn byte_len(self) -> GpiResult<usize> {
        if self.width == 0 || self.height == 0 {
            return Err(GpiError::INVALID_PARAMETER);
        }
        self.stride()?
            .checked_mul(usize::from(self.height))
            .ok_or(GpiError::INVALID_PARAMETER)
    }

    pub(super) fn colors(self) -> usize {
        if self.bits == 24 {
            0
        } else {
            1 << self.bits
        }
    }

    // Copy complete pels, preserving the destination's unused bits and row padding.
    fn copy_row(self, source: &[u8], dest: &mut [u8]) {
        let bits = usize::from(self.width) * usize::from(self.bits);
        let whole = bits / 8;
        dest[..whole].copy_from_slice(&source[..whole]);
        if bits % 8 != 0 {
            let mask = 255u8 << (8 - bits % 8);
            dest[whole] = (dest[whole] & !mask) | (source[whole] & mask);
        }
    }

    fn rgb(self, row: &[u8], x: usize, palette: &[Rgb]) -> Rgb {
        if self.bits == 24 {
            Rgb::new(row[x * 3 + 2], row[x * 3 + 1], row[x * 3])
        } else {
            palette[self.index(row, x) as usize]
        }
    }

    fn index(self, row: &[u8], x: usize) -> u8 {
        let bits = usize::from(self.bits);
        (row[x * bits / 8] >> (8 - bits - (x * bits) % 8)) & (255 >> (8 - bits))
    }

    fn set_index(self, row: &mut [u8], x: usize, index: u8) {
        let bits = usize::from(self.bits);
        let shift = 8 - bits - x * bits % 8;
        let mask = (255u8 >> (8 - bits)) << shift;
        let byte = &mut row[x * bits / 8];
        *byte = (*byte & !mask) | (index << shift);
    }
}

enum BitmapBytes<'a> {
    Borrowed(&'a [u8]),
    Writable(&'a mut [u8]),
}

impl core::ops::Deref for BitmapBytes<'_> {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match self {
            Self::Borrowed(bytes) => bytes,
            Self::Writable(bytes) => bytes,
        }
    }
}

/// Borrowed handle to a validated, bottom-up OS/2 bitmap.
pub struct Bitmap<'a> {
    dimension: core::cell::Cell<(i32, i32)>,
    pub(crate) driver: DriverKind,
    pub(crate) driver_info: core::cell::Cell<u32>,
    info: BitmapInfo,
    stride: usize,
    palette: &'a [Rgb],
    bytes: BitmapBytes<'a>,
}

/// Delete the bitmap and clear its handle. A PS that still uses the bitmap
/// holds a shared borrow, preventing deletion while it remains in use.
///
/// ```compile_fail
/// use dcpu32_gpi::{bitmap::{delete_bitmap, Bitmap}, Gpi};
/// fn delete_in_use<'a>(ps: &mut Gpi<'a>, handle: &'a mut Option<Bitmap<'a>>) {
///     ps.set_bitmap_id(1, handle.as_ref().unwrap()).unwrap();
///     delete_bitmap(handle).unwrap();
///     ps.query_bitmap_handle(1).unwrap();
/// }
/// ```
pub fn delete_bitmap(handle: &mut Option<Bitmap<'_>>) -> GpiResult<()> {
    crate::pmgre::gre_entry3_delete_bitmap(handle, 0, crate::pmgre::DELETE_BITMAP).map(|_| ())
}

impl<'a> Bitmap<'a> {
    pub fn info(&self) -> BitmapInfo {
        self.info
    }

    pub fn new(info: BitmapInfo, palette: &'a [Rgb], bytes: &'a [u8]) -> GpiResult<Self> {
        let stride = info.stride()?;
        let size = info.byte_len()?;
        if info.bits != 1 && palette.len() < info.colors() {
            return Err(GpiError::INVALID_PARAMETER);
        }
        Ok(Self {
            dimension: core::cell::Cell::new((0, 0)),
            driver: DriverKind::Raster,
            driver_info: core::cell::Cell::new(0),
            info,
            stride,
            palette,
            bytes: BitmapBytes::Borrowed(bytes.get(..size).ok_or(GpiError::INVALID_PARAMETER)?),
        })
    }

    pub(super) fn from_initialized(
        info: BitmapInfo, palette: &'a [Rgb], bytes: &'a mut [u8], driver: DriverKind,
    ) -> GpiResult<Self> {
        Ok(Self {
            dimension: core::cell::Cell::new((0, 0)),
            driver,
            driver_info: core::cell::Cell::new(0),
            info,
            stride: info.stride()?,
            palette,
            bytes: BitmapBytes::Writable(bytes),
        })
    }

    fn raster_offset(&self, index: usize) -> (usize, usize) {
        let width = usize::from(self.info.width);
        let y = usize::from(self.info.height) - 1 - index / width;
        (y * self.stride, index % width)
    }

    pub(super) fn write_pixel(&mut self, index: usize, color: Rgb) -> Rgb {
        let (row, x) = self.raster_offset(index);
        let BitmapBytes::Writable(bytes) = &mut self.bytes else { unreachable!() };
        if self.info.bits == 24 {
            let at = row + x * 3;
            bytes[at..at + 3].copy_from_slice(&[color.blue, color.green, color.red]);
            color
        } else {
            let index = dcpu32_pmgre::nearest_index(self.palette, color);
            self.info.set_index(&mut bytes[row..], x, index);
            self.palette[usize::from(index)]
        }
    }

    fn write_scan_data(
        &mut self, start: u16, info: BitmapInfo, palette: &[Rgb], data: &[u8], stride: usize,
        mut indexed: Option<(&mut [u8], &[Rgb])>,
    ) -> GpiResult<()> {
        if !matches!(self.bytes, BitmapBytes::Writable(_)) {
            return Err(GpiError::INVALID_HANDLE);
        }
        let same_format = info.bits == self.info.bits && &palette[..info.colors()] == self.palette;
        let width = usize::from(info.width);
        for (dy, row) in data.chunks_exact(stride).enumerate() {
            let scan = usize::from(start) + dy;
            if same_format {
                let BitmapBytes::Writable(dest) = &mut self.bytes else { unreachable!() };
                info.copy_row(row, &mut dest[scan * self.stride..]);
                if indexed.is_none() {
                    continue;
                }
            }
            let device_row = (usize::from(self.info.height) - 1 - scan) * width;
            for x in 0..width {
                let rgb = info.rgb(row, x, palette);
                let stored = if same_format { rgb } else { self.write_pixel(device_row + x, rgb) };
                if let Some((pixels, colors)) = &mut indexed {
                    pixels[device_row + x] = dcpu32_pmgre::nearest_index(colors, stored);
                }
            }
        }
        Ok(())
    }

    pub(super) fn invert_pixel(&mut self, index: usize) -> Rgb {
        let (row, x) = self.raster_offset(index);
        let BitmapBytes::Writable(bytes) = &mut self.bytes else { unreachable!() };
        let row = &mut bytes[row..row + self.stride];
        if self.info.bits == 24 {
            for channel in &mut row[x * 3..x * 3 + 3] {
                *channel = !*channel;
            }
        } else {
            let bits = usize::from(self.info.bits);
            let shift = 8 - bits - x * bits % 8;
            row[x * bits / 8] ^= (255u8 >> (8 - bits)) << shift;
        }
        self.info.rgb(row, x, self.palette)
    }

    /// Optional physical dimensions in tenths of a millimetre.
    #[inline]
    pub fn set_dimension(&self, width: i32, height: i32) {
        self.dimension.set((width, height));
    }

    #[inline]
    pub fn dimension(&self) -> (i32, i32) {
        self.dimension.get()
    }

    #[inline]
    pub fn parameters(&self) -> BitmapInfo {
        self.info
    }

    /// Packed, bottom-up, DWORD-aligned scan lines of a monochrome bitmap.
    pub fn monochrome_rows(&self) -> Option<(&[u8], usize)> {
        (self.info.bits == 1).then(|| (self.raster().0, self.stride))
    }

    /// Store the bitmap header, physical dimensions, BGR palette and packed scan lines.
    pub fn write_clipboard_bitmap<'output>(&self, output: &'output mut [u8]) -> GpiResult<&'output [u8]> {
        const HEADER: usize = 20;
        let (pixels, palette) = self.raster();
        let palette_bytes = self.info.colors() * 3;
        let length = (HEADER + palette_bytes).checked_add(pixels.len()).ok_or(GpiError::CAPACITY)?;
        let output = output.get_mut(..length).ok_or(GpiError::CAPACITY)?;
        let (header, body) = output.split_at_mut(HEADER);
        header[..4].copy_from_slice(&12u32.to_le_bytes());
        for (field, value) in header[4..12].chunks_exact_mut(2)
            .zip([self.info.width, self.info.height, 1, self.info.bits])
        {
            field.copy_from_slice(&value.to_le_bytes());
        }
        let (width, height) = self.dimension();
        header[12..16].copy_from_slice(&width.to_le_bytes());
        header[16..20].copy_from_slice(&height.to_le_bytes());
        let (colors, bitmap) = body.split_at_mut(palette_bytes);
        for (index, color) in colors.chunks_exact_mut(3).enumerate() {
            let color_value = palette.get(index).copied().unwrap_or([Rgb::BLACK, Rgb::WHITE][index.min(1)]);
            color.copy_from_slice(&[color_value.blue, color_value.green, color_value.red]);
        }
        bitmap.copy_from_slice(pixels);
        Ok(output)
    }

    /// Restore the bitmap using storage and palette owned by the receiving application.
    pub fn from_clipboard_bitmap(packet: &'a mut [u8], palette: &'a mut [Rgb]) -> GpiResult<Self> {
        let info = BitmapInfo::parse(packet)?;
        let pixel_bytes = info.byte_len()?;
        let (header, data) = packet.split_at_mut_checked(20).ok_or(GpiError::INVALID_PARAMETER)?;
        let (colors, pixels) = data.split_at_mut_checked(info.colors() * 3).ok_or(GpiError::INVALID_PARAMETER)?;
        if pixels.len() != pixel_bytes { return Err(GpiError::INVALID_PARAMETER); }
        let palette = palette.get_mut(..info.colors()).ok_or(GpiError::CAPACITY)?;
        for (rgb, [blue, green, red]) in palette.iter_mut().zip(colors.as_chunks::<3>().0) {
            *rgb = Rgb::new(*red, *green, *blue);
        }
        let bitmap = Self::from_initialized(info, palette, pixels, DriverKind::Raster)?;
        bitmap.set_dimension(
            i32::from_le_bytes(header[12..16].try_into().unwrap()),
            i32::from_le_bytes(header[16..20].try_into().unwrap()),
        );
        Ok(bitmap)
    }

    /// Packed, bottom-up scan lines and their indexed-color palette.
    pub fn raster(&self) -> (&[u8], &[Rgb]) {
        (&self.bytes, self.palette)
    }

    pub(super) fn pattern_pel(&self, x: u16, y: u16, ink: Rgb) -> Option<Rgb> {
        let (x, y) = (usize::from(x), usize::from(y));
        let row = &self.bytes[y * self.stride..][..self.stride];
        if self.info.bits == 1 {
            (self.info.index(row, x) != 0).then_some(ink)
        } else {
            Some(self.info.rgb(row, x, self.palette))
        }
    }
}

impl<'a> Gpi<'a> {
    /// Exchange the application's handle (None releases) with the bitmap in the memory DC.
    pub fn set_bitmap(&mut self, handle: &mut Option<Bitmap<'a>>) -> GpiResult<()> {
        crate::pmgre::gre_entry4_set_bitmap(self, handle, 0, crate::pmgre::SET_BITMAP)
    }

    pub(super) fn exchange_bitmap(&mut self, handle: &mut Option<Bitmap<'a>>) -> GpiResult<()> {
        if self.surface.memory_extent.is_none() || self.surface.metafile_device {
            return Err(GpiError::INVALID_HANDLE);
        }
        let (width, height) = if let Some(bitmap) = handle {
            if !matches!(bitmap.bytes, BitmapBytes::Writable(_)) {
                return Err(GpiError::UNSUPPORTED);
            }
            let info = bitmap.info;
            DeviceContext::check_raster_origin(
                Rect::new(0, 0, i32::from(info.width), i32::from(info.height)),
                self.surface.dc_origin,
            )?;
            let count = usize::from(info.width) * usize::from(info.height);
            let pixels = self.surface.pixels.get_mut(..count).ok_or(GpiError::CAPACITY)?;
            for (index, pel) in pixels.iter_mut().enumerate() {
                let (row, x) = bitmap.raster_offset(index);
                let rgb = info.rgb(&bitmap.bytes[row..], x, bitmap.palette);
                *pel = dcpu32_pmgre::nearest_index(self.surface.colors, rgb);
            }
            (i32::from(info.width), i32::from(info.height))
        } else {
            (0, 0)
        };
        self.surface.width = width;
        self.surface.height = height;
        core::mem::swap(&mut self.surface.selected_bitmap, handle);
        Ok(())
    }
}

impl Gpi<'_> {
    /// Create a bitmap in caller-owned storage. Some supplies the CBM_INIT
    /// scan lines and RGB table for the requested format.
    pub fn create_bitmap<'a>(
        &self,
        format: BitmapInfo,
        initial: Option<(&[u8], &[Rgb])>,
        pixels: &'a mut [u8],
        palette: &'a mut [Rgb],
    ) -> GpiResult<Bitmap<'a>> {
        crate::pmgre::gre_entry7_create_bitmap(
            self, format, initial, pixels, palette, 0, crate::pmgre::CREATE_BITMAP,
        )
    }

    /// Draw top-down, MSB-first image rows starting at the current position.
    /// Image dimensions count device pels, independently of page units.
    pub fn image(&mut self, format: i32, width: i32, height: i32, data: &[u8]) -> GpiResult<()> {
        if format != 0 || !(1..=2040).contains(&width) || height <= 0 {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let stride = (width as usize).div_ceil(8);
        if stride.checked_mul(height as usize) != Some(data.len()) {
            return Err(GpiError::INVALID_PARAMETER);
        }
        self.image_rows(width, height, data.chunks_exact(stride))
    }

    pub(crate) fn image_rows<'b>(
        &mut self, width: i32, height: i32, rows: impl Iterator<Item = &'b [u8]>,
    ) -> GpiResult<()> {
        if let Some(recorder) = self.record_graphics()? {
            return recorder.image(width, height, rows);
        }
        let (ink, background) = self.paint_colors()?;
        let origin = self.to_device(self.position())?;
        if self.measure_boundaries() {
            let right = origin.x.checked_add(width - 1).ok_or(GpiError::INVALID_PARAMETER)?;
            let bottom = origin.y.checked_sub(height - 1).ok_or(GpiError::INVALID_PARAMETER)?;
            let footprint = Rect::new(origin.x, bottom, right, origin.y);
            self.include_user_device_bounds(footprint)?;
            if self.boundary_enabled {
                self.boundary = self.boundary.enclosing(self.model_bounds_of_device_pels(footprint)?);
            }
        }
        let left = i64::from(origin.x);
        let top = i64::from(origin.y);
        let clip = self.drawable_bounds();
        let xs =
            left.max(i64::from(clip.left))..(left + i64::from(width)).min(i64::from(clip.right));
        let first = (top + 1 - i64::from(clip.top)).clamp(0, i64::from(height)) as usize;
        let end = (top + 1 - i64::from(clip.bottom)).clamp(0, i64::from(height)) as usize;
        let colors = [(background, self.back_mix()), (ink, self.mix())];
        if xs.is_empty() || first == end || colors.iter().all(|&(_, mix)| mix == crate::MixMode::Leave) {
            return Ok(());
        }
        let mut rows = rows.take(end).skip(first);
        let mut band = [&[][..]; 32];
        let mut y = top - first as i64;
        let mut coverage = crate::coverage::Coverage::new();
        loop {
            let height = band.iter_mut().zip(&mut rows).map(|(slot, data)| *slot = data).count();
            if height == 0 { break; }
            for tile_left in xs.clone().step_by(128) {
                let width = (xs.end - tile_left).min(128) as u16;
                let offset = (tile_left - left) as usize;
                let pels = band[..height].iter().flat_map(|data| {
                    (offset..offset + usize::from(width)).map(move |col| {
                        Some(if data[col / 8] & (0x80 >> (col % 8)) != 0 { Rgb::WHITE } else { Rgb::BLACK })
                    })
                });
                let image = coverage.render_rgb_image([width, height as u16], pels);
                for (dy, row) in image.data().chunks_exact(usize::from(width)).enumerate() {
                    for (dx, pixel) in row.iter().enumerate() {
                        let (color, mix) = colors[usize::from(pixel.r != 0)];
                        self.plot_mix(Point::new((tile_left + dx as i64) as i32, (y - dy as i64) as i32), color, mix);
                    }
                }
            }
            y -= height as i64;
        }
        Ok(())
    }

    /// Return plane/depth pairs, reporting the closest palette format first.
    pub fn query_device_bitmap_formats(&self, out: &mut [i32]) -> GpiResult<()> {
        if out.len() % 2 != 0 {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let depths = self.query_device().bitmap_depths();
        out.fill(0);
        for (pair, depth) in out.chunks_exact_mut(2).zip(depths) {
            pair.copy_from_slice(&[1, depth]);
        }
        Ok(())
    }

    pub fn bitmap_parameters(&self, bits: u16) -> GpiResult<BitmapInfo> {
        let info = BitmapInfo {
            width: self
                .width()
                .try_into()
                .map_err(|_| GpiError::INVALID_SURFACE)?,
            height: self
                .height()
                .try_into()
                .map_err(|_| GpiError::INVALID_SURFACE)?,
            bits,
        };
        info.stride()?;
        Ok(info)
    }

    /// Convert scan lines into the selected device bitmap. Bitmap transfers
    /// operate directly on storage, independently of clipping and line mix.
    pub fn set_bitmap_bits(
        &mut self,
        start: u16,
        count: u16,
        info: BitmapInfo,
        palette: &[Rgb],
        bytes: &[u8],
    ) -> GpiResult<usize> {
        crate::pmgre::gre_entry8_set_bitmap_bits(self, 0, start, count, info, palette, bytes, 0, crate::pmgre::SET_BITMAP_BITS)
    }

    pub(super) fn write_bitmap_scans(
        &mut self,
        start: u16,
        count: u16,
        info: BitmapInfo,
        palette: &[Rgb],
        bytes: &[u8],
    ) -> GpiResult<usize> {
        self.write_bitmap_scans_to(None, start, count, info, palette, bytes)
    }

    /// Write to a detached bitmap, or to the current device when the bitmap is omitted.
    pub fn write_bitmap_scans_to(
        &mut self, bitmap: Option<&mut Bitmap<'_>>, start: u16, count: u16,
        info: BitmapInfo, palette: &[Rgb], bytes: &[u8],
    ) -> GpiResult<usize> {
        if bitmap.is_none() && (self.surface.hercules_display
            || (self.surface.memory_extent.is_some() && self.surface.selected_bitmap.is_none()))
        {
            return Err(GpiError::INVALID_HANDLE);
        }

        let (width, height) = bitmap.as_ref().map_or_else(
            || (self.width(), self.height()),
            |bitmap| (i32::from(bitmap.info.width), i32::from(bitmap.info.height)),
        );
        let stride = info.stride()?;
        if i32::from(info.width) != width
            || palette.len() < info.colors()
            || i32::from(start) > height
        {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let rows = usize::from(count).min((height - i32::from(start)) as usize);
        let len = rows
            .checked_mul(stride)
            .ok_or(GpiError::INVALID_PARAMETER)?;
        let data = bytes.get(..len).ok_or(GpiError::INVALID_PARAMETER)?;
        if stride == 0 {
            return Ok(0);
        }
        if let Some(bitmap) = bitmap {
            bitmap.write_scan_data(start, info, palette, data, stride, None)?;
            return Ok(rows);
        }
        if let Some(bitmap) = &mut self.surface.selected_bitmap {
            let indexed = (&mut *self.surface.pixels, self.surface.colors);
            bitmap.write_scan_data(start, info, palette, data, stride, Some(indexed))?;
            return Ok(rows);
        }
        for (dy, row) in data.chunks_exact(stride).enumerate() {
            let device_row = (height as usize - 1 - usize::from(start) - dy) * usize::from(info.width);
            for x in 0..usize::from(info.width) {
                let rgb = info.rgb(row, x, palette);
                self.surface.store_pel(device_row + x, self.surface.pel_for(rgb));
            }
        }
        Ok(rows)
    }

    pub fn query_bitmap_bits(
        &self,
        start: u16,
        count: u16,
        bits: u16,
        palette: &mut [Rgb],
        out: &mut [u8],
    ) -> GpiResult<usize> {
        crate::pmgre::gre_entry8_query_bitmap_bits(self, 0, start, count, bits, palette, out, 0, crate::pmgre::QUERY_BITMAP_BITS)
    }

    pub(super) fn read_bitmap_scans(
        &self,
        start: u16,
        count: u16,
        bits: u16,
        palette: &mut [Rgb],
        out: &mut [u8],
    ) -> GpiResult<usize> {
        self.read_bitmap_scans_from(None, start, count, bits, palette, out)
    }

    /// Read from a detached bitmap, or from the current device when the bitmap is omitted.
    pub fn read_bitmap_scans_from(
        &self, bitmap: Option<&Bitmap<'_>>, start: u16, count: u16,
        bits: u16, palette: &mut [Rgb], out: &mut [u8],
    ) -> GpiResult<usize> {
        if bitmap.is_none() && (self.surface.hercules_display
            || (self.surface.memory_extent.is_some() && self.surface.selected_bitmap.is_none()))
        {
            return Err(GpiError::INVALID_HANDLE);
        }

        let info = match bitmap {
            Some(bitmap) => BitmapInfo { bits, ..bitmap.info },
            None => self.bitmap_parameters(bits)?,
        };
        let bitmap = bitmap.or(self.surface.selected_bitmap.as_ref());
        let stride = info.stride()?;
        if start > info.height || palette.len() < info.colors()
            || bitmap.is_some_and(|bitmap| bitmap.palette.len() < bitmap.info.colors())
        {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let rows = usize::from(count.min(info.height - start));
        let data = out
            .get_mut(
                ..rows
                    .checked_mul(stride)
                    .ok_or(GpiError::INVALID_PARAMETER)?,
            )
            .ok_or(GpiError::INVALID_PARAMETER)?;
        let table = &mut palette[..info.colors()];
        if let Some(bitmap) = bitmap.filter(|b| b.info.bits == bits) {
            table.copy_from_slice(&bitmap.palette[..info.colors()]);
            for (dy, row) in data.chunks_exact_mut(stride).enumerate() {
                let at = (usize::from(start) + dy) * bitmap.stride;
                row.fill(0);
                info.copy_row(&bitmap.bytes[at..], row);
            }
            return Ok(rows);
        }
        let source_table = bitmap.filter(|b| b.info.bits < bits).map(|b| b.palette);
        for (i, color) in table.iter_mut().enumerate() {
            *color = if let Some(entries) = source_table {
                entries.get(i).copied().unwrap_or(Rgb::BLACK)
            } else if bits == 1 {
                if i == 0 {
                    Rgb::BLACK
                } else {
                    Rgb::WHITE
                }
            } else if self.device_palette().len() <= info.colors() {
                self.device_palette().get(i).copied().unwrap_or(Rgb::BLACK)
            } else {
                self.state.palette[i].rgb
            };
        }
        if stride == 0 {
            return Ok(0);
        }
        for (dy, row) in data.chunks_exact_mut(stride).enumerate() {
            row.fill(0);
            let device_row = (usize::from(info.height) - 1 - usize::from(start) - dy) * usize::from(info.width);
            for x in 0..usize::from(info.width) {
                let color = if let Some(bitmap) = bitmap {
                    let at = (usize::from(start) + dy) * bitmap.stride;
                    bitmap.info.rgb(&bitmap.bytes[at..], x, bitmap.palette)
                } else {
                    self.surface.color_at(device_row + x)
                };
                if bits == 24 {
                    row[x * 3..x * 3 + 3].copy_from_slice(&[color.blue, color.green, color.red]);
                } else {
                    let index = table
                        .iter()
                        .enumerate()
                        .min_by_key(|(_, c)| color.distance(**c))
                        .unwrap()
                        .0;
                    let shift = x * usize::from(bits);
                    row[shift / 8] |= (index as u8) << (8 - usize::from(bits) - shift % 8);
                }
            }
        }
        Ok(rows)
    }
}

impl crate::DeviceContext<'_> {
    pub(crate) fn bitmap_depths(&self) -> [i32; 4] {
        match self.colors.len() {
            0..=2 => [1, 4, 8, 24],
            3..=16 => [4, 8, 1, 24],
            _ => [8, 4, 1, 24],
        }
    }
}

#[cfg(test)]
mod tests {
    #[cfg(feature = "pm-paint")]
    #[test]
    fn indexed_fill_matches_per_pixel_fill_for_disjoint_paint_damage() {
        use crate::region::Region;

        let mut fast_pixels = [0; 9 * 7];
        let mut slow_pixels = fast_pixels;
        let damage = Region::from_rects(&[Rect::new(-1, 0, 3, 2), Rect::new(0, 3, 6, 5)]).unwrap();
        let region = Region::from_rects(&[Rect::new(-9, -9, 9, 9)]).unwrap();
        let colors = [Rgb::BLACK, Rgb::WHITE];
        let mut fast = Gpi::new(&mut fast_pixels, 9, 7, &colors).unwrap();
        let mut slow = Gpi::new(&mut slow_pixels, 9, 7, &colors).unwrap();
        for ps in [&mut fast, &mut slow] {
            ps.surface.set_dc_origin(Point::new(2, 1)).unwrap();
            ps.set_clip(Rect::new(-1, 1, 5, 6)).unwrap();
            ps.set_paint_damage_clip(Some(alloc::boxed::Box::new(damage.clone())));
        }
        slow.set_clip_region(Some(&region));
        let rect = Rect::new(-2, -1, 4, 7);
        fast.fill_device_rectangle(rect, -2).unwrap();
        slow.fill_device_rectangle(rect, -2).unwrap();
        assert_eq!(fast.pixels(), slow.pixels());
        assert_eq!(fast.pixels().iter().filter(|&&pel| pel == 1).count(), 12);
    }

    use super::*;

    #[test]
    fn border_swaps_pattern_colors_inside_and_inverts_overlap_once() {
        let mut pixels = [0; 20];
        let mut ps = Gpi::new(&mut pixels, 5, 4, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
        let bounds = Rect::new(0, 0, 5, 4);
        let position = Point::new(3, 2);
        ps.set_position(position).unwrap();
        ps.set_pattern(17).unwrap();
        ps.draw_device_border(bounds, Point::new(1, 1), Some((-2, -1)), MixMode::Overwrite, true, true).unwrap();
        for (x, y, color) in [(0, 0, Rgb::WHITE), (1, 0, Rgb::BLACK), (1, 1, Rgb::BLACK), (2, 1, Rgb::WHITE)] {
            assert_eq!(ps.pel_at(Point::new(x, y)), Ok(color));
        }
        let mut expected = [0; 20];
        expected.copy_from_slice(ps.pixels());
        ps.reset_clip(Rect::new(0, 0, 3, 4)).unwrap();
        for row in expected.chunks_exact_mut(5) {
            row[..3].iter_mut().for_each(|pel| *pel ^= 1);
        }
        ps.draw_device_border(bounds, Point::new(3, 1), None, MixMode::Invert, false, true).unwrap();
        assert_eq!(ps.pixels(), &expected);
        assert_eq!(ps.position(), position);
        assert_eq!(ps.pattern(), 17);
    }

    #[test]
    fn bitmap_resource_scales_independent_axes_without_converting_bgr_pels() {
        let mut screen = [0];
        let ps = Gpi::new(&mut screen, 1, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
        let mut pixels = [0xff; 24];
        let mut palette = [];
        let mut slot = None;
        let mut request = LoadBitmap { storage: Some((&mut pixels, &mut palette)), slot: &mut slot };
        let mut load = |width| request.initialize(&ps, BitmapResource {
            info: BitmapInfo { width: 2, height: 2, bits: 24 },
            colors: &[],
            pixels: &[1, 2, 3, 4, 5, 6, 0, 0, 7, 8, 9, 10, 11, 12, 0, 0],
        }, width, 0);
        assert_eq!(load(9), Err(GpiError::CAPACITY));
        load(3).unwrap();
        let bitmap = slot.unwrap();
        assert_eq!(bitmap.parameters(), BitmapInfo { width: 3, height: 2, bits: 24 });
        assert_eq!(bitmap.raster().0, &[1, 2, 3, 1, 2, 3, 4, 5, 6, 0, 0, 0, 7, 8, 9, 7, 8, 9, 10, 11, 12, 0, 0, 0]);
    }

    #[test]
    fn reads_single_plane_os2_bitmap_resource_headers() {
        let fields = [8, 0, 1, 0, 1, 0, 1, 0];
        for header_size in [8, 12] {
            let mut resource = [0; 36];
            let pixels = 14 + header_size + 6;
            resource[..2].copy_from_slice(b"BM");
            resource[2..6].copy_from_slice(&((pixels + 4) as u32).to_le_bytes());
            resource[10..14].copy_from_slice(&(pixels as u32).to_le_bytes());
            if header_size == 12 {
                resource[14..18].copy_from_slice(&12u32.to_le_bytes());
            }
            resource[pixels - 14..pixels - 6].copy_from_slice(&fields);
            resource[pixels - 3..pixels].copy_from_slice(&[21, 43, 65]);
            resource[pixels] = 0x80;
            let bitmap = BitmapResource::parse(&resource).unwrap();
            assert_eq!(bitmap.info, BitmapInfo { width: 8, height: 1, bits: 1 });
            assert_eq!(bitmap.colors, &[[0, 0, 0], [21, 43, 65]]);
            assert_eq!(bitmap.pixels, &[0x80, 0, 0, 0]);
            assert!(BitmapResource::parse(&resource[..pixels + 3]).is_err());
            resource[10] -= 1;
            assert!(BitmapResource::parse(&resource).is_err());
        }
    }

    #[test]
    fn bitmap_clipboard_transfer_preserves_palette_dimensions_and_pels() {
        let info = BitmapInfo { width: 3, height: 2, bits: 4 };
        let mut palette = [Rgb::BLACK; 16];
        palette[1] = Rgb::new(220, 30, 70);
        palette[7] = Rgb::new(20, 200, 190);
        let pixels = [0x71, 0x70, 0, 0, 0x17, 0x10, 0, 0];
        let source = Bitmap::new(info, &palette, &pixels).unwrap();
        source.set_dimension(330, 210);
        let mut record = [0; 80];
        assert_eq!(source.write_clipboard_bitmap(&mut record).unwrap().len(), 76);
        let mut receiver_colors = [Rgb::BLACK; 16];
        assert!(Bitmap::from_clipboard_bitmap(&mut record[..75], &mut receiver_colors).is_err());
        let decoded = Bitmap::from_clipboard_bitmap(&mut record[..76], &mut receiver_colors).unwrap();
        assert_eq!(decoded.parameters(), info);
        assert_eq!(decoded.dimension(), (330, 210));
        assert_eq!(decoded.raster(), (&pixels[..], &palette[..]));
    }
}
