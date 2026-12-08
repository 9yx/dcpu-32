//! Native raster engine for device-coordinate operations on an indexed surface.

use super::{bitmap::{Bitmap, BitmapInfo}, region::RegionHandle, Gpi, GpiError, GpiResult, MixMode, Point, Rect, Rgb};

pub const QUERY_DEVICE_NAMES: u32 = 0x0209;
pub const QUERY_DC_DATA: u32 = 0x4203;
pub const SET_DC_DATA: u32 = 0x4204;
pub const DC_LIFECYCLE_SLOT: i32 = 3;

/// OS/2 1.10 build 4.99 routes both forms of 0x020a to a handler
/// that returns zero. The low form checks the supplied HDC first.
#[inline]
pub fn gre_entry2(dc: Option<&super::device::NativeDc<'_>>, selector: u32) -> i32 {
    match selector {
        0x020a if dc.is_some_and(super::device::NativeDc::is_open) => 0,
        0x420a => 0,
        _ => -1,
    }
}

pub const POLY_SPLINE: u32 = 0x400c;
pub const POLY_FILLET: u32 = 0x400a;
pub const POLY_FILLET_SHARP: u32 = 0x400b;
pub const POINT_ARC: u32 = 0x4002;
pub const PARTIAL_ARC: u32 = 0x4003;
pub const FILL_ARC: u32 = 0x4004;
pub const FRAME_ARC: u32 = 0x4005;
pub const FRAME_FILL_ARC: u32 = 0x4006;
pub const FILL_BOX: u32 = 0x4007;
pub const FRAME_BOX: u32 = 0x4008;
pub const FRAME_FILL_BOX: u32 = 0x4009;
pub const SET_ARC_PARAMS: u32 = 0x4001;
pub const MOVE: u32 = 0x4018;
pub const POLY_LINE: u32 = 0x4019;
pub const BIT_BLT: u32 = 0x4026;
pub const QUERY_PEL: u32 = 0x4027;
pub const SET_PEL: u32 = 0x4028;
pub const IMAGE: u32 = 0x4029;
pub const CHAR_STRING: u32 = 0x4035;
pub const CHAR_STRING_POS: u32 = 0x4036;
pub const QUERY_TEXT_BOX: u32 = 0x4037;
pub const QUERY_TEXT_POSITIONS: u32 = 0x4038;
pub const QUERY_REGION_BOX: u32 = 0x405d;
pub const QUERY_REGION_RECTS: u32 = 0x405e;
pub const OFFSET_REGION: u32 = 0x405f;
pub const POINT_IN_REGION: u32 = 0x4060;
pub const RECT_IN_REGION: u32 = 0x4061;
pub const CREATE_REGION: u32 = 0x4062;
pub const DESTROY_REGION: u32 = 0x4063;
pub const SET_REGION: u32 = 0x4064;
pub const COMBINE_REGION: u32 = 0x4065;
pub const EQUAL_REGION: u32 = 0x4068;
pub const PAINT_REGION: u32 = 0x4069;
pub const QUERY_CLIP_BOX: u32 = 0x406e;
pub const OFFSET_CLIP_REGION: u32 = 0x4070;
pub const QUERY_CLIP_REGION: u32 = 0x4073;
pub const SET_CLIP_REGION: u32 = 0x4074;
pub const INTERSECT_CLIP_RECTANGLE: u32 = 0x4075;
pub const EXCLUDE_CLIP_RECTANGLE: u32 = 0x4076;
pub const QUERY_WIDTH_TABLE: u32 = 0x4039;
pub const QUERY_KERNING_PAIRS: u32 = 0x40a0;
pub const QUERY_FONT_METRICS: u32 = 0x4231;
pub const CREATE_LOG_FONT: u32 = 0x422d;
pub const LOAD_FONTS: u32 = 0x022e;
pub const UNLOAD_FONTS: u32 = 0x022f;
pub const LOAD_PUBLIC_FONTS: u32 = 0x0233;
pub const UNLOAD_PUBLIC_FONTS: u32 = 0x0234;
pub const QUERY_FONT_FILE_DESCRIPTIONS: u32 = 0x0236;
pub const DELETE_SET_ID: u32 = 0x4222;
pub const QUERY_NUMBER_SET_IDS: u32 = 0x4223;
pub const QUERY_BITMAP_HANDLE: u32 = 0x4225;
pub const SET_BITMAP_ID: u32 = 0x4226;
pub const QUERY_SET_IDS: u32 = 0x4224;
pub const QUERY_FONTS: u32 = 0x4230;
pub const CHAR_SET_MASK: u32 = 0x10;
pub const CHAR_MODE_MASK: u32 = 0x20;
pub const CHAR_BOX_MASK: u32 = 0x40;
pub const CHAR_ANGLE_MASK: u32 = 0x80;
pub const CHAR_SHEAR_MASK: u32 = 0x100;
pub const CHAR_DIRECTION_MASK: u32 = 0x200;
pub const QUERY_ATTRS: u32 = 0x4217;
pub const SET_ATTRS: u32 = 0x4218;
/// Native GREENTRY7 uses this auxiliary value for a length-bearing bundle.
pub const SIZED_ATTRIBUTE_BUNDLE: u32 = 1;

pub struct AttributeInput<'a> {
    pub bytes: &'a [u8],
}

pub struct AttributeOutput<'a> {
    pub bytes: &'a mut [u8],
}
pub const POLY_MARKER: u32 = 0x403a;
pub const QUERY_DRAW_CONTROL: u32 = 0x4205;
pub const SET_DRAW_CONTROL: u32 = 0x4206;
pub const SAVE_PS: u32 = 0x4207;
pub const RESTORE_PS: u32 = 0x4208;
pub const SET_ATTRIBUTE: u32 = 0x4219;

