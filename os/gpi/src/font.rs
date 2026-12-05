//! FOCA image and outline font records, Microsoft OS/2 Programmer's Reference 1.1,
//! volume 2, chapter 5. Offsets in character records are font-relative.
use crate::metafile::{CoordinateFormat, Metafile};
use crate::transform::MatrixLf;
use crate::{Gpi, GpiError, GpiResult, Point, Rect};

const INVALID: GpiError = GpiError::INVALID_PARAMETER;

fn short(bytes: &[u8], n: usize) -> u16 {
    u16::from_le_bytes([bytes[n], bytes[n + 1]])
}
fn long(bytes: &[u8], n: usize) -> u32 {
    u32::from_le_bytes(bytes[n..n + 4].try_into().unwrap())
}

/// Lifetime of one reference to a public font module in the session.
pub struct FontModuleRef {
    handle: i32,
    release: fn(i32),
}

impl FontModuleRef {
    pub fn new(handle: i32, release: fn(i32)) -> Self {
        Self { handle, release }
    }
}

impl Drop for FontModuleRef {
    fn drop(&mut self) {
        (self.release)(self.handle);
    }
}

pub struct ImageFont<'a> {
    data: &'a [u8],
    metrics: &'a [u8],
    header: &'a [u8],
    cells: &'a [u8],
    data_start: usize,
    kerning: &'a [u8],
    match_id: u16,
    public_module: Option<(u32, fn(u32) -> GpiResult<FontModuleRef>)>,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KerningPair {
    pub first: u16,
    pub second: u16,
    pub amount: i16,
}

pub struct Glyph<'a> {
    bits: &'a [u8],
    outline: Option<&'a [u8]>,
    pub width: u16,
    pub height: u16,
    pub left: i32,
    pub advance: i32,
}

impl<'a> Glyph<'a> {
    pub(crate) fn marker_strike(bits: &'a [u8; 7]) -> Self {
        Self {
            bits,
            outline: None,
            width: 7,
            height: 7,
            left: 0,
            advance: 7,
        }
    }

    pub fn pixel(&self, x: u16, row: u16) -> bool {
        self.outline.is_none()
            && x < self.width
            && row < self.height
            && self.bits[usize::from(x / 8) * usize::from(self.height) + usize::from(row)]
                & (128 >> (x % 8))
                != 0
    }
}

fn record(bytes: &[u8], id: u32, minimum: usize) -> GpiResult<&[u8]> {
    let prefix = bytes.get(..8).ok_or(INVALID)?;
    let record = bytes.get(..long(prefix, 4) as usize).ok_or(INVALID)?;
    if long(prefix, 0) != id || record.len() < minimum {
        Err(INVALID)
    } else {
        Ok(record)
    }
}

fn font_metrics_record(file: &[u8]) -> GpiResult<&[u8]> {
    let sig = file.get(..20).ok_or(INVALID)?;
    if long(sig, 0) != 0xfffffffe || long(sig, 4) != 20 || &sig[8..17] != b"OS/2 FONT" {
        return Err(INVALID);
    }
    record(&file[20..], 1, 168)
}

/// Family and face as the two 32-byte FFDESCS strings in a PM resource.
pub type FontFileDescription = [[u8; 32]; 2];

pub fn query_font_file_descriptions(
    file: &[u8],
    out: &mut [FontFileDescription],
) -> GpiResult<(usize, usize)> {
    let mut count = 0;
    dcpu32_ne_resources::os2::visit_resources(file, 7, |_, data| {
        let metrics =
            font_metrics_record(data).map_err(|_| dcpu32_ne_resources::InvalidResource)?;
        if let Some(pair) = out.get_mut(count) {
            pair[0].copy_from_slice(&metrics[8..40]);
            pair[1].copy_from_slice(&metrics[40..72]);
        }
        count += 1;
        Ok(())
    })
    .map_err(|_| INVALID)?;
    if count == 0 {
        return Err(INVALID);
    }
    let written = count.min(out.len());
    Ok((written, count - written))
}

