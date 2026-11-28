//! Borrowed Windows 1.x FNT and NE FON resources.
//!
//! FNT 1.0 raster glyphs share a horizontal strip with one word-aligned
//! scanline per row. Stroke glyphs instead use relative coordinate pairs.

pub(crate) mod catalog;
mod driver_callback;

pub use driver_callback::DeviceFont;

use crate::Error;

/// Validate every strike in an NE module before publishing it to other processes.
pub fn font_module_count(module: &[u8]) -> Result<u32, Error> {
    Ok(validated_font_module(module)?.fonts().len() as u32)
}

fn validated_font_module(module: &[u8]) -> Result<Fon<'_>, Error> {
    let fon = Fon::parse(module).map_err(|_| Error::InvalidParameter)?;
    for resource in fon.fonts() {
        crate::text::Font::parse(resource.data)?;
    }
    Ok(fon)
}

pub const MAX_SESSION_FONTS: usize = 32;

/// A shared font present in a complete session catalog snapshot.
#[derive(Clone, Copy)]
pub enum SessionFont<'a> {
    Cached(u32),
    Module { id: u32, bytes: &'a [u8] },
}

impl SessionFont<'_> {
    pub(crate) fn id(self) -> u32 {
        match self {
            Self::Cached(id) | Self::Module { id, .. } => id,
        }
    }
}

