//! Fontations outlines rasterized by Vello CPU in device coordinates.

use alloc::vec::Vec;
use core::sync::atomic::{AtomicI32, AtomicU32, Ordering};
use skrifa::{
    instance::{LocationRef, Size},
    outline::{DrawSettings, HintingInstance, HintingOptions, OutlinePen, Target},
    FontRef, MetadataProvider,
};
use vello_cpu::{kurbo::{BezPath, PathEl, Point as PathPoint}, peniko::Fill};

use crate::{coverage::Coverage, font::FormattedText, Gpi, GpiError, MixMode, Point, Rect};

mod prepared;
pub use prepared::{SYSTEM_FONT_PPEM, MAX_PREPARED_MASK_BYTES};

const MAX_PPEM: u16 = 256;
const MAX_GLYPH_DIMENSION: i32 = 1024;
const MAX_COMMANDS: usize = 65536;

#[derive(Debug, Eq, PartialEq)]
pub enum Error {
    InvalidFont,
    InvalidSize,
    Outline,
    Bounds,
    Memory,
}

pub struct OpenTypeFace<'a>(FontRef<'a>, Option<MonoCache>);

const MASK_SIDE: usize = 32;
const CACHE_SLOTS: usize = 256;
const EMPTY: u32 = u32::MAX;
const WRITING: u32 = EMPTY - 1;

#[derive(Default)]
struct MonoMask {
    x: i32,
    y: i32,
    width: i32,
    height: usize,
    rows: [u32; MASK_SIDE],
}

struct MaskSlot {
    glyph: AtomicU32,
    x: AtomicI32,
    y: AtomicI32,
    dimensions: AtomicU32,
    rows: [AtomicU32; MASK_SIDE],
}

impl MaskSlot {
    fn new() -> Self {
        Self {
            glyph: AtomicU32::new(EMPTY),
            x: AtomicI32::new(0),
            y: AtomicI32::new(0),
            dimensions: AtomicU32::new(0),
            rows: core::array::from_fn(|_| AtomicU32::new(0)),
        }
    }

    fn save(&self, glyph: u32, mask: MonoMask) {
        // A claimed slot is written once. Readers bypass it until publication.
        if self.glyph.compare_exchange(EMPTY, WRITING, Ordering::Relaxed, Ordering::Relaxed).is_ok() {
            self.x.store(mask.x, Ordering::Relaxed);
            self.y.store(mask.y, Ordering::Relaxed);
            self.dimensions.store((mask.height as u32) << 16 | mask.width as u32, Ordering::Relaxed);
            for (dst, row) in self.rows.iter().zip(&mask.rows[..mask.height]) {
                dst.store(*row, Ordering::Relaxed);
            }
            self.glyph.store(glyph, Ordering::Release);
        }
    }

    fn paint<E: From<Error>>(
        &self, advance: i32, mut paint: impl FnMut(Point) -> Result<(), E>,
    ) -> Result<(), E> {
        let x = advance.checked_add(self.x.load(Ordering::Relaxed)).ok_or(Error::Bounds)?;
        let y = self.y.load(Ordering::Relaxed);
        let dimensions = self.dimensions.load(Ordering::Relaxed);
        x.checked_add((dimensions & 0xffff) as i32).ok_or(Error::Bounds)?;
        for (dy, row) in self.rows[..(dimensions >> 16) as usize].iter().enumerate() {
            let mut bits = row.load(Ordering::Relaxed);
            while bits != 0 {
                let dx = bits.trailing_zeros();
                paint(Point::new(x + dx as i32, y + dy as i32))?;
                bits &= bits - 1;
            }
        }
        Ok(())
    }
}

struct MonoCache {
    pixels_per_em: u16,
    slots: Vec<MaskSlot>,
}

impl<'a> OpenTypeFace<'a> {
    pub fn from_bytes(bytes: &'a [u8], index: u32) -> Result<Self, Error> {
        let font = FontRef::from_index(bytes, index).map_err(|_| Error::InvalidFont)?;
        font.outline_glyphs().format().ok_or(Error::InvalidFont)?;
        Ok(Self(font, None))
    }