/// Visit supported FOCA fonts in NE resource order. The caller publishes the
/// collected catalog only after the entire module has been validated.
pub fn visit_image_fonts<'a>(
    file: &'a [u8],
    mut visit: impl FnMut(ImageFont<'a>) -> GpiResult<()>,
) -> GpiResult<()> {
    let mut count = 0;
    let mut error = INVALID;
    dcpu32_ne_resources::os2::visit_resources(file, 7, |id, data| {
        let metrics =
            font_metrics_record(data).map_err(|_| dcpu32_ne_resources::InvalidResource)?;
        let definition = short(metrics, 130);
        if definition & 1 == 0 || matches!(definition, 0x8001 | 0x0003) {
            let mut font = match ImageFont::parse(data) {
                Ok(font) => font,
                Err(GpiError::UNSUPPORTED) if definition & 1 != 0 => return Ok(()),
                Err(_) => return Err(dcpu32_ne_resources::InvalidResource),
            };
            font.match_id = id;
            visit(font).map_err(|e| {
                error = e;
                dcpu32_ne_resources::InvalidResource
            })?;
            count += 1;
        }
        Ok(())
    })
    .map_err(|_| error)?;
    if count == 0 {
        Err(GpiError::UNSUPPORTED)
    } else {
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TextLayout {
    Draw,
    Query,
}

impl<'a> ImageFont<'a> {
    pub fn from_module(file: &'a [u8], id: u16) -> GpiResult<Self> {
        let data = dcpu32_ne_resources::os2::resource(file, 7, id)
            .map_err(|_| INVALID)?
            .ok_or(INVALID)?;
        let mut font = Self::parse(data)?;
        font.match_id = id;
        Ok(font)
    }

    pub fn parse(file: &'a [u8]) -> GpiResult<Self> {
        let metrics = font_metrics_record(file)?;
        let definition = short(metrics, 130);
        let outline = definition & 1 != 0;
        if outline && !matches!(definition, 0x8001 | 0x0003) {
            return Err(GpiError::UNSUPPORTED);
        }
        let start = 20 + metrics.len();
        let header = record(&file[start..], 2, 28)?;
        let size = usize::from(short(header, 12));
        let compact = definition == 0x0003;
        if compact && (short(header, 10), size) != (0x81, 4) {
            return Err(GpiError::UNSUPPORTED);
        }
        if !compact && !matches!((short(header, 10), size), (0x81, 6) | (0xb8, 10))
            || short(header, 16) == 0
        {
            return Err(INVALID);
        }
        if outline && ((!compact && size != 6)
            || (short(metrics, 96) as i16) <= 0 || (short(metrics, 76) as i16) <= 0)
        {
            return Err(INVALID);
        }
        let count = usize::from(short(metrics, 116)) + 1;
        if short(metrics, 118) > short(metrics, 116) {
            return Err(INVALID);
        }
        let table_len = if compact {
            if count < 2 {
                return Err(INVALID);
            }
            (count - 1) * 6 + 4
        } else {
            (count + usize::from(!outline)) * size
        };
        let cells = header.get(28..28 + table_len).ok_or(INVALID)?;
        if compact && long(cells, 0) as usize != start + 28 + table_len {
            return Err(GpiError::UNSUPPORTED);
        }
        let kern_count = usize::from(short(metrics, 160));
        let kerning = if kern_count == 0 {
            &[][..]
        } else {
            let table = record(&file[start + header.len()..], 3, 8)?;
            let pairs = table.get(8..).ok_or(INVALID)?;
            if pairs.len() != kern_count * 6 {
                return Err(INVALID);
            }
            pairs
        };
        let font = Self {
            kerning,
            match_id: 0,
            public_module: None,
            data: &file[..start + header.len()],
            metrics,
            header,
            cells,
            data_start: start + 28 + cells.len(),
        };
        for index in 0..count {
            let glyph = font.at(index)?;
            if let Some(orders) = glyph.outline {
                Metafile::formatted_orders(orders, CoordinateFormat::PcShort, &mut |_| Ok(()))?;
            }
        }
        Ok(font)
    }

    pub fn set_public_module(&mut self, id: u32, retain: fn(u32) -> GpiResult<FontModuleRef>) {
        self.public_module = Some((id, retain));
    }

    pub(crate) fn retain_public_module(&self) -> GpiResult<Option<FontModuleRef>> {
        self.public_module.map(|(id, retain)| retain(id)).transpose()
    }

    pub fn face(&self) -> &[u8] {
        let name = &self.metrics[40..72];
        &name[..name.iter().position(|&b| b == 0).unwrap_or(name.len())]
    }

    pub fn is_outline(&self) -> bool {
        short(self.metrics, 130) & 1 != 0
    }

    pub fn glyph(&self, code: u16) -> Glyph<'a> {
        let index = code
            .checked_sub(short(self.metrics, 114))
            .filter(|&i| i <= short(self.metrics, 116))
            .unwrap_or(short(self.metrics, 118));
        self.at(usize::from(index)).unwrap()
    }

    fn at(&self, index: usize) -> GpiResult<Glyph<'a>> {
        let declared_size = usize::from(short(self.header, 12));
        let size = if declared_size == 4 { 6 } else { declared_size };
        let slot = &self.cells[index * size..];
        if declared_size == 4 && slot.len() == 4 {
            // In build 4.99 SANS the last slot keeps a stale short offset.
            // Its outline follows the previous glyph's terminator.
            let from = long(self.cells, (index - 1) * size) as usize;
            let data = self.data.get(from..).ok_or(INVALID)?;
            let (_, tail) = split_outline(data)?;
            let (orders, _) = split_outline(tail)?;
            let width = short(slot, 2);
            return Ok(Glyph {
                bits: &[], outline: Some(orders), width, height: short(self.header, 16),
                left: 0, advance: i32::from(width),
            });
        }
        let cell = &slot[..size];
        let (left, width, advance) = if size == 6 {
            let width = short(cell, 4);
            let fixed = short(self.header, 18);
            (0, width, i32::from(if fixed == 0 { width } else { fixed }))
        } else {
            let left = i32::from(short(cell, 4) as i16);
            let width = short(cell, 6);
            (
                left,
                width,
                left + i32::from(width) + i32::from(short(cell, 8) as i16),
            )
        };
        let height = short(self.header, 16);
        let offset = long(cell, 0) as usize;
        if self.is_outline() {
            if offset < self.data_start {
                return Err(INVALID);
            }
            let end = self.cells.get((index + 1) * size..)
                .filter(|tail| tail.len() >= size)
                .map_or(self.data.len(), |tail| long(tail, 0) as usize);
            let data = self.data.get(offset..end).ok_or(INVALID)?;
            let (orders, _) = split_outline(data)?;
            return Ok(Glyph {
                bits: &[], outline: Some(orders), width, height, left, advance,
            });
        }
        let len = usize::from(width).div_ceil(8) * usize::from(height);
        let bits = if len == 0 {
            &[]
        } else {
            if offset < self.data_start {
                return Err(INVALID);
            }
            self.data
                .get(offset..)
                .and_then(|b| b.get(..len))
                .ok_or(INVALID)?
        };
        Ok(Glyph {
            bits,
            outline: None,
            width,
            height,
            left,
            advance,
        })
    }
}