const FNT_HEADER: usize = 117;
const RESOURCE_HEADER: usize = 8;
const RESOURCE_RECORD: usize = 12;
const RT_FONT: u16 = 0x8008;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FontError {
    InvalidFormat,
    Unsupported,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FontMetrics {
    pub point_size: u32,
    pub vertical_dpi: u32,
    pub horizontal_dpi: u32,
    pub ascent: u32,
    pub internal_leading: u32,
    pub external_leading: u32,
    pub italic: bool,
    pub underlined: bool,
    pub strike_out: bool,
    pub weight: u32,
    pub charset: u32,
    pub height: u32,
    pub pitch_and_family: u32,
    pub average_width: u32,
    pub max_width: u32,
    pub first_char: u32,
    pub last_char: u32,
    pub default_char: u32,
    pub break_char: u32,
}

/// Native layout of a Win16 logical font request. The face name is a
/// NUL-terminated sequence of at most 31 bytes.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(C)]
pub struct LogFont {
    pub height: i32,
    pub width: i32,
    pub escapement: i32,
    pub orientation: i32,
    pub weight: u32,
    pub italic: u32,
    pub underline: u32,
    pub strike_out: u32,
    pub charset: u32,
    pub output_precision: u32,
    pub clip_precision: u32,
    pub quality: u32,
    pub pitch_and_family: u32,
    pub face: [u8; 32],
}

impl LogFont {
    pub const OUT_DEFAULT_PRECIS: u32 = 0;
    pub const OUT_STRING_PRECIS: u32 = 1;
    pub const OUT_CHARACTER_PRECIS: u32 = 2;
    pub const OUT_STROKE_PRECIS: u32 = 3;
    pub const DEFAULT_QUALITY: u32 = 0;
    pub const DRAFT_QUALITY: u32 = 1;
    pub const PROOF_QUALITY: u32 = 2;

    pub(crate) fn fields(self) -> [u32; 13] {
        [
            self.height as u32,
            self.width as u32,
            self.escapement as u32,
            self.orientation as u32,
            self.weight,
            self.italic,
            self.underline,
            self.strike_out,
            self.charset,
            self.output_precision,
            self.clip_precision,
            self.quality,
            self.pitch_and_family,
        ]
    }

    pub(crate) fn from_fields(fields: [u32; 13], face: [u8; 32]) -> Self {
        let [height, width, escapement, orientation, weight, italic, underline, strike_out, charset, output_precision, clip_precision, quality, pitch_and_family] =
            fields;
        Self {
            height: height as i32,
            width: width as i32,
            escapement: escapement as i32,
            orientation: orientation as i32,
            weight,
            italic,
            underline,
            strike_out,
            charset,
            output_precision,
            clip_precision,
            quality,
            pitch_and_family,
            face,
        }
    }

    pub fn with_face(mut self, name: &[u8]) -> Result<Self, Error> {
        if name.len() >= self.face.len() || name.contains(&0) {
            return Err(Error::InvalidParameter);
        }
        self.face = [0; 32];
        self.face[..name.len()].copy_from_slice(name);
        Ok(self)
    }

    pub fn face_name(&self) -> &[u8] {
        let length = self
            .face
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(self.face.len());
        &self.face[..length]
    }

    pub(crate) fn validate(&self) -> Result<(), Error> {
        if self.weight > 1000
            || self.charset > 255
            || self.output_precision > Self::OUT_STROKE_PRECIS
            || self.clip_precision > 2
            || self.quality > Self::PROOF_QUALITY
            || self.pitch_and_family & !0xf3 != 0
            || self.pitch_and_family & 3 == 3
            || self.pitch_and_family & 0xf0 > 0x50
            || !self.face.contains(&0)
        {
            return Err(Error::InvalidParameter);
        }
        Ok(())
    }

    pub(crate) fn from_physical(face: &[u8], metrics: FontMetrics) -> Self {
        let mut result = Self {
            height: metrics.height as i32,
            width: metrics.average_width as i32,
            weight: metrics.weight,
            italic: u32::from(metrics.italic),
            underline: u32::from(metrics.underlined),
            strike_out: u32::from(metrics.strike_out),
            charset: metrics.charset,
            pitch_and_family: (metrics.pitch_and_family & 0xf0)
                | (1 + (metrics.pitch_and_family & 1)),
            ..Self::default()
        };
        let length = face.len().min(result.face.len() - 1);
        result.face[..length].copy_from_slice(&face[..length]);
        result
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum FontType {
    Stroke = 0,
    Raster = 1,
}

/// Win16 stock font indexes. The non-device requests describe CD-MAGDA
/// Hercules, as initialized from the OEM DISPLAY driver's font resource.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum StockFont {
    OemFixed = 10,
    AnsiFixed = 11,
    AnsiVariable = 12,
    System = 13,
    DeviceDefault = 14,
}

impl StockFont {
    pub(crate) const fn from_index(index: u32) -> Option<Self> {
        match index {
            10 => Some(Self::OemFixed),
            11 => Some(Self::AnsiFixed),
            12 => Some(Self::AnsiVariable),
            13 => Some(Self::System),
            14 => Some(Self::DeviceDefault),
            _ => None,
        }
    }

    pub(crate) const fn offset(self) -> usize {
        (self as u32 - Self::OemFixed as u32) as usize
    }

    pub(crate) fn request(self) -> LogFont {
        let (face, height, width, charset, pitch) = match self {
            Self::OemFixed => (b"Terminal".as_slice(), 12, 8, 255, 1),
            Self::AnsiFixed => (b"Courier".as_slice(), 12, 9, 0, 1),
            Self::AnsiVariable => (b"Helv".as_slice(), 12, 9, 0, 2),
            Self::System => (b"System".as_slice(), 15, 8, 0, 1),
            Self::DeviceDefault => return LogFont::default(),
        };
        let mut request = LogFont {
            height,
            width,
            charset,
            clip_precision: 2,
            quality: LogFont::PROOF_QUALITY,
            pitch_and_family: pitch,
            ..LogFont::default()
        };
        request.face[..face.len()].copy_from_slice(face);
        request
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FontResource<'a> {
    /// Integer resource ID. A name in the NE string table has no integer ID.
    pub id: Option<u32>,
    /// Resource bytes including any alignment padding following the FNT.
    pub data: &'a [u8],
}

#[derive(Clone, Copy, Debug)]
pub struct Fon<'a> {
    file: &'a [u8],
    records: &'a [u8],
    unit: usize,
}

impl<'a> Fon<'a> {
    pub fn parse(file: &'a [u8]) -> Result<Self, FontError> {
        if file.get(..2) != Some(b"MZ") || file.len() < 0x40 {
            return Err(FontError::InvalidFormat);
        }
        let ne_offset = dword(file, 0x3c) as usize;
        let ne = file.get(ne_offset..).ok_or(FontError::InvalidFormat)?;
        if ne.get(..2) != Some(b"NE") || ne.len() < 0x28 || ne_offset < 0x40 {
            return Err(FontError::InvalidFormat);
        }
        let start = usize::from(word(ne, 0x24));
        let end = usize::from(word(ne, 0x26));
        if start == end {
            return Ok(Self {
                file,
                records: &[],
                unit: 1,
            });
        }
        let table = ne.get(start..end).ok_or(FontError::InvalidFormat)?;
        if start < 0x28 || table.len() < 4 {
            return Err(FontError::InvalidFormat);
        }
        let shift = u32::from(word(table, 0));
        if shift >= 32 {
            return Err(FontError::InvalidFormat);
        }
        let unit = 1usize << shift;
        let mut remaining = &table[2..];
        let mut font_records = None;
        loop {
            if remaining.len() < 2 {
                return Err(FontError::InvalidFormat);
            }
            let kind = word(remaining, 0);
            if kind == 0 {
                break;
            }
            if remaining.len() < RESOURCE_HEADER {
                return Err(FontError::InvalidFormat);
            }
            let count = usize::from(word(remaining, 2));
            let (records, rest) = remaining[RESOURCE_HEADER..]
                .split_at_checked(count * RESOURCE_RECORD)
                .ok_or(FontError::InvalidFormat)?;
            if kind == RT_FONT {
                if font_records.replace(records).is_some() {
                    return Err(FontError::InvalidFormat);
                }
                for record in records.chunks_exact(RESOURCE_RECORD) {
                    let offset = usize::from(word(record, 0))
                        .checked_mul(unit)
                        .ok_or(FontError::InvalidFormat)?;
                    let length = usize::from(word(record, 2))
                        .checked_mul(unit)
                        .ok_or(FontError::InvalidFormat)?;
                    let end = offset.checked_add(length).ok_or(FontError::InvalidFormat)?;
                    if end > file.len() {
                        return Err(FontError::InvalidFormat);
                    }
                }
            }
            remaining = rest;
        }
        Ok(Self {
            file,
            records: font_records.unwrap_or(&[]),
            unit,
        })
    }

    pub fn fonts(&self) -> impl ExactSizeIterator<Item = FontResource<'a>> + 'a {
        let file = self.file;
        let unit = self.unit;
        self.records
            .chunks_exact(RESOURCE_RECORD)
            .map(move |record| {
                // Font resource extents were checked when parsing the table.
                let offset = usize::from(word(record, 0)) * unit;
                let length = usize::from(word(record, 2)) * unit;
                let id = word(record, 6);
                FontResource {
                    id: (id & 0x8000 != 0).then_some(u32::from(id & 0x7fff)),
                    data: &file[offset..offset + length],
                }
            })
    }

    pub fn font(&self, id: u32) -> Option<FontResource<'a>> {
        self.fonts().find(|resource| resource.id == Some(id))
    }
}

#[derive(Clone, Copy, Debug)]
struct Header<'a> {
    file: &'a [u8],
    face: &'a [u8],
    metrics: FontMetrics,
    fixed_width: u32,
    bits_offset: usize,
    vector: bool,
}

