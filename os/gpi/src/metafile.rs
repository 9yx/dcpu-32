//! OS/2 MET structured fields and the fixed-coordinate line orders of GOCA.
//! Field lengths include the eight-byte introducer and are big-endian.
//! Coordinates in the graphics object are little-endian.
use crate::{arc::{fillet_midpoint, ArcParams, QUARTER, TURN}, path::FillMode, BoxStyle, Gpi, GpiError, GpiResult, LineAttribute, LineStyle, Point, SavedAttribute};
use crate::transform::{MatrixLf, MatrixMode};
use crate::{font::{CHS_CLIP, CHS_LEAVEPOS, CHS_OPAQUE, CHS_VECTOR}, pmgre::TextRun, Rect, Rgb};
use crate::color::{ColorFormat, REALIZABLE, RESET};
use crate::bitmap::{Bitmap, BitmapInfo, Compression};
use crate::logical_font::{FontAttrs};
use crate::device::{
    GPIF_LONG, GPIF_SHORT, PU_ARBITRARY, PU_HIENGLISH, PU_HIMETRIC,
    PU_LOENGLISH, PU_LOMETRIC, PU_PELS, PU_TWIPS,
};

const INVALID: GpiError = GpiError::INVALID_PARAMETER;
const PRIM_CHAR: u8 = 2;

// PS unit value, picture flags, unit of measure, and resolution.
const PICTURE_UNITS: [(u32, u8, u8, u32); 7] = [
    (PU_ARBITRARY, 0, 0, 1),
    (PU_PELS, 0x60, 0, 1),
    (PU_LOENGLISH, 0x40, 0, 1000),
    (PU_HIENGLISH, 0x40, 0, 10000),
    (PU_TWIPS, 0x40, 0, 14400),
    (PU_LOMETRIC, 0x40, 1, 1000),
    (PU_HIMETRIC, 0x40, 1, 10000),
];
const LONG_SUBSET: [u8; 9] = [0xf7, 7, 0xb0, 0, 0, 0x23, 1, 1, 5];
const RESOURCE_DOCUMENT_TRIPLETS: [u8; 11] = [
    5, 0x18, 3, 0x0c, 0, // Resource document, base interchange set level 12.
    6, 0x01, 0x03, 0xaa, 0x03, 0x52, // Graphic character set 938, code page 850.
];
const DESCRIBED_DOCUMENT_MIN_SIZE: usize = 85 + RESOURCE_DOCUMENT_TRIPLETS.len();
const PS_DESCRIPTOR_SIZE: usize = 90;
const OS2_BEGIN_SEGMENT: [u8; 16] = [0x70, 0x0e, 0, 0, 0, 0, 0x70, 0, 0, 0, 0, 0, 0, 0, 0, 0];
const OS2_DISPLAY: [u8; 6] = [0xfe, 0xd5, 0, 6, 6, 0];
const OS2_CODE_PAGE: [u8; 6] = [0xfe, 0xd5, 0, 6, 8, 0];
const OS2_CREATE_FONT: [u8; 2] = [2, 0];
const OS2_DELETE_SET_ID: [u8; 2] = [3, 0];
const OS2_COLOR_TABLE: [u8; 2] = [1, 0];
const OS2_DEVICE_ESCAPE: [u8; 2] = [0, 0x13];
const OS2_DEFAULT_VIEW: [u8; 6] = [0xfe, 0xd5, 0, 30, 9, 0];
const OS2_GRAPHICS_FIELD: [u8; 6] = [0xfe, 0xd5, 0, 18, 10, 0];
const OS2_PRINTER_PROLOG_ZERO: [u8; 10] = [0xfe, 0xd5, 0, 6, 0, 0x11, 0, 0, 0, 0];
const OS2_VIEW_PROLOG_SIZE: usize = 10 + 10 + 22 + 34;

fn matches_prolog(order: &[u8], header: &[u8; 6]) -> bool {
    order.starts_with(header)
        || (order.starts_with(&header[..4]) && order.get(4..6) == Some(&[header[5], header[4]]))
}

fn field<'a>(input: &mut &'a [u8]) -> GpiResult<(u16, &'a [u8])> {
    let h = input.get(..8).ok_or(INVALID)?;
    let len = usize::from(u16::from_be_bytes([h[0], h[1]]));
    if h[2] != 0xd3 || len < 8 {
        return Err(INVALID);
    }
    let bytes = input.get(8..len).ok_or(INVALID)?;
    *input = &input[len..];
    Ok((u16::from_be_bytes([h[3], h[4]]), bytes))
}

fn skip_bitmap_image(fields: &mut &[u8], name: &[u8]) -> GpiResult<()> {
    loop {
        match field(fields)? {
            (0xa9fb, end) if end == name => return Ok(()),
            (0xa8a8 | 0xa9a8 | 0xa8bb | 0xa9bb | 0xa8fb | 0xa9fb, _) => return Err(INVALID),
            _ => (),
        }
    }
}

fn image_name(bytes: [u8; 4]) -> [u8; 8] {
    let mut name = [0; 8];
    for (pair, byte) in name.chunks_exact_mut(2).zip(bytes) {
        pair[0] = 0x30 | (byte >> 4);
        pair[1] = 0x30 | (byte & 0x0f);
    }
    name
}

fn bitmap_image_data<'a>(fields: &mut &'a [u8]) -> GpiResult<(&'a [u8], bool)> {
    let (0xeefb, &[0xfe, 0x92, high, low, ref data @ ..]) = field(fields)? else {
        return Err(INVALID);
    };
    let count = usize::from(u16::from_be_bytes([high, low]));
    let (raster, suffix) = data.split_at_checked(count).ok_or(INVALID)?;
    match (raster.is_empty(), suffix) {
        (false, []) => Ok((raster, false)),
        (false, [0x93, 0]) => Ok((raster, true)),
        _ => Err(INVALID),
    }
}

fn bitmap_image_palette(mut fields: &[u8], id: u8, palette: &mut [Rgb]) -> GpiResult<()> {
    loop {
        match field(&mut fields)? {
            (0xb077, &[0, 0, table, ref lists @ ..]) if table == id => {
                let mut lists = lists;
                let mut next = 0;
                while !lists.is_empty() {
                    let (list, rest) = lists.split_at_checked(usize::from(lists[0])).ok_or(INVALID)?;
                    let &[_, 1, 0, 1, 0, 0, start, 8, 8, 8, 3, ref colors @ ..] = list else {
                        return Err(INVALID);
                    };
                    let mut triples = colors.chunks_exact(3);
                    if usize::from(start) != next || triples.len() == 0 || !triples.remainder().is_empty() {
                        return Err(INVALID);
                    }
                    let end = next + triples.len();
                    for (color, bgr) in palette.get_mut(next..end).ok_or(INVALID)?.iter_mut().zip(&mut triples) {
                        *color = Rgb::new(bgr[2], bgr[1], bgr[0]);
                    }
                    next = end;
                    lists = rest;
                }
                return if next == palette.len() { Ok(()) } else { Err(INVALID) };
            }
            (0xa6fb, _) => return Err(INVALID),
            _ => (),
        }
    }
}

fn descriptor_parameter<'a>(input: &mut &'a [u8]) -> GpiResult<(u8, &'a [u8])> {
    let &[kind, len, ..] = *input else { return Err(INVALID); };
    let (param, rest) = input.split_at_checked(2 + usize::from(len)).ok_or(INVALID)?;
    *input = rest;
    Ok((kind, &param[2..]))
}

fn descriptor_display_enabled(data: &[u8]) -> GpiResult<bool> {
    let &[high, low] = data.get(4..6).ok_or(INVALID)? else { return Err(INVALID); };
    Ok(u16::from_be_bytes([high, low]) & 0x4000 == 0)
}

fn next_color_pair(lists: &mut &[u8]) -> GpiResult<Option<[i32; 2]>> {
    let Some(&size) = lists.first() else { return Ok(None); };
    let (entry, rest) = lists.split_at_checked(usize::from(size)).ok_or(INVALID)?;
    // Version 1.10 reads one RGB value per list, at its starting index.
    let &[_, 1, _, 1, high, mid, low, 8, 8, 8, 4, r0, r1, r2, r3, ..] = entry else {
        return Err(INVALID);
    };
    *lists = rest;
    Ok(Some([i32::from_be_bytes([0, high, mid, low]), i32::from_be_bytes([r0, r1, r2, r3])]))
}

/// Output of the OS/2 1.10 Graphics Data Descriptor query.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
#[repr(C)]
pub struct GraphicsDescriptorInfo {
    pub ps_options: u32,
    pub upper_right: Point,
    /// Six packed viewing-transform coefficients as stored in the metafile.
    pub viewing_transform: [u8; 24],
    /// Inverse of bit 0x4000 in the word of default format 0x0f.
    pub default_format_0f: u32,
}

/// Output of the OS/2 1.10 logical color table query.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
#[repr(C)]
pub struct LogicalColorTableInfo {
    pub options: u32,
    pub format: i32,
    pub values_written: u32,
}

/// Maximum number of graphics-order bytes transferred by one GPI call.
pub const MAX_ORDER_DATA: usize = 63 * 1024;

/// Coordinate formats accepted by GpiPutData.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(i32)]
pub enum CoordinateFormat {
    S370Short = 1,
    PcShort = 2,
    PcLong = 4,
}

impl CoordinateFormat {
    fn width(self) -> usize {
        if self == Self::PcLong {
            4
        } else {
            2
        }
    }

    fn read(self, b: &[u8]) -> i32 {
        match self {
            Self::PcLong => i32::from_le_bytes(b.try_into().unwrap()),
            Self::PcShort => i32::from(i16::from_le_bytes(b.try_into().unwrap())),
            Self::S370Short => i32::from(i16::from_be_bytes(b.try_into().unwrap())),
        }
    }

    fn write(self, value: i32, out: &mut [u8]) -> GpiResult<()> {
        if self == Self::PcLong {
            out.copy_from_slice(&value.to_le_bytes());
        } else {
            let short = i16::try_from(value).map_err(|_| INVALID)?;
            let bytes = if self == Self::PcShort {
                short.to_le_bytes()
            } else {
                short.to_be_bytes()
            };
            out.copy_from_slice(&bytes);
        }
        Ok(())
    }

    fn read_point(self, bytes: &[u8]) -> Point {
        let (x, y) = bytes.split_at(self.width());
        Point::new(self.read(x), self.read(y))
    }

    fn write_point(self, point: Point, bytes: &mut [u8]) -> GpiResult<()> {
        let (x, y) = bytes.split_at_mut(self.width());
        self.write(point.x, x)?;
        self.write(point.y, y)
    }

    fn read_fixed(self, bytes: &[u8]) -> i32 {
        let bytes = bytes.try_into().unwrap();
        if self == Self::S370Short { i32::from_be_bytes(bytes) } else { i32::from_le_bytes(bytes) }
    }

    fn write_fixed(self, value: i32) -> [u8; 4] {
        if self == Self::S370Short { value.to_be_bytes() } else { value.to_le_bytes() }
    }

    fn read_arc_scale(self, bytes: &[u8]) -> GpiResult<i32> {
        let scale = match self {
            Self::PcLong => self.read_fixed(bytes),
            Self::PcShort => i32::from(u16::from_le_bytes(bytes.try_into().unwrap())) << 8,
            Self::S370Short => i32::from(u16::from_be_bytes(bytes.try_into().unwrap())) << 8,
        };
        if scale < 0 { Err(INVALID) } else { Ok(scale) }
    }

    fn write_arc_scale(self, scale: i32, bytes: &mut [u8]) -> GpiResult<()> {
        if self == Self::PcLong {
            bytes.copy_from_slice(&self.write_fixed(scale));
        } else {
            if scale & 0xff != 0 {
                return Err(INVALID);
            }
            let short = u16::try_from(scale >> 8).map_err(|_| INVALID)?;
            let short = if self == Self::PcShort { short.to_le_bytes() } else { short.to_be_bytes() };
            bytes.copy_from_slice(&short);
        }
        Ok(())
    }
}

/// Width of a scalar passed to the OS/2 FmtConvertGocaPoly formatter.
pub fn goca_coordinate_width(format: u16) -> GpiResult<usize> {
    match format {
        1 | 2 => Ok(2),
        3 | 4 => Ok(4),
        _ => Err(INVALID),
    }
}

/// Convert coordinate scalars and return the number of bytes written.
pub fn convert_goca_poly(
    count: u16, source: &[u8], source_format: u16, destination: &mut [u8], destination_format: u16,
) -> GpiResult<usize> {
    let count = usize::from(count);
    if count == 0 {
        return Ok(0);
    }
    let source_width = goca_coordinate_width(source_format)?;
    let destination_width = goca_coordinate_width(destination_format)?;
    let source = source.get(..count * source_width).ok_or(INVALID)?;
    let written = count * destination_width;
    let destination = destination.get_mut(..written).ok_or(GpiError::CAPACITY)?;
    let endian = |format| if matches!(format, 1 | 3) { CoordinateFormat::S370Short } else { CoordinateFormat::PcShort };
    let source_format = endian(source_format);
    let destination_format = endian(destination_format);
    for (input, output) in source.chunks_exact(source_width).zip(destination.chunks_exact_mut(destination_width)) {
        let value = if source_width == 4 { source_format.read_fixed(input) } else { source_format.read(input) };
        if destination_width == 4 {
            output.copy_from_slice(&destination_format.write_fixed(value));
        } else {
            // FMT keeps the low word when narrowing a LONG.
            destination_format.write(i32::from(value as i16), output)?;
        }
    }
    Ok(written)
}

fn full_arc_data(op: u8, data: &[u8], format: CoordinateFormat) -> GpiResult<(Option<Point>, i32)> {
    let size = usize::from(op == 0xc7) * 2 * format.width();
    if data.len() != size + format.width() {
        return Err(INVALID);
    }
    let (point, scale) = data.split_at(size);
    Ok(((size != 0).then(|| format.read_point(point)), format.read_arc_scale(scale)?))
}

// GOCA addresses the affine coefficients in a 4×4 matrix with a
// most-significant-bit-first load mask. The operand bytes follow the PS format.
const AFFINE_FIELDS: [(u16, usize); 6] = [
    (0x8000, 0), (0x4000, 1), (0x0800, 3), (0x0400, 4), (0x0008, 6), (0x0004, 7),
];
const AFFINE_MASK: u16 = 0xcc0c;

fn viewing_transform_bytes(data: &[u8]) -> GpiResult<&[u8; 24]> {
    data.get(4..28).and_then(|bytes| bytes.try_into().ok()).ok_or(INVALID)
}

fn read_model_transform(data: &[u8], format: CoordinateFormat) -> GpiResult<(MatrixLf, MatrixMode)> {
    let &[0, flags, hi, lo, ref values @ ..] = data else { return Err(INVALID); };
    let mask = u16::from_be_bytes([hi, lo]);
    if mask & !AFFINE_MASK != 0 || values.len() != mask.count_ones() as usize * format.width() {
        return Err(INVALID);
    }
    let mode = match flags {
        0 if mask == 0 => MatrixMode::Replace,
        1 => MatrixMode::Add,
        2 => MatrixMode::Preempt,
        3 => MatrixMode::Replace,
        _ => return Err(INVALID),
    };
    let mut matrix = MatrixLf::IDENTITY;
    let fields = AFFINE_FIELDS.iter().filter(|(bit, _)| mask & bit != 0);
    for ((_, index), value) in fields.zip(values.chunks_exact(format.width())) {
        let value = format.read(value);
        matrix.0[*index] = if *index < 6 && format != CoordinateFormat::PcLong { value << 8 } else { value };
    }
    Ok((matrix, mode))
}

pub(crate) fn write_model_transform(
    opcode: u8, matrix: MatrixLf, mode: MatrixMode, format: CoordinateFormat, output: &mut [u8],
) -> GpiResult<usize> {
    MatrixLf::from_elements(&matrix.0)?;
    let len = 6 + AFFINE_FIELDS.len() * format.width();
    let flags = match mode { MatrixMode::Replace => 3, MatrixMode::Add => 1, MatrixMode::Preempt => 2 };
    output[..6].copy_from_slice(&[opcode, (len - 2) as u8, 0, flags, 0xcc, 0x0c]);
    for ((_, index), bytes) in AFFINE_FIELDS.into_iter().zip(output[6..len].chunks_exact_mut(format.width())) {
        let mut value = matrix.0[index];
        if index < 6 && format != CoordinateFormat::PcLong {
            if value & 0xff != 0 {
                return Err(INVALID);
            }
            value >>= 8;
        }
        format.write(value, bytes)?;
    }
    Ok(len)
}

#[derive(Clone, Copy)]
pub(crate) struct CallOrder {
    pub(crate) id: u32,
    pub(crate) matrix: MatrixLf,
    pub(crate) mode: MatrixMode,
}

impl CallOrder {
    pub(crate) fn read(bytes: &[u8], format: CoordinateFormat) -> GpiResult<Option<(Self, usize)>> {
        let Some(first) = first_order(bytes) else { return Ok(None); };
        if first[0] != 0x07 {
            return Ok(None);
        }
        let id = read_segment_id(first, format)?;
        Ok(Some((Self { id, matrix: MatrixLf::IDENTITY, mode: MatrixMode::Add }, first.len())))
    }

    pub(crate) fn write(self, format: CoordinateFormat, output: &mut [u8]) -> GpiResult<usize> {
        let len = write_model_transform(0x64, self.matrix, self.mode, format, output)?;
        write_segment_id(self.id, format, &mut output[len..len + 8])?;
        output[len + 8..len + 10].copy_from_slice(&[0x3f, 0]);
        Ok(len + 10)
    }
}

fn read_segment_id(order: &[u8], format: CoordinateFormat) -> GpiResult<u32> {
    if order.len() != 8 || order[..4] != [0x07, 6, 0, 0] {
        return Err(INVALID);
    }
    let id = format.read_fixed(&order[4..]);
    if id <= 0 { Err(INVALID) } else { Ok(id as u32) }
}

fn write_segment_id(id: u32, format: CoordinateFormat, output: &mut [u8]) -> GpiResult<()> {
    let id = i32::try_from(id).ok().filter(|&id| id > 0).ok_or(INVALID)?;
    output[..4].copy_from_slice(&[0x07, 6, 0, 0]);
    output[4..8].copy_from_slice(&format.write_fixed(id));
    Ok(())
}

pub(crate) struct BoxOrder {
    pub(crate) start: Option<Point>,
    pub(crate) diagonal: Point,
    pub(crate) axes: Point,
    pub(crate) style: BoxStyle,
}

impl BoxOrder {
    fn read(op: u8, data: &[u8], format: CoordinateFormat) -> GpiResult<Self> {
        let size = 2 * format.width();
        let start = usize::from(op == 0xc0);
        if data.len() != 2 + (start + 2) * size || data[1] != 0 {
            return Err(INVALID);
        }
        let style = match data[0] {
            0x20 => BoxStyle::Frame,
            0x40 => BoxStyle::Fill,
            0x60 => BoxStyle::FrameFill,
            _ => return Err(INVALID),
        };
        let mut points = data[2..].chunks_exact(size).map(|p| format.read_point(p));
        Ok(Self {
            start: if start != 0 { points.next() } else { None },
            diagonal: points.next().unwrap(),
            axes: points.next().unwrap(),
            style,
        })
    }

    pub(crate) fn write(&self, format: CoordinateFormat, output: &mut [u8]) -> GpiResult<usize> {
        let size = 2 * format.width();
        let len = 4 + (usize::from(self.start.is_some()) + 2) * size;
        output[..4].copy_from_slice(&[
            if self.start.is_some() { 0xc0 } else { 0x80 },
            (len - 2) as u8,
            match self.style {
                BoxStyle::Frame => 0x20,
                BoxStyle::Fill => 0x40,
                BoxStyle::FrameFill => 0x60,
            },
            0,
        ]);
        for (point, bytes) in self.start.into_iter().chain([self.diagonal, self.axes])
            .zip(output[4..len].chunks_exact_mut(size))
        {
            format.write_point(point, bytes)?;
        }
        Ok(len)
    }
}

pub(crate) struct PartialArc {
    from: Option<Point>,
    center: Point,
    scale: i32,
    start: i32,
    sweep: i32,
}

impl PartialArc {
    fn read(op: u8, data: &[u8], format: CoordinateFormat) -> GpiResult<Self> {
        let width = format.width();
        let prefix = usize::from(op == 0xe3) * 2 * width;
        if data.len() != prefix + 3 * width + 8 {
            return Err(INVALID);
        }
        let (from, data) = data.split_at(prefix);
        let (center, rest) = data.split_at(2 * width);
        let (scale, angles) = rest.split_at(width);
        let start = format.read_fixed(&angles[..4]);
        let sweep = format.read_fixed(&angles[4..]);
        if start < 0 || sweep < 0 {
            return Err(INVALID);
        }
        Ok(Self {
            from: (prefix != 0).then(|| format.read_point(from)),
            center: format.read_point(center),
            scale: format.read_arc_scale(scale)?,
            start,
            sweep,
        })
    }

    fn write(&self, format: CoordinateFormat, output: &mut [u8; 30]) -> GpiResult<usize> {
        let width = format.width();
        let prefix = usize::from(self.from.is_some()) * 2 * width;
        let size = prefix + 3 * width + 8;
        output[..2].copy_from_slice(&[if self.from.is_some() { 0xe3 } else { 0xa3 }, size as u8]);
        if let Some(from) = self.from {
            format.write_point(from, &mut output[2..2 + prefix])?;
        }
        let (center, rest) = output[2 + prefix..2 + size].split_at_mut(2 * width);
        let (scale, angles) = rest.split_at_mut(width);
        format.write_point(self.center, center)?;
        format.write_arc_scale(self.scale, scale)?;
        angles[..4].copy_from_slice(&format.write_fixed(self.start));
        angles[4..].copy_from_slice(&format.write_fixed(self.sweep));
        Ok(2 + size)
    }
}

fn vector_symbol_orders(mut bytes: &[u8], mut emit: impl FnMut(Order<'_>) -> GpiResult<()>) -> GpiResult<()> {
    loop {
        let opcode = *bytes.first().ok_or(INVALID)?;
        if opcode == 0xff {
            return Ok(());
        }
        let order = first_order(bytes).ok_or(INVALID)?;
        match opcode {
            0 | 1 => (),
            0xa3 => {
                // Vector symbols carry a PCSHORT center followed by three FIXED operands.
                let [_, 16, data @ ..] = order else { return Err(INVALID); };
                let format = CoordinateFormat::PcShort;
                let arc = PartialArc {
                    from: None,
                    center: format.read_point(&data[..4]),
                    scale: format.read_fixed(&data[4..8]),
                    start: format.read_fixed(&data[8..12]),
                    sweep: format.read_fixed(&data[12..]),
                };
                crate::arc::validate_partial_arc(arc.scale, arc.start, arc.sweep)?;
                emit(Order::PartialArc(arc))?;
            }
            0x81 | 0x85 | 0x86 | 0xa1 | 0xa4 | 0xa5 | 0xc1 | 0xc5 | 0xc6 | 0xe1 | 0xe4 | 0xe5 => {
                Metafile::formatted_orders(order, CoordinateFormat::PcShort, &mut emit)?;
            }
            _ => return Err(GpiError::UNSUPPORTED),
        }
        bytes = &bytes[order.len()..];
    }
}

impl Gpi<'_> {
    /// Render a vector symbol from a bounded OS/2 order stream terminated by 0xff.
    pub fn vector_symbol(&mut self, bytes: &[u8]) -> GpiResult<i32> {
        self.with_stop_checks(|ps| {
            let mut preview = OrderPreview::new(ps, false);
            vector_symbol_orders(bytes, |order| {
                ps.check_drawing()?;
                preview.advance(order)
            })?;
            ps.draw_status(|ps| vector_symbol_orders(bytes, |order| {
                ps.check_drawing()?;
                match order {
                    Order::PartialArc(arc) => ps.partial_arc(arc.center, arc.scale, arc.start, arc.sweep),
                    _ => order.draw(ps),
                }
            }))
        })
    }
}