fn split_outline(data: &[u8]) -> GpiResult<(&[u8], &[u8])> {
    let mut remaining = data;
    while let Some(order) = crate::metafile::first_order(remaining) {
        if order == [0xff, 0] {
            return Ok((&data[..data.len() - remaining.len()], &remaining[2..]));
        }
        if !matches!(order[0], 0x81 | 0xc1 | 0xa4 | 0xe4) {
            return Err(GpiError::UNSUPPORTED);
        }
        remaining = &remaining[order.len()..];
    }
    Err(INVALID)
}

/// OS/2 1.1 CHS formatting flags.
pub const CHS_OPAQUE: u32 = 1;
pub const CHS_VECTOR: u32 = 2;
pub const CHS_LEAVEPOS: u32 = 8;
pub const CHS_CLIP: u32 = 16;

impl ImageFont<'_> {
    /// Emit the requested prefix of the 16-bit PM FONTMETRICS record.
    /// Its LONG measurements widen the corresponding signed FOCA words.
    /// A module's resource ID identifies the strike within that module.
    pub fn query_font_metrics(&self, out: &mut [u8]) -> GpiResult<()> {
        const SIZE: usize = 208;
        if out.len() > SIZE {
            return Err(INVALID);
        }
        let mut result = [0u8; SIZE];
        result[..68].copy_from_slice(&self.metrics[8..76]);
        let widen = |src: &[u8], dst: &mut [u8]| {
            for (s, d) in src.chunks_exact(2).zip(dst.chunks_exact_mut(4)) {
                d.copy_from_slice(&i32::from(i16::from_le_bytes([s[0], s[1]])).to_le_bytes());
            }
        };
        widen(&self.metrics[76..100], &mut result[68..116]);
        result[116..152].copy_from_slice(&self.metrics[100..136]);
        widen(&self.metrics[136..160], &mut result[152..200]);
        result[200..202].copy_from_slice(&self.metrics[160..162]);
        result[204..].copy_from_slice(&u32::from(self.match_id).to_le_bytes());
        out.copy_from_slice(&result[..out.len()]);
        Ok(())
    }

    pub fn query_kerning_pairs(&self, out: &mut [KerningPair]) -> GpiResult<()> {
        if out.len() > self.kerning.len() / 6 {
            return Err(INVALID);
        }
        for (pair, bytes) in out.iter_mut().zip(self.kerning.chunks_exact(6)) {
            *pair = KerningPair {
                first: short(bytes, 0),
                second: short(bytes, 2),
                amount: short(bytes, 4) as i16,
            };
        }
        Ok(())
    }

    fn universal(&self) -> bool {
        short(self.metrics, 74) == 850
            && u32::from(short(self.metrics, 114)) + u32::from(short(self.metrics, 116)) >= 302
    }

    pub(crate) fn encoded_glyph(&self, page: u16, byte: u8) -> Glyph<'_> {
        let physical = short(self.metrics, 74);
        let id = if self.universal() {
            crate::codepage::glyph_index(page, byte)
        } else if physical == 0 || physical == page {
            u16::from(byte)
        } else {
            // Fixed-page fonts use byte slots. Match equal graphic characters
            // across pages, including the duplicate cent and yen glyphs.
            let canonical = |cp, b| match crate::codepage::glyph_index(cp, b) {
                256 => 189,
                257 => 190,
                id => id,
            };
            let target = canonical(page, byte);
            if target == u16::MAX || !crate::codepage::supported(physical) {
                u16::MAX
            } else {
                (0..=u8::MAX)
                    .find(|b| canonical(physical, *b) == target)
                    .map_or(u16::MAX, u16::from)
            }
        };
        self.glyph(id)
    }

    pub(crate) fn match_score(
        &self,
        attrs: &crate::logical_font::FontAttrs<'_>,
        page: u16,
    ) -> (bool, u32, bool, u32, u32) {
        let face = !attrs.face.is_empty() && !self.face().eq_ignore_ascii_case(attrs.face);
        let height = i32::from(short(self.metrics, 98) as i16);
        let width = i32::from(short(self.metrics, 92) as i16);
        let unmatched = [
            attrs.selection != short(self.metrics, 132)
                && !(self.is_outline() && attrs.selection == 0 && !attrs.face.is_empty()),
            attrs.registry != 0 && attrs.registry != short(self.metrics, 72),
            page != short(self.metrics, 74) && !self.universal(),
            attrs.font_type & !short(self.metrics, 128) != 0,
            (attrs.font_use & (0x0004 | 0x0008) != 0) != self.is_outline(),
        ]
        .into_iter()
        .filter(|v| *v)
        .count() as u32;
        (
            face,
            unmatched,
            attrs.height > 0 && height < attrs.height,
            if attrs.height == 0 {
                0
            } else {
                height.abs_diff(attrs.height)
            },
            if attrs.width == 0 {
                0
            } else {
                width.abs_diff(attrs.width)
            },
        )
    }

    pub(super) fn metafile_attributes(&self, code_page: u16) -> crate::logical_font::FontAttrs<'_> {
        crate::logical_font::FontAttrs {
            face: self.face(),
            selection: short(self.metrics, 132),
            registry: short(self.metrics, 72),
            code_page,
            height: i32::from(short(self.metrics, 98) as i16).max(0),
            width: i32::from(short(self.metrics, 92) as i16).max(0),
            font_type: short(self.metrics, 128) & 0xff,
            font_use: if self.is_outline() { 4 } else { 0 },
            ..Default::default()
        }
    }

    pub fn query_width_table(&self, first: u16, widths: &mut [i32]) -> GpiResult<()> {
        let start = first.checked_sub(short(self.metrics, 114)).ok_or(INVALID)?;
        let count = usize::from(short(self.metrics, 116)) + 1;
        if usize::from(start) >= count || widths.len() > count - usize::from(start) {
            return Err(INVALID);
        }
        for (i, w) in widths.iter_mut().enumerate() {
            *w = self.at(usize::from(start) + i)?.advance;
        }
        Ok(())
    }

    pub(super) fn horizontal_em(&self) -> i32 {
        let fixed_advance = short(self.header, 18);
        if fixed_advance != 0 {
            i32::from(fixed_advance)
        } else {
            i32::from(short(self.metrics, 96) as i16)
        }
    }

    fn line_height(&self) -> i32 {
        i32::from(short(self.metrics, 98) as i16)
    }

    fn layout(
        &self,
        page: u16,
        angle: Point,
        direction: i32,
        layout: TextLayout,
        cell: Option<Point>,
        start: Point,
        text: &[u8],
        increments: Option<&dyn Fn(usize) -> i32>,
        mut visit: impl FnMut(usize, Point, Point, Glyph<'_>) -> GpiResult<()>,
    ) -> GpiResult<Point> {
        // Keep the length in Q16 so gradients such as (1,1) retain their slope.
        let (x, y) = (i128::from(angle.x), i128::from(angle.y));
        let vertical = matches!(direction, crate::CHDIRN_TOPBOTTOM | crate::CHDIRN_BOTTOMTOP);
        // Vertical position queries and vertical raster output use the natural line advance.
        let outline = self.is_outline();
        let increments = increments.filter(|_| !vertical || (outline && layout == TextLayout::Draw));
        let pen_direction = if increments.is_some() && outline && layout == TextLayout::Draw {
            // Explicit outline advances move along the baseline, while direction still
            // determines whether a glyph is anchored before or after its step.
            crate::CHDIRN_LEFTRIGHT
        } else {
            direction
        };
        let (x, y) = match pen_direction {
            crate::CHDIRN_TOPBOTTOM => (y, -x),
            crate::CHDIRN_RIGHTLEFT => (-x, -y),
            crate::CHDIRN_BOTTOMTOP => (-y, x),
            _ => (x, y),
        };
        let length = ((x * x + y * y) << 32).isqrt();
        let line_height = self.line_height();
        let (scale, em) = if let Some(size) = cell {
            let (dimension, em) = if vertical && increments.is_none() {
                (size.y, i32::from(short(self.metrics, 76) as i16))
            } else {
                (size.x, self.horizontal_em())
            };
            if em <= 0 {
                return Err(INVALID);
            }
            if increments.is_some() {
                (i128::from(dimension / em), 1)
            } else {
                (i128::from(dimension), i128::from(em))
            }
        } else {
            (1 << 16, 1)
        };
        let project = |origin: i32, component: i128, distance: i64| {
            let value = i128::from(distance) * component;
            let rounded = (value + value.signum() * (length / 2)) / length;
            i32::try_from(i128::from(origin) + rounded).map_err(|_| INVALID)
        };
        let mut distance = 0i64;
        let mut at = start;
        for (i, &code) in text.iter().enumerate() {
            let glyph = self.encoded_glyph(page, code);
            let step = increments.map_or(
                if vertical { line_height } else { glyph.advance },
                |dx| dx(i),
            );
            distance = distance.checked_add(i64::from(step)).ok_or(INVALID)?;
            let next = if (x, y) == (1, 0) && scale == em << 16 {
                Point::new(at.x.checked_add(step).ok_or(INVALID)?, at.y)
            } else {
                let fixed = i64::try_from(i128::from(distance) * scale / em).map_err(|_| INVALID)?;
                Point::new(project(start.x, x, fixed)?, project(start.y, y, fixed)?)
            };
            let draw_at = if matches!(direction, crate::CHDIRN_TOPBOTTOM | crate::CHDIRN_RIGHTLEFT) {
                next
            } else {
                at
            };
            visit(i, at, draw_at, glyph)?;
            at = next;
        }
        Ok(at)
    }
}