impl<'a> Header<'a> {
    fn parse(data: &'a [u8]) -> Result<Self, FontError> {
        if data.len() < 6 {
            return Err(FontError::InvalidFormat);
        }
        if word(data, 0) != 0x0100 {
            return Err(FontError::Unsupported);
        }
        let file = data
            .get(..dword(data, 2) as usize)
            .filter(|file| file.len() >= FNT_HEADER)
            .ok_or(FontError::InvalidFormat)?;
        let kind = word(file, 66);
        // External bitmaps and device-resident fonts require a device driver.
        if kind & 0x0084 != 0 {
            return Err(FontError::Unsupported);
        }
        if kind & 0x0002 != 0 {
            return Err(FontError::InvalidFormat);
        }
        let bits_offset = dword(file, 113) as usize;
        let face_offset = dword(file, 105) as usize;
        if bits_offset < FNT_HEADER
            || bits_offset > file.len()
            || bits_offset % 2 != 0
            || face_offset < FNT_HEADER
        {
            return Err(FontError::InvalidFormat);
        }
        let face = file.get(face_offset..).ok_or(FontError::InvalidFormat)?;
        let face_end = face
            .iter()
            .position(|&byte| byte == 0)
            .ok_or(FontError::InvalidFormat)?;
        let first_char = u32::from(file[95]);
        let last_char = u32::from(file[96]);
        let default_char = first_char + u32::from(file[97]);
        let break_char = first_char + u32::from(file[98]);
        let height = u32::from(word(file, 88));
        if first_char > last_char
            || default_char > last_char
            || break_char > last_char
            || height == 0
        {
            return Err(FontError::InvalidFormat);
        }

        Ok(Self {
            file,
            face: &face[..face_end],
            fixed_width: u32::from(word(file, 86)),
            bits_offset,
            vector: kind & 1 != 0,
            metrics: FontMetrics {
                point_size: u32::from(word(file, 68)),
                vertical_dpi: u32::from(word(file, 70)),
                horizontal_dpi: u32::from(word(file, 72)),
                ascent: u32::from(word(file, 74)),
                internal_leading: u32::from(word(file, 76)),
                external_leading: u32::from(word(file, 78)),
                italic: file[80] & 1 != 0,
                underlined: file[81] & 1 != 0,
                strike_out: file[82] & 1 != 0,
                weight: u32::from(word(file, 83)),
                charset: u32::from(file[85]),
                height,
                pitch_and_family: u32::from(file[90]),
                average_width: u32::from(word(file, 91)),
                max_width: u32::from(word(file, 93)),
                first_char,
                last_char,
                default_char,
                break_char,
            },
        })
    }