pub const CREATE_BITMAP: u32 = 0x4210;
pub const CBM_INIT: u32 = 4;
pub const SET_BITMAP: u32 = 0x4212;
pub const QUERY_BITMAP_PARAMETERS: u32 = 0x0213;
pub const QUERY_BITMAP_DIMENSION: u32 = 0x0214;
pub const SET_BITMAP_DIMENSION: u32 = 0x0215;

pub fn gre_entry4_set_bitmap<'a>(
    ps: &mut Gpi<'a>,
    handle: &mut Option<crate::bitmap::Bitmap<'a>>,
    reserved: u32,
    selector: u32,
) -> GpiResult<()> {
    if reserved != 0 {
        return Err(GpiError::INVALID_PARAMETER);
    }
    if selector != SET_BITMAP {
        return Err(GpiError::UNSUPPORTED);
    }
    ps.exchange_bitmap(handle)
}

pub struct RegionRects<'a> {
    pub rects: &'a [Rect],
}

pub struct ClipSelection<'a> {
    pub handle: Option<&'a RegionHandle>,
    pub previous: Option<&'a RegionHandle>,
}

pub struct ClipRegionEdit<'a> {
    pub edit: crate::region::ClipEdit,
    pub storage: Option<&'a RegionHandle>,
}

pub enum RegionOperation<'a> {
    Create(&'a [Rect], &'a mut Option<RegionHandle>),
    Set(&'a RegionHandle, &'a [Rect]),
    Destroy(&'a RegionHandle),
    Paint(&'a RegionHandle),
    Equal(&'a RegionHandle, &'a RegionHandle),
    Point(&'a RegionHandle, &'a Point),
    Rectangle(&'a RegionHandle, &'a Rect),
    Bounds(&'a RegionHandle, &'a mut Rect),
    Rectangles(&'a RegionHandle, RegionRectQuery<'a>),
    Offset(&'a RegionHandle, &'a Point),
    Combine(&'a RegionHandle, Option<&'a RegionHandle>, Option<&'a RegionHandle>, i32),
    ClipBox(&'a mut Rect),
    DeviceClipBox(&'a mut Rect),
}

pub struct RegionRectQuery<'a> {
    pub bounds: Option<Rect>,
    pub control: &'a mut crate::region::RegionRectControl,
    pub rects: &'a mut [Rect],
}
pub const QUERY_BITMAP_BITS: u32 = 0x4030;
pub const SET_BITMAP_BITS: u32 = 0x4031;

/// Same-build native DLL arguments. A successful creation moves storage into the bitmap slot.
pub struct CreateBitmap<'call, 'storage> {
    pub format: BitmapInfo,
    pub initial: Option<(&'call [u8], &'call [Rgb])>,
    pub storage: Option<(&'storage mut [u8], &'storage mut [Rgb])>,
    pub slot: &'call mut Option<Bitmap<'storage>>,
}

impl CreateBitmap<'_, '_> {
    pub fn initialize(&mut self, ps: &Gpi<'_>, options: u32) -> GpiResult<()> {
        let initial = match (options, self.initial) {
            (0, _) => None,
            (CBM_INIT, Some(data)) => Some(data),
            _ => return Err(GpiError::INVALID_PARAMETER),
        };
        if self.slot.is_some() {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let (pixels, palette) = self.storage.as_ref().ok_or(GpiError::INVALID_PARAMETER)?;
        check_bitmap_buffers(self.format, initial, pixels.len(), palette.len())?;
        let (pixels, palette) = self.storage.take().unwrap();
        *self.slot = Some(gre_entry7_create_bitmap(ps, self.format, initial, pixels, palette, 0, CREATE_BITMAP)?);
        Ok(())
    }
}

/// Length-bearing native counterpart of the bitmap data and information pointers.
pub enum BitmapScans<'a> {
    Write { format: BitmapInfo, palette: &'a [Rgb], bytes: &'a [u8] },
    Read { bits: u16, palette: &'a mut [Rgb], bytes: &'a mut [u8] },
}

/// Native sources for GREENTRY9. Copying within the target uses caller-owned scratch.
pub enum BlitSource<'call, 'storage> {
    Surface(Option<&'call Gpi<'storage>>),
    WithinTarget(&'call mut [u8]),
    Bitmap(Option<&'call Bitmap<'storage>>),
}

pub struct ImageBits<'a> {
    pub size: Point,
    pub bytes: &'a [u8],
}

pub struct TextRun<'a> {
    pub bytes: &'a [u8],
    pub flags: u32,
    pub rect: Option<crate::Rect>,
    pub increments: &'a [i32],
}

pub struct TextBox<'a> {
    pub bytes: &'a [u8],
    pub points: &'a mut [Point],
}

pub struct TextPositions<'a> {
    pub bytes: &'a [u8],
    pub flags: u32,
    pub increments: &'a [i32],
    pub points: &'a mut [Point],
}

pub enum FontQuery<'a> {
    Metrics(&'a mut [u8]),
    Kerning(&'a mut [crate::font::KerningPair]),
    Widths { first: i32, widths: &'a mut [i32] },
}

pub struct LogicalFont<'a> {
    pub name: Option<&'a [u8; 8]>,
    pub attributes: &'a [u8; 58],
}

pub struct FontStorage<'a> {
    pub bytes: &'a mut [u8],
    pub entries: &'a mut [core::mem::MaybeUninit<crate::font::ImageFont<'a>>],
}

