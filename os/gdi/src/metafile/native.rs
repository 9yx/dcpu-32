//! Native metafiles store full-width logical arguments in caller-owned buffers.
//!
//! Version 1 uses an eight-byte signature, then records consisting of a `u32`
//! opcode, a `u32` parameter word count, and that many `u32` arguments. All
//! words are little-endian. An opcode and count of zero terminate the stream.
//! TextOut stores x, y and the byte count, then the text padded with zeroes.
//! Selection records store an object key and its definition. A pattern brush
//! includes 64 COLORREF words. Each key is bound to its first definition.
//! Region records store the state or drawing operation followed by its disjoint
//! rectangles, with four signed 32-bit coordinates per rectangle.
//! Transfer records preserve the original source rectangle and embed the
//! surface intersection as packed RGB words, or read from the playback DC.

use super::regions::RegionRecord;
use super::selection::{
    decode_log_brush, Kind as SelectionKind, PatternData, ReplayObjects, PATTERN_BYTES,
};
use super::transfers::{BlitRecord, PREFIX_WORDS, TRANSFER};
use super::{legacy, LegacyPlaybackError, MetafileDevice, MetafileOutput, PathData};
use crate::font::{LogFont, StockFont};
use crate::{
    BackgroundMode, ColorRef, DcHandle, Error, EscapeDriver, FillMode, FontHandle, Gdi,
    LogBrush, LogPen, MapMode, Object, PenStyle, Point, Rect, RelAbs, Rop2, Rop3,
    StretchBltMode,
};

const MAX_METAFILES: usize = 8;
const HEADER: &[u8] = b"GDI32\0\x01\0";
const END: &[u8] = &[0; 8];
const MOVE_TO: u32 = 0x0214;
const LINE_TO: u32 = 0x0213;
const RECTANGLE: u32 = 0x041b;
const SAVE_DC: u32 = 0x001e;
const RESTORE_DC: u32 = 0x0127;
const SET_BK_MODE: u32 = 0x0102;
const SET_PIXEL: u32 = 0x041f;
const SET_BACKGROUND_COLOR: u32 = 0x0201;
const SET_MAP_MODE: u32 = 0x0103;
const SET_ROP2: u32 = 0x0104;
const SET_REL_ABS: u32 = 0x0105;
const SET_POLY_FILL_MODE: u32 = 0x0106;
const SET_STRETCH_BLT_MODE: u32 = 0x0107;
const SET_TEXT_CHARACTER_EXTRA: u32 = 0x0108;
const SET_TEXT_COLOR: u32 = 0x0209;
const SET_TEXT_JUSTIFICATION: u32 = 0x020a;
const SET_WINDOW_ORIGIN: u32 = 0x020b;
const SET_WINDOW_EXTENT: u32 = 0x020c;
const SET_VIEWPORT_ORIGIN: u32 = 0x020d;
const SET_VIEWPORT_EXTENT: u32 = 0x020e;
const OFFSET_WINDOW_ORIGIN: u32 = 0x020f;
const SCALE_WINDOW_EXTENT: u32 = 0x0410;
const OFFSET_VIEWPORT_ORIGIN: u32 = 0x0211;
const SCALE_VIEWPORT_EXTENT: u32 = 0x0412;
const EXCLUDE_CLIP_RECT: u32 = 0x0415;
const INTERSECT_CLIP_RECT: u32 = 0x0416;
const OFFSET_CLIP_REGION: u32 = 0x0220;
const ARC: u32 = 0x0817;
const ELLIPSE: u32 = 0x0418;
const FLOOD_FILL: u32 = 0x0419;
const PIE: u32 = 0x081a;
const ROUND_RECT: u32 = 0x061c;
const PAT_BLT: u32 = 0x061d;
const TEXT_OUT: u32 = 0x0521;
const ESCAPE: u32 = 0x0626;
const POLYGON: u32 = 0x0324;
const POLYLINE: u32 = 0x0325;
const SET_BRUSH_ORIGIN: u32 = 0x10000;
const SELECT_PEN: u32 = 0x10001;
const SELECT_BRUSH: u32 = 0x10002;
const SELECT_PATTERN: u32 = 0x10003;
const SELECT_FONT: u32 = 0x10006;
const SELECT_STOCK_FONT: u32 = 0x10007;
const FILL_DEVICE_BRUSH_RECT: u32 = 0x10008;
const PATTERN_MASK_BLT: u32 = 0x10009;
const FONT_FIELDS_BYTES: usize = 13 * 4;
const LOG_FONT_BYTES: usize = FONT_FIELDS_BYTES + 32;

#[repr(transparent)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MetafileHandle(u32);

impl MetafileHandle {
    pub const fn raw(self) -> u32 {
        self.0
    }
}

#[repr(transparent)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MetafileBitsHandle(u32);