pub(crate) fn write_partial_arc(
    center: Point, scale: i32, start: i32, sweep: i32, storage: &mut [u8],
) -> GpiResult<usize> {
    const ORDER_BYTES: usize = 22;
    let mut angle = start % TURN;
    let mut remaining = sweep;
    let quadrant_offset = angle % QUARTER;
    let first = TURN - if quadrant_offset == 0 { QUARTER } else { quadrant_offset };
    // End each split at a quadrant boundary, as the direct rasterizer does.
    let count = if remaining < TURN {
        1
    } else {
        2 + ((remaining - first - QUARTER) / (TURN - QUARTER)).max(0) as usize
    };
    let len = count * ORDER_BYTES;
    let output = storage.get_mut(..len).ok_or(GpiError::CAPACITY)?;
    let mut command = [0; 30];
    for (index, out) in output.chunks_exact_mut(ORDER_BYTES).enumerate() {
        let step = if remaining < TURN {
            remaining
        } else if index == 0 {
            first
        } else {
            TURN - QUARTER
        };
        let arc = PartialArc { from: None, center, scale, start: angle, sweep: step };
        let used = arc.write(CoordinateFormat::PcLong, &mut command)?;
        out.copy_from_slice(&command[..used]);
        remaining -= step;
        angle = (angle + step) % TURN;
    }
    debug_assert_eq!(remaining, 0);
    Ok(len)
}

/// Convert the absolute coordinates of one validated order. Continued line and
/// marker orders omit the starting point which appeared in the first order.
pub(crate) fn convert_order(
    order: &[u8],
    from: CoordinateFormat,
    to: CoordinateFormat,
    mut emit: impl FnMut(&[u8]),
) -> GpiResult<()> {
    let mut op = order[0];
    if op == 0xd6 && from != to {
        let command = WorldBltOrder::read(order, from, false)?;
        let mut output = [0; 46];
        let len = command.write(to, &mut output)?;
        emit(&output[..len]);
        return Ok(());
    }
    if op == 0xfe && matches!(order.get(1), Some(0xb0 | 0xf0)) && from != to {
        let text = PositionedText::read(order, from)?;
        let advance = |i| text.advance(i);
        return emit_positioned_text(
            text.start, text.flags, text.rect, text.bytes,
            text.increments.map(|_| &advance as &dyn Fn(usize) -> i32), to,
            |bytes| { emit(bytes); Ok(()) },
        );
    }
    if op == 0xf1 && from != to {
        let payload = &order[2..];
        let (point, text) = payload.split_at_checked(2 * from.width()).ok_or(INVALID)?;
        let mut output = [0; 257];
        let len = write_text_order(Some(from.read_point(point)), text, to, &mut output)?;
        emit(&output[..len]);
        return Ok(());
    }
    if from == to
        || !matches!(op, 0x03 | 0x33 | 0x07 | 0x11 | 0x51 | 0x15 | 0x55 | 0x21 | 0x61 | 0x22 | 0x62 | 0x24 | 0x64 | 0x34 | 0x74 | 0x35 | 0x75 | 0x37 | 0x77 | 0x80 | 0xc0 | 0x81 | 0xc1 | 0x82 | 0xc2 | 0x85 | 0xc5 | 0x86 | 0xc6 | 0x87 | 0xc7 | 0xa0 | 0xe0 | 0xe1 | 0xa3 | 0xe3 | 0xa5 | 0xe5 | 0xa4 | 0xe4)
        || order.len() == 2
    {
        emit(order);
        return Ok(());
    }
    let payload = &order[2..];
    if matches!(op, 0x03 | 0x33) {
        let (size, fraction, flags) = character_box_fields(payload, from)?;
        let mut output = [0; 16];
        let len = write_character_box_fields(size, op, to, fraction, flags, &mut output)?;
        emit(&output[..len]);
        return Ok(());
    }
    if matches!(op, 0x37 | 0x77) {
        let (size, flags) = marker_box_fields(payload, from)?;
        let mut output = [0; 12];
        let end = 2 + 2 * to.width();
        let len = end + flags.len();
        output[..2].copy_from_slice(&[op, (len - 2) as u8]);
        to.write_point(size, &mut output[2..end])?;
        output[end..len].copy_from_slice(flags);
        emit(&output[..len]);
        return Ok(());
    }
    if matches!(op, 0x11 | 0x51 | 0x15 | 0x55) {
        let attr = read_line_width(op, payload, from)?;
        let mut output = [0; 8];
        let len = write_line_attribute(attr, op & 0x40 != 0, to, &mut output)?;
        emit(&output[..len]);
        return Ok(());
    }
    if matches!(op, 0xa0 | 0xe0) {
        let point = pattern_reference(payload, from)?;
        let mut output = [0; 12];
        let len = 4 + 2 * to.width();
        output[..4].copy_from_slice(&[op, (len - 2) as u8, payload[0], 0]);
        to.write_point(point, &mut output[4..len])?;
        emit(&output[..len]);
        return Ok(());
    }
    if matches!(op, 0x24 | 0x64) {
        let (matrix, mode) = read_model_transform(payload, from)?;
        let mut output = [0; 30];
        let len = write_model_transform(op, matrix, mode, to, &mut output)?;
        emit(&output[..len]);
        return Ok(());
    }
    if op == 0x07 {
        let mut output = [0; 8];
        write_segment_id(read_segment_id(order, from)?, to, &mut output)?;
        emit(&output);
        return Ok(());
    }
    if matches!(op, 0x80 | 0xc0) {
        let command = BoxOrder::read(op, payload, from)?;
        let mut output = [0; 28];
        let len = command.write(to, &mut output)?;
        emit(&output[..len]);
        return Ok(());
    }
    if matches!(op, 0xa3 | 0xe3) {
        let arc = PartialArc::read(op, payload, from)?;
        let mut output = [0; 30];
        let len = arc.write(to, &mut output)?;
        emit(&output[..len]);
        return Ok(());
    }
    if matches!(op, 0x87 | 0xc7) {
        let (center, scale) = full_arc_data(op, payload, from)?;
        let mut output = [0; 14];
        let coordinate_bytes = usize::from(center.is_some()) * 2 * to.width();
        let size = coordinate_bytes + to.width();
        output[..2].copy_from_slice(&[op, size as u8]);
        if let Some(center) = center {
            to.write_point(center, &mut output[2..2 + coordinate_bytes])?;
        }
        to.write_arc_scale(scale, &mut output[2 + coordinate_bytes..2 + size])?;
        emit(&output[..2 + size]);
        return Ok(());
    }
    if matches!(op, 0xa4 | 0xe4) {
        let (start, fillets) = sharp_fillet_data(op, payload, from)?;
        return emit_sharp_fillets(start, fillets, to, |bytes| {
            emit(bytes);
            Ok(())
        });
    }
    if matches!(op, 0x85 | 0xc5) {
        let mut points = [Point::default(); 63];
        let size = 2 * from.width();
        let count = payload.len() / size;
        for (point, bytes) in points.iter_mut().zip(payload.chunks_exact(size)) {
            *point = from.read_point(bytes);
        }
        return emit_fillet_orders(op, &points[..count], to, |bytes| {
            emit(bytes);
            Ok(())
        });
    }
    let coords = if op == 0xe1 {
        &payload[..2 * from.width()]
    } else {
        payload
    };
    let mut buf = [0; 257];
    let point_bytes = 2 * to.width();
    let mut used = 0;
    let spline = matches!(op, 0xa5 | 0xe5);
    let prefix = usize::from(op == 0xe5);
    for (index, point) in coords.chunks_exact(2 * from.width()).enumerate() {
        let group = if spline {
            if index < prefix { 1 } else if (index - prefix) % 3 == 0 { 3 } else { 0 }
        } else {
            1
        };
        if used + group * point_bytes > 255 {
            buf[..2].copy_from_slice(&[op, used as u8]);
            emit(&buf[..2 + used]);
            op = match op {
                0xc1 => 0x81,
                0x82 => 0xc2,
                0xe5 => 0xa5,
                other => other,
            };
            used = 0;
        }
        for axis in point.chunks_exact(from.width()) {
            to.write(from.read(axis), &mut buf[2 + used..2 + used + to.width()])?;
            used += to.width();
        }
    }
    let deltas = &payload[coords.len()..];
    let copied = deltas.len().min((255 - used) & !1);
    buf[2 + used..2 + used + copied].copy_from_slice(&deltas[..copied]);
    used += copied;
    buf[..2].copy_from_slice(&[op, used as u8]);
    emit(&buf[..2 + used]);
    if copied < deltas.len() {
        let rest = &deltas[copied..];
        buf[..2].copy_from_slice(&[0xa1, rest.len() as u8]);
        buf[2..2 + rest.len()].copy_from_slice(rest);
        emit(&buf[..2 + rest.len()]);
    }
    Ok(())
}

pub(crate) fn first_order(bytes: &[u8]) -> Option<&[u8]> {
    let len = match *bytes.first()? {
        0 => 1,
        // PMGPI includes the characteristic ID in the length byte. With
        // 255 parameter bytes the original encoder wraps that byte to zero.
        0x04 if *bytes.get(1)? == 0 => 258,
        // PMGPI emits total lengths when recording D6. It also stores
        // payload lengths when the order was supplied to GpiPutData.
        0xd6 => match usize::from(*bytes.get(1)?) {
            len @ (36 | 44) => len + 2,
            len => len.max(2),
        },
        0xfe => 4 + usize::from(u16::from_be_bytes(bytes.get(2..4)?.try_into().ok()?)),
        0x08 | 0x48 | 0x28 | 0x09 | 0x0a | 0x4a | 0x0b | 0x4b | 0x0c | 0x0d | 0x4c | 0x4d
        | 0x18 | 0x58 | 0x19 | 0x59
        | 0x1a | 0x5a | 0x1b | 0x5b | 0x29 | 0x69 | 0x38 | 0x78 | 0x39 | 0x79 | 0x3a | 0x7a
        | 0x3c | 0x7c | 0x3e | 0x68 => 2,
        _ => 2 + usize::from(*bytes.get(1)?),
    };
    bytes.get(..len)
}

pub(crate) fn write_text_order(
    start: Option<Point>, text: &[u8], format: CoordinateFormat, output: &mut [u8],
) -> GpiResult<usize> {
    let coordinates = usize::from(start.is_some()) * 2 * format.width();
    let payload = u8::try_from(coordinates + text.len()).map_err(|_| GpiError::CAPACITY)?;
    let size = 2 + usize::from(payload);
    let output = output.get_mut(..size).ok_or(GpiError::CAPACITY)?;
    output[..2].copy_from_slice(&[if start.is_some() { 0xf1 } else { 0xb1 }, payload]);
    if let Some(point) = start {
        format.write_point(point, &mut output[2..2 + coordinates])?;
    }
    output[2 + coordinates..].copy_from_slice(text);
    Ok(size)
}

pub(crate) fn draw_moving_text(ps: &mut Gpi<'_>, start: Option<Point>, text: &[u8]) -> GpiResult<()> {
    if text.is_empty() {
        return start.map_or(Ok(()), |point| ps.set_position(point));
    }
    ps.char_string_at(start.unwrap_or_else(|| ps.position()), None, text)
}

#[derive(Clone, Copy)]
pub(crate) struct PositionedText<'a> {
    start: Option<Point>,
    flags: u32,
    rect: Rect,
    bytes: &'a [u8],
    increments: Option<(&'a [u8], CoordinateFormat)>,
}

impl<'a> PositionedText<'a> {
    fn read(order: &'a [u8], format: CoordinateFormat) -> GpiResult<Self> {
        let mut data = &order[4..];
        let width = format.width();
        let start = match order[1] {
            0xf0 => {
                let (point, tail) = data.split_at_checked(2 * width).ok_or(INVALID)?;
                data = tail;
                Some(format.read_point(point))
            }
            0xb0 => None,
            _ => return Err(GpiError::UNSUPPORTED),
        };
        let (header, data) = data.split_at_checked(4 + 4 * width).ok_or(INVALID)?;
        if header[0] & !0xd0 != 0 || header[1] != 0 {
            return Err(INVALID);
        }
        let mut flags = 0;
        for (wire, flag) in [(0x80, CHS_OPAQUE), (0x40, CHS_CLIP), (0x10, CHS_LEAVEPOS)] {
            if header[0] & wire != 0 {
                flags |= flag;
            }
        }
        let mut edges = header[2..2 + 4 * width].chunks_exact(width).map(|edge| format.read(edge));
        let rect = Rect::new(edges.next().unwrap(), edges.next().unwrap(), edges.next().unwrap(), edges.next().unwrap());
        let length = usize::from(u16::from_be_bytes(header[2 + 4 * width..].try_into().unwrap()));
        let (padded, tail) = data.split_at_checked(length + (length & 1)).ok_or(INVALID)?;
        let increments = if tail.is_empty() {
            None
        } else if tail.len() == length * width {
            flags |= CHS_VECTOR;
            Some((tail, format))
        } else {
            return Err(INVALID);
        };
        Ok(Self { start, flags, rect, bytes: &padded[..length], increments })
    }

    fn advance(self, index: usize) -> i32 {
        let (data, format) = self.increments.unwrap();
        let width = format.width();
        format.read(&data[index * width..][..width])
    }

    fn draw(self, ps: &mut Gpi<'_>) -> GpiResult<()> {
        let start = self.start.unwrap_or_else(|| ps.position());
        let font = ps.text_font(None)?;
        let advance = |index| self.advance(index);
        let increments = self.increments.map(|_| &advance as &dyn Fn(usize) -> i32);
        ps.draw_positioned_text(start, font, self.bytes, self.flags, Some(self.rect), increments)
    }
}

pub(crate) fn write_positioned_text(
    start: Option<Point>, text: &TextRun<'_>, output: &mut [u8],
) -> GpiResult<usize> {
    if text.flags & !(CHS_OPAQUE | CHS_CLIP | CHS_LEAVEPOS | CHS_VECTOR) != 0
        || text.flags & (CHS_OPAQUE | CHS_CLIP) != 0 && text.rect.is_none()
        || text.flags & CHS_VECTOR != 0 && text.increments.len() < text.bytes.len()
    {
        return Err(INVALID);
    }
    let rect = if text.flags & (CHS_OPAQUE | CHS_CLIP) != 0 {
        text.rect.unwrap()
    } else if start.is_some() {
        Rect::new(i16::MIN.into(), i16::MIN.into(), i16::MAX.into(), i16::MAX.into())
    } else {
        Rect::new(0, 0, 0, 0)
    };
    let advance = |index| text.increments[index];
    let increments = (text.flags & CHS_VECTOR != 0).then_some(&advance as &dyn Fn(usize) -> i32);
    let mut used = 0;
    emit_positioned_text(start, text.flags, rect, text.bytes, increments, CoordinateFormat::PcLong, |bytes| {
        output.get_mut(used..used + bytes.len()).ok_or(GpiError::CAPACITY)?.copy_from_slice(bytes);
        used += bytes.len();
        Ok(())
    })?;
    Ok(used)
}

