//! Typed entry points for a display driver's bitmap operations.

use crate::context::{Brush, Target, CDMAGDA_HATCH_ROWS};
use crate::font::{FontMetrics, FontType, LogFont};
use crate::raster::clipped_bounds;
use crate::surface::RasterColors;
use crate::{
    BitmapHandle, BrushHandle, BrushStyle, BruteEntry, ColorRef, DcHandle, DriverColor,
    EnumObjectKind, Error, Gdi, LogBrush, LogPen, Mapping, Object, ObjectInfo, PenHandle, PenStyle,
    Point, Rect, RelAbs, Rop2, Rop3, ScanStyle,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DriverBitBlt {
    pub destination: Rect,
    pub source: Option<(DcHandle, Point)>,
    pub rop: Rop3,
}

/// For a write, the caller supplies the physical color and the binary mix.
/// A request without a write reads the existing physical color.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DriverPixelWrite {
    pub color: ColorRef,
    pub mix: Rop2,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DriverSpanInk {
    Pen,
    Brush,
    DevicePen(DriverPen),
    DeviceBrush(DriverBrush),
}

/// A realized physical pen has a style and color, with no logical width.
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DriverPen {
    pub style: PenStyle,
    pub color: ColorRef,
}

/// Eight MSB-first monochrome rows, including the device-space brush origin.
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DriverBrush {
    pub style: BrushStyle,
    pub rows: [u8; 8],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(C)]
pub struct DriverInterval {
    pub start: i32,
    pub end: i32,
}

pub enum DriverPrimitive<'a> {
    /// CDMAGDA Output style 4 (scanline) or 18 (polyline). A scanline starts
    /// with its row in the first point's y, followed by [left, right) pairs.
    Oem {
        style: u32,
        points: &'a [Point],
        scanline_ink: DriverSpanInk,
    },
    Scanline {
        y: i32,
        intervals: &'a [DriverInterval],
        ink: DriverSpanInk,
    },
    Polyline(&'a [Point]),
    Polygon {
        vertices: &'a [Point],
        scratch: &'a mut [Point],
    },
    Rectangle(Rect),
    Ellipse(Rect),
}

pub struct DriverOutput<'a> {
    pub primitive: DriverPrimitive<'a>,
    pub clip: Option<Rect>,
}

/// Measure corresponds to a negative OEM character count and carries the
/// justification error to the next call. Draw uses the current error without
/// updating it. The selected font supplies the physical strike and transform.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DriverString<'a> {
    Measure(&'a [u8]),
    Draw {
        origin: Point,
        text: &'a [u8],
        clip: Option<Rect>,
    },
}

#[repr(u32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DriverObjectKind {
    Pen = 1,
    Brush = 2,
    Font = 3,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RealizedDriverObject {
    Pen(PenHandle),
    Brush(BrushHandle),
    Font(crate::FontHandle),
}