impl<'a> Gpi<'a> {
    fn draw_outline_glyph(
        &mut self, at: Point, font: &ImageFont<'_>, orders: &[u8], color: crate::Rgb,
        mix: crate::MixMode, clip: Option<Rect>,
    ) -> GpiResult<()> {
        let size = self.char_box()?;
        let angle = self.char_angle();
        let (x, y) = (i128::from(angle.x), i128::from(angle.y));
        let length = ((x * x + y * y) << 32).isqrt();
        let (cos, sin) = ((x << 32) / length, (y << 32) / length);
        let shear = self.char_shear();
        let slant = |axis: i128| axis * i128::from(shear.x) / i128::from(shear.y);
        let (em_x, em_y) = (short(font.metrics, 96), short(font.metrics, 76));
        // Quantize the em scales to 16.16 before composing the rotation.
        let scale_x = |direction| direction * i128::from(size.x / i32::from(em_x));
        let scale_y = |direction| direction * i128::from(size.y / i32::from(em_y));
        let fixed = |value: i128| i32::try_from(value / (1 << 16)).map_err(|_| INVALID);
        let (xx, xy) = (scale_x(cos), scale_x(sin));
        // The shear moves the glyph along its scaled horizontal axis.
        let matrix = MatrixLf([
            fixed(xx)?, fixed(xy)?, 0,
            fixed(slant(xx) - scale_y(sin))?, fixed(slant(xy) + scale_y(cos))?, 0,
            at.x, at.y, 1,
        ]);
        self.paint_outline_orders(matrix, orders, color, mix, clip, None)
    }