fn emit_positioned_text(
    start: Option<Point>, flags: u32, rect: Rect, bytes: &[u8], increments: Option<&dyn Fn(usize) -> i32>,
    format: CoordinateFormat, mut emit: impl FnMut(&[u8]) -> GpiResult<()>,
) -> GpiResult<()> {
    let length = u16::try_from(bytes.len()).map_err(|_| GpiError::CAPACITY)?;
    let width = format.width();
    let coordinate_bytes = width * if start.is_some() { 6 } else { 4 };
    let payload = 4 + coordinate_bytes + bytes.len() + (bytes.len() & 1)
        + usize::from(increments.is_some()) * bytes.len() * width;
    if payload + 4 > MAX_ORDER_DATA {
        return Err(GpiError::CAPACITY);
    }
    let mut header = [0; 32];
    header[..2].copy_from_slice(&[0xfe, if start.is_some() { 0xf0 } else { 0xb0 }]);
    header[2..4].copy_from_slice(&(payload as u16).to_be_bytes());
    let mut offset = 4;
    if let Some(start) = start {
        format.write_point(start, &mut header[offset..offset + 2 * width])?;
        offset += 2 * width;
    }
    for (flag, wire) in [(CHS_OPAQUE, 0x80), (CHS_CLIP, 0x40), (CHS_LEAVEPOS, 0x10)] {
        if flags & flag != 0 {
            header[offset] |= wire;
        }
    }
    offset += 2;
    for edge in [rect.left, rect.bottom, rect.right, rect.top] {
        format.write(edge, &mut header[offset..offset + width])?;
        offset += width;
    }
    header[offset..offset + 2].copy_from_slice(&length.to_be_bytes());
    emit(&header[..offset + 2])?;
    emit(bytes)?;
    if length & 1 != 0 {
        emit(&[0])?;
    }
    if let Some(advance) = increments {
        let mut field = [0u8; 4];
        for index in 0..usize::from(length) {
            format.write(advance(index), &mut field[..width])?;
            emit(&field[..width])?;
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorldBltOrder {
    points: [Point; 4],
    rop: u8,
    options: u8,
    bitmap_tag: u32,
    payload_length: bool,
}

impl WorldBltOrder {
    pub(crate) fn new(points: [Point; 4], rop: u8, options: u8) -> GpiResult<Self> {
        if options > 2 || points[1].x < points[0].x || points[1].y < points[0].y {
            return Err(INVALID);
        }
        Ok(Self { points, rop, options, bitmap_tag: 0, payload_length: false })
    }

    pub(crate) fn uses_source(&self) -> bool {
        dcpu32_gdi::Rop3::from_index(self.rop).uses_source()
    }

    pub(crate) fn with_bitmap_handle(mut self, bitmap: &Bitmap<'_>) -> GpiResult<Self> {
        self.bitmap_tag = u32::try_from(core::ptr::from_ref(bitmap).addr())
            .map_err(|_| GpiError::UNSUPPORTED)?;
        Ok(self)
    }

    pub(crate) fn read_segment(bytes: &[u8], format: CoordinateFormat) -> GpiResult<Self> {
        Self::read(bytes, format, false)
    }

    pub(crate) fn bitmap_handle(&self) -> u32 {
        self.bitmap_tag
    }

    pub(crate) fn draw(self, ps: &mut Gpi<'_>, bitmap: Option<&crate::bitmap::Bitmap<'_>>) -> GpiResult<()> {
        let compression = match self.options {
            0 => crate::bitmap::Compression::Or,
            1 => crate::bitmap::Compression::And,
            _ => crate::bitmap::Compression::Ignore,
        };
        ps.wc_bit_blt(bitmap, &self.points, self.rop, compression)
    }

    fn read(bytes: &[u8], format: CoordinateFormat, metafile: bool) -> GpiResult<Self> {
        let width = format.width();
        if bytes.len() != 30 + 4 * width {
            return Err(INVALID);
        }
        let length = usize::from(bytes[1]);
        let payload_length = length + 2 == bytes.len();
        if !payload_length && length != bytes.len() {
            return Err(INVALID);
        }
        if format == CoordinateFormat::S370Short || bytes[2..4] != [0, 0] {
            return Err(GpiError::UNSUPPORTED);
        }
        let rop = u8::try_from(u16::from_le_bytes([bytes[4], bytes[5]])).map_err(|_| INVALID)?;
        let tag = u32::from_le_bytes(bytes[6..10].try_into().unwrap());
        let flags = u32::from_le_bytes(bytes[10..14].try_into().unwrap());
        // Earlier native writers stored count, options, and ROP in these slots.
        let legacy = rop == 4 && tag <= 2 && flags <= 255
            && (!metafile || tag == 0 || flags > 2)
            && !dcpu32_gdi::Rop3::from_index(flags as u8).uses_source();
        let (rop, tag, flags) = if legacy { (flags as u8, 0, tag) } else { (rop, tag, flags) };
        let options = u8::try_from(flags).map_err(|_| INVALID)?;
        let src = 14 + 4 * width;
        let mut command = Self::new(
            [
                format.read_point(&bytes[14..14 + 2 * width]),
                format.read_point(&bytes[14 + 2 * width..src]),
                CoordinateFormat::PcLong.read_point(&bytes[src..src + 8]),
                CoordinateFormat::PcLong.read_point(&bytes[src + 8..]),
            ],
            rop, options,
        )?;
        if tag == 0 && command.uses_source() {
            return Err(GpiError::UNSUPPORTED);
        }
        command.bitmap_tag = tag;
        command.payload_length = payload_length;
        Ok(command)
    }

    pub(crate) fn write(&self, format: CoordinateFormat, output: &mut [u8]) -> GpiResult<usize> {
        if format == CoordinateFormat::S370Short {
            return Err(GpiError::UNSUPPORTED);
        }
        let width = format.width();
        let len = 30 + 4 * width;
        let output = output.get_mut(..len).ok_or(GpiError::CAPACITY)?;
        let length = (len - 2 * usize::from(self.payload_length)) as u8;
        output[..14].copy_from_slice(&[0xd6, length, 0, 0, self.rop, 0, 0, 0, 0, 0, self.options, 0, 0, 0]);
        output[6..10].copy_from_slice(&self.bitmap_tag.to_le_bytes());
        let src = 14 + 4 * width;
        format.write_point(self.points[0], &mut output[14..14 + 2 * width])?;
        format.write_point(self.points[1], &mut output[14 + 2 * width..src])?;
        CoordinateFormat::PcLong.write_point(self.points[2], &mut output[src..src + 8])?;
        CoordinateFormat::PcLong.write_point(self.points[3], &mut output[src + 8..len])?;
        Ok(len)
    }
}

pub(crate) enum Order<'a> {
    NamedSegment { id: u32, flags: [u8; 2], format: CoordinateFormat, bytes: Option<&'a [u8]> },
    DeviceEscape(i32, &'a [u8]),
    ResetSegmentAttributes,
    Tag(i32),
    ColorTable(ColorTableOrder<'a>),
    CodePage(u32),
    CreateFont(InlineFont<'a>),
    DeleteSetId(i32),
    Display(bool),
    GraphicsField(Rect),
    DefaultView(MatrixLf, MatrixMode),
    Color { index: i32, background: bool, preserve: bool },
    Mix { mode: u8, background: bool, preserve: bool },
    Move(Point),
    PushPosition(Point),
    Line(Point),
    Pel(Point),
    ModelTransform { matrix: MatrixLf, mode: MatrixMode, preserve: bool },
    Pop,
    Box(BoxOrder),
    Delta(i8, i8),
    Marker(Point),
    CurrentMarker,
    MarkerSymbol(u8, bool),
    MarkerSet(u8, bool),
    MarkerBox(Point, bool),
    CharacterBox(Option<Point>, bool),
    CharacterAngle(Point, bool),
    CharacterShear(Point, bool),
    CharacterMode(u8, bool),
    CharacterDirection(u8, bool),
    CharacterSet(u8, bool),
    CharacterColor(i32, bool, bool),
    CharacterMix(crate::MixMode, bool, bool),
    CharacterString(Option<Point>, &'a [u8]),
    PositionedText(PositionedText<'a>),
    Image(ImageOrder<'a>),
    Pattern(u8, bool),
    PatternSet(u8, bool),
    PatternReference(Point, bool),
    LineType(u8, bool),
    LineAttribute(LineAttribute, bool),
    ArcParams(ArcParams, bool),
    PointArc(Option<Point>, Point, Point),
    FullArc(Option<Point>, i32),
    BeginArea(FillMode, bool),
    EndArea,
    Path(PathOrder),
    PartialArc(PartialArc),
    Spline([Point; 3]),
    Fillet(Point, Point),
    SharpFillet(Point, Point, i32),
    WorldBlt(WorldBltOrder),
}

pub(crate) struct ImageOrder<'a> {
    start: Option<Point>,
    width: u16,
    height: u16,
    data: &'a [u8],
}

impl<'a> ImageOrder<'a> {
    fn read(order: &[u8], data: &'a [u8], format: CoordinateFormat) -> GpiResult<(Self, &'a [u8])> {
        let mut header = &order[2..];
        let start = if order[0] == 0xd1 {
            let (point, rest) = header.split_at_checked(2 * format.width()).ok_or(INVALID)?;
            header = rest;
            Some(format.read_point(point))
        } else {
            None
        };
        let &[0, 0, w0, w1, h0, h1] = header else { return Err(INVALID); };
        let width = u16::from_be_bytes([w0, w1]);
        let height = u16::from_be_bytes([h0, h1]);
        if !(1..=2040).contains(&width) || height == 0 {
            return Err(INVALID);
        }
        let stride = usize::from(width).div_ceil(8);
        let mut remaining = height;
        let mut input = data;
        loop {
            let order = first_order(input).ok_or(INVALID)?;
            let rest = &input[order.len()..];
            match order {
                [0] | [0x01, ..] => (),
                [0x92, _, row @ ..] if row.len() == stride && remaining != 0 => remaining -= 1,
                [0x93, 0] if remaining == 0 => {
                    let data = &data[..data.len() - input.len()];
                    return Ok((Self { start, width, height, data }, rest));
                }
                _ => return Err(INVALID),
            }
            input = rest;
        }
    }

    fn draw(self, ps: &mut Gpi<'_>) -> GpiResult<()> {
        if let Some(start) = self.start {
            ps.set_position(start)?;
        }
        let mut input = self.data;
        let orders = core::iter::from_fn(move || {
            let order = first_order(input)?;
            input = &input[order.len()..];
            Some(order)
        });
        let rows = orders.filter(|order| order[0] == 0x92).map(|order| &order[2..]);
        ps.image_rows(i32::from(self.width), i32::from(self.height), rows)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ColorTableOrder<'a> {
    flags: u32,
    format: ColorFormat,
    start: i32,
    words: &'a [u8],
}

impl<'a> ColorTableOrder<'a> {
    fn read(data: &'a [u8]) -> GpiResult<Self> {
        let (header, words) = data.split_at_checked(16).ok_or(INVALID)?;
        let mut arguments = header.chunks_exact(4).map(|word| i32::from_le_bytes(word.try_into().unwrap()));
        let flags = arguments.next().ok_or(INVALID)? as u32;
        let format = match arguments.next().ok_or(INVALID)? {
            0 => ColorFormat::Default,
            1 => ColorFormat::Indexed,
            2 => ColorFormat::Consecutive,
            3 => ColorFormat::Rgb,
            _ => return Err(INVALID),
        };
        let start = arguments.next().ok_or(INVALID)?;
        let count = usize::try_from(arguments.next().ok_or(INVALID)?).map_err(|_| INVALID)?;
        if count.checked_mul(4) != Some(words.len()) {
            return Err(INVALID);
        }
        Ok(Self { flags, format, start, words })
    }

    fn values(self) -> impl ExactSizeIterator<Item = i32> + Clone + 'a {
        self.words.chunks_exact(4).map(|word| i32::from_le_bytes(word.try_into().unwrap()))
    }

    fn playback_flags(self, options: u32) -> u32 {
        (self.flags & !REALIZABLE) | options
    }

    fn apply(self, ps: &mut Gpi<'_>, flags: u32) -> GpiResult<()> {
        ps.apply_log_color_table(flags, self.format, self.start, self.values())
    }
}

#[derive(Clone, Copy)]
pub(crate) enum PathOrder {
    Begin,
    Close,
    End,
    Fill(FillMode),
    Stroke,
    Widen,
    Clip(FillMode),
    ResetClip,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PathPreview {
    Empty,
    Open,
    Ready,
    Widened,
}

impl PathPreview {
    fn advance(&mut self, order: PathOrder) -> GpiResult<()> {
        *self = match (*self, order) {
            (Self::Empty | Self::Ready | Self::Widened, PathOrder::Begin) => Self::Open,
            (Self::Open, PathOrder::Close) => Self::Open,
            (Self::Open, PathOrder::End) => Self::Ready,
            (Self::Ready | Self::Widened, PathOrder::Fill(_) | PathOrder::Stroke | PathOrder::Clip(_)) => Self::Empty,
            (Self::Ready | Self::Widened, PathOrder::Widen) => Self::Widened,
            (current, PathOrder::ResetClip) => current,
            _ => return Err(INVALID),
        };
        Ok(())
    }
}

fn relative_point(point: Point, dx: i8, dy: i8) -> GpiResult<Point> {
    Ok(Point::new(
        point.x.checked_add(i32::from(dx)).ok_or(INVALID)?,
        point.y.checked_add(i32::from(dy)).ok_or(INVALID)?,
    ))
}

/// Track position and the attributes that affect it before executing any order.
pub(crate) struct OrderPreview {
    position: Option<Point>,
    arc: ArcParams,
    stack: [PreviewAttribute; crate::ATTRIBUTE_DEPTH],
    depth: usize,
    base: usize,
}

#[derive(Clone, Copy)]
enum PreviewAttribute {
    Arc(ArcParams),
    Position(Option<Point>),
    Other,
}

impl OrderPreview {
    pub(crate) fn new(ps: &Gpi<'_>, new_frame: bool) -> Self {
        let mut stack = [PreviewAttribute::Other; crate::ATTRIBUTE_DEPTH];
        let base = if new_frame { ps.attr_depth } else { ps.attr_base };
        for (slot, entry) in stack[base..ps.attr_depth].iter_mut().zip(&ps.attr_stack[base..ps.attr_depth]) {
            *slot = match *entry {
                crate::SavedAttribute::ArcParams(params) => PreviewAttribute::Arc(params),
                crate::SavedAttribute::Position(point) => PreviewAttribute::Position(Some(point)),
                _ => PreviewAttribute::Other,
            };
        }
        Self { position: Some(ps.position()), arc: ps.arc_params(), stack, depth: ps.attr_depth, base }
    }

    fn after_ps_reset() -> Self {
        Self {
            position: Some(Point::new(0, 0)),
            arc: ArcParams::CIRCLE,
            stack: [PreviewAttribute::Other; crate::ATTRIBUTE_DEPTH],
            depth: 0,
            base: 0,
        }
    }

    fn push(&mut self, entry: PreviewAttribute) -> GpiResult<()> {
        *self.stack.get_mut(self.depth).ok_or(GpiError::STACK_OVERFLOW)? = entry;
        self.depth += 1;
        Ok(())
    }

    pub(crate) fn advance(&mut self, order: Order) -> GpiResult<()> {
        match order {
            Order::ResetSegmentAttributes => self.position = Some(Point::default()),
            Order::Move(p) | Order::Line(p) | Order::Marker(p) | Order::PointArc(_, _, p) => self.position = Some(p),
            Order::PushPosition(p) => {
                self.push(PreviewAttribute::Position(self.position))?;
                self.position = Some(p);
            }
            Order::Spline([_, _, end]) => self.position = Some(end),
            Order::FullArc(Some(center), _) => self.position = Some(center),
            Order::Box(command) => {
                crate::validate_box_axes(command.axes)?;
                if let Some(start) = command.start {
                    self.position = Some(start);
                }
            }
            // Text advance depends on the font and attributes at playback.
            Order::CharacterString(_, text) if !text.is_empty() => self.position = None,
            Order::CharacterString(Some(start), _) => self.position = Some(start),
            Order::Image(ImageOrder { start: Some(point), .. }) => self.position = Some(point),
            Order::PositionedText(text) => {
                if text.flags & CHS_LEAVEPOS == 0 && !text.bytes.is_empty() {
                    self.position = None;
                } else if let Some(start) = text.start {
                    self.position = Some(start);
                }
            }
            Order::ArcParams(value, preserve) => {
                if preserve {
                    self.push(PreviewAttribute::Arc(self.arc))?;
                }
                self.arc = value;
            }
            Order::Color { preserve: true, .. } | Order::Mix { preserve: true, .. }
            | Order::ModelTransform { preserve: true, .. } | Order::LineType(_, true)
            | Order::MarkerSymbol(_, true) | Order::MarkerSet(_, true) | Order::MarkerBox(_, true)
            | Order::CharacterBox(_, true) | Order::CharacterAngle(_, true) | Order::CharacterShear(_, true)
            | Order::CharacterMode(_, true) | Order::CharacterDirection(_, true)
            | Order::CharacterSet(_, true) | Order::CharacterColor(_, _, true) | Order::CharacterMix(_, _, true)
            | Order::Pattern(_, true)
            | Order::PatternSet(_, true) | Order::PatternReference(_, true)
            | Order::LineAttribute(_, true) => self.push(PreviewAttribute::Other)?,
            Order::Path(PathOrder::Close) => self.position = None,
            Order::Pop => {
                if self.depth == self.base {
                    return Err(INVALID);
                }
                self.depth -= 1;
                match self.stack[self.depth] {
                    PreviewAttribute::Arc(arc) => self.arc = arc,
                    PreviewAttribute::Position(point) => self.position = point,
                    PreviewAttribute::Other => (),
                }
            }
            Order::PartialArc(arc) => {
                let angle = (arc.start % TURN + arc.sweep % TURN) % TURN;
                self.position = Some(self.arc.point(arc.center, arc.scale, angle)?);
            }
            Order::Fillet(_, end) | Order::SharpFillet(_, end, _) => self.position = Some(end),
            Order::Delta(dx, dy) => {
                self.position = self.position.map(|p| relative_point(p, dx, dy)).transpose()?;
            }
            _ => (),
        }
        Ok(())
    }
}

impl Order<'_> {
    pub(crate) fn draw(self, ps: &mut Gpi<'_>) -> GpiResult<()> {
        self.draw_with_visibility(ps, true)
    }

    pub(crate) fn draw_with_visibility(self, ps: &mut Gpi<'_>, visible: bool) -> GpiResult<()> {
        ps.check_drawing()?;
        match self {
            Order::NamedSegment { .. } | Order::DeviceEscape(..) => Ok(()),
            Order::ResetSegmentAttributes => {
                ps.reset_segment_primitives();
                Ok(())
            }
            Order::WorldBlt(command) => command.draw(ps, None),
            Order::Tag(value) => ps.set_tag(value),
            Order::ColorTable(table) => table.apply(ps, table.flags),
            Order::CreateFont(_) | Order::DeleteSetId(_) => Err(GpiError::UNSUPPORTED),
            Order::CodePage(page) => {
                if page == 0 { return Ok(()); }
                ps.set_cp(u16::try_from(page).map_err(|_| INVALID)?)
            }
            Order::Display(enabled) => crate::pmgre::gre_entry5_draw_control(
                ps, 1, u32::from(enabled && visible), 0, crate::pmgre::SET_DRAW_CONTROL,
            ).map(|_| ()),
            Order::GraphicsField(field) => ps.set_graphics_field(field),
            Order::DefaultView(matrix, mode) => ps.set_default_view(&matrix.0, mode),
            // Color orders store logical indices before the rasterizer resolves them.
            Order::Color { index, background, preserve } => ps.store_color(index, background, preserve),
            Order::Mix { mode, background, preserve } => ps.apply_mix_index(u16::from(mode), background, preserve),
            Order::Move(p) => ps.set_position(p),
            Order::PushPosition(p) => ps.push_position(p),
            Order::Line(p) => ps.line(p),
            Order::Pel(p) => ps.set_pel_at(p),
            Order::ModelTransform { matrix, mode, preserve } => ps.apply_model_transform(&matrix.0, mode, preserve),
            Order::Pop => ps.pop_attributes(1),
            Order::Spline(points) => ps.poly_spline(&points),
            Order::Fillet(control, end) => ps.poly_fillet(&[control, end]),
            Order::SharpFillet(control, end, sharpness) => {
                ps.poly_fillet_sharp(&[control, end], &[sharpness])
            }
            Order::Delta(dx, dy) => ps.line(relative_point(ps.position(), dx, dy)?),
            Order::Marker(p) => ps.marker(p),
            Order::CurrentMarker => ps.marker(ps.position()),
            Order::MarkerSymbol(symbol, preserve) => ps.apply_marker(symbol, preserve),
            Order::MarkerSet(set, preserve) => ps.apply_marker_set(set, preserve),
            Order::MarkerBox(size, preserve) => ps.apply_marker_box(size, preserve),
            Order::CharacterBox(size, preserve) => ps.apply_char_box(size, preserve),
            Order::CharacterAngle(angle, preserve) => ps.apply_char_angle(angle, preserve),
            Order::CharacterShear(shear, preserve) => ps.apply_char_shear(shear, preserve),
            Order::CharacterMode(mode, preserve) => ps.apply_char_mode(u16::from(mode), preserve),
            Order::CharacterDirection(direction, preserve) => ps.apply_char_direction(direction, preserve),
            Order::CharacterSet(id, preserve) => ps.apply_char_set(id, preserve),
            Order::CharacterColor(index, background, preserve) => ps.apply_character_attributes(
                core::iter::once(SavedAttribute::CharacterColor(Some(index), background)), preserve,
            ),
            Order::CharacterMix(mode, background, preserve) => ps.apply_character_attributes(
                core::iter::once(SavedAttribute::CharacterMix(Some(mode), background)), preserve,
            ),
            Order::CharacterString(start, text) => draw_moving_text(ps, start, text),
            Order::PositionedText(text) => text.draw(ps),
            Order::Image(image) => image.draw(ps),
            Order::Pattern(symbol, preserve) => ps.apply_pattern(symbol, preserve),
            Order::PatternSet(set, preserve) => ps.apply_pattern_set(set, preserve),
            Order::PatternReference(point, preserve) => ps.apply_pattern_ref_point(point, preserve),
            Order::Box(command) => {
                crate::validate_box_axes(command.axes)?;
                if let Some(start) = command.start {
                    ps.set_position(start)?;
                }
                ps.rounded_box(command.diagonal, command.axes, command.style)
            }
            Order::BeginArea(fill, boundary) => ps.begin_area(fill, boundary),
            Order::EndArea => ps.end_area(),
            Order::Path(order) => match order {
                PathOrder::Begin => ps.begin_path(1),
                PathOrder::Close => ps.close_figure(),
                PathOrder::End => ps.end_path(),
                PathOrder::Fill(mode) => ps.fill_path(1, mode),
                PathOrder::Stroke => ps.stroke_path(1, 0),
                PathOrder::Widen => ps.modify_path(1, crate::path::MPATH_STROKE),
                PathOrder::Clip(mode) => ps.select_metafile_clip_path(mode, visible),
                PathOrder::ResetClip => ps.set_clip_path(0, FillMode::Alternate, None),
            },
            Order::LineType(value, preserve) => ps.apply_line_style(LineStyle::from_os2(i32::from(value)), preserve),
            Order::LineAttribute(attr, preserve) => ps.apply_line_attribute(attr, preserve),
            Order::ArcParams(params, preserve) => ps.apply_arc_params(params, preserve),
            Order::PointArc(start, through, end) => {
                if let Some(start) = start {
                    ps.set_position(start)?;
                }
                ps.point_arc(through, end)
            }
            Order::FullArc(center, scale) => {
                if let Some(center) = center {
                    ps.set_position(center)?;
                }
                ps.draw_full_arc(BoxStyle::Frame, scale)
            }
            Order::PartialArc(arc) => {
                if let Some(from) = arc.from {
                    ps.set_position(from)?;
                }
                ps.draw_partial_arc(arc.center, arc.scale, arc.start, arc.sweep % TURN)
            }
        }
    }
}

pub struct Metafile<'a> {
    bytes: &'a mut [u8],
    readers: core::sync::atomic::AtomicU32,
}

enum OrderSource {
    Element,
    Retained,
    Metafile { interrupted: bool },
}

/// Read a consecutive run of Graphics Data fields without copying the metafile.
#[derive(Default)]
pub struct GraphicsDataReader<'a> {
    pending: Option<&'a [u8]>,
    fields: &'a [u8],
}

impl GraphicsDataReader<'_> {
    /// Copy at most one field's remaining payload. None indicates the end of the run.
    pub fn read(&mut self, output: &mut [u8]) -> GpiResult<Option<usize>> {
        let payload = if let Some(payload) = self.pending {
            payload
        } else {
            if self.fields.is_empty() {
                return Ok(None);
            }
            let (kind, payload) = field(&mut self.fields)?;
            if kind != 0xeebb {
                self.fields = &[];
                return Ok(None);
            }
            payload
        };
        let count = output.len().min(payload.len());
        output[..count].copy_from_slice(&payload[..count]);
        self.pending = (count < payload.len()).then_some(&payload[count..]);
        Ok(Some(count))
    }
}

/// One mapped font in the OS/2 1.10 MET layout.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub struct MetafileFont {
    pub name: [u8; 8],
    pub local_id: u8,
    /// Packed OS/2 1.1 FATTRS.
    pub attributes: [u8; 58],
}

pub(crate) struct InlineFont<'a> {
    name: [u8; 8],
    id: u8,
    attrs: FontAttrs<'a>,
}

impl<'a> InlineFont<'a> {
    fn read(data: &'a [u8]) -> GpiResult<Self> {
        let (header, attrs) = data.split_at_checked(12).ok_or(INVALID)?;
        if attrs.len() != 58 {
            return Err(INVALID);
        }
        let id = i32::from_le_bytes(header[8..].try_into().unwrap());
        if !(1..=254).contains(&id) {
            return Err(INVALID);
        }
        let mut attrs = FontAttrs::parse(attrs)?;
        // A source lMatch identifies a strike in the source font catalog.
        attrs.match_id = 0;
        Ok(Self { name: header[..8].try_into().unwrap(), id: id as u8, attrs })
    }

    fn resolve(&self, ps: &Gpi<'_>, page: u16) -> GpiResult<crate::logical_font::Binding> {
        ps.resolve_log_font(Some(self.name), &self.attrs, page).map(|(binding, _)| binding)
    }

    fn install(self, ps: &mut Gpi<'_>) -> GpiResult<()> {
        let binding = self.resolve(ps, ps.query_cp())?;
        let set = ps.retain_font_binding(binding)?;
        let slot = usize::from(self.id - 1);
        if ps.set_ids[slot].is_some() {
            ps.delete_set_id(i32::from(self.id))?;
        }
        ps.set_ids[slot] = Some(set);
        Ok(())
    }
}

/// Enumerate Map Coded Font fields until End Document.
#[derive(Default)]
pub struct MetafileFonts<'a> {
    fields: &'a [u8],
}

fn mapped_font_details(payload: &[u8]) -> GpiResult<&[u8]> {
    // The font attributes follow at byte 26 of the full MCF.
    payload.get(26 - 8..26 - 8 + 57).ok_or(INVALID)
}

impl MetafileFonts<'_> {
    pub fn read(&mut self) -> GpiResult<Option<MetafileFont>> {
        let mut fields = self.fields;
        while !fields.is_empty() {
            match field(&mut fields)? {
                (0xab8a, payload) => {
                    let details = mapped_font_details(payload)?;
                    let word = |offset| u16::from_be_bytes([details[offset], details[offset + 1]]);
                    let registry = word(51);
                    let flags = details[8];
                    let selection = u16::from(details[2] > 5) * 0x20
                        | u16::from(flags & 0x80 != 0)
                        | u16::from(flags & 0x40 != 0) * 2
                        | u16::from(flags & 0x08 != 0) * 0x10;
                    let mut attributes = [0; 58];
                    attributes[..2].copy_from_slice(&58u16.to_le_bytes());
                    attributes[2..4].copy_from_slice(&selection.to_le_bytes());
                    attributes[4..8].copy_from_slice(&i32::from(registry as i16).to_le_bytes());
                    attributes[8..40].copy_from_slice(&details[19..51]);
                    attributes[40..42].copy_from_slice(&registry.to_le_bytes());
                    attributes[42..44].copy_from_slice(&word(53).to_le_bytes());
                    attributes[44..48].copy_from_slice(&u32::from(word(4)).to_le_bytes());
                    attributes[48..52].copy_from_slice(&u32::from(word(6)).to_le_bytes());
                    attributes[52] = details[9];
                    attributes[54] = details[12];
                    attributes[56] = details[56];
                    let name = payload[6..14].try_into().map_err(|_| INVALID)?;
                    self.fields = fields;
                    return Ok(Some(MetafileFont { name, local_id: payload[17], attributes }));
                }
                (0xa9a8, _) => break,
                _ => (),
            }
        }
        self.fields = &[];
        Ok(None)
    }
}

fn write_description(description: &[u8], output: &mut [u8]) -> usize {
    let len = description.len().min(output.len() - 1);
    output[..len].copy_from_slice(&description[..len]);
    output[len] = 0;
    len + 1
}

/// Native GpiPlayMetaFile options and caller-owned output and scratch storage.
pub struct PlayMetafile<'a, 'device> {
    pub options: &'a [i32],
    pub renumbered_segments: Option<&'a mut i32>,
    pub description: &'a mut [u8],
    pub scratch: &'a mut [u8],
    /// The printer HDC attached to the target PS, when replaying driver escapes.
    pub printer: Option<&'a crate::device::NativeDc<'device>>,
}

/// Release an in-memory metafile handle. Its backing buffer belongs to the caller.
#[inline(always)]
pub fn delete_metafile(handle: &mut Option<Metafile<'_>>) -> GpiResult<()> {
    handle.as_ref().ok_or(GpiError::INVALID_HANDLE)?.check_writable()?;
    *handle = None;
    Ok(())
}

impl<'a> Metafile<'a> {
    pub fn load(bytes: &'a mut [u8]) -> GpiResult<Self> {
        Self::validate(bytes)?;
        Ok(Self { bytes, readers: core::sync::atomic::AtomicU32::new(0) })
    }

    pub fn start_read_request(&self) -> GpiResult<()> {
        use core::sync::atomic::Ordering::Relaxed;
        self.readers.fetch_update(Relaxed, Relaxed, |count| {
            (count < u32::from(u16::MAX)).then_some(count + 1)
        }).map(|_| ()).map_err(|_| GpiError::CAPACITY)
    }

    pub fn end_read_request(&self) -> GpiResult<()> {
        use core::sync::atomic::Ordering::Relaxed;
        self.readers.fetch_update(Relaxed, Relaxed, |count| count.checked_sub(1))
            .map(|_| ()).map_err(|_| GpiError::INVALID_PARAMETER)
    }

    #[inline(always)]
    fn check_writable(&self) -> GpiResult<()> {
        if self.readers.load(core::sync::atomic::Ordering::Relaxed) != 0 {
            return Err(GpiError::METAFILE_IN_USE);
        }
        Ok(())
    }

    fn validate(bytes: &[u8]) -> GpiResult<()> {
        let mut input = bytes;
        if field(&mut input)?.0 != 0xa8a8 {
            return Err(INVALID);
        }
        loop {
            match field(&mut input)?.0 {
                0xa8a8 => return Err(INVALID),
                0xa9a8 => {
                    return if input.is_empty() {
                        Ok(())
                    } else {
                        Err(INVALID)
                    }
                }
                _ => (),
            }
        }
    }

    #[inline]
    pub fn bytes(&self) -> &[u8] {
        self.bytes
    }

    pub fn copy_to<'b>(&self, storage: &'b mut [u8]) -> GpiResult<Metafile<'b>> {
        let dst = storage
            .get_mut(..self.bytes.len())
            .ok_or(GpiError::CAPACITY)?;
        dst.copy_from_slice(self.bytes);
        Metafile::load(dst)
    }

    pub fn query_bits(&self, offset: usize, out: &mut [u8]) -> GpiResult<()> {
        let bytes = self
            .bytes
            .get(offset..)
            .and_then(|b| b.get(..out.len()))
            .ok_or(INVALID)?;
        out.copy_from_slice(bytes);
        Ok(())
    }

    pub fn set_bits(&mut self, offset: usize, data: &[u8]) -> GpiResult<()> {
        self.check_writable()?;
        self.bytes
            .get_mut(offset..)
            .and_then(|b| b.get_mut(..data.len()))
            .ok_or(INVALID)?
            .copy_from_slice(data);
        Ok(())
    }

    fn description(&self) -> GpiResult<&[u8]> {
        let mut input = &self.bytes[..];
        let (kind, document) = field(&mut input)?;
        if kind != 0xa8a8 {
            return Err(INVALID);
        }
        let mut triplets = document.get(10..).unwrap_or_default();
        while let Some(&size) = triplets.first() {
            let size = usize::from(size);
            let (triplet, rest) = triplets.split_at_checked(size).ok_or(INVALID)?;
            let (&kind, data) = triplet.get(1..).and_then(|b| b.split_first()).ok_or(INVALID)?;
            if kind == 0x65 {
                return Ok(data);
            }
            triplets = rest;
        }
        Ok(&[])
    }

    /// Copy the document description and return the byte count including the terminator.
    pub fn query_description(&self, output: &mut [u8]) -> GpiResult<usize> {
        if output.is_empty() {
            return Err(INVALID);
        }
        Ok(write_description(self.description()?, output))
    }

    fn first_document_field(&self, wanted: u16) -> GpiResult<Option<&[u8]>> {
        self.find_document_field(wanted).map(|field| field.map(|(payload, _)| payload))
    }

    fn document_fields(&self) -> GpiResult<&[u8]> {
        let mut input = &self.bytes[..];
        if field(&mut input)?.0 != 0xa8a8 {
            return Err(INVALID);
        }
        Ok(input)
    }

    fn find_document_field(&self, wanted: u16) -> GpiResult<Option<(&[u8], &[u8])>> {
        let mut input = self.document_fields()?;
        loop {
            match field(&mut input)? {
                (kind, payload) if kind == wanted => return Ok(Some((payload, input))),
                (0xa9a8, _) => return Ok(None),
                (0xa8fb, name) => skip_bitmap_image(&mut input, name)?,
                _ => (),
            }
        }
    }

    pub fn first_graphics_data(&self) -> GpiResult<GraphicsDataReader<'_>> {
        Ok(match self.find_document_field(0xeebb)? {
            Some((payload, fields)) => GraphicsDataReader { pending: Some(payload), fields },
            None => GraphicsDataReader::default(),
        })
    }

    pub fn mapped_fonts(&self) -> GpiResult<MetafileFonts<'_>> {
        Ok(MetafileFonts { fields: self.document_fields()? })
    }

    /// Reads an OS/2 1.10 uncompressed Image Object and its indexed palette into caller-owned storage.
    pub fn read_bitmap<'b>(
        &self, id: u32, palette: &'b mut [Rgb], storage: &'b mut [u8],
    ) -> GpiResult<Option<Bitmap<'b>>> {
        // PMGPI writes the nibbles of each little-endian tag byte as 0x30–0x3f.
        let name = image_name(id.to_le_bytes());
        let mut fields = self.document_fields()?;
        loop {
            match field(&mut fields)? {
                (0xa8fb, payload) if payload == name => break,
                (0xa8fb, other) => skip_bitmap_image(&mut fields, other)?,
                (0xa9a8, _) => return Ok(None),
                _ => (),
            }
        }
        let image_fields = fields;
        loop {
            match field(&mut fields)?.0 {
                0xa6fb => break,
                0xa8c6 | 0xa9c6 | 0xa877 | 0xb077 | 0xa977 | 0xa8c7 | 0xab77 | 0xa9c7 => (),
                _ => return Err(INVALID),
            }
        }
        let (kind, header) = field(&mut fields)?;
        let &[0x91, 1, 0xff, 0x94, 9, 2, _, _, _, _, h0, h1, w0, w1,
            0x95, 2, 3, 3, 0x96, 1, element_bits, 0x98, 2, 1, bits, ref color_info @ ..] = header else {
            return Err(INVALID);
        };
        if kind != 0xeefb || element_bits != bits {
            return Err(INVALID);
        }
        let palette_id = match (bits, color_info) {
            (1, &[0x97, 1, _]) | (24, &[0x9b, 10, 0, 0, 0, 1, 0, 0, 0, 8, 8, 8]) => None,
            (4 | 8, &[0x97, 1, id]) => Some(id),
            _ => return Err(INVALID),
        };
        let info = BitmapInfo {
            width: u16::from_be_bytes([w0, w1]),
            height: u16::from_be_bytes([h0, h1]),
            bits: u16::from(bits),
        };
        let size = info.byte_len()?;
        let storage = storage.get_mut(..size).ok_or(GpiError::CAPACITY)?;
        let colors = palette_id.map_or(0, |_| info.colors());
        let palette = palette.get_mut(..colors).ok_or(GpiError::CAPACITY)?;

        // Check the whole object before writing to the application's bitmap buffer.
        let data_fields = fields;
        let mut total = 0usize;
        loop {
            let (raster, end) = bitmap_image_data(&mut fields)?;
            total = total.checked_add(raster.len()).filter(|&n| n <= size).ok_or(INVALID)?;
            match (end, total == size) {
                (true, true) => break,
                (false, false) => (),
                _ => return Err(INVALID),
            }
        }
        if field(&mut fields)? != (0xa9fb, name.as_slice()) {
            return Err(INVALID);
        }
        if let Some(id) = palette_id {
            let mut decoded = [Rgb::BLACK; 256];
            bitmap_image_palette(image_fields, id, &mut decoded[..colors])?;
            palette.copy_from_slice(&decoded[..colors]);
        }
        let mut fields = data_fields;
        let mut rest = &mut storage[..];
        while !rest.is_empty() {
            let (raster, _) = bitmap_image_data(&mut fields)?;
            let (chunk, tail) = rest.split_at_mut(raster.len());
            chunk.copy_from_slice(raster);
            rest = tail;
        }
        Bitmap::new(info, palette, storage).map(Some)
    }

    fn load_mapped_fonts(&self, ps: &mut Gpi<'_>, mut page: u16, apply: bool) -> GpiResult<u16> {
        let mut fonts = self.mapped_fonts()?;
        while let Some(font) = fonts.read()? {
            let mut attrs = FontAttrs::parse(&font.attributes)?;
            if font.local_id == 0 {
                if attrs.code_page != 0 {
                    if !crate::codepage::supported(attrs.code_page) {
                        return Err(INVALID);
                    }
                    page = attrs.code_page;
                    if apply {
                        ps.set_cp(page)?;
                    }
                }
                continue;
            }
            if font.local_id == 255 {
                return Err(INVALID);
            }
            // lMatch is local to the source catalog. Use the recorded attributes here.
            attrs.match_id = 0;
            let (binding, _) = ps.resolve_log_font(Some(font.name), &attrs, page)?;
            if apply {
                ps.set_ids[usize::from(font.local_id - 1)] = Some(ps.retain_font_binding(binding)?);
            }
        }
        Ok(page)
    }

    /// Read the code page from the first OS/2 1.10 Map Coded Font field.
    pub fn query_code_page(&self) -> GpiResult<u16> {
        let Some(payload) = self.first_document_field(0xab8a)? else { return Ok(0); };
        // PMGPI 1.10 skips 26 bytes from the field start and maps the
        // next 57 bytes. The code page is at byte 53 of that span.
        let font = mapped_font_details(payload)?;
        Ok(u16::from_be_bytes([font[53], font[54]]))
    }

    fn logical_color_table(&self) -> GpiResult<(ColorFormat, &[u8])> {
        let Some(payload) = self.first_document_field(0xb077)? else {
            return Ok((ColorFormat::Default, &[]));
        };
        let &[_, _, table_id, ref lists @ ..] = payload else { return Err(INVALID); };
        if table_id != 0 || lists.is_empty() {
            return Ok((ColorFormat::Default, &[]));
        }
        let [len, kind, ..] = lists else { return Err(INVALID); };
        if *kind == 2 {
            if *len != 10 || lists.len() < 10 {
                return Err(INVALID);
            }
            return Ok((ColorFormat::Rgb, &[]));
        }
        Ok((ColorFormat::Indexed, lists))
    }

    /// Read the first CAT resource as OS/2 1.10 index/RGB pairs or direct RGB.
    pub fn query_logical_color_table(&self, output: &mut [i32]) -> GpiResult<(ColorFormat, usize)> {
        let (format, mut lists) = self.logical_color_table()?;
        let mut written = 0;
        for pair in output.chunks_exact_mut(2) {
            let Some(values) = next_color_pair(&mut lists)? else { break; };
            pair.copy_from_slice(&values);
            written += 2;
        }
        Ok((format, written))
    }

    fn validated_logical_color_table(&self) -> GpiResult<(ColorFormat, &[u8])> {
        let (format, entries) = self.logical_color_table()?;
        let mut validation = entries;
        while let Some([index, rgb]) = next_color_pair(&mut validation)? {
            if u8::try_from(index).is_err() || !(0..=0xffffff).contains(&rgb) {
                return Err(GpiError::INVALID_COLOR);
            }
        }
        Ok((format, entries))
    }

    fn install_logical_color_table(
        ps: &mut Gpi<'_>, flags: u32, format: ColorFormat, mut entries: &[u8],
    ) -> GpiResult<()> {
        ps.create_log_color_table(flags | RESET, format, 0, &[])?;
        while let Some([index, rgb]) = next_color_pair(&mut entries)? {
            ps.set_logical_color(index as u8, Rgb::from_u32(rgb as u32))?;
        }
        Ok(())
    }

    fn original_viewing_transform(&self) -> GpiResult<Option<MatrixLf>> {
        let Some(mut parameters) = self.first_document_field(0xa6bb)? else { return Ok(None); };
        let mut transform = None;
        while !parameters.is_empty() {
            let (kind, data) = descriptor_parameter(&mut parameters)?;
            if kind == 0x21 && data.first() == Some(&0x07) {
                let bytes = viewing_transform_bytes(data)?;
                let mut matrix = MatrixLf::IDENTITY;
                for ((_, index), value) in AFFINE_FIELDS.into_iter().zip(bytes.chunks_exact(4)) {
                    matrix.0[index] = i32::from_le_bytes(value.try_into().map_err(|_| INVALID)?);
                }
                transform = Some(matrix);
            }
        }
        Ok(transform)
    }

    /// Return whether a GDD was found. Optional defaults preserve caller values when absent.
    pub fn query_graphics_descriptor(&self, output: &mut GraphicsDescriptorInfo) -> GpiResult<bool> {
        let Some(mut parameters) = self.first_document_field(0xa6bb)? else { return Ok(false); };
        let mut info = *output;
        let mut picture = None;
        let mut geometry = None;
        let mut subset_geometry = 5;
        while !parameters.is_empty() {
            let (kind, data) = descriptor_parameter(&mut parameters)?;
            match kind {
                0xf6 => picture = Some(data),
                0xf7 => subset_geometry = *data.get(6).ok_or(INVALID)?,
                0x21 => match data.first().ok_or(INVALID)? {
                    0x07 => info.viewing_transform.copy_from_slice(viewing_transform_bytes(data)?),
                    0x08 => geometry = Some(*data.get(6).ok_or(INVALID)?),
                    0x0f => info.default_format_0f = u32::from(descriptor_display_enabled(data)?),
                    _ => (),
                },
                _ => (),
            }
        }
        let picture = picture.ok_or(INVALID)?;
        let &[flags, _, size_format, units, ..] = picture else { return Err(INVALID); };
        let (resolution, x, y) = match size_format {
            4 => {
                let word = |offset| picture.get(offset..offset + 2).and_then(|b| b.try_into().ok());
                (u32::from(u16::from_be_bytes(word(4).ok_or(INVALID)?)),
                 i32::from(i16::from_be_bytes(word(12).ok_or(INVALID)?)),
                 i32::from(i16::from_be_bytes(word(16).ok_or(INVALID)?)))
            }
            5 => {
                let word = |offset| picture.get(offset..offset + 4).and_then(|b| b.try_into().ok());
                (u32::from_be_bytes(word(4).ok_or(INVALID)?),
                 i32::from_be_bytes(word(20).ok_or(INVALID)?),
                 i32::from_be_bytes(word(28).ok_or(INVALID)?))
            }
            _ => return Err(INVALID),
        };
        let &(units, _, _, _) = PICTURE_UNITS.iter()
            .find(|&&(_, descriptor_flags, measure, density)| (descriptor_flags, measure, density) == (flags, units, resolution))
            .ok_or(INVALID)?;
        let format = match geometry.unwrap_or(subset_geometry) {
            4 => GPIF_SHORT,
            5 => GPIF_LONG,
            _ => return Err(INVALID),
        };
        info.ps_options = units | format;
        info.upper_right = Point::new(x, y);
        *output = info;
        Ok(true)
    }

    /// Count the clip path slots a queued printer PS needs for this job.
    pub fn spool_clip_slots(&self, scratch: &mut [u8]) -> GpiResult<usize> {
        use crate::device::{DEVESC_ABORTDOC, DEVESC_ENDDOC, DEVESC_STARTDOC, DEVESC_STD_JOURNAL};
        let mut clips = 0;
        self.visit(scratch, |order, _, _| match order {
            // These orders affect the job itself or an external journal.
            Order::DeviceEscape(DEVESC_STARTDOC | DEVESC_ENDDOC | DEVESC_ABORTDOC | DEVESC_STD_JOURNAL, _) =>
                Err(INVALID),
            Order::Path(PathOrder::Clip(_)) => {
                clips += 1;
                Ok(())
            }
            _ => Ok(()),
        })?;
        self.description()?;
        Ok(clips)
    }

    /// Print one IBM_Q_STD spool file to a dedicated queued printer PS.
    /// The caller owns the job title, playback scratch space, and clip path slots.
    pub fn print_spool(
        &self, dc: &crate::device::NativeDc<'_>, ps: &mut Gpi<'_>,
        title: &[u8], scratch: &mut [u8],
    ) -> GpiResult<()> {
        use crate::device::{
            DeviceEscape, DEVESC_ABORTDOC, DEVESC_ENDDOC, DEVESC_FLUSHOUTPUT,
            DEVESC_STARTDOC, GRES_ALL, OD_QUEUED,
        };
        if ps.native_device_handle() != dc.handle()
            || !matches!(ps.surface.printer, Some((OD_QUEUED, _)))
        {
            return Err(GpiError::INVALID_HANDLE);
        }
        ps.check_metafile_clip_storage(self.spool_clip_slots(scratch)?)?;

        let escape = |code, input| {
            let mut request = DeviceEscape { input, output: &mut [], written: 0, presentation: None };
            if dc.escape(code, &mut request) == 1 { Ok(()) } else { Err(GpiError::DEVICE_ERROR) }
        };
        escape(DEVESC_STARTDOC, title)?;
        let result = (|| {
            escape(DEVESC_FLUSHOUTPUT, &[])?;
            ps.reset_ps_state(GRES_ALL)?;
            // IBMPRINT.DLL 4.99, segment 9: draw with fonts and realizable colors.
            self.play_picture(ps, scratch, Some(REALIZABLE), false, true, None, true, Some(dc))?;
            escape(DEVESC_ENDDOC, &[])
        })();
        if result.is_err() {
            let _ = escape(DEVESC_ABORTDOC, &[]);
        }
        result
    }

    pub fn play_with_options(
        &self,
        ps: &mut Gpi<'_>,
        segments: &mut crate::segments::SegmentStore<'_>,
        request: &mut PlayMetafile<'_, '_>,
    ) -> GpiResult<()> {
        if segments.open_segment().is_some() || request.options.len() > 10 {
            return Err(INVALID);
        }
        let option = |index| request.options.get(index).copied().unwrap_or(0);
        let suppress = match option(5) {
            0 | 1 => false,
            2 => true,
            _ => return Err(INVALID),
        };
        let reset = match option(4) {
            0 | 1 => false,
            2 => true,
            _ => return Err(INVALID),
        };
        if !suppress {
            if request.printer.is_some_and(|dc| {
                ps.surface.printer.is_none() || ps.native_device_handle() != dc.handle()
            }) {
                return Err(GpiError::INVALID_HANDLE);
            }
            for (index, &value) in request.options.iter().enumerate() {
                match (index, value) {
                    (0 | 8, 0) | (1..=6 | 9, 0 | 1) | (7, 0..=2) => (),
                    (1, 4) | (3, 3) | (4, 2) | (6, 3) => (),
                    _ => return Err(INVALID),
                }
            }
        }
        let description = self.description()?.split(|&byte| byte == 0).next().unwrap_or_default();
        if suppress {
            Self::validate(self.bytes)?;
            if reset {
                self.reset_presentation_space(ps, segments)?;
            }
        } else {
            // RES_RESET returns playback to the default drawing mode.
            let mode = if reset { crate::segments::DrawMode::Draw } else { segments.metafile_draw_mode() };
            if mode.retains() {
                self.check_retained_segments(ps, segments, request.scratch)?;
            }
            let color_flags = (option(6) == 3).then_some(if option(7) == 2 { 0 } else { REALIZABLE });
            self.play_picture(
                ps, request.scratch, color_flags, option(1) == 4, option(3) == 3,
                reset.then_some(&mut *segments), mode.draws(), request.printer,
            )?;
            if mode.retains() {
                self.visit(request.scratch, |order, _, _| {
                    if let Order::NamedSegment { id, flags, format, bytes } = order {
                        segments.retain_metafile_segment(id, flags, format, bytes.ok_or(INVALID)?, ps.viewing_transform())?;
                    }
                    Ok(())
                })?;
            }
        }
        if let Some(count) = request.renumbered_segments.as_deref_mut() {
            *count = 0;
        }
        if !request.description.is_empty() {
            write_description(description, request.description);
        }
        Ok(())
    }

    fn check_retained_segments(
        &self, ps: &Gpi<'_>, segments: &crate::segments::SegmentStore<'_>, scratch: &mut [u8],
    ) -> GpiResult<()> {
        use crate::segments::{SegmentStore, SEGMENT_CAPACITY};
        let mut ids = [0; SEGMENT_CAPACITY];
        let mut count = 0;
        let mut length = 0usize;
        self.visit(scratch, |order, _, _| {
            let Order::NamedSegment { id, format, bytes, .. } = order else { return Ok(()); };
            if ps.is_micro() || !ps.allows_segment_name(id as i32)
                || ids[..count].contains(&id) || segments.element_count(id) != Err(GpiError::INVALID_HANDLE)
            {
                return Err(INVALID);
            }
            *ids.get_mut(count).ok_or(GpiError::CAPACITY)? = id;
            count += 1;
            let bytes = bytes.ok_or(INVALID)?;
            let size = SegmentStore::metafile_order_bytes(bytes, format, None)?;
            length = length.checked_add(size).ok_or(GpiError::CAPACITY)?;
            Ok(())
        })?;
        segments.check_metafile_capacity(count, length)
    }

    fn reset_presentation_space(
        &self, ps: &mut Gpi<'_>, segments: &mut crate::segments::SegmentStore<'_>,
    ) -> GpiResult<()> {
        let mut info = GraphicsDescriptorInfo::default();
        if self.query_graphics_descriptor(&mut info)? {
            ps.set_ps(segments, info.upper_right, info.ps_options)
        } else {
            ps.reset_ps(segments, crate::device::GRES_ALL)
        }
    }

    /// The caller provides temporary space for one graphics object. Orders may
    /// cross field boundaries. A bitmap blit also needs room for its source raster.
    pub fn play(&self, ps: &mut Gpi<'_>, scratch: &mut [u8]) -> GpiResult<()> {
        self.play_picture(ps, scratch, None, false, false, None, true, None)
    }

    fn play_picture(
        &self, ps: &mut Gpi<'_>, scratch: &mut [u8], color_flags: Option<u32>, original_view: bool,
        import_fonts: bool,
        reset: Option<&mut crate::segments::SegmentStore<'_>>,
        draws: bool,
        printer: Option<&crate::device::NativeDc<'_>>,
    ) -> GpiResult<()> {
        ps.with_stop_checks(|ps| {
            Self::validate(self.bytes)?;
            let mut preview = if reset.is_some() {
                OrderPreview::after_ps_reset()
            } else {
                OrderPreview::new(ps, true)
            };
            let mut contour = PathPreview::Empty;
            let mut clips = 0;
            let page = if reset.is_some() { ps.initial_code_page } else { ps.query_cp() };
            let mut preview_page = if import_fonts { self.load_mapped_fonts(ps, page, false)? } else { page };
            self.visit(scratch, |order, raster, _| {
                ps.check_drawing()?;
                if let Order::WorldBlt(command) = order {
                    self.play_world_blt(command, raster, None)?;
                }
                if import_fonts {
                    match &order {
                        Order::CodePage(0) => (),
                        Order::CodePage(code_page) => {
                            preview_page = u16::try_from(*code_page).ok()
                                .filter(|&value| crate::codepage::supported(value)).ok_or(INVALID)?;
                        }
                        Order::CreateFont(font) => {
                            font.resolve(ps, preview_page)?;
                        }
                        _ => (),
                    }
                }
                if let (Order::ColorTable(table), Some(flags)) = (&order, color_flags) {
                    crate::color::validate_table(table.playback_flags(flags), table.format, table.start, table.values())?;
                }
                if let Order::Path(command) = order {
                    if contour != PathPreview::Open && reset.is_none() && ps.path.capturing() {
                        return Err(INVALID);
                    }
                    contour.advance(command)?;
                    clips += usize::from(matches!(command, PathOrder::Clip(_)));
                }
                preview.advance(order)
            })?;
            if contour == PathPreview::Open {
                return Err(INVALID);
            }
            if draws {
                ps.check_metafile_clip_storage(clips)?;
            }
            let colors = color_flags
                .map(|flags| self.validated_logical_color_table().map(|(format, entries)| (flags, format, entries)))
                .transpose()?;
            ps.check_drawing()?;
            let view = if original_view { self.original_viewing_transform()? } else { None };
            if let Some(segments) = reset {
                self.reset_presentation_space(ps, segments)?;
            }
            if let Some(view) = view {
                ps.set_viewing_transform(&view.0, MatrixMode::Replace)?;
            }
            if let Some((flags, format, entries)) = colors {
                Self::install_logical_color_table(ps, flags, format, entries)?;
            }
            if import_fonts {
                self.load_mapped_fonts(ps, page, true)?;
            }
            ps.with_attribute_frame(false, |ps| self.visit(scratch, |order, raster, visible| {
                let display = ps.display_enabled;
                ps.display_enabled &= visible;
                let result = match order {
                    Order::DeviceEscape(code, input) => printer.map_or(Ok(()), |dc| dc.play_escape(code, input)),
                    Order::WorldBlt(command) if draws => self.play_world_blt(command, raster, Some(ps)),
                    Order::CodePage(_) | Order::CreateFont(_) | Order::DeleteSetId(_) if !import_fonts => Ok(()),
                    Order::CreateFont(font) => font.install(ps),
                    Order::DeleteSetId(id) => ps.delete_set_id(id),
                    Order::ColorTable(table) => match color_flags {
                        Some(flags) => table.apply(ps, table.playback_flags(flags)),
                        None => Ok(()),
                    },
                    Order::GraphicsField(_) | Order::DefaultView(..) if !original_view => Ok(()),
                    Order::Display(_) => order.draw(ps),
                    _ if !draws => Ok(()),
                    _ => order.draw_with_visibility(ps, visible),
                };
                if !visible {
                    ps.display_enabled = display;
                }
                result
            }))
        })
    }

    fn play_world_blt(
        &self, command: WorldBltOrder, raster: &mut [u8], ps: Option<&mut Gpi<'_>>,
    ) -> GpiResult<()> {
        let mut palette = [Rgb::BLACK; 256];
        let (command, bitmap) = if command.bitmap_tag == 0 {
            (command, None)
        } else {
            match self.read_bitmap(command.bitmap_tag, &mut palette, raster)? {
                Some(bitmap) => (command, Some(bitmap)),
                // Old source-free ROP_ZERO orders with flags 1/2 are also
                // syntactically valid ROP 4 orders with a resource tag of 1/2.
                None if command.rop == 4 && command.options == 0 && command.bitmap_tag <= 2 => {
                    (WorldBltOrder::new(command.points, 0, command.bitmap_tag as u8)?, None)
                }
                None => return Err(INVALID),
            }
        };
        if let Some(ps) = ps {
            command.draw(ps, bitmap.as_ref())?;
        }
        Ok(())
    }

    pub(crate) fn validate_element(data: &[u8], wide: bool) -> GpiResult<()> {
        Self::validate_element_at(data, wide).map_err(|(_, error)| error)
    }

    pub(crate) fn validate_element_at(data: &[u8], wide: bool) -> Result<(), (usize, GpiError)> {
        if data.len() > MAX_ORDER_DATA {
            return Err((0, GpiError::CAPACITY));
        }
        Self::element_orders(data, wide, |_| Ok(()))
    }

    pub(crate) fn draw_element(data: &[u8], wide: bool, ps: &mut Gpi<'_>) -> GpiResult<()> {
        Self::draw_element_at(data, wide, ps).map_err(|(_, error)| error)
    }

    pub(crate) fn draw_element_at(
        data: &[u8], wide: bool, ps: &mut Gpi<'_>,
    ) -> Result<(), (usize, GpiError)> {
        let mut preview = OrderPreview::new(ps, false);
        Self::element_orders(data, wide, |order| preview.advance(order))?;
        Self::element_orders(data, wide, |order| order.draw(ps))
    }

    fn element_orders<'b>(
        data: &'b [u8], wide: bool, mut emit: impl FnMut(Order<'b>) -> GpiResult<()>,
    ) -> Result<(), (usize, GpiError)> {
        let mut offset = 0;
        while offset < data.len() {
            let order = first_order(&data[offset..]).ok_or((offset, INVALID))?;
            Self::orders(order, wide, &mut emit).map_err(|error| (offset, error))?;
            offset += order.len();
        }
        Ok(())
    }

    fn visit(
        &self,
        scratch: &mut [u8],
        mut emit: impl FnMut(Order<'_>, &mut [u8], bool) -> GpiResult<()>,
    ) -> GpiResult<()> {
        let mut input = &self.bytes[..];
        let mut used = 0usize;
        let mut graphic = false;
        let mut data_started = false;
        let mut interrupted = false;
        let mut format = CoordinateFormat::PcLong;
        while !input.is_empty() {
            let (kind, payload) = field(&mut input)?;
            // Only consecutive Graphics Data fields contribute to this object.
            interrupted |= data_started && !matches!(kind, 0xeebb | 0xa9bb);
            match kind {
                0xa8bb if !graphic => {
                    graphic = true;
                    data_started = false;
                    interrupted = false;
                    format = CoordinateFormat::PcLong;
                    used = 0;
                }
                0xa6bb if graphic => {
                    if interrupted {
                        continue;
                    }
                    let mut d = payload;
                    let mut geometry = None;
                    let mut subset_geometry = None;
                    let mut has_picture = false;
                    while !d.is_empty() {
                        let (parameter, data) = descriptor_parameter(&mut d)?;
                        match parameter {
                            0xf6 => has_picture = true,
                            0xf7 => subset_geometry = Some(*data.get(6).ok_or(INVALID)?),
                            0x21 => match data.first() {
                                Some(0x07) => { viewing_transform_bytes(data)?; }
                                Some(0x08) => geometry = Some(*data.get(6).ok_or(INVALID)?),
                                Some(0x0f) => emit(Order::Display(descriptor_display_enabled(data)?), &mut [], true)?,
                                _ => (),
                            },
                            _ => (),
                        }
                    }
                    // The GVM subset byte is also accepted in compact DCPU-32
                    // files, which have neither a picture nor geometry defaults.
                    format = match geometry.or(has_picture.then_some(4)).or(subset_geometry) {
                        Some(4) => CoordinateFormat::PcShort,
                        Some(5) => CoordinateFormat::PcLong,
                        Some(_) if geometry.is_some() => CoordinateFormat::PcShort,
                        Some(_) => return Err(INVALID),
                        None => format,
                    };
                }
                0xeebb if graphic => {
                    if interrupted {
                        continue;
                    }
                    data_started = true;
                    let out = scratch
                        .get_mut(used..)
                        .and_then(|b| b.get_mut(..payload.len()))
                        .ok_or(GpiError::CAPACITY)?;
                    out.copy_from_slice(payload);
                    used += payload.len();
                }
                0xa9bb if graphic => {
                    let (orders, raster) = scratch.split_at_mut(used);
                    Self::decode_orders(orders, format, OrderSource::Metafile { interrupted }, &mut |order, visible| {
                        emit(order, raster, visible)
                    })?;
                    graphic = false;
                    data_started = false;
                }
                0xa8fb if !graphic => skip_bitmap_image(&mut input, payload)?,
                0xa8bb | 0xa6bb | 0xeebb | 0xa9bb | 0xa8fb | 0xa9fb => return Err(GpiError::UNSUPPORTED),
                _ => (),
            }
        }
        if graphic {
            Err(INVALID)
        } else {
            Ok(())
        }
    }

    pub(crate) fn orders<'b>(
        bytes: &'b [u8],
        wide: bool,
        emit: &mut impl FnMut(Order<'b>) -> GpiResult<()>,
    ) -> GpiResult<()> {
        Self::formatted_orders(
            bytes,
            if wide {
                CoordinateFormat::PcLong
            } else {
                CoordinateFormat::PcShort
            },
            emit,
        )
    }

    pub(crate) fn formatted_orders<'b>(
        bytes: &'b [u8],
        format: CoordinateFormat,
        emit: &mut impl FnMut(Order<'b>) -> GpiResult<()>,
    ) -> GpiResult<()> {
        Self::decode_orders(bytes, format, OrderSource::Element, &mut |order, _| emit(order))
    }

    pub(crate) fn retained_orders<'b>(
        bytes: &'b [u8],
        format: CoordinateFormat,
        emit: &mut impl FnMut(Order<'b>) -> GpiResult<()>,
    ) -> GpiResult<()> {
        Self::decode_orders(bytes, format, OrderSource::Retained, &mut |order, _| emit(order))
    }

    fn decode_orders<'b>(
        mut bytes: &'b [u8],
        format: CoordinateFormat,
        source: OrderSource,
        emit: &mut impl FnMut(Order<'b>, bool) -> GpiResult<()>,
    ) -> GpiResult<()> {
        let metafile = matches!(source, OrderSource::Metafile { .. });
        let metafile_orders = !matches!(source, OrderSource::Element);
        let interrupted = matches!(source, OrderSource::Metafile { interrupted: true });
        let start = bytes.len();
        let mut visible = true;
        let mut spool_indexed_colors = false;
        while !bytes.is_empty() {
            let Some(order) = first_order(bytes) else {
                return if interrupted && bytes.len() < start { Ok(()) } else { Err(INVALID) };
            };
            bytes = &bytes[order.len()..];
            if metafile && order.starts_with(&[0x70, 0x0e]) {
                let id = u32::from_be_bytes([order[2], order[3], order[4], order[5]]);
                let flags = [order[6], order[7]];
                let low = usize::from(u16::from_be_bytes([order[8], order[9]]));
                let high = usize::from(u16::from_be_bytes([order[14], order[15]]));
                let len = high << 16 | low;
                if id != 0 {
                    let body = bytes.get(..len).or_else(|| interrupted.then(|| {
                        let mut tail = bytes;
                        while let Some(order) = first_order(tail) {
                            tail = &tail[order.len()..];
                        }
                        &bytes[..bytes.len() - tail.len()]
                    }));
                    emit(Order::NamedSegment { id, flags, format, bytes: body }, true)?;
                }
                if flags[1] & 0x80 != 0 {
                    bytes = match bytes.get(len..) {
                        Some(rest) => rest,
                        None if interrupted => break,
                        None => return Err(INVALID),
                    };
                } else {
                    if flags[0] & 1 == 0 {
                        emit(Order::ResetSegmentAttributes, true)?;
                    }
                    visible = flags[0] & 0x80 == 0;
                }
                continue;
            }
            let mut emit = |order| emit(order, visible);
            let op = order[0];
            if metafile_orders && matches!(op, 0x91 | 0xd1) {
                let (image, rest) = ImageOrder::read(order, bytes, format)?;
                bytes = rest;
                emit(Order::Image(image))?;
                continue;
            }
            if metafile_orders && matches!(op, 0xd0 | 0x7d | 0x7f | 0xb4 | 0xd7 | 0xd8) {
                let path = match order {
                    [0xd0, 6, 0, 0, 1, 0, 0, 0] => PathOrder::Begin,
                    [0x7d, 0] => PathOrder::Close,
                    [0x7f, 0] => PathOrder::End,
                    [0xb4, 6, 4, 0, 1, 0, 0, 0] => PathOrder::Clip(FillMode::Alternate),
                    [0xb4, 6, 6, 0, 1, 0, 0, 0] => PathOrder::Clip(FillMode::Winding),
                    [0xb4, 6, 0, 0, 0, 0, 0, 0] => PathOrder::ResetClip,
                    [0xd7, 6, 0, 0, 1, 0, 0, 0] => PathOrder::Fill(FillMode::Alternate),
                    [0xd7, 6, 0x40, 0, 1, 0, 0, 0] => PathOrder::Fill(FillMode::Winding),
                    [0xd7, 6, 0x20, 0, 1, 0, 0, 0] => PathOrder::Stroke,
                    [0xd8, 6, 6, 0, 1, 0, 0, 0] => PathOrder::Widen,
                    _ => return Err(INVALID),
                };
                emit(Order::Path(path))?;
                continue;
            }
            if op == 0xd6 {
                let command = WorldBltOrder::read(order, format, metafile)?;
                if command.bitmap_tag != 0 && !metafile {
                    return Err(GpiError::UNSUPPORTED);
                }
                emit(Order::WorldBlt(command))?;
                continue;
            }
            if metafile && (order == [0x49, 0] || order.starts_with(&[0xd2, 4, 0, 0, 0, 0])) {
                continue;
            }
            if op == 0xfe {
                if metafile_orders && order[1] == 0xff {
                    continue;
                }
                if metafile_orders && order.get(1) == Some(&0xd5) && order.get(4..6) == Some(&OS2_DEVICE_ESCAPE) {
                    let code = i32::from_le_bytes(order.get(6..10).ok_or(INVALID)?.try_into().map_err(|_| INVALID)?);
                    let length = u32::from_le_bytes(order.get(10..14).ok_or(INVALID)?.try_into().map_err(|_| INVALID)?);
                    let input = &order[14..];
                    if length as usize != input.len() {
                        return Err(INVALID);
                    }
                    emit(Order::DeviceEscape(code, input))?;
                    continue;
                }
                if metafile && order.get(1) == Some(&0xd5) {
                    match order.get(4..6) {
                        Some(kind) if kind == OS2_CREATE_FONT => {
                            emit(Order::CreateFont(InlineFont::read(&order[6..])?))?;
                            continue;
                        }
                        Some(kind) if kind == OS2_DELETE_SET_ID => {
                            let id = i32::from_le_bytes(order[6..].try_into().map_err(|_| INVALID)?);
                            if id != -1 && !(1..=254).contains(&id) {
                                return Err(INVALID);
                            }
                            emit(Order::DeleteSetId(id))?;
                            continue;
                        }
                        _ => (),
                    }
                }
                if metafile && order.get(1) == Some(&0xd5) {
                    if let Some(kind @ ([1, 0] | [0, 1])) = order.get(4..6) {
                        let table = ColorTableOrder::read(&order[6..])?;
                        spool_indexed_colors = kind == [0, 1] && table.format == ColorFormat::Indexed;
                        emit(Order::ColorTable(table))?;
                        continue;
                    }
                }
                if metafile && order == OS2_PRINTER_PROLOG_ZERO {
                    continue;
                }
                if metafile_orders && matches_prolog(order, &OS2_DISPLAY) {
                    let [value @ (0 | 1), 0, 0, 0] = order[6..] else { return Err(INVALID); };
                    emit(Order::Display(value == 1))?;
                    continue;
                }
                if metafile_orders && matches_prolog(order, &OS2_CODE_PAGE) {
                    emit(Order::CodePage(u32::from_le_bytes(order[6..].try_into().map_err(|_| INVALID)?)))?;
                    continue;
                }
                if metafile_orders && matches_prolog(order, &OS2_GRAPHICS_FIELD) {
                    let mut edges = order[6..].chunks_exact(4).map(|word| i32::from_le_bytes(word.try_into().unwrap()));
                    let field = Rect::new(edges.next().ok_or(INVALID)?, edges.next().ok_or(INVALID)?,
                        edges.next().ok_or(INVALID)?, edges.next().ok_or(INVALID)?);
                    if field.left > field.right || field.bottom > field.top {
                        return Err(INVALID);
                    }
                    emit(Order::GraphicsField(field))?;
                    continue;
                }
                if metafile_orders && matches_prolog(order, &OS2_DEFAULT_VIEW) {
                    let mut matrix = MatrixLf::IDENTITY;
                    for ((_, index), word) in AFFINE_FIELDS.into_iter().zip(order[6..30].chunks_exact(4)) {
                        matrix.0[index] = i32::from_le_bytes(word.try_into().unwrap());
                    }
                    let mode = match u32::from_le_bytes(order[30..].try_into().map_err(|_| INVALID)?) {
                        1 => MatrixMode::Add,
                        2 => MatrixMode::Preempt,
                        3 => MatrixMode::Replace,
                        _ => return Err(INVALID),
                    };
                    emit(Order::DefaultView(matrix, mode))?;
                    continue;
                }
                emit(Order::PositionedText(PositionedText::read(order, format)?))?;
                continue;
            }
            // OS/2 consumes the short background-color orders as no-ops.
            if matches!(op, 0 | 0x04 | 0x0b | 0x4b) || order == [0x3e, 0] {
                continue;
            }
            if matches!(op, 0x0a | 0x4a | 0x26 | 0x66) {
                let color = match order {
                    [0x0a | 0x4a, code] => 0xff00 | u16::from(*code),
                    [0x26 | 0x66, 2, low, high] => u16::from_le_bytes([*low, *high]),
                    _ => return Err(INVALID),
                };
                let index = match color {
                    0 | 0xff00 => -3,
                    0xff01..=0xff07 => i32::from(color & 0xff),
                    0xff08 => 0,
                    0xff09 => -4,
                    0xff0a => -5,
                    _ => i32::from(color),
                };
                emit(Order::Color { index, background: false, preserve: op & 0x40 != 0 })?;
                continue;
            }
            if matches!(op, 0x0c | 0x0d | 0x4c | 0x4d) {
                let background = op & 1 != 0;
                let mode = crate::pmgre::mix_order_value(i32::from(order[1]), background)?;
                emit(Order::Mix { mode, background, preserve: op & 0x40 != 0 })?;
                continue;
            }
            if op == 0x68 {
                let flags = order[1];
                if flags & 0x1f != 0 {
                    return Err(INVALID);
                }
                let fill = if flags & 0x20 != 0 { FillMode::Winding } else { FillMode::Alternate };
                emit(Order::BeginArea(fill, flags & 0x40 != 0))?;
                continue;
            }
            if matches!(op, 0x18 | 0x58 | 0x29 | 0x69 | 0x3c | 0x7c) {
                let preserve = op & 0x40 != 0;
                emit(match op & !0x40 {
                    0x18 => Order::LineType(order[1], preserve),
                    0x29 => Order::MarkerSymbol(order[1], preserve),
                    _ => Order::MarkerSet(order[1], preserve),
                })?;
                continue;
            }
            if matches!(op, 0x38 | 0x78 | 0x39 | 0x79 | 0x3a | 0x7a) {
                let preserve = op & 0x40 != 0;
                let command = match (op & !0x40, order[1]) {
                    (0x38, id @ 0..=254) => Order::CharacterSet(id, preserve),
                    (0x39, mode @ 0..=3) => Order::CharacterMode(mode, preserve),
                    (0x3a, direction @ 0..=4) => Order::CharacterDirection(direction, preserve),
                    _ => return Err(INVALID),
                };
                emit(command)?;
                continue;
            }
            if matches!(op, 0x19 | 0x59 | 0x1a | 0x5a | 0x1b | 0x5b) {
                let value = i32::from(order[1]);
                let attr = match op & !0x40 {
                    0x19 => LineAttribute::CosmeticWidth(value << 16),
                    0x1a => LineAttribute::End(value),
                    _ => LineAttribute::Join(value),
                };
                attr.validate()?;
                emit(Order::LineAttribute(attr, op & 0x40 != 0))?;
                continue;
            }
            if matches!(op, 0x08 | 0x48 | 0x28 | 0x09) {
                emit(match op {
                    0x08 | 0x48 => Order::PatternSet(order[1], op == 0x48),
                    _ => Order::Pattern(order[1], op == 0x09),
                })?;
                continue;
            }
            let len = order[1];
            let data = &order[2..];
            match op {
                0x14 | 0x54 if data.get(1) == Some(&PRIM_CHAR) => {
                    emit(character_paint_order(data, op == 0x54)?)?;
                    continue;
                }
                0x34 | 0x74 | 0x35 | 0x75 => {
                    if data.len() != 2 * format.width() {
                        return Err(INVALID);
                    }
                    let vector = format.read_point(data);
                    let preserve = op & 0x40 != 0;
                    let instruction = if op & 1 == 0 {
                        Order::CharacterAngle(vector, preserve)
                    } else {
                        Gpi::resolve_char_shear(vector)?;
                        Order::CharacterShear(vector, preserve)
                    };
                    emit(instruction)?;
                    continue;
                }
                0x03 | 0x33 => {
                    let (size, _, flags) = character_box_fields(data, format)?;
                    let explicit = flags != [0, 0] || (size.x != 0 && size.y != 0);
                    emit(Order::CharacterBox(explicit.then_some(size), op == 0x03))?;
                    continue;
                }
                0x37 | 0x77 => {
                    emit(Order::MarkerBox(read_marker_box(data, format)?, op == 0x77))?;
                    continue;
                }
                0x11 | 0x51 | 0x15 | 0x55 => {
                    emit(Order::LineAttribute(read_line_width(op, data, format)?, op & 0x40 != 0))?;
                    continue;
                }
                0xa6 | 0xa7 | 0xe6 | 0xe7 => {
                    // The 4.99 indexed spool prolog uses 16-bit system colors.
                    let index = match (spool_indexed_colors, indexed_color(data)?) {
                        (true, 0xfffe) => -2,
                        (true, 0xffff) => -1,
                        (_, index) => index,
                    };
                    emit(Order::Color { index, background: op & 1 != 0, preserve: op & 0x40 != 0 })?;
                    continue;
                }
                0x23 => {
                    emit(Order::Tag(i32::from_le_bytes(
                        data.try_into().map_err(|_| INVALID)?,
                    )))?;
                    continue;
                }
                0x24 | 0x64 => {
                    let (matrix, mode) = read_model_transform(data, format)?;
                    emit(Order::ModelTransform { matrix, mode, preserve: op == 0x64 })?;
                    continue;
                }
                0x3f => {
                    if len != 0 {
                        return Err(INVALID);
                    }
                    emit(Order::Pop)?;
                    continue;
                }
                0x70 if len == 14 => continue, // segment header
                0x01 | 0xd3 => continue,       // comment / label
                0xd5 if metafile_orders && data.starts_with(&[0x80, 0x01]) => {
                    if len != 10 {
                        return Err(INVALID);
                    }
                    emit(Order::Pel(CoordinateFormat::PcLong.read_point(&data[2..])))?;
                    continue;
                }
                0xb1 => {
                    emit(Order::CharacterString(None, data))?;
                    continue;
                }
                0xf1 => {
                    let (point, text) = data.split_at_checked(2 * format.width()).ok_or(INVALID)?;
                    emit(Order::CharacterString(Some(format.read_point(point)), text))?;
                    continue;
                }
                0x80 | 0xc0 => {
                    emit(Order::Box(BoxOrder::read(op, data, format)?))?;
                    continue;
                }
                0xa0 | 0xe0 => {
                    emit(Order::PatternReference(pattern_reference(data, format)?, op == 0xe0))?;
                    continue;
                }
                0x60 => {
                    if len != 0 {
                        return Err(INVALID);
                    }
                    emit(Order::EndArea)?;
                    continue;
                }
                0x87 | 0xc7 => {
                    let (center, scale) = full_arc_data(op, data, format)?;
                    emit(Order::FullArc(center, scale))?;
                    continue;
                }
                0xa3 | 0xe3 => {
                    emit(Order::PartialArc(PartialArc::read(op, data, format)?))?;
                    continue;
                }
                0xa4 | 0xe4 => {
                    let (start, fillets) = sharp_fillet_data(op, data, format)?;
                    if let Some(start) = start {
                        emit(Order::Move(start))?;
                    }
                    for (control, end, sharpness) in fillets {
                        emit(Order::SharpFillet(control, end, sharpness))?;
                    }
                    continue;
                }
                0x21 | 0x61 | 0x22 | 0x62 | 0xc1 | 0x81 | 0x82 | 0xc2 | 0x85 | 0xc5 | 0x86 | 0xc6 | 0xa1 | 0xe1 | 0xa5 | 0xe5 => (),
                _ => return Err(GpiError::UNSUPPORTED),
            }
            let size = 2 * format.width();
            let decode = |bytes| format.read_point(bytes);
            if matches!(op, 0x85 | 0xc5) {
                let offset = usize::from(op == 0xc5) * size;
                let tail = data.get(offset..).ok_or(INVALID)?;
                if tail.len() % size != 0 {
                    return Err(INVALID);
                }
                if offset != 0 {
                    emit(Order::Move(decode(&data[..offset])))?;
                }
                if tail.len() == size {
                    emit(Order::Line(decode(tail)))?;
                }
                for (i, pair) in tail.windows(2 * size).step_by(size).enumerate() {
                    let control = decode(&pair[..size]);
                    let next = decode(&pair[size..]);
                    let end = if (i + 2) * size == tail.len() {
                        next
                    } else {
                        fillet_midpoint(control, next)
                    };
                    emit(Order::Fillet(control, end))?;
                }
                continue;
            }
            if matches!(op, 0xa5 | 0xe5) {
                let offset = usize::from(op == 0xe5) * size;
                let curves = data.get(offset..).ok_or(INVALID)?;
                if curves.len() % (3 * size) != 0 {
                    return Err(INVALID);
                }
                if offset != 0 {
                    emit(Order::Move(decode(&data[..offset])))?;
                }
                for curve in curves.chunks_exact(3 * size) {
                    emit(Order::Spline([
                        decode(&curve[..size]),
                        decode(&curve[size..2 * size]),
                        decode(&curve[2 * size..]),
                    ]))?;
                }
                continue;
            }
            if matches!(op, 0x22 | 0x62) {
                if data.len() != 2 * size {
                    return Err(INVALID);
                }
                let Point { x: p, y: q } = decode(&data[..size]);
                let Point { x: r, y: s } = decode(&data[size..]);
                emit(Order::ArcParams(ArcParams { p, q, r, s }, op == 0x62))?;
                continue;
            }
            if matches!(op, 0x86 | 0xc6) {
                let given = op == 0xc6;
                if data.len() != (2 + usize::from(given)) * size {
                    return Err(INVALID);
                }
                let (start, points) = if given {
                    (Some(decode(&data[..size])), &data[size..])
                } else {
                    (None, data)
                };
                emit(Order::PointArc(start, decode(&points[..size]), decode(&points[size..])))?;
                continue;
            }
            if matches!(op, 0xa1 | 0xe1) {
                let mut deltas = data;
                if op == 0xe1 {
                    let start = data.get(..size).ok_or(INVALID)?;
                    emit(Order::Move(decode(start)))?;
                    deltas = &data[size..];
                }
                if deltas.len() % 2 != 0 {
                    return Err(INVALID);
                }
                for d in deltas.chunks_exact(2) {
                    emit(Order::Delta(d[0] as i8, d[1] as i8))?;
                }
                continue;
            }
            if (data.is_empty() && op != 0x82)
                || data.len() % size != 0
                || (matches!(op, 0x21 | 0x61) && data.len() != size)
            {
                return Err(INVALID);
            }
            if op == 0x82 {
                emit(Order::CurrentMarker)?;
            }
            for (i, p) in data.chunks_exact(size).enumerate() {
                let p = decode(p);
                emit(match op {
                    0x82 | 0xc2 => Order::Marker(p),
                    0x21 => Order::Move(p),
                    0x61 => Order::PushPosition(p),
                    0xc1 if i == 0 => Order::Move(p),
                    _ => Order::Line(p),
                })?;
            }
        }
        Ok(())
    }
}