    fn count(&self) -> usize {
        (self.metrics.last_char - self.metrics.first_char + 1) as usize
    }

    fn glyph_index(&self, character: u32) -> usize {
        let character = if (self.metrics.first_char..=self.metrics.last_char).contains(&character) {
            character
        } else {
            self.metrics.default_char
        };
        (character - self.metrics.first_char) as usize
    }

    /// Both raster and stroke tables end with a sentinel entry.
    fn offsets(&self, entry_size: usize) -> Result<&'a [u8], FontError> {
        let end = FNT_HEADER + (self.count() + 1) * entry_size;
        let face_offset = dword(self.file, 105) as usize;
        if end > self.bits_offset || end > face_offset {
            return Err(FontError::InvalidFormat);
        }
        Ok(&self.file[FNT_HEADER..end])
    }
}

#[derive(Clone, Copy, Debug)]
pub struct RasterFont<'a> {
    header: Header<'a>,
    rows: &'a [u8],
    offsets: &'a [u8],
    stride: usize,
}

impl<'a> RasterFont<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self, FontError> {
        let header = Header::parse(bytes)?;
        if header.vector {
            return Err(FontError::Unsupported);
        }
        let stride = usize::from(word(header.file, 99));
        if stride == 0 || stride % 2 != 0 {
            return Err(FontError::InvalidFormat);
        }
        let len = stride
            .checked_mul(header.metrics.height as usize)
            .ok_or(FontError::InvalidFormat)?;
        let end = header
            .bits_offset
            .checked_add(len)
            .ok_or(FontError::InvalidFormat)?;
        if end > header.file.len() {
            // Some 1.x fonts place their face name before the bitmap and
            // omit its one-byte alignment pad from dfSize.
            let name_end = dword(header.file, 105) as usize + header.face.len() + 1;
            if name_end != header.bits_offset - 1 || end - header.file.len() != 1 {
                return Err(FontError::InvalidFormat);
            }
        }
        let rows = bytes
            .get(header.bits_offset..end)
            .ok_or(FontError::InvalidFormat)?;
        let offsets = if header.fixed_width == 0 {
            let offsets = header.offsets(2)?;
            checked_offsets(offsets, 2, stride * 8)?;
            offsets
        } else {
            if header.fixed_width as usize * header.count() > stride * 8 {
                return Err(FontError::InvalidFormat);
            }
            &[]
        };
        Ok(Self {
            header,
            rows,
            offsets,
            stride,
        })
    }

    pub fn metrics(&self) -> FontMetrics {
        self.header.metrics
    }

    pub fn face_name(&self) -> &'a [u8] {
        self.header.face
    }

    /// Select a character from the font's byte repertoire or use its fallback.
    pub fn glyph(&self, character: u32) -> RasterGlyph<'a> {
        let index = self.header.glyph_index(character);
        let (start, width) = if self.offsets.is_empty() {
            let width = self.header.fixed_width;
            (index as u32 * width, width)
        } else {
            let start = u32::from(word(self.offsets, index * 2));
            let end = u32::from(word(self.offsets, (index + 1) * 2));
            (start, end - start)
        };
        RasterGlyph {
            rows: self.rows,
            stride: self.stride,
            start,
            width,
            height: self.header.metrics.height,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct RasterGlyph<'a> {
    rows: &'a [u8],
    stride: usize,
    start: u32,
    width: u32,
    height: u32,
}

