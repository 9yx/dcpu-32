//! Scalar graphics entry points for the DCPU-32 graphics engine.
#![no_std]
use dcpu32_gpi::{bitmap::Bitmap, pmgre::{self, BitmapScans, BlitSource, CreateBitmap}, Gpi, Point};
use dcpu32_gpi::device::{DriverInfoTarget, NativeDc};
use dcpu32_gpi::segment_memory;
use dcpu32_gpi::{font::ImageFont, pmgre::{AreaBundle, AttributeInput, AttributeOutput, FontDescriptions, FontList, FontQuery, ImageBits, LoadFonts, LogicalFont, PublicFontRequest, SetIds, TextBox, TextPositions, TextRun}};
use dcpu32_gpi::{pmgre::{ClipRegionEdit, ClipSelection, RegionOperation}, region::ClipEdit};

unsafe extern "C" {
    static DCPU32_GPI_SIMPLE_DRAW: extern "C" fn(&mut Gpi<'_>, u32) -> i32;
    static DCPU32_GPI_SET_CODE_PAGE: extern "C" fn(&mut Gpi<'_>, u16) -> i32;
    static DCPU32_GPI_DRAW_CONTROL: extern "C" fn(&mut Gpi<'_>, u32, u32, u32) -> i32;
    static DCPU32_GPI_PS_STACK: extern "C" fn(&mut Gpi<'_>, i32, u32) -> i32;
    static DCPU32_GPI_QUERY_COLOR: unsafe extern "C" fn(&Gpi<'_>, *mut i32, i32, u32) -> i32;
    static DCPU32_GPI_FILLET_SHARP: unsafe extern "C" fn(&mut Gpi<'_>, *const Point, i32, *const i32) -> i32;
    static DCPU32_GPI_VISIBILITY: unsafe extern "C" fn(&Gpi<'_>, *const (), u32) -> i32;
    static DCPU32_GPI_POINT_ARC: extern "C" fn(&mut Gpi<'_>, &[Point; 2]) -> i32;
    static DCPU32_GPI_ARC_PARAMS: extern "C" fn(&mut Gpi<'_>, &dcpu32_gpi::arc::ArcParams) -> i32;
    static DCPU32_GPI_MARKER_SYMBOL: extern "C" fn(&mut Gpi<'_>, u8) -> i32;
    static DCPU32_GPI_MARKER_BOX: extern "C" fn(
        &mut Gpi<'_>, &Point, Option<&mut dcpu32_gpi::segments::SegmentStore<'_>>,
    ) -> i32;
    static DCPU32_GPI_SET_BITMAP_ID: for<'a> extern "C" fn(&mut Gpi<'a>, &'a Bitmap<'a>, i32) -> i32;
    static DCPU32_GPI_QUERY_BITMAP_HANDLE: extern "C" fn(&Gpi<'_>, i32) -> i32;
    static DCPU32_GPI_QUERY_COLOR_TABLE: unsafe extern "C" fn(&Gpi<'_>, u32, i32, i32, *mut i32, u32) -> i32;
    static DCPU32_GPI_CREATE_COLOR_TABLE: unsafe extern "C" fn(
        &mut Gpi<'_>, u32, i32, i32, i32, *const i32,
    ) -> i32;
    static DCPU32_GPI_LOAD_FONTS: for<'a> extern "C" fn(&mut Gpi<'a>, &mut LoadFonts<'_, 'a>) -> i32;
    static DCPU32_GPI_PUBLIC_FONTS: extern "C" fn(&mut PublicFontRequest<'_>, u32) -> i32;
    static DCPU32_GPI_UNLOAD_FONTS: for<'a> extern "C" fn(&mut Gpi<'a>, &mut Option<&'a [ImageFont<'a>]>) -> i32;
    static DCPU32_GPI_DEVICE_NAMES: extern "C" fn(&mut dcpu32_gpi::device::DeviceNames<'_>) -> i32;
    static DCPU32_GPI_DEVICE_MODES: extern "C" fn(&mut dcpu32_gpi::device::DeviceModes<'_>) -> i32;
    static DCPU32_GPI_QUERY_DC_LIFECYCLE: extern "C" fn(&NativeDc<'_>) -> i32;
    static DCPU32_GPI_SET_DC_LIFECYCLE: extern "C" fn(&NativeDc<'_>, u32) -> i32;
    static DCPU32_GPI_DC_ESCAPE: for<'a> extern "C" fn(
        &dcpu32_gpi::device::NativeDc<'a>, i32, &mut dcpu32_gpi::device::DeviceEscape<'_, 'a>,
    ) -> i32;
    static DCPU32_GPI_DRIVER_INFO: extern "C" fn(&NativeDc<'_>, &DriverInfoTarget<'_, '_>, Option<u32>) -> u32;
    static DCPU32_GRE_INITIALIZE: unsafe extern "C" fn(*mut ()) -> i32;
    static DCPU32_GPI_GIVE_SEGMENTS: extern "C" fn(u32) -> u32;
    static DCPU32_GPI_FLUSH_SEGMENTS: unsafe extern "C" fn(*mut (), u16) -> u32;
    static DCPU32_GPI_SEGMENT_MEMORY: unsafe extern "C" fn(*mut (), u32) -> u32;
}

#[link_section = ".text.os2.4"]
#[no_mangle]
/// # Safety
/// The slot must point to the initialized, exclusively borrowed registration
/// slot of a native PMGRE module from this build.
pub unsafe extern "C" fn GREINITIALIZE(slot: *mut ()) -> i32 {
    unsafe { DCPU32_GRE_INITIALIZE(slot) }
}

#[link_section = ".text.os2.100"]
#[no_mangle]
/// # Safety
/// The slot must point to an initialized, exclusively borrowed native allocation slot
/// from the GPI loader in this build. A null slot is rejected.
pub unsafe extern "C" fn SSALLOCSEG(out: *mut (), bytes: u16, flags: u16) -> u32 {
    unsafe { allocate_segment(out, 0, bytes, 0, flags) }
}

#[link_section = ".text.os2.101"]
#[no_mangle]
/// # Safety
/// The slot must point to an initialized, exclusively borrowed native allocation slot
/// from the GPI loader in this build. A null slot is rejected.
pub unsafe extern "C" fn SSALLOCHUGE(
    out: *mut (), full: u16, partial: u16, maximum: u16, flags: u16,
) -> u32 {
    unsafe { allocate_segment(out, full, partial, maximum, flags) }
}

#[inline]
unsafe fn allocate_segment(
    out: *mut (), full: u16, partial: u16, maximum: u16, flags: u16,
) -> u32 {
    let Some(bytes) = segment_memory::allocation_size(full, partial, maximum, flags) else {
        return segment_memory::ERROR_INVALID_PARAMETER;
    };
    unsafe { DCPU32_GPI_SEGMENT_MEMORY(out, bytes) }
}

#[link_section = ".text.os2.102"]
#[no_mangle]
/// # Safety
/// The slot must point to an initialized, exclusively borrowed native allocation slot
/// from the GPI loader in this build. A null slot is rejected.
pub unsafe extern "C" fn SSFREESEG(slot: *mut ()) -> u32 {
    unsafe { DCPU32_GPI_SEGMENT_MEMORY(slot, 0) }
}

#[link_section = ".text.os2.103"]
#[no_mangle]
/// # Safety
/// The registration slot must be the exclusive native PMGRE registration
/// slot from this build. No references into this process's segments may be live.
pub unsafe extern "C" fn SSFLUSHSEGS(registration: *mut (), flags: u16) -> u32 {
    unsafe { DCPU32_GPI_FLUSH_SEGMENTS(registration, flags) }
}

#[link_section = ".text.os2.104"]
#[no_mangle]
pub extern "C" fn SSSERVER(target: u32) -> u32 {
    unsafe { DCPU32_GPI_GIVE_SEGMENTS(target) }
}

#[link_section = ".text.os2.30"]
#[no_mangle]
pub extern "C" fn GETDRIVERINFO(caller: Option<&NativeDc<'_>>, target: Option<&DriverInfoTarget<'_, '_>>) -> u32 {
    let (Some(caller), Some(target)) = (caller, target) else { return u32::MAX; };
    unsafe { DCPU32_GPI_DRIVER_INFO(caller, target, None) }
}

#[link_section = ".text.os2.31"]
#[no_mangle]
pub extern "C" fn SETDRIVERINFO(
    caller: Option<&NativeDc<'_>>, target: Option<&DriverInfoTarget<'_, '_>>, value: u32,
) -> u32 {
    let (Some(caller), Some(target)) = (caller, target) else { return u32::MAX; };
    unsafe { DCPU32_GPI_DRIVER_INFO(caller, target, Some(value)) }
}

#[link_section = ".text.os2.32"]
#[no_mangle]
pub extern "C" fn POSTDEVICEMODES(request: Option<&mut dcpu32_gpi::device::DeviceModes<'_>>) -> i32 {
    match request {
        Some(request) => unsafe { DCPU32_GPI_DEVICE_MODES(request) },
        None => dcpu32_gpi::device::DPDM_ERROR,
    }
}

#[link_section = ".text.os2.12"]
#[no_mangle]
pub extern "C" fn GREENTRY2(dc: Option<&NativeDc<'_>>, selector: u32) -> i32 {
    if selector == 0x020a && dc.is_some_and(|dc| unsafe { DCPU32_GPI_QUERY_DC_LIFECYCLE(dc) } != -1) {
        return 0;
    }
    pmgre::gre_entry2(None, selector)
}

/// # Safety
/// The argument array must hold count readable native words. Each pointer
/// has the same lifetime, alignment and access requirements as in the
/// GREENTRY2–GREENTRY10 call for the supplied selector. Count excludes selector.
#[link_section = ".text.os2.3"]
#[no_mangle]
pub unsafe extern "C" fn INNERGREENTRY(selector: u32, arguments: *const *mut (), count: u32) -> i32 {
    use dcpu32_gpi::pmgre::*;

    if count == 0 || count > 9 || arguments.is_null() || !arguments.is_aligned() {
        return -1;
    }
    let args = unsafe { core::slice::from_raw_parts(arguments, count as usize) };
    match (selector, args) {
        (0x020a | 0x420a, [_]) => GREENTRY2(None, 0x420a),
        (LOAD_FONTS | UNLOAD_FONTS | LOAD_PUBLIC_FONTS | UNLOAD_PUBLIC_FONTS | DELETE_BITMAP | QUERY_DRAW_CONTROL | QUERY_CODE_PAGE
            | QUERY_CLIP_REGION | ERASE | CLOSE_FIGURE | REALIZE_COLOR_TABLE | UNREALIZE_COLOR_TABLE | SAVE_PS,
            [handle, argument]) => unsafe { GREENTRY3(*handle, *argument, selector) },
        (QUERY_DC_DATA | QUERY_BITMAP_HANDLE | POINT_VISIBLE | RECT_VISIBLE | POINT_ARC | SET_BITMAP_DIMENSION
            | QUERY_BITMAP_DIMENSION | QUERY_BITMAP_PARAMETERS | RESTORE_PS | DELETE_SET_ID | QUERY_NUMBER_SET_IDS
            | QUERY_MODEL_MATRIX | QUERY_DEFAULT_VIEW_MATRIX | BEGIN_AREA | END_AREA | BEGIN_PATH | END_PATH
            | RESET_BOUNDS | SET_VIEWING_LIMITS | DESTROY_REGION | PAINT_REGION | QUERY_CLIP_BOX
            | INTERSECT_CLIP_RECTANGLE | EXCLUDE_CLIP_RECTANGLE | OFFSET_CLIP_REGION | SET_BITMAP | SET_CODE_PAGE
            | QUERY_GRAPHICS_FIELD | SET_GRAPHICS_FIELD | QUERY_VIEWING_LIMITS | QUERY_PAGE_VIEWPORT | QUERY_PS
            | MOVE | QUERY_PEL | SET_PEL | FILL_ARC | FRAME_ARC | FRAME_FILL_ARC | FILL_BOX | FRAME_BOX
            | FRAME_FILL_BOX | SET_ARC_PARAMS,
            [handle, argument, reserved]) => unsafe { GREENTRY4(*handle, *argument, reserved.addr() as u32, selector) },
        (SET_DC_DATA | QUERY_COLOR_DATA | QUERY_NEAREST_COLOR | QUERY_COLOR_INDEX | QUERY_RGB_COLOR
            | QUERY_FONT_FILE_DESCRIPTIONS | SET_BITMAP_ID | SET_CLIP_REGION | CREATE_REGION | EQUAL_REGION
            | POINT_IN_REGION | RECT_IN_REGION | QUERY_REGION_BOX | OFFSET_REGION | QUERY_FONT_METRICS
            | QUERY_KERNING_PAIRS | CHAR_STRING | SET_CLIP_PATH | FILL_PATH | MODIFY_PATH | STROKE_PATH
            | SET_MODEL_MATRIX | SET_PAGE_VIEWPORT | SET_DRAW_CONTROL | QUERY_DEVICE_BITMAP_FORMATS
            | QUERY_BOUNDS | POLY_LINE | POLY_SPLINE | POLY_MARKER | POLY_FILLET,
            [handle, argument, count, reserved]) => unsafe {
                GREENTRY5(*handle, *argument, count.addr() as i32, reserved.addr() as u32, selector)
            },
        (POLY_FILLET_SHARP | QUERY_DEVICE_CAPS | QUERY_HARDCOPY_CAPS | QUERY_ATTRS | SET_REGION
            | CREATE_LOG_FONT | QUERY_WIDTH_TABLE | IMAGE | SET_PS | SET_ATTRIBUTE,
            [handle, parameter, argument, mode, reserved]) => unsafe {
                GREENTRY6(*handle, parameter.addr() as u32, *argument, mode.addr() as u32, reserved.addr() as u32, selector)
            },
        (QUERY_LOG_COLOR_TABLE | QUERY_REAL_COLORS | SET_ATTRS | CONVERT_POINTS | COMBINE_REGION
            | QUERY_REGION_RECTS | QUERY_TEXT_BOX | CREATE_BITMAP | PARTIAL_ARC,
            [handle, primitive, defaults, mask, argument, reserved]) => unsafe {
                GREENTRY7(*handle, primitive.addr() as u32, defaults.addr() as u32, mask.addr() as u32,
                    *argument, reserved.addr() as u32, selector)
            },
        (DEVICE_ESCAPE | QUERY_DEVICE_NAMES | CREATE_LOG_COLOR_TABLE | QUERY_SET_IDS | QUERY_FONTS
            | QUERY_BITMAP_BITS | SET_BITMAP_BITS,
            [handle, bitmap, start, count, request, first, second]) => unsafe {
                GREENTRY8(*handle, bitmap.addr() as u32, start.addr() as i32, count.addr() as i32, *request,
                    first.addr() as u32, second.addr() as u32, selector)
            },
        (BIT_BLT | QUERY_TEXT_POSITIONS, [handle, argument, count, points, rop, options, first, second]) => {
            let Some(ps) = (unsafe { handle.cast::<Gpi<'_>>().as_mut() }) else { return 0; };
            unsafe {
                GREENTRY9(ps, *argument, count.addr() as i32, points.cast(), rop.addr() as i32,
                    options.addr() as u32, first.addr() as u32, second.addr() as u32, selector)
            }
        }
        (CHAR_STRING_POS, [handle, text, a, b, c, d, e, f, g]) => {
            let Some(ps) = (unsafe { handle.cast::<Gpi<'_>>().as_mut() }) else { return 0; };
            unsafe {
                GREENTRY10(ps, *text, a.addr() as u32, b.addr() as u32, c.addr() as u32, d.addr() as u32,
                    e.addr() as u32, f.addr() as u32, g.addr() as u32, selector)
            }
        }
        _ => -1,
    }
}

/// # Safety
/// The PS must be readable for queries and exclusively borrowed for drawing, SAVE_PS and palette realization.
/// DELETE_BITMAP takes an exclusive bitmap slot in place of the PS.
/// LOAD_FONTS and UNLOAD_FONTS take an exclusive PS and an exclusive font request or slot.
/// The public-font selectors take an exclusive PublicFontRequest and a null handle.
#[link_section = ".text.os2.13"]
#[no_mangle]
pub unsafe extern "C" fn GREENTRY3(handle: *mut (), argument: *mut (), selector: u32) -> i32 {
    if matches!(selector, pmgre::LOAD_PUBLIC_FONTS | pmgre::UNLOAD_PUBLIC_FONTS) {
        if !handle.is_null() || argument.is_null() { return 0; }
        return unsafe { DCPU32_GPI_PUBLIC_FONTS(&mut *argument.cast::<PublicFontRequest<'_>>(), selector) };
    }
    if matches!(selector, pmgre::LOAD_FONTS | pmgre::UNLOAD_FONTS) {
        if handle.is_null() || argument.is_null() { return 0; }
        let ps = unsafe { &mut *handle.cast::<Gpi<'_>>() };
        return if selector == pmgre::LOAD_FONTS {
            unsafe { DCPU32_GPI_LOAD_FONTS(ps, &mut *argument.cast::<LoadFonts<'_, '_>>()) }
        } else {
            unsafe { DCPU32_GPI_UNLOAD_FONTS(ps, &mut *argument.cast::<Option<&[ImageFont<'_>]>>()) }
        };
    }
    if !argument.is_null() || handle.is_null() {
        return if matches!(selector, pmgre::ERASE | pmgre::CLOSE_FIGURE | pmgre::QUERY_CODE_PAGE
            | pmgre::DELETE_BITMAP | pmgre::SAVE_PS | pmgre::REALIZE_COLOR_TABLE
            | pmgre::UNREALIZE_COLOR_TABLE) { 0 } else { -1 };
    }
    let ps = handle.cast::<Gpi<'_>>();
    match selector {
        pmgre::DELETE_BITMAP => {
            let slot = unsafe { &mut *handle.cast::<Option<Bitmap<'_>>>() };
            pmgre::gre_entry3_delete_bitmap(slot, 0, selector).unwrap_or(0)
        }
        pmgre::QUERY_DRAW_CONTROL => unsafe { (*ps).draw_control_bits() },
        pmgre::QUERY_CODE_PAGE => unsafe { i32::from((*ps).query_cp()) },
        pmgre::QUERY_CLIP_REGION => unsafe {
            (*ps).clip_region_handle().map_or(0, |region| core::ptr::from_ref(region).addr() as i32)
        },
        pmgre::ERASE | pmgre::CLOSE_FIGURE | pmgre::REALIZE_COLOR_TABLE | pmgre::UNREALIZE_COLOR_TABLE =>
            unsafe { DCPU32_GPI_SIMPLE_DRAW(&mut *ps, selector) },
        pmgre::SAVE_PS => unsafe { DCPU32_GPI_PS_STACK(&mut *ps, 0, selector) },
        _ => -1,
    }
}

unsafe extern "C" {
    static DCPU32_GPI_PAGE: extern "C" fn(&mut Gpi<'_>, u32, i32, i32) -> i32;
    static DCPU32_GPI_CAPS: unsafe extern "C" fn(&dcpu32_gpi::device::DeviceCaps, i32, *mut i32, i32) -> i32;
    static DCPU32_GPI_COLOR: extern "C" fn(&mut Gpi<'_>, u32, i32, u32) -> i32;
    static DCPU32_GPI_IMAGE: extern "C" fn(&mut Gpi<'_>, &ImageBits<'_>) -> i32;
    static DCPU32_GPI_FONT_QUERY: extern "C" fn(&Gpi<'_>, &mut FontQuery<'_>, u32) -> i32;
    static DCPU32_GPI_CREATE_LOG_FONT: extern "C" fn(&mut Gpi<'_>, i32, &LogicalFont<'_>) -> i32;
    static DCPU32_GPI_QUERY_ATTRS: extern "C" fn(&Gpi<'_>, u32, u32, &mut AttributeOutput<'_>) -> i32;
    static DCPU32_GPI_REGION: extern "C" fn(&mut Gpi<'_>, &mut RegionOperation<'_>, u32) -> i32;
    static DCPU32_GPI_CLIP_EDIT: for<'a> extern "C" fn(&mut Gpi<'a>, &ClipRegionEdit<'a>) -> i32;
    static DCPU32_GPI_CLIP_SELECT: for<'a> extern "C" fn(&mut Gpi<'a>, &mut ClipSelection<'a>) -> i32;
}

/// # Safety
/// argument is null or identifies an exclusive RegionOperation.
#[inline]
unsafe fn region(ps: &mut Gpi<'_>, argument: *mut (), selector: u32) -> i32 {
    let Some(op) = (unsafe { argument.cast::<RegionOperation<'_>>().as_mut() }) else { return 0; };
    unsafe { DCPU32_GPI_REGION(ps, op, selector) }
}

/// # Safety
/// QUERY_DEVICE_CAPS reads DeviceCaps and writes count LONG values through argument.
/// QUERY_HARDCOPY_CAPS reads DeviceCaps and uses argument as the form buffer.
/// SET_ATTRIBUTE and SET_PS take an exclusive Gpi and scalars in the argument slots.
/// IMAGE takes an exclusive Gpi and a readable ImageBits.
/// QUERY_WIDTH_TABLE takes an exclusive FontQuery containing the output slice.
/// CREATE_LOG_FONT takes a readable LogicalFont and its identifier in parameter.
/// QUERY_ATTRS takes a readable PS and an exclusive output bundle.
/// SET_REGION takes an exclusive RegionOperation and zero parameter and mode.
/// POLY_FILLET_SHARP takes parameter POINTL values and parameter / 2 FIXED values.
#[link_section = ".text.os2.16"]
#[no_mangle]
pub unsafe extern "C" fn GREENTRY6(
    handle: *mut (), parameter: u32, argument: *mut (), mode: u32, reserved: u32, selector: u32,
) -> i32 {
    if reserved != 0 || handle.is_null() {
        return if matches!(selector, pmgre::QUERY_ATTRS | pmgre::QUERY_HARDCOPY_CAPS) { -1 } else { 0 };
    }
    if selector == pmgre::POLY_FILLET_SHARP {
        let ps = unsafe { &mut *handle.cast::<Gpi<'_>>() };
        let sharpness = core::ptr::with_exposed_provenance(mode as usize);
        return unsafe { DCPU32_GPI_FILLET_SHARP(ps, argument.cast(), parameter as i32, sharpness) };
    }
    if selector == pmgre::QUERY_DEVICE_CAPS {
        let dc = unsafe { &*handle.cast::<dcpu32_gpi::device::DeviceCaps>() };
        return unsafe { DCPU32_GPI_CAPS(dc, parameter as i32, argument.cast(), mode as i32) };
    }
    if selector == pmgre::QUERY_HARDCOPY_CAPS {
        let dc = unsafe { &*handle.cast::<dcpu32_gpi::device::DeviceCaps>() };
        return dc.query_hardcopy_caps(parameter as i32, mode as i32, !argument.is_null()).unwrap_or(-1);
    }
    if selector == pmgre::QUERY_ATTRS {
        let Some(bundle) = (unsafe { argument.cast::<AttributeOutput<'_>>().as_mut() }) else { return -1; };
        let ps = unsafe { &*handle.cast::<Gpi<'_>>() };
        return unsafe { DCPU32_GPI_QUERY_ATTRS(ps, parameter, mode, bundle) };
    }
    let ps = unsafe { &mut *handle.cast::<Gpi<'_>>() };
    if selector == pmgre::SET_REGION {
        if parameter != 0 || mode != 0 { return 0; }
        return unsafe { region(ps, argument, selector) };
    }
    if selector == pmgre::CREATE_LOG_FONT {
        if mode != 0 { return 0; }
        let Some(font) = (unsafe { argument.cast::<LogicalFont<'_>>().as_ref() }) else { return 0; };
        return unsafe { DCPU32_GPI_CREATE_LOG_FONT(ps, parameter as i32, font) };
    }
    if selector == pmgre::QUERY_WIDTH_TABLE {
        if parameter != 0 || mode != 0 { return 0; }
        let Some(query) = (unsafe { argument.cast::<FontQuery<'_>>().as_mut() }) else { return 0; };
        return unsafe { DCPU32_GPI_FONT_QUERY(ps, query, selector) };
    }
    if selector == pmgre::IMAGE {
        if parameter != 0 || mode != 0 || argument.is_null() { return 0; }
        return unsafe { DCPU32_GPI_IMAGE(ps, &*argument.cast::<ImageBits<'_>>()) };
    }
    if selector == pmgre::SET_PS {
        return unsafe { DCPU32_GPI_PAGE(ps, parameter, argument.addr() as i32, mode as i32) };
    }
    if selector != pmgre::SET_ATTRIBUTE { return 0; }
    let (attribute, value, default) = (parameter, argument.addr() as i32, mode);
    match attribute {
        1..=4 => unsafe { DCPU32_GPI_COLOR(ps, attribute, value, default) },
        _ => 0,
    }
}

unsafe extern "C" {
    static DCPU32_GPI_SET_MATRIX: unsafe extern "C" fn(
        &mut Gpi<'_>, *const i32, i32, u32, dcpu32_gpi::transform::Space,
    ) -> i32;
    static DCPU32_GPI_SET_RECT: extern "C" fn(&mut Gpi<'_>, Option<&dcpu32_gpi::Rect>, u32) -> i32;
    static DCPU32_GPI_FULL_ARC: extern "C" fn(&mut Gpi<'_>, i32, u32) -> i32;
    static DCPU32_GPI_CLIP_PATH: for<'a> extern "C" fn(
        &mut Gpi<'a>, i32, u32, Option<&'a mut dcpu32_gpi::path::ClipPath<'a>>,
    ) -> i32;
    static DCPU32_GPI_PATH: extern "C" fn(&mut Gpi<'_>, i32, i32, u32) -> i32;
    static DCPU32_GPI_SET_BITMAP: for<'a> extern "C" fn(&mut Gpi<'a>, &mut Option<Bitmap<'a>>) -> i32;
    static DCPU32_GPI_SET_ATTRS: extern "C" fn(&mut Gpi<'_>, u32, u32, u32, &AttributeInput<'_>) -> i32;
    static DCPU32_GPI_CONVERT: unsafe extern "C" fn(&Gpi<'_>, u32, u32, i32, *mut dcpu32_gpi::Point) -> i32;
    static DCPU32_GPI_CREATE_BITMAP: extern "C" fn(&Gpi<'_>, u32, &mut CreateBitmap<'_, '_>) -> i32;
    static DCPU32_GPI_BITMAP_SCANS: extern "C" fn(&mut Gpi<'_>, u16, u16, &mut BitmapScans<'_>, u32) -> i32;
    static DCPU32_GPI_BIT_BLT: unsafe extern "C" fn(&mut Gpi<'_>, &mut BlitSource<'_, '_>, *const Point, i32, i32, u32) -> i32;
    static DCPU32_GPI_AREA_ATTR: extern "C" fn(
        &mut Gpi<'_>, &AreaBundle, u32, u32, Option<&mut dcpu32_gpi::segments::SegmentStore<'_>>,
    ) -> i32;
    static DCPU32_GPI_MARKER_SET: extern "C" fn(&mut Gpi<'_>, u8) -> i32;
    static DCPU32_GPI_CHAR_ATTR: unsafe extern "C" fn(&mut Gpi<'_>, u32, u32, *const u8) -> i32;
    static DCPU32_GPI_SET_ID: extern "C" fn(&mut Gpi<'_>, i32, u32) -> i32;
    static DCPU32_GPI_SET_IDS: extern "C" fn(&Gpi<'_>, &mut SetIds<'_>) -> i32;
    static DCPU32_GPI_FONT_LIST: extern "C" fn(&Gpi<'_>, &mut FontList<'_>) -> i32;
    static DCPU32_GPI_TEXT: extern "C" fn(&mut Gpi<'_>, &TextRun<'_>, u32) -> i32;
    static DCPU32_GPI_TEXT_BOX: extern "C" fn(&Gpi<'_>, &mut TextBox<'_>) -> i32;
    static DCPU32_GPI_TEXT_POSITIONS: extern "C" fn(&Gpi<'_>, Option<&Point>, &mut TextPositions<'_>) -> i32;
    static DCPU32_GPI_PARTIAL_ARC: extern "C" fn(&mut Gpi<'_>, &dcpu32_gpi::Point, i32, i32, i32) -> i32;
    static DCPU32_GPI_BOX: extern "C" fn(&mut Gpi<'_>, &[i32; 4], u32) -> i32;
    static DCPU32_GPI_PEL: extern "C" fn(&mut Gpi<'_>, &dcpu32_gpi::Point, u32) -> i32;
}

/// # Safety
/// A non-null argument must identify a readable POINTL for MOVE, QUERY_PEL and SET_PEL,
/// or ARCPARAMS for SET_ARC_PARAMS. Box selectors take four readable LONG values.
/// Model and default view queries write a prefix of MATRIXLF. Rectangle selectors
/// read or write a RECTL according to the operation.
/// QUERY_PS requires a writable SIZEL. RESET_BOUNDS, SET_CODE_PAGE, path and area brackets,
/// and full arcs take scalar arguments.
/// The handle identifies an exclusively borrowed PS, except bitmap metadata selectors take a
/// shared bitmap. SET_BITMAP takes an exclusive bitmap slot with the same storage lifetime as
/// the PS. Bitmap dimension selectors use a SIZEL and QUERY_BITMAP_PARAMETERS writes 12 bytes.
/// DELETE_SET_ID and RESTORE_PS take a scalar identifier. QUERY_NUMBER_SET_IDS takes a zero argument.
/// DESTROY_REGION, PAINT_REGION and QUERY_CLIP_BOX take an exclusive RegionOperation.
/// Clip edits take a ClipRegionEdit with storage that outlives PS selections and saved states.
/// POINT_VISIBLE and RECT_VISIBLE take a shared PS and a readable POINTL or RECTL.
/// QUERY_BITMAP_HANDLE takes a shared PS and an integer local identifier.
/// QUERY_DC_DATA takes a shared NativeDc and the lifecycle slot index.
#[link_section = ".text.os2.14"]
#[no_mangle]
pub unsafe extern "C" fn GREENTRY4(
    handle: *mut (), argument: *mut (), reserved: u32, selector: u32,
) -> i32 {
    if selector == pmgre::QUERY_DC_DATA {
        if reserved != 0 || argument.addr() != pmgre::DC_LIFECYCLE_SLOT as usize { return -1; }
        return unsafe { handle.cast::<NativeDc<'_>>().as_ref() }
            .map_or(-1, |dc| unsafe { DCPU32_GPI_QUERY_DC_LIFECYCLE(dc) });
    }
    if handle.is_null() { return if selector == pmgre::QUERY_PEL { -1 } else { 0 }; }
    if selector == pmgre::QUERY_BITMAP_HANDLE {
        if reserved != 0 { return 0; }
        let ps = unsafe { &*handle.cast::<Gpi<'_>>() };
        return unsafe { DCPU32_GPI_QUERY_BITMAP_HANDLE(ps, argument.addr() as i32) };
    }
    if matches!(selector, pmgre::POINT_VISIBLE | pmgre::RECT_VISIBLE) {
        if reserved != 0 { return 0; }
        let ps = unsafe { &*handle.cast::<Gpi<'_>>() };
        return unsafe { DCPU32_GPI_VISIBILITY(ps, argument, selector) };
    }
    if selector == pmgre::POINT_ARC {
        let points = argument.cast::<[Point; 2]>();
        if reserved != 0 || points.is_null() || !points.is_aligned() { return 0; }
        return unsafe { DCPU32_GPI_POINT_ARC(&mut *handle.cast::<Gpi<'_>>(), &*points) };
    }
    if matches!(selector, pmgre::SET_BITMAP_DIMENSION | pmgre::QUERY_BITMAP_DIMENSION | pmgre::QUERY_BITMAP_PARAMETERS) {
        if reserved != 0 || argument.is_null() { return 0; }
        let bitmap = unsafe { &*handle.cast::<Bitmap<'_>>() };
        match selector {
            pmgre::SET_BITMAP_DIMENSION => {
                let size = unsafe { argument.cast::<Point>().read() };
                bitmap.set_dimension(size.x, size.y);
            }
            pmgre::QUERY_BITMAP_DIMENSION => {
                let (width, height) = bitmap.dimension();
                unsafe { argument.cast::<Point>().write(Point::new(width, height)) };
            }
            _ => {
                let info = bitmap.parameters();
                unsafe { argument.cast::<[u16; 6]>().write_unaligned([12, 0, info.width, info.height, 1, info.bits]) };
            }
        }
        return 1;
    }
    let ps = unsafe { &mut *handle.cast::<Gpi<'_>>() };
    if selector == pmgre::RESTORE_PS {
        if reserved != 0 { return 0; }
        return unsafe { DCPU32_GPI_PS_STACK(ps, argument.addr() as i32, selector) };
    }
    if matches!(selector, pmgre::DELETE_SET_ID | pmgre::QUERY_NUMBER_SET_IDS) {
        if reserved != 0 { return if selector == pmgre::QUERY_NUMBER_SET_IDS { -1 } else { 0 }; }
        return unsafe { DCPU32_GPI_SET_ID(ps, argument.addr() as i32, selector) };
    }
    if matches!(selector, pmgre::QUERY_MODEL_MATRIX | pmgre::QUERY_DEFAULT_VIEW_MATRIX) {
        // PMGPI passes the requested prefix length in the native auxiliary slot.
        if reserved > 9 || (reserved != 0 && argument.is_null()) { return 0; }
        let matrix = if selector == pmgre::QUERY_MODEL_MATRIX {
            ps.model_transform()
        } else {
            ps.default_view()
        };
        for (index, value) in matrix.0.into_iter().take(reserved as usize).enumerate() {
            unsafe { argument.cast::<i32>().add(index).write(value) };
        }
        return 1;
    }
    if matches!(selector, pmgre::BEGIN_AREA | pmgre::END_AREA | pmgre::BEGIN_PATH | pmgre::END_PATH) {
        if reserved != 0 { return 0; }
        return unsafe { DCPU32_GPI_PATH(ps, argument.addr() as i32, 0, selector) };
    }
    if selector == pmgre::RESET_BOUNDS {
        return i32::from(argument.addr() == 1
            && pmgre::gre_entry4_reset_bounds(ps, 1, reserved, selector).is_ok());
    }
    if selector == pmgre::SET_VIEWING_LIMITS && reserved == 0 {
        return unsafe { DCPU32_GPI_SET_RECT(ps, argument.cast::<dcpu32_gpi::Rect>().as_ref(), selector) };
    }
    if reserved != 0 || argument.is_null() {
        return if selector == pmgre::QUERY_PEL { -1 } else { 0 };
    }
    match selector {
        pmgre::DESTROY_REGION | pmgre::PAINT_REGION | pmgre::QUERY_CLIP_BOX => unsafe { region(ps, argument, selector) },
        pmgre::INTERSECT_CLIP_RECTANGLE | pmgre::EXCLUDE_CLIP_RECTANGLE | pmgre::OFFSET_CLIP_REGION => {
            let request = unsafe { &*argument.cast::<ClipRegionEdit<'_>>() };
            if !matches!((selector, &request.edit),
                (pmgre::INTERSECT_CLIP_RECTANGLE, ClipEdit::Intersect(_))
                | (pmgre::EXCLUDE_CLIP_RECTANGLE, ClipEdit::Exclude(_))
                | (pmgre::OFFSET_CLIP_REGION, ClipEdit::Offset(_)))
            {
                return 0;
            }
            unsafe { DCPU32_GPI_CLIP_EDIT(ps, request) }
        }
        pmgre::SET_BITMAP => {
            let slot = unsafe { &mut *argument.cast::<Option<Bitmap<'_>>>() };
            unsafe { DCPU32_GPI_SET_BITMAP(ps, slot) }
        }
        pmgre::SET_CODE_PAGE => u16::try_from(argument.addr()).ok().map_or(0, |page| {
            unsafe { DCPU32_GPI_SET_CODE_PAGE(ps, page) }
        }),
        pmgre::QUERY_GRAPHICS_FIELD => {
            unsafe { argument.cast::<dcpu32_gpi::Rect>().write(ps.graphics_field()) };
            1
        }
        pmgre::SET_GRAPHICS_FIELD => {
            let field = unsafe { &*argument.cast::<dcpu32_gpi::Rect>() };
            unsafe { DCPU32_GPI_SET_RECT(ps, Some(field), selector) }
        }
        pmgre::QUERY_VIEWING_LIMITS => {
            let limits = ps.viewing_limits().unwrap_or(pmgre::UNBOUNDED_VIEWING_LIMITS);
            unsafe { argument.cast::<dcpu32_gpi::Rect>().write(limits) };
            1
        }
        pmgre::QUERY_PAGE_VIEWPORT => {
            unsafe { argument.cast::<dcpu32_gpi::Rect>().write(ps.page_viewport()) };
            1
        }
        pmgre::QUERY_PS => {
            let size = unsafe { &mut *argument.cast::<dcpu32_gpi::Point>() };
            pmgre::gre_entry4_query_ps(ps, size, reserved, selector).unwrap_or(0) as i32
        }
        pmgre::MOVE | pmgre::QUERY_PEL | pmgre::SET_PEL => {
            let at = unsafe { &*argument.cast::<dcpu32_gpi::Point>() };
            unsafe { DCPU32_GPI_PEL(ps, at, selector) }
        }
        pmgre::FILL_ARC | pmgre::FRAME_ARC | pmgre::FRAME_FILL_ARC => {
            unsafe { DCPU32_GPI_FULL_ARC(ps, argument.addr() as i32, selector) }
        }
        pmgre::FILL_BOX | pmgre::FRAME_BOX | pmgre::FRAME_FILL_BOX => {
            unsafe { DCPU32_GPI_BOX(ps, &*argument.cast::<[i32; 4]>(), selector) }
        }
        pmgre::SET_ARC_PARAMS => {
            unsafe { DCPU32_GPI_ARC_PARAMS(ps, &*argument.cast::<dcpu32_gpi::arc::ArcParams>()) }
        }
        _ => 0,
    }
}

/// # Safety
/// The argument must identify a readable POINTL for PARTIAL_ARC or the bundle for 0x4218.
/// CONVERT_POINTS takes a writable POINTL array with its element count in mask.
/// CREATE_BITMAP takes an exclusive CreateBitmap request and options in primitive.
/// QUERY_TEXT_BOX takes an exclusive TextBox containing the output points.
/// For a character attribute, the field selected by mask must be readable unless defaulted.
/// SET_ATTRS with SIZED_ATTRIBUTE_BUNDLE takes a readable AttributeInput.
/// COMBINE_REGION and QUERY_REGION_RECTS take an exclusive RegionOperation.
/// Color table queries take a shared PS and mask writable LONG values; other selectors
/// take an exclusively borrowed PS.
#[link_section = ".text.os2.17"]
#[no_mangle]
pub unsafe extern "C" fn GREENTRY7(
    handle: *mut (), primitive: u32, defaults: u32, mask: u32,
    argument: *const (), reserved: u32, selector: u32,
) -> i32 {
    use dcpu32_gpi::marker::{BOX_MASK, SET_MASK, SYMBOL_MASK};
    if matches!(selector, pmgre::QUERY_LOG_COLOR_TABLE | pmgre::QUERY_REAL_COLORS) {
        if reserved != 0 { return -1; }
        let Some(ps) = (unsafe { handle.cast::<Gpi<'_>>().as_ref() }) else { return -1; };
        return unsafe {
            DCPU32_GPI_QUERY_COLOR_TABLE(ps, primitive, defaults as i32, mask as i32,
                argument.cast_mut().cast(), selector)
        };
    }
    let Some(ps) = (unsafe { handle.cast::<Gpi<'_>>().as_mut() }) else { return 0; };
    if selector == pmgre::SET_ATTRS && reserved == pmgre::SIZED_ATTRIBUTE_BUNDLE {
        let Some(bundle) = (unsafe { argument.cast::<AttributeInput<'_>>().as_ref() }) else { return 0; };
        return unsafe { DCPU32_GPI_SET_ATTRS(ps, primitive, defaults, mask, bundle) };
    }
    if reserved != 0 { return 0; }
    if selector == pmgre::CONVERT_POINTS {
        return unsafe { DCPU32_GPI_CONVERT(ps, primitive, defaults, mask as i32, argument.cast_mut().cast()) };
    }
    if argument.is_null() { return 0; }
    if matches!(selector, pmgre::COMBINE_REGION | pmgre::QUERY_REGION_RECTS) {
        if primitive != 0 || defaults != 0 || mask != 0 { return 0; }
        return unsafe { region(ps, argument.cast_mut(), selector) };
    }
    if selector == pmgre::QUERY_TEXT_BOX {
        if primitive != 0 || defaults != 0 || mask != 0 { return 0; }
        return unsafe { DCPU32_GPI_TEXT_BOX(ps, &mut *argument.cast_mut().cast::<TextBox<'_>>()) };
    }
    if selector == pmgre::CREATE_BITMAP {
        if defaults != 0 || mask != 0 { return 0; }
        let request = unsafe { &mut *argument.cast_mut().cast::<CreateBitmap<'_, '_>>() };
        return unsafe { DCPU32_GPI_CREATE_BITMAP(ps, primitive, request) };
    }
    if selector == pmgre::PARTIAL_ARC {
        let center = unsafe { &*argument.cast::<dcpu32_gpi::Point>() };
        return unsafe { DCPU32_GPI_PARTIAL_ARC(ps, center, primitive as i32, defaults as i32, mask as i32) };
    }
    if selector == 0x4218 && primitive == 1 {
        let bytes = unsafe { &*argument.cast::<[u8; 26]>() };
        return unsafe { DCPU32_GPI_SET_ATTRS(ps, primitive, defaults, mask, &AttributeInput { bytes }) };
    }
    if selector == 0x4218 && primitive == 2 {
        return unsafe { DCPU32_GPI_CHAR_ATTR(ps, defaults, mask, argument.cast()) };
    }
    if selector == 0x4218 && primitive == 4 {
        let bundle = unsafe { &*argument.cast::<AreaBundle>() };
        return unsafe { DCPU32_GPI_AREA_ATTR(ps, bundle, mask, defaults, None) };
    }
    if primitive != 3 || selector != 0x4218 { return 0; }
    let bundle = unsafe { &*argument.cast::<dcpu32_gpi::marker::MarkerBundle>() };
    match (mask, defaults) {
        (SET_MASK, SET_MASK) => unsafe { DCPU32_GPI_MARKER_SET(ps, 0) },
        (SET_MASK, 0) => {
            let Ok(set) = u8::try_from(bundle.set) else { return 0; };
            unsafe { DCPU32_GPI_MARKER_SET(ps, set) }
        }
        (SYMBOL_MASK, SYMBOL_MASK) => unsafe { DCPU32_GPI_MARKER_SYMBOL(ps, 0) },
        (SYMBOL_MASK, 0) => {
            let Ok(symbol) = u8::try_from(bundle.symbol) else { return 0 };
            unsafe { DCPU32_GPI_MARKER_SYMBOL(ps, symbol) }
        }
        (BOX_MASK, 0) => unsafe { DCPU32_GPI_MARKER_BOX(ps, &bundle.cell, None) },
        _ => 0,
    }
}

/// # Safety
/// QUERY_DEVICE_NAMES takes a null PS and an exclusive native DeviceNames request.
/// DEVICE_ESCAPE takes a native HDC and an exclusive native DeviceEscape request.
/// Other supported selectors require an exclusive presentation space.
/// For a bitmap transfer, scans must identify an exclusive native BitmapScans request.
/// QUERY_SET_IDS and QUERY_FONTS take exclusive SetIds and FontList respectively.
/// CREATE_LOG_COLOR_TABLE takes options, format, start, a readable LONG array, and its
/// element count in the first auxiliary slot.
#[link_section = ".text.os2.18"]
#[no_mangle]
pub unsafe extern "C" fn GREENTRY8(
    ps: *mut (), bitmap: u32, start: i32, count: i32, request: *mut (),
    reserved1: u32, reserved2: u32, selector: u32,
) -> i32 {
    if selector == pmgre::DEVICE_ESCAPE {
        use dcpu32_gpi::device::{DeviceEscape, NativeDc};
        if start != 0 || count != 0 || reserved1 != 0 || reserved2 != 0 {
            return -1;
        }
        let (Some(hdc), Some(request)) =
            (unsafe { ps.cast::<NativeDc<'_>>().as_ref() }, unsafe { request.cast::<DeviceEscape<'_, '_>>().as_mut() })
        else { return -1; };
        return unsafe { DCPU32_GPI_DC_ESCAPE(hdc, bitmap as i32, request) };
    }
    if selector == pmgre::QUERY_DEVICE_NAMES {
        if !ps.is_null() || bitmap != 0 || start != 0 || count != 0 || reserved1 != 0 || reserved2 != 0 {
            return 0;
        }
        let Some(request) = (unsafe { request.cast::<dcpu32_gpi::device::DeviceNames<'_>>().as_mut() })
            else { return 0; };
        return unsafe { DCPU32_GPI_DEVICE_NAMES(request) };
    }
    let Some(ps) = (unsafe { ps.cast::<Gpi<'_>>().as_mut() }) else { return 0; };
    if selector == pmgre::CREATE_LOG_COLOR_TABLE {
        if reserved2 != 0 { return 0; }
        return unsafe { DCPU32_GPI_CREATE_COLOR_TABLE(ps, bitmap, start, count,
            reserved1 as i32, request.cast()) };
    }
    if matches!(selector, pmgre::QUERY_SET_IDS | pmgre::QUERY_FONTS) {
        let error = if selector == pmgre::QUERY_FONTS { -1 } else { 0 };
        if bitmap != 0 || start != 0 || count != 0 || reserved1 != 0 || reserved2 != 0 || request.is_null() {
            return error;
        }
        return if selector == pmgre::QUERY_FONTS {
            unsafe { DCPU32_GPI_FONT_LIST(ps, &mut *request.cast::<FontList<'_>>()) }
        } else {
            unsafe { DCPU32_GPI_SET_IDS(ps, &mut *request.cast::<SetIds<'_>>()) }
        };
    }
    if bitmap != 0 || reserved1 != 0 || reserved2 != 0 || count < 0 { return -1; }
    let Ok(start) = u16::try_from(start) else { return -1; };
    let Some(scans) = (unsafe { request.cast::<BitmapScans<'_>>().as_mut() }) else { return -1; };
    unsafe { DCPU32_GPI_BITMAP_SCANS(ps, start, count.min(i32::from(u16::MAX)) as u16, scans, selector) }
}

/// # Safety
/// BIT_BLT takes a native source, an exclusive PS, and count readable points.
/// QUERY_TEXT_POSITIONS takes an exclusive TextPositions and an optional readable start point.
#[link_section = ".text.os2.19"]
#[no_mangle]
pub unsafe extern "C" fn GREENTRY9(
    ps: &mut Gpi<'_>, argument: *mut (), count: i32, points: *const Point,
    rop: i32, options: u32, reserved1: u32, reserved2: u32, selector: u32,
) -> i32 {
    if reserved1 != 0 || reserved2 != 0 || argument.is_null() { return 0; }
    match selector {
        pmgre::BIT_BLT => {
            let source = unsafe { &mut *argument.cast::<BlitSource<'_, '_>>() };
            unsafe { DCPU32_GPI_BIT_BLT(ps, source, points, count, rop, options) }
        }
        pmgre::QUERY_TEXT_POSITIONS if count == 0 && rop == 0 && options == 0 => {
            let query = unsafe { &mut *argument.cast::<TextPositions<'_>>() };
            unsafe { DCPU32_GPI_TEXT_POSITIONS(ps, points.as_ref(), query) }
        }
        _ => 0,
    }
}

/// # Safety
/// CHAR_STRING_POS requires a readable TextRun and an exclusive PS.
#[link_section = ".text.os2.20"]
#[no_mangle]
pub unsafe extern "C" fn GREENTRY10(
    ps: &mut Gpi<'_>, text: *const (), reserved1: u32, reserved2: u32, reserved3: u32,
    reserved4: u32, reserved5: u32, reserved6: u32, reserved7: u32, selector: u32,
) -> i32 {
    if selector != pmgre::CHAR_STRING_POS
        || reserved1 | reserved2 | reserved3 | reserved4 | reserved5 | reserved6 | reserved7 != 0
    {
        return 0;
    }
    let Some(text) = (unsafe { text.cast::<TextRun<'_>>().as_ref() }) else { return 0; };
    unsafe { DCPU32_GPI_TEXT(ps, text, selector) }
}

unsafe extern "C" {
    static DCPU32_GPI_POINTS: unsafe extern "C" fn(&mut Gpi<'_>, *const dcpu32_gpi::Point, i32, u32) -> i32;
    static DCPU32_GPI_BITMAP_FORMATS: unsafe extern "C" fn(&Gpi<'_>, *mut i32, i32) -> i32;
    static DCPU32_GPI_FONT_DESCRIPTIONS: extern "C" fn(&mut FontDescriptions<'_>) -> i32;
}

/// # Safety
/// Point drawing requires a readable POINTL array. Path drawing takes scalar id and options.
/// SET_CLIP_PATH takes optional exclusive ClipPath storage that outlives selections and saved states.
/// SET_MODEL_MATRIX reads a prefix of MATRIXLF. SET_PAGE_VIEWPORT reads a RECTL.
/// QUERY_BOUNDS requires a writable RECTL and mode zero. SET_DRAW_CONTROL takes
/// scalar mask and value in the argument and count slots.
/// QUERY_DEVICE_BITMAP_FORMATS requires count writable LONG values for a positive even count.
/// CHAR_STRING takes a readable TextRun.
/// QUERY_FONT_METRICS and QUERY_KERNING_PAIRS take an exclusive FontQuery.
/// QUERY_FONT_FILE_DESCRIPTIONS takes an exclusive FontDescriptions in place of the PS.
/// Region creation and queries take an exclusive RegionOperation and count zero.
/// SET_CLIP_REGION takes an exclusive ClipSelection with the PS storage lifetime.
/// QUERY_COLOR_DATA takes a shared PS and count writable LONG values (at most three).
/// The other color queries take a shared PS, options in argument and a color value in count.
/// SET_BITMAP_ID takes an exclusive PS and a bitmap that outlives that PS's references.
/// SET_DC_DATA takes a shared NativeDc, the new flags in argument and the slot in count.
#[link_section = ".text.os2.15"]
#[no_mangle]
pub unsafe extern "C" fn GREENTRY5(
    handle: *mut (), argument: *mut (), count: i32, reserved: u32, selector: u32,
) -> i32 {
    if selector == pmgre::SET_DC_DATA {
        if reserved != 0 || count != pmgre::DC_LIFECYCLE_SLOT { return 0; }
        return unsafe { handle.cast::<NativeDc<'_>>().as_ref() }
            .map_or(0, |dc| unsafe { DCPU32_GPI_SET_DC_LIFECYCLE(dc, argument.addr() as u32) });
    }
    if matches!(selector, pmgre::QUERY_COLOR_DATA | pmgre::QUERY_NEAREST_COLOR
        | pmgre::QUERY_COLOR_INDEX | pmgre::QUERY_RGB_COLOR)
    {
        if reserved != 0 || handle.is_null() {
            return if selector == pmgre::QUERY_COLOR_DATA { 0 } else { -1 };
        }
        let ps = unsafe { &*handle.cast::<Gpi<'_>>() };
        return unsafe { DCPU32_GPI_QUERY_COLOR(ps, argument.cast(), count, selector) };
    }
    if selector == pmgre::QUERY_FONT_FILE_DESCRIPTIONS {
        if !argument.is_null() || count != 0 || reserved != 0 { return -1; }
        let Some(request) = (unsafe { handle.cast::<FontDescriptions<'_>>().as_mut() }) else { return -1; };
        return unsafe { DCPU32_GPI_FONT_DESCRIPTIONS(request) };
    }
    let Some(ps) = (unsafe { handle.cast::<Gpi<'_>>().as_mut() }) else { return 0; };
    if selector == pmgre::SET_BITMAP_ID {
        if reserved != 0 { return 0; }
        let Some(bitmap) = (unsafe { argument.cast::<Bitmap<'_>>().as_ref() }) else { return 0; };
        return unsafe { DCPU32_GPI_SET_BITMAP_ID(ps, bitmap, count) };
    }
    if selector == pmgre::SET_CLIP_REGION {
        if reserved != 0 || count != 0 { return 0; }
        let Some(selection) = (unsafe { argument.cast::<ClipSelection<'_>>().as_mut() }) else { return 0; };
        return unsafe { DCPU32_GPI_CLIP_SELECT(ps, selection) };
    }
    if matches!(selector, pmgre::CREATE_REGION | pmgre::EQUAL_REGION | pmgre::POINT_IN_REGION
        | pmgre::RECT_IN_REGION | pmgre::QUERY_REGION_BOX | pmgre::OFFSET_REGION)
    {
        if reserved != 0 || count != 0 { return 0; }
        return unsafe { region(ps, argument, selector) };
    }
    if matches!(selector, pmgre::QUERY_FONT_METRICS | pmgre::QUERY_KERNING_PAIRS) {
        if reserved != 0 || count != 0 { return 0; }
        let Some(query) = (unsafe { argument.cast::<FontQuery<'_>>().as_mut() }) else { return 0; };
        return unsafe { DCPU32_GPI_FONT_QUERY(ps, query, selector) };
    }
    if selector == pmgre::CHAR_STRING {
        if reserved != 0 || count != 0 { return 0; }
        let Some(text) = (unsafe { argument.cast::<TextRun<'_>>().as_ref() }) else { return 0; };
        return unsafe { DCPU32_GPI_TEXT(ps, text, selector) };
    }
    if selector == pmgre::SET_CLIP_PATH {
        let storage = unsafe { argument.cast::<dcpu32_gpi::path::ClipPath<'_>>().as_mut() };
        return unsafe { DCPU32_GPI_CLIP_PATH(ps, count, reserved, storage) };
    }
    if matches!(selector, pmgre::FILL_PATH | pmgre::MODIFY_PATH | pmgre::STROKE_PATH) {
        if reserved != 0 { return 0; }
        return unsafe { DCPU32_GPI_PATH(ps, argument.addr() as i32, count, selector) };
    }
    if selector == pmgre::SET_MODEL_MATRIX {
        // The native auxiliary slot carries the composition mode.
        return unsafe {
            DCPU32_GPI_SET_MATRIX(ps, argument.cast(), count, reserved, dcpu32_gpi::transform::Space::World)
        };
    }
    if selector == pmgre::SET_PAGE_VIEWPORT {
        if argument.is_null() || count != 0 || reserved != 0 { return 0; }
        let viewport = unsafe { &*argument.cast::<dcpu32_gpi::Rect>() };
        return unsafe { DCPU32_GPI_SET_RECT(ps, Some(viewport), selector) };
    }
    if selector == pmgre::SET_DRAW_CONTROL {
        return unsafe { DCPU32_GPI_DRAW_CONTROL(ps, argument.addr() as u32, count as u32, reserved) };
    }
    if selector == pmgre::QUERY_DEVICE_BITMAP_FORMATS {
        if reserved != 0 { return 0; }
        return unsafe { DCPU32_GPI_BITMAP_FORMATS(ps, argument.cast(), count) };
    }
    if selector == pmgre::QUERY_BOUNDS {
        if argument.is_null() {
            return 0;
        }
        let Ok(bounds) = pmgre::gre_entry5_query_bounds(ps, count as u32, reserved, selector) else {
            return 0;
        };
        unsafe { argument.cast::<dcpu32_gpi::Rect>().write(bounds) };
        return 1;
    }
    if reserved != 0 || !matches!(selector, pmgre::POLY_LINE | pmgre::POLY_SPLINE | pmgre::POLY_MARKER | pmgre::POLY_FILLET) {
        return 0;
    }
    unsafe { DCPU32_GPI_POINTS(ps, argument.cast(), count, selector) }
}