/// Records graphics orders into a caller-owned MET graphics object.
pub struct Recorder<'a> {
    storage: &'a mut [u8],
    used: usize,
    graphics_start: usize,
    resources_written: bool,
    character_attributes_written: bool,
    mapped_fonts: usize,
    font_sources: [u16; 255],
    font_history: [bool; 255],
    attribute_depth: usize,
    position: Option<Point>,
    recording: bool,
    hdc: bool,
    code_page: u16,
    display: bool,
    graphics_field: Rect,
    default_view: MatrixLf,
    segment: Option<RecordedSegment>,
}

const MCF_FIELD_SIZE: usize = 83;
const MCF_PAYLOAD_SIZE: usize = MCF_FIELD_SIZE - 8;
const FIRST_MCF_OFFSET: usize = 16 + 16 + 22;
const EXPLICIT_FONT_SOURCE: u16 = 255;
const PAUSED_FONT_SOURCE: u16 = 256;
pub(super) type FontMapping<'a> = (u8, [u8; 8], FontAttrs<'a>);
type PendingFonts = [Option<(u8, [u8; MCF_PAYLOAD_SIZE])>; 2];

fn write_font_deletion(order: &mut [u8], id: i32) {
    order[..6].copy_from_slice(&[0xfe, 0xd5, 0, 6, 3, 0]);
    order[6..].copy_from_slice(&id.to_le_bytes());
}