impl RasterGlyph<'_> {
    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn pixel(&self, x: u32, y: u32) -> bool {
        if x >= self.width || y >= self.height {
            return false;
        }
        let bit = self.start + x;
        self.rows[y as usize * self.stride + (bit / 8) as usize] & (0x80 >> (bit % 8)) != 0
    }
}

#[derive(Clone, Copy, Debug)]
pub struct StrokeFont<'a> {
    header: Header<'a>,
    offsets: &'a [u8],
    data: &'a [u8],
    entry_size: usize,
    coordinate_size: usize,
}

impl<'a> StrokeFont<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self, FontError> {
        let header = Header::parse(bytes)?;
        if !header.vector {
            return Err(FontError::Unsupported);
        }
        let entry_size = if header.fixed_width == 0 { 4 } else { 2 };
        let offsets = header.offsets(entry_size)?;
        let data = &header.file[header.bits_offset..];
        checked_offsets(offsets, entry_size, data.len())?;
        let coordinate_size = if header.metrics.height > 128 || header.metrics.max_width > 128 {
            2
        } else {
            1
        };
        let font = Self {
            header,
            offsets,
            data,
            entry_size,
            coordinate_size,
        };
        for index in 0..font.header.count() {
            check_strokes(font.glyph_data(index), coordinate_size)?;
        }
        Ok(font)
    }

    pub fn metrics(&self) -> FontMetrics {
        self.header.metrics
    }

    pub fn face_name(&self) -> &'a [u8] {
        self.header.face
    }

    pub fn glyph(&self, character: u32) -> StrokeGlyph<'a> {
        let index = self.header.glyph_index(character);
        let width = if self.entry_size == 4 {
            u32::from(word(self.offsets, index * self.entry_size + 2))
        } else {
            self.header.fixed_width
        };
        StrokeGlyph {
            width,
            data: self.glyph_data(index),
            coordinate_size: self.coordinate_size,
        }
    }

    fn glyph_data(&self, index: usize) -> &'a [u8] {
        let start = usize::from(word(self.offsets, index * self.entry_size));
        let end = usize::from(word(self.offsets, (index + 1) * self.entry_size));
        &self.data[start..end]
    }
}

/// The next line endpoint or pen-up move in coordinates relative to the cell.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Stroke {
    pub x: i32,
    pub y: i32,
    pub draw: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct StrokeGlyph<'a> {
    width: u32,
    data: &'a [u8],
    coordinate_size: usize,
}

impl<'a> StrokeGlyph<'a> {
    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn strokes(&self) -> impl Iterator<Item = Stroke> + 'a {
        let mut remaining = self.data;
        let size = self.coordinate_size;
        let mut x = 0;
        let mut y = 0;
        core::iter::from_fn(move || {
            if remaining.is_empty() {
                return None;
            }
            let draw = !pen_up(remaining, size);
            if !draw {
                remaining = &remaining[size..];
            }
            x += coordinate(remaining, size);
            y += coordinate(&remaining[size..], size);
            remaining = &remaining[2 * size..];
            Some(Stroke { x, y, draw })
        })
    }
}

fn checked_offsets(offsets: &[u8], stride: usize, limit: usize) -> Result<(), FontError> {
    let mut previous = 0;
    for entry in offsets.chunks_exact(stride) {
        let offset = usize::from(word(entry, 0));
        if offset < previous || offset > limit {
            return Err(FontError::InvalidFormat);
        }
        previous = offset;
    }
    Ok(())
}

fn check_strokes(mut data: &[u8], size: usize) -> Result<(), FontError> {
    while !data.is_empty() {
        if data.len() < size {
            return Err(FontError::InvalidFormat);
        }
        let length = (2 + usize::from(pen_up(data, size))) * size;
        data = data.get(length..).ok_or(FontError::InvalidFormat)?;
    }
    Ok(())
}

fn coordinate(data: &[u8], size: usize) -> i32 {
    if size == 1 {
        i32::from(data[0] as i8)
    } else {
        i32::from(word(data, 0) as i16)
    }
}

