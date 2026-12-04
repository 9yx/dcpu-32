//! Fontations adapter for OpenType files and GDI raster surfaces.

extern crate alloc;

use alloc::vec::Vec;
use dcpu32_gdi::{ColorRef, DcHandle, Gdi, Point};
use skrifa::{instance::{LocationRef, Size}, outline::{DrawSettings, OutlinePen}, FontRef, MetadataProvider};
use zeno::{Command, Mask, Point as PathPoint, Scratch};

const MAX_FILE_BYTES: usize = 8 * 1024 * 1024;
const MAX_PPEM: u16 = 256;
const MAX_GLYPH_DIMENSION: u32 = 1024;
const MAX_COMMANDS: usize = 65536;

#[derive(Debug, Eq, PartialEq)]
pub enum Error {
    File(u32),
    InvalidFont,
    InvalidSize,
    Outline,
    Bounds,
    Memory,
    Gdi(dcpu32_gdi::Error),
}

pub struct OpenTypeFace {
    bytes: Vec<u8>,
    index: u32,
}

impl OpenTypeFace {
    pub fn from_bytes(bytes: Vec<u8>, index: u32) -> Result<Self, Error> {
        if bytes.len() > MAX_FILE_BYTES {
            return Err(Error::Bounds);
        }
        let font = FontRef::from_index(&bytes, index).map_err(|_| Error::InvalidFont)?;
        if font.outline_glyphs().format().is_none() {
            return Err(Error::InvalidFont);
        }
        Ok(Self { bytes, index })
    }

    #[cfg(target_arch = "dcpu32")]
    pub fn open(path: &[u8], index: u32) -> Result<Self, Error> {
        use dcpu32_user::{stat, ENOMEM};
        let length = usize::try_from(stat(path).map_err(Error::File)?.st_size)
            .map_err(|_| Error::Bounds)?;
        if !(1..=MAX_FILE_BYTES).contains(&length) {
            return Err(Error::Bounds);
        }
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(length).map_err(|_| Error::File(ENOMEM))?;
        bytes.resize(length, 0);
        let received = crate::io::read_bounded_file(path, &mut bytes).map_err(Error::File)?
            .ok_or(Error::Bounds)?;
        bytes.truncate(received);
        Self::from_bytes(bytes, index)
    }

    /// Draw unshaped Unicode text from a baseline and return the final x position.
    pub fn draw_text(
        &self, gdi: &mut Gdi<'_>, dc: DcHandle, baseline: Point, text: &str,
        pixels_per_em: u16, color: ColorRef,
    ) -> Result<i32, Error> {
        if !(1..=MAX_PPEM).contains(&pixels_per_em) {
            return Err(Error::InvalidSize);
        }
        let font = FontRef::from_index(&self.bytes, self.index).map_err(|_| Error::InvalidFont)?;
        let cmap = font.charmap();
        let outlines = font.outline_glyphs();
        let size = Size::new(f32::from(pixels_per_em));
        let location = LocationRef::default();
        let metrics = font.glyph_metrics(size, location);
        let mut advance = 0.0;
        let mut path = GlyphPath::default();
        let mut scratch = Scratch::new();
        let mut coverage = Vec::new();

        for ch in text.chars() {
            let id = cmap.map(ch).unwrap_or_default();
            if let Some(glyph) = outlines.get(id) {
                path.commands.clear();
                path.error = None;
                glyph.draw(DrawSettings::unhinted(size, location), &mut path).map_err(|_| Error::Outline)?;
                if let Some(error) = path.error {
                    return Err(error);
                }
                let mut mask = Mask::with_scratch(path.commands.as_slice(), &mut scratch);
                let mut dimensions = (0, 0);
                mask.inspect(|_, width, height| dimensions = (width, height));
                let (width, height) = dimensions;
                if width > MAX_GLYPH_DIMENSION || height > MAX_GLYPH_DIMENSION {
                    return Err(Error::Bounds);
                }
                if width != 0 && height != 0 {
                    let bytes = (width * height) as usize;
                    coverage.clear();
                    coverage.try_reserve(bytes).map_err(|_| Error::Memory)?;
                    coverage.resize(bytes, 0);
                    let placement = mask.render_into(&mut coverage, None);
                    let x = baseline.x.checked_add(rounded(advance)).and_then(|x| x.checked_add(placement.left))
                        .ok_or(Error::Bounds)?;
                    let y = baseline.y.checked_add(placement.top).ok_or(Error::Bounds)?;
                    x.checked_add(width as i32).ok_or(Error::Bounds)?;
                    y.checked_add(height as i32).ok_or(Error::Bounds)?;
                    for (dy, row) in coverage.chunks_exact(width as usize).enumerate() {
                        for (dx, &alpha) in row.iter().enumerate() {
                            if alpha >= 128 {
                                gdi.draw_pixel_clipped(dc, Point::new(x + dx as i32, y + dy as i32), color)
                                    .map_err(Error::Gdi)?;
                            }
                        }
                    }
                }
            }
            advance += metrics.advance_width(id).unwrap_or(0.0);
            if !advance.is_finite() || advance.abs() >= i32::MAX as f32 {
                return Err(Error::Bounds);
            }
        }
        baseline.x.checked_add(rounded(advance)).ok_or(Error::Bounds)
    }
}

fn rounded(value: f32) -> i32 {
    (value + if value < 0.0 { -0.5 } else { 0.5 }) as i32
}

#[derive(Default)]
struct GlyphPath {
    commands: Vec<Command>,
    error: Option<Error>,
}

impl GlyphPath {
    fn push<const N: usize>(&mut self, points: [PathPoint; N], command: impl FnOnce([PathPoint; N]) -> Command) {
        if self.error.is_some() {
            return;
        }
        let in_range = |value| (-32768.0..=32768.0).contains(&value);
        if self.commands.len() == MAX_COMMANDS
            || points.iter().any(|point| !in_range(point.x) || !in_range(point.y))
        {
            self.error = Some(Error::Bounds);
        } else if self.commands.try_reserve(1).is_err() {
            self.error = Some(Error::Memory);
        } else {
            self.commands.push(command(points));
        }
    }
}

impl OutlinePen for GlyphPath {
    fn move_to(&mut self, x: f32, y: f32) {
        self.push([PathPoint::new(x, -y)], |[point]| Command::MoveTo(point));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.push([PathPoint::new(x, -y)], |[point]| Command::LineTo(point));
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.push([PathPoint::new(cx, -cy), PathPoint::new(x, -y)],
            |[control, end]| Command::QuadTo(control, end));
    }

    fn curve_to(&mut self, cx: f32, cy: f32, dx: f32, dy: f32, x: f32, y: f32) {
        self.push([PathPoint::new(cx, -cy), PathPoint::new(dx, -dy), PathPoint::new(x, -y)],
            |[first, second, end]| Command::CurveTo(first, second, end));
    }

    fn close(&mut self) {
        self.push([], |[]| Command::Close);
    }
}