fn font_mapping(
    id: u8, name: [u8; 8], attrs: &FontAttrs<'_>,
) -> [u8; MCF_PAYLOAD_SIZE] {
    let mut font = [0; MCF_PAYLOAD_SIZE];
    font[..6].copy_from_slice(&[0, MCF_PAYLOAD_SIZE as u8, 12, 2, 0x84, 0]);
    font[6..14].copy_from_slice(&name);
    let weight = if attrs.selection & 0x20 != 0 { 7 } else { 5 };
    font[14..22].copy_from_slice(&[4, 0x24, 5, id, 57, 0x1f, weight, 5]);
    font[22..24].copy_from_slice(&(attrs.height as u16).to_be_bytes());
    font[24..26].copy_from_slice(&(attrs.width as u16).to_be_bytes());
    font[26] = ((attrs.selection & 1) << 7 | (attrs.selection & 2) << 5 | (attrs.selection & 0x10) >> 1) as u8;
    font[27] = attrs.font_type as u8;
    font[37..37 + attrs.face.len()].copy_from_slice(attrs.face);
    font[69..71].copy_from_slice(&attrs.registry.to_be_bytes());
    font[71..73].copy_from_slice(&attrs.code_page.to_be_bytes());
    font[74] = attrs.font_use as u8;
    font
}