fn pen_up(data: &[u8], size: usize) -> bool {
    if size == 1 {
        data[0] == 0x80
    } else {
        word(data, 0) == 0x8000
    }
}

fn word(data: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([data[offset], data[offset + 1]])
}

fn dword(data: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(bytes: &mut [u8], kind: u16, fixed: u16, height: u16, bits: u32, face: u32) {
        let length = bytes.len() as u32;
        bytes[2..6].copy_from_slice(&length.to_le_bytes());
        bytes[105..109].copy_from_slice(&face.to_le_bytes());
        bytes[113..117].copy_from_slice(&bits.to_le_bytes());
        for (offset, value) in [(0, 0x0100), (66, kind), (74, 2), (86, fixed), (88, height)] {
            put_word(bytes, offset, value);
        }
        bytes[95..99].copy_from_slice(&[b'A', b'B', 1, 0]);
        bytes[face as usize..face as usize + 5].copy_from_slice(b"Test\0");
    }

    fn put_word(bytes: &mut [u8], offset: usize, value: u16) {
        bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
    }

    fn fixture_raster(fixed: u16) -> [u8; 135] {
        let mut bytes = [0; 135];
        header(&mut bytes, 0, fixed, 2, 124, 130);
        put_word(&mut bytes, 99, 2);
        if fixed == 0 {
            put_word(&mut bytes, 119, 3);
            put_word(&mut bytes, 121, 10);
        }
        // The two characters share each row. Both 5- and 7-bit glyphs cross
        // a byte boundary, exercising offsets measured in bits.
        bytes[124..128].copy_from_slice(&[0xa9, 0x80, 0x57, 0x40]);
        bytes
    }

    #[test]
    fn packed_fixed_width_and_fallback() {
        let bytes = fixture_raster(5);
        let font = RasterFont::parse(&bytes).unwrap();
        assert_eq!(font.face_name(), b"Test");
        assert_eq!(font.metrics().default_char, u32::from(b'B'));
        assert_eq!(font.metrics().break_char, u32::from(b'A'));
        let a = font.glyph(u32::from(b'A'));
        assert_eq!((a.width(), a.height()), (5, 2));
        assert_eq!(
            core::array::from_fn(|x| a.pixel(x as u32, 0)),
            [true, false, true, false, true]
        );
        let fallback = font.glyph(0x1_0000);
        assert_eq!(
            core::array::from_fn(|x| fallback.pixel(x as u32, 1)),
            [true, true, true, false, true]
        );
        assert!(!fallback.pixel(5, 0));
        assert!(!fallback.pixel(0, u32::MAX));
    }

    #[test]
    fn proportional_width_uses_sentinel() {
        let bytes = fixture_raster(0);
        let font = RasterFont::parse(&bytes).unwrap();
        let b = font.glyph(u32::from(b'B'));
        assert_eq!(font.glyph(u32::from(b'A')).width(), 3);
        assert_eq!(b.width(), 7);
        assert_eq!(
            core::array::from_fn(|x| b.pixel(x as u32, 0)),
            [false, true, false, false, true, true, false]
        );
    }

    #[test]
    fn bad_bitmap_offsets_and_declared_size_fail() {
        let mut bad = fixture_raster(0);
        put_word(&mut bad, 121, 17);
        assert_eq!(
            RasterFont::parse(&bad).unwrap_err(),
            FontError::InvalidFormat
        );
        put_word(&mut bad, 121, 2);
        assert_eq!(
            RasterFont::parse(&bad).unwrap_err(),
            FontError::InvalidFormat
        );

        let mut bad = fixture_raster(10);
        assert_eq!(
            RasterFont::parse(&bad).unwrap_err(),
            FontError::InvalidFormat
        );
        put_word(&mut bad, 86, 5);
        bad[2..6].copy_from_slice(&127u32.to_le_bytes());
        assert_eq!(
            RasterFont::parse(&bad).unwrap_err(),
            FontError::InvalidFormat
        );
        put_word(&mut bad, 0, 0x0200);
        assert_eq!(RasterFont::parse(&bad).unwrap_err(), FontError::Unsupported);
    }

    #[test]
    fn face_alignment_pad_may_be_excluded_from_df_size() {
        let mut bytes = [0; 126];
        header(&mut bytes, 0, 8, 1, 124, 117);
        bytes[121] = b'X';
        bytes[2..6].copy_from_slice(&125u32.to_le_bytes());
        put_word(&mut bytes, 99, 2);
        bytes[125] = 0x01;

        let font = RasterFont::parse(&bytes).unwrap();
        assert_eq!(font.face_name(), b"TestX");
        assert!(font.glyph(u32::from(b'B')).pixel(7, 0));
        assert_eq!(
            RasterFont::parse(&bytes[..125]).unwrap_err(),
            FontError::InvalidFormat
        );
    }

    #[test]
    fn font_resources_check_table_and_resource_bounds() {
        let mut fon = [0; 496];
        fon[..2].copy_from_slice(b"MZ");
        fon[0x3c] = 0x40;
        fon[0x40..0x42].copy_from_slice(b"NE");
        put_word(&mut fon, 0x64, 0x40);
        put_word(&mut fon, 0x66, 0x64);
        put_word(&mut fon, 128, 4);
        put_word(&mut fon, 130, RT_FONT);
        put_word(&mut fon, 132, 2);
        put_word(&mut fon, 138, 13);
        put_word(&mut fon, 140, 9);
        put_word(&mut fon, 144, 0x8007);
        put_word(&mut fon, 150, 22);
        put_word(&mut fon, 152, 9);
        put_word(&mut fon, 156, 0x0024);
        fon[208..343].copy_from_slice(&fixture_raster(5));

        let fonts = Fon::parse(&fon).unwrap();
        assert_eq!(fonts.fonts().len(), 2);
        assert_eq!(fonts.fonts().last().unwrap().id, None);
        let resource = fonts.font(7).unwrap();
        assert_eq!(resource.data.len(), 144);
        assert_eq!(
            RasterFont::parse(resource.data).unwrap().face_name(),
            b"Test"
        );
        assert!(fonts.font(8).is_none());

        assert_eq!(
            Fon::parse(&fon[..495]).unwrap_err(),
            FontError::InvalidFormat
        );
        put_word(&mut fon, 132, 3);
        assert_eq!(Fon::parse(&fon).unwrap_err(), FontError::InvalidFormat);
    }

    #[test]
    fn strokes_decode_pen_up_signed_coordinates_and_empty_glyphs() {
        let mut bytes = [0; 143];
        header(&mut bytes, 1, 0, 20, 132, 138);
        put_word(&mut bytes, 119, 8);
        put_word(&mut bytes, 121, 5);
        put_word(&mut bytes, 123, 3);
        put_word(&mut bytes, 125, 5);
        bytes[132..137].copy_from_slice(&[0x80, 2, 3, 0xff, 1]);
        let font = StrokeFont::parse(&bytes).unwrap();
        let a = font.glyph(u32::from(b'A'));
        assert_eq!(a.width(), 8);
        let mut strokes = a.strokes();
        assert_eq!(
            [strokes.next(), strokes.next(), strokes.next()],
            [
                Some(Stroke {
                    x: 2,
                    y: 3,
                    draw: false
                }),
                Some(Stroke {
                    x: 1,
                    y: 4,
                    draw: true
                }),
                None
            ]
        );
        assert_eq!(font.glyph(u32::from(b'B')).strokes().count(), 0);
        assert_eq!(
            RasterFont::parse(&bytes).unwrap_err(),
            FontError::Unsupported
        );
        drop(strokes);
        put_word(&mut bytes, 121, 4);
        assert_eq!(
            StrokeFont::parse(&bytes).unwrap_err(),
            FontError::InvalidFormat
        );
    }

    #[test]
    fn stroke_fonts_use_words_when_the_grid_is_wide() {
        let mut bytes = [0; 149];
        header(&mut bytes, 1, 169, 130, 124, 144);
        put_word(&mut bytes, 119, 10);
        put_word(&mut bytes, 121, 10);
        for (index, value) in [0x8000, 140, 115, (-300i16) as u16, 7]
            .iter()
            .copied()
            .enumerate()
        {
            put_word(&mut bytes, 124 + index * 2, value);
        }
        let font = StrokeFont::parse(&bytes).unwrap();
        let a = font.glyph(u32::from(b'A'));
        assert_eq!(a.width(), 169);
        assert_eq!(
            a.strokes().last(),
            Some(Stroke {
                x: -160,
                y: 122,
                draw: true
            })
        );
    }
}