impl MetafileBitsHandle {
    pub const fn raw(self) -> u32 {
        self.0
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Command<'a> {
    MoveTo(Point),
    LineTo(Point),
    Rectangle(Rect),
    SaveDc,
    RestoreDc(i32),
    SetBkMode(BackgroundMode),
    SetPixel(Point, ColorRef),
    FloodFill(Point, ColorRef),
    SetBkColor(ColorRef),
    SetMapMode(MapMode),
    SetRop2(Rop2),
    SetRelAbs(RelAbs),
    SetPolyFillMode(FillMode),
    SetStretchBltMode(StretchBltMode),
    SetTextCharacterExtra(i32),
    SetTextColor(ColorRef),
    SetTextJustification(i32, u32),
    SetWindowOrigin(Point),
    SetWindowExtent(Point),
    SetViewportOrigin(Point),
    SetViewportExtent(Point),
    OffsetWindowOrigin(Point),
    ScaleWindowExtent(Point, Point),
    OffsetViewportOrigin(Point),
    ScaleViewportExtent(Point, Point),
    Arc(Rect, Point, Point),
    Ellipse(Rect),
    Pie(Rect, Point, Point),
    RoundRect(Rect, Point),
    PatBlt(Rect, Rop3),
    FillDeviceBrushRect(Rect, ColorRef, Point),
    PatternMaskBlt(Rect, [u8; 8], Rop3),
    TextOut(Point, &'a [u8]),
    Escape(u32, &'a [u8]),
    Polygon(PathData<'a>),
    Polyline(PathData<'a>),
    SetBrushOrigin(Point),
    SelectPen(u32, LogPen),
    SelectBrush(u32, LogBrush),
    SelectPattern(u32, bool, PatternData<'a>),
    SelectFont(u32, LogFont),
    SelectStockFont(Option<StockFont>),
    Region(RegionRecord<'a>),
    ExcludeClipRect(Rect),
    IntersectClipRect(Rect),
    OffsetClipRegion(Point),
    Transfer(BlitRecord<'a>),
}

impl Command<'_> {
    fn words(self) -> (u32, usize, [u32; PREFIX_WORDS]) {
        match self {
            Self::MoveTo(point) => encode(MOVE_TO, [point.x as u32, point.y as u32]),
            Self::LineTo(point) => encode(LINE_TO, [point.x as u32, point.y as u32]),
            Self::Rectangle(rect) => encode(
                RECTANGLE,
                [
                    rect.left as u32,
                    rect.top as u32,
                    rect.right as u32,
                    rect.bottom as u32,
                ],
            ),
            Self::SaveDc => encode(SAVE_DC, []),
            Self::RestoreDc(level) => encode(RESTORE_DC, [level as u32]),
            Self::SetBkMode(mode) => encode(SET_BK_MODE, [mode as u32]),
            Self::SetPixel(point, color) => {
                encode(SET_PIXEL, [point.x as u32, point.y as u32, color.raw()])
            }
            Self::FloodFill(point, boundary) => {
                encode(FLOOD_FILL, [point.x as u32, point.y as u32, boundary.raw()])
            }
            Self::SetBkColor(value) => encode(SET_BACKGROUND_COLOR, [value.raw()]),
            Self::SetMapMode(value) => encode(SET_MAP_MODE, [value as u32]),
            Self::SetRop2(value) => encode(SET_ROP2, [value.code()]),
            Self::SetRelAbs(value) => encode(SET_REL_ABS, [value as u32]),
            Self::SetPolyFillMode(value) => encode(SET_POLY_FILL_MODE, [value as u32]),
            Self::SetStretchBltMode(value) => encode(SET_STRETCH_BLT_MODE, [value as u32]),
            Self::SetTextCharacterExtra(value) => {
                encode(SET_TEXT_CHARACTER_EXTRA, [value as u32])
            }
            Self::SetTextColor(value) => encode(SET_TEXT_COLOR, [value.raw()]),
            Self::SetTextJustification(value, other) => {
                encode(SET_TEXT_JUSTIFICATION, [value as u32, other])
            }
            Self::SetWindowOrigin(value) => {
                encode(SET_WINDOW_ORIGIN, [value.x as u32, value.y as u32])
            }
            Self::SetWindowExtent(value) => {
                encode(SET_WINDOW_EXTENT, [value.x as u32, value.y as u32])
            }
            Self::SetViewportOrigin(value) => {
                encode(SET_VIEWPORT_ORIGIN, [value.x as u32, value.y as u32])
            }
            Self::SetViewportExtent(value) => {
                encode(SET_VIEWPORT_EXTENT, [value.x as u32, value.y as u32])
            }
            Self::OffsetWindowOrigin(value) => {
                encode(OFFSET_WINDOW_ORIGIN, [value.x as u32, value.y as u32])
            }
            Self::ScaleWindowExtent(value, other) => encode(
                SCALE_WINDOW_EXTENT,
                [
                    value.x as u32,
                    value.y as u32,
                    other.x as u32,
                    other.y as u32,
                ],
            ),
            Self::OffsetViewportOrigin(value) => {
                encode(OFFSET_VIEWPORT_ORIGIN, [value.x as u32, value.y as u32])
            }
            Self::ScaleViewportExtent(value, other) => encode(
                SCALE_VIEWPORT_EXTENT,
                [
                    value.x as u32,
                    value.y as u32,
                    other.x as u32,
                    other.y as u32,
                ],
            ),
            Self::Arc(rect, start, end) => encode(
                ARC,
                [
                    rect.left as u32,
                    rect.top as u32,
                    rect.right as u32,
                    rect.bottom as u32,
                    start.x as u32,
                    start.y as u32,
                    end.x as u32,
                    end.y as u32,
                ],
            ),
            Self::Ellipse(value) => encode(
                ELLIPSE,
                [
                    value.left as u32,
                    value.top as u32,
                    value.right as u32,
                    value.bottom as u32,
                ],
            ),
            Self::Pie(rect, start, end) => encode(
                PIE,
                [
                    rect.left as u32,
                    rect.top as u32,
                    rect.right as u32,
                    rect.bottom as u32,
                    start.x as u32,
                    start.y as u32,
                    end.x as u32,
                    end.y as u32,
                ],
            ),
            Self::RoundRect(value, other) => encode(
                ROUND_RECT,
                [
                    value.left as u32,
                    value.top as u32,
                    value.right as u32,
                    value.bottom as u32,
                    other.x as u32,
                    other.y as u32,
                ],
            ),
            Self::PatBlt(value, other) => encode(
                PAT_BLT,
                [
                    value.left as u32,
                    value.top as u32,
                    value.right as u32,
                    value.bottom as u32,
                    other.code(),
                ],
            ),
            Self::FillDeviceBrushRect(rect, color, origin) => encode(
                FILL_DEVICE_BRUSH_RECT,
                [rect.left as u32, rect.top as u32, rect.right as u32, rect.bottom as u32,
                 color.raw(), origin.x as u32, origin.y as u32],
            ),
            Self::PatternMaskBlt(rect, rows, rop) => {
                let pattern = u64::from_le_bytes(rows);
                encode(PATTERN_MASK_BLT, [rect.left as u32, rect.top as u32, rect.right as u32,
                    rect.bottom as u32, rop.code(), pattern as u32, (pattern >> 32) as u32])
            }
            Self::TextOut(value, other) => encode(
                TEXT_OUT,
                [value.x as u32, value.y as u32, other.len() as u32],
            ),
            Self::Escape(code, input) => encode(ESCAPE, [code, input.len() as u32]),
            Self::Polygon(path) => encode(POLYGON, [path.len() as u32]),
            Self::Polyline(path) => encode(POLYLINE, [path.len() as u32]),
            Self::SetBrushOrigin(value) => {
                encode(SET_BRUSH_ORIGIN, [value.x as u32, value.y as u32])
            }
            Self::SelectPen(key, pen) => encode(
                SELECT_PEN,
                [
                    key,
                    pen.style as u32,
                    pen.width.x as u32,
                    pen.width.y as u32,
                    pen.color.raw(),
                ],
            ),
            Self::SelectBrush(key, brush) => encode(
                SELECT_BRUSH,
                [key, brush.style as u32, brush.color.raw(), brush.hatch],
            ),
            Self::SelectPattern(key, monochrome, _) => {
                encode(SELECT_PATTERN, [key, u32::from(monochrome)])
            }
            Self::SelectFont(key, _) => encode(SELECT_FONT, [key]),
            Self::SelectStockFont(stock) => {
                encode(SELECT_STOCK_FONT, [stock.map_or(0, |font| font as u32)])
            }
            Self::Region(region) => {
                let (opcode, count, prefix) = region.words();
                let (opcode, _, words) = encode(opcode, prefix);
                (opcode, count, words)
            }
            Self::Transfer(transfer) => encode(TRANSFER, transfer.words()),
            Self::ExcludeClipRect(rect) | Self::IntersectClipRect(rect) => encode(
                if matches!(self, Self::ExcludeClipRect(_)) {
                    EXCLUDE_CLIP_RECT
                } else {
                    INTERSECT_CLIP_RECT
                },
                [
                    rect.left as u32,
                    rect.top as u32,
                    rect.right as u32,
                    rect.bottom as u32,
                ],
            ),
            Self::OffsetClipRegion(delta) => {
                encode(OFFSET_CLIP_REGION, [delta.x as u32, delta.y as u32])
            }
        }
    }

    pub(super) fn update_depth(self, depth: &mut i32) -> Result<(), Error> {
        match self {
            Self::SaveDc => *depth = depth.checked_add(1).ok_or(Error::Overflow)?,
            Self::RestoreDc(level) if level < 0 && level >= -*depth => *depth += level,
            Self::RestoreDc(_) => return Err(Error::InvalidParameter),
            _ => {}
        }
        Ok(())
    }

    pub(super) fn play(
        self,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        scratch: &mut [u32],
        driver: &mut Option<&mut MetafileDevice<'_>>,
    ) -> Result<(), Error> {
        match self {
            Self::MoveTo(point) => gdi.move_to(dc, point).map(|_| ()),
            Self::LineTo(point) => gdi.line_to(dc, point),
            Self::Rectangle(rect) => gdi.rectangle(dc, rect),
            Self::SaveDc => gdi.save_dc(dc).map(|_| ()),
            Self::RestoreDc(level) => gdi.restore_dc(dc, level),
            Self::SetBkMode(mode) => gdi.set_background_mode(dc, mode).map(|_| ()),
            Self::SetPixel(point, color) => gdi.draw_pixel(dc, point, color).map(|_| ()),
            Self::FloodFill(point, boundary) => {
                gdi.replay_flood_fill(dc, point, boundary, scratch)
            }
            Self::SetBkColor(value) => gdi.set_background_color(dc, value).map(|_| ()),
            Self::SetMapMode(value) => gdi.set_map_mode(dc, value).map(|_| ()),
            Self::SetRop2(value) => gdi.set_rop2(dc, value).map(|_| ()),
            Self::SetRelAbs(value) => gdi.set_rel_abs(dc, value).map(|_| ()),
            Self::SetPolyFillMode(value) => gdi.set_poly_fill_mode(dc, value).map(|_| ()),
            Self::SetStretchBltMode(value) => gdi.set_stretch_blt_mode(dc, value).map(|_| ()),
            Self::SetTextCharacterExtra(value) => {
                gdi.set_text_character_extra(dc, value).map(|_| ())
            }
            Self::SetTextColor(value) => gdi.set_text_color(dc, value).map(|_| ()),
            Self::SetTextJustification(value, other) => {
                gdi.set_text_justification(dc, value, other)
            }
            Self::SetWindowOrigin(value) => gdi.set_window_origin(dc, value).map(|_| ()),
            Self::SetWindowExtent(value) => gdi.set_window_extent(dc, value).map(|_| ()),
            Self::SetViewportOrigin(value) => gdi.set_viewport_origin(dc, value).map(|_| ()),
            Self::SetViewportExtent(value) => gdi.set_viewport_extent(dc, value).map(|_| ()),
            Self::OffsetWindowOrigin(value) => gdi.offset_window_origin(dc, value).map(|_| ()),
            Self::ScaleWindowExtent(value, other) => {
                gdi.scale_window_extent(dc, value, other).map(|_| ())
            }
            Self::OffsetViewportOrigin(value) => {
                gdi.offset_viewport_origin(dc, value).map(|_| ())
            }
            Self::ScaleViewportExtent(value, other) => {
                gdi.scale_viewport_extent(dc, value, other).map(|_| ())
            }
            Self::Arc(rect, start, end) => gdi.arc(dc, rect, start, end),
            Self::Ellipse(value) => gdi.ellipse(dc, value),
            Self::Pie(rect, start, end) => gdi.pie(dc, rect, start, end),
            Self::RoundRect(value, other) => gdi.round_rect(dc, value, other),
            Self::PatBlt(value, other) => gdi.pat_blt(dc, value, other),
            Self::FillDeviceBrushRect(rect, color, origin) => gdi.fill_device_brush_rect(dc, rect, color, origin),
            Self::PatternMaskBlt(rect, rows, rop) => gdi.pattern_mask_blt(dc, rect, rows, rop),
            Self::TextOut(value, other) => gdi.text_out(dc, value, other),
            Self::Escape(code, input) => match driver {
                Some(control) => control(&mut MetafileOutput { gdi, dc }, code, input),
                None => gdi.escape_raw(dc, code, input, None).map(|_| ()),
            },
            Self::Polygon(path) => gdi.replay_polygon(dc, path.iter()),
            Self::Polyline(path) => gdi.draw_polyline(dc, path.iter()),
            Self::SetBrushOrigin(value) => gdi.set_brush_origin(dc, value).map(|_| ()),
            Self::ExcludeClipRect(rect) => gdi.exclude_clip_rect(dc, rect).map(|_| ()),
            Self::IntersectClipRect(rect) => gdi.intersect_clip_rect(dc, rect).map(|_| ()),
            Self::OffsetClipRegion(delta) => gdi.offset_clip_rgn(dc, delta).map(|_| ()),
            Self::SelectStockFont(Some(stock)) => gdi
                .select_font(dc, FontHandle::from_stock(stock))
                .map(|_| ()),
            Self::SelectStockFont(None) => gdi.select_default_font(dc).map(|_| ()),
            Self::SelectPen(..)
            | Self::SelectBrush(..)
            | Self::SelectPattern(..)
            | Self::SelectFont(..)
            | Self::Region(_)
            | Self::Transfer(_) => Err(Error::InvalidParameter),
        }
    }
}

fn encode<const N: usize>(
    opcode: u32,
    payload: [u32; N],
) -> (u32, usize, [u32; PREFIX_WORDS]) {
    let mut words = [0; PREFIX_WORDS];
    words[..N].copy_from_slice(&payload);
    (opcode, N, words)
}

pub(super) fn read_word(bytes: &[u8]) -> Result<u32, Error> {
    Ok(u32::from_le_bytes(
        bytes.try_into().map_err(|_| Error::InvalidParameter)?,
    ))
}

pub(super) fn decode_color(raw: u32) -> Result<ColorRef, Error> {
    let color = ColorRef::from_raw(raw);
    if raw != color.raw() {
        return Err(Error::InvalidParameter);
    }
    Ok(color)
}

fn decode_blob(bytes: &[u8], count: usize) -> Result<&[u8], Error> {
    let (data, padding) = bytes
        .split_at_checked(count)
        .ok_or(Error::InvalidParameter)?;
    if padding.len() >= 4 || padding.iter().any(|&byte| byte != 0) {
        return Err(Error::InvalidParameter);
    }
    Ok(data)
}

fn decode(bytes: &[u8]) -> Result<(Option<Command<'_>>, usize), Error> {
    let (header, bytes) = bytes
        .split_at_checked(END.len())
        .ok_or(Error::InvalidParameter)?;
    let opcode = read_word(&header[..4])?;
    let words = read_word(&header[4..])?;
    let length = (words as usize)
        .checked_mul(4)
        .ok_or(Error::InvalidParameter)?;
    let payload = bytes.get(..length).ok_or(Error::InvalidParameter)?;
    if opcode == TRANSFER {
        return Ok((
            Some(Command::Transfer(BlitRecord::decode(payload)?)),
            END.len() + length,
        ));
    }
    if let Some(region) = RegionRecord::decode(opcode, payload)? {
        return Ok((Some(Command::Region(region)), END.len() + length));
    }
    if opcode == SELECT_FONT {
        if length != 4 + LOG_FONT_BYTES {
            return Err(Error::InvalidParameter);
        }
        let key = read_word(&payload[..4])?;
        let (fields, face) = payload[4..].split_at(FONT_FIELDS_BYTES);
        let mut values = [0; 13];
        for (value, bytes) in values.iter_mut().zip(fields.chunks_exact(4)) {
            *value = read_word(bytes)?;
        }
        let font = LogFont::from_fields(values, face.try_into().unwrap());
        font.validate()?;
        return Ok((Some(Command::SelectFont(key, font)), END.len() + length));
    }
    if opcode == SELECT_PATTERN {
        let (prefix, pixels) = payload.split_at_checked(8).ok_or(Error::InvalidParameter)?;
        let key = read_word(&prefix[..4])?;
        let monochrome = match read_word(&prefix[4..])? {
            0 => false,
            1 => true,
            _ => return Err(Error::InvalidParameter),
        };
        return Ok((
            Some(Command::SelectPattern(
                key,
                monochrome,
                PatternData::decode(pixels)?,
            )),
            END.len() + length,
        ));
    }
    if opcode == TEXT_OUT {
        let (prefix, text) = payload
            .split_at_checked(12)
            .ok_or(Error::InvalidParameter)?;
        let x = read_word(&prefix[..4])? as i32;
        let y = read_word(&prefix[4..8])? as i32;
        let text_len = read_word(&prefix[8..])? as usize;
        let text = decode_blob(text, text_len)?;
        return Ok((
            Some(Command::TextOut(Point::new(x, y), text)),
            END.len() + length,
        ));
    }
    if opcode == ESCAPE {
        let (prefix, input) = payload.split_at_checked(8).ok_or(Error::InvalidParameter)?;
        let code = read_word(&prefix[..4])?;
        let length_bytes = read_word(&prefix[4..])? as usize;
        let input = decode_blob(input, length_bytes)?;
        return Ok((Some(Command::Escape(code, input)), END.len() + length));
    }
    if matches!(opcode, POLYGON | POLYLINE) {
        let (count, points) = payload.split_at_checked(4).ok_or(Error::InvalidParameter)?;
        let count = read_word(count)? as usize;
        let minimum = if opcode == POLYGON { 3 } else { 2 };
        if count < minimum || count.checked_mul(8) != Some(points.len()) {
            return Err(Error::InvalidParameter);
        }
        let path = PathData::Native(points);
        let command = if opcode == POLYGON {
            Command::Polygon(path)
        } else {
            Command::Polyline(path)
        };
        return Ok((Some(command), END.len() + length));
    }
    let mut values = [0; 8];
    if words > values.len() as u32 {
        return Err(Error::InvalidParameter);
    }
    for (value, data) in values.iter_mut().zip(payload.chunks_exact(4)) {
        *value = read_word(data)?;
    }
    let [a, b, c, d, e, f, g, h] = values;
    let command = match (opcode, words) {
        (0, 0) if bytes.is_empty() => return Ok((None, END.len())),
        (MOVE_TO, 2) => Command::MoveTo(Point::new(a as i32, b as i32)),
        (LINE_TO, 2) => Command::LineTo(Point::new(a as i32, b as i32)),
        (RECTANGLE, 4) => {
            Command::Rectangle(Rect::new(a as i32, b as i32, c as i32, d as i32))
        }
        (SAVE_DC, 0) => Command::SaveDc,
        (RESTORE_DC, 1) => Command::RestoreDc(a as i32),
        (SET_BK_MODE, 1) => Command::SetBkMode(match a {
            1 => BackgroundMode::Transparent,
            2 => BackgroundMode::Opaque,
            _ => return Err(Error::InvalidParameter),
        }),
        (SET_PIXEL, 3) => Command::SetPixel(Point::new(a as i32, b as i32), decode_color(c)?),
        (FLOOD_FILL, 3) => {
            Command::FloodFill(Point::new(a as i32, b as i32), decode_color(c)?)
        }
        (SET_BACKGROUND_COLOR, 1) => Command::SetBkColor(decode_color(a)?),
        (SET_MAP_MODE, 1) => Command::SetMapMode(MapMode::from_code(a)?),
        (SET_ROP2, 1) => Command::SetRop2(Rop2::new(a)?),
        (SET_REL_ABS, 1) => Command::SetRelAbs(RelAbs::from_code(a)?),
        (SET_POLY_FILL_MODE, 1) => Command::SetPolyFillMode(FillMode::from_code(a)?),
        (SET_STRETCH_BLT_MODE, 1) => Command::SetStretchBltMode(match a {
            1 => StretchBltMode::BlackOnWhite,
            2 => StretchBltMode::WhiteOnBlack,
            3 => StretchBltMode::ColorOnColor,
            _ => return Err(Error::InvalidParameter),
        }),
        (SET_TEXT_CHARACTER_EXTRA, 1) => Command::SetTextCharacterExtra(a as i32),
        (SET_TEXT_COLOR, 1) => Command::SetTextColor(decode_color(a)?),
        (SET_TEXT_JUSTIFICATION, 2) if a == 0 || b != 0 => {
            Command::SetTextJustification(a as i32, b)
        }
        (SET_WINDOW_ORIGIN, 2) => Command::SetWindowOrigin(Point::new(a as i32, b as i32)),
        (SET_WINDOW_EXTENT, 2) => Command::SetWindowExtent(Point::new(a as i32, b as i32)),
        (SET_VIEWPORT_ORIGIN, 2) => Command::SetViewportOrigin(Point::new(a as i32, b as i32)),
        (SET_VIEWPORT_EXTENT, 2) => Command::SetViewportExtent(Point::new(a as i32, b as i32)),
        (OFFSET_WINDOW_ORIGIN, 2) => {
            Command::OffsetWindowOrigin(Point::new(a as i32, b as i32))
        }
        (SCALE_WINDOW_EXTENT, 4) => Command::ScaleWindowExtent(
            Point::new(a as i32, b as i32),
            Point::new(c as i32, d as i32),
        ),
        (OFFSET_VIEWPORT_ORIGIN, 2) => {
            Command::OffsetViewportOrigin(Point::new(a as i32, b as i32))
        }
        (SCALE_VIEWPORT_EXTENT, 4) => Command::ScaleViewportExtent(
            Point::new(a as i32, b as i32),
            Point::new(c as i32, d as i32),
        ),
        (ARC, 8) => Command::Arc(
            Rect::new(a as i32, b as i32, c as i32, d as i32),
            Point::new(e as i32, f as i32),
            Point::new(g as i32, h as i32),
        ),
        (ELLIPSE, 4) => Command::Ellipse(Rect::new(a as i32, b as i32, c as i32, d as i32)),
        (PIE, 8) => Command::Pie(
            Rect::new(a as i32, b as i32, c as i32, d as i32),
            Point::new(e as i32, f as i32),
            Point::new(g as i32, h as i32),
        ),
        (ROUND_RECT, 6) => Command::RoundRect(
            Rect::new(a as i32, b as i32, c as i32, d as i32),
            Point::new(e as i32, f as i32),
        ),
        (FILL_DEVICE_BRUSH_RECT, 7) => Command::FillDeviceBrushRect(
            Rect::new(a as i32, b as i32, c as i32, d as i32),
            decode_color(e)?, Point::new(f as i32, g as i32),
        ),
        (PAT_BLT, 5) | (PATTERN_MASK_BLT, 7) => {
            let rop = Rop3::new(e)?;
            if rop.uses_source() {
                return Err(Error::InvalidParameter);
            }
            let rect = Rect::new(a as i32, b as i32, c as i32, d as i32);
            if opcode == PAT_BLT {
                Command::PatBlt(rect, rop)
            } else {
                let pattern = u64::from(f) | (u64::from(g) << 32);
                Command::PatternMaskBlt(rect, pattern.to_le_bytes(), rop)
            }
        }
        (SET_BRUSH_ORIGIN, 2) => Command::SetBrushOrigin(Point::new(a as i32, b as i32)),
        (EXCLUDE_CLIP_RECT, 4) => {
            Command::ExcludeClipRect(Rect::new(a as i32, b as i32, c as i32, d as i32))
        }
        (INTERSECT_CLIP_RECT, 4) => {
            Command::IntersectClipRect(Rect::new(a as i32, b as i32, c as i32, d as i32))
        }
        (OFFSET_CLIP_REGION, 2) => Command::OffsetClipRegion(Point::new(a as i32, b as i32)),
        (SELECT_PEN, 5) => Command::SelectPen(
            a,
            LogPen {
                style: PenStyle::from_code(b)?,
                width: Point::new(c as i32, d as i32),
                color: decode_color(e)?,
            },
        ),
        (SELECT_BRUSH, 4) => Command::SelectBrush(a, decode_log_brush(b, c, d)?),
        (SELECT_STOCK_FONT, 1) => Command::SelectStockFont(if a == 0 {
            None
        } else {
            Some(StockFont::from_index(a).ok_or(Error::InvalidParameter)?)
        }),
        _ => return Err(Error::InvalidParameter),
    };
    Ok((Some(command), END.len() + length))
}

fn validate(bytes: &[u8]) -> Result<(), Error> {
    let mut cursor = bytes.strip_prefix(HEADER).ok_or(Error::InvalidParameter)?;
    let mut depth = 0;
    loop {
        let (command, consumed) = decode(cursor)?;
        let Some(command) = command else {
            return if depth == 0 {
                Ok(())
            } else {
                Err(Error::InvalidParameter)
            };
        };
        if let Command::Region(region) = command {
            region.validate()?;
        }
        command.update_depth(&mut depth)?;
        cursor = &cursor[consumed..];
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Recording(DcHandle),
    Metafile(MetafileHandle),
    Bits(MetafileBitsHandle),
}

struct Entry<'a> {
    kind: Kind,
    storage: &'a mut [u8],
    used: usize,
}

impl Entry<'_> {
    fn bytes(&self) -> &[u8] {
        &self.storage[..self.used]
    }
}

pub(crate) struct Store<'a> {
    entries: [Option<Entry<'a>>; MAX_METAFILES],
    next_handle: u32,
}

impl<'a> Store<'a> {
    pub(crate) const fn new() -> Self {
        Self {
            entries: [const { None }; MAX_METAFILES],
            next_handle: 1,
        }
    }

    fn slot(&self, kind: Kind) -> Result<usize, Error> {
        self.entries
            .iter()
            .position(|entry| entry.as_ref().is_some_and(|entry| entry.kind == kind))
            .ok_or(Error::InvalidHandle)
    }

    fn vacancy(&self) -> Result<usize, Error> {
        self.entries
            .iter()
            .position(Option::is_none)
            .ok_or(Error::Capacity)
    }

    fn next_id(&mut self) -> Result<u32, Error> {
        let id = self.next_handle;
        self.next_handle = id.checked_add(1).ok_or(Error::Overflow)?;
        Ok(id)
    }

    fn entry(&self, kind: Kind) -> Result<&Entry<'a>, Error> {
        Ok(self.entries[self.slot(kind)?].as_ref().unwrap())
    }

    fn release(&mut self, kind: Kind) -> Result<&'a mut [u8], Error> {
        let slot = self.slot(kind)?;
        Ok(self.entries[slot].take().unwrap().storage)
    }

    pub(crate) fn is_recording(&self, dc: DcHandle) -> bool {
        self.slot(Kind::Recording(dc)).is_ok()
    }

    pub(crate) fn reject_recording(&self, dc: DcHandle) -> Result<(), Error> {
        if self.is_recording(dc) {
            return Err(Error::InvalidParameter);
        }
        Ok(())
    }

    /// Append a compound operation while keeping a complete stream on failure.
    pub(crate) fn record_all<'b>(
        &mut self,
        dc: DcHandle,
        commands: impl IntoIterator<Item = Command<'b>>,
    ) -> Result<(), Error> {
        let slot = self.slot(Kind::Recording(dc))?;
        let used = self.entries[slot].as_ref().unwrap().used;
        for command in commands {
            if let Err(error) = self.record(dc, command) {
                let entry = self.entries[slot].as_mut().unwrap();
                entry.storage[used - END.len()..used].copy_from_slice(END);
                entry.used = used;
                return Err(error);
            }
        }
        Ok(())
    }

    /// Append before committing the DC change so capacity errors leave it intact.
    pub(crate) fn record(
        &mut self,
        dc: DcHandle,
        command: Command<'_>,
    ) -> Result<bool, Error> {
        let Ok(slot) = self.slot(Kind::Recording(dc)) else {
            return Ok(false);
        };
        let entry = self.entries[slot].as_mut().unwrap();
        let (opcode, count, words) = command.words();
        let blob = match command {
            Command::TextOut(_, bytes) | Command::Escape(_, bytes) => bytes,
            _ => &[],
        };
        let trailing_len = match command {
            Command::SelectPattern(..) => PATTERN_BYTES,
            Command::SelectFont(..) => LOG_FONT_BYTES,
            Command::Polygon(path) | Command::Polyline(path) => path.trailing_len()?,
            Command::Region(region) => region.trailing_len(),
            Command::Transfer(transfer) => transfer.trailing_len()?,
            _ => blob.len(),
        };
        u32::try_from(blob.len()).map_err(|_| Error::Overflow)?;
        let payload_words = count
            .checked_add(trailing_len.div_ceil(4))
            .ok_or(Error::Overflow)?;
        let word_count = u32::try_from(payload_words).map_err(|_| Error::Overflow)?;
        let payload_len = payload_words.checked_mul(4).ok_or(Error::Overflow)?;
        let required = payload_len
            .checked_add(END.len() * 2)
            .ok_or(Error::Overflow)?;
        let bytes = entry.storage[entry.used - END.len()..]
            .get_mut(..required)
            .ok_or(Error::Capacity)?;
        bytes[..4].copy_from_slice(&opcode.to_le_bytes());
        bytes[4..8].copy_from_slice(&word_count.to_le_bytes());
        let (payload, end) = bytes[END.len()..].split_at_mut(payload_len);
        let (prefix, trailing) = payload.split_at_mut(count * 4);
        for (field, word) in prefix.chunks_exact_mut(4).zip(words) {
            field.copy_from_slice(&word.to_le_bytes());
        }
        match command {
            Command::SelectPattern(_, _, pattern) => pattern.write(trailing),
            Command::SelectFont(_, font) => {
                let (fields, face) = trailing.split_at_mut(FONT_FIELDS_BYTES);
                for (bytes, field) in fields.chunks_exact_mut(4).zip(font.fields()) {
                    bytes.copy_from_slice(&field.to_le_bytes());
                }
                face.copy_from_slice(&font.face);
            }
            Command::Polygon(path) | Command::Polyline(path) => path.write(trailing),
            Command::Region(region) => region.write(trailing),
            Command::Transfer(transfer) => transfer.write(trailing),
            _ => {
                let (data, padding) = trailing.split_at_mut(blob.len());
                data.copy_from_slice(blob);
                padding.fill(0);
            }
        }
        end.copy_from_slice(END);
        entry.used += END.len() + payload_len;
        Ok(true)
    }
}

impl<'a> Gdi<'a> {
    /// Start recording into a caller-supplied buffer.
    ///
    /// The DC records supported logical drawing and state operations.
    /// Use [`Self::close_metafile`] to publish the stream or
    /// [`Self::abort_metafile`] to recover the buffer without publishing it.
    pub fn create_metafile(&mut self, storage: &'a mut [u8]) -> Result<DcHandle, Error> {
        let slot = self.metafiles.vacancy()?;
        let used = HEADER.len() + END.len();
        if storage.len() < used {
            return Err(Error::Capacity);
        }
        let dc = self.create_compatible_dc()?;
        storage[..HEADER.len()].copy_from_slice(HEADER);
        storage[HEADER.len()..used].copy_from_slice(END);
        self.metafiles.entries[slot] = Some(Entry {
            kind: Kind::Recording(dc),
            storage,
            used,
        });
        Ok(dc)
    }

    /// Finish a recording with balanced SaveDC/RestoreDC operations.
    /// An error leaves the recording open.
    pub fn close_metafile(&mut self, dc: DcHandle) -> Result<MetafileHandle, Error> {
        self.state(dc)?;
        let slot = self.metafiles.slot(Kind::Recording(dc))?;
        validate(self.metafiles.entries[slot].as_ref().unwrap().bytes())?;
        let handle = MetafileHandle(self.metafiles.next_id()?);
        self.metafiles.entries[slot].as_mut().unwrap().kind = Kind::Metafile(handle);
        self.delete_dc(dc)?;
        Ok(handle)
    }

    /// Discard a recording and hand its buffer back to the caller.
    pub fn abort_metafile(&mut self, dc: DcHandle) -> Result<&'a mut [u8], Error> {
        self.state(dc)?;
        let storage = self.metafiles.release(Kind::Recording(dc))?;
        self.delete_dc(dc)?;
        Ok(storage)
    }

    /// Import a complete native or Windows 1.01 OEM metafile already read by the caller.
    pub fn get_metafile(
        &mut self,
        storage: &'a mut [u8],
        used: usize,
    ) -> Result<MetafileHandle, Error> {
        let bytes = storage.get(..used).ok_or(Error::InvalidParameter)?;
        if bytes.starts_with(HEADER) {
            validate(bytes)?;
        } else {
            legacy::Metafile::parse(bytes).map_err(|_| Error::InvalidParameter)?;
        }
        let slot = self.metafiles.vacancy()?;
        let handle = MetafileHandle(self.metafiles.next_id()?);
        self.metafiles.entries[slot] = Some(Entry {
            kind: Kind::Metafile(handle),
            storage,
            used,
        });
        Ok(handle)
    }

    pub fn metafile_bytes(&self, handle: MetafileHandle) -> Result<&[u8], Error> {
        Ok(self.metafiles.entry(Kind::Metafile(handle))?.bytes())
    }

    pub fn copy_metafile(
        &mut self,
        source: MetafileHandle,
        storage: &'a mut [u8],
    ) -> Result<MetafileHandle, Error> {
        let slot = self.metafiles.vacancy()?;
        let used = self.metafile_bytes(source)?.len();
        if used > storage.len() {
            return Err(Error::Capacity);
        }
        let handle = MetafileHandle(self.metafiles.next_id()?);
        storage[..used].copy_from_slice(self.metafile_bytes(source)?);
        self.metafiles.entries[slot] = Some(Entry {
            kind: Kind::Metafile(handle),
            storage,
            used,
        });
        Ok(handle)
    }

    pub fn delete_metafile(&mut self, handle: MetafileHandle) -> Result<&'a mut [u8], Error> {
        self.metafiles.release(Kind::Metafile(handle))
    }

    pub fn get_metafile_bits(
        &mut self,
        handle: MetafileHandle,
    ) -> Result<MetafileBitsHandle, Error> {
        let slot = self.metafiles.slot(Kind::Metafile(handle))?;
        let bits = MetafileBitsHandle(self.metafiles.next_id()?);
        self.metafiles.entries[slot].as_mut().unwrap().kind = Kind::Bits(bits);
        Ok(bits)
    }

    pub fn metafile_bits(&self, bits: MetafileBitsHandle) -> Result<&[u8], Error> {
        Ok(self.metafiles.entry(Kind::Bits(bits))?.bytes())
    }

    pub fn set_metafile_bits(
        &mut self,
        bits: MetafileBitsHandle,
    ) -> Result<MetafileHandle, Error> {
        let slot = self.metafiles.slot(Kind::Bits(bits))?;
        let handle = MetafileHandle(self.metafiles.next_id()?);
        self.metafiles.entries[slot].as_mut().unwrap().kind = Kind::Metafile(handle);
        Ok(handle)
    }

    pub fn delete_metafile_bits(
        &mut self,
        bits: MetafileBitsHandle,
    ) -> Result<&'a mut [u8], Error> {
        self.metafiles.release(Kind::Bits(bits))
    }