#[derive(Clone, Copy)]
struct RecordedSegment {
    header: usize,
    order_bytes: u32,
}

pub(crate) fn tag_order(tag: i32) -> [u8; 6] {
    let [a, b, c, d] = tag.to_le_bytes();
    [0x23, 4, a, b, c, d]
}

fn indexed_color(data: &[u8]) -> GpiResult<i32> {
    let &[flags, a, b, c] = data else { return Err(INVALID); };
    match (flags, a, b, c) {
        (0, a, b, c) => Ok(i32::from_le_bytes([a, b, c, 0])),
        (0x01, 1..=5, 0, 0) | (0x40, 1 | 2 | 4 | 5, 0, 0) => Ok(-i32::from(a)),
        (0x80, 0, 0, 0) => Ok(-3),
        _ => Err(INVALID),
    }
}

fn character_paint_order(data: &[u8], preserve: bool) -> GpiResult<Order<'_>> {
    match *data {
        [attribute @ (1 | 2), PRIM_CHAR, kind, low, mid, high] => {
            let background = attribute == 2;
            let value = i32::from_le_bytes([low, mid, high, 0]);
            let index = match kind {
                0 => value,
                1 if (1..=5).contains(&value) => -value,
                0x80 if background => 0,
                0x80 => -3,
                _ => return Err(INVALID),
            };
            Ok(Order::CharacterColor(if background && index == -3 { 0 } else { index }, background, preserve))
        }
        [attribute @ (3 | 4), PRIM_CHAR, kind @ (0 | 0x80), value] => {
            let background = attribute == 4;
            let index = if kind == 0 { u16::from(value) } else if background { 5 } else { 2 };
            let mode = if background {
                Gpi::character_back_mix(index)?
            } else {
                crate::MixMode::from_index(index).ok_or(GpiError::INVALID_MIX)?
            };
            Ok(Order::CharacterMix(mode, background, preserve))
        }
        _ => Err(INVALID),
    }
}

fn pattern_reference(data: &[u8], format: CoordinateFormat) -> GpiResult<Point> {
    let &[flags, 0, ref point @ ..] = data else { return Err(INVALID); };
    if point.len() != 2 * format.width() {
        return Err(INVALID);
    }
    match flags {
        0 => Ok(format.read_point(point)),
        0x80 => Ok(Point::default()),
        _ => Err(INVALID),
    }
}

fn marker_box_fields(data: &[u8], format: CoordinateFormat) -> GpiResult<(Point, &[u8])> {
    let (point, flags) = data.split_at_checked(2 * format.width()).ok_or(INVALID)?;
    match flags {
        [] | [0 | 0x80, 0] => Ok((format.read_point(point), flags)),
        _ => Err(INVALID),
    }
}

fn character_box_fields(data: &[u8], format: CoordinateFormat) -> GpiResult<(Point, bool, &[u8])> {
    let (integers, rest) = data.split_at_checked(2 * format.width()).ok_or(INVALID)?;
    let (fractions, flags) = match rest.len() {
        0 | 2 => (&[][..], rest),
        4 | 6 => rest.split_at(4),
        _ => return Err(INVALID),
    };
    if !matches!(flags, [] | [0 | 0x80, 0]) {
        return Err(INVALID);
    }
    let integer = format.read_point(integers);
    let fraction = |axis| {
        let bytes = fractions.get(axis..axis + 2).map_or([0; 2], |bytes| bytes.try_into().unwrap());
        i32::from(if format == CoordinateFormat::S370Short { u16::from_be_bytes(bytes) } else { u16::from_le_bytes(bytes) })
    };
    let fixed = |value: i32, fraction| value.checked_mul(1 << 16).and_then(|value| value.checked_add(fraction)).ok_or(INVALID);
    Ok((Point::new(fixed(integer.x, fraction(0))?, fixed(integer.y, fraction(2))?), !fractions.is_empty(), flags))
}

fn write_character_box_fields(
    size: Point, opcode: u8, format: CoordinateFormat, fraction: bool, flags: &[u8], output: &mut [u8],
) -> GpiResult<usize> {
    let end = 2 + 2 * format.width();
    let flag_at = end + if fraction { 4 } else { 0 };
    let len = flag_at + flags.len();
    output[..2].copy_from_slice(&[opcode, (len - 2) as u8]);
    format.write_point(Point::new(size.x >> 16, size.y >> 16), &mut output[2..end])?;
    if fraction {
        for (value, bytes) in [size.x, size.y].into_iter().zip(output[end..flag_at].chunks_exact_mut(2)) {
            let value = value as u16;
            let encoded = if format == CoordinateFormat::S370Short { value.to_be_bytes() } else { value.to_le_bytes() };
            bytes.copy_from_slice(&encoded);
        }
    }
    output[flag_at..len].copy_from_slice(flags);
    Ok(len)
}

pub(crate) fn write_character_box(size: Point, preserve: bool, output: &mut [u8]) -> GpiResult<usize> {
    write_character_box_fields(size, if preserve { 0x03 } else { 0x33 }, CoordinateFormat::PcLong, true, &[0x80, 0], output)
}

fn read_marker_box(data: &[u8], format: CoordinateFormat) -> GpiResult<Point> {
    let (point, _) = marker_box_fields(data, format)?;
    let fixed = |value: i32| value.checked_mul(1 << 16).ok_or(INVALID);
    Ok(Point::new(fixed(point.x)?, fixed(point.y)?))
}

pub(crate) fn write_marker_box(
    size: Point, preserve: bool, format: CoordinateFormat, output: &mut [u8],
) -> GpiResult<usize> {
    if (size.x | size.y) & 0xffff != 0 {
        return Err(INVALID);
    }
    let end = 2 + 2 * format.width();
    output[..2].copy_from_slice(&[if preserve { 0x77 } else { 0x37 }, end as u8]);
    format.write_point(Point::new(size.x >> 16, size.y >> 16), &mut output[2..end])?;
    output[end..end + 2].copy_from_slice(&[0x80, 0]);
    Ok(end + 2)
}

fn read_line_width(opcode: u8, data: &[u8], format: CoordinateFormat) -> GpiResult<LineAttribute> {
    let attr = if matches!(opcode, 0x11 | 0x51) {
        let value: [u8; 2] = data.try_into().map_err(|_| INVALID)?;
        let width = if format == CoordinateFormat::S370Short { u16::from_be_bytes(value) } else { u16::from_le_bytes(value) };
        LineAttribute::CosmeticWidth(i32::from(width) << 8)
    } else {
        let (&flags, width) = data.split_first().ok_or(INVALID)?;
        let width = match width {
            [0, rest @ ..] if rest.len() == format.width() => rest,
            bytes if bytes.len() == format.width() => bytes,
            _ => return Err(INVALID),
        };
        LineAttribute::GeometricWidth(match flags {
            0 => format.read(width),
            0x80 => 1,
            _ => return Err(INVALID),
        })
    };
    attr.validate()?;
    Ok(attr)
}

pub(crate) fn write_line_attribute(
    attr: LineAttribute, preserve: bool, format: CoordinateFormat, output: &mut [u8],
) -> GpiResult<usize> {
    attr.validate_retained()?;
    let push = u8::from(preserve) << 6;
    Ok(match attr {
        LineAttribute::CosmeticWidth(width) => {
            let value = (width >> 8) as u16;
            let bytes = if format == CoordinateFormat::S370Short { value.to_be_bytes() } else { value.to_le_bytes() };
            output[..2].copy_from_slice(&[0x11 | push, 2]);
            output[2..4].copy_from_slice(&bytes);
            4
        }
        LineAttribute::GeometricWidth(width) => {
            let len = 3 + format.width();
            output[..3].copy_from_slice(&[0x15 | push, (len - 2) as u8, 0]);
            format.write(width, &mut output[3..len])?;
            len
        }
        LineAttribute::End(value) | LineAttribute::Join(value) => {
            let opcode = if matches!(attr, LineAttribute::End(_)) { 0x1a } else { 0x1b };
            output[..2].copy_from_slice(&[opcode | push, value as u8]);
            2
        }
    })
}

pub(crate) fn color_order(op: u8, value: i32) -> GpiResult<[u8; 6]> {
    let [flags, a, b, c] = match value {
        -5..=-1 => [0x01, (-value) as u8, 0, 0],
        0..=0xffffff => {
            let [a, b, c, _] = value.to_le_bytes();
            [0, a, b, c]
        }
        _ => return Err(GpiError::INVALID_COLOR),
    };
    Ok([op, 4, flags, a, b, c])
}

fn sharp_fillet_data(
    opcode: u8,
    data: &[u8],
    format: CoordinateFormat,
) -> GpiResult<(Option<Point>, impl ExactSizeIterator<Item = (Point, Point, i32)> + '_)> {
    let size = 2 * format.width();
    let offset = usize::from(opcode == 0xe4) * size;
    let tail = data.get(offset..).ok_or(INVALID)?;
    let stride = 2 * size + 4;
    if tail.len() % stride != 0 {
        return Err(INVALID);
    }
    let (points, weights) = tail.split_at(tail.len() / stride * (2 * size));
    let weights = weights.chunks_exact(4).map(move |bytes| format.read_fixed(bytes));
    if weights.clone().any(|value| value < 0) {
        return Err(INVALID);
    }
    let fillets = points.chunks_exact(2 * size).zip(weights).map(move |(pair, weight)| {
        (format.read_point(&pair[..size]), format.read_point(&pair[size..]), weight)
    });
    Ok(((offset != 0).then(|| format.read_point(&data[..offset])), fillets))
}

fn emit_sharp_fillets(
    mut start: Option<Point>,
    mut fillets: impl ExactSizeIterator<Item = (Point, Point, i32)>,
    format: CoordinateFormat,
    mut emit: impl FnMut(&[u8]) -> GpiResult<()>,
) -> GpiResult<()> {
    let size = 2 * format.width();
    let stride = 2 * size + 4;
    let mut buffer = [0; 257];
    loop {
        let initial = usize::from(start.is_some()) * size;
        let count = fillets.len().min((255 - initial) / stride);
        let payload = initial + count * stride;
        buffer[..2].copy_from_slice(&[if initial == 0 { 0xa4 } else { 0xe4 }, payload as u8]);
        if let Some(point) = start.take() {
            format.write_point(point, &mut buffer[2..2 + size])?;
        }
        let (points, weights) = buffer[2 + initial..2 + payload].split_at_mut(count * 2 * size);
        for ((control, end, weight), (pair, out)) in fillets.by_ref().take(count).zip(
            points.chunks_exact_mut(2 * size).zip(weights.chunks_exact_mut(4)),
        ) {
            format.write_point(control, &mut pair[..size])?;
            format.write_point(end, &mut pair[size..])?;
            out.copy_from_slice(&format.write_fixed(weight));
        }
        emit(&buffer[..2 + payload])?;
        if fillets.len() == 0 {
            return Ok(());
        }
    }
}

pub(crate) fn write_sharp_fillets(points: &[Point], weights: &[i32], storage: &mut [u8]) -> GpiResult<usize> {
    let len = weights.len().checked_mul(20)
        .and_then(|bytes| bytes.checked_add(2 * weights.len().div_ceil(12)))
        .filter(|&bytes| bytes <= MAX_ORDER_DATA && bytes <= storage.len())
        .ok_or(GpiError::CAPACITY)?;
    let mut output = &mut storage[..len];
    let fillets = points.chunks_exact(2).zip(weights).map(|(pair, &weight)| (pair[0], pair[1], weight));
    emit_sharp_fillets(None, fillets, CoordinateFormat::PcLong, |bytes| {
        let (order, rest) = core::mem::take(&mut output).split_at_mut(bytes.len());
        order.copy_from_slice(bytes);
        output = rest;
        Ok(())
    })?;
    Ok(len)
}

fn emit_fillet_orders(
    mut opcode: u8,
    mut points: &[Point],
    format: CoordinateFormat,
    mut emit: impl FnMut(&[u8]) -> GpiResult<()>,
) -> GpiResult<()> {
    let size = 2 * format.width();
    let capacity = 255 / size;
    let mut buffer = [0; 257];
    while !points.is_empty() {
        let split = points.len() > capacity;
        let take = points.len().min(capacity - usize::from(split));
        let (chunk, rest) = points.split_at(take);
        let payload = (take + usize::from(split)) * size;
        buffer[..2].copy_from_slice(&[opcode, payload as u8]);
        for (&point, out) in chunk.iter().zip(buffer[2..].chunks_exact_mut(size)) {
            format.write_point(point, out)?;
        }
        if split {
            let midpoint = fillet_midpoint(chunk[take - 1], rest[0]);
            format.write_point(midpoint, &mut buffer[2 + take * size..2 + payload])?;
        }
        emit(&buffer[..2 + payload])?;
        opcode = 0x85;
        points = rest;
    }
    Ok(())
}

pub(crate) fn write_point_orders(
    opcode: u8, points_per_group: usize, points: &[Point], storage: &mut [u8],
) -> GpiResult<usize> {
    const POINT_BYTES: usize = 8;
    if opcode == 0x85 {
        let orders = (points.len() - 1).div_ceil(30);
        let len = points.len().checked_mul(POINT_BYTES)
            .and_then(|bytes| bytes.checked_add((orders - 1) * POINT_BYTES + 2 * orders))
            .filter(|&bytes| bytes <= MAX_ORDER_DATA && bytes <= storage.len())
            .ok_or(GpiError::CAPACITY)?;
        let mut output = &mut storage[..len];
        emit_fillet_orders(opcode, points, CoordinateFormat::PcLong, |bytes| {
            let (order, rest) = core::mem::take(&mut output).split_at_mut(bytes.len());
            order.copy_from_slice(bytes);
            output = rest;
            Ok(())
        })?;
        return Ok(len);
    }
    let per_order = (255 / POINT_BYTES / points_per_group) * points_per_group;
    let len = points.len().checked_mul(POINT_BYTES)
        .and_then(|bytes| bytes.checked_add(2 * points.len().div_ceil(per_order)))
        .filter(|&bytes| bytes <= MAX_ORDER_DATA && bytes <= storage.len())
        .ok_or(GpiError::CAPACITY)?;
    let mut output = &mut storage[..len];
    for group in points.chunks(per_order) {
        let payload = group.len() * POINT_BYTES;
        let (order, rest) = output.split_at_mut(2 + payload);
        order[..2].copy_from_slice(&[opcode, payload as u8]);
        for (pair, point) in order[2..].chunks_exact_mut(POINT_BYTES).zip(group) {
            pair[..4].copy_from_slice(&point.x.to_le_bytes());
            pair[4..].copy_from_slice(&point.y.to_le_bytes());
        }
        output = rest;
    }
    Ok(len)
}

pub(crate) fn comment_order<'a>(data: &[u8], out: &'a mut [u8; 257]) -> GpiResult<&'a [u8]> {
    let len = u8::try_from(data.len()).map_err(|_| GpiError::INVALID_PARAMETER)?;
    out[..2].copy_from_slice(&[0x01, len]);
    out[2..2 + data.len()].copy_from_slice(data);
    Ok(&out[..2 + data.len()])
}

impl<'a> Recorder<'a> {
    pub(crate) fn check_open(storage: &[u8], description: &[u8]) -> GpiResult<()> {
        if description.len() > 252 || description.contains(&0) {
            return Err(INVALID);
        }
        // Begin Document, Begin Graphics, GDD and the two closing fields.
        if storage.len() < DESCRIBED_DOCUMENT_MIN_SIZE + description.len() {
            return Err(GpiError::CAPACITY);
        }
        Ok(())
    }

    pub(crate) fn check_finish(&self) -> GpiResult<()> {
        if self.storage.len() - self.used < 32 {
            return Err(GpiError::CAPACITY);
        }
        Ok(())
    }

    pub fn begin(storage: &'a mut [u8]) -> GpiResult<Self> {
        Self::begin_document(storage, b"00000001", &LONG_SUBSET)
    }

    /// Begin a picture with an OS/2 Begin Document comment.
    pub fn begin_with_description(storage: &'a mut [u8], description: &[u8]) -> GpiResult<Self> {
        Self::begin_described_document(storage, description, &LONG_SUBSET)
    }

    pub(crate) fn begin_hdc(storage: &'a mut [u8], description: &[u8]) -> GpiResult<Self> {
        let mut recorder = Self::begin_with_description(storage, description)?;
        recorder.hdc = true;
        Ok(recorder)
    }

    /// Begin a PCLONG picture with the page and viewing matrix of a presentation space.
    pub fn begin_for_ps(storage: &'a mut [u8], ps: &Gpi<'_>, description: &[u8]) -> GpiResult<Self> {
        let mut size = Point::default();
        let options = ps.query_ps(&mut size)?;
        let descriptor = Self::picture_descriptor(options & 0xfc, size, ps.viewing_transform())?;
        Self::begin_described_document(storage, description, &descriptor)
    }

    fn picture_descriptor(units: u32, size: Point, matrix: MatrixLf) -> GpiResult<[u8; PS_DESCRIPTOR_SIZE]> {
        let &(_, flags, measure, resolution) = PICTURE_UNITS.iter()
            .find(|&&(kind, _, _, _)| kind == units)
            .ok_or(INVALID)?;
        let mut descriptor = [0; PS_DESCRIPTOR_SIZE];
        descriptor[..9].copy_from_slice(&LONG_SUBSET);
        let picture = &mut descriptor[9..51];
        picture[..6].copy_from_slice(&[0xf6, 40, flags, 0, 5, measure]);
        for axis in picture[6..18].chunks_exact_mut(4) {
            axis.copy_from_slice(&resolution.to_be_bytes());
        }
        picture[22..26].copy_from_slice(&size.x.to_be_bytes());
        picture[30..34].copy_from_slice(&size.y.to_be_bytes());
        descriptor[51..60].copy_from_slice(&[0x21, 7, 0x08, 0xe0, 0, 0x8f, 0, 5, 5]);
        descriptor[60..66].copy_from_slice(&[0x21, 28, 0x07, 0xcc, 0x0c, 0x8f]);
        for ((_, index), value) in AFFINE_FIELDS.into_iter().zip(descriptor[66..].chunks_exact_mut(4)) {
            value.copy_from_slice(&matrix.0[index].to_le_bytes());
        }
        Ok(descriptor)
    }