    pub(super) fn draw_outline_marker(
        &mut self, point: Point, size: Point, font: &ImageFont<'_>, glyph: &Glyph<'_>,
    ) -> GpiResult<()> {
        if self.surface.metafile_recorder().is_some() {
            return Err(GpiError::UNSUPPORTED);
        }
        let orders = glyph.outline.ok_or(INVALID)?;
        // The baseline is one pel above the lower edge of the marker box.
        let tx = ((1_i64 << 16) - i64::from(size.x)).div_euclid(1 << 17) as i32;
        let ty = ((2_i64 << 16) - i64::from(size.y)).div_euclid(1 << 17) as i32;
        let matrix = MatrixLf([
            size.x / i32::from(short(font.metrics, 96)), 0, 0,
            0, size.y / i32::from(short(font.metrics, 76)), 0,
            point.x.checked_add(tx).ok_or(INVALID)?,
            point.y.checked_add(ty).ok_or(INVALID)?, 1,
        ]);
        let (ink, background) = self.paint_colors()?;
        let background = (self.back_mix() != crate::MixMode::Leave).then(|| {
            (Rect::new(0, -i32::from(short(font.metrics, 82)), glyph.advance,
                i32::from(short(font.metrics, 80))), background)
        });
        self.paint_outline_orders(matrix, orders, ink, self.mix(), None, background)
    }