    /// Replay against an ordinary DC, retaining the source for later playback.
    pub fn play_metafile(
        &mut self,
        dc: DcHandle,
        handle: MetafileHandle,
    ) -> Result<(), Error> {
        self.play_metafile_with_scratch(dc, handle, &mut [])
    }

    /// Supply scratch space for overlapping self-transfers and flood fill.
    /// On failure, earlier records stay applied.
    pub fn play_metafile_with_scratch(
        &mut self,
        dc: DcHandle,
        handle: MetafileHandle,
        scratch: &mut [u32],
    ) -> Result<(), Error> {
        self.play_metafile_inner(dc, handle, scratch, None)
    }

    /// Validate and play metafile bytes from a borrowed buffer.
    pub fn play_metafile_bytes(
        &mut self, dc: DcHandle, bytes: &[u8], scratch: &mut [u32],
    ) -> Result<(), Error> {
        self.state(dc)?;
        self.metafiles.reject_recording(dc)?;
        if bytes.starts_with(HEADER) {
            validate(bytes)?;
        }
        self.play_metafile_stream(dc, bytes, scratch, &mut None)
    }

    /// Replay either format with the selected device control callback.
    /// A recorded escape supplies its input bytes and no output buffer.
    pub fn play_metafile_with_driver(
        &mut self,
        dc: DcHandle,
        handle: MetafileHandle,
        scratch: &mut [u32],
        driver: &mut EscapeDriver<'_>,
    ) -> Result<(), Error> {
        self.play_metafile_with_device(dc, handle, scratch, &mut |output, code, input| {
            driver(output.dc(), code, input, None).map(|_| ())
        })
    }