    /// Reuse small monochrome masks for this face at one device size.
    pub fn with_mono_cache(mut self, pixels_per_em: u16) -> Self {
        let mut slots = Vec::new();
        if slots.try_reserve_exact(CACHE_SLOTS).is_ok() {
            slots.resize_with(CACHE_SLOTS, MaskSlot::new);
            self.1 = Some(MonoCache { pixels_per_em, slots });
        }
        self
    }

    pub fn line_extent(&self, text: &str, pixels_per_em: u16) -> Result<(Rect, i32), Error> {
        let size = checked_size(pixels_per_em)?;
        let location = LocationRef::default();
        let font = self.0.metrics(size, location);
        let advance = self.advances(text.chars().map(|ch| ((), ch)), pixels_per_em, |(), _| Ok::<(), Error>(()))?;
        let line = vello_cpu::kurbo::Rect::new(0.0, font.descent.into(), 0.0, font.ascent.into()).expand();
        let bounds = Rect::new(0, line.y0 as i32, advance, line.y1 as i32);
        Ok((bounds, rounded(font.leading).max(0)))
    }

    /// Visit the cumulative advance after each character with its caller-supplied position.
    pub fn advances<T, E: From<Error>>(
        &self, chars: impl IntoIterator<Item = (T, char)>, pixels_per_em: u16,
        mut visit: impl FnMut(T, i32) -> Result<(), E>,
    ) -> Result<i32, E> {
        let size = checked_size(pixels_per_em)?;
        let metrics = self.0.glyph_metrics(size, LocationRef::default());
        let cmap = self.0.charmap();
        let mut advance = 0.0;
        for (index, ch) in chars {
            advance = next_advance(advance, metrics.advance_width(cmap.map(ch).unwrap_or_default()))?;
            visit(index, rounded(advance))?;
        }
        Ok(rounded(advance))
    }

    /// Visit the covered pels relative to the baseline, with positive Y upwards.
    pub fn rasterize<E: From<Error>>(
        &self, text: &str, pixels_per_em: u16, mut paint: impl FnMut(Point) -> Result<(), E>,
    ) -> Result<i32, E> {
        let size = checked_size(pixels_per_em)?;
        let cmap = self.0.charmap();
        let outlines = self.0.outline_glyphs();
        let location = LocationRef::default();
        let metrics = self.0.glyph_metrics(size, location);
        let cache = self.1.as_ref().filter(|cache| cache.pixels_per_em == pixels_per_em);
        let mut hinter = None;
        let mut advance = 0.0;
        let mut coverage = None;
        for ch in text.chars() {
            let id = cmap.map(ch).unwrap_or_default();
            let glyph_id = id.to_u32();
            let slot = cache.filter(|_| glyph_id < WRITING)
                .map(|cache| &cache.slots[glyph_id as usize % CACHE_SLOTS]);
            if let Some(mask) = slot.filter(|slot| slot.glyph.load(Ordering::Acquire) == glyph_id) {
                mask.paint(rounded(advance), &mut paint)?;
                advance = next_advance(advance, metrics.advance_width(id))?;
                continue;
            }
            if let Some(glyph) = outlines.get(id) {
                let mut outline = GlyphPath::default();
                let hinter = hinter.get_or_insert_with(|| HintingInstance::new(
                    &outlines, size, location, HintingOptions { target: Target::Mono, ..Default::default() },
                ).ok());
                let hinted = hinter.as_ref().is_some_and(|hinter| {
                    glyph.draw(DrawSettings::hinted(hinter, false), &mut outline).is_ok()
                });
                if !hinted {
                    outline = GlyphPath::default();
                    glyph.draw(DrawSettings::unhinted(size, location), &mut outline).map_err(|_| Error::Outline)?;
                }
                if let Some(error) = outline.error {
                    return Err(error.into());
                }
                if outline.elements.first().is_some_and(|first| !matches!(first, PathEl::MoveTo(_))) {
                    return Err(Error::Outline.into());
                }
                let path = BezPath::from_vec(outline.elements);
                let bounds = path.control_box().expand();
                let (x, y) = (bounds.x0 as i32, bounds.y0 as i32);
                let (width, height) = (bounds.width() as i32, bounds.height() as i32);
                if width > MAX_GLYPH_DIMENSION || height > MAX_GLYPH_DIMENSION {
                    return Err(Error::Bounds.into());
                }
                if width != 0 && height != 0 {
                    let pen_x = rounded(advance).checked_add(x).ok_or(Error::Bounds)?;
                    pen_x.checked_add(width).ok_or(Error::Bounds)?;
                    let mask = coverage.get_or_insert_with(Coverage::new)
                        .render(&path, [x, y], [width as u16, height as u16], Fill::NonZero);
                    let mut cached = slot.filter(|_| width <= MASK_SIDE as i32 && height <= MASK_SIDE as i32)
                        .map(|slot| (slot, MonoMask {
                            x, y, width, height: height as usize, ..MonoMask::default()
                        }));
                    for (dy, row) in mask.data().chunks_exact(width as usize).enumerate() {
                        for (dx, pixel) in row.iter().enumerate() {
                            if pixel.a >= 128 {
                                if let Some((_, glyph)) = &mut cached {
                                    glyph.rows[dy] |= 1 << dx;
                                }
                                paint(Point::new(pen_x + dx as i32, y + dy as i32))?;
                            }
                        }
                    }
                    if let Some((slot, mask)) = cached {
                        slot.save(glyph_id, mask);
                    }
                } else if let Some(slot) = slot {
                    slot.save(glyph_id, MonoMask::default());
                }
            }
            advance = next_advance(advance, metrics.advance_width(id))?;
        }
        Ok(rounded(advance))
    }
}

