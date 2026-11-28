//! Decoder for the metafile stream in the Windows 1.01 CompuData OEM GDI.
//!
//! The 14-byte prefix and the 16-bit record lengths come from GDI.EXE segment
//! 13 at 0x02c6, 0x0380 and 0x0981. Later WMF uses different framing.

pub use super::legacy_region::RegionObject;
pub use super::legacy_transfer::Transfer;
use super::legacy_transfer::{BIT_BLT, STRETCH_BLT};
use crate::font::LogFont;
use crate::surface::Planar;
use crate::{
    BackgroundMode, BrushStyle, ColorRef, FillMode, LogBrush, LogPen, MapMode, PenStyle, Point,
    Rect, RelAbs, Rop2, Rop3, StretchBltMode,
};

const HEADER_BYTES: usize = 14;
const RECORD_HEADER_WORDS: u16 = 2;
const RECORD_HEADER_BYTES: usize = 4;
const STREAM_WORD_BIAS: usize = 2;
const MEMORY_PADDING_BYTES: usize = STREAM_WORD_BIAS * 2;
const MAX_STREAM_BYTES: usize = (u16::MAX as usize - STREAM_WORD_BIAS) * 2;
const CREATE_FONT_INDIRECT: u16 = 0x02fb;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Origin {
    Memory,
    Disk,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Header {
    pub origin: Origin,
    pub stream_words_with_bias: u16,
    pub object_count: u16,
    pub max_record_words: u16,
    pub unknown_word: u16,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidHeader,
    InvalidOrigin,
    MissingEnd,
    TruncatedRecord,
    InvalidRecordLength,
    InvalidEnd,
    InvalidStreamLength,
    InvalidMaxRecordLength,
    InvalidPadding,
    InvalidCommandLength,
    InvalidBackgroundMode,
    InvalidDrawingMode,
    InvalidRegion,
    InvalidObject,
    InvalidObjectReference,
    InvalidRasterOperation,
    InvalidRasterBitmap,
    InvalidStretchMode,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Metafile<'a> {
    header: Header,
    records: &'a [u8],
}

impl<'a> Metafile<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self, Error> {
        let (prefix, stream) = bytes
            .split_at_checked(HEADER_BYTES)
            .ok_or(Error::InvalidHeader)?;
        let origin = match word(prefix, 0) {
            1 => Origin::Memory,
            2 => Origin::Disk,
            _ => return Err(Error::InvalidOrigin),
        };
        if word(prefix, 2) != 5 || word(prefix, 4) != 0 {
            return Err(Error::InvalidHeader);
        }
        if stream.len() > MAX_STREAM_BYTES + MEMORY_PADDING_BYTES {
            return Err(Error::InvalidStreamLength);
        }
        let header = Header {
            origin,
            stream_words_with_bias: word(prefix, 6),
            object_count: word(prefix, 8),
            max_record_words: word(prefix, 10),
            unknown_word: word(prefix, 12),
        };

        let mut cursor = stream;
        let mut max_record_words = 0;
        while !cursor.is_empty() {
            let record_start = stream.len() - cursor.len();
            let (record, tail) = take_record(cursor)?;
            max_record_words = max_record_words.max(record.length_words);
            if record.function == 0 {
                if record.length_words != RECORD_HEADER_WORDS {
                    return Err(Error::InvalidEnd);
                }
                // The OEM starts this header field at two words before recording.
                let stream_words = (stream.len() - tail.len()) / 2;
                if stream_words + STREAM_WORD_BIAS != usize::from(header.stream_words_with_bias) {
                    return Err(Error::InvalidStreamLength);
                }
                if max_record_words != header.max_record_words {
                    return Err(Error::InvalidMaxRecordLength);
                }
                // The OEM memory allocation includes the two-word bias past EOF.
                if !(tail.is_empty()
                    || origin == Origin::Memory && tail.len() == MEMORY_PADDING_BYTES)
                {
                    return Err(Error::InvalidPadding);
                }
                return Ok(Self {
                    header,
                    records: &stream[..record_start],
                });
            }
            cursor = tail;
        }
        Err(Error::MissingEnd)
    }

    pub fn header(self) -> Header {
        self.header
    }

    /// Iterate over the records before EOF. Their payloads borrow the input.
    pub fn records(self) -> impl Iterator<Item = Record<'a>> + 'a {
        let mut remaining = self.records;
        core::iter::from_fn(move || {
            let (record, tail) = take_record(remaining).ok()?;
            remaining = tail;
            Some(record)
        })
    }

    pub(super) fn definition(self, slot: u16, defined: usize) -> Result<Definition<'a>, Error> {
        if usize::from(slot) >= defined {
            return Err(Error::InvalidObjectReference);
        }
        // The OEM table assigns a monotonically increasing zero-based slot
        // to each definition. Keep the definitions borrowed from the stream.
        self.records()
            .filter(|record| {
                matches!(
                    record.function(),
                    0x01f9 | 0x02fa | CREATE_FONT_INDIRECT | 0x02fc | 0x06ff
                )
            })
            .nth(usize::from(slot))
            .ok_or(Error::InvalidObjectReference)?
            .definition()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Record<'a> {
    length_words: u16,
    function: u16,
    parameters: &'a [u8],
}