    /// Replay to a destination whose device control needs the current raster.
    pub fn play_metafile_with_device(
        &mut self,
        dc: DcHandle,
        handle: MetafileHandle,
        scratch: &mut [u32],
        driver: &mut MetafileDevice<'_>,
    ) -> Result<(), Error> {
        self.play_metafile_inner(dc, handle, scratch, Some(driver))
    }

    fn play_metafile_inner(
        &mut self,
        dc: DcHandle,
        handle: MetafileHandle,
        scratch: &mut [u32],
        mut driver: Option<&mut MetafileDevice<'_>>,
    ) -> Result<(), Error> {
        self.state(dc)?;
        self.metafiles.reject_recording(dc)?;
        let slot = self.metafiles.slot(Kind::Metafile(handle))?;
        // Keep the entry alive outside the table while replay borrows its payload.
        let entry = self.metafiles.entries[slot].take().unwrap();
        let result = self.play_metafile_stream(dc, entry.bytes(), scratch, &mut driver);
        self.metafiles.entries[slot] = Some(entry);
        result
    }

    fn play_metafile_stream(
        &mut self, dc: DcHandle, bytes: &[u8], scratch: &mut [u32], driver: &mut Option<&mut MetafileDevice<'_>>,
    ) -> Result<(), Error> {
        if bytes.starts_with(HEADER) {
            self.play_native_stream(dc, bytes, scratch, driver)
        } else {
            legacy::Metafile::parse(bytes)
                .map_err(|_| Error::InvalidParameter)
                .and_then(|metafile| {
                    self.play_legacy_stream(dc, metafile, scratch, driver)
                        .map_err(|error| match error {
                            LegacyPlaybackError::Drawing(error) => error,
                            LegacyPlaybackError::Malformed(_)
                            | LegacyPlaybackError::Unsupported(_) => Error::InvalidParameter,
                        })
                })
        }
    }