/// The storage is consumed by a load attempt. Only a fully parsed catalog is published.
pub struct LoadFonts<'call, 'storage> {
    pub name: &'call [u8],
    pub libpath: &'call [u8],
    pub storage: Option<FontStorage<'storage>>,
    pub loaded: &'call mut Option<&'storage [crate::font::ImageFont<'storage>]>,
    pub file_error: u32,
}

pub struct PublicFontRequest<'a> {
    pub name: &'a [u8],
    pub libpath: &'a [u8],
    pub scratch: Option<&'a mut [u8]>,
    pub file_error: u32,
}

pub struct FontDescriptions<'a> {
    pub name: &'a [u8],
    pub libpath: &'a [u8],
    pub scratch: &'a mut [u8],
    pub entries: &'a mut [crate::font::FontFileDescription],
    pub written: usize,
    pub file_error: u32,
}

pub struct FontList<'a> {
    pub options: u16,
    pub face: Option<&'a [u8]>,
    pub stride: usize,
    pub metrics: &'a mut [u8],
    pub written: usize,
}

pub struct SetIds<'a> {
    pub entries: &'a mut [crate::logical_font::SetId],
}

/// OS/2 1.1 AREABUNDLE passed to GREENTRY7 for PRIM_AREA.
#[derive(Default)]
#[repr(C)]
pub struct AreaBundle {
    pub color: i32,
    pub back_color: i32,
    pub mix: u16,
    pub back_mix: u16,
    pub set: u16,
    pub symbol: u16,
    pub reference: Point,
}

pub const AREA_SET_MASK: u32 = 0x10;
pub const AREA_SYMBOL_MASK: u32 = 0x20;
pub const AREA_REFERENCE_MASK: u32 = 0x40;

pub fn set_engine_fill_color(ps: &mut Gpi<'_>, color: i32) -> GpiResult<()> {
    ps.resolve(color)?;
    ps.apply_color(color, false, false)?;
    ps.apply_pattern_set(0, false)?;
    ps.apply_pattern(16, false)
}

pub fn set_engine_fill_pattern<'a>(ps: &mut Gpi<'a>, bitmap: &'a crate::bitmap::Bitmap<'a>) -> GpiResult<()> {
    // The engine selects logical set 64 even when the bitmap ID is already bound.
    const ENGINE_PATTERN_SET: u8 = 64;
    let _ = ps.set_bitmap_id(ENGINE_PATTERN_SET, bitmap);
    ps.apply_pattern_set(ENGINE_PATTERN_SET, false)
}

// PMGPI passes zero in the bitmap slot to transfer the bitmap selected in the DC.
pub fn gre_entry8_set_bitmap_bits(
    ps: &mut Gpi<'_>, bitmap: u32, start: u16, count: u16, info: crate::bitmap::BitmapInfo,
    palette: &[Rgb], bytes: &[u8], reserved: u32, selector: u32,
) -> GpiResult<usize> {
    if reserved != 0 || bitmap != 0 {
        return Err(GpiError::INVALID_PARAMETER);
    }
    if selector != SET_BITMAP_BITS {
        return Err(GpiError::UNSUPPORTED);
    }
    ps.write_bitmap_scans(start, count, info, palette, bytes)
}

pub fn gre_entry8_query_bitmap_bits(
    ps: &Gpi<'_>, bitmap: u32, start: u16, count: u16, bits: u16,
    palette: &mut [Rgb], out: &mut [u8], reserved: u32, selector: u32,
) -> GpiResult<usize> {
    if reserved != 0 || bitmap != 0 {
        return Err(GpiError::INVALID_PARAMETER);
    }
    if selector != QUERY_BITMAP_BITS {
        return Err(GpiError::UNSUPPORTED);
    }
    ps.read_bitmap_scans(start, count, bits, palette, out)
}

pub const DELETE_BITMAP: u32 = 0x0211;

/// This GREENTRY3 form receives an HBITMAP instead of an HPS.
#[inline]
pub fn gre_entry3_delete_bitmap(
    handle: &mut Option<crate::bitmap::Bitmap<'_>>,
    reserved: u32,
    selector: u32,
) -> GpiResult<i32> {
    if reserved != 0 {
        return Err(GpiError::INVALID_PARAMETER);
    }
    if selector != DELETE_BITMAP {
        return Err(GpiError::UNSUPPORTED);
    }
    handle.take().ok_or(GpiError::INVALID_HANDLE)?;
    Ok(1)
}

/// Bitmap form of GREENTRY7. The result borrows only the destination storage.
pub fn gre_entry7_create_bitmap<'a>(
    ps: &Gpi<'_>,
    format: crate::bitmap::BitmapInfo,
    initial: Option<(&[u8], &[Rgb])>,
    pixels: &'a mut [u8],
    palette: &'a mut [Rgb],
    reserved: u32,
    selector: u32,
) -> GpiResult<crate::bitmap::Bitmap<'a>> {
    if reserved != 0 {
        return Err(GpiError::INVALID_PARAMETER);
    }
    if selector != CREATE_BITMAP {
        return Err(GpiError::UNSUPPORTED);
    }
    let (size, colors) = check_bitmap_buffers(format, initial, pixels.len(), palette.len())?;
    let pixels = &mut pixels[..size];
    let table = &mut palette[..colors];
    if let Some((bytes, entries)) = initial {
        pixels.copy_from_slice(&bytes[..size]);
        table.copy_from_slice(&entries[..colors]);
    } else {
        pixels.fill(0);
        for (i, entry) in table.iter_mut().enumerate() {
            *entry = ps.device_palette().get(i).copied().unwrap_or(Rgb::BLACK);
        }
    }
    crate::bitmap::Bitmap::from_initialized(format, table, pixels, ps.surface.driver_kind())
}