impl Gpi<'_> {
    pub fn uses_device_system_text(&self) -> bool {
        use crate::transform::MatrixLf;
        !self.surface.metafile_device
            && self.surface.printer.is_none()
            && self.char_set() == 0
            && !self.path.capturing()
            && self.char_angle() == Point::new(1, 0)
            && self.char_shear() == Point::new(0, 1)
            && matches!(self.char_direction(), crate::CHDIRN_DEFAULT | crate::CHDIRN_LEFTRIGHT)
            && self.character_paint().3 == MixMode::Leave
            && self.model_transform() == MatrixLf::IDENTITY
            && self.viewing_transform() == MatrixLf::IDENTITY
            && self.default_view() == MatrixLf::IDENTITY
            && self.page_viewport() == Rect::new(0, 0, self.page_size.x, self.page_size.y)
    }

    /// Formatted PM text on a window presentation space in device coordinates.
    pub fn paint_formatted_opentype(
        &mut self, face: &OpenTypeFace<'_>, line: &FormattedText<'_>, pixels_per_em: u16,
    ) -> Result<(), GpiError> {
        let text = core::str::from_utf8(line.text).map_err(|_| GpiError::INVALID_PARAMETER)?;
        let size = checked_size(pixels_per_em).map_err(gpi_error)?;
        let metrics = face.0.metrics(size, LocationRef::default());
        let decoration = |range: core::ops::Range<usize>, metric: Option<skrifa::metrics::Decoration>, default_offset| {
            let advance = |end| {
                let part = text.get(..end).ok_or(GpiError::INVALID_PARAMETER)?;
                face.line_extent(part, pixels_per_em).map(|(r, _)| r.right).map_err(gpi_error)
            };
            let x = line.start.x;
            let y = line.start.y.saturating_add(metric.map_or(default_offset, |d| rounded(d.offset)));
            let thickness = metric.map_or(1, |d| rounded(d.thickness).max(1));
            Ok::<_, GpiError>(Rect::new(x.saturating_add(advance(range.start)?),
                y.saturating_add(1).saturating_sub(thickness), x.saturating_add(advance(range.end)?),
                y.saturating_add(1)).intersection(line.clip))
        };
        let underline = line.underline.clone().map(|range| decoration(range, metrics.underline, -1)).transpose()?.flatten();
        let strikeout = if line.strikeout { decoration(0..text.len(), metrics.strikeout, 3)? } else { None };
        let (fg, bg) = line.colors.unwrap_or_else(|| self.formatted_text_colors());
        let ink = self.resolve(fg)?;
        self.resolve_background(bg)?;
        let paper = line.erase.map(|paper| self.resolve(paper)).transpose()?;
        let (_, _, mix, _) = self.character_paint();
        self.draw_window(|ps| {
            ps.surface.refresh_window()?;
            if let Some(paper) = paper {
                ps.paint_text_rectangle(line.clip, paper, MixMode::Overwrite, false)?;
            }
            let mut plot = |pel: Point| {
                if !line.halftone || (pel.x ^ pel.y) & 1 != 0 {
                    ps.plot_mix(pel, ink, mix);
                }
            };
            face.rasterize::<Error>(text, pixels_per_em, |pel| {
                let x = line.start.x.checked_add(pel.x).ok_or(Error::Bounds)?;
                let y = line.start.y.checked_add(pel.y).ok_or(Error::Bounds)?;
                let point = Point::new(x, y);
                if line.clip.contains(point) {
                    plot(point);
                }
                Ok(())
            }).map_err(gpi_error)?;
            for rect in underline.into_iter().chain(strikeout) {
                ps.paint_device_text_rectangle(rect, ink, mix, line.halftone);
            }
            Ok(())
        })
    }

    /// Draw unshaped OpenType text at a device baseline without moving the PS pen.
    pub fn draw_device_opentype(
        &mut self, face: &OpenTypeFace<'_>, baseline: Point, text: &str, pixels_per_em: u16,
    ) -> Result<i32, GpiError> {
        self.surface.refresh_window()?;
        let (foreground, _, mix, _) = self.character_paint();
        let foreground = self.resolve(foreground)?;
        let width = face.rasterize::<Error>(text, pixels_per_em, |pel| {
            let x = baseline.x.checked_add(pel.x).ok_or(Error::Bounds)?;
            let y = baseline.y.checked_add(pel.y).ok_or(Error::Bounds)?;
            self.plot_mix(Point::new(x, y), foreground, mix);
            Ok(())
        }).map_err(gpi_error)?;
        baseline.x.checked_add(width).ok_or(GpiError::INVALID_PARAMETER)
    }
}