    fn play_native_stream(
        &mut self,
        dc: DcHandle,
        bytes: &[u8],
        scratch: &mut [u32],
        driver: &mut Option<&mut MetafileDevice<'_>>,
    ) -> Result<(), Error> {
        let mut offset = HEADER.len();
        let mut depth = 0;
        let mut objects = ReplayObjects::new(self, dc)?;
        let result = (|| loop {
            let (command, consumed) = decode(&bytes[offset..])?;
            let Some(command) = command else {
                return Ok(());
            };
            self.check_metafile_abort(dc)?;
            match command {
                Command::SelectPen(key, pen) => {
                    objects.select(self, dc, key, SelectionKind::Pen, |gdi| {
                        gdi.create_pen_indirect(pen).map(Object::Pen)
                    })?;
                }
                Command::SelectBrush(key, brush) => {
                    objects.select(self, dc, key, SelectionKind::Brush, |gdi| {
                        gdi.create_brush_indirect(brush).map(Object::Brush)
                    })?;
                }
                Command::SelectPattern(key, monochrome, pattern) => {
                    objects.select(self, dc, key, SelectionKind::Brush, |gdi| {
                        pattern.realize(gdi, monochrome).map(Object::Brush)
                    })?;
                }
                Command::SelectFont(key, font) => objects.select_font(self, dc, key, &font)?,
                Command::Region(region) => region.play(self, dc, &mut objects)?,
                Command::Transfer(transfer) => transfer.play(self, dc, scratch)?,
                _ => command.play(self, dc, scratch, driver)?,
            }
            command.update_depth(&mut depth)?;
            offset += consumed;
        })();
        let unwound = if depth > 0 {
            self.restore_dc(dc, -depth)
        } else {
            Ok(())
        };
        let released = objects.finish(self, dc);
        result.and(unwound).and(released)
    }