    fn paint_outline_orders(
        &mut self, matrix: MatrixLf, orders: &[u8], color: crate::Rgb,
        mix: crate::MixMode, clip: Option<Rect>, background: Option<(Rect, crate::Rgb)>,
    ) -> GpiResult<()> {
        let model = self.state.model;
        let placed = matrix.then(model)?;
        let position = self.state.position;
        let phase = self.state.phase;
        let joint = self.state.line_joint;
        let generation = self.path_generation;
        let saved_path = (!self.path.capturing())
            .then(|| core::mem::replace(&mut self.path, crate::path::Path::new()));
        let result = (|| {
            let trace = |ps: &mut Self| {
                ps.state.model = placed;
                ps.path.rounding_outline = true;
                Metafile::formatted_orders(orders, CoordinateFormat::PcShort, &mut |order| order.draw(ps))
            };
            if saved_path.is_some() {
                self.begin_path(1)?;
                self.path.outline_samples = Some(crate::path::OUTLINE_SAMPLE_LIMIT);
                if trace(self).is_err() {
                    // Capture the entire glyph before painting so retry needs no pixel rollback.
                    self.path = crate::path::Path::new();
                    self.state.position = position;
                    self.begin_path(1)?;
                    trace(self)?;
                }
            } else {
                trace(self)?;
            }
            if let Some((rect, color)) = background.filter(|_| saved_path.is_some()) {
                let corners = [
                    Point::new(rect.left, rect.bottom), Point::new(rect.right, rect.bottom),
                    Point::new(rect.right, rect.top), Point::new(rect.left, rect.top),
                ];
                let [a, b, c, d] = corners.map(|point| self.to_device(point));
                self.paint_outline_background([a?, b?, c?, d?], color);
            }
            self.path.rounding_outline = false;
            self.state.model = model;
            if saved_path.is_some() {
                self.end_path()?;
                self.paint_character_path(color, mix, clip)?;
            } else {
                self.path.move_to();
            }
            self.path.outline_samples = None;
            Ok(())
        })();
        self.path.rounding_outline = false;
        self.state.model = model;
        self.state.position = position;
        self.state.phase = phase;
        self.state.line_joint = joint;
        if let Some(path) = saved_path {
            self.path = path;
            self.path_generation = generation;
        }
        result
    }

    fn text_cell(&self, font: &ImageFont<'_>, explicit: bool) -> GpiResult<Option<Point>> {
        let vertical = matches!(self.char_direction(), crate::CHDIRN_TOPBOTTOM | crate::CHDIRN_BOTTOMTOP);
        if font.is_outline() || self.char_mode() == crate::CM_MODE2 && (!explicit || vertical) {
            Ok(Some(self.char_box()?))
        } else {
            Ok(None)
        }
    }

    fn text_baseline(&self, font: &ImageFont<'_>) -> Point {
        if font.is_outline() || self.char_mode() == crate::CM_MODE2 {
            self.char_angle()
        } else {
            Point::new(1, 0)
        }
    }