    pub(crate) fn check_open_for_ps(storage: &[u8], description: &[u8], state: &crate::SavedState<'_>) -> GpiResult<()> {
        Self::check_open(storage, description)?;
        let colors = if state.color_format == ColorFormat::Default {
            0
        } else {
            let entries = Self::snapshot_color_count(state);
            8 + OS2_BEGIN_SEGMENT.len() + OS2_VIEW_PROLOG_SIZE + 22 + entries * 8
        };
        if storage.len() < DESCRIBED_DOCUMENT_MIN_SIZE + description.len() + (PS_DESCRIPTOR_SIZE - LONG_SUBSET.len()) + colors {
            return Err(GpiError::CAPACITY);
        }
        Ok(())
    }

    pub(crate) fn describe_picture(&mut self, units: u32, size: Point, view: MatrixLf) -> GpiResult<()> {
        let header = self.graphics_start + 16;
        if self.storage[header..header + 2] != ((8 + LONG_SUBSET.len()) as u16).to_be_bytes() {
            return Ok(());
        }
        let descriptor = Self::picture_descriptor(units, size, view)?;
        let growth = descriptor.len() - LONG_SUBSET.len();
        if self.storage.len() - self.used < 32 + growth {
            return Err(GpiError::CAPACITY);
        }
        // A metafile device can receive escapes before it acquires a PS.
        self.end_segment();
        let payload = header + 8;
        let orders_start = payload + LONG_SUBSET.len();
        self.storage.copy_within(orders_start..self.used, orders_start + growth);
        self.storage[header..header + 2].copy_from_slice(&((8 + descriptor.len()) as u16).to_be_bytes());
        self.storage[payload..payload + descriptor.len()].copy_from_slice(&descriptor);
        self.used += growth;
        Ok(())
    }

    fn begin_described_document(
        storage: &'a mut [u8], description: &[u8], descriptor: &[u8],
    ) -> GpiResult<Self> {
        Self::check_open(storage, description)?;
        const COMMENT: usize = 10 + RESOURCE_DOCUMENT_TRIPLETS.len();
        let mut document = [0; COMMENT + 2 + 252];
        document[..8].copy_from_slice(b"00000001");
        document[10..COMMENT].copy_from_slice(&RESOURCE_DOCUMENT_TRIPLETS);
        document[COMMENT] = (2 + description.len()) as u8;
        document[COMMENT + 1] = 0x65;
        let text = COMMENT + 2;
        let end = text + description.len();
        document[text..end].copy_from_slice(description);
        Self::begin_document(storage, &document[..end], descriptor)
    }

    fn begin_document(storage: &'a mut [u8], document: &[u8], descriptor: &[u8]) -> GpiResult<Self> {
        let mut recorder = Self {
            storage, used: 0, graphics_start: 0, resources_written: false, character_attributes_written: false, mapped_fonts: 0,
            font_sources: [0; 255],
            font_history: [false; 255],
            attribute_depth: 0,
            position: None, recording: true, hdc: false,
            code_page: 850, display: true, segment: None,
            graphics_field: Rect::default(), default_view: MatrixLf::IDENTITY,
        };
        recorder.field(0xa8a8, document)?;
        recorder.graphics_start = recorder.used;
        recorder.field(0xa8bb, b"00000002")?;
        recorder.field(0xa6bb, descriptor)?;
        Ok(recorder)
    }

    pub(crate) fn is_recording(&self) -> bool {
        self.recording
    }