    pub(super) fn check_metafile_abort(&self, dc: DcHandle) -> Result<(), Error> {
        if self.query_abort(dc, 0)? {
            return Ok(());
        }
        Err(Error::Aborted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BrushHandle, DeviceMetrics, Hatch, PenHandle};

    #[test]
    fn playback_checks_abort_before_each_record() {
        use core::sync::atomic::{AtomicUsize, Ordering};
        static CALLS: AtomicUsize = AtomicUsize::new(0);

        let mut native = [0; 96];
        let mut oem = [
            1, 0, 5, 0, 0, 0, 16, 0, 0, 0, 6, 0, 0, 0, 6, 0, 0x1f, 4, 0xff, 0xff, 0xff, 0, 0,
            0, 0, 0, 6, 0, 0x1f, 4, 0xff, 0xff, 0xff, 0, 0, 0, 1, 0, 2, 0, 0, 0,
        ];
        let mut pixels = [0; 2];
        let mut gdi = Gdi::new();
        let recorder = gdi.create_metafile(&mut native).unwrap();
        for x in 0..2 {
            gdi.set_pixel(recorder, Point::new(x, 0), ColorRef::WHITE)
                .unwrap();
        }
        let native = gdi.close_metafile(recorder).unwrap();
        let used = oem.len();
        let oem = gdi.get_metafile(&mut oem, used).unwrap();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(2, 1, &mut pixels).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        gdi.escape(
            dc,
            crate::EscapeRequest::SetAbortProcedure(Some(|_, status| {
                status == 0 && CALLS.fetch_add(1, Ordering::Relaxed) == 0
            })),
        )
        .unwrap();

        for handle in [native, oem] {
            CALLS.store(0, Ordering::Relaxed);
            gdi.set_bitmap_pixels(bitmap, &[0, 0]).unwrap();
            let result =
                gdi.play_metafile_with_driver(dc, handle, &mut [], &mut |_, _, _, _| {
                    panic!("pixel records must not invoke device control")
                });
            assert_eq!(result, Err(Error::Aborted));
            assert_eq!(CALLS.load(Ordering::Relaxed), 2);
            assert_eq!(
                gdi.bitmap_pixels(bitmap).unwrap(),
                [ColorRef::WHITE.raw(), 0]
            );
            assert!(gdi.metafile_bytes(handle).is_ok());
        }
    }

    #[test]
    fn replays_native_and_oem_escapes_on_the_destination_driver() {
        const OEM: &[u8; 62] = include_bytes!("../../tests/fixtures/win101-oem-escape.met");
        let mut recorder_bytes = [0; 112];
        let mut oem = *OEM;
        // OEM can store a nonzero alignment byte after the odd-length input.
        oem[25] = 0xa5;
        let mut corrupt = *OEM;
        corrupt[56] = 1;
        let mut broken_native = [0; 112];
        let mut gdi = Gdi::new();
        let recorder = gdi.create_metafile(&mut recorder_bytes).unwrap();
        let dc = gdi.create_ic(crate::DeviceProfile::Hercules).unwrap();
        assert_ne!(recorder, dc);
        let mut output = [17];
        assert_eq!(
            gdi.escape_raw_with_driver(
                recorder,
                0x8100_0023,
                b"XYZ",
                Some(&mut output),
                &mut |_, _, _, _| panic!("recording called device control"),
            ),
            Ok(1)
        );
        assert_eq!(output, [17]);
        assert_eq!(
            gdi.escape(recorder, crate::EscapeRequest::GetColorTable(1)),
            Ok(crate::EscapeResult::Accepted)
        );
        assert_eq!(gdi.escape_raw(recorder, 1, &[], None), Ok(1));
        let native = gdi.close_metafile(recorder).unwrap();
        let bytes = gdi.metafile_bytes(native).unwrap();
        let length = bytes.len();
        broken_native[..length].copy_from_slice(bytes);
        broken_native[27] = 0x80;
        assert_eq!(
            gdi.get_metafile(&mut broken_native, length),
            Err(Error::InvalidParameter)
        );
        let oem = gdi.get_metafile(&mut oem, OEM.len()).unwrap();
        let malformed = gdi.get_metafile(&mut corrupt, OEM.len()).unwrap();
        assert_eq!(
            gdi.play_metafile_with_driver(dc, malformed, &mut [], &mut |_, _, _, _| panic!(
                "malformed file reached device control"
            )),
            Err(Error::InvalidParameter)
        );

        let oem_calls: &[(u32, &[u8])] = &[
            (0x8123, b"XYZ"),
            (4, &[1, 0, 0, 0, 0, 0]),
            (5, &[1, 0]),
            (1, &[]),
        ];
        let native_calls: &[(u32, &[u8])] =
            &[(0x8100_0023, b"XYZ"), (5, &[1, 0, 0, 0]), (1, &[])];
        for (file, expected) in [(native, native_calls), (oem, oem_calls)] {
            assert_eq!(
                gdi.play_metafile_with_driver(dc, file, &mut [], &mut |_, _, _, _| Err(
                    Error::Capacity
                )),
                Err(Error::Capacity)
            );
            let mut received = 0;
            gdi.play_metafile_with_driver(
                dc,
                file,
                &mut [],
                &mut |destination, code, bytes, output| {
                    assert_eq!(destination, dc);
                    assert!(output.is_none());
                    assert_eq!((code, bytes), expected[received]);
                    received += 1;
                    Ok(-1)
                },
            )
            .unwrap();
            assert_eq!(received, expected.len());
            gdi.play_metafile(dc, file).unwrap();
        }

        let result = gdi.escape_raw_with_driver(
            dc,
            0x8100_0023,
            b"XYZ",
            Some(&mut output),
            &mut |destination, code, bytes, output| {
                assert_eq!(destination, dc);
                assert_eq!((code, bytes), native_calls[0]);
                output.unwrap()[0] = 36;
                Ok(-17)
            },
        );
        assert_eq!((result, output), (Ok(-17), [36]));
    }

    #[test]
    fn replays_independent_pen_and_brush_definitions_with_saved_selections() {
        let mut recording = [0; 1600];
        let mut tile = [0x123456; 64];
        for row in tile.chunks_exact_mut(8) {
            row[0] = 0xabcdef;
        }
        let mut source = Gdi::new();
        let bitmap = source.create_bitmap(8, 8, &mut tile).unwrap();
        let pattern = source.create_pattern_brush(bitmap).unwrap();
        source.delete_bitmap(bitmap).unwrap();
        let hatch_color = ColorRef::rgb(17, 42, 135);
        let hatch = source
            .create_hatch_brush(Hatch::Vertical, hatch_color)
            .unwrap();
        let red = ColorRef::rgb(255, 0, 0);
        let green = ColorRef::rgb(0, 255, 0);
        let red_pen = source.create_pen(red).unwrap();
        let green_pen = source.create_pen(green).unwrap();
        let dc = source.create_metafile(&mut recording).unwrap();
        assert_eq!(
            source.select_object(dc, Object::Brush(pattern)),
            Ok(Some(Object::Brush(BrushHandle::WHITE)))
        );
        source
            .set_background_mode(dc, BackgroundMode::Transparent)
            .unwrap();
        source
            .pat_blt(dc, Rect::new(0, 0, 2, 1), Rop3::PATCOPY)
            .unwrap();
        source.set_brush_origin(dc, Point::new(1, 0)).unwrap();
        source.select_brush(dc, BrushHandle::WHITE).unwrap();
        source.select_brush(dc, pattern).unwrap();
        source
            .pat_blt(dc, Rect::new(0, 1, 2, 2), Rop3::PATCOPY)
            .unwrap();
        source.select_brush(dc, hatch).unwrap();
        source
            .pat_blt(dc, Rect::new(0, 2, 2, 3), Rop3::PATCOPY)
            .unwrap();
        source.select_pen(dc, red_pen).unwrap();
        source.save_dc(dc).unwrap();
        source.select_pen(dc, green_pen).unwrap();
        source.move_to(dc, Point::new(0, 3)).unwrap();
        source.line_to(dc, Point::new(2, 3)).unwrap();
        source.restore_dc(dc, -1).unwrap();
        source.move_to(dc, Point::new(0, 4)).unwrap();
        source.line_to(dc, Point::new(2, 4)).unwrap();
        let handle = source.close_metafile(dc).unwrap();
        let len = source.metafile_bytes(handle).unwrap().len();
        let serialized = source.delete_metafile(handle).unwrap();
        for object in [
            Object::Brush(pattern),
            Object::Brush(hatch),
            Object::Pen(red_pen),
            Object::Pen(green_pen),
        ] {
            source.delete_object(object).unwrap();
        }

        let mut target_pixels = [0u32; 2 * 6];
        let mut target = Gdi::new();
        let handle = target.get_metafile(serialized, len).unwrap();
        let dc = target.create_compatible_dc().unwrap();
        let bitmap = target.create_bitmap(2, 6, &mut target_pixels).unwrap();
        target.select_bitmap(dc, bitmap).unwrap();
        let caller_color = ColorRef::rgb(0, 42, 255);
        let caller_pen = target.create_pen(caller_color).unwrap();
        let caller_brush = target.create_solid_brush(caller_color).unwrap();
        target.select_pen(dc, caller_pen).unwrap();
        target.select_brush(dc, caller_brush).unwrap();
        let caller_save = target.save_dc(dc).unwrap();
        for _ in 0..24 {
            target.play_metafile(dc, handle).unwrap();
            // Keep the device's input brush origin fixed for independent replays.
            target.set_brush_origin(dc, Point::default()).unwrap();
        }
        target.move_to(dc, Point::new(0, 5)).unwrap();
        target.line_to(dc, Point::new(2, 5)).unwrap();
        assert_eq!(
            target.bitmap_pixels(bitmap).unwrap(),
            [
                0xabcdef,
                0x123456,
                0xabcdef,
                0x123456,
                0,
                hatch_color.raw(),
                green.raw(),
                green.raw(),
                red.raw(),
                red.raw(),
                caller_color.raw(),
                caller_color.raw()
            ]
        );
        assert_eq!(target.select_pen(dc, PenHandle::NULL), Ok(caller_pen));
        assert_eq!(target.select_brush(dc, BrushHandle::NULL), Ok(caller_brush));
        target.restore_dc(dc, caller_save).unwrap();
    }

    #[test]
    fn releases_temporary_objects_after_playback_runs_out_of_object_slots() {
        let mut storage = [0; 128];
        let mut gdi = Gdi::new();
        let record = gdi.create_metafile(&mut storage).unwrap();
        gdi.select_pen(record, PenHandle::WHITE).unwrap();
        gdi.save_dc(record).unwrap();
        gdi.select_pen(record, PenHandle::BLACK).unwrap();
        gdi.restore_dc(record, -1).unwrap();
        let handle = gdi.close_metafile(record).unwrap();
        let target = gdi.create_compatible_dc().unwrap();
        let pen = gdi.create_pen(ColorRef::BLACK).unwrap();
        for _ in 1..crate::context::MAX_OBJECTS - 1 {
            gdi.create_pen(ColorRef::BLACK).unwrap();
        }
        gdi.select_pen(target, pen).unwrap();
        let saved = gdi.save_dc(target).unwrap();
        assert_eq!(gdi.play_metafile(target, handle), Err(Error::Capacity));
        assert_eq!(gdi.select_pen(target, PenHandle::NULL), Ok(pen));
        gdi.restore_dc(target, saved).unwrap();
        gdi.create_pen(ColorRef::WHITE).unwrap();
        assert_eq!(gdi.create_pen(ColorRef::WHITE), Err(Error::Capacity));
    }

    #[test]
    fn replays_ordered_mapping_raster_state_and_shapes() {
        let mut recording = [0; 640];
        let mut direct_pixels = [0x334455; 24 * 12];
        let mut replay_pixels = direct_pixels;
        let mut gdi = Gdi::new();
        let record = gdi.create_metafile(&mut recording).unwrap();
        let target = gdi.create_compatible_dc().unwrap();
        let direct = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(24, 12, &mut replay_pixels).unwrap();
        let other = gdi.create_bitmap(24, 12, &mut direct_pixels).unwrap();
        gdi.select_bitmap(target, bitmap).unwrap();
        gdi.select_bitmap(direct, other).unwrap();

        for dc in [record, direct] {
            gdi.set_map_mode(dc, MapMode::Anisotropic).unwrap();
            gdi.set_window_extent(dc, Point::new(8, 12)).unwrap();
            gdi.set_viewport_extent(dc, Point::new(8, 6)).unwrap();
            gdi.scale_window_extent(dc, Point::new(2, 1), Point::new(1, 1))
                .unwrap();
            gdi.scale_viewport_extent(dc, Point::new(4, 2), Point::new(1, 1))
                .unwrap();
            gdi.set_window_origin(dc, Point::new(68_000, -90_000))
                .unwrap();
            gdi.offset_window_origin(dc, Point::new(1, 1)).unwrap();
            gdi.set_viewport_origin(dc, Point::new(2, 2)).unwrap();
            gdi.offset_viewport_origin(dc, Point::new(-1, -1)).unwrap();
            gdi.set_poly_fill_mode(dc, FillMode::Winding).unwrap();
            gdi.set_stretch_blt_mode(dc, StretchBltMode::ColorOnColor)
                .unwrap();
            gdi.set_rop2(dc, Rop2::XOR_PEN).unwrap();
            gdi.set_rel_abs(dc, RelAbs::Relative).unwrap();
            gdi.set_brush_origin(dc, Point::new(68_002, -90_003))
                .unwrap();
            gdi.move_to(dc, Point::new(68_001, -89_997)).unwrap();
            gdi.line_to(dc, Point::new(4, 3)).unwrap();

            let rect = Rect::new(68_001, -89_998, 68_007, -89_991);
            let start = Point::new(68_007, -89_995);
            let end = Point::new(68_004, -89_998);
            gdi.ellipse(dc, rect).unwrap();
            gdi.arc(dc, rect, start, end).unwrap();
            gdi.pie(dc, rect, start, end).unwrap();
            gdi.round_rect(dc, rect, Point::new(3, 3)).unwrap();
            gdi.pat_blt(
                dc,
                Rect::new(68_008, -89_998, 68_011, -89_994),
                Rop3::DSTINVERT,
            )
            .unwrap();
        }
        let metafile = gdi.close_metafile(record).unwrap();
        gdi.play_metafile(target, metafile).unwrap();
        assert!(gdi
            .bitmap_pixels(other)
            .unwrap()
            .iter()
            .any(|&p| p != 0x334455));
        assert_eq!(gdi.bitmap_pixels(bitmap), gdi.bitmap_pixels(other));
        assert_eq!(gdi.mapping(target), gdi.mapping(direct));
        assert_eq!(
            gdi.current_position(target),
            Ok(Point::new(68_005, -89_994))
        );
        assert_eq!(gdi.brush_origin(target), Ok(Point::new(68_002, -90_003)));
        assert_eq!(gdi.poly_fill_mode(target), Ok(FillMode::Winding));
        assert_eq!(
            gdi.stretch_blt_mode(target),
            Ok(StretchBltMode::ColorOnColor)
        );
    }

    #[test]
    fn replays_physical_mapping_with_target_metrics() {
        let mut recording = [0; 96];
        let mut pixels = [0; 20 * 20];
        let mut gdi = Gdi::new();
        let recorder = gdi.create_metafile(&mut recording).unwrap();
        gdi.set_map_mode(recorder, MapMode::LoMetric).unwrap();
        gdi.set_viewport_origin(recorder, Point::new(0, 10))
            .unwrap();
        gdi.set_pixel(recorder, Point::new(20, 10), ColorRef::WHITE)
            .unwrap();
        let metafile = gdi.close_metafile(recorder).unwrap();
        let metrics = DeviceMetrics::new(Point::new(20, 20), Point::new(4, 2)).unwrap();
        let target = gdi.create_compatible_dc_with_metrics(metrics).unwrap();
        let bitmap = gdi.create_bitmap(20, 20, &mut pixels).unwrap();
        gdi.select_bitmap(target, bitmap).unwrap();
        gdi.play_metafile(target, metafile).unwrap();
        let surface = gdi.bitmap_pixels(bitmap).unwrap();
        assert_eq!(surface[10], ColorRef::WHITE.raw());
        assert_eq!(surface.iter().filter(|&&pixel| pixel != 0).count(), 1);
    }

    #[test]
    fn rejects_text_with_out_of_bounds_lengths_or_invalid_padding() {
        let mut recording = [0; 64];
        let mut gdi = Gdi::new();
        let dc = gdi.create_metafile(&mut recording).unwrap();
        gdi.text_out(dc, Point::default(), b"A").unwrap();
        let handle = gdi.close_metafile(dc).unwrap();
        let len = gdi.metafile_bytes(handle).unwrap().len();
        let bytes = gdi.delete_metafile(handle).unwrap();
        let word_count = HEADER.len() + 4;
        let text_count = HEADER.len() + END.len() + 8;
        let padding = text_count + 5;
        bytes[padding] = 1;
        assert_eq!(validate(&bytes[..len]), Err(Error::InvalidParameter));
        bytes[padding] = 0;
        bytes[text_count..text_count + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(validate(&bytes[..len]), Err(Error::InvalidParameter));
        bytes[text_count..text_count + 4].copy_from_slice(&1u32.to_le_bytes());
        bytes[word_count..word_count + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(validate(&bytes[..len]), Err(Error::InvalidParameter));
    }

    #[test]
    fn records_ordinary_gdi_operations_and_replays_full_width_coordinates() {
        let mut recording = [0; 256];
        let mut pixels = [ColorRef::WHITE.raw(); 8];
        let mut gdi = Gdi::new();
        let recorder = gdi.create_metafile(&mut recording).unwrap();
        let (x, y) = (70_000, -80_000);
        let red = ColorRef::rgb(255, 0, 0);
        assert_eq!(
            gdi.move_to(recorder, Point::new(x, y + 1)),
            Ok(Point::default())
        );
        gdi.line_to(recorder, Point::new(x + 4, y + 1)).unwrap();
        let level = gdi.save_dc(recorder).unwrap();
        gdi.move_to(recorder, Point::default()).unwrap();
        gdi.restore_dc(recorder, level).unwrap();
        assert_eq!(gdi.current_position(recorder), Ok(Point::new(x + 4, y + 1)));
        gdi.rectangle(recorder, Rect::new(x, y, x + 2, y + 1))
            .unwrap();
        gdi.set_pixel(recorder, Point::new(x + 1, y + 1), red)
            .unwrap();
        gdi.set_background_mode(recorder, BackgroundMode::Transparent)
            .unwrap();
        let metafile = gdi.close_metafile(recorder).unwrap();
        assert_eq!(gdi.current_position(recorder), Err(Error::InvalidHandle));

        let target = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(4, 2, &mut pixels).unwrap();
        gdi.select_bitmap(target, bitmap).unwrap();
        gdi.set_window_origin(target, Point::new(x, y)).unwrap();
        let outer = gdi.save_dc(target).unwrap();
        gdi.play_metafile(target, metafile).unwrap();
        gdi.play_metafile(target, metafile).unwrap();
        assert_eq!(gdi.current_position(target), Ok(Point::new(x + 4, y + 1)));
        assert_eq!(gdi.background_mode(target), Ok(BackgroundMode::Transparent));
        assert_eq!(
            gdi.bitmap_pixels(bitmap).unwrap(),
            [
                0,
                0,
                ColorRef::WHITE.raw(),
                ColorRef::WHITE.raw(),
                0,
                red.raw(),
                0,
                0
            ]
        );
        gdi.restore_dc(target, outer).unwrap();
        assert_eq!(gdi.current_position(target), Ok(Point::default()));
        assert_eq!(gdi.background_mode(target), Ok(BackgroundMode::Opaque));
    }

    #[test]
    fn copies_imports_transfers_and_releases_storage() {
        let mut recording = [0; 64];
        let mut copied = [0; 64];
        let mut too_small = [0; 1];
        let mut gdi = Gdi::new();
        let recorder = gdi.create_metafile(&mut recording).unwrap();
        gdi.move_to(recorder, Point::new(i32::MAX, i32::MIN))
            .unwrap();
        let metafile = gdi.close_metafile(recorder).unwrap();
        assert_eq!(
            gdi.copy_metafile(metafile, &mut too_small),
            Err(Error::Capacity)
        );
        let copy = gdi.copy_metafile(metafile, &mut copied).unwrap();
        let used = gdi.metafile_bytes(metafile).unwrap().len();
        assert_eq!(gdi.metafile_bytes(copy), gdi.metafile_bytes(metafile));
        let raw_storage = gdi.delete_metafile(metafile).unwrap();
        assert_eq!(gdi.metafile_bytes(metafile), Err(Error::InvalidHandle));
        let imported = gdi.get_metafile(raw_storage, used).unwrap();
        let bits = gdi.get_metafile_bits(imported).unwrap();
        assert_eq!(gdi.metafile_bytes(imported), Err(Error::InvalidHandle));
        assert_eq!(gdi.metafile_bits(bits), gdi.metafile_bytes(copy));
        let restored = gdi.set_metafile_bits(bits).unwrap();
        assert_eq!(gdi.metafile_bits(bits), Err(Error::InvalidHandle));
        assert_eq!(gdi.metafile_bytes(restored), gdi.metafile_bytes(copy));
        assert_eq!(gdi.delete_metafile(restored).unwrap().len(), 64);
        let bits = gdi.get_metafile_bits(copy).unwrap();
        assert_eq!(gdi.delete_metafile_bits(bits).unwrap().len(), 64);
    }

    #[test]
    fn failed_recording_changes_keep_dc_and_stream_coherent() {
        let mut recording = [0; 32];
        let mut second = [0; 64];
        let mut gdi = Gdi::new();
        let recorder = gdi.create_metafile(&mut recording).unwrap();
        let point = Point::new(1, 2);
        assert_eq!(gdi.delete_dc(recorder), Err(Error::InvalidParameter));
        assert_eq!(gdi.get_pixel(recorder, point), Err(Error::InvalidParameter));
        gdi.move_to(recorder, point).unwrap();
        assert_eq!(
            gdi.select_pen(recorder, PenHandle::WHITE),
            Err(Error::Capacity)
        );
        assert_eq!(
            gdi.line_to(recorder, Point::new(3, 4)),
            Err(Error::Capacity)
        );
        assert_eq!(gdi.current_position(recorder), Ok(point));
        assert_eq!(
            gdi.set_map_mode(recorder, MapMode::Anisotropic),
            Err(Error::Capacity)
        );
        assert_eq!(gdi.map_mode(recorder), Ok(MapMode::Text));
        assert_eq!(gdi.set_window_extent(recorder, point), Err(Error::Capacity));
        assert_eq!(gdi.window_extent(recorder), Ok(Point::new(1, 1)));
        assert_eq!(gdi.text_out(recorder, point, b"text"), Err(Error::Capacity));
        assert_eq!(gdi.save_dc(recorder), Err(Error::Capacity));
        assert_eq!(gdi.restore_dc(recorder, -1), Err(Error::InvalidParameter));
        let metafile = gdi.close_metafile(recorder).unwrap();
        let target = gdi.create_compatible_dc().unwrap();
        gdi.play_metafile(target, metafile).unwrap();
        assert_eq!(gdi.current_position(target), Ok(point));

        let recorder = gdi.create_metafile(&mut second).unwrap();
        assert_eq!(gdi.save_dc(recorder), Ok(1));
        assert_eq!(gdi.close_metafile(recorder), Err(Error::InvalidParameter));
        gdi.restore_dc(recorder, -1).unwrap();
        assert_eq!(gdi.abort_metafile(recorder).unwrap().len(), 64);
        assert_eq!(gdi.abort_metafile(recorder), Err(Error::InvalidHandle));
    }

    #[test]
    fn rejects_malformed_streams_and_unwinds_only_playback_states() {
        let mut recording = [0; 96];
        let mut gdi = Gdi::new();
        let recorder = gdi.create_metafile(&mut recording).unwrap();
        gdi.save_dc(recorder).unwrap();
        gdi.set_viewport_origin(recorder, Point::new(i32::MAX, 0))
            .unwrap();
        gdi.set_pixel(recorder, Point::new(1, 0), ColorRef::WHITE)
            .unwrap();
        gdi.restore_dc(recorder, -1).unwrap();
        let metafile = gdi.close_metafile(recorder).unwrap();
        let serialized = gdi.metafile_bytes(metafile).unwrap();
        for end in 0..serialized.len() {
            assert_eq!(validate(&serialized[..end]), Err(Error::InvalidParameter));
        }
        let target = gdi.create_compatible_dc().unwrap();
        let outer = gdi.save_dc(target).unwrap();
        assert_eq!(gdi.play_metafile(target, metafile), Err(Error::Overflow));
        assert_eq!(gdi.viewport_origin(target), Ok(Point::default()));
        assert_eq!(gdi.save_dc(target), Ok(outer + 1));
        gdi.restore_dc(target, outer).unwrap();
    }
}