    /// Passing None to a text operation uses the character set selected in the PS.
    pub(super) fn text_font<'f>(
        &self,
        font: impl Into<Option<&'f ImageFont<'f>>>,
    ) -> GpiResult<&'f ImageFont<'f>>
    where
        'a: 'f,
    {
        let font = match font.into() {
            Some(font) => font,
            None => self.current_font()?,
        };
        if self.char_mode() == crate::CM_MODE3 && !font.is_outline() {
            return Err(GpiError::UNSUPPORTED);
        }
        Ok(font)
    }

    pub fn query_char_string_pos_at<'f>(
        &self,
        start: Point,
        font: impl Into<Option<&'f ImageFont<'f>>>,
        text: &[u8],
        increments: Option<&[i32]>,
        out: &mut [Point],
    ) -> GpiResult<()>
    where
        'a: 'f,
    {
        let font = self.text_font(font)?;
        if out.len() < text.len() || increments.is_some_and(|dx| dx.len() < text.len()) {
            return Err(INVALID);
        }
        let advance = |i| increments.unwrap()[i];
        let end = font.layout(
            self.text_code_page(),
            self.text_baseline(font),
            self.char_direction(),
            TextLayout::Query,
            self.text_cell(font, increments.is_some())?,
            start,
            text,
            increments.map(|_| &advance as &dyn Fn(usize) -> i32),
            |i, p, _, _| {
                out[i] = p;
                Ok(())
            },
        )?;
        if let Some(point) = out.get_mut(text.len()) {
            *point = end;
        }
        Ok(())
    }

    pub fn query_char_string_pos<'f>(
        &self,
        font: impl Into<Option<&'f ImageFont<'f>>>,
        text: &[u8],
        increments: Option<&[i32]>,
        out: &mut [Point],
    ) -> GpiResult<()>
    where
        'a: 'f,
    {
        self.query_char_string_pos_at(self.position(), font, text, increments, out)
    }

    pub fn query_text_box<'f>(
        &self,
        font: impl Into<Option<&'f ImageFont<'f>>>,
        text: &[u8],
        out: &mut [Point],
    ) -> GpiResult<()>
    where
        'a: 'f,
    {
        let font = self.text_font(font)?;
        if out.len() > 5 {
            return Err(INVALID);
        }
        let direction = self.char_direction();
        let vertical = matches!(direction, crate::CHDIRN_TOPBOTTOM | crate::CHDIRN_BOTTOMTOP);
        let mut left = 0;
        let mut right = 0;
        let mut end = font.layout(
            self.text_code_page(),
            Point::new(1, 0),
            direction,
            TextLayout::Query,
            self.text_cell(font, false)?,
            Point::default(),
            text,
            None,
            |_, _, p, g| {
                if font.is_outline() {
                    return Ok(());
                }
                let x = p.x.checked_add(g.left).ok_or(INVALID)?;
                left = left.min(x);
                right = right.max(x.checked_add(i32::from(g.width)).ok_or(INVALID)?);
                if vertical {
                    right = right.max(g.advance);
                }
                Ok(())
            },
        )?;
        let (mut top, mut bottom) = if text.is_empty() {
            (0, 0)
        } else if font.is_outline() {
            let size = self.char_box()?;
            let height = i128::from(size.y);
            let em = i128::from(short(font.metrics, 76)) << 16;
            let scale = |position: i128| {
                let fixed = height * position;
                i32::try_from((fixed + fixed.signum() * (em / 2)) / em).map_err(|_| INVALID)
            };
            let descent = i128::from(short(font.metrics, 82));
            if vertical {
                right = i32::try_from((i64::from(size.x) + 0x8000) >> 16).map_err(|_| INVALID)?;
                let extent = text.len() as i128 * i128::from(font.line_height());
                if direction == crate::CHDIRN_TOPBOTTOM {
                    (0, scale(-extent - descent)?)
                } else {
                    (end.y, scale(-descent)?)
                }
            } else {
                (scale(i128::from(short(font.metrics, 80)))?, scale(-descent)?)
            }
        } else {
            let top = i32::from(short(font.header, 26) as i16);
            (top, top - i32::from(short(font.header, 16)))
        };
        if vertical {
            if font.is_outline() {
                end = Point::new(right, 0);
            } else {
                top = end.y.max(0);
                bottom = bottom.checked_add(end.y.min(0)).ok_or(INVALID)?;
            }
        }
        left = left.min(end.x);
        right = right.max(end.x);
        let mut points = [
            Point::new(left, top),
            Point::new(left, bottom),
            Point::new(right, top),
            Point::new(right, bottom),
            end,
        ];
        if font.is_outline() {
            let angle = self.text_baseline(font);
            let (x, y) = (i128::from(angle.x), i128::from(angle.y));
            let length = ((x * x + y * y) << 32).isqrt();
            let project = |value: i128| {
                let fixed = value << 16;
                i32::try_from((fixed + fixed.signum() * (length / 2)) / length).map_err(|_| INVALID)
            };
            for point in &mut points {
                let (u, v) = (i128::from(point.x), i128::from(point.y));
                *point = Point::new(project(x * u - y * v)?, project(y * u + x * v)?);
            }
        }
        out.copy_from_slice(&points[..out.len()]);
        Ok(())
    }

    pub fn char_string<'f>(
        &mut self,
        font: impl Into<Option<&'f ImageFont<'f>>>,
        text: &[u8],
    ) -> GpiResult<()>
    where
        'a: 'f,
    {
        self.char_string_at(self.position(), font, text)
    }

    pub fn char_string_at<'f>(
        &mut self,
        start: Point,
        font: impl Into<Option<&'f ImageFont<'f>>>,
        text: &[u8],
    ) -> GpiResult<()>
    where
        'a: 'f,
    {
        self.char_string_pos_at(start, font, text, 0, None, &[])
    }

    pub fn char_string_pos<'f>(
        &mut self,
        font: impl Into<Option<&'f ImageFont<'f>>>,
        text: &[u8],
        flags: u32,
        rect: Option<Rect>,
        increments: &[i32],
    ) -> GpiResult<()>
    where
        'a: 'f,
    {
        self.char_string_pos_at(self.position(), font, text, flags, rect, increments)
    }

    pub fn char_string_pos_at<'f>(
        &mut self,
        start: Point,
        font: impl Into<Option<&'f ImageFont<'f>>>,
        text: &[u8],
        flags: u32,
        rect: Option<Rect>,
        increments: &[i32],
    ) -> GpiResult<()>
    where
        'a: 'f,
    {
        let font = self.text_font(font)?;
        if flags & !(CHS_CLIP | CHS_VECTOR | CHS_OPAQUE | CHS_LEAVEPOS) != 0
            || flags & (CHS_CLIP | CHS_OPAQUE) != 0 && rect.is_none()
            || flags & CHS_VECTOR != 0 && increments.len() < text.len()
        {
            return Err(INVALID);
        }
        let advance = |i| increments[i];
        let advance = (flags & CHS_VECTOR != 0).then_some(&advance as &dyn Fn(usize) -> i32);
        self.draw_positioned_text(start, font, text, flags, rect, advance)
    }

    pub(crate) fn draw_positioned_text(
        &mut self,
        start: Point,
        font: &ImageFont<'_>,
        text: &[u8],
        flags: u32,
        rect: Option<Rect>,
        increments: Option<&dyn Fn(usize) -> i32>,
    ) -> GpiResult<()> {
        let (fg, bg, mix, back_mix) = self.character_paint();
        let fg = self.resolve(fg)?;
        let bg = self.resolve_background(bg)?;
        if self.surface.metafile_recorder().is_some() {
            let layout = font.layout(
                self.text_code_page(), self.text_baseline(font), self.char_direction(), TextLayout::Draw,
                self.text_cell(font, increments.is_some())?, start, text, increments, |_, _, _, _| Ok(()),
            )?;
            let mapping = if self.current_font().is_ok_and(|selected| core::ptr::eq(selected, font)) {
                self.metafile_font(self.char_set())?
            } else {
                let id = self.char_set();
                let binding = (id != 0).then(|| self.binding(id)).transpose()?;
                let name = binding.map_or([0; 8], |binding| binding.name);
                let code_page = binding.map_or(0, |binding| binding.code_page);
                Some((0, name, font.metafile_attributes(code_page)))
            };
            if let Some(recorder) = self.record_graphics()? {
                recorder.text(start, text, flags, rect, increments, mapping)?;
                self.replace_position(if flags & CHS_LEAVEPOS == 0 { layout } else { start });
                return Ok(());
            }
        }
        let ascent = i32::from(short(font.header, 26) as i16) - 1;
        if flags & CHS_OPAQUE != 0 && !self.dynamic_mix {
            let r = rect.unwrap();
            if !r.is_empty() {
                let world = [
                    Point::new(r.left, r.bottom),
                    Point::new(r.right, r.bottom),
                    Point::new(r.right, r.top),
                    Point::new(r.left, r.top),
                ];
                let mut corners = world;
                self.convert(
                    crate::transform::Space::World,
                    crate::transform::Space::Device,
                    &mut corners,
                )?;
                let polygon = corners.map(|p| dcpu32_gdi::Point::new(p.x, p.y));
                let region = dcpu32_gdi::Region::polygon(&polygon, dcpu32_gdi::FillMode::Alternate)
                    .map_err(|_| GpiError::CAPACITY)?;
                self.include_world_points(&world)?;
                let background = self.surface.pel_for(bg);
                for span in region.rectangles() {
                    self.clear_device_rect((*span).into(), background);
                }
            }
        }
        let clip = rect.filter(|_| flags & CHS_CLIP != 0);
        let measure_bounds = self.boundary_enabled && self.picking.is_none();
        let end = font.layout(
            self.text_code_page(),
            self.text_baseline(font),
            self.char_direction(),
            TextLayout::Draw,
            self.text_cell(font, increments.is_some())?,
            start,
            text,
            increments,
            |_, _, p, glyph| {
                if let Some(orders) = glyph.outline {
                    return self.draw_outline_glyph(p, font, orders, fg, mix, clip);
                }
                let top = p.y.checked_add(ascent).ok_or(INVALID)?;
                let left = p.x.checked_add(glyph.left).ok_or(INVALID)?;
                for row in 0..glyph.height {
                    for col in 0..glyph.width {
                        let foreground = glyph.pixel(col, row);
                        if foreground || back_mix != crate::MixMode::Leave {
                            let p = Point::new(
                                left.checked_add(i32::from(col)).ok_or(INVALID)?,
                                top.checked_sub(i32::from(row)).ok_or(INVALID)?,
                            );
                            if clip.is_none_or(|r| r.contains(p)) {
                                let (color, mode) = if foreground {
                                    (fg, mix)
                                } else {
                                    (bg, back_mix)
                                };
                                let device = self.to_device(p)?;
                                if measure_bounds && mode != crate::MixMode::Leave {
                                    self.include_world_points(&[p])?;
                                }
                                self.plot_mix(device, color, mode);
                            }
                        }
                    }
                }
                Ok(())
            },
        )?;
        self.set_position(if flags & CHS_LEAVEPOS != 0 {
            start
        } else {
            end
        })
    }
}