    pub(super) fn capture_resources<'font>(
        &mut self, state: &crate::SavedState<'_>, fonts: impl Iterator<Item = FontMapping<'font>> + Clone,
    ) -> GpiResult<()> {
        if self.resources_written {
            return Ok(());
        }
        let rgb = state.color_format == ColorFormat::Rgb;
        let lists = if rgb { 10 } else {
            15 * state.loaded_colors.iter().map(|word| word.count_ones() as usize).sum::<usize>()
        };
        let name = b"00000004";
        let start = self.used;
        let mapped_fonts = fonts.clone().count();
        let environment_size = 16 + 22 + (1 + mapped_fonts) * MCF_FIELD_SIZE + 16;
        if self.storage.len() - start < 32 + 11 + lists + environment_size + 32 {
            return Err(GpiError::CAPACITY);
        }
        self.field(0xa877, name)?;
        let payload = self.field_payload(0xb077, 3 + lists)?;
        payload[..3].copy_from_slice(&[0x40, 0, 0]);
        if rgb {
            payload[3..].copy_from_slice(&[10, 2, 0, 1, 0xff, 0xff, 0xff, 8, 8, 8]);
        } else {
            let entries = state.palette.iter().enumerate().filter(|(index, _)| {
                state.loaded_colors[index / 32] & (1 << (index % 32)) != 0
            });
            for (list, (index, color)) in payload[3..].chunks_exact_mut(15).zip(entries) {
                list[..11].copy_from_slice(&[15, 1, 0, 1, 0, 0, index as u8, 8, 8, 8, 4]);
                list[11..].copy_from_slice(&color.rgb.to_u32().to_be_bytes());
            }
        }
        self.field(0xa977, name)?;
        let len = self.used - start;
        self.storage[self.graphics_start..self.used].rotate_right(len);
        self.graphics_start += len;
        if let Some(segment) = self.segment.as_mut() {
            segment.header += len;
        }
        // The active environment group precedes the GDD in the Graphics object.
        let start = self.used;
        let environment = b"00000002";
        self.field(0xa8c7, environment)?;
        let mut mapping = [0, 14, 12, 2, 0x84, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        mapping[6..].copy_from_slice(name);
        self.field(0xab77, &mapping)?;
        // The first MCF carries the initial code page in its default font (local ID 0).
        self.field(0xab8a, &font_mapping(0, [0; 8], &FontAttrs {
            code_page: state.code_page, ..FontAttrs::default()
        }))?;
        for (id, name, attrs) in fonts {
            self.field(0xab8a, &font_mapping(id, name, &attrs))?;
            self.font_sources[usize::from(id)] = u16::from(id);
            self.font_history[usize::from(id)] = true;
        }
        self.field(0xa9c7, environment)?;
        debug_assert_eq!(self.used - start, environment_size);
        let after_begin_graphics = self.graphics_start + 16;
        self.storage[after_begin_graphics..self.used].rotate_right(environment_size);
        if let Some(segment) = self.segment.as_mut() {
            segment.header += environment_size;
        }
        self.mapped_fonts = mapped_fonts;
        self.resources_written = true;
        Ok(())
    }

    pub(super) fn initialize_character_attributes(&mut self, state: &crate::SavedState<'_>) -> GpiResult<()> {
        if !self.character_attributes_written {
            self.snapshot_character_attributes(state)?;
        }
        Ok(())
    }

    fn snapshot_character_attributes(&mut self, state: &crate::SavedState<'_>) -> GpiResult<()> {
        let paint = state.char_paint;
        let paint = [
            paint.foreground.map(|value| SavedAttribute::CharacterColor(Some(value), false)),
            paint.background.map(|value| SavedAttribute::CharacterColor(Some(value), true)),
            paint.mix.map(|value| SavedAttribute::CharacterMix(Some(value), false)),
            paint.back_mix.map(|value| SavedAttribute::CharacterMix(Some(value), true)),
        ].into_iter().flatten();
        if self.character_attributes_written || state.char_mode != 1 || state.char_box.is_some()
            || state.char_direction != crate::CHDIRN_DEFAULT as u8
            || state.char_angle != Point::new(1, 0) || state.char_shear != Point::new(0, 1)
            || paint.clone().next().is_some()
        {
            self.character_attributes([
                SavedAttribute::CharacterMode(state.char_mode), SavedAttribute::CharacterBox(state.char_box),
                SavedAttribute::CharacterAngle(state.char_angle), SavedAttribute::CharacterShear(state.char_shear),
                SavedAttribute::CharacterDirection(state.char_direction),
            ].into_iter().chain(paint), false, [None, None])?;
        }
        Ok(())
    }

    pub(super) fn character_attributes(
        &mut self, attributes: impl Iterator<Item = SavedAttribute>, preserve: bool,
        [mut previous_font, mut selected_font]: [Option<FontMapping<'_>>; 2],
    ) -> GpiResult<()> {
        let mode = u8::from(preserve) << 6;
        let mut pending = [None; 2];
        let mut data = [0; 72];
        let mut used = 0;
        let mut attributes_written = false;
        let mut pushed = 0;
        for attr in attributes {
            pushed += usize::from(preserve);
            attributes_written |= !matches!(attr, SavedAttribute::CharacterSet(_));
            let out = &mut data[used..];
            used += match attr {
                SavedAttribute::CharacterBox(Some(size)) => write_character_box(size, preserve, out)?,
                SavedAttribute::CharacterBox(None) => write_character_box_fields(
                    Point::default(), if preserve { 0x03 } else { 0x33 }, CoordinateFormat::PcLong, false, &[0, 0], out,
                )?,
                SavedAttribute::CharacterAngle(point) | SavedAttribute::CharacterShear(point) => {
                    let opcode = if matches!(attr, SavedAttribute::CharacterAngle(_)) { 0x34 } else { 0x35 };
                    out[..2].copy_from_slice(&[opcode | mode, 8]);
                    CoordinateFormat::PcLong.write_point(point, &mut out[2..10])?;
                    10
                }
                SavedAttribute::CharacterMode(precision) => {
                    let precision = if (1..=3).contains(&precision) { precision as u8 } else { 0 };
                    out[..2].copy_from_slice(&[0x39 | mode, precision]);
                    2
                }
                SavedAttribute::CharacterDirection(direction) => {
                    out[..2].copy_from_slice(&[0x3a | mode, direction]);
                    2
                }
                SavedAttribute::CharacterSet(_) => {
                    if preserve {
                        let previous = self.prepare_font(previous_font.take(), &mut pending)?;
                        out[..2].copy_from_slice(&[0x38, previous]);
                    }
                    let id = self.prepare_font(selected_font.take(), &mut pending)?;
                    let offset = usize::from(preserve) * 2;
                    out[offset..offset + 2].copy_from_slice(&[0x38 | mode, id]);
                    offset + 2
                }
                SavedAttribute::CharacterColor(Some(index), background) => {
                    let [low, mid, high, _] = index.unsigned_abs().to_le_bytes();
                    out[..8].copy_from_slice(&[
                        0x14 | mode, 6, 1 + u8::from(background), PRIM_CHAR,
                        u8::from(index < 0), low, mid, high,
                    ]);
                    8
                }
                SavedAttribute::CharacterMix(Some(mix), background) => {
                    out[..6].copy_from_slice(&[0x14 | mode, 4, 3 + u8::from(background), PRIM_CHAR, 0, mix as u8]);
                    6
                }
                _ => return Err(INVALID),
            };
        }
        self.check_font_order_space(used, &pending)?;
        self.field(0xeebb, &data[..used])?;
        self.append_font_mappings(pending)?;
        self.attribute_depth += pushed;
        self.character_attributes_written |= attributes_written;
        Ok(())
    }

    fn prepare_font(&self, mapping: Option<FontMapping<'_>>, pending: &mut PendingFonts) -> GpiResult<u8> {
        let Some((desired_id, name, attrs)) = mapping else { return Ok(0); };
        if let Some(id) = self.recorded_font(desired_id) {
            return Ok(id);
        }
        if let Some((_, font)) = pending.iter().flatten().find(|(source, _)| *source == desired_id) {
            return Ok(font[17]);
        }
        let candidate = font_mapping(desired_id, name, &attrs);
        if desired_id == 0 {
            let start = self.graphics_start + FIRST_MCF_OFFSET + MCF_FIELD_SIZE;
            let end = start + self.mapped_fonts * MCF_FIELD_SIZE;
            for field in self.storage[start..end].chunks_exact(MCF_FIELD_SIZE) {
                let font = &field[8..];
                let id = font[17];
                if self.font_sources[usize::from(id)] == EXPLICIT_FONT_SOURCE
                    && font[..17] == candidate[..17] && font[18..] == candidate[18..] {
                    return Ok(id);
                }
            }
        }
        let id = self.free_font_id(desired_id, pending, false)?;
        *pending.iter_mut().find(|font| font.is_none()).ok_or(GpiError::CAPACITY)? =
            Some((desired_id, font_mapping(id, name, &attrs)));
        Ok(id)
    }

    fn recorded_font(&self, source: u8) -> Option<u8> {
        if source == 0 {
            return None;
        }
        self.font_sources.iter().position(|&id| id == u16::from(source)).map(|id| id as u8)
    }

    fn free_font_id(&self, desired: u8, pending: &PendingFonts, inline: bool) -> GpiResult<u8> {
        let free = |id: &u8| *id != 0 && self.font_sources[usize::from(*id)] == 0
            && (inline || !self.font_history[usize::from(*id)])
            && !pending.iter().flatten().any(|(_, font)| font[17] == *id);
        core::iter::once(desired).chain(1..=254).find(free).ok_or(GpiError::CAPACITY)
    }

    pub(super) fn create_font(&mut self, source: u8, name: [u8; 8], attrs: FontAttrs<'_>) -> GpiResult<()> {
        if !self.resources_written || !self.recording {
            return Ok(());
        }
        let id = self.free_font_id(source, &[None, None], true)?;
        let mut order = [0; 76];
        order[..6].copy_from_slice(&[0xfe, 0xd5, 0, 72, 2, 0]);
        order[6..14].copy_from_slice(&name);
        order[14..18].copy_from_slice(&i32::from(id).to_le_bytes());
        attrs.write(&mut order[18..]);
        self.field(0xeebb, &order)?;
        self.font_sources[usize::from(id)] = u16::from(source);
        self.font_history[usize::from(id)] = true;
        Ok(())
    }

    pub(super) fn delete_font(&mut self, source: i32) -> GpiResult<()> {
        if source == -1 {
            return self.clear_fonts(false);
        }
        if !self.resources_written {
            return Ok(());
        }
        let Some(id) = self.recorded_font(source as u8) else {
            return Ok(());
        };
        self.font_sources[usize::from(id)] = if self.recording {
            write_font_deletion(self.field_payload(0xeebb, 10)?, i32::from(id));
            0
        } else {
            // A paused deletion leaves the old binding alive in the file.
            PAUSED_FONT_SOURCE
        };
        Ok(())
    }

    pub(super) fn clear_fonts(&mut self, reset_attributes: bool) -> GpiResult<()> {
        if !self.resources_written {
            return Ok(());
        }
        let local = |source| source != 0 && source != EXPLICIT_FONT_SOURCE;
        if self.recording {
            // A later fallback font may need an MCF entry loaded before these orders.
            let mut ids = [0; 254];
            let mut count = 0;
            for (id, &source) in self.font_sources.iter().enumerate() {
                if local(source) {
                    ids[count] = id as i32;
                    count += 1;
                }
            }
            let pop_len = self.attribute_depth * 2;
            let reset_len = if reset_attributes { pop_len + 16 } else { 0 };
            if count > 0 || reset_len > 0 {
                let (reset, deletions) = self.field_payload(0xeebb, reset_len + count * 10)?.split_at_mut(reset_len);
                if reset_attributes {
                    for order in reset[..pop_len].chunks_exact_mut(2) {
                        order.copy_from_slice(&[0x3f, 0]);
                    }
                    // Select default character, marker and pattern sets and reset the pen.
                    reset[pop_len..].copy_from_slice(&[0x38, 0, 0x3c, 0, 0x08, 0, 0x21, 8, 0, 0, 0, 0, 0, 0, 0, 0]);
                }
                for (order, id) in deletions.chunks_exact_mut(10).zip(ids) {
                    write_font_deletion(order, id);
                }
            }
            if reset_attributes {
                self.position = Some(Point::default());
                self.attribute_depth = 0;
            }
        }
        for source in self.font_sources.iter_mut().filter(|source| local(**source)) {
            *source = if self.recording { 0 } else { PAUSED_FONT_SOURCE };
        }
        Ok(())
    }

    fn check_font_order_space(&self, orders: usize, pending: &PendingFonts) -> GpiResult<()> {
        let prefix = if self.segment.is_none() { OS2_BEGIN_SEGMENT.len() + OS2_VIEW_PROLOG_SIZE } else { 0 };
        let fonts = pending.iter().flatten().count() * MCF_FIELD_SIZE;
        if self.storage.len() - self.used < 32 + 8 + prefix + orders + fonts {
            return Err(GpiError::CAPACITY);
        }
        Ok(())
    }

    fn append_font_mappings(&mut self, pending: PendingFonts) -> GpiResult<()> {
        let start = self.used;
        for (source, font) in pending.into_iter().flatten() {
            self.field(0xab8a, &font)?;
            self.font_sources[usize::from(font[17])] = if source == 0 { EXPLICIT_FONT_SOURCE } else { u16::from(source) };
            self.font_history[usize::from(font[17])] = true;
        }
        let len = self.used - start;
        if len != 0 {
            let end_fonts = self.graphics_start + FIRST_MCF_OFFSET + (self.mapped_fonts + 1) * MCF_FIELD_SIZE;
            self.storage[end_fonts..self.used].rotate_right(len);
            if let Some(segment) = self.segment.as_mut() {
                segment.header += len;
            }
            self.mapped_fonts += len / MCF_FIELD_SIZE;
        }
        Ok(())
    }

    pub(crate) fn text(
        &mut self, start: Point, bytes: &[u8], flags: u32, rect: Option<Rect>,
        increments: Option<&dyn Fn(usize) -> i32>, mapping: Option<FontMapping<'_>>,
    ) -> GpiResult<()> {
        if bytes.len() > MAX_ORDER_DATA {
            return Err(GpiError::CAPACITY);
        }
        let plain = flags == 0 && bytes.len() <= 247;
        let size = if plain { 10 + bytes.len() } else {
            32 + bytes.len() + (bytes.len() & 1) + usize::from(increments.is_some()) * bytes.len() * 4
        };
        if size > MAX_ORDER_DATA {
            return Err(GpiError::CAPACITY);
        }
        let mut pending = [None; 2];
        let id = self.prepare_font(mapping, &mut pending)?;
        self.check_font_order_space(2 + size, &pending)?;
        let order = self.field_payload(0xeebb, 2 + size)?;
        order[..2].copy_from_slice(&[0x38, id]);
        let mut output = &mut order[2..];
        if plain {
            write_text_order(Some(start), bytes, CoordinateFormat::PcLong, output)?;
        } else {
            emit_positioned_text(
                Some(start), flags, rect.unwrap_or_default(), bytes, increments, CoordinateFormat::PcLong,
                |bytes| {
                    let (field, rest) = core::mem::take(&mut output).split_at_mut(bytes.len());
                    field.copy_from_slice(bytes);
                    output = rest;
                    Ok(())
                },
            )?;
        }
        self.append_font_mappings(pending)?;
        self.position = None;
        Ok(())
    }

    pub(crate) fn set_recording(
        &mut self, recording: bool, state: Option<(&crate::SavedState<'_>, bool, Option<FontMapping<'_>>)>,
    ) -> GpiResult<()> {
        if self.recording == recording {
            return Ok(());
        }
        if recording {
            let used = self.used;
            let position = self.position;
            let code_page = self.code_page;
            let display = self.display;
            let graphics_field = self.graphics_field;
            let default_view = self.default_view;
            let character_attributes_written = self.character_attributes_written;
            self.position = None;
            if let Some((state, enabled, font)) = state {
                self.display = enabled;
                if let Err(error) = self.record_resume_state(state, font) {
                    self.used = used;
                    self.position = position;
                    self.code_page = code_page;
                    self.display = display;
                    self.graphics_field = graphics_field;
                    self.default_view = default_view;
                    self.character_attributes_written = character_attributes_written;
                    self.segment = None;
                    return Err(error);
                }
            }
        } else {
            self.end_segment();
        }
        self.recording = recording;
        Ok(())
    }

    pub(crate) fn record_resume_state(&mut self, state: &crate::SavedState<'_>, font: Option<FontMapping<'_>>) -> GpiResult<()> {
        self.initialize_view(state.field, state.default_view);
        self.set_code_page(state.code_page)?;
        self.snapshot_colors(state)?;
        self.move_to(state.position)?;
        self.color(state.foreground, false, false)?;
        self.color(state.background, true, false)?;
        self.mix(state.mix, false, false)?;
        self.mix(state.back_mix, true, false)?;
        self.set_line_type(state.line.os2_code().ok_or(GpiError::INVALID_LINE_STYLE)? as u8)?;
        for attr in [
            LineAttribute::CosmeticWidth(state.cosmetic_width),
            LineAttribute::GeometricWidth(state.geometric_width),
            LineAttribute::End(state.line_end as i32),
            LineAttribute::Join(state.line_join as i32),
        ] {
            self.line_attribute(attr, false)?;
        }
        let mut order = [0; 30];
        let count = write_model_transform(0x24, state.model, MatrixMode::Replace, CoordinateFormat::PcLong, &mut order)?;
        self.field(0xeebb, &order[..count])?;
        self.snapshot_character_attributes(state)?;
        if font.is_some() || self.font_history.iter().any(|&defined| defined) {
            self.character_attributes(
                core::iter::once(SavedAttribute::CharacterSet(state.char_set)), false, [None, font],
            )?;
        }
        Ok(())
    }

    fn snapshot_color_count(state: &crate::SavedState<'_>) -> usize {
        if matches!(state.color_format, ColorFormat::Indexed | ColorFormat::Consecutive) {
            state.loaded_colors.iter().map(|word| word.count_ones() as usize).sum()
        } else {
            0
        }
    }

    pub(super) fn snapshot_colors(&mut self, state: &crate::SavedState<'_>) -> GpiResult<()> {
        let flags = RESET | if state.realizable { REALIZABLE } else { 0 };
        let count = Self::snapshot_color_count(state);
        if count == 0 {
            return self.color_table(flags, state.color_format, 0, core::iter::empty());
        }
        let mut values = [0; 512];
        let pairs = state.palette.iter().enumerate().filter(|(index, _)| {
            state.loaded_colors[index / 32] & (1 << (index % 32)) != 0
        });
        for (pair, (index, color)) in values.chunks_exact_mut(2).zip(pairs) {
            pair.copy_from_slice(&[index as i32, color.rgb.to_u32() as i32]);
        }
        self.color_table(flags, ColorFormat::Indexed, 0, values[..count * 2].iter().copied())
    }

    pub(crate) fn color_table(
        &mut self, flags: u32, format: ColorFormat, start: i32, values: impl ExactSizeIterator<Item = i32>,
    ) -> GpiResult<()> {
        let count = values.len();
        let payload = count.checked_mul(4).and_then(|bytes| bytes.checked_add(18)).ok_or(GpiError::CAPACITY)?;
        let size = u16::try_from(payload).map_err(|_| GpiError::CAPACITY)?;
        let order = self.field_payload(0xeebb, payload + 4)?;
        let [high, low] = size.to_be_bytes();
        order[..6].copy_from_slice(&[0xfe, 0xd5, high, low, OS2_COLOR_TABLE[0], OS2_COLOR_TABLE[1]]);
        for (word, value) in order[6..].chunks_exact_mut(4).zip(
            [flags as i32, format as i32, start, count as i32].into_iter().chain(values),
        ) {
            word.copy_from_slice(&value.to_le_bytes());
        }
        Ok(())
    }

    pub(super) fn set_code_page(&mut self, page: u16) -> GpiResult<()> {
        if self.segment.is_some() && self.code_page != page {
            self.field(0xeebb, &Self::code_page_order(page))?;
        }
        self.code_page = page;
        Ok(())
    }

    pub(super) fn device_escape(&mut self, code: i32, input: &[u8]) -> GpiResult<()> {
        let paused = !self.recording;
        let length = u16::try_from(input.len().checked_add(10).ok_or(GpiError::CAPACITY)?)
            .map_err(|_| GpiError::CAPACITY)?;
        let order = self.field_payload_with_view(0xeebb, usize::from(length) + 4, !paused)?;
        let [high, low] = length.to_be_bytes();
        order[..4].copy_from_slice(&[0xfe, 0xd5, high, low]);
        order[4..6].copy_from_slice(&OS2_DEVICE_ESCAPE);
        order[6..10].copy_from_slice(&code.to_le_bytes());
        order[10..14].copy_from_slice(&(input.len() as u32).to_le_bytes());
        order[14..].copy_from_slice(input);
        if paused {
            self.end_segment();
        }
        Ok(())
    }

    fn code_page_order(page: u16) -> [u8; 10] {
        let [low, high] = page.to_le_bytes();
        let mut order = [0; 10];
        order[..OS2_CODE_PAGE.len()].copy_from_slice(&OS2_CODE_PAGE);
        order[6..8].copy_from_slice(&[low, high]);
        order
    }

    pub(super) fn set_display(&mut self, enabled: bool) -> GpiResult<()> {
        if self.segment.is_some() && self.display != enabled {
            self.field(0xeebb, &Self::display_order(enabled))?;
        }
        self.display = enabled;
        Ok(())
    }

    fn display_order(enabled: bool) -> [u8; 10] {
        let mut order = [0; 10];
        order[..OS2_DISPLAY.len()].copy_from_slice(&OS2_DISPLAY);
        order[6] = u8::from(enabled);
        order
    }

    pub(super) fn initialize_view(&mut self, field: Rect, matrix: MatrixLf) {
        if self.segment.is_none() {
            self.graphics_field = field;
            self.default_view = matrix;
        }
    }

    pub(super) fn set_graphics_field(&mut self, field: Rect) -> GpiResult<()> {
        if self.segment.is_some() && self.graphics_field != field {
            self.field(0xeebb, &Self::graphics_field_order(field))?;
        }
        self.graphics_field = field;
        Ok(())
    }

    pub(super) fn set_default_view(&mut self, input: MatrixLf, mode: MatrixMode, current: MatrixLf) -> GpiResult<()> {
        if self.segment.is_some() && self.default_view != current {
            self.field(0xeebb, &Self::default_view_order(input, mode))?;
        }
        self.default_view = current;
        Ok(())
    }

    fn graphics_field_order(field: Rect) -> [u8; 22] {
        let mut order = [0; 22];
        order[..OS2_GRAPHICS_FIELD.len()].copy_from_slice(&OS2_GRAPHICS_FIELD);
        for (out, value) in order[6..].chunks_exact_mut(4).zip([field.left, field.bottom, field.right, field.top]) {
            out.copy_from_slice(&value.to_le_bytes());
        }
        order
    }

    fn default_view_order(matrix: MatrixLf, mode: MatrixMode) -> [u8; 34] {
        let mut order = [0; 34];
        order[..OS2_DEFAULT_VIEW.len()].copy_from_slice(&OS2_DEFAULT_VIEW);
        for ((_, index), out) in AFFINE_FIELDS.into_iter().zip(order[6..30].chunks_exact_mut(4)) {
            out.copy_from_slice(&matrix.0[index].to_le_bytes());
        }
        let flag = match mode { MatrixMode::Add => 1u32, MatrixMode::Preempt => 2, MatrixMode::Replace => 3 };
        order[30..].copy_from_slice(&flag.to_le_bytes());
        order
    }

    fn field(&mut self, kind: u16, payload: &[u8]) -> GpiResult<()> {
        self.field_payload(kind, payload.len())?.copy_from_slice(payload);
        Ok(())
    }

    fn field_payload(&mut self, kind: u16, len: usize) -> GpiResult<&mut [u8]> {
        self.field_payload_with_view(kind, len, true)
    }

    fn field_payload_with_view(&mut self, kind: u16, len: usize, view: bool) -> GpiResult<&mut [u8]> {
        let graphics_order = self.hdc && kind == 0xeebb;
        let start = graphics_order && self.segment.is_none();
        let view_len = if view { OS2_VIEW_PROLOG_SIZE } else { 0 };
        let prefix_len = if start { OS2_BEGIN_SEGMENT.len() + view_len } else { 0 };
        let size = u16::try_from(len + 8 + prefix_len).map_err(|_| GpiError::CAPACITY)?;
        let tail = match kind {
            0xa9a8 => 0,
            0xa9bb => 16,
            _ => 32,
        };
        if self.storage.len() - self.used < usize::from(size) + tail {
            return Err(GpiError::CAPACITY);
        }
        if graphics_order {
            let segment = self.segment.get_or_insert(RecordedSegment {
                header: self.used + 8, order_bytes: view_len as u32,
            });
            segment.order_bytes = segment.order_bytes.checked_add(len as u32).ok_or(GpiError::CAPACITY)?;
        }
        let out = self
            .storage
            .get_mut(self.used..)
            .and_then(|b| b.get_mut(..usize::from(size)))
            .ok_or(GpiError::CAPACITY)?;
        out[..2].copy_from_slice(&size.to_be_bytes());
        out[2] = 0xd3;
        out[3..5].copy_from_slice(&kind.to_be_bytes());
        out[5..8].fill(0);
        if start {
            out[8..8 + OS2_BEGIN_SEGMENT.len()].copy_from_slice(&OS2_BEGIN_SEGMENT);
            if !view {
                // Escapes still record during a PS pause. Keep its saved drawing state intact.
                out[8 + 6] |= 1;
            }
        }
        if start && view {
            let display = Self::display_order(self.display);
            let code_page = Self::code_page_order(self.code_page);
            let field = Self::graphics_field_order(self.graphics_field);
            let default_view = Self::default_view_order(self.default_view, MatrixMode::Replace);
            let mut offset = 8 + OS2_BEGIN_SEGMENT.len();
            for bytes in [&display[..], &code_page[..], &field[..], &default_view[..]] {
                out[offset..offset + bytes.len()].copy_from_slice(bytes);
                offset += bytes.len();
            }
        }
        self.used += out.len();
        Ok(&mut out[8 + prefix_len..])
    }

    fn end_segment(&mut self) {
        if let Some(segment) = self.segment.take() {
            let length = segment.order_bytes.to_be_bytes();
            let header = &mut self.storage[segment.header..segment.header + OS2_BEGIN_SEGMENT.len()];
            header[8..10].copy_from_slice(&length[2..]);
            header[14..16].copy_from_slice(&length[..2]);
        }
    }

    fn point(&mut self, code: u8, point: Point) -> GpiResult<()> {
        let mut order = [0; 10];
        order[..2].copy_from_slice(&[code, 8]);
        order[2..6].copy_from_slice(&point.x.to_le_bytes());
        order[6..10].copy_from_slice(&point.y.to_le_bytes());
        self.field(0xeebb, &order)
    }

    pub fn move_to(&mut self, p: Point) -> GpiResult<()> {
        self.point(0x21, p)?;
        self.position = Some(p);
        Ok(())
    }

    pub(crate) fn push_position(&mut self, point: Point) -> GpiResult<()> {
        self.point(0x61, point)?;
        self.attribute_depth += 1;
        self.position = Some(point);
        Ok(())
    }

    pub(crate) fn pop_attributes(&mut self, count: usize, restores_position: bool) -> GpiResult<()> {
        for order in self.field_payload(0xeebb, count * 2)?.chunks_exact_mut(2) {
            order.copy_from_slice(&[0x3f, 0]);
        }
        self.attribute_depth = self.attribute_depth.saturating_sub(count);
        if restores_position {
            self.position = None;
        }
        Ok(())
    }
    pub fn line(&mut self, p: Point) -> GpiResult<()> {
        self.point(0x81, p)?;
        self.position = Some(p);
        Ok(())
    }

    pub(crate) fn line_from(&mut self, start: Point, end: Point) -> GpiResult<()> {
        if self.position == Some(start) {
            return self.line(end);
        }
        let mut order = [0; 18];
        order[..2].copy_from_slice(&[0xc1, 16]);
        CoordinateFormat::PcLong.write_point(start, &mut order[2..10])?;
        CoordinateFormat::PcLong.write_point(end, &mut order[10..])?;
        self.field(0xeebb, &order)?;
        self.position = Some(end);
        Ok(())
    }

    pub(crate) fn color(&mut self, index: i32, background: bool, preserve: bool) -> GpiResult<()> {
        let order = color_order(0xa6 | u8::from(background) | (u8::from(preserve) << 6), index)?;
        self.attribute_order(&order, preserve)
    }

    pub(crate) fn mix(&mut self, mode: crate::MixMode, background: bool, preserve: bool) -> GpiResult<()> {
        let opcode = 0x0c | u8::from(background) | (u8::from(preserve) << 6);
        self.attribute_order(&[opcode, mode as u8], preserve)
    }

    pub fn set_pel(&mut self, point: Point) -> GpiResult<()> {
        let mut order = [0; 12];
        order[..4].copy_from_slice(&[0xd5, 10, 0x80, 0x01]);
        CoordinateFormat::PcLong.write_point(point, &mut order[4..])?;
        self.field(0xeebb, &order)
    }

    pub fn set_tag(&mut self, tag: i32) -> GpiResult<()> {
        self.field(0xeebb, &tag_order(tag))
    }

    pub fn comment(&mut self, data: &[u8]) -> GpiResult<()> {
        self.field(0xeebb, comment_order(data, &mut [0; 257])?)
    }

    pub(crate) fn image<'b>(
        &mut self, width: i32, height: i32, mut rows: impl Iterator<Item = &'b [u8]>,
    ) -> GpiResult<()> {
        let width = width as u16;
        let height = u16::try_from(height).map_err(|_| GpiError::CAPACITY)?;
        let [w0, w1] = width.to_be_bytes();
        let [h0, h1] = height.to_be_bytes();
        let header = [0xd2, 4, 0, 0, 0, 0, 0x91, 6, 0, 0, w0, w1, h0, h1];
        let trailer = [0x93, 0, 0x49, 0];
        let row_bytes = usize::from(width).div_ceil(8);
        let stride = row_bytes + 2;
        let start = self.used;
        let segment = self.segment;
        let result = (|| {
            let mut remaining = usize::from(height);
            let mut prefix = &header[..];
            while remaining != 0 {
                let prolog = if self.hdc && self.segment.is_none() {
                    OS2_BEGIN_SEGMENT.len() + OS2_VIEW_PROLOG_SIZE
                } else {
                    0
                };
                let budget = i16::MAX as usize - 8 - prolog - prefix.len() - trailer.len();
                let count = remaining.min(budget / stride);
                remaining -= count;
                let suffix = if remaining == 0 { &trailer[..] } else { &[] };
                let field = self.field_payload(0xeebb, prefix.len() + count * stride + suffix.len())?;
                let (head, rest) = field.split_at_mut(prefix.len());
                head.copy_from_slice(prefix);
                let (raster, tail) = rest.split_at_mut(count * stride);
                for order in raster.chunks_exact_mut(stride) {
                    let row = rows.next().filter(|row| row.len() == row_bytes).ok_or(INVALID)?;
                    order[..2].copy_from_slice(&[0x92, row_bytes as u8]);
                    order[2..].copy_from_slice(row);
                }
                tail.copy_from_slice(suffix);
                prefix = &[];
            }
            Ok(())
        })();
        if result.is_err() {
            self.used = start;
            self.segment = segment;
        }
        result
    }

    pub fn relative_line(&mut self, dx: i8, dy: i8) -> GpiResult<()> {
        self.field(0xeebb, &[0xa1, 2, dx as u8, dy as u8])?;
        self.position = None;
        Ok(())
    }

    pub fn marker(&mut self, p: Point) -> GpiResult<()> {
        self.point(0xc2, p)?;
        self.position = Some(p);
        Ok(())
    }

    pub fn set_marker(&mut self, symbol: u8) -> GpiResult<()> {
        self.field(0xeebb, &[0x29, symbol])
    }

    pub fn set_line_type(&mut self, value: u8) -> GpiResult<()> {
        self.line_type(value, false)
    }

    pub(crate) fn line_type(&mut self, value: u8, preserve: bool) -> GpiResult<()> {
        self.attribute_order(&[0x18 | (u8::from(preserve) << 6), value], preserve)
    }

    pub(crate) fn line_attribute(&mut self, attr: LineAttribute, preserve: bool) -> GpiResult<()> {
        let mut order = [0; 8];
        let length = write_line_attribute(attr, preserve, CoordinateFormat::PcLong, &mut order)?;
        self.attribute_order(&order[..length], preserve)
    }

    fn attribute_order(&mut self, order: &[u8], preserve: bool) -> GpiResult<()> {
        self.field(0xeebb, order)?;
        self.attribute_depth += usize::from(preserve);
        Ok(())
    }

    pub(crate) fn path(&mut self, order: PathOrder) -> GpiResult<()> {
        let bytes: &[u8] = match order {
            PathOrder::Begin => &[0xd0, 6, 0, 0, 1, 0, 0, 0],
            PathOrder::Close => &[0x7d, 0],
            PathOrder::End => &[0x7f, 0],
            PathOrder::Fill(FillMode::Alternate) => &[0xd7, 6, 0, 0, 1, 0, 0, 0],
            PathOrder::Fill(FillMode::Winding) => &[0xd7, 6, 0x40, 0, 1, 0, 0, 0],
            PathOrder::Stroke => &[0xd7, 6, 0x20, 0, 1, 0, 0, 0],
            PathOrder::Widen => &[0xd8, 6, 6, 0, 1, 0, 0, 0],
            PathOrder::Clip(FillMode::Alternate) => &[0xb4, 6, 4, 0, 1, 0, 0, 0],
            PathOrder::Clip(FillMode::Winding) => &[0xb4, 6, 6, 0, 1, 0, 0, 0],
            PathOrder::ResetClip => &[0xb4, 6, 0, 0, 0, 0, 0, 0],
        };
        self.field(0xeebb, bytes)?;
        if matches!(order, PathOrder::Close | PathOrder::Begin) {
            self.position = None;
        }
        Ok(())
    }

    pub(crate) fn spline_from(&mut self, start: Point, controls: &[Point; 3]) -> GpiResult<()> {
        let given = self.position != Some(start);
        let mut order = [0; 34];
        let points = [start, controls[0], controls[1], controls[2]];
        let points = &points[usize::from(!given)..];
        let size = points.len() * 8;
        order[..2].copy_from_slice(&[if given { 0xe5 } else { 0xa5 }, size as u8]);
        for (&point, out) in points.iter().zip(order[2..].chunks_exact_mut(8)) {
            CoordinateFormat::PcLong.write_point(point, out)?;
        }
        self.field(0xeebb, &order[..2 + size])?;
        self.position = Some(controls[2]);
        Ok(())
    }

    /// Record a world-coordinate blit, including a snapshot of its source bitmap.
    pub fn wc_bit_blt(
        &mut self, bitmap: Option<&Bitmap<'_>>, points: &[Point; 4], rop: u8, compression: Compression,
    ) -> GpiResult<()> {
        let options = match compression {
            Compression::Or => 0,
            Compression::And => 1,
            Compression::Ignore => 2,
        };
        let mut command = WorldBltOrder::new(*points, rop, options)?;
        let start = self.used;
        let result = (|| {
            if command.uses_source() {
                let tag = u32::try_from(start).map_err(|_| GpiError::CAPACITY)?;
                self.bitmap_image(tag, bitmap.ok_or(INVALID)?)?;
                command.bitmap_tag = tag;
            }
            let image_len = self.used - start;
            let mut orders = [0; 54];
            orders[..6].copy_from_slice(&[0xd2, 4, 0, 0, 0, 0]);
            command.write(CoordinateFormat::PcLong, &mut orders[6..52])?;
            orders[52..].copy_from_slice(&[0x49, 0]);
            self.field(0xeebb, &orders)?;
            if image_len != 0 {
                self.storage[self.graphics_start..start + image_len].rotate_right(image_len);
                self.graphics_start += image_len;
                if let Some(segment) = self.segment.as_mut().filter(|segment| segment.header < start) {
                    segment.header += image_len;
                }
            }
            Ok(())
        })();
        if result.is_err() {
            self.used = start;
        }
        result
    }

    fn bitmap_image(&mut self, tag: u32, bitmap: &Bitmap<'_>) -> GpiResult<()> {
        let info = bitmap.parameters();
        let (raster, palette) = bitmap.raster();
        let row_bytes = raster.len() / usize::from(info.height);
        // PMGPI 1.10 writes whole rows with up to 0x7ff5 raster bytes per field.
        let chunk_size = (0x7ff5 / row_bytes) * row_bytes;
        if chunk_size == 0 {
            return Err(GpiError::UNSUPPORTED);
        }
        let name = image_name(tag.to_le_bytes());
        self.field(0xa8fb, &name)?;
        if info.bits <= 8 {
            let default = [Rgb::BLACK, Rgb::WHITE];
            let palette = if info.bits == 1 { &default } else { &palette[..info.colors()] };
            self.bitmap_color_table(&name, &image_name(tag.to_be_bytes()), palette)?;
        }
        let [w0, w1] = info.width.to_be_bytes();
        let [h0, h1] = info.height.to_be_bytes();
        self.field(0xa6fb, &[1, 0, 0, 0, 0, h0, h1, w0, w1])?;
        let bits = info.bits as u8;
        let mode: &[u8] = if bits <= 8 { &[0x97, 1, 1] } else { &[0x9b, 10, 0, 0, 0, 1, 0, 0, 0, 8, 8, 8] };
        let header = self.field_payload(0xeefb, 25 + mode.len())?;
        header[..25].copy_from_slice(&[
            0x91, 1, 0xff, 0x94, 9, 2, 0, 0, 0, 0, h0, h1, w0, w1,
            0x95, 2, 3, 3, 0x96, 1, bits, 0x98, 2, 1, bits,
        ]);
        header[25..].copy_from_slice(mode);
        let mut chunks = raster.chunks(chunk_size).peekable();
        while let Some(chunk) = chunks.next() {
            let last = chunks.peek().is_none();
            let payload = self.field_payload(0xeefb, 4 + chunk.len() + if last { 2 } else { 0 })?;
            let [high, low] = (chunk.len() as u16).to_be_bytes();
            payload[..4].copy_from_slice(&[0xfe, 0x92, high, low]);
            payload[4..4 + chunk.len()].copy_from_slice(chunk);
            if last {
                payload[4 + chunk.len()..].copy_from_slice(&[0x93, 0]);
            }
        }
        self.field(0xa9fb, &name)
    }

    fn bitmap_color_table(&mut self, image: &[u8; 8], name: &[u8; 8], palette: &[Rgb]) -> GpiResult<()> {
        const COLORS_PER_LIST: usize = 81;
        self.field(0xa8c6, name)?;
        self.field(0xa877, name)?;
        let size = 3 + palette.len() * 3 + palette.len().div_ceil(COLORS_PER_LIST) * 11;
        let payload = self.field_payload(0xb077, size)?;
        payload[..3].copy_from_slice(&[0, 0, 1]);
        let mut output = &mut payload[3..];
        for (index, colors) in palette.chunks(COLORS_PER_LIST).enumerate() {
            let len = 11 + colors.len() * 3;
            let (list, rest) = output.split_at_mut(len);
            list[..11].copy_from_slice(&[len as u8, 1, 0, 1, 0, 0, (index * COLORS_PER_LIST) as u8, 8, 8, 8, 3]);
            for (rgb, bgr) in colors.iter().zip(list[11..].chunks_exact_mut(3)) {
                bgr.copy_from_slice(&[rgb.blue, rgb.green, rgb.red]);
            }
            output = rest;
        }
        self.field(0xa977, name)?;
        self.field(0xa9c6, name)?;
        self.field(0xa8c7, image)?;
        let mut mapping = [0, 14, 12, 2, 0x84, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        mapping[6..].copy_from_slice(name);
        self.field(0xab77, &mapping)?;
        self.field(0xa9c7, image)
    }

    pub(crate) fn into_buffer(self) -> &'a mut [u8] {
        self.storage
    }

    pub(crate) fn seal(&mut self) -> GpiResult<&[u8]> {
        self.check_finish()?;
        self.end_segment();
        self.field(0xa9bb, b"00000002")?;
        self.field(0xa9a8, b"00000001")?;
        Ok(&self.storage[..self.used])
    }

    pub(crate) fn seal_standard_spool(&mut self) -> GpiResult<&[u8]> {
        self.seal()?;
        // The 4.99 reader expects consecutive orders together, with a signed field length.
        // Segment lengths already count payload bytes, independent of EEBB headers.
        let mut read = 0;
        let mut write = 0;
        let mut graphics_start = None;
        while read < self.used {
            let size = usize::from(u16::from_be_bytes([self.storage[read], self.storage[read + 1]]));
            let end = read + size;
            let graphics = self.storage[read + 3..read + 5] == [0xee, 0xbb];
            if let Some(start) = graphics_start.filter(|_| graphics) {
                let new_size = write - start + size - 8;
                if new_size <= i16::MAX as usize {
                    self.storage.copy_within(read + 8..end, write);
                    self.storage[start..start + 2].copy_from_slice(&(new_size as u16).to_be_bytes());
                    write += size - 8;
                    read = end;
                    continue;
                }
            }
            self.storage.copy_within(read..end, write);
            graphics_start = graphics.then_some(write);
            write += size;
            read = end;
        }
        self.used = write;
        Ok(&self.storage[..write])
    }

    pub fn finish(mut self) -> GpiResult<Metafile<'a>> {
        self.seal()?;
        Metafile::load(&mut self.storage[..self.used])
    }
}

#[cfg(test)]
mod stop_tests {
    use super::*;
    use crate::{Rgb, StopDraw};
    #[test]
    fn another_thread_can_stop_between_graphics_orders() {
        let control = StopDraw::new();
        let mut pixels = [0; 4];
        let mut ps = Gpi::new(&mut pixels, 4, 1, &[Rgb::BLACK, Rgb::WHITE])
            .unwrap()
            .with_stop_draw(&control);
        let result = ps.with_stop_checks(|ps| {
            Order::Move(Point::new(1, 0)).draw(ps)?;
            std::thread::scope(|scope| {
                scope.spawn(|| control.set_stop_draw(true));
            });
            Order::Move(Point::new(2, 0)).draw(ps)
        });
        assert_eq!(result, Err(GpiError::STOP_DRAW_OCCURRED));
        assert_eq!(ps.position(), Point::new(1, 0));
        assert!(ps.query_stop_draw());
    }
}