impl RealizedDriverObject {
    pub const fn object(self) -> Object {
        match self {
            Self::Pen(handle) => Object::Pen(handle),
            Self::Brush(handle) => Object::Brush(handle),
            Self::Font(handle) => Object::Font(handle),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DriverRealization {
    Size(DriverObjectKind),
    Pen(LogPen),
    Brush(LogBrush),
    Font(LogFont),
    Delete(RealizedDriverObject),
    /// Size of the physical 32-bit representation, in bytes.
    DeviceSize(DriverObjectKind),
    DevicePen(LogPen),
    DeviceBrush {
        brush: LogBrush,
        origin: Point,
    },
    /// The physical representation lives entirely in the caller's storage.
    ReleaseDevice,
}

pub enum DriverRequest<'a> {
    BitBlt(DriverBitBlt),
    ColorInfo(ColorRef),
    EnumDeviceFonts {
        face: Option<&'a [u8]>,
        callback: &'a mut dyn FnMut(LogFont, FontMetrics, FontType) -> i32,
    },
    EnumObjects {
        kind: EnumObjectKind,
        callback: &'a mut dyn FnMut(ObjectInfo) -> i32,
    },
    Output(DriverOutput<'a>),
    Pixel {
        point: Point,
        write: Option<DriverPixelWrite>,
    },
    Realize(DriverRealization),
    StringBlt(DriverString<'a>),
    Scan {
        start: Point,
        color: ColorRef,
        style: ScanStyle,
    },
}

impl DriverRequest<'_> {
    /// Return the original driver's jump-table slot. OEM DMENUMDFONTS is a
    /// separate entry with no Brute slot.
    pub fn entry(&self) -> Option<BruteEntry> {
        Some(match self {
            Self::BitBlt(_) => BruteEntry::BitBlt,
            Self::ColorInfo(_) => BruteEntry::ColorInfo,
            Self::EnumDeviceFonts { .. } => return None,
            Self::EnumObjects { .. } => BruteEntry::EnumObjects,
            Self::Output(_) => BruteEntry::Output,
            Self::Pixel { .. } => BruteEntry::Pixel,
            Self::Realize(_) => BruteEntry::RealizeObject,
            Self::StringBlt(_) => BruteEntry::StringBlt,
            Self::Scan { .. } => BruteEntry::ScanLr,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DriverReply {
    Done,
    Color(DriverColor),
    Pixel(ColorRef),
    Enumeration(i32),
    ObjectSize(u32),
    Realized(RealizedDriverObject),
    DevicePen(DriverPen),
    DeviceBrush(DriverBrush),
    TextExtent(Point),
    Scan(Option<i32>),
}

/// The dispatch port for native drivers. A request owns no storage, and the
/// driver may use borrowed input, scratch, and callbacks only during the call.
pub trait RasterDriver {
    fn dispatch(&mut self, request: DriverRequest<'_>) -> Result<DriverReply, Error>;
}

pub fn brute(
    driver: &mut dyn RasterDriver,
    request: DriverRequest<'_>,
) -> Result<DriverReply, Error> {
    driver.dispatch(request)
}

/// Use a selected-bitmap GDI context as the native driver destination.
/// As in the OEM bitmap calls, coordinates are device pixels. The DC must
/// have an identity drawing mapping, including a zero surface origin.
/// The context supplies the selected tools, draw modes and standing clip.
pub struct GdiRasterDriver<'gdi, 'storage> {
    gdi: &'gdi mut Gdi<'storage>,
    destination: DcHandle,
}

impl<'gdi, 'storage> GdiRasterDriver<'gdi, 'storage> {
    pub fn new(gdi: &'gdi mut Gdi<'storage>, destination: DcHandle) -> Result<Self, Error> {
        require_bitmap(gdi, destination)?;
        Ok(Self { gdi, destination })
    }

    pub fn dm_bit_blt(&mut self, call: DriverBitBlt) -> Result<(), Error> {
        if call.rop.uses_source() {
            let (source, origin) = call.source.ok_or(Error::InvalidParameter)?;
            require_bitmap(self.gdi, source)?;
            self.gdi
                .bit_blt(self.destination, call.destination, source, origin, call.rop)
        } else {
            self.gdi
                .pat_blt(self.destination, call.destination, call.rop)
        }
    }

    /// The OEM DMENUMDFONTS entry returns success with no device fonts.
    /// Fonts in the GDI catalog are enumerated through EnumFonts.
    pub fn dm_enum_dfonts(
        &self,
        _face: Option<&[u8]>,
        _callback: &mut dyn FnMut(LogFont, FontMetrics, FontType) -> i32,
    ) -> i32 {
        1
    }

    pub fn dm_enum_obj(
        &self,
        kind: EnumObjectKind,
        callback: &mut dyn FnMut(ObjectInfo) -> i32,
    ) -> Result<i32, Error> {
        self.gdi.enum_objects(self.destination, kind, callback)
    }

    pub fn dm_output(&mut self, call: DriverOutput<'_>) -> Result<(), Error> {
        self.with_clip(call.clip, |gdi, dc| match call.primitive {
            DriverPrimitive::Oem {
                style: 4,
                points,
                scanline_ink,
            } => {
                let (header, spans) = points.split_first().ok_or(Error::InvalidParameter)?;
                let intervals = spans.iter().map(|span| DriverInterval {
                    start: span.x,
                    end: span.y,
                });
                draw_scanline(gdi, dc, header.y, intervals, scanline_ink)
            }
            DriverPrimitive::Oem {
                style: 18,
                points,
                scanline_ink,
            } => {
                let physical = match scanline_ink {
                    DriverSpanInk::DevicePen(pen) => Some(LogPen {
                        style: pen.style,
                        ..LogPen::solid(pen.color)
                    }),
                    DriverSpanInk::DeviceBrush(_) => return Err(Error::InvalidParameter),
                    _ => None,
                };
                gdi.draw_device_polyline(dc, points, physical)
            }
            DriverPrimitive::Oem { .. } => Err(Error::InvalidParameter),
            DriverPrimitive::Scanline { y, intervals, ink } => {
                draw_scanline(gdi, dc, y, intervals.iter().copied(), ink)
            }
            DriverPrimitive::Polyline(points) => {
                let previous = gdi.set_rel_abs(dc, RelAbs::Absolute)?;
                let result = gdi.polyline(dc, points);
                gdi.set_rel_abs(dc, previous)?;
                result
            }
            DriverPrimitive::Polygon { vertices, scratch } => gdi.polygon(dc, vertices, scratch),
            DriverPrimitive::Rectangle(rect) => gdi.rectangle(dc, rect),
            DriverPrimitive::Ellipse(rect) => gdi.ellipse(dc, rect),
        })
    }

    /// Read or modify a physical bitmap cell, independent of the drawing clip.
    pub fn dm_pixel(
        &mut self,
        point: Point,
        write: Option<DriverPixelWrite>,
    ) -> Result<Option<ColorRef>, Error> {
        let profile = self.gdi.dc_raster_profile(self.destination)?;
        let target = self.gdi.target(self.destination)?;
        let index = self
            .gdi
            .size(target)
            .index(point)
            .ok_or(Error::InvalidParameter)?;
        let old = profile.nearest_color(ColorRef::from_raw(self.gdi.pixels(target).read(index)));
        if let Some(write) = write {
            let color = profile.nearest_color(write.color);
            self.gdi
                .pixels_mut(target)
                .write(index, write.mix.apply(color, old).raw());
            Ok(None)
        } else {
            Ok(Some(old))
        }
    }

    pub fn dm_realize_object(&mut self, request: DriverRealization) -> Result<DriverReply, Error> {
        match request {
            DriverRealization::DeviceSize(kind) => Ok(DriverReply::ObjectSize(match kind {
                DriverObjectKind::Pen => core::mem::size_of::<DriverPen>() as u32,
                DriverObjectKind::Brush => core::mem::size_of::<DriverBrush>() as u32,
                DriverObjectKind::Font => 0,
            })),
            DriverRealization::DevicePen(pen) => {
                let style = if pen.style != PenStyle::Null && pen.width.x.unsigned_abs() >= 2 {
                    PenStyle::Solid
                } else {
                    pen.style
                };
                let color = self.gdi.get_nearest_color(self.destination, pen.color)?;
                Ok(DriverReply::DevicePen(DriverPen { style, color }))
            }
            DriverRealization::DeviceBrush { brush, origin } => self
                .realize_device_brush(brush, origin)
                .map(DriverReply::DeviceBrush),
            DriverRealization::ReleaseDevice => Ok(DriverReply::Done),
            // Native PPEN and PBRUSH objects are represented by typed handles.
            DriverRealization::Size(DriverObjectKind::Pen) => Ok(DriverReply::ObjectSize(
                core::mem::size_of::<PenHandle>() as u32,
            )),
            DriverRealization::Size(DriverObjectKind::Brush) => Ok(DriverReply::ObjectSize(
                core::mem::size_of::<BrushHandle>() as u32,
            )),
            DriverRealization::Size(DriverObjectKind::Font) => Ok(DriverReply::ObjectSize(0)),
            DriverRealization::Pen(mut pen) => {
                pen.color = self.gdi.get_nearest_color(self.destination, pen.color)?;
                let handle = self.gdi.create_pen_indirect(pen)?;
                Ok(DriverReply::Realized(RealizedDriverObject::Pen(handle)))
            }
            DriverRealization::Brush(mut brush) => {
                if matches!(
                    brush.style,
                    crate::BrushStyle::Solid | crate::BrushStyle::Hatched
                ) {
                    brush.color = self.gdi.get_nearest_color(self.destination, brush.color)?;
                }
                let handle = self.gdi.create_brush_indirect(brush)?;
                Ok(DriverReply::Realized(RealizedDriverObject::Brush(handle)))
            }
            DriverRealization::Font(_)
            | DriverRealization::Delete(RealizedDriverObject::Font(_)) => {
                // CDMAGDA has no device-font realization.
                Err(Error::InvalidParameter)
            }
            DriverRealization::Delete(object) => {
                self.gdi.delete_object(object.object())?;
                Ok(DriverReply::Done)
            }
        }
    }

    fn realize_device_brush(&self, brush: LogBrush, origin: Point) -> Result<DriverBrush, Error> {
        if self.gdi.dc_raster_profile(self.destination)? != RasterColors::Monochrome {
            return Err(Error::InvalidParameter);
        }
        let foreground = self.gdi.get_nearest_color(self.destination, brush.color)?;
        let background = self.gdi.get_nearest_color(
            self.destination,
            self.gdi.background_color(self.destination)?,
        )?;
        let (style, mut rows) = match brush.style {
            BrushStyle::Hollow => (BrushStyle::Hollow, [0; 8]),
            BrushStyle::Pattern => {
                let bitmap = BitmapHandle::from_raw(brush.hatch);
                let Brush::Pattern {
                    pixels,
                    monochrome: true,
                    ..
                } = self.gdi.realize_pattern(bitmap)?
                else {
                    return Err(Error::InvalidParameter);
                };
                let rows = core::array::from_fn(|y| {
                    pixels[y * 8..y * 8 + 8].iter().fold(0, |row, &pixel| {
                        row << 1 | u8::from(crate::objects::monochrome_pixel(pixel))
                    })
                });
                (BrushStyle::Pattern, rows)
            }
            BrushStyle::Hatched if foreground != background && brush.hatch < 6 => {
                let mask = if foreground == ColorRef::WHITE {
                    u8::MAX
                } else {
                    0
                };
                (
                    BrushStyle::Hatched,
                    CDMAGDA_HATCH_ROWS[brush.hatch as usize].map(|row| row ^ mask),
                )
            }
            BrushStyle::Solid | BrushStyle::Hatched => {
                (BrushStyle::Solid, dither_brush(brush.color))
            }
        };
        rows = rows.map(|row| row.rotate_right((origin.x & 7) as u32));
        rows.rotate_right((origin.y & 7) as usize);
        Ok(DriverBrush { style, rows })
    }

    pub fn dm_str_blt(&mut self, request: DriverString<'_>) -> Result<Option<Point>, Error> {
        match request {
            DriverString::Measure([]) | DriverString::Draw { text: [], .. } => Ok(None),
            DriverString::Measure(text) => self
                .gdi
                .continuing_text_extent(self.destination, text)
                .map(Some),
            DriverString::Draw { origin, text, clip } => {
                self.with_clip(clip, |gdi, dc| gdi.draw_driver_text(dc, origin, text))?;
                Ok(None)
            }
        }
    }

    fn with_clip<T>(
        &mut self,
        clip: Option<Rect>,
        draw: impl FnOnce(&mut Gdi<'storage>, DcHandle) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let dc = self.destination;
        let Some(clip) = clip else {
            return draw(self.gdi, dc);
        };
        let previous = self.gdi.state(dc)?.clip;
        self.gdi.intersect_clip_rect(dc, clip)?;
        let result = draw(self.gdi, dc);
        self.gdi.state_mut(dc)?.clip = previous;
        result
    }
}

impl RasterDriver for GdiRasterDriver<'_, '_> {
    fn dispatch(&mut self, request: DriverRequest<'_>) -> Result<DriverReply, Error> {
        Ok(match request {
            DriverRequest::BitBlt(call) => {
                self.dm_bit_blt(call)?;
                DriverReply::Done
            }
            DriverRequest::ColorInfo(color) => {
                DriverReply::Color(self.gdi.dm_color_info(self.destination, color)?)
            }
            DriverRequest::EnumDeviceFonts { face, callback } => {
                DriverReply::Enumeration(self.dm_enum_dfonts(face, callback))
            }
            DriverRequest::EnumObjects { kind, callback } => {
                DriverReply::Enumeration(self.dm_enum_obj(kind, callback)?)
            }
            DriverRequest::Output(call) => {
                self.dm_output(call)?;
                DriverReply::Done
            }
            DriverRequest::Pixel { point, write } => match self.dm_pixel(point, write)? {
                Some(color) => DriverReply::Pixel(color),
                None => DriverReply::Done,
            },
            DriverRequest::Realize(call) => self.dm_realize_object(call)?,
            DriverRequest::StringBlt(call) => match self.dm_str_blt(call)? {
                Some(extent) => DriverReply::TextExtent(extent),
                None => DriverReply::Done,
            },
            DriverRequest::Scan {
                start,
                color,
                style,
            } => DriverReply::Scan(self.gdi.scan_lr(self.destination, start, color, style)?),
        })
    }
}

fn require_bitmap(gdi: &Gdi<'_>, dc: DcHandle) -> Result<(), Error> {
    if !matches!(gdi.target(dc)?, Target::Bitmap(_)) || gdi.drawing_mapping(dc)? != Mapping::TEXT {
        Err(Error::InvalidParameter)
    } else {
        Ok(())
    }
}

pub(crate) fn dither_brush(color: ColorRef) -> [u8; 8] {
    let [r, g, b, _] = color.raw().to_le_bytes();
    let intensity = (u32::from(r) + u32::from(g) + u32::from(b)) / 3;
    let dots = (intensity + 1) / 4;
    // CDMAGDA 1:18C8 uses special ordered patterns at 25% and 75%.
    match dots {
        16 => return [0x88, 0x22, 0x88, 0x22, 0x88, 0x22, 0x88, 0x22],
        48 => return [0xdd, 0x77, 0xdd, 0x77, 0xdd, 0x77, 0xdd, 0x77],
        _ => {}
    }
    let mut rows = [0; 8];
    for mut dot in 0..dots {
        let (mut x, mut y) = (0, 0);
        for _ in 0..3 {
            let quadrant = (dot & 3) as usize;
            x = 2 * x + [0, 1, 1, 0][quadrant];
            y = 2 * y + [0, 1, 0, 1][quadrant];
            dot >>= 2;
        }
        rows[y] |= 0x80 >> x;
    }
    rows
}

fn draw_scanline(
    gdi: &mut Gdi<'_>,
    dc: DcHandle,
    y: i32,
    intervals: impl Iterator<Item = DriverInterval> + Clone,
    ink: DriverSpanInk,
) -> Result<(), Error> {
    if intervals
        .clone()
        .any(|interval| interval.start > interval.end)
    {
        return Err(Error::InvalidParameter);
    }
    let target = gdi.target(dc)?;
    let size = gdi.size(target);
    let state = gdi.drawing_state(dc)?;
    let clip = clipped_bounds(size, &state);
    if y < clip.top || y >= clip.bottom {
        return Ok(());
    }
    let pen = gdi.pen(state.pen)?;
    let brush = gdi.brush(state.brush)?;
    let mut pixels = gdi.pixels_mut(target);
    for interval in intervals {
        for x in interval.start.max(clip.left)..interval.end.min(clip.right) {
            let point = Point::new(x, y);
            if !state.visible(point) {
                continue;
            }
            let color = match ink {
                DriverSpanInk::Pen => pen,
                DriverSpanInk::Brush => brush.pixel(point, &state),
                DriverSpanInk::DevicePen(pen) => (pen.style != PenStyle::Null).then_some(pen.color),
                DriverSpanInk::DeviceBrush(brush) => {
                    (brush.style != BrushStyle::Hollow).then(|| {
                        if brush.rows[(y & 7) as usize] & (0x80 >> (x & 7)) != 0 {
                            ColorRef::WHITE
                        } else {
                            ColorRef::BLACK
                        }
                    })
                }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::RasterFont;

    #[test]
    fn brute_routes_to_the_selected_backend() {
        struct AlternateRaster([ColorRef; 2]);
        impl RasterDriver for AlternateRaster {
            fn dispatch(&mut self, request: DriverRequest<'_>) -> Result<DriverReply, Error> {
                let DriverRequest::Pixel { point, write } = request else {
                    return Err(Error::InvalidParameter);
                };
                if point.y != 0 {
                    return Err(Error::InvalidParameter);
                }
                let index = usize::try_from(point.x).map_err(|_| Error::InvalidParameter)?;
                let pixel = self.0.get_mut(index).ok_or(Error::InvalidParameter)?;
                if let Some(write) = write {
                    *pixel = write.mix.apply(write.color, *pixel);
                    Ok(DriverReply::Done)
                } else {
                    Ok(DriverReply::Pixel(*pixel))
                }
            }
        }
        let mut alternate = AlternateRaster([ColorRef::BLACK; 2]);
        let call = DriverRequest::Pixel {
            point: Point::new(1, 0),
            write: Some(DriverPixelWrite {
                color: ColorRef::rgb(1, 2, 3),
                mix: Rop2::COPY_PEN,
            }),
        };
        assert_eq!(call.entry(), Some(BruteEntry::Pixel));
        assert_eq!(brute(&mut alternate, call), Ok(DriverReply::Done));
        assert_eq!(alternate.0, [ColorRef::BLACK, ColorRef::rgb(1, 2, 3)]);
    }

    #[test]
    fn driver_bitmap_blits_and_pixel_mix_have_physical_side_effects() {
        let mut source = [5, 7, 9];
        let mut destination = [0; 6];
        let mut gdi = Gdi::new();
        let source_bitmap = gdi.create_bitmap(3, 1, &mut source).unwrap();
        let destination_bitmap = gdi.create_bitmap(6, 1, &mut destination).unwrap();
        let source_dc = gdi.create_compatible_dc().unwrap();
        let dc = gdi.create_compatible_dc().unwrap();
        gdi.select_bitmap(source_dc, source_bitmap).unwrap();
        gdi.select_bitmap(dc, destination_bitmap).unwrap();
        {
            let mut driver = GdiRasterDriver::new(&mut gdi, dc).unwrap();
            let blit = DriverRequest::BitBlt(DriverBitBlt {
                destination: Rect::new(1, 0, 4, 1),
                source: Some((source_dc, Point::new(0, 0))),
                rop: Rop3::SRCCOPY,
            });
            assert_eq!(brute(&mut driver, blit), Ok(DriverReply::Done));
        }
        gdi.intersect_clip_rect(dc, Rect::new(4, 0, 6, 1)).unwrap();
        {
            let mut driver = GdiRasterDriver::new(&mut gdi, dc).unwrap();
            let write = DriverRequest::Pixel {
                point: Point::new(2, 0),
                write: Some(DriverPixelWrite {
                    color: ColorRef::rgb(3, 0, 0),
                    mix: Rop2::XOR_PEN,
                }),
            };
            assert_eq!(brute(&mut driver, write), Ok(DriverReply::Done));
            let read = DriverRequest::Pixel {
                point: Point::new(2, 0),
                write: None,
            };
            assert_eq!(
                brute(&mut driver, read),
                Ok(DriverReply::Pixel(ColorRef::rgb(4, 0, 0)))
            );
            let scan = DriverRequest::Scan {
                start: Point::new(0, 0),
                color: ColorRef::rgb(4, 0, 0),
                style: ScanStyle::RightMatch,
            };
            assert_eq!(brute(&mut driver, scan), Ok(DriverReply::Scan(Some(2))));
        }
        assert_eq!(
            gdi.bitmap_pixels(destination_bitmap),
            Ok([0, 5, 4, 9, 0, 0].as_slice())
        );
        gdi.set_viewport_origin(dc, Point::new(10, 0)).unwrap();
        assert!(matches!(
            GdiRasterDriver::new(&mut gdi, dc),
            Err(Error::InvalidParameter)
        ));
        assert_eq!(
            gdi.mapping(dc).unwrap().viewport_origin(),
            Point::new(10, 0)
        );
    }

    #[test]
    fn output_scanlines_respect_draw_mode_and_restore_temporary_clip() {
        let mut storage = [0; 12];
        let mut gdi = Gdi::new();
        let bitmap = gdi.create_bitmap(6, 2, &mut storage).unwrap();
        let dc = gdi.create_compatible_dc().unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        let pen = gdi.create_pen(ColorRef::rgb(3, 0, 0)).unwrap();
        gdi.select_pen(dc, pen).unwrap();
        gdi.set_rop2(dc, Rop2::XOR_PEN).unwrap();
        gdi.set_rel_abs(dc, RelAbs::Relative).unwrap();
        let preexisting_clip = gdi.clip_box(dc).unwrap();
        {
            let mut driver = GdiRasterDriver::new(&mut gdi, dc).unwrap();
            let intervals = [
                DriverInterval { start: 0, end: 4 },
                DriverInterval { start: 2, end: 5 },
            ];
            let call = DriverOutput {
                primitive: DriverPrimitive::Scanline {
                    y: 0,
                    intervals: &intervals,
                    ink: DriverSpanInk::Pen,
                },
                clip: Some(Rect::new(1, 0, 5, 1)),
            };
            assert_eq!(
                brute(&mut driver, DriverRequest::Output(call)),
                Ok(DriverReply::Done)
            );

            let invalid = [DriverInterval { start: 4, end: 2 }];
            assert_eq!(
                driver.dm_output(DriverOutput {
                    primitive: DriverPrimitive::Scanline {
                        y: 0,
                        intervals: &invalid,
                        ink: DriverSpanInk::Pen
                    },
                    clip: Some(Rect::new(1, 0, 5, 1)),
                }),
                Err(Error::InvalidParameter)
            );
            driver
                .dm_output(DriverOutput {
                    primitive: DriverPrimitive::Polyline(&[Point::new(2, 1), Point::new(5, 1)]),
                    clip: None,
                })
                .unwrap();
        }
        assert_eq!(gdi.rel_abs(dc), Ok(RelAbs::Relative));
        assert_eq!(gdi.clip_box(dc), Ok(preexisting_clip));
        assert_eq!(
            gdi.bitmap_pixels(bitmap),
            Ok([0, 3, 0, 0, 3, 0, 0, 0, 3, 3, 3, 0].as_slice())
        );
    }

    #[test]
    fn oem_output_decodes_scanlines_and_absolute_polylines() {
        let mut bits = [0; 8];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_packed_bitmap(16, 4, 1, 1, &mut bits).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        gdi.select_pen(dc, PenHandle::WHITE).unwrap();
        gdi.select_brush(dc, BrushHandle::NULL).unwrap();
        gdi.set_rel_abs(dc, RelAbs::Relative).unwrap();
        gdi.move_to(dc, Point::new(70_000, 80_000)).unwrap();

        let mut driver = GdiRasterDriver::new(&mut gdi, dc).unwrap();
        let mut call = |style, points, scanline_ink| {
            brute(
                &mut driver,
                DriverRequest::Output(DriverOutput {
                    primitive: DriverPrimitive::Oem {
                        style,
                        points,
                        scanline_ink,
                    },
                    clip: None,
                }),
            )
        };
        let spans = [Point::new(0, 0), Point::new(1, 4), Point::new(6, 9)];
        let path = [Point::new(2, 1), Point::new(6, 1), Point::new(6, 3)];
        let blank_row = [Point::new(0, 3), Point::new(0, 3)];
        let single = [Point::new(15, 3)];
        assert_eq!(call(4, &spans, DriverSpanInk::Pen), Ok(DriverReply::Done));
        assert_eq!(call(18, &path, DriverSpanInk::Pen), Ok(DriverReply::Done));
        assert_eq!(
            call(6, &path, DriverSpanInk::Pen),
            Err(Error::InvalidParameter)
        );
        assert_eq!(
            call(22, &spans, DriverSpanInk::Pen),
            Err(Error::InvalidParameter)
        );
        assert_eq!(
            call(4, &blank_row, DriverSpanInk::Brush),
            Ok(DriverReply::Done)
        );
        assert_eq!(call(18, &single, DriverSpanInk::Pen), Ok(DriverReply::Done));
        assert_eq!(gdi.rel_abs(dc), Ok(RelAbs::Relative));
        assert_eq!(gdi.current_position(dc), Ok(Point::new(70_000, 80_000)));
        gdi.select_default_bitmap(dc).unwrap();
        assert_eq!(
            gdi.delete_packed_bitmap(bitmap).unwrap(),
            &[0x73, 0x80, 0x3e, 0, 2, 0, 0, 0]
        );
    }

    #[test]
    fn string_blt_carries_justification_only_when_measuring() {
        let fnt = include_bytes!("../tests/fixtures/probe.fnt");
        let font = RasterFont::parse(fnt).unwrap();
        let mut pixels = [0; 12];
        let mut gdi = Gdi::new();
        let bitmap = gdi.create_packed_bitmap(16, 6, 1, 1, &mut pixels).unwrap();
        let dc = gdi.create_compatible_dc().unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        let font = gdi.create_raster_font(font).unwrap();
        gdi.select_font(dc, font).unwrap();
        gdi.set_text_color(dc, ColorRef::WHITE).unwrap();
        gdi.set_background_mode(dc, crate::BackgroundMode::Transparent)
            .unwrap();
        gdi.set_text_justification(dc, 2, 3).unwrap();
        gdi.set_text_character_extra(dc, 4).unwrap();

        let mut driver = GdiRasterDriver::new(&mut gdi, dc).unwrap();
        assert_eq!(
            driver.dm_str_blt(DriverString::Measure(b"A")),
            Ok(Some(Point::new(13, 6)))
        );
        assert_eq!(
            driver.dm_str_blt(DriverString::Draw {
                origin: Point::default(),
                text: b"A",
                clip: Some(Rect::new(0, 0, 16, 6)),
            }),
            Ok(None)
        );
        assert_eq!(
            driver.dm_str_blt(DriverString::Measure(b"A")),
            Ok(Some(Point::new(12, 6)))
        );
        assert_eq!(driver.dm_str_blt(DriverString::Measure(b"")), Ok(None));
        assert_eq!(
            driver.dm_str_blt(DriverString::Measure(b"A")),
            Ok(Some(Point::new(13, 6)))
        );

        let mut bits = [0xff; 12];
        assert_eq!(gdi.get_bitmap_bits(bitmap, &mut bits), Ok(12));
        assert_eq!(bits, [0; 12]);
        gdi.set_text_justification(dc, 0, 0).unwrap();
        gdi.set_text_character_extra(dc, 0).unwrap();
        let mut driver = GdiRasterDriver::new(&mut gdi, dc).unwrap();
        assert_eq!(
            driver.dm_str_blt(DriverString::Draw {
                origin: Point::new(2, 0),
                text: b"A",
                clip: Some(Rect::new(2, 0, 3, 1)),
            }),
            Ok(None)
        );
        gdi.get_bitmap_bits(bitmap, &mut bits).unwrap();
        assert_eq!(bits, [0x20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn realized_device_objects_reproduce_hercules_pen_styles_and_brush_rows() {
        let mut pattern_bits = [0x80, 0, 0x40, 0, 0x20, 0, 0x10, 0, 8, 0, 4, 0, 2, 0, 1, 0];
        let mut target_bits = [0xff; 16];
        let mut gdi = Gdi::new();
        let pattern = gdi
            .create_packed_bitmap(8, 8, 1, 1, &mut pattern_bits)
            .unwrap();
        let bitmap = gdi
            .create_packed_bitmap(8, 8, 1, 1, &mut target_bits)
            .unwrap();
        let dc = gdi.create_compatible_dc().unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        gdi.set_background_color(dc, ColorRef::BLACK).unwrap();
        gdi.set_background_mode(dc, crate::BackgroundMode::Transparent)
            .unwrap();
        let mut driver = GdiRasterDriver::new(&mut gdi, dc).unwrap();
        for (kind, size) in [
            (DriverObjectKind::Pen, 8),
            (DriverObjectKind::Brush, 12),
            (DriverObjectKind::Font, 0),
        ] {
            assert_eq!(
                brute(
                    &mut driver,
                    DriverRequest::Realize(DriverRealization::DeviceSize(kind))
                ),
                Ok(DriverReply::ObjectSize(size))
            );
        }
        for (width, expected) in [(3, PenStyle::Solid), (1, PenStyle::Dash)] {
            let pen = LogPen {
                style: PenStyle::Dash,
                width: Point::new(width, 0),
                color: ColorRef::rgb(255, 0, 127),
            };
            assert_eq!(
                brute(
                    &mut driver,
                    DriverRequest::Realize(DriverRealization::DevicePen(pen))
                ),
                Ok(DriverReply::DevicePen(DriverPen {
                    style: expected,
                    color: ColorRef::WHITE
                }))
            );
        }
        for (shade, even, odd) in [(63, 0x88, 0x22), (127, 0xaa, 0x55), (191, 0xdd, 0x77)] {
            assert_eq!(
                driver.dm_realize_object(DriverRealization::DeviceBrush {
                    brush: LogBrush::solid(ColorRef::rgb(shade, shade, shade)),
                    origin: Point::default()
                }),
                Ok(DriverReply::DeviceBrush(DriverBrush {
                    style: BrushStyle::Solid,
                    rows: [even, odd, even, odd, even, odd, even, odd]
                }))
            );
        }
        for (y, logical, rows) in [
            (
                0,
                LogBrush::pattern(pattern),
                [1, 0x80, 0x40, 0x20, 0x10, 8, 4, 2],
            ),
            (
                1,
                LogBrush::hatched(crate::Hatch::Vertical, ColorRef::WHITE),
                [2; 8],
            ),
        ] {
            let brush = DriverRealization::DeviceBrush {
                brush: logical,
                origin: Point::new(2, 3),
            };
            let DriverReply::DeviceBrush(physical) =
                brute(&mut driver, DriverRequest::Realize(brush)).unwrap()
            else {
                panic!("physical brush expected");
            };
            assert_eq!((physical.style, physical.rows), (logical.style, rows));
            assert_eq!(
                brute(
                    &mut driver,
                    DriverRequest::Output(DriverOutput {
                        primitive: DriverPrimitive::Oem {
                            style: 4,
                            points: &[Point::new(0, y), Point::new(0, 8)],
                            scanline_ink: DriverSpanInk::DeviceBrush(physical),
                        },
                        clip: None,
                    })
                ),
                Ok(DriverReply::Done)
            );
        }
        assert_eq!(
            driver.dm_realize_object(DriverRealization::ReleaseDevice),
            Ok(DriverReply::Done)
        );
        gdi.select_default_bitmap(dc).unwrap();
        let bits = gdi.delete_packed_bitmap(bitmap).unwrap();
        assert_eq!(&bits[..4], &[1, 0xff, 2, 0xff]);
        assert_eq!(&bits[4..], &[0xff; 12]);
    }

    #[test]
    fn realization_enumeration_and_string_blit_route_to_native_objects() {
        let mut fnt = [0u8; 133];
        let file_size = fnt.len() as u32;
        fnt[2..6].copy_from_slice(&file_size.to_le_bytes());
        fnt[105..109].copy_from_slice(&128u32.to_le_bytes());
        fnt[113..117].copy_from_slice(&124u32.to_le_bytes());
        for (offset, value) in [(0, 0x0100u16), (74, 2), (86, 1), (88, 2), (99, 2)] {
            fnt[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
        }
        fnt[95] = b'A';
        fnt[96] = b'A';
        fnt[124..128].copy_from_slice(&[0x80, 0, 0x80, 0]);
        fnt[128..133].copy_from_slice(b"Test\0");
        let font = RasterFont::parse(&fnt).unwrap();
        let mut storage = [0; 8];
        let mut gdi = Gdi::new();
        let bitmap = gdi.create_bitmap(4, 2, &mut storage).unwrap();
        let dc = gdi.create_compatible_dc().unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        let handle = gdi.create_raster_font(font).unwrap();
        gdi.select_font(dc, handle).unwrap();
        gdi.set_text_color(dc, ColorRef::rgb(33, 0, 0)).unwrap();
        gdi.set_background_mode(dc, crate::BackgroundMode::Transparent)
            .unwrap();
        let realized;
        {
            let mut driver = GdiRasterDriver::new(&mut gdi, dc).unwrap();
            let size = DriverRequest::Realize(DriverRealization::Size(DriverObjectKind::Brush));
            assert_eq!(brute(&mut driver, size), Ok(DriverReply::ObjectSize(4)));
            let requested = LogBrush::solid(ColorRef::rgb(100, 0, 0));
            let reply = brute(
                &mut driver,
                DriverRequest::Realize(DriverRealization::Brush(requested)),
            )
            .unwrap();
            let DriverReply::Realized(handle) = reply else {
                panic!("object expected")
            };
            realized = handle;

            let mut font_callback = |_, _, _| panic!("the display has no device fonts");
            let fonts = DriverRequest::EnumDeviceFonts {
                face: None,
                callback: &mut font_callback,
            };
            assert_eq!(fonts.entry(), None);
            assert_eq!(brute(&mut driver, fonts), Ok(DriverReply::Enumeration(1)));
            let mut visits = 0;
            let objects = DriverRequest::EnumObjects {
                kind: EnumObjectKind::Pen,
                callback: &mut |_| {
                    visits += 1;
                    0
                },
            };
            assert_eq!(brute(&mut driver, objects), Ok(DriverReply::Enumeration(0)));
            assert_eq!(visits, 1);

            let measure = DriverRequest::StringBlt(DriverString::Measure(b"AA"));
            assert_eq!(
                brute(&mut driver, measure),
                Ok(DriverReply::TextExtent(Point::new(2, 2)))
            );
            let text = DriverRequest::StringBlt(DriverString::Draw {
                origin: Point::new(1, 0),
                text: b"AA",
                clip: Some(Rect::new(2, 0, 3, 2)),
            });
            assert_eq!(brute(&mut driver, text), Ok(DriverReply::Done));
        }
        assert_eq!(
            gdi.bitmap_pixels(bitmap),
            Ok([0, 0, 33, 0, 0, 0, 33, 0].as_slice())
        );
        let Object::Brush(brush) = realized.object() else {
            panic!("brush expected")
        };
        gdi.select_brush(dc, brush).unwrap();
        let delete = DriverRequest::Realize(DriverRealization::Delete(realized));
        assert_eq!(
            brute(&mut GdiRasterDriver::new(&mut gdi, dc).unwrap(), delete),
            Err(Error::InUse)
        );
        gdi.select_brush(dc, BrushHandle::WHITE).unwrap();
        let delete = DriverRequest::Realize(DriverRealization::Delete(realized));
        assert_eq!(
            brute(&mut GdiRasterDriver::new(&mut gdi, dc).unwrap(), delete),
            Ok(DriverReply::Done)
        );
        assert_eq!(gdi.get_object(realized.object()), Err(Error::InvalidHandle));
    }
}