impl<'a> Record<'a> {
    pub fn length_words(self) -> u16 {
        self.length_words
    }

    pub fn function(self) -> u16 {
        self.function
    }

    pub fn parameters(self) -> &'a [u8] {
        self.parameters
    }

    pub fn parameter_word(self, index: usize) -> Option<u16> {
        let bytes = self.parameters.chunks_exact(2).nth(index)?;
        Some(word(bytes, 0))
    }

    /// Decode a supported command. An opaque record has no decoded command.
    pub fn command(self) -> Result<Option<Command<'a>>, Error> {
        let command = match self.function {
            0x0214 => {
                let [y, x] = self.signed_parameters()?;
                Command::MoveTo(Point::new(x, y))
            }
            0x0213 => {
                let [y, x] = self.signed_parameters()?;
                Command::LineTo(Point::new(x, y))
            }
            0x0418 | 0x041b => {
                let [bottom, right, top, left] = self.signed_parameters()?;
                let rect = Rect::new(left, top, right, bottom);
                if self.function == 0x0418 {
                    Command::Ellipse(rect)
                } else {
                    Command::Rectangle(rect)
                }
            }
            0x0817 | 0x081a => {
                let [ey, ex, sy, sx, bottom, right, top, left] = self.signed_parameters()?;
                let rect = Rect::new(left, top, right, bottom);
                let (start, end) = (Point::new(sx, sy), Point::new(ex, ey));
                if self.function == 0x0817 {
                    Command::Arc(rect, start, end)
                } else {
                    Command::Pie(rect, start, end)
                }
            }
            0x061c => {
                let [height, width, bottom, right, top, left] = self.signed_parameters()?;
                Command::RoundRect(
                    Rect::new(left, top, right, bottom),
                    Point::new(width, height),
                )
            }
            0x061d => {
                let [low, high, height, width, y, x] = self.words()?;
                let rop = Rop3::new(u32::from(low) | u32::from(high) << 16)
                    .map_err(|_| Error::InvalidRasterOperation)?;
                if rop.uses_source() {
                    return Err(Error::InvalidRasterOperation);
                }
                let [x, y, width, height] =
                    [x, y, width, height].map(|word| i32::from(word as i16));
                Command::PatBlt(Rect::new(x, y, x + width, y + height), rop)
            }
            0x0419 | 0x041f => {
                let [low, high, y, x] = self.words()?;
                let point = Point::new(i32::from(x as i16), i32::from(y as i16));
                if self.function == 0x0419 {
                    Command::FloodFill(point, color(low, high))
                } else {
                    Command::SetPixel(point, color(low, high))
                }
            }
            0x001e => {
                self.signed_parameters::<0>()?;
                Command::SaveDc
            }
            0x0127 => {
                let [level] = self.signed_parameters()?;
                Command::RestoreDc(level)
            }
            0x0102 => {
                let [mode] = self.signed_parameters()?;
                Command::SetBkMode(match mode {
                    1 => BackgroundMode::Transparent,
                    2 => BackgroundMode::Opaque,
                    _ => return Err(Error::InvalidBackgroundMode),
                })
            }
            0x0201 | 0x0209 => {
                let [low, high] = self.words()?;
                if self.function == 0x0201 {
                    Command::SetBkColor(color(low, high))
                } else {
                    Command::SetTextColor(color(low, high))
                }
            }
            0x0103..=0x0106 => {
                let mode = u32::from(self.words::<1>()?[0]);
                let invalid = |_| Error::InvalidDrawingMode;
                match self.function {
                    0x0103 => Command::SetMapMode(MapMode::from_code(mode).map_err(invalid)?),
                    0x0104 => Command::SetRop2(Rop2::new(mode).map_err(invalid)?),
                    0x0105 => Command::SetRelAbs(RelAbs::from_code(mode).map_err(invalid)?),
                    _ => Command::SetPolyFillMode(FillMode::from_code(mode).map_err(invalid)?),
                }
            }
            0x020b..=0x020f | 0x0211 => {
                let [y, x] = self.signed_parameters()?;
                let value = Point::new(x, y);
                match self.function {
                    0x020b => Command::SetWindowOrigin(value),
                    0x020c => Command::SetWindowExtent(value),
                    0x020d => Command::SetViewportOrigin(value),
                    0x020e => Command::SetViewportExtent(value),
                    0x020f => Command::OffsetWindowOrigin(value),
                    _ => Command::OffsetViewportOrigin(value),
                }
            }
            0x0400 | 0x0410 | 0x0412 => {
                // CompuData records ScaleWindowExt as 0400. OEM playback
                // also accepts 0410 through the GDI export at ordinal 16.
                let [y_den, y_num, x_den, x_num] = self.signed_parameters()?;
                let num = Point::new(x_num, y_num);
                let den = Point::new(x_den, y_den);
                if self.function == 0x0412 {
                    Command::ScaleViewportExtent(num, den)
                } else {
                    Command::ScaleWindowExtent(num, den)
                }
            }
            0x0107 => Command::SetStretchMode(match self.words::<1>()?[0] {
                1 => StretchBltMode::BlackOnWhite,
                2 => StretchBltMode::WhiteOnBlack,
                3 => StretchBltMode::ColorOnColor,
                _ => return Err(Error::InvalidStretchMode),
            }),
            0x0108 => Command::SetTextCharacterExtra(self.signed_parameters::<1>()?[0]),
            0x020a => {
                let [breaks, extra] = self.words()?;
                Command::SetTextJustification(i32::from(extra as i16), u32::from(breaks))
            }
            0x0521 => {
                let count = usize::from(self.parameter_word(0).ok_or(Error::InvalidCommandLength)?);
                let coordinates = 2 + count.next_multiple_of(2);
                if self.parameters.len() != coordinates + 4 {
                    return Err(Error::InvalidCommandLength);
                }
                let y = i32::from(word(self.parameters, coordinates) as i16);
                let x = i32::from(word(self.parameters, coordinates + 2) as i16);
                Command::TextOut(Point::new(x, y), &self.parameters[2..2 + count])
            }
            0x0626 => {
                let (prefix, tail) = self
                    .parameters
                    .split_at_checked(4)
                    .ok_or(Error::InvalidCommandLength)?;
                let code = u32::from(word(prefix, 0));
                let count = usize::from(word(prefix, 2));
                if tail.len() != count.next_multiple_of(2) {
                    return Err(Error::InvalidCommandLength);
                }
                Command::Escape(code, &tail[..count])
            }
            0x0324 | 0x0325 => {
                let (count, points) = self
                    .parameters
                    .split_at_checked(2)
                    .ok_or(Error::InvalidCommandLength)?;
                let count = usize::from(word(count, 0));
                let polygon = self.function == 0x0324;
                if count < if polygon { 3 } else { 2 } || points.len() != count * 4 {
                    return Err(Error::InvalidCommandLength);
                }
                if polygon {
                    Command::Polygon(points)
                } else {
                    Command::Polyline(points)
                }
            }
            BIT_BLT | STRETCH_BLT => {
                Command::Transfer(Transfer::parse(self.function, self.parameters)?)
            }
            0x01f9 | 0x02fa | CREATE_FONT_INDIRECT | 0x02fc | 0x06ff => {
                Command::Define(self.definition()?)
            }
            0x012d => Command::SelectObject(self.words::<1>()?[0]),
            0x012a | 0x012b => {
                let [region] = self.words()?;
                let draw = if self.function == 0x012a {
                    RegionOperation::Invert
                } else {
                    RegionOperation::Paint
                };
                Command::DrawRegion(region, draw)
            }
            0x0228 => {
                let [region, brush] = self.words()?;
                Command::DrawRegion(region, RegionOperation::Fill(brush))
            }
            0x0429 => {
                let [region, brush, height, width] = self.words()?;
                Command::DrawRegion(
                    region,
                    RegionOperation::Frame(
                        brush,
                        Point::new(i32::from(width as i16), i32::from(height as i16)),
                    ),
                )
            }
            0x0415 | 0x0416 => {
                let [bottom, right, top, left] = self.signed_parameters()?;
                let rect = Rect::new(left, top, right, bottom);
                if self.function == 0x0415 {
                    Command::ExcludeClipRect(rect)
                } else {
                    Command::IntersectClipRect(rect)
                }
            }
            0x0220 => {
                let [y, x] = self.signed_parameters()?;
                Command::OffsetClipRegion(Point::new(x, y))
            }
            _ => return Ok(None),
        };
        Ok(Some(command))
    }

    fn signed_parameters<const N: usize>(self) -> Result<[i32; N], Error> {
        Ok(self.words::<N>()?.map(|value| i32::from(value as i16)))
    }

    fn words<const N: usize>(self) -> Result<[u16; N], Error> {
        if self.parameters.len() != N * 2 {
            return Err(Error::InvalidCommandLength);
        }
        Ok(core::array::from_fn(|index| {
            word(self.parameters, index * 2)
        }))
    }

    fn definition(self) -> Result<Definition<'a>, Error> {
        let object = match self.function {
            0x06ff => Definition::Region(RegionObject::parse(self.parameters)?),
            0x02fc => {
                let [style, low, high, hatch] = self.words()?;
                let style = match style {
                    0 => BrushStyle::Solid,
                    1 => BrushStyle::Hollow,
                    2 if hatch < 6 => BrushStyle::Hatched,
                    _ => return Err(Error::InvalidObject),
                };
                Definition::Brush(LogBrush {
                    style,
                    color: color(low, high),
                    hatch: u32::from(hatch),
                })
            }
            0x02fa => {
                let [style, x, y, low, high] = self.words()?;
                Definition::Pen(LogPen {
                    style: PenStyle::from_code(u32::from(style))
                        .map_err(|_| Error::InvalidObject)?,
                    width: Point::new(i32::from(x as i16), i32::from(y as i16)),
                    color: color(low, high),
                })
            }
            CREATE_FONT_INDIRECT => {
                let font = self.parameters;
                if font.len() != 50 {
                    return Err(Error::InvalidCommandLength);
                }
                let mut fields = [0; 13];
                for (index, field) in fields[..4].iter_mut().enumerate() {
                    *field = i32::from(word(font, index * 2) as i16) as u32;
                }
                fields[4] = u32::from(word(font, 8));
                for (field, &byte) in fields[5..].iter_mut().zip(&font[10..18]) {
                    *field = u32::from(byte);
                }
                Definition::Font(LogFont::from_fields(fields, font[18..].try_into().unwrap()))
            }
            0x01f9 => Definition::Pattern(PatternObject::parse(self.parameters)?),
            _ => return Err(Error::InvalidObject),
        };
        Ok(object)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command<'a> {
    MoveTo(Point),
    LineTo(Point),
    Rectangle(Rect),
    Ellipse(Rect),
    Arc(Rect, Point, Point),
    Pie(Rect, Point, Point),
    RoundRect(Rect, Point),
    PatBlt(Rect, Rop3),
    SetPixel(Point, ColorRef),
    FloodFill(Point, ColorRef),
    SetMapMode(MapMode),
    SetRop2(Rop2),
    SetRelAbs(RelAbs),
    SetPolyFillMode(FillMode),
    SetWindowOrigin(Point),
    SetWindowExtent(Point),
    SetViewportOrigin(Point),
    SetViewportExtent(Point),
    OffsetWindowOrigin(Point),
    ScaleWindowExtent(Point, Point),
    OffsetViewportOrigin(Point),
    ScaleViewportExtent(Point, Point),
    SaveDc,
    RestoreDc(i32),
    SetBkMode(BackgroundMode),
    SetBkColor(ColorRef),
    SetTextColor(ColorRef),
    SetTextCharacterExtra(i32),
    SetTextJustification(i32, u32),
    TextOut(Point, &'a [u8]),
    Escape(u32, &'a [u8]),
    Polygon(&'a [u8]),
    Polyline(&'a [u8]),
    SetStretchMode(StretchBltMode),
    Transfer(Transfer<'a>),
    Define(Definition<'a>),
    SelectObject(u16),
    DrawRegion(u16, RegionOperation),
    ExcludeClipRect(Rect),
    IntersectClipRect(Rect),
    OffsetClipRegion(Point),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Definition<'a> {
    Region(RegionObject<'a>),
    Brush(LogBrush),
    Pen(LogPen),
    Font(LogFont),
    Pattern(PatternObject<'a>),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RegionOperation {
    Fill(u16),
    Frame(u16, Point),
    Paint,
    Invert,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PatternObject<'a> {
    bits: &'a [u8],
    height: usize,
    stride: usize,
    planes: u8,
}

impl<'a> PatternObject<'a> {
    fn parse(payload: &'a [u8]) -> Result<Self, Error> {
        // The OEM stores a 32-byte DDB header followed by device bits.
        let (header, bits) = payload.split_at_checked(32).ok_or(Error::InvalidObject)?;
        let width = usize::from(word(header, 2));
        let height = usize::from(word(header, 4));
        let stride = usize::from(word(header, 6));
        let planes = header[8];
        let plane_len = usize::from(word(header, 14));
        if word(header, 0) != 0
            || !matches!(planes, 1 | 3)
            || header[9] != 1
            || width < 8
            || height < 8
            || stride < width.div_ceil(8)
            || stride.checked_mul(height) != Some(plane_len)
            || plane_len * usize::from(planes) != bits.len()
        {
            return Err(Error::InvalidObject);
        }
        Ok(Self {
            bits,
            height,
            stride,
            planes,
        })
    }

    pub(super) fn monochrome(self) -> bool {
        self.planes == 1
    }

    pub(super) fn pixels(self) -> [u32; 64] {
        // A brush uses the first eight columns and rows. The rest of the
        // stored bitmap still contributes to the byte offset between planes.
        let layout = Planar::new(8, self.height, self.stride, !self.monochrome());
        core::array::from_fn(|i| layout.read(self.bits, i))
    }
}

fn color(low: u16, high: u16) -> ColorRef {
    ColorRef::from_raw(u32::from(low) | (u32::from(high) << 16))
}

fn take_record(bytes: &[u8]) -> Result<(Record<'_>, &[u8]), Error> {
    let prefix = bytes
        .get(..RECORD_HEADER_BYTES)
        .ok_or(Error::TruncatedRecord)?;
    let length_words = word(prefix, 0);
    if length_words < RECORD_HEADER_WORDS {
        return Err(Error::InvalidRecordLength);
    }
    let (bytes, tail) = bytes
        .split_at_checked(usize::from(length_words) * 2)
        .ok_or(Error::TruncatedRecord)?;
    Ok((
        Record {
            length_words,
            function: word(prefix, 2),
            parameters: &bytes[RECORD_HEADER_BYTES..],
        },
        tail,
    ))
}

pub(super) fn word(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

pub(super) fn signed(bytes: &[u8], offset: usize) -> i32 {
    i32::from(word(bytes, offset) as i16)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reconstructed from the OEM writer, with MoveTo(291, -2), LineTo(-300, 44), EOF.
    #[rustfmt::skip]
    const DISK: [u8; 34] = [
        2, 0, 5, 0, 0, 0, 12, 0, 0, 0, 4, 0, 0, 0,
        4, 0, 0x14, 2, 0xfe, 0xff, 0x23, 1,
        4, 0, 0x13, 2, 0x2c, 0, 0xd4, 0xfe,
        2, 0, 0, 0,
    ];

    #[test]
    fn reads_oem_layout_and_signed_pascal_arguments() {
        let metafile = Metafile::parse(&DISK).unwrap();
        assert_eq!(
            metafile.header(),
            Header {
                origin: Origin::Disk,
                stream_words_with_bias: 12,
                object_count: 0,
                max_record_words: 4,
                unknown_word: 0,
            }
        );
        let mut records = metafile.records();
        let first = records.next().unwrap();
        assert_eq!(first.function(), 0x0214);
        assert_eq!(first.length_words(), 4);
        assert_eq!(first.parameters(), &[0xfe, 0xff, 0x23, 1]);
        assert_eq!(first.parameter_word(0), Some(0xfffe));
        assert_eq!(first.parameter_word(1), Some(291));
        assert_eq!(first.parameter_word(2), None);
        assert_eq!(first.parameter_word(usize::MAX), None);
        assert_eq!(
            first.command(),
            Ok(Some(Command::MoveTo(Point::new(291, -2))))
        );
        assert_eq!(
            records.next().unwrap().command(),
            Ok(Some(Command::LineTo(Point::new(-300, 44))))
        );
        assert_eq!(records.next(), None);
        assert_eq!(records.next(), None);
    }

    #[test]
    fn handles_memory_origin_and_opaque_padding() {
        let mut memory = [0xff; 38];
        memory[..34].copy_from_slice(&DISK);
        assert_eq!(Metafile::parse(&memory), Err(Error::InvalidPadding));
        memory[0] = 1;
        assert_eq!(
            Metafile::parse(&memory).unwrap().header().origin,
            Origin::Memory
        );
        assert_eq!(Metafile::parse(&memory[..34]).unwrap().records().count(), 2);
        assert_eq!(Metafile::parse(&memory[..36]), Err(Error::InvalidPadding));
    }

    #[test]
    fn reads_empty_metafile() {
        let empty = [2, 0, 5, 0, 0, 0, 4, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0];
        assert_eq!(Metafile::parse(&empty).unwrap().records().count(), 0);
    }

    #[test]
    fn rejects_corrupt_fields_and_each_truncated_prefix() {
        for end in 0..DISK.len() {
            assert!(Metafile::parse(&DISK[..end]).is_err(), "cut at {end}");
        }
        assert_eq!(Metafile::parse(&DISK[..30]), Err(Error::MissingEnd));

        for (offset, value, error) in [
            (0, 3, Error::InvalidOrigin),
            (2, 9, Error::InvalidHeader),
            (4, 1, Error::InvalidHeader),
            (6, 11, Error::InvalidStreamLength),
            (10, 3, Error::InvalidMaxRecordLength),
            (10, 5, Error::InvalidMaxRecordLength),
            (14, 0, Error::InvalidRecordLength),
            (14, 1, Error::InvalidRecordLength),
            (14, 255, Error::TruncatedRecord),
        ] {
            let mut malformed = DISK;
            malformed[offset] = value;
            assert_eq!(Metafile::parse(&malformed), Err(error));
        }

        let mut malformed = DISK;
        malformed[16..18].fill(0);
        assert_eq!(Metafile::parse(&malformed), Err(Error::InvalidEnd));

        let mut oversized = [0; HEADER_BYTES + MAX_STREAM_BYTES + MEMORY_PADDING_BYTES + 1];
        oversized[..HEADER_BYTES].copy_from_slice(&DISK[..HEADER_BYTES]);
        assert_eq!(Metafile::parse(&oversized), Err(Error::InvalidStreamLength));
    }

    #[test]
    fn decodes_fixed_records_and_keeps_unsupported_records_opaque() {
        #[rustfmt::skip]
        let disk = [
            2, 0, 5, 0, 0, 0, 18, 0, 0, 0, 6, 0, 0, 0,
            6, 0, 0x1b, 4, 0xff, 0x7f, 42, 0, 0x00, 0x80, 0xff, 0xff,
            2, 0, 0x1e, 0,
            3, 0, 0x27, 1, 0xff, 0xff,
            3, 0, 0x02, 1, 2, 0,
            2, 0, 0, 0,
        ];
        let mut records = Metafile::parse(&disk).unwrap().records();
        assert_eq!(
            records.next().unwrap().command(),
            Ok(Some(Command::Rectangle(Rect::new(-1, -32768, 42, 32767))))
        );
        assert_eq!(records.next().unwrap().command(), Ok(Some(Command::SaveDc)));
        assert_eq!(
            records.next().unwrap().command(),
            Ok(Some(Command::RestoreDc(-1)))
        );
        assert_eq!(
            records.next().unwrap().command(),
            Ok(Some(Command::SetBkMode(BackgroundMode::Opaque)))
        );
        assert_eq!(records.next(), None);

        let mut invalid_mode = disk;
        invalid_mode[40] = 3;
        let record = Metafile::parse(&invalid_mode)
            .unwrap()
            .records()
            .last()
            .unwrap();
        assert_eq!(record.command(), Err(Error::InvalidBackgroundMode));

        let mut disk = DISK;
        disk[16] = 0xff;
        disk[17] = 2;
        let record = Metafile::parse(&disk).unwrap().records().next().unwrap();
        assert_eq!(record.command(), Ok(None));
        assert_eq!(record.parameters(), &[0xfe, 0xff, 0x23, 1]);

        disk[16] = 0x1e;
        disk[17] = 0;
        let record = Metafile::parse(&disk).unwrap().records().next().unwrap();
        assert_eq!(record.command(), Err(Error::InvalidCommandLength));
    }
}