fn check_bitmap_buffers(
    format: BitmapInfo, initial: Option<(&[u8], &[Rgb])>, pixel_capacity: usize, color_capacity: usize,
) -> GpiResult<(usize, usize)> {
    let size = format.byte_len()?;
    let colors = format.colors();
    if pixel_capacity < size || color_capacity < colors {
        return Err(GpiError::CAPACITY);
    }
    if initial.is_some_and(|(bytes, palette)| bytes.len() < size || palette.len() < colors) {
        return Err(GpiError::INVALID_PARAMETER);
    }
    Ok((size, colors))
}

pub const REALIZE_COLOR_TABLE: u32 = 0x40c6;
pub const UNREALIZE_COLOR_TABLE: u32 = 0x40c7;
pub const QUERY_COLOR_DATA: u32 = 0x40c3;
pub const QUERY_LOG_COLOR_TABLE: u32 = 0x40c4;
pub const CREATE_LOG_COLOR_TABLE: u32 = 0x40c5;
pub const QUERY_REAL_COLORS: u32 = 0x40c8;
pub const QUERY_NEAREST_COLOR: u32 = 0x40c9;
pub const QUERY_COLOR_INDEX: u32 = 0x40ca;
pub const QUERY_RGB_COLOR: u32 = 0x40cb;
pub const POINT_VISIBLE: u32 = 0x4071;
pub const RECT_VISIBLE: u32 = 0x4072;
pub const ERASE: u32 = 0x40a7;
pub const BEGIN_AREA: u32 = 0x4046;
pub const END_AREA: u32 = 0x4047;
pub const BEGIN_PATH: u32 = 0x4048;
pub const END_PATH: u32 = 0x4049;
pub const FILL_PATH: u32 = 0x404b;
pub const STROKE_PATH: u32 = 0x404e;
pub const SET_CLIP_PATH: u32 = 0x404f;
pub const CLOSE_FIGURE: u32 = 0x404a;
pub const QUERY_CODE_PAGE: u32 = 0x40b3;
pub const SET_CODE_PAGE: u32 = 0x40b4;
pub const QUERY_DEVICE_BITMAP_FORMATS: u32 = 0x40d0;
pub type GreEntry3 = fn(&mut Gpi<'_>, u32, u32) -> GpiResult<i32>;

pub fn resolve_entry3(ordinal: u16) -> Option<GreEntry3> {
    (ordinal == 13).then_some(gre_entry3)
}

impl Gpi<'_> {
    /// GREENTRY3 packed display, boundary and correlation flags (selector 0x4205).
    #[inline]
    pub fn draw_control_bits(&self) -> i32 {
        i32::from(self.display_enabled)
            | (i32::from(self.boundary_enabled) << 1)
            | (i32::from(self.correlate_enabled) << 2)
            | (i32::from(self.surface.user_bounds_enabled) << 3)
    }
}

pub fn gre_entry3(ps: &mut Gpi<'_>, reserved: u32, selector: u32) -> GpiResult<i32> {
    if reserved != 0 {
        return Err(GpiError::INVALID_PARAMETER);
    }
    match selector {
        REALIZE_COLOR_TABLE => ps.apply_color_table(true)?,
        UNREALIZE_COLOR_TABLE => ps.apply_color_table(false)?,
        QUERY_DRAW_CONTROL => return Ok(ps.draw_control_bits()),
        SAVE_PS => return ps.save(),
        ERASE => ps.erase(),
        CLOSE_FIGURE => ps.close_current_figure()?,
        _ => return Err(GpiError::UNSUPPORTED),
    }
    Ok(1)
}

pub const RESET_BOUNDS: u32 = 0x40ae;
pub const QUERY_BOUNDS: u32 = 0x40af;

#[inline]
pub fn gre_entry4_reset_bounds(ps: &mut Gpi<'_>, mode: u32, reserved: u32, selector: u32) -> GpiResult<()> {
    if reserved != 0 || mode != 1 {
        return Err(GpiError::INVALID_PARAMETER);
    }
    if selector != RESET_BOUNDS {
        return Err(GpiError::UNSUPPORTED);
    }
    ps.boundary = crate::EMPTY_BOUNDARY;
    Ok(())
}

#[inline]
pub fn gre_entry5_query_bounds(ps: &Gpi<'_>, mode: u32, reserved: u32, selector: u32) -> GpiResult<crate::Rect> {
    if reserved != 0 || mode != 0 {
        return Err(GpiError::INVALID_PARAMETER);
    }
    if selector != QUERY_BOUNDS {
        return Err(GpiError::UNSUPPORTED);
    }
    Ok(ps.boundary)
}

/// Scalar GREENTRY5 form used by GpiSetDrawControl.
pub fn gre_entry5_draw_control(
    ps: &mut Gpi<'_>,
    mask: u32,
    value: u32,
    reserved: u32,
    selector: u32,
) -> GpiResult<i32> {
    if reserved != 0 || value & !mask != 0 {
        return Err(GpiError::INVALID_PARAMETER);
    }
    if selector != SET_DRAW_CONTROL || !matches!(mask, 1 | 2 | 4) {
        return Err(GpiError::UNSUPPORTED);
    }
    set_process_control(ps, mask, if value == 0 { 0 } else { mask })?;
    Ok(1)
}

/// Update the writable engine process flags selected by the mask.
pub fn set_process_control(ps: &mut Gpi<'_>, mask: u32, value: u32) -> GpiResult<()> {
    if mask & !0x0f != 0 {
        return Err(GpiError::UNSUPPORTED);
    }
    if mask & 1 != 0 {
        let enabled = value & 1 != 0;
        if let Some(recorder) = ps.surface.metafile_recorder() {
            recorder.set_display(enabled)?;
        }
        ps.display_enabled = enabled;
    }
    if mask & 2 != 0 {
        let enabled = value & 2 != 0;
        if !ps.boundary_enabled && enabled {
            ps.boundary = crate::EMPTY_BOUNDARY;
        }
        ps.boundary_enabled = enabled;
    }
    if mask & 4 != 0 {
        ps.correlate_enabled = value & 4 != 0;
    }
    if mask & 8 != 0 {
        ps.surface.user_bounds_enabled = value & 8 != 0;
    }
    Ok(())
}