fn checked_size(pixels_per_em: u16) -> Result<Size, Error> {
    if !(1..=MAX_PPEM).contains(&pixels_per_em) {
        return Err(Error::InvalidSize);
    }
    Ok(Size::new(f32::from(pixels_per_em)))
}

fn next_advance(advance: f32, glyph: Option<f32>) -> Result<f32, Error> {
    let advance = advance + glyph.unwrap_or(0.0);
    if !advance.is_finite() || advance.abs() >= i32::MAX as f32 {
        return Err(Error::Bounds);
    }
    Ok(advance)
}

fn gpi_error(error: Error) -> GpiError {
    match error {
        Error::Memory => GpiError::CAPACITY,
        _ => GpiError::INVALID_PARAMETER,
    }
}

fn rounded(value: f32) -> i32 {
    (value + if value < 0.0 { -0.5 } else { 0.5 }) as i32
}

#[derive(Default)]
struct GlyphPath {
    elements: Vec<PathEl>,
    error: Option<Error>,
}

impl GlyphPath {
    fn push<const N: usize>(&mut self, points: [PathPoint; N], element: impl FnOnce([PathPoint; N]) -> PathEl) {
        if self.error.is_some() {
            return;
        }
        let in_range = |value| (-32768.0..=32768.0).contains(&value);
        if self.elements.len() == MAX_COMMANDS
            || points.iter().any(|point| !in_range(point.x) || !in_range(point.y))
        {
            self.error = Some(Error::Bounds);
        } else if self.elements.try_reserve(1).is_err() {
            self.error = Some(Error::Memory);
        } else {
            self.elements.push(element(points));
        }
    }
}

fn point(x: f32, y: f32) -> PathPoint {
    PathPoint::new(f64::from(x), f64::from(y))
}

impl OutlinePen for GlyphPath {
    fn move_to(&mut self, x: f32, y: f32) {
        self.push([point(x, y)], |[p]| PathEl::MoveTo(p));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.push([point(x, y)], |[p]| PathEl::LineTo(p));
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.push([point(cx, cy), point(x, y)], |[control, end]| PathEl::QuadTo(control, end));
    }

    fn curve_to(&mut self, cx: f32, cy: f32, dx: f32, dy: f32, x: f32, y: f32) {
        self.push([point(cx, cy), point(dx, dy), point(x, y)], |[a, b, end]| PathEl::CurveTo(a, b, end));
    }

    fn close(&mut self) {
        self.push([], |[]| PathEl::ClosePath);
    }
}