/// Native counterpart of GREENTRY4. The PS and point replace the original
/// graphics handle and far pointer. OS/2 1.10 PMGPI passes zero for reserved.
pub type GreEntry4 = fn(&mut Gpi<'_>, Point, u32, u32) -> GpiResult<i32>;

pub fn resolve_entry4(ordinal: u16) -> Option<GreEntry4> {
    (ordinal == 14).then_some(gre_entry4)
}

pub fn gre_entry4(ps: &mut Gpi<'_>, point: Point, reserved: u32, selector: u32) -> GpiResult<i32> {
    if reserved != 0 {
        return Err(GpiError::INVALID_PARAMETER);
    }
    match selector {
        MOVE => ps.set_position(point).map(|_| 1),
        QUERY_PEL => query_pel(ps, point),
        SET_PEL => ps.draw_status(|ps| {
            if let Some(recorder) = ps.record_graphics()? {
                return recorder.set_pel(point);
            }
            let (ink, _) = ps.paint_colors()?;
            let device = ps.to_device(point)?;
            ps.include_world_points(&[point])?;
            if ps.mix() != MixMode::Leave && ps.device_visible(device) {
                let mut coverage = crate::coverage::Coverage::new();
                if coverage.solid_scanline(1)[0].a != 0 {
                    ps.plot(device, ink);
                }
            }
            Ok(())
        }),
        _ => Err(GpiError::UNSUPPORTED),
    }
}

/// Rectangle form of GREENTRY4 used by PMGPI's pick aperture operations.
pub fn gre_entry4_rect(
    ps: &mut Gpi<'_>,
    rect: &mut crate::Rect,
    reserved: u32,
    selector: u32,
) -> GpiResult<i32> {
    if reserved != 0 {
        return Err(GpiError::INVALID_PARAMETER);
    }
    match selector {
        0x40ac => *rect = ps.state.aperture,
        0x40ad => {
            if rect
                .right
                .checked_sub(rect.left)
                .filter(|v| *v >= 0)
                .is_none()
                || rect
                    .top
                    .checked_sub(rect.bottom)
                    .filter(|v| *v >= 0)
                    .is_none()
            {
                return Err(GpiError::INVALID_PARAMETER);
            }
            ps.state.aperture = *rect;
        }
        _ => return Err(GpiError::UNSUPPORTED),
    }
    Ok(1)
}

/// The native slice bounds the original point array. Count selects its prefix.
pub type GreEntry5 = fn(&mut Gpi<'_>, &[Point], i32, u32, u32) -> GpiResult<i32>;

pub fn resolve_entry5(ordinal: u16) -> Option<GreEntry5> {
    (ordinal == 15).then_some(gre_entry5)
}

pub fn gre_entry5(
    ps: &mut Gpi<'_>,
    points: &[Point],
    count: i32,
    reserved: u32,
    selector: u32,
) -> GpiResult<i32> {
    if reserved != 0 {
        return Err(GpiError::INVALID_PARAMETER);
    }
    let count = usize::try_from(count).map_err(|_| GpiError::INVALID_PARAMETER)?;
    let points = points.get(..count).ok_or(GpiError::INVALID_PARAMETER)?;
    ps.draw_status(|ps| match selector {
        POLY_LINE => ps.poly_line(points),
        POLY_SPLINE => ps.poly_spline(points),
        POLY_FILLET => ps.poly_fillet(points),
        POLY_MARKER => {
            ps.marker(ps.position())?;
            ps.poly_marker(points)
        }
        _ => Err(GpiError::UNSUPPORTED),
    })
}

pub const MODIFY_PATH: u32 = 0x404d;

pub fn gre_entry5_modify_path(
    ps: &mut Gpi<'_>,
    id: i32,
    mode: i32,
    reserved: u32,
    selector: u32,
) -> GpiResult<i32> {
    if selector != MODIFY_PATH {
        return Err(GpiError::UNSUPPORTED);
    }
    if reserved != 0 {
        return Err(GpiError::INVALID_PARAMETER);
    }
    ps.widen_path(id, mode)?;
    Ok(1)
}

/// GREENTRY6 selector used by PMGPI ordinal 263 (GpiSetPS).
pub const SET_PS: u32 = 0x4084;

pub type GreEntry6 = fn(&mut Gpi<'_>, u32, i32, u32, u32, u32) -> GpiResult<i32>;

pub fn resolve_entry6(ordinal: u16) -> Option<GreEntry6> {
    (ordinal == 16).then_some(gre_entry6)
}

pub fn gre_entry6(
    ps: &mut Gpi<'_>,
    attribute_or_options: u32,
    value_or_width: i32,
    default_or_height: u32,
    reserved: u32,
    selector: u32,
) -> GpiResult<i32> {
    if selector == SET_PS {
        if reserved != 0 {
            return Err(GpiError::INVALID_PARAMETER);
        }
        ps.set_device_page(
            attribute_or_options,
            Point::new(value_or_width, default_or_height as i32),
        )?;
        return Ok(1);
    }
    let (attribute, value, default) = (attribute_or_options, value_or_width, default_or_height);
    if selector != SET_ATTRIBUTE {
        return Err(GpiError::UNSUPPORTED);
    }
    if reserved != 0 || default > 1 {
        return Err(GpiError::INVALID_PARAMETER);
    }
    match attribute {
        1 => ps.set_foreground(if default == 1 { -3 } else { value })?,
        2 => ps.set_background(if default == 1 { -3 } else { value })?,
        3 | 4 => set_mix_attribute(ps, attribute, value, default)?,
        _ => return Err(GpiError::UNSUPPORTED),
    }
    Ok(1)
}

/// Foreground and background forms of GREENTRY6 selector 0x4219.
#[inline]
pub fn set_mix_attribute(ps: &mut Gpi<'_>, attribute: u32, value: i32, default: u32) -> GpiResult<()> {
    let mode = match default {
        0 => value,
        1 => 0,
        _ => return Err(GpiError::INVALID_PARAMETER),
    };
    match attribute {
        3 => ps.set_mix_index(u16::from(mix_order_value(mode, false)?)),
        4 => ps.apply_mix_index(u16::from(mix_order_value(mode, true)?), true, ps.attr_mode() == crate::AM_PRESERVE),
        _ => Err(GpiError::UNSUPPORTED),
    }
}

pub(crate) fn mix_order_value(mode: i32, background: bool) -> GpiResult<u8> {
    if background {
        return Ok(match mode {
            0 | 1 | 2 | 4 | 5 => mode as u8,
            _ => 5,
        });
    }
    let value = u8::try_from(mode).map_err(|_| GpiError::INVALID_MIX)?;
    crate::MixMode::from_index(u16::from(value)).ok_or(GpiError::INVALID_MIX)?;
    Ok(value)
}

pub const QUERY_MODEL_MATRIX: u32 = 0x4085;
pub const SET_MODEL_MATRIX: u32 = 0x4086;
pub const QUERY_DEFAULT_VIEW_MATRIX: u32 = 0x4089;
pub const QUERY_PAGE_VIEWPORT: u32 = 0x408d;
pub const SET_PAGE_VIEWPORT: u32 = 0x408e;
pub const QUERY_GRAPHICS_FIELD: u32 = 0x4091;
pub const SET_GRAPHICS_FIELD: u32 = 0x4092;
pub const QUERY_VIEWING_LIMITS: u32 = 0x4093;
pub const SET_VIEWING_LIMITS: u32 = 0x4094;

pub const UNBOUNDED_VIEWING_LIMITS: crate::Rect =
    crate::Rect::new(i32::MIN, i32::MIN, i32::MAX, i32::MAX);


pub const QUERY_PS: u32 = 0x4083;

#[inline]
pub fn gre_entry4_query_ps(
    ps: &Gpi<'_>,
    page_size: &mut Point,
    reserved: u32,
    selector: u32,
) -> GpiResult<u32> {
    if selector != QUERY_PS {
        return Err(GpiError::UNSUPPORTED);
    }
    if reserved != 0 {
        return Err(GpiError::INVALID_PARAMETER);
    }
    *page_size = ps.page_size;
    let profile = if ps.surface.is_cached_window() {
        0
    } else if ps.micro {
        crate::device::GPIT_MICRO
    } else if ps.coordinate_format() == crate::metafile::CoordinateFormat::PcLong {
        crate::device::GPIF_LONG
    } else {
        crate::device::GPIF_SHORT
    };
    let association = if ps.associated { crate::device::GPIA_ASSOC } else { 0 };
    Ok(ps.page_units | profile | association)
}

pub const QUERY_DEVICE_CAPS: u32 = 0x40d1;
pub const DEVICE_ESCAPE: u32 = 0x40d2;
pub const QUERY_HARDCOPY_CAPS: u32 = 0x40d3;

/// GREENTRY6 form used by DevQueryCaps (PMGPI ordinal 6).
pub fn gre_entry6_caps(
    ps: &Gpi<'_>,
    first: i32,
    out: &mut [i32],
    count: i32,
    reserved: u32,
    selector: u32,
) -> GpiResult<i32> {
    gre_device_caps(ps.query_device(), first, out, count, reserved, selector)
}

pub(crate) fn gre_device_caps(
    dc: &DeviceContext<'_>,
    first: i32,
    out: &mut [i32],
    count: i32,
    reserved: u32,
    selector: u32,
) -> GpiResult<i32> {
    if selector != QUERY_DEVICE_CAPS {
        return Err(GpiError::UNSUPPORTED);
    }
    if reserved != 0 {
        return Err(GpiError::INVALID_PARAMETER);
    }
    let count = usize::try_from(count).map_err(|_| GpiError::INVALID_PARAMETER)?;
    dc.device_caps(
        first,
        out.get_mut(..count).ok_or(GpiError::INVALID_PARAMETER)?,
    )?;
    Ok(1)
}

/// Buffer form of GREENTRY6 used by GpiQueryAttrs.
pub fn gre_entry6_query(
    ps: &Gpi<'_>,
    primitive: u32,
    mask: u32,
    bundle: &mut [u8],
    reserved: u32,
    selector: u32,
) -> GpiResult<u32> {
    if reserved != 0 {
        return Err(GpiError::INVALID_PARAMETER);
    }
    if selector != QUERY_ATTRS {
        return Err(GpiError::UNSUPPORTED);
    }
    ps.query_attrs(primitive, mask, bundle)
}

pub const CONVERT_POINTS: u32 = 0x4096;

/// Point-array form of GREENTRY7 used by GpiConvert (PMGPI ordinal 93).
pub fn gre_entry7_convert(
    ps: &Gpi<'_>,
    from: u32,
    to: u32,
    points: &mut [Point],
    count: i32,
    reserved: u32,
    selector: u32,
) -> GpiResult<i32> {
    if selector != CONVERT_POINTS {
        return Err(GpiError::UNSUPPORTED);
    }
    if reserved != 0 {
        return Err(GpiError::INVALID_PARAMETER);
    }
    let count = usize::try_from(count).map_err(|_| GpiError::INVALID_PARAMETER)?;
    let points = points.get_mut(..count).ok_or(GpiError::INVALID_PARAMETER)?;
    ps.convert_points(from.try_into()?, to.try_into()?, points)?;
    Ok(1)
}

/// OS/2 1.1 GREENTRY7 accepts a pointer to a packed primitive attribute bundle.
pub type GreEntry7 = fn(&mut Gpi<'_>, u32, u32, u32, &[u8], u32, u32) -> GpiResult<i32>;

pub fn resolve_entry7(ordinal: u16) -> Option<GreEntry7> {
    (ordinal == 17).then_some(gre_entry7)
}

pub fn gre_entry7(
    ps: &mut Gpi<'_>,
    primitive: u32,
    defaults: u32,
    mask: u32,
    bundle: &[u8],
    reserved: u32,
    selector: u32,
) -> GpiResult<i32> {
    if selector != SET_ATTRS {
        return Err(GpiError::UNSUPPORTED);
    }
    if reserved != 0 {
        return Err(GpiError::INVALID_PARAMETER);
    }
    ps.set_attrs(primitive, mask, defaults, bundle)?;
    Ok(1)
}

pub(super) fn query_pel(ps: &Gpi<'_>, point: Point) -> GpiResult<i32> {
    Ok(ps.index_for_color(ps.pel_at(point)?))
}

/// Native device context for the associated indexed raster surface.
pub struct DeviceContext<'a> {
    pub(super) hercules_display: bool,
    pub(super) dc_origin: Point,
    pub(super) user_bounds_enabled: bool,
    pub(super) user_bounds: crate::Rect,
    pub(super) memory_extent: Option<Point>,
    #[cfg(feature = "pm-paint")]
    pub(super) window: Option<alloc::rc::Rc<crate::window_raster::WindowTarget>>,
    pub(super) selected_bitmap: Option<crate::bitmap::Bitmap<'a>>,
    pub(super) metafile_device: bool,
    pub(super) queued_metafile: bool,
    pub(super) recorder: Option<crate::metafile::Recorder<'a>>,
    pub(super) pixels: &'a mut [u8],
    pub(super) printer: Option<(i32, &'a [core::cell::Cell<u8>])>,
    pub(super) width: i32,
    pub(super) height: i32,
    pub(super) colors: &'a [Rgb],
    pub(super) programmable: Option<&'a mut [Rgb]>,
    pub(super) realized: bool,
}

impl<'a> DeviceContext<'a> {
    pub(super) fn metafile_recorder(&mut self) -> Option<&mut crate::metafile::Recorder<'a>> {
        self.recorder.as_mut().filter(|recorder| recorder.is_recording())
    }
}

impl<'a> Gpi<'a> {
    pub(super) fn record_graphics(&mut self) -> GpiResult<Option<&mut crate::metafile::Recorder<'a>>> {
        let mut recorder = self.surface.metafile_recorder();
        if let Some(recorder) = recorder.as_deref_mut() {
            recorder.capture_resources(&self.state, Self::metafile_fonts(self.fonts, &self.set_ids))?;
            recorder.initialize_character_attributes(&self.state)?;
        }
        Ok(recorder)
    }
}

impl DeviceContext<'_> {
    pub(super) fn device_extent(&self) -> Point {
        self.memory_extent.unwrap_or_else(|| self.raster_extent())
    }

    pub(super) fn raster_extent(&self) -> Point {
        #[cfg(feature = "pm-paint")]
        if let Some(window) = &self.window { return window.size(); }
        Point::new(self.width, self.height)
    }

    pub(super) fn raster_bounds(&self) -> crate::Rect {
        self.virtual_rect(self.physical_raster_bounds())
    }

    fn physical_raster_bounds(&self) -> crate::Rect {
        #[cfg(feature = "pm-paint")]
        if let Some(window) = &self.window { return window.bounds(); }
        crate::Rect::new(0, 0, self.width, self.height)
    }

    pub(super) fn virtual_rect(&self, physical: crate::Rect) -> crate::Rect {
        let Point { x, y } = self.dc_origin;
        crate::Rect::new(
            physical.left.saturating_sub(x), physical.bottom.saturating_sub(y),
            physical.right.saturating_sub(x), physical.top.saturating_sub(y),
        )
    }

    #[cfg(feature = "pm-paint")]
    pub(super) fn physical_rect(&self, rect: crate::Rect) -> crate::Rect {
        let Point { x, y } = self.dc_origin;
        crate::Rect::new(
            rect.left.saturating_add(x), rect.bottom.saturating_add(y),
            rect.right.saturating_add(x), rect.top.saturating_add(y),
        )
    }

    pub(super) fn check_raster_origin(bounds: crate::Rect, origin: Point) -> GpiResult<()> {
        let horizontal = [bounds.left, bounds.right].into_iter().all(|edge| edge.checked_sub(origin.x).is_some());
        let vertical = [bounds.bottom, bounds.top].into_iter().all(|edge| edge.checked_sub(origin.y).is_some());
        if horizontal && vertical { Ok(()) } else { Err(GpiError::INVALID_PARAMETER) }
    }

    pub(super) fn is_cached_window(&self) -> bool {
        #[cfg(feature = "pm-paint")]
        return self.window.as_ref().is_some_and(|window| window.is_cached());
        #[cfg(not(feature = "pm-paint"))]
        false
    }

    pub(super) fn attribute_clip_extent(&self) -> crate::Rect {
        self.virtual_rect(self.nominal_clip_extent())
    }

    fn nominal_clip_extent(&self) -> crate::Rect {
        if self.is_cached_window() { return self.physical_raster_bounds(); }
        let extent = self.device_extent();
        crate::Rect::new(0, 0, extent.x, extent.y)
    }

    pub(super) fn default_clip(&self) -> crate::Rect {
        #[cfg(feature = "pm-paint")]
        if let Some(window) = &self.window {
            let min = if window.is_cached() { i32::MIN } else { 0 };
            return crate::Rect::new(min, min, i32::MAX, i32::MAX);
        }
        self.nominal_clip_extent()
    }

    pub(super) fn refresh_window(&self) -> GpiResult<()> {
        #[cfg(feature = "pm-paint")]
        if let Some(window) = &self.window {
            window.refresh()?;
            Self::check_raster_origin(window.bounds(), self.dc_origin)?;
        }
        Ok(())
    }

    pub(super) fn set_dc_origin(&mut self, origin: Point) -> GpiResult<()> {
        #[cfg(feature = "pm-paint")]
        if let Some(window) = &self.window { window.refresh()?; }
        Self::check_raster_origin(self.physical_raster_bounds(), origin)?;
        self.dc_origin = origin;
        Ok(())
    }

    pub(super) fn screen_rect(&self, rect: crate::Rect) -> GpiResult<crate::Rect> {
        #[cfg(feature = "pm-paint")]
        let window = self.window.as_ref().map_or_else(Point::default, |window| window.screen_origin());
        #[cfg(not(feature = "pm-paint"))]
        let window = Point::default();
        let horizontal = i64::from(self.dc_origin.x) + i64::from(window.x);
        let vertical = i64::from(self.dc_origin.y) + i64::from(window.y);
        let shift = |edge, offset| i32::try_from(i64::from(edge) + offset).map_err(|_| GpiError::INVALID_PARAMETER);
        Ok(crate::Rect::new(
            shift(rect.left, horizontal)?, shift(rect.bottom, vertical)?,
            shift(rect.right, horizontal)?, shift(rect.top, vertical)?,
        ))
    }

    pub(super) fn window_contains(&self, _point: Point) -> bool {
        #[cfg(feature = "pm-paint")]
        if let Some(window) = &self.window {
            let Point { x, y } = self.dc_origin;
            return window.contains(Point::new(_point.x.saturating_add(x), _point.y.saturating_add(y)));
        }
        true
    }

    pub(super) fn palette(&self) -> &[Rgb] {
        self.programmable.as_deref().unwrap_or(self.colors)
    }

    pub(super) fn mix_pel(&mut self, point: Point, color: Rgb, mix: MixMode) {
        let Some(index) = self.index(point) else {
            return;
        };
        let destination = if mix == MixMode::Overwrite { color } else { self.color_at(index) };
        let mixed = mix.apply(color, destination);
        let pel = self.pel_for(mixed);
        self.store_pel(index, pel);
    }

    pub(super) fn store_pel(&mut self, index: usize, pel: u8) {
        #[cfg(feature = "pm-paint")]
        if let Some(window) = &self.window {
            window.write(self.raster_point(index), pel);
            return;
        }
        if let Some((_, pixels)) = self.printer {
            pixels[index].set(pel);
            return;
        }
        self.pixels[index] = if let Some(bitmap) = &mut self.selected_bitmap {
            let color = bitmap.write_pixel(index, self.colors[usize::from(pel)]);
            dcpu32_pmgre::nearest_index(self.colors, color)
        } else {
            pel
        };
    }

    pub(super) fn invert_pel(&mut self, index: usize) {
        if let Some(bitmap) = &mut self.selected_bitmap {
            let color = bitmap.invert_pixel(index);
            self.pixels[index] = dcpu32_pmgre::nearest_index(self.colors, color);
            return;
        }
        let size = self.palette().len();
        let pel = if size.is_power_of_two() {
            self.pel_at(index) ^ (size - 1) as u8
        } else {
            let color = self.color_at(index);
            self.pel_for(Rgb::from_u32(!color.to_u32() & 0x00ff_ffff))
        };
        self.store_pel(index, pel);
    }

    pub(super) fn index(&self, point: Point) -> Option<usize> {
        crate::bitmap::pel_index(self.raster_bounds(), point)
    }

    #[cfg(feature = "pm-paint")]
    fn raster_point(&self, index: usize) -> Point {
        let bounds = self.physical_raster_bounds();
        let width = (bounds.right - bounds.left) as usize;
        Point::new(bounds.left + (index % width) as i32, bounds.top - 1 - (index / width) as i32)
    }

    pub(super) fn read_pel(&self, index: usize) -> GpiResult<u8> {
        #[cfg(feature = "pm-paint")]
        if let Some(window) = &self.window {
            return window.read(self.raster_point(index));
        }
        Ok(self.pel_at(index))
    }

    pub(super) fn read_color(&self, index: usize) -> GpiResult<Rgb> {
        let pel = self.read_pel(index)?;
        Ok(self.palette().get(pel as usize).copied().unwrap_or(self.palette()[0]))
    }

    pub(super) fn color_at(&self, index: usize) -> Rgb {
        let pel = self.pel_at(index) as usize;
        self.palette().get(pel).copied().unwrap_or(self.palette()[0])
    }

    pub(super) fn pel_at(&self, index: usize) -> u8 {
        #[cfg(feature = "pm-paint")]
        if let Some(window) = &self.window {
            return window.read(self.raster_point(index)).unwrap_or_else(|error| {
                window.record_error(error);
                0
            });
        }
        match self.printer {
            Some((_, pixels)) => pixels[index].get(),
            None => self.pixels[index],
        }
    }

    pub(super) fn nearest(&self, color: Rgb) -> Rgb {
        self.palette()[usize::from(self.pel_for(color))]
    }

    pub(super) fn pel_for(&self, color: Rgb) -> u8 {
        dcpu32_pmgre::nearest_index(self.palette(), color)
    }
}
