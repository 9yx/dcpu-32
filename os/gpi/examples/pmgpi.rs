//! Native DCPU-32 PMGPI exports built alongside their presentation-space implementation.
#![no_std]
use dcpu32_gpi::{arc::ArcParams, bitmap::Bitmap, marker::{MarkerBundle, BOX_MASK, SYMBOL_MASK}, pmgre::{self, BitmapScans, BlitSource, CreateBitmap}, Gpi, GpiRequest, Point, Rect};
use dcpu32_gpi::{font::ImageFont, pmgre::{AreaBundle, AttributeInput, AttributeOutput, FontDescriptions, FontList, FontQuery, ImageBits, LoadFonts, LogicalFont, PublicFontRequest, SetIds, TextBox, TextPositions, TextRun}, segments::SegmentStore};
use dcpu32_gpi::{pmgre::{ClipRegionEdit, ClipSelection, RegionOperation, RegionRectQuery, RegionRects}, region::{ClipEdit, RegionHandle}};
use dcpu32_gpi::segments::{DrawMode, EditMode, ElementEdit, ElementStorage, GraphicsElement, PolylineStorage, SegmentAttr, SegmentChange, SegmentData, SegmentDraw};
use dcpu32_gpi::segments::{SegmentByteEdit, SegmentByteStorage, SegmentMoveData, SegmentWindow};
use core::ffi::c_char;
use dcpu32_gpi::metafile::{GraphicsDataReader, GraphicsDescriptorInfo, LogicalColorTableInfo, Metafile, MetafileFont, MetafileFonts, PlayMetafile};

unsafe extern "C" {
    static DCPU32_GPI_COMMENT: for<'a> unsafe extern "C" fn(&mut SegmentStore<'a>, usize, *const u8) -> i32;
    static DCPU32_GPI_SEGMENT_CHARACTERISTICS: for<'a> extern "C" fn(
        &Gpi<'_>, &mut SegmentStore<'a>, i32, &SegmentData<'_>, &mut SegmentByteStorage<'a>,
    ) -> i32;
    static DCPU32_GPI_LOAD_METAFILE: for<'a> unsafe extern "C" fn(
        *const c_char, *mut u8, i32, &mut Option<Metafile<'a>>,
    ) -> i32;
    static DCPU32_GPI_COPY_METAFILE: for<'a> unsafe extern "C" fn(
        &Option<Metafile<'_>>, *mut u8, i32, &mut Option<Metafile<'a>>,
    ) -> i32;
    static DCPU32_GPI_SAVE_METAFILE: unsafe extern "C" fn(&mut Option<Metafile<'_>>, *const c_char) -> i32;
    static DCPU32_GPI_OPEN_METAFILE: for<'a> extern "C" fn(
        &mut dcpu32_gpi::device::NativeDevice<'a, '_>, *const (), &mut dcpu32_gpi::device::MetafileOpen<'a, '_>,
    ) -> i32;
    static DCPU32_GPI_CLOSE_METAFILE: for<'a> extern "C" fn(
        &mut dcpu32_gpi::device::NativeDevice<'a, '_>, *const (), &mut Option<Metafile<'a>>,
    ) -> i32;
    static DCPU32_GPI_SET_METAFILE_RECORDING: extern "C" fn(
        &mut dcpu32_gpi::device::NativeDevice<'_, '_>, *const (), bool,
    ) -> i32;
    static DCPU32_GPI_PLAY_METAFILE: extern "C" fn(
        &mut Gpi<'_>, &mut SegmentStore<'_>, &Option<Metafile<'_>>, &mut PlayMetafile<'_, '_>,
    ) -> i32;
    static DCPU32_GPI_QUERY_METAFILE_BITS: unsafe extern "C" fn(&Option<Metafile<'_>>, i32, i32, *mut u8) -> i32;
    static DCPU32_GPI_SET_METAFILE_BITS: unsafe extern "C" fn(&mut Option<Metafile<'_>>, i32, i32, *const u8) -> i32;
    static DCPU32_GPI_GET_METAFILE_DESCRIPTION: unsafe extern "C" fn(&Option<Metafile<'_>>, *mut u8, &mut u16) -> i32;
    static DCPU32_GPI_GET_METAFILE_CODE_PAGE: extern "C" fn(&Option<Metafile<'_>>, &mut u32) -> i32;
    static DCPU32_GPI_GET_METAFILE_GDD: extern "C" fn(&Option<Metafile<'_>>, &mut GraphicsDescriptorInfo, &mut u16) -> i32;
    static DCPU32_GPI_CONVERT_GOCA_POLY: unsafe extern "C" fn(u16, *const u8, u16, *mut u8, u16) -> *mut u8;
    static DCPU32_GPI_METAFILE_READ_REQUEST: extern "C" fn(&Metafile<'_>, bool) -> i32;
    static DCPU32_GPI_START_REQUEST: for<'call, 'storage> extern "C" fn(
        &mut Option<GpiRequest<'call, 'storage>>, &'call mut Gpi<'storage>, &SegmentStore<'_>, u32,
    ) -> u32;
    static DCPU32_GPI_VECTOR_SYMBOL: unsafe extern "C" fn(&mut Gpi<'_>, *const u8, u32) -> i32;
    static DCPU32_GPI_GET_METAFILE_LCT: unsafe extern "C" fn(&Option<Metafile<'_>>, &mut LogicalColorTableInfo, u16, *mut i32) -> i32;
    static DCPU32_GPI_GET_FIRST_GRAPHICS_DATA: for<'a> unsafe extern "C" fn(
        &'a Option<Metafile<'_>>, &mut GraphicsDataReader<'a>, *mut u8, u16, &mut u16,
    ) -> i32;
    static DCPU32_GPI_GET_NEXT_GRAPHICS_DATA: unsafe extern "C" fn(
        &mut GraphicsDataReader<'_>, *mut u8, u16, &mut u16, &mut u16,
    ) -> i32;
    static DCPU32_GPI_GET_FIRST_METAFILE_FONT: for<'a> extern "C" fn(
        &'a Option<Metafile<'_>>, &mut MetafileFonts<'a>, &mut MetafileFont, &mut u16,
    ) -> i32;
    static DCPU32_GPI_GET_NEXT_METAFILE_FONT: extern "C" fn(
        &mut MetafileFonts<'_>, &mut MetafileFont, &mut u16,
    ) -> i32;
}

/// GOCA order descriptors indexed by opcode, from the OS/2 1.10 (4.99) format ABI.
#[link_section = ".rodata.os2.267"]
#[no_mangle]
pub static FMTORDERTABLE: [u8; 256] = [
    0x00, 0x82, 0x02, 0xc2, 0xc2, 0x82, 0x02, 0xc2, 0x81, 0xc1, 0x81, 0x01, 0x81, 0x81, 0x81, 0x01,
    0x82, 0x82, 0x82, 0x02, 0x82, 0x82, 0x82, 0x82, 0x81, 0x81, 0x81, 0x81, 0x81, 0x81, 0x01, 0x01,
    0x02, 0x82, 0x82, 0xc2, 0x82, 0x82, 0x82, 0x82, 0x81, 0x81, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01,
    0x82, 0x82, 0xc2, 0x82, 0x82, 0x82, 0x82, 0x82, 0x81, 0x81, 0x81, 0x81, 0x81, 0x01, 0xc1, 0xc1,
    0x02, 0x02, 0x02, 0xc2, 0x02, 0x82, 0x02, 0x02, 0xc1, 0x81, 0x81, 0x01, 0xc1, 0xc1, 0x81, 0x01,
    0x82, 0xc2, 0x82, 0x02, 0x82, 0x82, 0x82, 0x82, 0xc1, 0xc1, 0x81, 0x81, 0x81, 0x81, 0x01, 0x01,
    0x82, 0xc2, 0xc2, 0x02, 0xc2, 0xc2, 0xc2, 0x82, 0x81, 0xc1, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01,
    0x02, 0x02, 0x02, 0x02, 0xc2, 0xc2, 0x82, 0xc2, 0xc1, 0xc1, 0xc1, 0xc1, 0xc1, 0x81, 0x81, 0x81,
    0x82, 0x02, 0x82, 0x82, 0x02, 0x02, 0x82, 0x82, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02,
    0x02, 0x82, 0x82, 0x82, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02,
    0x82, 0x02, 0x82, 0x82, 0x02, 0x02, 0x82, 0x82, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02,
    0x02, 0x82, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02,
    0x82, 0x02, 0x82, 0x82, 0x02, 0x02, 0x82, 0x82, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02,
    0x02, 0x82, 0x82, 0x82, 0x02, 0x82, 0x82, 0x82, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02,
    0xc2, 0x02, 0x82, 0x02, 0x02, 0x02, 0x82, 0x82, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02,
    0x02, 0x82, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x83, 0x40,
];

/// # Safety
/// Path is null or NUL-terminated. Non-null storage must hold count writable
/// bytes, disjoint from path and slot, for as long as the new handle uses it.
#[link_section = ".text.os2.235"]
#[no_mangle]
pub unsafe extern "C" fn GPILOADMETAFILE<'a>(
    path: *const c_char, storage: *mut u8, count: i32, slot: &mut Option<Metafile<'a>>,
) -> i32 {
    unsafe { DCPU32_GPI_LOAD_METAFILE(path, storage, count, slot) }
}

/// # Safety
/// For a nonzero length, orders must identify readable bytes disjoint from PS.
#[link_section = ".text.os2.256"]
#[no_mangle]
pub unsafe extern "C" fn GPIVECTORSYMBOL(ps: &mut Gpi<'_>, orders: *const u8, len: u32) -> i32 {
    unsafe { DCPU32_GPI_VECTOR_SYMBOL(ps, orders, len) }
}

/// # Safety
/// For a nonzero count and valid formats, the pointers must cover disjoint
/// buffers with room for count coordinates in their respective formats.
#[link_section = ".text.os2.271"]
#[no_mangle]
pub unsafe extern "C" fn FMTCONVERTGOCAPOLY(
    count: u16, source: *const u8, source_format: u16, destination: *mut u8, destination_format: u16,
) -> *mut u8 {
    unsafe { DCPU32_GPI_CONVERT_GOCA_POLY(count, source, source_format, destination, destination_format) }
}

/// # Safety
/// Non-null storage must hold count writable bytes disjoint from source and
/// slot for as long as the new handle uses it.
#[link_section = ".text.os2.236"]
#[no_mangle]
pub unsafe extern "C" fn GPICOPYMETAFILE<'a>(
    source: &Option<Metafile<'_>>, storage: *mut u8, count: i32, slot: &mut Option<Metafile<'a>>,
) -> i32 {
    unsafe { DCPU32_GPI_COPY_METAFILE(source, storage, count, slot) }
}

#[link_section = ".text.os2.237"]
#[no_mangle]
pub extern "C" fn GPIPLAYMETAFILE(
    ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>, slot: &Option<Metafile<'_>>, request: &mut PlayMetafile<'_, '_>,
) -> i32 {
    unsafe { DCPU32_GPI_PLAY_METAFILE(ps, segments, slot, request) }
}

/// # Safety
/// Path is null or points to a NUL-terminated string disjoint from the handle.
#[link_section = ".text.os2.238"]
#[no_mangle]
pub unsafe extern "C" fn GPISAVEMETAFILE(slot: &mut Option<Metafile<'_>>, path: *const c_char) -> i32 {
    unsafe { DCPU32_GPI_SAVE_METAFILE(slot, path) }
}

#[link_section = ".text.os2.257"]
#[no_mangle]
pub extern "C" fn GPIOPENMETAFILE<'a>(
    device: &mut dcpu32_gpi::device::NativeDevice<'a, '_>, hdc: *const (),
    request: &mut dcpu32_gpi::device::MetafileOpen<'a, '_>,
) -> i32 {
    unsafe { DCPU32_GPI_OPEN_METAFILE(device, hdc, request) }
}

#[link_section = ".text.os2.258"]
#[no_mangle]
pub extern "C" fn GPICLOSEMETAFILE<'a>(
    device: &mut dcpu32_gpi::device::NativeDevice<'a, '_>, hdc: *const (), slot: &mut Option<Metafile<'a>>,
) -> i32 {
    unsafe { DCPU32_GPI_CLOSE_METAFILE(device, hdc, slot) }
}

#[link_section = ".text.os2.281"]
#[no_mangle]
pub extern "C" fn GPIMTASSOCIATE(device: &mut dcpu32_gpi::device::NativeDevice<'_, '_>, hdc: *const ()) -> i32 {
    unsafe { DCPU32_GPI_SET_METAFILE_RECORDING(device, hdc, true) }
}

#[link_section = ".text.os2.282"]
#[no_mangle]
pub extern "C" fn GPIMTDISASSOCIATE(device: &mut dcpu32_gpi::device::NativeDevice<'_, '_>, hdc: *const ()) -> i32 {
    unsafe { DCPU32_GPI_SET_METAFILE_RECORDING(device, hdc, false) }
}

#[link_section = ".text.os2.239"]
#[no_mangle]
pub extern "C" fn GPIDELETEMETAFILE(slot: &mut Option<Metafile<'_>>) -> i32 {
    i32::from(dcpu32_gpi::metafile::delete_metafile(slot).is_ok())
}

#[link_section = ".text.os2.274"]
#[no_mangle]
pub extern "C" fn MTSTARTREADREQUEST(slot: Option<&Option<Metafile<'_>>>) -> *const () {
    let Some(slot) = slot else { return core::ptr::null(); };
    let Some(handle) = slot.as_ref() else { return core::ptr::null(); };
    if unsafe { DCPU32_GPI_METAFILE_READ_REQUEST(handle, true) } == 0 {
        return core::ptr::null();
    }
    core::ptr::from_ref(slot).cast()
}

#[link_section = ".text.os2.254"]
#[no_mangle]
pub extern "C" fn GPISTARTREQUEST<'call, 'storage>(
    out: &mut Option<GpiRequest<'call, 'storage>>, ps: Option<&'call mut Gpi<'storage>>,
    segments: &SegmentStore<'_>, mask: u32,
) -> u32 {
    let Some(ps) = ps else { return 0x2070; };
    unsafe { DCPU32_GPI_START_REQUEST(out, ps, segments, mask) }
}

#[link_section = ".text.os2.265"]
#[no_mangle]
pub extern "C" fn MTENDREADREQUEST(slot: Option<&Option<Metafile<'_>>>) {
    if let Some(handle) = slot.and_then(Option::as_ref) {
        unsafe { DCPU32_GPI_METAFILE_READ_REQUEST(handle, false) };
    }
}

#[link_section = ".text.os2.280"]
#[no_mangle]
pub extern "C" fn GPIACCESSMETAFILE(slot: &Option<Metafile<'_>>) -> i32 {
    // A native handle already borrows accessible storage from its owner.
    i32::from(slot.is_some())
}

/// # Safety
/// Non-null output for a positive count must hold count writable bytes disjoint from slot.
#[link_section = ".text.os2.240"]
#[no_mangle]
pub unsafe extern "C" fn GPIQUERYMETAFILEBITS(
    slot: &Option<Metafile<'_>>, offset: i32, count: i32, output: *mut u8,
) -> i32 {
    unsafe { DCPU32_GPI_QUERY_METAFILE_BITS(slot, offset, count, output) }
}

/// # Safety
/// Non-null input for a positive count must hold count initialized bytes disjoint from slot.
#[link_section = ".text.os2.241"]
#[no_mangle]
pub unsafe extern "C" fn GPISETMETAFILEBITS(
    slot: &mut Option<Metafile<'_>>, offset: i32, count: i32, input: *const u8,
) -> i32 {
    unsafe { DCPU32_GPI_SET_METAFILE_BITS(slot, offset, count, input) }
}

#[link_section = ".text.os2.242"]
#[no_mangle]
pub extern "C" fn GPIQUERYMETAFILELENGTH(slot: &Option<Metafile<'_>>) -> i32 {
    slot.as_ref().and_then(|handle| i32::try_from(handle.bytes().len()).ok()).unwrap_or(-1)
}

/// # Safety
/// Non-null output must hold the capacity specified in count and be disjoint from count and slot.
#[link_section = ".text.os2.266"]
#[no_mangle]
pub unsafe extern "C" fn MTGETDESCRIPTION(
    slot: &Option<Metafile<'_>>, output: *mut u8, count: &mut u16,
) -> i32 {
    unsafe { DCPU32_GPI_GET_METAFILE_DESCRIPTION(slot, output, count) }
}

#[link_section = ".text.os2.268"]
#[no_mangle]
pub extern "C" fn MTGETCODEPAGE(slot: &Option<Metafile<'_>>, code_page: &mut u32) -> i32 {
    unsafe { DCPU32_GPI_GET_METAFILE_CODE_PAGE(slot, code_page) }
}

/// # Safety
/// A non-null table must hold capacity / 4 writable LONGs disjoint from slot and info.
#[link_section = ".text.os2.269"]
#[no_mangle]
pub unsafe extern "C" fn MTGETLCT(
    slot: &Option<Metafile<'_>>, info: &mut LogicalColorTableInfo, capacity: u16, table: *mut i32,
) -> i32 {
    unsafe { DCPU32_GPI_GET_METAFILE_LCT(slot, info, capacity, table) }
}

#[link_section = ".text.os2.270"]
#[no_mangle]
pub extern "C" fn MTGETGDDINFO(
    slot: &Option<Metafile<'_>>, output: &mut GraphicsDescriptorInfo, found: &mut u16,
) -> i32 {
    unsafe { DCPU32_GPI_GET_METAFILE_GDD(slot, output, found) }
}

/// # Safety
/// Output must hold capacity writable bytes disjoint from the other arguments.
#[link_section = ".text.os2.275"]
#[no_mangle]
pub unsafe extern "C" fn MTGETFIRSTGRAPHICSDATA<'a>(
    slot: &'a Option<Metafile<'_>>, reader: &mut GraphicsDataReader<'a>,
    output: *mut u8, capacity: u16, count: &mut u16,
) -> i32 {
    unsafe { DCPU32_GPI_GET_FIRST_GRAPHICS_DATA(slot, reader, output, capacity, count) }
}

/// # Safety
/// Output must hold capacity writable bytes disjoint from the other arguments and the MET.
#[link_section = ".text.os2.277"]
#[no_mangle]
pub unsafe extern "C" fn MTGETNEXTGRAPHICSDATA(
    reader: &mut GraphicsDataReader<'_>, output: *mut u8, capacity: u16, count: &mut u16, found: &mut u16,
) -> i32 {
    unsafe { DCPU32_GPI_GET_NEXT_GRAPHICS_DATA(reader, output, capacity, count, found) }
}

#[link_section = ".text.os2.272"]
#[no_mangle]
pub extern "C" fn MTGETFIRSTFONT<'a>(
    slot: &'a Option<Metafile<'_>>, reader: &mut MetafileFonts<'a>, font: &mut MetafileFont, found: &mut u16,
) -> i32 {
    unsafe { DCPU32_GPI_GET_FIRST_METAFILE_FONT(slot, reader, font, found) }
}

#[link_section = ".text.os2.276"]
#[no_mangle]
pub extern "C" fn MTGETNEXTFONT(reader: &mut MetafileFonts<'_>, font: &mut MetafileFont, found: &mut u16) -> i32 {
    unsafe { DCPU32_GPI_GET_NEXT_METAFILE_FONT(reader, font, found) }
}

#[link_section = ".text.os2.264"]
#[no_mangle]
pub extern "C" fn SEGSGWOPENSEGMENTWINDOW<'a>(
    slot: &mut Option<SegmentWindow<'a>>, parts: &'a [&'a [u8]], kind: u16, flags: u16,
) -> i32 {
    let Ok(window) = SegmentWindow::open(parts, kind, flags) else { return 0; };
    *slot = Some(window);
    1
}

#[link_section = ".text.os2.273"]
#[no_mangle]
pub extern "C" fn SEGSGWNEWPARTDATA(slot: &mut Option<SegmentWindow<'_>>) -> i32 {
    i32::from(slot.as_mut().is_some_and(SegmentWindow::next_part))
}

unsafe extern "C" {
    static DCPU32_GPI_SEGMENT_CHANGE: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, &SegmentChange) -> i32;
    static DCPU32_GPI_SEGMENT_DRAW: extern "C" fn(&mut Gpi<'_>, &SegmentStore<'_>, &SegmentDraw) -> i32;
    static DCPU32_GPI_SET_STOP_DRAW: extern "C" fn(&Gpi<'_>, bool);
    static DCPU32_GPI_QUERY_STOP_DRAW: extern "C" fn(&Gpi<'_>) -> i32;
    static DCPU32_GPI_SEGMENT_NAMES: unsafe extern "C" fn(&Gpi<'_>, &SegmentStore<'_>, i32, i32, i32, *mut i32) -> i32;
    static DCPU32_GPI_SEGMENT_LENGTH: extern "C" fn(&Gpi<'_>, &SegmentStore<'_>, i32) -> i32;
    static DCPU32_GPI_SET_SEGMENT_OFFSET: extern "C" fn(&Gpi<'_>, &mut SegmentStore<'_>, i32) -> i32;
    static DCPU32_GPI_QUERY_SEGMENT_OFFSET: extern "C" fn(&Gpi<'_>, &SegmentStore<'_>) -> i32;
    static DCPU32_GPI_EDIT_SEGMENT_BYTES: for<'a> extern "C" fn(
        &Gpi<'_>, &mut SegmentStore<'a>, &SegmentByteEdit<'_>, &mut SegmentByteStorage<'a>,
    ) -> i32;
    static DCPU32_GPI_MOVE_SEGMENT_BYTES: for<'a> extern "C" fn(
        &Gpi<'_>, &mut SegmentStore<'a>, &mut SegmentMoveData, &mut SegmentByteStorage<'a>,
    ) -> i32;
    static DCPU32_GPI_GET_DATA: unsafe extern "C" fn(&SegmentStore<'_>, i32, &mut i32, i32, *mut u8) -> i32;
    static DCPU32_GPI_PUT_DATA: for<'a> extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'a>, i32, &mut i32, &SegmentData<'a>) -> i32;
    static DCPU32_GPI_EDIT_ELEMENT: extern "C" fn(&mut SegmentStore<'_>, &ElementEdit) -> i32;
    static DCPU32_GPI_QUERY_ELEMENT_POINTER: extern "C" fn(&SegmentStore<'_>) -> i32;
    static DCPU32_GPI_QUERY_ELEMENT_TYPE: unsafe extern "C" fn(&SegmentStore<'_>, &mut i32, u16, *mut u8) -> i32;
    static DCPU32_GPI_QUERY_ELEMENT: unsafe extern "C" fn(&SegmentStore<'_>, u16, u16, *mut u8) -> i32;
    static DCPU32_GPI_ELEMENT: for<'a> extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'a>, &'a GraphicsElement<'a>) -> i32;
    static DCPU32_GPI_BEGIN_ELEMENT: for<'a> extern "C" fn(&mut SegmentStore<'a>, i32, &'a [u8], &mut ElementStorage<'a>) -> i32;
    static DCPU32_GPI_END_ELEMENT: extern "C" fn(&mut SegmentStore<'_>) -> i32;
    static DCPU32_GPI_SET_SEGMENT_ATTR: extern "C" fn(&mut SegmentStore<'_>, u32, SegmentAttr, bool) -> i32;
    static DCPU32_GPI_QUERY_SEGMENT_ATTR: extern "C" fn(&SegmentStore<'_>, u32, SegmentAttr) -> i32;
    static DCPU32_GPI_SET_SEGMENT_PRIORITY: extern "C" fn(&mut SegmentStore<'_>, u32, u32, bool) -> i32;
    static DCPU32_GPI_QUERY_SEGMENT_PRIORITY: extern "C" fn(&SegmentStore<'_>, u32, bool) -> i32;
}

#[link_section = ".text.os2.19"]
#[no_mangle]
pub extern "C" fn GPIDRAWCHAIN(ps: &mut Gpi<'_>, segments: &SegmentStore<'_>) -> i32 {
    unsafe { DCPU32_GPI_SEGMENT_DRAW(ps, segments, &SegmentDraw::Chain) }
}

#[link_section = ".text.os2.15"]
#[no_mangle]
pub extern "C" fn GPIERRORSEGMENTDATA(
    segments: &SegmentStore<'_>, id: Option<&mut i32>, context: Option<&mut i32>,
) -> i32 {
    let (Some(error), Some(id), Some(context)) = (segments.segment_error(), id, context) else {
        return -1;
    };
    *id = error.id as i32;
    *context = error.context as i32;
    error.position as i32
}

#[link_section = ".text.os2.20"]
#[no_mangle]
pub extern "C" fn GPIDRAWFROM(ps: &mut Gpi<'_>, segments: &SegmentStore<'_>, first: i32, last: i32) -> i32 {
    if first == 0 || last == 0 || !ps.allows_segment_name(first) || !ps.allows_segment_name(last) { return 0; }
    unsafe { DCPU32_GPI_SEGMENT_DRAW(ps, segments, &SegmentDraw::From(first as u32, last as u32)) }
}

#[link_section = ".text.os2.21"]
#[no_mangle]
pub extern "C" fn GPIDRAWSEGMENT(ps: &mut Gpi<'_>, segments: &SegmentStore<'_>, id: i32) -> i32 {
    if id == 0 || !ps.allows_segment_name(id) { return 0; }
    unsafe { DCPU32_GPI_SEGMENT_DRAW(ps, segments, &SegmentDraw::Single(id as u32)) }
}

#[link_section = ".text.os2.22"]
#[no_mangle]
pub extern "C" fn GPISETSTOPDRAW(ps: &Gpi<'_>, flag: i32) -> i32 {
    if !matches!(flag, 0 | 1) { return 0; }
    unsafe { DCPU32_GPI_SET_STOP_DRAW(ps, flag == 1) };
    1
}

#[link_section = ".text.os2.23"]
#[no_mangle]
pub extern "C" fn GPIQUERYSTOPDRAW(ps: &Gpi<'_>) -> i32 {
    unsafe { DCPU32_GPI_QUERY_STOP_DRAW(ps) }
}

#[link_section = ".text.os2.24"]
#[no_mangle]
pub extern "C" fn GPIREMOVEDYNAMICS(ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>, first: i32, last: i32) -> i32 {
    if first <= 0 || last <= 0 { return 0; }
    unsafe { DCPU32_GPI_SEGMENT_CHANGE(ps, segments, &SegmentChange::RemoveDynamics(first as u32, last as u32)) }
}

#[link_section = ".text.os2.25"]
#[no_mangle]
pub extern "C" fn GPIDRAWDYNAMICS(ps: &mut Gpi<'_>, segments: &SegmentStore<'_>) -> i32 {
    unsafe { DCPU32_GPI_SEGMENT_DRAW(ps, segments, &SegmentDraw::Dynamics) }
}

#[link_section = ".text.os2.26"]
#[no_mangle]
pub extern "C" fn GPISETDRAWINGMODE(ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>, mode: i32) -> i32 {
    let Some(mode) = u16::try_from(mode).ok().and_then(DrawMode::from_index) else { return 0; };
    unsafe { DCPU32_GPI_SEGMENT_CHANGE(ps, segments, &SegmentChange::DrawingMode(mode)) }
}

#[link_section = ".text.os2.27"]
#[no_mangle]
pub extern "C" fn GPIQUERYDRAWINGMODE(segments: &SegmentStore<'_>) -> i32 {
    segments.draw_mode() as i32
}

/// # Safety
/// For a positive capacity, out must be null or identify that many writable bytes
/// disjoint from segments and offset.
#[link_section = ".text.os2.28"]
#[no_mangle]
pub unsafe extern "C" fn GPIGETDATA(
    segments: &SegmentStore<'_>, id: i32, offset: Option<&mut i32>, format: i32, capacity: i32, out: *mut u8,
) -> i32 {
    let Some(offset) = offset else { return -1; };
    if format != 0 { return -1; }
    unsafe { DCPU32_GPI_GET_DATA(segments, id, offset, capacity, out) }
}

#[link_section = ".text.os2.29"]
#[no_mangle]
pub extern "C" fn GPIPUTDATA<'a>(
    ps: &mut Gpi<'_>, segments: &mut SegmentStore<'a>, format: i32, count: Option<&mut i32>, data: &SegmentData<'a>,
) -> i32 {
    let Some(count) = count else { return 0; };
    unsafe { DCPU32_GPI_PUT_DATA(ps, segments, format, count, data) }
}

#[link_section = ".text.os2.44"]
#[no_mangle]
pub extern "C" fn GPIOPENSEGMENT(ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>, id: i32) -> i32 {
    unsafe { DCPU32_GPI_SEGMENT_CHANGE(ps, segments, &SegmentChange::Open(id as u32)) }
}

/// The native segment store preallocates element slots; the OS/2 byte
/// allocation hint does not affect the capacity of that store.
#[link_section = ".text.os2.45"]
#[no_mangle]
pub extern "C" fn GPIOPENCOMPATSEGMENT(
    ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>, id: i32, _initial_bytes: u32,
) -> i32 {
    unsafe { DCPU32_GPI_SEGMENT_CHANGE(ps, segments, &SegmentChange::Open(id as u32)) }
}

#[link_section = ".text.os2.46"]
#[no_mangle]
pub extern "C" fn GPICLOSESEGMENT(ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>) -> i32 {
    unsafe { DCPU32_GPI_SEGMENT_CHANGE(ps, segments, &SegmentChange::Close) }
}

#[link_section = ".text.os2.47"]
#[no_mangle]
pub extern "C" fn GPIDELETESEGMENT(ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>, id: i32) -> i32 {
    unsafe { DCPU32_GPI_SEGMENT_CHANGE(ps, segments, &SegmentChange::Delete(id as u32)) }
}

#[link_section = ".text.os2.48"]
#[no_mangle]
pub extern "C" fn GPIDELETESEGMENTS(ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>, first: i32, last: i32) -> i32 {
    unsafe { DCPU32_GPI_SEGMENT_CHANGE(ps, segments, &SegmentChange::DeleteRange(first as u32, last as u32)) }
}

/// # Safety
/// For a positive capacity, out must be null or identify that many writable LONGs disjoint from segments.
#[link_section = ".text.os2.49"]
#[no_mangle]
pub unsafe extern "C" fn GPIQUERYSEGMENTNAMES(
    ps: &Gpi<'_>, segments: &SegmentStore<'_>, first: i32, last: i32, capacity: i32, out: *mut i32,
) -> i32 {
    unsafe { DCPU32_GPI_SEGMENT_NAMES(ps, segments, first, last, capacity, out) }
}

#[link_section = ".text.os2.50"]
#[no_mangle]
pub extern "C" fn GPIQUERYSEGMENTLENGTH(ps: &Gpi<'_>, segments: &SegmentStore<'_>, id: i32) -> i32 {
    unsafe { DCPU32_GPI_SEGMENT_LENGTH(ps, segments, id) }
}

#[link_section = ".text.os2.51"]
#[no_mangle]
pub extern "C" fn GPISETINITIALSEGMENTATTRS(segments: &mut SegmentStore<'_>, attribute: i32, flag: i32) -> i32 {
    set_segment_attribute(segments, 0, attribute, flag)
}

#[link_section = ".text.os2.52"]
#[no_mangle]
pub extern "C" fn GPIQUERYINITIALSEGMENTATTRS(segments: &SegmentStore<'_>, attribute: i32) -> i32 {
    query_segment_attribute(segments, 0, attribute)
}

#[link_section = ".text.os2.53"]
#[no_mangle]
pub extern "C" fn GPISETSEGMENTATTRS(segments: &mut SegmentStore<'_>, id: i32, attribute: i32, flag: i32) -> i32 {
    if id == 0 { return 0; }
    set_segment_attribute(segments, id as u32, attribute, flag)
}

#[link_section = ".text.os2.54"]
#[no_mangle]
pub extern "C" fn GPIQUERYSEGMENTATTRS(segments: &SegmentStore<'_>, id: i32, attribute: i32) -> i32 {
    if id == 0 { return -1; }
    query_segment_attribute(segments, id as u32, attribute)
}

#[inline]
fn set_segment_attribute(segments: &mut SegmentStore<'_>, id: u32, attribute: i32, flag: i32) -> i32 {
    let Some(attribute) = SegmentAttr::from_index(attribute) else { return 0; };
    if !matches!(flag, 0 | 1) { return 0; }
    unsafe { DCPU32_GPI_SET_SEGMENT_ATTR(segments, id, attribute, flag == 1) }
}

#[inline]
fn query_segment_attribute(segments: &SegmentStore<'_>, id: u32, attribute: i32) -> i32 {
    let Some(attribute) = SegmentAttr::from_index(attribute) else { return -1; };
    unsafe { DCPU32_GPI_QUERY_SEGMENT_ATTR(segments, id, attribute) }
}

#[link_section = ".text.os2.55"]
#[no_mangle]
pub extern "C" fn GPISETSEGMENTPRIORITY(segments: &mut SegmentStore<'_>, id: i32, reference: i32, order: i32) -> i32 {
    if id == 0 || !matches!(order, -1 | 1) { return 0; }
    unsafe { DCPU32_GPI_SET_SEGMENT_PRIORITY(segments, id as u32, reference as u32, order == 1) }
}

#[link_section = ".text.os2.56"]
#[no_mangle]
pub extern "C" fn GPIQUERYSEGMENTPRIORITY(segments: &SegmentStore<'_>, reference: i32, order: i32) -> i32 {
    if !matches!(order, -1 | 1) { return -1; }
    unsafe { DCPU32_GPI_QUERY_SEGMENT_PRIORITY(segments, reference as u32, order == 1) }
}

#[link_section = ".text.os2.57"]
#[no_mangle]
pub extern "C" fn GPISETEDITMODE(ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>, mode: i32) -> i32 {
    let Some(mode) = u16::try_from(mode).ok().and_then(EditMode::from_index) else { return 0; };
    unsafe { DCPU32_GPI_SEGMENT_CHANGE(ps, segments, &SegmentChange::EditMode(mode)) }
}

#[link_section = ".text.os2.58"]
#[no_mangle]
pub extern "C" fn GPIQUERYEDITMODE(segments: &SegmentStore<'_>) -> i32 {
    segments.edit_mode() as i32
}

#[link_section = ".text.os2.59"]
#[no_mangle]
pub extern "C" fn GPISETELEMENTPOINTER(segments: &mut SegmentStore<'_>, position: i32) -> i32 {
    unsafe { DCPU32_GPI_EDIT_ELEMENT(segments, &ElementEdit::SetPointer(position)) }
}

#[link_section = ".text.os2.60"]
#[no_mangle]
pub extern "C" fn GPIQUERYELEMENTPOINTER(segments: &SegmentStore<'_>) -> i32 {
    unsafe { DCPU32_GPI_QUERY_ELEMENT_POINTER(segments) }
}

#[link_section = ".text.os2.61"]
#[no_mangle]
pub extern "C" fn GPIOFFSETELEMENTPOINTER(segments: &mut SegmentStore<'_>, delta: i32) -> i32 {
    unsafe { DCPU32_GPI_EDIT_ELEMENT(segments, &ElementEdit::OffsetPointer(delta)) }
}

#[link_section = ".text.os2.62"]
#[no_mangle]
pub extern "C" fn GPIDELETEELEMENT(segments: &mut SegmentStore<'_>) -> i32 {
    unsafe { DCPU32_GPI_EDIT_ELEMENT(segments, &ElementEdit::Delete) }
}

#[link_section = ".text.os2.63"]
#[no_mangle]
pub extern "C" fn GPIDELETEELEMENTRANGE(segments: &mut SegmentStore<'_>, first: i32, last: i32) -> i32 {
    unsafe { DCPU32_GPI_EDIT_ELEMENT(segments, &ElementEdit::DeleteRange(first, last)) }
}

#[link_section = ".text.os2.64"]
#[no_mangle]
pub extern "C" fn GPILABEL(segments: &mut SegmentStore<'_>, label: u32) -> i32 {
    unsafe { DCPU32_GPI_EDIT_ELEMENT(segments, &ElementEdit::Label(label)) }
}

#[link_section = ".text.os2.203"]
#[no_mangle]
pub extern "C" fn GPIENDPROL(ps: &Gpi<'_>, segments: &mut SegmentStore<'_>) -> i32 {
    if ps.is_micro() { return 1; }
    unsafe { DCPU32_GPI_EDIT_ELEMENT(segments, &ElementEdit::EndProlog) }
}

#[link_section = ".text.os2.204"]
#[no_mangle]
pub extern "C" fn GPINOOP1(ps: &Gpi<'_>, segments: &mut SegmentStore<'_>) -> i32 {
    if ps.is_micro() { return 1; }
    unsafe { DCPU32_GPI_EDIT_ELEMENT(segments, &ElementEdit::Noop) }
}

#[link_section = ".text.os2.205"]
#[no_mangle]
pub extern "C" fn GPISEGMENTCHARACTERISTICS<'a>(
    ps: &Gpi<'_>, segments: &mut SegmentStore<'a>, id: i32,
    parameters: &SegmentData<'_>, storage: &mut SegmentByteStorage<'a>,
) -> i32 {
    unsafe { DCPU32_GPI_SEGMENT_CHARACTERISTICS(ps, segments, id, parameters, storage) }
}

#[link_section = ".text.os2.65"]
#[no_mangle]
pub extern "C" fn GPISETELEMENTPOINTERATLABEL(segments: &mut SegmentStore<'_>, label: u32) -> i32 {
    unsafe { DCPU32_GPI_EDIT_ELEMENT(segments, &ElementEdit::SeekLabel(label)) }
}

#[link_section = ".text.os2.66"]
#[no_mangle]
pub extern "C" fn GPIDELETEELEMENTSBETWEENLABELS(segments: &mut SegmentStore<'_>, first: u32, last: u32) -> i32 {
    unsafe { DCPU32_GPI_EDIT_ELEMENT(segments, &ElementEdit::DeleteBetweenLabels(first, last)) }
}

/// # Safety
/// For a positive capacity, description must be null or a writable buffer of
/// that size disjoint from segments and kind.
#[link_section = ".text.os2.67"]
#[no_mangle]
pub unsafe extern "C" fn GPIQUERYELEMENTTYPE(
    segments: &SegmentStore<'_>, kind: Option<&mut i32>, capacity: i32, description: *mut u8,
) -> i32 {
    let (Some(kind), Ok(capacity)) = (kind, u16::try_from(capacity)) else { return -1; };
    if capacity != 0 && description.is_null() { return -1; }
    unsafe { DCPU32_GPI_QUERY_ELEMENT_TYPE(segments, kind, capacity, description) }
}

/// # Safety
/// For a positive capacity, out must be null or a writable buffer of that
/// size disjoint from segments.
#[link_section = ".text.os2.68"]
#[no_mangle]
pub unsafe extern "C" fn GPIQUERYELEMENT(
    segments: &SegmentStore<'_>, offset: i32, capacity: i32, out: *mut u8,
) -> i32 {
    let (Ok(offset), Ok(capacity)) = (u16::try_from(offset), u16::try_from(capacity)) else { return -1; };
    if capacity != 0 && out.is_null() { return -1; }
    unsafe { DCPU32_GPI_QUERY_ELEMENT(segments, offset, capacity, out) }
}

#[link_section = ".text.os2.69"]
#[no_mangle]
pub extern "C" fn GPIELEMENT<'a>(
    ps: &mut Gpi<'_>, segments: &mut SegmentStore<'a>, element: &'a GraphicsElement<'a>,
) -> i32 {
    if !element.wide_coordinates { return 0; }
    unsafe { DCPU32_GPI_ELEMENT(ps, segments, element) }
}

#[link_section = ".text.os2.70"]
#[no_mangle]
pub extern "C" fn GPIBEGINELEMENT<'a>(
    segments: &mut SegmentStore<'a>, kind: i32, description: &'a [u8], storage: &mut ElementStorage<'a>,
) -> i32 {
    unsafe { DCPU32_GPI_BEGIN_ELEMENT(segments, kind, description, storage) }
}

#[link_section = ".text.os2.71"]
#[no_mangle]
pub extern "C" fn GPIENDELEMENT(segments: &mut SegmentStore<'_>) -> i32 {
    unsafe { DCPU32_GPI_END_ELEMENT(segments) }
}

#[link_section = ".text.os2.72"]
#[no_mangle]
pub extern "C" fn GPISETSEGMENTOFFSET(ps: &Gpi<'_>, segments: &mut SegmentStore<'_>, offset: i32) -> i32 {
    unsafe { DCPU32_GPI_SET_SEGMENT_OFFSET(ps, segments, offset) }
}

#[link_section = ".text.os2.73"]
#[no_mangle]
pub extern "C" fn GPIQUERYSEGMENTOFFSET(ps: &Gpi<'_>, segments: &SegmentStore<'_>) -> i32 {
    unsafe { DCPU32_GPI_QUERY_SEGMENT_OFFSET(ps, segments) }
}

#[link_section = ".text.os2.74"]
#[no_mangle]
pub extern "C" fn GPIINSERTDATA<'a>(
    ps: &Gpi<'_>, segments: &mut SegmentStore<'a>, count: u16, data: &SegmentData<'_>, storage: &mut SegmentByteStorage<'a>,
) -> i32 {
    let Some(bytes) = data.bytes.get(..usize::from(count)) else { return 0; };
    unsafe { DCPU32_GPI_EDIT_SEGMENT_BYTES(ps, segments, &SegmentByteEdit::Insert(bytes), storage) }
}

#[link_section = ".text.os2.75"]
#[no_mangle]
pub extern "C" fn GPIDELETEDATA<'a>(
    ps: &Gpi<'_>, segments: &mut SegmentStore<'a>, count: i32, storage: &mut SegmentByteStorage<'a>,
) -> i32 {
    let Ok(count) = usize::try_from(count) else { return 0; };
    unsafe { DCPU32_GPI_EDIT_SEGMENT_BYTES(ps, segments, &SegmentByteEdit::Delete(count), storage) }
}

#[link_section = ".text.os2.76"]
#[no_mangle]
pub extern "C" fn GPIMOVEDATA<'a>(
    ps: &Gpi<'_>, segments: &mut SegmentStore<'a>, request: &mut SegmentMoveData, storage: &mut SegmentByteStorage<'a>,
) -> i32 {
    unsafe { DCPU32_GPI_MOVE_SEGMENT_BYTES(ps, segments, request, storage) }
}

#[link_section = ".text.os2.77"]
#[no_mangle]
pub extern "C" fn GPIWRITEDATA<'a>(
    ps: &Gpi<'_>, segments: &mut SegmentStore<'a>, count: u16, data: &SegmentData<'_>, storage: &mut SegmentByteStorage<'a>,
) -> i32 {
    let Some(bytes) = data.bytes.get(..usize::from(count)) else { return 0; };
    unsafe { DCPU32_GPI_EDIT_SEGMENT_BYTES(ps, segments, &SegmentByteEdit::Write(bytes), storage) }
}

/// # Safety
/// For a positive length up to 255, data must hold that many initialized
/// bytes, disjoint from segments and immutable while the segment retains them.
#[link_section = ".text.os2.283"]
#[no_mangle]
pub unsafe extern "C" fn GPICOMMENT<'a>(segments: &mut SegmentStore<'a>, length: i32, data: *const u8) -> i32 {
    if !(0..=255).contains(&length) || (length != 0 && data.is_null()) { return 0; }
    unsafe { DCPU32_GPI_COMMENT(segments, length as usize, data) }
}

#[link_section = ".text.os2.12"]
#[no_mangle]
pub extern "C" fn GPISAVEPS(ps: &mut Gpi<'_>, segments: &SegmentStore<'_>) -> i32 {
    if !ps_stack_allowed(segments) { return 0; }
    unsafe { engine3(core::ptr::from_mut(ps).cast(), core::ptr::null_mut(), pmgre::SAVE_PS) }
}

#[link_section = ".text.os2.13"]
#[no_mangle]
pub extern "C" fn GPIRESTOREPS(ps: &mut Gpi<'_>, segments: &SegmentStore<'_>, id: i32) -> i32 {
    if !ps_stack_allowed(segments) { return 0; }
    unsafe {
        engine4(core::ptr::from_mut(ps).cast(), core::ptr::without_provenance_mut(id as u32 as usize),
            0, pmgre::RESTORE_PS)
    }
}

#[inline]
fn ps_stack_allowed(segments: &SegmentStore<'_>) -> bool {
    !segments.has_open_segment() || segments.draw_mode() == dcpu32_gpi::segments::DrawMode::Draw
}

// The opaque PS belongs to the same build of dcpu32-gpi as this module.
unsafe extern "C" {
    static DCPU32_GPI_DC_CAPS: extern "C" fn(
        &dcpu32_gpi::device::NativeDc<'_>, &mut core::mem::MaybeUninit<dcpu32_gpi::device::DeviceCaps>,
    ) -> i32;
}

#[link_section = ".text.os2.4"]
#[no_mangle]
pub extern "C" fn DEVESCAPE<'a>(
    hdc: Option<&dcpu32_gpi::device::NativeDc<'a>>, code: i32,
    request: Option<&mut dcpu32_gpi::device::DeviceEscape<'_, 'a>>,
) -> i32 {
    let (Some(hdc), Some(request)) = (hdc, request) else { return -1; };
    unsafe {
        engine8(core::ptr::from_ref(hdc).cast_mut().cast(), code as u32, 0, 0, core::ptr::from_mut(request).cast(),
            0, 0, pmgre::DEVICE_ESCAPE)
    }
}

/// # Safety
/// For a positive count, a non-null out must identify that many writable LONG values
/// and must not overlap dc.
#[link_section = ".text.os2.6"]
#[no_mangle]
pub unsafe extern "C" fn DEVQUERYCAPS(
    hdc: Option<&dcpu32_gpi::device::NativeDc<'_>>, first: i32, count: i32, out: *mut i32,
) -> i32 {
    let Some(hdc) = hdc else { return 0; };
    let mut caps = core::mem::MaybeUninit::uninit();
    if unsafe { DCPU32_GPI_DC_CAPS(hdc, &mut caps) } != 1 {
        return 0;
    }
    unsafe {
        engine6(caps.as_mut_ptr().cast(), first as u32, out.cast(),
            count as u32, 0, dcpu32_gpi::pmgre::QUERY_DEVICE_CAPS)
    }
}

#[link_section = ".text.os2.5"]
#[no_mangle]
pub extern "C" fn DEVQUERYHARDCOPYCAPS(
    hdc: Option<&dcpu32_gpi::device::NativeDc<'_>>, first: i32, count: i32,
    out: *mut dcpu32_gpi::device::HardcopyInfo,
) -> i32 {
    let Some(hdc) = hdc else { return -1; };
    let mut caps = core::mem::MaybeUninit::uninit();
    if unsafe { DCPU32_GPI_DC_CAPS(hdc, &mut caps) } != 1 {
        return -1;
    }
    unsafe {
        engine6(caps.as_mut_ptr().cast(), first as u32, out.cast(),
            count as u32, 0, pmgre::QUERY_HARDCOPY_CAPS)
    }
}

#[link_section = ".text.os2.108"]
#[no_mangle]
pub extern "C" fn GPISETCOLOR(ps: &mut Gpi<'_>, color: i32, segments: Option<&mut SegmentStore<'_>>) -> i32 {
    set_paint_attribute(ps, 1, color, segments)
}

#[link_section = ".text.os2.109"]
#[no_mangle]
pub extern "C" fn GPIQUERYCOLOR(ps: &Gpi<'_>) -> i32 {
    ps.foreground()
}

#[link_section = ".text.os2.110"]
#[no_mangle]
pub extern "C" fn GPISETBACKCOLOR(ps: &mut Gpi<'_>, color: i32, segments: Option<&mut SegmentStore<'_>>) -> i32 {
    set_paint_attribute(ps, 2, color, segments)
}

unsafe extern "C" {
    static DCPU32_GPI_SEGMENT_PAINT: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, u32, i32) -> i32;
}

#[inline]
fn set_paint_attribute(ps: &mut Gpi<'_>, attribute: u32, value: i32, segments: Option<&mut SegmentStore<'_>>) -> i32 {
    if let Some(segments) = segments {
        return unsafe { DCPU32_GPI_SEGMENT_PAINT(ps, segments, attribute, value) };
    }
    let default = if attribute <= 2 { value == -3 } else { value == 0 };
    unsafe {
        engine6((ps as *mut Gpi<'_>).cast(), attribute, core::ptr::without_provenance_mut(value as u32 as usize), u32::from(default), 0,
            dcpu32_gpi::pmgre::SET_ATTRIBUTE)
    }
}

#[link_section = ".text.os2.111"]
#[no_mangle]
pub extern "C" fn GPIQUERYBACKCOLOR(ps: &Gpi<'_>) -> i32 {
    ps.background()
}

#[link_section = ".text.os2.132"]
#[no_mangle]
pub extern "C" fn GPIPTVISIBLE(ps: &Gpi<'_>, point: Option<&Point>) -> i32 {
    let Some(point) = point else { return 0; };
    unsafe { engine4(core::ptr::from_ref(ps).cast_mut().cast(),
        core::ptr::from_ref(point).cast_mut().cast(), 0, dcpu32_gpi::pmgre::POINT_VISIBLE) }
}

#[link_section = ".text.os2.133"]
#[no_mangle]
pub extern "C" fn GPIRECTVISIBLE(ps: &Gpi<'_>, rect: Option<&Rect>) -> i32 {
    let Some(rect) = rect else { return 0; };
    unsafe { engine4(core::ptr::from_ref(ps).cast_mut().cast(),
        core::ptr::from_ref(rect).cast_mut().cast(), 0, dcpu32_gpi::pmgre::RECT_VISIBLE) }
}

#[link_section = ".text.os2.142"]
#[no_mangle]
pub extern "C" fn GPISETBITMAPID<'a>(ps: &mut Gpi<'a>, bitmap: Option<&'a Bitmap<'a>>, id: i32) -> i32 {
    let Some(bitmap) = bitmap else { return 0; };
    unsafe { engine5(core::ptr::from_mut(ps).cast(), core::ptr::from_ref(bitmap).cast_mut().cast(),
        id, 0, pmgre::SET_BITMAP_ID) }
}

#[link_section = ".text.os2.143"]
#[no_mangle]
pub extern "C" fn GPIQUERYBITMAPHANDLE(ps: &Gpi<'_>, id: i32) -> i32 {
    unsafe { engine4(core::ptr::from_ref(ps).cast_mut().cast(),
        core::ptr::without_provenance_mut(id as u32 as usize), 0, pmgre::QUERY_BITMAP_HANDLE) }
}

/// # Safety
/// A non-null table for a positive count must contain count initialized LONG values, disjoint from ps.
#[link_section = ".text.os2.99"]
#[no_mangle]
pub unsafe extern "C" fn GPICREATELOGCOLORTABLE(
    ps: &mut Gpi<'_>, options: u32, format: i32, start: i32, count: i32, table: *const i32,
) -> i32 {
    unsafe { engine8(core::ptr::from_mut(ps).cast(), options, format, start,
        table.cast_mut().cast(), count as u32, 0, dcpu32_gpi::pmgre::CREATE_LOG_COLOR_TABLE) }
}

#[link_section = ".text.os2.100"]
#[no_mangle]
pub extern "C" fn GPIREALIZECOLORTABLE(ps: &mut Gpi<'_>) -> i32 {
    unsafe { engine3(core::ptr::from_mut(ps).cast(), core::ptr::null_mut(),
        dcpu32_gpi::pmgre::REALIZE_COLOR_TABLE) }
}

#[link_section = ".text.os2.101"]
#[no_mangle]
pub extern "C" fn GPIUNREALIZECOLORTABLE(ps: &mut Gpi<'_>) -> i32 {
    unsafe { engine3(core::ptr::from_mut(ps).cast(), core::ptr::null_mut(),
        dcpu32_gpi::pmgre::UNREALIZE_COLOR_TABLE) }
}

/// # Safety
/// For a positive count up to three, output must hold count writable LONG values disjoint from ps.
#[link_section = ".text.os2.102"]
#[no_mangle]
pub unsafe extern "C" fn GPIQUERYCOLORDATA(ps: &Gpi<'_>, count: i32, output: *mut i32) -> i32 {
    unsafe { engine5(core::ptr::from_ref(ps).cast_mut().cast(), output.cast(), count, 0,
        dcpu32_gpi::pmgre::QUERY_COLOR_DATA) }
}

/// # Safety
/// A non-null output for a positive count must hold count writable LONG values, disjoint from ps.
#[link_section = ".text.os2.103"]
#[no_mangle]
pub unsafe extern "C" fn GPIQUERYLOGCOLORTABLE(
    ps: &Gpi<'_>, options: u32, start: i32, count: i32, output: *mut i32,
) -> i32 {
    unsafe { engine7(core::ptr::from_ref(ps).cast_mut().cast(), options, start as u32, count as u32,
        output.cast(), 0, dcpu32_gpi::pmgre::QUERY_LOG_COLOR_TABLE) }
}

/// # Safety
/// A non-null output for a positive count must hold count writable LONG values, disjoint from ps.
#[link_section = ".text.os2.104"]
#[no_mangle]
pub unsafe extern "C" fn GPIQUERYREALCOLORS(
    ps: &Gpi<'_>, options: u32, start: i32, count: i32, output: *mut i32,
) -> i32 {
    unsafe { engine7(core::ptr::from_ref(ps).cast_mut().cast(), options, start as u32, count as u32,
        output.cast(), 0, dcpu32_gpi::pmgre::QUERY_REAL_COLORS) }
}

#[inline(always)]
fn query_palette_color(ps: &Gpi<'_>, options: u32, value: i32, selector: u32) -> i32 {
    unsafe { engine5(core::ptr::from_ref(ps).cast_mut().cast(),
        core::ptr::without_provenance_mut(options as usize), value, 0, selector) }
}

#[link_section = ".text.os2.105"]
#[no_mangle]
pub extern "C" fn GPIQUERYNEARESTCOLOR(ps: &Gpi<'_>, options: u32, rgb: i32) -> i32 {
    query_palette_color(ps, options, rgb, dcpu32_gpi::pmgre::QUERY_NEAREST_COLOR)
}

#[link_section = ".text.os2.106"]
#[no_mangle]
pub extern "C" fn GPIQUERYCOLORINDEX(ps: &Gpi<'_>, options: u32, rgb: i32) -> i32 {
    query_palette_color(ps, options, rgb, dcpu32_gpi::pmgre::QUERY_COLOR_INDEX)
}

#[link_section = ".text.os2.107"]
#[no_mangle]
pub extern "C" fn GPIQUERYRGBCOLOR(ps: &Gpi<'_>, options: u32, index: i32) -> i32 {
    query_palette_color(ps, options, index, dcpu32_gpi::pmgre::QUERY_RGB_COLOR)
}

unsafe extern "C" {
    #[link_name = "PMGRE.15"]
    fn engine5(ps: *mut (), argument: *mut (), count: i32, reserved: u32, selector: u32) -> i32;
    #[link_name = "PMGRE.17"]
    fn engine7(ps: *mut (), primitive: u32, defaults: u32, mask: u32, argument: *const (),
                  reserved: u32, selector: u32) -> i32;
    #[link_name = "PMGRE.18"]
    fn engine8(ps: *mut (), bitmap: u32, start: i32, count: i32, scans: *mut (), reserved1: u32,
                  reserved2: u32, selector: u32) -> i32;
    #[link_name = "PMGRE.19"]
    fn engine9(ps: *mut (), source: *mut (), count: i32, points: *const Point, rop: i32, options: u32,
                  reserved1: u32, reserved2: u32, selector: u32) -> i32;
    #[link_name = "PMGRE.20"]
    fn engine10(ps: *mut (), text: *const (), reserved1: u32, reserved2: u32, reserved3: u32,
                reserved4: u32, reserved5: u32, reserved6: u32, reserved7: u32, selector: u32) -> i32;
    #[link_name = "PMGRE.14"]
    fn engine4(ps: *mut (), argument: *mut (), reserved: u32, selector: u32) -> i32;
    #[link_name = "PMGRE.16"]
    fn engine6(handle: *mut (), parameter: u32, argument: *mut (), mode: u32, reserved: u32, selector: u32) -> i32;
    #[link_name = "PMGRE.13"]
    fn engine3(ps: *const (), argument: *mut (), selector: u32) -> i32;
    #[link_name = "PMGRE.32"]
    fn post_device_modes(request: Option<&mut dcpu32_gpi::device::DeviceModes<'_>>) -> i32;
}

#[link_section = ".text.os2.164"]
#[no_mangle]
pub extern "C" fn GPISETCP(ps: &mut Gpi<'_>, page: u16) -> i32 {
    unsafe {
        engine4(core::ptr::from_mut(ps).cast(), core::ptr::without_provenance_mut(usize::from(page)),
            0, dcpu32_gpi::pmgre::SET_CODE_PAGE)
    }
}

#[link_section = ".text.os2.165"]
#[no_mangle]
pub extern "C" fn GPIQUERYCP(ps: &Gpi<'_>) -> u16 {
    unsafe { engine3(core::ptr::from_ref(ps).cast(), core::ptr::null_mut(), pmgre::QUERY_CODE_PAGE) as u16 }
}

/// # Safety
/// For a positive even count, out must be null or point to count writable LONG values disjoint from ps.
#[link_section = ".text.os2.211"]
#[no_mangle]
pub unsafe extern "C" fn GPIQUERYDEVICEBITMAPFORMATS(
    ps: &mut Gpi<'_>, count: i32, out: *mut i32,
) -> i32 {
    unsafe { engine5(core::ptr::from_mut(ps).cast(), out.cast(), count, 0,
        dcpu32_gpi::pmgre::QUERY_DEVICE_BITMAP_FORMATS) }
}

#[link_section = ".text.os2.206"]
#[no_mangle]
pub extern "C" fn GPICREATEBITMAP(ps: &mut Gpi<'_>, options: u32, request: &mut CreateBitmap<'_, '_>) -> i32 {
    unsafe { engine7(core::ptr::from_mut(ps).cast(), options, 0, 0, core::ptr::from_mut(request).cast(),
        0, pmgre::CREATE_BITMAP) }
}

#[link_section = ".text.os2.213"]
#[no_mangle]
pub extern "C" fn GPISETBITMAPBITS(ps: &mut Gpi<'_>, start: i32, count: i32, scans: &mut BitmapScans<'_>) -> i32 {
    unsafe { engine8(core::ptr::from_mut(ps).cast(), 0, start, count, core::ptr::from_mut(scans).cast(),
        0, 0, pmgre::SET_BITMAP_BITS) }
}

#[link_section = ".text.os2.214"]
#[no_mangle]
pub extern "C" fn GPIQUERYBITMAPBITS(ps: &mut Gpi<'_>, start: i32, count: i32, scans: &mut BitmapScans<'_>) -> i32 {
    unsafe { engine8(core::ptr::from_mut(ps).cast(), 0, start, count, core::ptr::from_mut(scans).cast(),
        0, 0, pmgre::QUERY_BITMAP_BITS) }
}

/// # Safety
/// For a count from two through four, points must be null or refer to that many readable points.
#[link_section = ".text.os2.215"]
#[no_mangle]
pub unsafe extern "C" fn GPIBITBLT(
    ps: &mut Gpi<'_>, source: &mut BlitSource<'_, '_>, count: i32, points: *const Point,
    rop: i32, options: u32,
) -> i32 {
    if matches!(source, BlitSource::Bitmap(_)) { return 0; }
    unsafe { engine9(core::ptr::from_mut(ps).cast(), core::ptr::from_mut(source).cast(),
        count, points, rop, options, 0, 0, pmgre::BIT_BLT) }
}

#[link_section = ".text.os2.218"]
#[no_mangle]
pub extern "C" fn GPICREATEREGION(
    ps: &mut Gpi<'_>, rects: &RegionRects<'_>, slot: &mut Option<RegionHandle>,
) -> i32 {
    region_query(ps, &mut RegionOperation::Create(rects.rects, slot), pmgre::CREATE_REGION)
}

#[link_section = ".text.os2.219"]
#[no_mangle]
pub extern "C" fn GPISETREGION(ps: &mut Gpi<'_>, region: &RegionHandle, rects: &RegionRects<'_>) -> i32 {
    let mut op = RegionOperation::Set(region, rects.rects);
    unsafe { engine6(core::ptr::from_mut(ps).cast(), 0, core::ptr::from_mut(&mut op).cast(), 0, 0,
        pmgre::SET_REGION) }
}

#[link_section = ".text.os2.220"]
#[no_mangle]
pub extern "C" fn GPIDESTROYREGION(ps: &mut Gpi<'_>, region: &RegionHandle) -> i32 {
    region_effect(ps, &mut RegionOperation::Destroy(region), pmgre::DESTROY_REGION)
}

#[link_section = ".text.os2.221"]
#[no_mangle]
pub extern "C" fn GPICOMBINEREGION(
    ps: &mut Gpi<'_>, dest: &RegionHandle, first: Option<&RegionHandle>, second: Option<&RegionHandle>,
    mode: i32,
) -> i32 {
    let mut op = RegionOperation::Combine(dest, first, second, mode);
    unsafe { engine7(core::ptr::from_mut(ps).cast(), 0, 0, 0, core::ptr::from_mut(&mut op).cast(),
        0, pmgre::COMBINE_REGION) }
}

#[link_section = ".text.os2.222"]
#[no_mangle]
pub extern "C" fn GPIEQUALREGION(ps: &mut Gpi<'_>, first: &RegionHandle, second: &RegionHandle) -> i32 {
    region_query(ps, &mut RegionOperation::Equal(first, second), pmgre::EQUAL_REGION)
}

#[link_section = ".text.os2.223"]
#[no_mangle]
pub extern "C" fn GPIOFFSETREGION(ps: &mut Gpi<'_>, region: &RegionHandle, delta: &Point) -> i32 {
    region_query(ps, &mut RegionOperation::Offset(region, delta), pmgre::OFFSET_REGION)
}

#[link_section = ".text.os2.224"]
#[no_mangle]
pub extern "C" fn GPIPTINREGION(ps: &mut Gpi<'_>, region: &RegionHandle, point: &Point) -> i32 {
    region_query(ps, &mut RegionOperation::Point(region, point), pmgre::POINT_IN_REGION)
}

#[link_section = ".text.os2.225"]
#[no_mangle]
pub extern "C" fn GPIRECTINREGION(ps: &mut Gpi<'_>, region: &RegionHandle, rect: &Rect) -> i32 {
    region_query(ps, &mut RegionOperation::Rectangle(region, rect), pmgre::RECT_IN_REGION)
}

#[link_section = ".text.os2.226"]
#[no_mangle]
pub extern "C" fn GPIQUERYREGIONBOX(ps: &mut Gpi<'_>, region: &RegionHandle, out: &mut Rect) -> i32 {
    region_query(ps, &mut RegionOperation::Bounds(region, out), pmgre::QUERY_REGION_BOX)
}

#[link_section = ".text.os2.227"]
#[no_mangle]
pub extern "C" fn GPIQUERYREGIONRECTS(
    ps: &mut Gpi<'_>, region: &RegionHandle, query: &mut RegionRectQuery<'_>,
) -> i32 {
    let query = RegionRectQuery { bounds: query.bounds, control: query.control, rects: query.rects };
    let mut op = RegionOperation::Rectangles(region, query);
    unsafe { engine7(core::ptr::from_mut(ps).cast(), 0, 0, 0, core::ptr::from_mut(&mut op).cast(),
        0, pmgre::QUERY_REGION_RECTS) }
}

#[link_section = ".text.os2.230"]
#[no_mangle]
pub extern "C" fn GPIQUERYCLIPBOX(ps: &mut Gpi<'_>, out: &mut Rect) -> i32 {
    region_effect(ps, &mut RegionOperation::ClipBox(out), pmgre::QUERY_CLIP_BOX)
}

#[link_section = ".text.os2.228"]
#[no_mangle]
pub extern "C" fn GPISETCLIPREGION<'a>(
    ps: &mut Gpi<'a>, selection: &mut ClipSelection<'a>,
) -> i32 {
    unsafe { engine5(core::ptr::from_mut(ps).cast(), core::ptr::from_mut(selection).cast(),
        0, 0, pmgre::SET_CLIP_REGION) }
}

#[link_section = ".text.os2.229"]
#[no_mangle]
pub extern "C" fn GPIQUERYCLIPREGION(ps: &Gpi<'_>) -> i32 {
    unsafe { engine3(core::ptr::from_ref(ps).cast(), core::ptr::null_mut(), pmgre::QUERY_CLIP_REGION) }
}

#[link_section = ".text.os2.231"]
#[no_mangle]
pub extern "C" fn GPIINTERSECTCLIPRECTANGLE<'a>(
    ps: &mut Gpi<'a>, rect: &Rect, storage: Option<&'a RegionHandle>,
) -> i32 {
    edit_clip(ps, ClipEdit::Intersect(*rect), storage, pmgre::INTERSECT_CLIP_RECTANGLE)
}

#[link_section = ".text.os2.232"]
#[no_mangle]
pub extern "C" fn GPIEXCLUDECLIPRECTANGLE<'a>(
    ps: &mut Gpi<'a>, rect: &Rect, storage: Option<&'a RegionHandle>,
) -> i32 {
    edit_clip(ps, ClipEdit::Exclude(*rect), storage, pmgre::EXCLUDE_CLIP_RECTANGLE)
}

#[link_section = ".text.os2.233"]
#[no_mangle]
pub extern "C" fn GPIOFFSETCLIPREGION<'a>(
    ps: &mut Gpi<'a>, delta: &Point, storage: Option<&'a RegionHandle>,
) -> i32 {
    edit_clip(ps, ClipEdit::Offset(*delta), storage, pmgre::OFFSET_CLIP_REGION)
}

#[inline]
fn edit_clip<'a>(
    ps: &mut Gpi<'a>, edit: ClipEdit, storage: Option<&'a RegionHandle>, selector: u32,
) -> i32 {
    let mut request = ClipRegionEdit { edit, storage };
    unsafe { engine4(core::ptr::from_mut(ps).cast(), core::ptr::from_mut(&mut request).cast(), 0, selector) }
}

#[link_section = ".text.os2.234"]
#[no_mangle]
pub extern "C" fn GPIPAINTREGION(ps: &mut Gpi<'_>, region: &RegionHandle) -> i32 {
    region_effect(ps, &mut RegionOperation::Paint(region), pmgre::PAINT_REGION)
}

#[inline]
fn region_query(ps: &mut Gpi<'_>, op: &mut RegionOperation<'_>, selector: u32) -> i32 {
    unsafe { engine5(core::ptr::from_mut(ps).cast(), core::ptr::from_mut(op).cast(), 0, 0, selector) }
}

#[inline]
fn region_effect(ps: &mut Gpi<'_>, op: &mut RegionOperation<'_>, selector: u32) -> i32 {
    unsafe { engine4(core::ptr::from_mut(ps).cast(), core::ptr::from_mut(op).cast(), 0, selector) }
}

#[link_section = ".text.os2.201"]
#[no_mangle]
pub extern "C" fn GPIIMAGE(ps: &mut Gpi<'_>, format: i32, image: Option<&ImageBits<'_>>) -> i32 {
    let Some(image) = image else { return 0; };
    if format != 0 { return 0; }
    unsafe { engine6(core::ptr::from_mut(ps).cast(), 0, core::ptr::from_ref(image).cast_mut().cast(), 0, 0,
        pmgre::IMAGE) }
}

#[link_section = ".text.os2.144"]
#[no_mangle]
pub extern "C" fn GPISETPATTERNSET(ps: &mut Gpi<'_>, set: i32, segments: Option<&mut SegmentStore<'_>>) -> i32 {
    let Ok(set) = u8::try_from(set) else { return 0; };
    let bundle = AreaBundle { set: u16::from(set), ..AreaBundle::default() };
    set_area_attribute(ps, &bundle, pmgre::AREA_SET_MASK, set == 0, segments)
}

#[link_section = ".text.os2.145"]
#[no_mangle]
pub extern "C" fn GPIQUERYPATTERNSET(ps: &Gpi<'_>, segments: &SegmentStore<'_>) -> i32 {
    if segments.check_attribute_query().is_err() { return -1; }
    i32::from(ps.pattern_set())
}

#[link_section = ".text.os2.146"]
#[no_mangle]
pub extern "C" fn GPISETPATTERN(ps: &mut Gpi<'_>, symbol: i32, segments: Option<&mut SegmentStore<'_>>) -> i32 {
    let Ok(symbol) = u8::try_from(symbol) else { return 0; };
    let bundle = AreaBundle { symbol: u16::from(symbol), ..AreaBundle::default() };
    set_area_attribute(ps, &bundle, pmgre::AREA_SYMBOL_MASK, symbol == 0, segments)
}

#[link_section = ".text.os2.147"]
#[no_mangle]
pub extern "C" fn GPIQUERYPATTERN(ps: &Gpi<'_>, segments: &SegmentStore<'_>) -> i32 {
    if segments.check_attribute_query().is_err() { return -1; }
    i32::from(ps.pattern())
}

#[link_section = ".text.os2.148"]
#[no_mangle]
pub extern "C" fn GPISETPATTERNREFPOINT(ps: &mut Gpi<'_>, point: Option<&Point>, segments: Option<&mut SegmentStore<'_>>) -> i32 {
    let Some(&reference) = point else { return 0; };
    let bundle = AreaBundle { reference, ..AreaBundle::default() };
    set_area_attribute(ps, &bundle, pmgre::AREA_REFERENCE_MASK, reference == Point::default(), segments)
}

#[link_section = ".text.os2.149"]
#[no_mangle]
pub extern "C" fn GPIQUERYPATTERNREFPOINT(ps: &Gpi<'_>, segments: &SegmentStore<'_>, out: Option<&mut Point>) -> i32 {
    let Some(out) = out else { return 0; };
    if segments.check_attribute_query().is_err() { return 0; }
    *out = ps.pattern_ref_point();
    1
}

#[inline]
fn set_area_attribute(
    ps: &mut Gpi<'_>, bundle: &AreaBundle, mask: u32, reset: bool, segments: Option<&mut SegmentStore<'_>>,
) -> i32 {
    let defaults = if reset { mask } else { 0 };
    if segments.is_some() {
        return unsafe { DCPU32_GPI_AREA_ATTR(ps, bundle, mask, defaults, segments) };
    }
    unsafe { engine7(core::ptr::from_mut(ps).cast(), 4, defaults, mask,
        core::ptr::from_ref(bundle).cast(), 0, 0x4218) }
}

unsafe extern "C" {
    static DCPU32_GPI_AREA_ATTR: extern "C" fn(&mut Gpi<'_>, &AreaBundle, u32, u32, Option<&mut SegmentStore<'_>>) -> i32;
    static DCPU32_GPI_SEGMENT_TEXT: for<'a> extern "C" fn(
        &mut Gpi<'_>, &mut SegmentStore<'a>, Option<&Point>, &TextRun<'_>,
        Option<&mut PolylineStorage<'a>>, u32,
    ) -> i32;
}

#[link_section = ".text.os2.189"]
#[no_mangle]
pub extern "C" fn GPICHARSTRING<'a>(
    ps: &mut Gpi<'_>, text: &TextRun<'_>, segments: Option<&mut SegmentStore<'a>>,
    storage: Option<&mut PolylineStorage<'a>>,
) -> i32 {
    if let Some(segments) = segments {
        return unsafe { DCPU32_GPI_SEGMENT_TEXT(ps, segments, None, text, storage, pmgre::CHAR_STRING) };
    }
    unsafe { engine5(core::ptr::from_mut(ps).cast(), core::ptr::from_ref(text).cast_mut().cast(), 0, 0,
        pmgre::CHAR_STRING) }
}

#[link_section = ".text.os2.190"]
#[no_mangle]
pub extern "C" fn GPICHARSTRINGAT<'a>(
    ps: &mut Gpi<'_>, start: Option<&Point>, text: &TextRun<'_>, segments: Option<&mut SegmentStore<'a>>,
    storage: Option<&mut PolylineStorage<'a>>,
) -> i32 {
    let Some(start) = start else { return 0; };
    if let Some(segments) = segments {
        return unsafe { DCPU32_GPI_SEGMENT_TEXT(ps, segments, Some(start), text, storage, pmgre::CHAR_STRING) };
    }
    if set_engine_value(ps, Some(start), pmgre::MOVE) == 0 { return 0; }
    unsafe { engine5(core::ptr::from_mut(ps).cast(), core::ptr::from_ref(text).cast_mut().cast(), 0, 0,
        pmgre::CHAR_STRING) }
}

#[link_section = ".text.os2.191"]
#[no_mangle]
pub extern "C" fn GPICHARSTRINGPOS<'a>(
    ps: &mut Gpi<'_>, text: &TextRun<'_>, segments: Option<&mut SegmentStore<'a>>,
    storage: Option<&mut PolylineStorage<'a>>,
) -> i32 {
    if let Some(segments) = segments {
        return unsafe { DCPU32_GPI_SEGMENT_TEXT(ps, segments, None, text, storage, pmgre::CHAR_STRING_POS) };
    }
    unsafe { engine10(core::ptr::from_mut(ps).cast(), core::ptr::from_ref(text).cast(),
        0, 0, 0, 0, 0, 0, 0, pmgre::CHAR_STRING_POS) }
}

#[link_section = ".text.os2.192"]
#[no_mangle]
pub extern "C" fn GPICHARSTRINGPOSAT<'a>(
    ps: &mut Gpi<'_>, start: Option<&Point>, text: &TextRun<'_>, segments: Option<&mut SegmentStore<'a>>,
    storage: Option<&mut PolylineStorage<'a>>,
) -> i32 {
    let Some(start) = start else { return 0; };
    if let Some(segments) = segments {
        return unsafe { DCPU32_GPI_SEGMENT_TEXT(ps, segments, Some(start), text, storage, pmgre::CHAR_STRING_POS) };
    }
    if set_engine_value(ps, Some(start), pmgre::MOVE) == 0 { return 0; }
    unsafe { engine10(core::ptr::from_mut(ps).cast(), core::ptr::from_ref(text).cast(),
        0, 0, 0, 0, 0, 0, 0, pmgre::CHAR_STRING_POS) }
}

#[link_section = ".text.os2.166"]
#[no_mangle]
pub extern "C" fn GPIQUERYTEXTBOX(ps: &mut Gpi<'_>, segments: &SegmentStore<'_>, query: &mut TextBox<'_>) -> i32 {
    if segments.check_attribute_query().is_err() { return 0; }
    unsafe { engine7(core::ptr::from_mut(ps).cast(), 0, 0, 0, core::ptr::from_mut(query).cast(), 0,
        pmgre::QUERY_TEXT_BOX) }
}

#[link_section = ".text.os2.159"]
#[no_mangle]
pub extern "C" fn GPIQUERYFONTMETRICS(ps: &mut Gpi<'_>, query: &mut FontQuery<'_>) -> i32 {
    unsafe { engine5(core::ptr::from_mut(ps).cast(), core::ptr::from_mut(query).cast(), 0, 0,
        pmgre::QUERY_FONT_METRICS) }
}

#[link_section = ".text.os2.154"]
#[no_mangle]
pub extern "C" fn GPICREATELOGFONT(ps: &mut Gpi<'_>, id: i32, font: &LogicalFont<'_>) -> i32 {
    unsafe { engine6(core::ptr::from_mut(ps).cast(), id as u32, core::ptr::from_ref(font).cast_mut().cast(),
        0, 0, pmgre::CREATE_LOG_FONT) }
}

#[link_section = ".text.os2.152"]
#[no_mangle]
pub extern "C" fn GPILOADFONTS<'a>(ps: &mut Gpi<'a>, request: &mut LoadFonts<'_, 'a>) -> i32 {
    unsafe { engine3(core::ptr::from_mut(ps).cast(), core::ptr::from_mut(request).cast(), pmgre::LOAD_FONTS) }
}

#[link_section = ".text.os2.153"]
#[no_mangle]
pub extern "C" fn GPIUNLOADFONTS<'a>(ps: &mut Gpi<'a>, loaded: &mut Option<&'a [ImageFont<'a>]>) -> i32 {
    unsafe { engine3(core::ptr::from_mut(ps).cast(), core::ptr::from_mut(loaded).cast(), pmgre::UNLOAD_FONTS) }
}

#[link_section = ".text.os2.278"]
#[no_mangle]
pub extern "C" fn GPILOADPUBLICFONTS(request: &mut PublicFontRequest<'_>) -> i32 {
    unsafe { engine3(core::ptr::null_mut(), core::ptr::from_mut(request).cast(), pmgre::LOAD_PUBLIC_FONTS) }
}

#[link_section = ".text.os2.279"]
#[no_mangle]
pub extern "C" fn GPIUNLOADPUBLICFONTS(request: &mut PublicFontRequest<'_>) -> i32 {
    unsafe { engine3(core::ptr::null_mut(), core::ptr::from_mut(request).cast(), pmgre::UNLOAD_PUBLIC_FONTS) }
}

#[link_section = ".text.os2.170"]
#[no_mangle]
pub extern "C" fn GPIQUERYFONTFILEDESCRIPTIONS(request: &mut FontDescriptions<'_>) -> i32 {
    unsafe { engine5(core::ptr::from_mut(request).cast(), core::ptr::null_mut(), 0, 0,
        pmgre::QUERY_FONT_FILE_DESCRIPTIONS) }
}

#[link_section = ".text.os2.155"]
#[no_mangle]
pub extern "C" fn GPIDELETESETID(ps: &mut Gpi<'_>, id: i32) -> i32 {
    unsafe { engine4(core::ptr::from_mut(ps).cast(), core::ptr::without_provenance_mut(id as u32 as usize),
        0, pmgre::DELETE_SET_ID) }
}

#[link_section = ".text.os2.156"]
#[no_mangle]
pub extern "C" fn GPIQUERYNUMBERSETIDS(ps: &mut Gpi<'_>) -> i32 {
    unsafe { engine4(core::ptr::from_mut(ps).cast(), core::ptr::null_mut(), 0, pmgre::QUERY_NUMBER_SET_IDS) }
}

#[link_section = ".text.os2.157"]
#[no_mangle]
pub extern "C" fn GPIQUERYSETIDS(ps: &mut Gpi<'_>, sets: &mut SetIds<'_>) -> i32 {
    unsafe { engine8(core::ptr::from_mut(ps).cast(), 0, 0, 0, core::ptr::from_mut(sets).cast(),
        0, 0, pmgre::QUERY_SET_IDS) }
}

#[link_section = ".text.os2.158"]
#[no_mangle]
pub extern "C" fn GPIQUERYFONTS(ps: &mut Gpi<'_>, fonts: &mut FontList<'_>) -> i32 {
    unsafe { engine8(core::ptr::from_mut(ps).cast(), 0, 0, 0, core::ptr::from_mut(fonts).cast(),
        0, 0, pmgre::QUERY_FONTS) }
}

#[link_section = ".text.os2.171"]
#[no_mangle]
pub extern "C" fn GPISETCHARSET(ps: &mut Gpi<'_>, id: i32, segments: Option<&mut SegmentStore<'_>>) -> i32 {
    let Ok(id) = u8::try_from(id) else { return 0; };
    if let Some(segments) = segments {
        return unsafe { DCPU32_GPI_SEGMENT_STYLE(ps, segments, 0x38, id) };
    }
    set_character_attribute(ps, pmgre::CHAR_SET_MASK, 12, [id, 0], id == 0)
}

#[link_section = ".text.os2.172"]
#[no_mangle]
pub extern "C" fn GPIQUERYCHARSET(ps: &Gpi<'_>, segments: &SegmentStore<'_>) -> i32 {
    if segments.check_attribute_query().is_err() { return -1; }
    i32::from(ps.char_set())
}

#[inline]
fn set_character_attribute<const N: usize>(
    ps: &mut Gpi<'_>, mask: u32, offset: usize, bytes: [u8; N], reset: bool,
) -> i32 {
    // GREENTRY7 reads only the field selected by mask and defaults.
    let mut bundle = [core::mem::MaybeUninit::<u8>::uninit(); 42];
    for (field, value) in bundle[offset..offset + N].iter_mut().zip(bytes) {
        field.write(value);
    }
    let defaults = if reset { mask } else { 0 };
    unsafe { engine7(core::ptr::from_mut(ps).cast(), 2, defaults, mask,
        core::ptr::from_ref(&bundle).cast(), 0, 0x4218) }
}

#[inline]
fn set_character_point(
    ps: &mut Gpi<'_>, point: Option<&Point>, mask: u32, offset: usize, reset_zero: bool,
    segments: Option<&mut SegmentStore<'_>>,
) -> i32 {
    let Some(&point) = point else { return 0; };
    if let Some(segments) = segments {
        return unsafe { DCPU32_GPI_SEGMENT_CHAR_POINT(ps, segments, &point, mask) };
    }
    let [a, b, c, d] = point.x.to_le_bytes();
    let [e, f, g, h] = point.y.to_le_bytes();
    set_character_attribute(ps, mask, offset, [a, b, c, d, e, f, g, h], reset_zero && point == Point::default())
}

#[link_section = ".text.os2.173"]
#[no_mangle]
pub extern "C" fn GPISETCHARBOX(ps: &mut Gpi<'_>, size: Option<&Point>, segments: Option<&mut SegmentStore<'_>>) -> i32 {
    set_character_point(ps, size, pmgre::CHAR_BOX_MASK, 16, false, segments)
}

#[link_section = ".text.os2.97"]
#[no_mangle]
pub extern "C" fn GPISETATTRS(
    ps: &mut Gpi<'_>, primitive: u32, mask: u32, defaults: u32, bundle: &AttributeInput<'_>,
) -> i32 {
    unsafe { engine7(core::ptr::from_mut(ps).cast(), primitive, defaults, mask,
        core::ptr::from_ref(bundle).cast(), pmgre::SIZED_ATTRIBUTE_BUNDLE, pmgre::SET_ATTRS) }
}

#[link_section = ".text.os2.98"]
#[no_mangle]
pub extern "C" fn GPIQUERYATTRS(
    ps: &mut Gpi<'_>, segments: &SegmentStore<'_>, primitive: u32, mask: u32, bundle: &mut AttributeOutput<'_>,
) -> i32 {
    if segments.check_attribute_query().is_err() { return -1; }
    unsafe { engine6(core::ptr::from_mut(ps).cast(), primitive, core::ptr::from_mut(bundle).cast(),
        mask, 0, pmgre::QUERY_ATTRS) }
}

unsafe extern "C" {
    static DCPU32_GPI_QUERY_CHAR_BOX: extern "C" fn(&Gpi<'_>, &mut Point) -> i32;
    static DCPU32_GPI_SEGMENT_CHAR_POINT: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, &Point, u32) -> i32;
}

#[link_section = ".text.os2.174"]
#[no_mangle]
pub extern "C" fn GPIQUERYCHARBOX(ps: &Gpi<'_>, segments: &SegmentStore<'_>, size: Option<&mut Point>) -> i32 {
    let Some(size) = size else { return 0; };
    if segments.check_attribute_query().is_err() { return 0; }
    unsafe { DCPU32_GPI_QUERY_CHAR_BOX(ps, size) }
}

#[link_section = ".text.os2.175"]
#[no_mangle]
pub extern "C" fn GPISETCHARANGLE(ps: &mut Gpi<'_>, angle: Option<&Point>, segments: Option<&mut SegmentStore<'_>>) -> i32 {
    set_character_point(ps, angle, pmgre::CHAR_ANGLE_MASK, 24, true, segments)
}

#[link_section = ".text.os2.176"]
#[no_mangle]
pub extern "C" fn GPIQUERYCHARANGLE(ps: &Gpi<'_>, segments: &SegmentStore<'_>, out: Option<&mut Point>) -> i32 {
    let Some(out) = out else { return 0; };
    if segments.check_attribute_query().is_err() { return 0; }
    *out = ps.char_angle();
    1
}

#[link_section = ".text.os2.177"]
#[no_mangle]
pub extern "C" fn GPISETCHARSHEAR(ps: &mut Gpi<'_>, shear: Option<&Point>, segments: Option<&mut SegmentStore<'_>>) -> i32 {
    set_character_point(ps, shear, pmgre::CHAR_SHEAR_MASK, 32, true, segments)
}

#[link_section = ".text.os2.178"]
#[no_mangle]
pub extern "C" fn GPIQUERYCHARSHEAR(ps: &Gpi<'_>, segments: &SegmentStore<'_>, out: Option<&mut Point>) -> i32 {
    let Some(out) = out else { return 0; };
    if segments.check_attribute_query().is_err() { return 0; }
    *out = ps.char_shear();
    1
}

#[link_section = ".text.os2.179"]
#[no_mangle]
pub extern "C" fn GPISETCHARDIRECTION(ps: &mut Gpi<'_>, direction: i32, segments: Option<&mut SegmentStore<'_>>) -> i32 {
    let Ok(direction) = u8::try_from(direction) else { return 0; };
    if let Some(segments) = segments {
        return unsafe { DCPU32_GPI_SEGMENT_STYLE(ps, segments, 0x3a, direction) };
    }
    set_character_attribute(ps, pmgre::CHAR_DIRECTION_MASK, 40, u16::from(direction).to_le_bytes(), false)
}

#[link_section = ".text.os2.180"]
#[no_mangle]
pub extern "C" fn GPIQUERYCHARDIRECTION(ps: &Gpi<'_>, segments: &SegmentStore<'_>) -> i32 {
    if segments.check_attribute_query().is_err() { return -1; }
    ps.char_direction()
}

#[link_section = ".text.os2.181"]
#[no_mangle]
pub extern "C" fn GPISETCHARMODE(ps: &mut Gpi<'_>, mode: i32, segments: Option<&mut SegmentStore<'_>>) -> i32 {
    let reset = !(dcpu32_gpi::CM_MODE1..=dcpu32_gpi::CM_MODE3).contains(&mode);
    if let Some(segments) = segments {
        return unsafe { DCPU32_GPI_SEGMENT_STYLE(ps, segments, 0x39, if reset { 0 } else { mode as u8 }) };
    }
    set_character_attribute(ps, pmgre::CHAR_MODE_MASK, 14, (mode as u16).to_le_bytes(), reset)
}

#[link_section = ".text.os2.182"]
#[no_mangle]
pub extern "C" fn GPIQUERYCHARMODE(ps: &Gpi<'_>, segments: &SegmentStore<'_>) -> i32 {
    if segments.check_attribute_query().is_err() { return -1; }
    ps.char_mode()
}

#[link_section = ".text.os2.160"]
#[no_mangle]
pub extern "C" fn GPIQUERYKERNINGPAIRS(ps: &mut Gpi<'_>, query: &mut FontQuery<'_>) -> i32 {
    unsafe { engine5(core::ptr::from_mut(ps).cast(), core::ptr::from_mut(query).cast(), 0, 0,
        pmgre::QUERY_KERNING_PAIRS) }
}

#[link_section = ".text.os2.161"]
#[no_mangle]
pub extern "C" fn GPIQUERYWIDTHTABLE(ps: &mut Gpi<'_>, query: &mut FontQuery<'_>) -> i32 {
    unsafe { engine6(core::ptr::from_mut(ps).cast(), 0, core::ptr::from_mut(query).cast(), 0, 0,
        pmgre::QUERY_WIDTH_TABLE) }
}

#[link_section = ".text.os2.260"]
#[no_mangle]
pub extern "C" fn GPIQUERYCHARSTRINGPOS(
    ps: &mut Gpi<'_>, segments: &SegmentStore<'_>, query: &mut TextPositions<'_>,
) -> i32 {
    query_text_positions(ps, segments, core::ptr::null(), query)
}

#[link_section = ".text.os2.261"]
#[no_mangle]
pub extern "C" fn GPIQUERYCHARSTRINGPOSAT(
    ps: &mut Gpi<'_>, segments: &SegmentStore<'_>, start: Option<&Point>, query: &mut TextPositions<'_>,
) -> i32 {
    let Some(start) = start else { return 0; };
    query_text_positions(ps, segments, start, query)
}

#[inline]
fn query_text_positions(
    ps: &mut Gpi<'_>, segments: &SegmentStore<'_>, start: *const Point, query: &mut TextPositions<'_>,
) -> i32 {
    if segments.check_attribute_query().is_err() { return 0; }
    unsafe { engine9(core::ptr::from_mut(ps).cast(), core::ptr::from_mut(query).cast(),
        0, start, 0, 0, 0, 0, pmgre::QUERY_TEXT_POSITIONS) }
}

#[link_section = ".text.os2.284"]
#[no_mangle]
pub extern "C" fn GPIWCBITBLT<'a>(
    ps: &mut Gpi<'_>, bitmap: Option<&'a Bitmap<'a>>, points: &[Point; 4], rop: i32, options: u32,
    segments: Option<&mut SegmentStore<'a>>,
) -> i32 {
    if let Some(segments) = segments {
        return unsafe { DCPU32_GPI_SEGMENT_WCBITBLT(ps, segments, bitmap, points, rop, options) };
    }
    let mut source = BlitSource::Bitmap(bitmap);
    unsafe { engine9(core::ptr::from_mut(ps).cast(), core::ptr::from_mut(&mut source).cast(),
        4, points.as_ptr(), rop, options, 0, 0, pmgre::BIT_BLT) }
}

#[link_section = ".text.os2.207"]
#[no_mangle]
pub extern "C" fn GPIDELETEBITMAP(slot: &mut Option<Bitmap<'_>>) -> i32 {
    unsafe { engine3(core::ptr::from_mut(slot).cast(), core::ptr::null_mut(), pmgre::DELETE_BITMAP) }
}

#[link_section = ".text.os2.208"]
#[no_mangle]
pub extern "C" fn GPISETBITMAP<'a>(ps: &mut Gpi<'a>, slot: &mut Option<Bitmap<'a>>) -> i32 {
    unsafe {
        engine4(core::ptr::from_mut(ps).cast(), core::ptr::from_mut(slot).cast(),
            0, dcpu32_gpi::pmgre::SET_BITMAP)
    }
}

#[link_section = ".text.os2.209"]
#[no_mangle]
pub extern "C" fn GPISETBITMAPDIMENSION(bitmap: Option<&Bitmap<'_>>, size: Option<&Point>) -> i32 {
    bitmap_metadata(bitmap, size.map_or(core::ptr::null_mut(), |p| core::ptr::from_ref(p).cast_mut().cast()),
        dcpu32_gpi::pmgre::SET_BITMAP_DIMENSION)
}

#[link_section = ".text.os2.210"]
#[no_mangle]
pub extern "C" fn GPIQUERYBITMAPDIMENSION(bitmap: Option<&Bitmap<'_>>, size: Option<&mut Point>) -> i32 {
    bitmap_metadata(bitmap, size.map_or(core::ptr::null_mut(), |p| core::ptr::from_mut(p).cast()),
        dcpu32_gpi::pmgre::QUERY_BITMAP_DIMENSION)
}

#[link_section = ".text.os2.212"]
#[no_mangle]
pub extern "C" fn GPIQUERYBITMAPPARAMETERS(bitmap: Option<&Bitmap<'_>>, header: Option<&mut [u8; 12]>) -> i32 {
    bitmap_metadata(bitmap, header.map_or(core::ptr::null_mut(), |p| core::ptr::from_mut(p).cast()),
        dcpu32_gpi::pmgre::QUERY_BITMAP_PARAMETERS)
}

#[inline]
fn bitmap_metadata(bitmap: Option<&Bitmap<'_>>, data: *mut (), selector: u32) -> i32 {
    let handle = bitmap.map_or(core::ptr::null_mut(), |bitmap| core::ptr::from_ref(bitmap).cast_mut().cast());
    unsafe { engine4(handle, data, 0, selector) }
}

// The native caller supplies the segment store associated with this PS.
#[link_section = ".text.os2.17"]
#[no_mangle]
pub extern "C" fn GPISETDRAWCONTROL(
    ps: &mut Gpi<'_>,
    segments: &dcpu32_gpi::segments::SegmentStore<'_>,
    control: i32,
    value: i32,
) -> i32 {
    match ps.prepare_draw_control(segments, control, value) {
        Ok(Some(mask)) => unsafe {
            engine5((ps as *mut Gpi<'_>).cast(), core::ptr::without_provenance_mut(mask as usize),
                mask as i32 * value, 0, dcpu32_gpi::pmgre::SET_DRAW_CONTROL)
        },
        Ok(None) => 1,
        Err(_) => 0,
    }
}

#[link_section = ".text.os2.18"]
#[no_mangle]
pub extern "C" fn GPIQUERYDRAWCONTROL(ps: &Gpi<'_>, control: i32) -> i32 {
    use dcpu32_gpi::{DCTL_BOUNDARY, DCTL_CORRELATE, DCTL_DISPLAY, DCTL_DYNAMIC, DCTL_ERASE};
    if ps.validate_draw_control(control).is_err() {
        return -1;
    }
    let mask = match control {
        DCTL_DISPLAY => 1,
        DCTL_BOUNDARY => 2,
        DCTL_CORRELATE => 4,
        DCTL_ERASE => return i32::from(ps.erase_before_draw()),
        DCTL_DYNAMIC => return i32::from(ps.refresh_dynamics()),
        _ => return -1,
    };
    let flags = unsafe { engine3(core::ptr::from_ref(ps).cast(), core::ptr::null_mut(), pmgre::QUERY_DRAW_CONTROL) };
    if flags < 0 { flags } else { i32::from(flags & mask != 0) }
}

#[link_section = ".text.os2.113"]
#[no_mangle]
pub extern "C" fn GPIQUERYMIX(ps: &Gpi<'_>) -> i32 {
    ps.mix() as i32
}

#[link_section = ".text.os2.115"]
#[no_mangle]
pub extern "C" fn GPIQUERYBACKMIX(ps: &Gpi<'_>) -> i32 {
    ps.back_mix() as i32
}

#[link_section = ".text.os2.119"]
#[no_mangle]
pub extern "C" fn GPIQUERYLINEWIDTH(ps: &Gpi<'_>) -> i32 {
    ps.line_width()
}

#[link_section = ".text.os2.121"]
#[no_mangle]
pub extern "C" fn GPIQUERYLINEWIDTHGEOM(ps: &Gpi<'_>) -> i32 {
    ps.line_width_geom()
}

#[link_section = ".text.os2.123"]
#[no_mangle]
pub extern "C" fn GPIQUERYLINEEND(ps: &Gpi<'_>) -> i32 {
    ps.line_end()
}

#[link_section = ".text.os2.118"]
#[no_mangle]
pub extern "C" fn GPISETLINEWIDTH(ps: &mut Gpi<'_>, value: i32, segments: Option<&mut SegmentStore<'_>>) -> i32 {
    unsafe { DCPU32_GPI_LINE_ATTR(ps, 0x11, value, segments) }
}

#[link_section = ".text.os2.120"]
#[no_mangle]
pub extern "C" fn GPISETLINEWIDTHGEOM(ps: &mut Gpi<'_>, value: i32, segments: Option<&mut SegmentStore<'_>>) -> i32 {
    unsafe { DCPU32_GPI_LINE_ATTR(ps, 0x15, value, segments) }
}

#[link_section = ".text.os2.122"]
#[no_mangle]
pub extern "C" fn GPISETLINEEND(ps: &mut Gpi<'_>, value: i32, segments: Option<&mut SegmentStore<'_>>) -> i32 {
    unsafe { DCPU32_GPI_LINE_ATTR(ps, 0x1a, value, segments) }
}

unsafe extern "C" {
    static DCPU32_GPI_LINE_ATTR: extern "C" fn(&mut Gpi<'_>, u32, i32, Option<&mut SegmentStore<'_>>) -> i32;
}

#[link_section = ".text.os2.112"]
#[no_mangle]
pub extern "C" fn GPISETMIX(ps: &mut Gpi<'_>, mode: i32, segments: Option<&mut SegmentStore<'_>>) -> i32 {
    set_paint_attribute(ps, 3, mode, segments)
}

#[link_section = ".text.os2.114"]
#[no_mangle]
pub extern "C" fn GPISETBACKMIX(ps: &mut Gpi<'_>, mode: i32, segments: Option<&mut SegmentStore<'_>>) -> i32 {
    set_paint_attribute(ps, 4, mode, segments)
}

#[inline]
fn set_engine_value<T>(ps: &mut Gpi<'_>, value: Option<&T>, selector: u32) -> i32 {
    let argument = value.map_or(core::ptr::null_mut(), |v| core::ptr::from_ref(v).cast_mut().cast());
    unsafe { engine4((ps as *mut Gpi<'_>).cast(), argument, 0, selector) }
}

#[link_section = ".text.os2.126"]
#[no_mangle]
pub extern "C" fn GPISETCURRENTPOSITION(
    ps: &mut Gpi<'_>, point: Option<&Point>, segments: Option<&mut SegmentStore<'_>>,
) -> i32 {
    let Some(point) = point else { return 0; };
    if segments.is_some() || ps.attr_mode() == dcpu32_gpi::AM_PRESERVE {
        return unsafe { DCPU32_GPI_SET_POSITION(ps, point, segments) };
    }
    set_engine_value(ps, Some(point), dcpu32_gpi::pmgre::MOVE)
}

#[link_section = ".text.os2.127"]
#[no_mangle]
pub extern "C" fn GPIQUERYCURRENTPOSITION(
    ps: &Gpi<'_>, point: Option<&mut Point>, segments: Option<&SegmentStore<'_>>,
) -> i32 {
    let Some(point) = point else { return 0 };
    if segments.is_some_and(|segments| segments.check_attribute_query().is_err()) { return 0; }
    *point = ps.position();
    1
}

#[link_section = ".text.os2.128"]
#[no_mangle]
pub extern "C" fn GPIMOVE(
    ps: &mut Gpi<'_>, point: Option<&Point>, segments: Option<&mut SegmentStore<'_>>,
) -> i32 {
    let Some(point) = point else { return 0; };
    if let Some(segments) = segments {
        unsafe { DCPU32_GPI_SEGMENT_POINT(ps, segments, point, pmgre::MOVE) }
    } else {
        set_engine_value(ps, Some(point), pmgre::MOVE)
    }
}

#[link_section = ".text.os2.134"]
#[no_mangle]
pub extern "C" fn GPISETARCPARAMS(
    ps: &mut Gpi<'_>, value: Option<&ArcParams>, segments: Option<&mut SegmentStore<'_>>,
) -> i32 {
    let Some(value) = value else { return 0; };
    if let Some(segments) = segments {
        unsafe { DCPU32_GPI_SEGMENT_ARC_PARAMS(ps, segments, value) }
    } else {
        set_engine_value(ps, Some(value), dcpu32_gpi::pmgre::SET_ARC_PARAMS)
    }
}

#[link_section = ".text.os2.135"]
#[no_mangle]
pub extern "C" fn GPIQUERYARCPARAMS(ps: &Gpi<'_>, out: Option<&mut ArcParams>) -> i32 {
    let Some(out) = out else { return 0 };
    *out = ps.arc_params();
    1
}

#[link_section = ".text.os2.136"]
#[no_mangle]
pub extern "C" fn GPIPOINTARC(
    ps: &mut Gpi<'_>, points: Option<&[Point; 2]>, segments: Option<&mut SegmentStore<'_>>,
) -> i32 {
    let Some(points) = points else { return 0; };
    if let Some(segments) = segments {
        unsafe { DCPU32_GPI_SEGMENT_POINT_ARC(ps, segments, points) }
    } else {
        set_engine_value(ps, Some(points), pmgre::POINT_ARC)
    }
}

extern "C" {
    static DCPU32_GPI_SET_POSITION: extern "C" fn(&mut Gpi<'_>, &Point, Option<&mut SegmentStore<'_>>) -> i32;
    static DCPU32_GPI_SEGMENT_POINT: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, &Point, u32) -> i32;
    static DCPU32_GPI_SEGMENT_POINT_ORDERS: for<'a> unsafe extern "C" fn(
        &mut Gpi<'_>, &mut SegmentStore<'a>, *const Point, i32, Option<&mut PolylineStorage<'a>>, u32,
    ) -> i32;
    static DCPU32_GPI_SEGMENT_FILLET_SHARP: for<'a> unsafe extern "C" fn(
        &mut Gpi<'_>, &mut SegmentStore<'a>, *const Point, i32, *const i32, Option<&mut PolylineStorage<'a>>,
    ) -> i32;
    static DCPU32_GPI_SEGMENT_ARC_PARAMS: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, &ArcParams) -> i32;
    static DCPU32_GPI_SEGMENT_POINT_ARC: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, &[Point; 2]) -> i32;
}

#[link_section = ".text.os2.193"]
#[no_mangle]
pub extern "C" fn GPISETMARKERSET(ps: &mut Gpi<'_>, id: i32, segments: Option<&mut SegmentStore<'_>>) -> i32 {
    let Ok(set) = u8::try_from(id) else { return 0; };
    if let Some(segments) = segments {
        return unsafe { DCPU32_GPI_SEGMENT_STYLE(ps, segments, 0x3c, set) };
    }
    let bundle = MarkerBundle { set: u16::from(set), ..MarkerBundle::default() };
    let mask = dcpu32_gpi::marker::SET_MASK;
    let defaults = if set == 0 { mask } else { 0 };
    unsafe { engine7(core::ptr::from_mut(ps).cast(), 3, defaults, mask,
        core::ptr::from_ref(&bundle).cast(), 0, pmgre::SET_ATTRS) }
}

#[link_section = ".text.os2.194"]
#[no_mangle]
pub extern "C" fn GPIQUERYMARKERSET(ps: &Gpi<'_>, segments: &SegmentStore<'_>) -> i32 {
    if segments.check_attribute_query().is_err() { return -1; }
    i32::from(ps.marker_set())
}

#[link_section = ".text.os2.195"]
#[no_mangle]
pub extern "C" fn GPISETMARKER(ps: &mut Gpi<'_>, symbol: i32, segments: Option<&mut SegmentStore<'_>>) -> i32 {
    let Ok(symbol) = u8::try_from(symbol) else { return 0 };
    if let Some(segments) = segments {
        return unsafe { DCPU32_GPI_SEGMENT_STYLE(ps, segments, 0x29, symbol) };
    }
    let bundle = MarkerBundle { symbol: u16::from(symbol), ..MarkerBundle::default() };
    let defaults = if symbol == 0 { SYMBOL_MASK } else { 0 };
    unsafe { engine7((ps as *mut Gpi<'_>).cast(), 3, defaults, SYMBOL_MASK, core::ptr::from_ref(&bundle).cast(), 0, 0x4218) }
}

unsafe extern "C" {
    static DCPU32_GPI_SEGMENT_STYLE: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, u32, u8) -> i32;
}

#[link_section = ".text.os2.196"]
#[no_mangle]
pub extern "C" fn GPIQUERYMARKER(ps: &Gpi<'_>) -> i32 {
    i32::from(ps.query_marker())
}

#[link_section = ".text.os2.197"]
#[no_mangle]
pub extern "C" fn GPISETMARKERBOX(ps: &mut Gpi<'_>, size: Option<&Point>, segments: Option<&mut SegmentStore<'_>>) -> i32 {
    let Some(&cell) = size else { return 0 };
    if segments.is_some() {
        return unsafe { DCPU32_GPI_MARKER_BOX(ps, &cell, segments) };
    }
    let bundle = MarkerBundle { cell, ..MarkerBundle::default() };
    unsafe { engine7((ps as *mut Gpi<'_>).cast(), 3, 0, BOX_MASK, core::ptr::from_ref(&bundle).cast(), 0, 0x4218) }
}

#[link_section = ".text.os2.198"]
#[no_mangle]
pub extern "C" fn GPIQUERYMARKERBOX(ps: &Gpi<'_>, size: Option<&mut Point>, segments: Option<&SegmentStore<'_>>) -> i32 {
    let Some(size) = size else { return 0 };
    if segments.is_some_and(|segments| segments.check_attribute_query().is_err()) { return 0; }
    let (width, height) = ps.marker_box();
    *size = Point::new(width, height);
    1
}

unsafe extern "C" {
    static DCPU32_GPI_MARKER_BOX: extern "C" fn(&mut Gpi<'_>, &Point, Option<&mut SegmentStore<'_>>) -> i32;
}

#[link_section = ".text.os2.199"]
#[no_mangle]
pub extern "C" fn GPIMARKER(
    ps: &mut Gpi<'_>, point: Option<&Point>, segments: Option<&mut SegmentStore<'_>>,
) -> i32 {
    let Some(point) = point else { return 0; };
    if let Some(segments) = segments {
        return unsafe { DCPU32_GPI_SEGMENT_POINT(ps, segments, point, pmgre::POLY_MARKER) };
    }
    if set_engine_value(ps, Some(point), pmgre::MOVE) == 0 {
        return 0;
    }
    unsafe { engine5((ps as *mut Gpi<'_>).cast(), core::ptr::null_mut(), 0, 0, dcpu32_gpi::pmgre::POLY_MARKER) }
}

/// # Safety
/// For a positive count, points must identify that many readable POINTL values.
#[link_section = ".text.os2.200"]
#[no_mangle]
pub unsafe extern "C" fn GPIPOLYMARKER<'a>(
    ps: &mut Gpi<'_>, count: i32, points: *const Point,
    segments: Option<&mut SegmentStore<'a>>, storage: Option<&mut PolylineStorage<'a>>,
) -> i32 {
    if count == 0 {
        return 1;
    }
    if count < 0 || count as usize > isize::MAX as usize / core::mem::size_of::<Point>() || points.is_null() || !points.is_aligned() {
        return 0;
    }
    if let Some(segments) = segments {
        return unsafe { DCPU32_GPI_SEGMENT_POINT_ORDERS(ps, segments, points, count, storage, pmgre::POLY_MARKER) };
    }
    if set_engine_value(ps, Some(unsafe { &*points }), dcpu32_gpi::pmgre::MOVE) == 0 {
        return 0;
    }
    unsafe { engine5((ps as *mut Gpi<'_>).cast(), points.add(1).cast_mut().cast(), count - 1, 0, dcpu32_gpi::pmgre::POLY_MARKER) }
}

#[link_section = ".text.os2.129"]
#[no_mangle]
pub extern "C" fn GPILINE(
    ps: &mut Gpi<'_>, point: Option<&Point>, segments: Option<&mut SegmentStore<'_>>,
) -> i32 {
    let Some(point) = point else { return 0 };
    if let Some(segments) = segments {
        unsafe { DCPU32_GPI_SEGMENT_POINT(ps, segments, point, pmgre::POLY_LINE) }
    } else {
        unsafe { engine5((ps as *mut Gpi<'_>).cast(), core::ptr::from_ref(point).cast_mut().cast(), 1, 0, pmgre::POLY_LINE) }
    }
}

/// # Safety
/// For a positive count, points must identify that many readable POINTL values.
#[link_section = ".text.os2.130"]
#[no_mangle]
pub unsafe extern "C" fn GPIPOLYLINE<'a>(
    ps: &mut Gpi<'_>, count: i32, points: *const Point,
    segments: Option<&mut SegmentStore<'a>>, storage: Option<&mut PolylineStorage<'a>>,
) -> i32 {
    if let Some(segments) = segments {
        unsafe { DCPU32_GPI_SEGMENT_POINT_ORDERS(ps, segments, points, count, storage, pmgre::POLY_LINE) }
    } else {
        unsafe { engine5((ps as *mut Gpi<'_>).cast(), points.cast_mut().cast(), count, 0, pmgre::POLY_LINE) }
    }
}

/// # Safety
/// A non-null points array for a positive count must contain count initialized POINTL values.
#[link_section = ".text.os2.139"]
#[no_mangle]
pub unsafe extern "C" fn GPIPOLYFILLET<'a>(
    ps: &mut Gpi<'_>, count: i32, points: *const Point,
    segments: Option<&mut SegmentStore<'a>>, storage: Option<&mut PolylineStorage<'a>>,
) -> i32 {
    if let Some(segments) = segments {
        unsafe { DCPU32_GPI_SEGMENT_POINT_ORDERS(ps, segments, points, count, storage, pmgre::POLY_FILLET) }
    } else {
        unsafe { engine5(core::ptr::from_mut(ps).cast(), points.cast_mut().cast(), count, 0, pmgre::POLY_FILLET) }
    }
}

/// # Safety
/// For a valid count the non-null arrays must hold count POINTL and count / 2 FIXED values.
#[link_section = ".text.os2.140"]
#[no_mangle]
pub unsafe extern "C" fn GPIPOLYFILLETSHARP<'a>(
    ps: &mut Gpi<'_>, count: i32, points: *const Point, sharpness: *const i32,
    segments: Option<&mut SegmentStore<'a>>, storage: Option<&mut PolylineStorage<'a>>,
) -> i32 {
    if let Some(segments) = segments {
        unsafe { DCPU32_GPI_SEGMENT_FILLET_SHARP(ps, segments, points, count, sharpness, storage) }
    } else {
        unsafe { engine6(core::ptr::from_mut(ps).cast(), count as u32, points.cast_mut().cast(),
            sharpness.expose_provenance() as u32, 0, pmgre::POLY_FILLET_SHARP) }
    }
}

/// # Safety
/// For a positive count, points must identify that many readable POINTL values.
#[link_section = ".text.os2.141"]
#[no_mangle]
pub unsafe extern "C" fn GPIPOLYSPLINE<'a>(
    ps: &mut Gpi<'_>, count: i32, points: *const Point,
    segments: Option<&mut SegmentStore<'a>>, storage: Option<&mut PolylineStorage<'a>>,
) -> i32 {
    if let Some(segments) = segments {
        unsafe { DCPU32_GPI_SEGMENT_POINT_ORDERS(ps, segments, points, count, storage, pmgre::POLY_SPLINE) }
    } else {
        unsafe { engine5((ps as *mut Gpi<'_>).cast(), points.cast_mut().cast(), count, 0, pmgre::POLY_SPLINE) }
    }
}

#[link_section = ".text.os2.216"]
#[no_mangle]
pub extern "C" fn GPISETPEL(ps: &mut Gpi<'_>, point: Option<&Point>) -> i32 {
    set_engine_value(ps, point, dcpu32_gpi::pmgre::SET_PEL)
}

#[link_section = ".text.os2.217"]
#[no_mangle]
pub extern "C" fn GPIQUERYPEL(ps: &mut Gpi<'_>, point: Option<&Point>) -> i32 {
    set_engine_value(ps, point, dcpu32_gpi::pmgre::QUERY_PEL)
}

#[link_section = ".text.os2.42"]
#[no_mangle]
pub extern "C" fn GPIRESETBOUNDARYDATA(ps: &mut Gpi<'_>) -> i32 {
    unsafe { engine4((ps as *mut Gpi<'_>).cast(), core::ptr::without_provenance_mut(1), 0,
        dcpu32_gpi::pmgre::RESET_BOUNDS) }
}

#[link_section = ".text.os2.43"]
#[no_mangle]
pub extern "C" fn GPIQUERYBOUNDARYDATA(ps: &mut Gpi<'_>, out: Option<&mut Rect>) -> i32 {
    let Some(out) = out else { return 0 };
    unsafe { engine5((ps as *mut Gpi<'_>).cast(), core::ptr::from_mut(out).cast(), 0, 0,
        dcpu32_gpi::pmgre::QUERY_BOUNDS) }
}

#[link_section = ".text.os2.16"]
#[no_mangle]
pub extern "C" fn GPIERASE(ps: &mut Gpi<'_>) -> i32 {
    unsafe { engine3(core::ptr::from_mut(ps).cast(), core::ptr::null_mut(), pmgre::ERASE) }
}

#[link_section = ".text.os2.131"]
#[no_mangle]
pub extern "C" fn GPIBOX(
    ps: &mut Gpi<'_>, style: i32, corner: Option<&Point>, horizontal: i32, vertical: i32,
    segments: Option<&mut SegmentStore<'_>>,
) -> i32 {
    use dcpu32_gpi::pmgre;
    let selector = match style {
        1 => pmgre::FILL_BOX,
        2 => pmgre::FRAME_BOX,
        3 => pmgre::FRAME_FILL_BOX,
        _ => return 0,
    };
    let Some(corner) = corner else { return 0 };
    let geometry = [corner.x, corner.y, horizontal, vertical];
    if let Some(segments) = segments {
        return unsafe { DCPU32_GPI_SEGMENT_BOX(ps, segments, &geometry, selector) };
    }
    set_engine_value(ps, Some(&geometry), selector)
}

#[link_section = ".text.os2.137"]
#[no_mangle]
pub extern "C" fn GPIFULLARC(
    ps: &mut Gpi<'_>, style: i32, scale: i32, segments: Option<&mut SegmentStore<'_>>,
) -> i32 {
    use dcpu32_gpi::pmgre;
    let selector = match style {
        1 => pmgre::FILL_ARC,
        2 => pmgre::FRAME_ARC,
        3 => pmgre::FRAME_FILL_ARC,
        _ => return 0,
    };
    if let Some(segments) = segments {
        return unsafe { DCPU32_GPI_SEGMENT_FULL_ARC(ps, segments, scale, selector) };
    }
    unsafe {
        engine4((ps as *mut Gpi<'_>).cast(), core::ptr::without_provenance_mut(scale as u32 as usize),
            0, selector)
    }
}

#[link_section = ".text.os2.138"]
#[no_mangle]
pub extern "C" fn GPIPARTIALARC<'a>(
    ps: &mut Gpi<'_>, center: Option<&Point>, scale: i32, start: i32, sweep: i32,
    segments: Option<&mut SegmentStore<'a>>, storage: Option<&mut PolylineStorage<'a>>,
) -> i32 {
    let Some(center) = center else { return 0 };
    if let Some(segments) = segments {
        return unsafe { DCPU32_GPI_SEGMENT_PARTIAL_ARC(ps, segments, center, &[scale, start, sweep], storage) };
    }
    unsafe {
        engine7((ps as *mut Gpi<'_>).cast(), scale as u32, start as u32, sweep as u32,
            core::ptr::from_ref(center).cast(), 0, dcpu32_gpi::pmgre::PARTIAL_ARC)
    }
}

unsafe extern "C" {
    static DCPU32_GPI_SEGMENT_BOX: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, &[i32; 4], u32) -> i32;
    static DCPU32_GPI_SEGMENT_WCBITBLT: for<'a> extern "C" fn(
        &mut Gpi<'_>, &mut SegmentStore<'a>, Option<&'a Bitmap<'a>>, &[Point; 4], i32, u32,
    ) -> i32;
    static DCPU32_GPI_SEGMENT_FULL_ARC: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, i32, u32) -> i32;
    static DCPU32_GPI_SEGMENT_PARTIAL_ARC: for<'a> extern "C" fn(
        &mut Gpi<'_>, &mut SegmentStore<'a>, &Point, &[i32; 3], Option<&mut PolylineStorage<'a>>,
    ) -> i32;
    static DCPU32_GPI_RESET_PS: extern "C" fn(&mut Gpi<'_>, &mut dcpu32_gpi::segments::SegmentStore<'_>, u32) -> i32;
    static DCPU32_GPI_OPEN_DC: for<'a> extern "C" fn(
        &mut dcpu32_gpi::device::NativeDevice<'a, '_>, i32, &mut dcpu32_gpi::device::DeviceOpen<'a>,
    ) -> *mut ();
    static DCPU32_GPI_CLOSE_DC: extern "C" fn(&mut dcpu32_gpi::device::NativeDevice<'_, '_>, *const ()) -> i32;
    static DCPU32_GPI_CREATE_PS: extern "C" fn(
        &mut dcpu32_gpi::device::NativeDevice<'_, '_>, &Point, u32, bool,
    ) -> *mut ();
    static DCPU32_GPI_ASSOCIATE_PS: for<'a, 'slot> extern "C" fn(
        &mut dcpu32_gpi::device::NativeDevice<'a, 'slot>, *const (),
        Option<&'slot dcpu32_gpi::device::NativeDc<'a>>, &mut SegmentStore<'_>,
    ) -> i32;
    static DCPU32_GPI_DESTROY_PS: extern "C" fn(
        &mut dcpu32_gpi::device::NativeDevice<'_, '_>, *const (), Option<&mut SegmentStore<'_>>,
    ) -> i32;
}

#[link_section = ".text.os2.1"]
#[no_mangle]
pub extern "C" fn DEVOPENDC<'a>(
    device: &mut dcpu32_gpi::device::NativeDevice<'a, '_>, kind: i32,
    request: Option<&mut dcpu32_gpi::device::DeviceOpen<'a>>,
) -> *mut () {
    let Some(request) = request else { return core::ptr::null_mut() };
    unsafe { DCPU32_GPI_OPEN_DC(device, kind, request) }
}

#[link_section = ".text.os2.2"]
#[no_mangle]
pub extern "C" fn DEVCLOSEDC(device: &mut dcpu32_gpi::device::NativeDevice<'_, '_>, hdc: *const ()) -> i32 {
    unsafe { DCPU32_GPI_CLOSE_DC(device, hdc) }
}

#[link_section = ".text.os2.259"]
#[no_mangle]
pub extern "C" fn DEVSTDOPEN(dc: Option<&dcpu32_gpi::device::NativeDc<'_>>) -> i32 {
    let Some(dc) = dc else { return 0; };
    let handle = core::ptr::from_ref(dc).cast_mut().cast();
    let slot = pmgre::DC_LIFECYCLE_SLOT;
    let index = core::ptr::without_provenance_mut(slot as usize);
    let flags = unsafe { engine4(handle, index, 0, pmgre::QUERY_DC_DATA) };
    if flags == -1 {
        return 0;
    }
    let value = core::ptr::without_provenance_mut(flags as usize | dcpu32_gpi::device::DC_STANDARD_CLOSE as usize);
    unsafe { engine5(handle, value, slot, 0, pmgre::SET_DC_DATA) }
}

#[link_section = ".text.os2.3"]
#[no_mangle]
pub extern "C" fn DEVPOSTDEVICEMODES(request: Option<&mut dcpu32_gpi::device::DeviceModes<'_>>) -> i32 {
    unsafe { post_device_modes(request) }
}

#[link_section = ".text.os2.167"]
#[no_mangle]
pub extern "C" fn DEVQUERYDEVICENAMES(request: Option<&mut dcpu32_gpi::device::DeviceNames<'_>>) -> i32 {
    let Some(request) = request else { return 0; };
    unsafe {
        engine8(core::ptr::null_mut(), 0, 0, 0, core::ptr::from_mut(request).cast(),
            0, 0, pmgre::QUERY_DEVICE_NAMES)
    }
}

#[link_section = ".text.os2.7"]
#[no_mangle]
pub extern "C" fn GPICREATEPS(
    device: &mut dcpu32_gpi::device::NativeDevice<'_, '_>, size: Option<&Point>, options: u32,
) -> *mut () {
    let Some(size) = size else { return core::ptr::null_mut() };
    unsafe { DCPU32_GPI_CREATE_PS(device, size, options, false) }
}

#[link_section = ".text.os2.8"]
#[no_mangle]
pub extern "C" fn GPICREATEPSCOMPAT(
    device: &mut dcpu32_gpi::device::NativeDevice<'_, '_>, size: Option<&Point>, options: u32,
) -> *mut () {
    let Some(size) = size else { return core::ptr::null_mut() };
    unsafe { DCPU32_GPI_CREATE_PS(device, size, options, true) }
}

#[link_section = ".text.os2.10"]
#[no_mangle]
pub extern "C" fn GPIDESTROYPS(
    device: &mut dcpu32_gpi::device::NativeDevice<'_, '_>, ps: *const (), segments: Option<&mut SegmentStore<'_>>,
) -> i32 {
    unsafe { DCPU32_GPI_DESTROY_PS(device, ps, segments) }
}

#[link_section = ".text.os2.14"]
#[no_mangle]
pub extern "C" fn GPIASSOCIATE<'a, 'slot>(
    device: &mut dcpu32_gpi::device::NativeDevice<'a, 'slot>, hps: *const (),
    hdc: Option<&'slot dcpu32_gpi::device::NativeDc<'a>>,
    segments: &mut SegmentStore<'_>,
) -> i32 {
    unsafe { DCPU32_GPI_ASSOCIATE_PS(device, hps, hdc, segments) }
}

#[link_section = ".text.os2.9"]
#[no_mangle]
pub extern "C" fn GPIQUERYPS(ps: &mut Gpi<'_>, size: Option<&mut Point>) -> u32 {
    let Some(size) = size else { return 0 };
    let flags = unsafe {
        engine4((ps as *mut Gpi<'_>).cast(), core::ptr::from_mut(size).cast(), 0, dcpu32_gpi::pmgre::QUERY_PS)
    };
    (flags as u32) & !dcpu32_gpi::device::GPIA_ASSOC
}

#[link_section = ".text.os2.263"]
#[no_mangle]
pub extern "C" fn GPISETPS(
    ps: &mut Gpi<'_>, segments: &mut dcpu32_gpi::segments::SegmentStore<'_>, size: Option<&Point>, options: u32,
) -> i32 {
    let Some(size) = size else { return 0 };
    let set = unsafe {
        engine6((ps as *mut Gpi<'_>).cast(), options,
            core::ptr::without_provenance_mut(size.x as u32 as usize), size.y as u32, 0,
            dcpu32_gpi::pmgre::SET_PS)
    };
    if set != 1 { return 0; }
    unsafe { DCPU32_GPI_RESET_PS(ps, segments, dcpu32_gpi::device::GRES_ALL) }
}

#[link_section = ".text.os2.11"]
#[no_mangle]
pub extern "C" fn GPIRESETPS(
    ps: &mut Gpi<'_>, segments: &mut dcpu32_gpi::segments::SegmentStore<'_>, options: u32,
) -> i32 {
    unsafe { DCPU32_GPI_RESET_PS(ps, segments, options) }
}

/// The returned HDC names the same caller-owned slot as DevOpenDC.
#[link_section = ".text.os2.255"]
#[no_mangle]
pub extern "C" fn GPIQUERYDEVICE(ps: Option<&Gpi<'_>>) -> *const () {
    ps.map_or(core::ptr::without_provenance(usize::MAX), Gpi::native_device_handle)
}

/// Native PMGPI and PMGRE share the ordinary presentation-space object.
#[link_section = ".text.os2.262"]
#[no_mangle]
pub extern "C" fn GPICONVPSH(ps: Option<&mut Gpi<'_>>) -> *mut () {
    let Some(ps) = ps else { return core::ptr::null_mut(); };
    if ps.is_micro() { return core::ptr::null_mut(); }
    core::ptr::from_mut(ps).cast()
}

#[link_section = ".text.os2.169"]
#[no_mangle]
pub extern "C" fn GPIQUERYDEFCHARBOX(ps: &mut Gpi<'_>, out: Option<&mut Point>) -> i32 {
    use dcpu32_gpi::{device::{inclusive_cell_extent, CAPS_GRAPHICS_CHAR_WIDTH}, transform::Space};
    let Some(out) = out else { return 0; };
    let mut cell = [0i32; 2];
    let caps = ps.query_device().capabilities();
    let device = core::ptr::from_ref(&caps).cast_mut().cast();
    if let Some(size) = caps.printer_cell() {
        cell = [size.x, size.y];
    } else if unsafe { engine6(device, CAPS_GRAPHICS_CHAR_WIDTH as u32, cell.as_mut_ptr().cast(),
        2, 0, pmgre::QUERY_DEVICE_CAPS) } == 0
    {
        return 0;
    }
    let mut corners = [Point::new(0, 0), Point::new(cell[0] - 1, cell[1] - 1)];
    if unsafe { engine7(core::ptr::from_mut(ps).cast(), Space::Device as u32, Space::World as u32,
        2, corners.as_mut_ptr().cast(), 0, pmgre::CONVERT_POINTS) } == 0
    {
        return 0;
    }
    let Ok(cell) = inclusive_cell_extent(corners) else { return 0; };
    *out = cell;
    1
}

/// # Safety
/// When count is positive and points is non-null, it must identify that many
/// initialized, writable POINTL values disjoint from the PS.
#[link_section = ".text.os2.93"]
#[no_mangle]
pub unsafe extern "C" fn GPICONVERT(
    ps: &mut Gpi<'_>, from: i32, to: i32, count: i32, points: *mut Point,
) -> i32 {
    if ps.open_segment_draw_mode().is_some_and(DrawMode::retains) {
        return 0;
    }
    unsafe {
        engine7((ps as *mut Gpi<'_>).cast(), from as u32, to as u32, count as u32,
            points.cast(), 0, dcpu32_gpi::pmgre::CONVERT_POINTS)
    }
}

unsafe extern "C" {
    static DCPU32_GPI_SET_SEGMENT_MATRIX: unsafe extern "C" fn(&mut SegmentStore<'_>, u32, i32, *const i32, i32) -> i32;
    static DCPU32_GPI_QUERY_SEGMENT_MATRIX: unsafe extern "C" fn(&SegmentStore<'_>, u32, i32, *mut i32) -> i32;
    static DCPU32_GPI_CALL_SEGMENT_MATRIX: unsafe extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, u32, i32, *const i32, i32) -> i32;
    static DCPU32_GPI_CORRELATE: unsafe extern "C" fn(
        &mut Gpi<'_>, &SegmentStore<'_>, u32, u32, i32, Option<&Point>, i32, i32, *mut [i32; 2],
    ) -> i32;
    static DCPU32_GPI_QUERY_STACK_FORMAT0: unsafe extern "C" fn(
        &Gpi<'_>, i32, u16, *mut u8, Option<&mut u32>,
    ) -> i32;
    static DCPU32_GPI_SET_APERTURE_SIZE: extern "C" fn(&mut Gpi<'_>, i32, Option<&Point>) -> i32;
    static DCPU32_GPI_SET_APERTURE_POSITION: extern "C" fn(&mut Gpi<'_>, Option<&Point>) -> i32;
    static DCPU32_GPI_QUERY_APERTURE: extern "C" fn(&Gpi<'_>, Option<&mut Point>, bool) -> i32;
    static DCPU32_GPI_SET_TAG: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, i32) -> i32;
    static DCPU32_GPI_QUERY_TAG: extern "C" fn(&Gpi<'_>, &SegmentStore<'_>, Option<&mut i32>) -> i32;
}

#[link_section = ".text.os2.30"]
#[no_mangle]
pub extern "C" fn GPISETPICKAPERTURESIZE(ps: &mut Gpi<'_>, option: i32, size: Option<&Point>) -> i32 {
    unsafe { DCPU32_GPI_SET_APERTURE_SIZE(ps, option, size) }
}

#[link_section = ".text.os2.31"]
#[no_mangle]
pub extern "C" fn GPIQUERYPICKAPERTURESIZE(ps: &Gpi<'_>, out: Option<&mut Point>) -> i32 {
    unsafe { DCPU32_GPI_QUERY_APERTURE(ps, out, true) }
}

#[link_section = ".text.os2.32"]
#[no_mangle]
pub extern "C" fn GPISETPICKAPERTUREPOSITION(ps: &mut Gpi<'_>, center: Option<&Point>) -> i32 {
    unsafe { DCPU32_GPI_SET_APERTURE_POSITION(ps, center) }
}

#[link_section = ".text.os2.33"]
#[no_mangle]
pub extern "C" fn GPIQUERYPICKAPERTUREPOSITION(ps: &Gpi<'_>, out: Option<&mut Point>) -> i32 {
    unsafe { DCPU32_GPI_QUERY_APERTURE(ps, out, false) }
}

#[link_section = ".text.os2.34"]
#[no_mangle]
pub extern "C" fn GPISETTAG(ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>, tag: i32) -> i32 {
    unsafe { DCPU32_GPI_SET_TAG(ps, segments, tag) }
}

#[link_section = ".text.os2.35"]
#[no_mangle]
pub extern "C" fn GPIQUERYTAG(ps: &Gpi<'_>, segments: &SegmentStore<'_>, out: Option<&mut i32>) -> i32 {
    unsafe { DCPU32_GPI_QUERY_TAG(ps, segments, out) }
}

/// # Safety
/// Output must hold max_hits * max_depth writable pairs disjoint from the other arguments.
#[link_section = ".text.os2.36"]
#[no_mangle]
pub unsafe extern "C" fn GPICORRELATECHAIN(
    ps: &mut Gpi<'_>, segments: &SegmentStore<'_>, selection: i32,
    center: Option<&Point>, max_hits: i32, max_depth: i32, output: *mut [i32; 2],
) -> i32 {
    unsafe { DCPU32_GPI_CORRELATE(ps, segments, 0, 0, selection, center, max_hits, max_depth, output) }
}

/// # Safety
/// Output must hold max_hits * max_depth writable pairs disjoint from the other arguments.
#[link_section = ".text.os2.37"]
#[no_mangle]
pub unsafe extern "C" fn GPICORRELATEFROM(
    ps: &mut Gpi<'_>, segments: &SegmentStore<'_>, first: i32, last: i32, selection: i32,
    center: Option<&Point>, max_hits: i32, max_depth: i32, output: *mut [i32; 2],
) -> i32 {
    if first <= 0 || last <= 0 { return -1; }
    unsafe { DCPU32_GPI_CORRELATE(ps, segments, first as u32, last as u32, selection, center, max_hits, max_depth, output) }
}

/// # Safety
/// Output must hold max_hits * max_depth writable pairs disjoint from the other arguments.
#[link_section = ".text.os2.38"]
#[no_mangle]
pub unsafe extern "C" fn GPICORRELATESEGMENT(
    ps: &mut Gpi<'_>, segments: &SegmentStore<'_>, id: i32, selection: i32,
    center: Option<&Point>, max_hits: i32, max_depth: i32, output: *mut [i32; 2],
) -> i32 {
    if id <= 0 { return -1; }
    unsafe { DCPU32_GPI_CORRELATE(ps, segments, id as u32, 0, selection, center, max_hits, max_depth, output) }
}

#[link_section = ".text.os2.39"]
#[no_mangle]
pub extern "C" fn GPIQUERYPICKCOUNT(ps: &Gpi<'_>) -> i32 {
    ps.query_pick_count().map_or(-1, |count| count as i32)
}

#[link_section = ".text.os2.40"]
#[no_mangle]
pub extern "C" fn GPIQUERYPICKDATA(ps: &Gpi<'_>, index: i32, out: Option<&mut dcpu32_gpi::PickData>) -> i32 {
    let (Some(out), Ok(data)) = (out, ps.query_pick_data(index)) else {
        return 0;
    };
    *out = data;
    1
}

/// # Safety
/// For positive capacity, output must point to writable bytes disjoint from PS and depth.
#[link_section = ".text.os2.41"]
#[no_mangle]
pub unsafe extern "C" fn GPIQUERYSTACKFORMAT0(
    ps: &Gpi<'_>, index: i32, capacity: u16, output: *mut u8, depth: Option<&mut u32>,
) -> i32 {
    unsafe { DCPU32_GPI_QUERY_STACK_FORMAT0(ps, index, capacity, output, depth) }
}

/// # Safety
/// For a positive count up to 9, a non-null input must point to count
/// initialized LONG values disjoint from segments.
#[link_section = ".text.os2.78"]
#[no_mangle]
pub unsafe extern "C" fn GPISETSEGMENTTRANSFORMMATRIX(
    segments: &mut SegmentStore<'_>, id: i32, count: i32, matrix: *const i32, mode: i32,
) -> i32 {
    if id <= 0 { return 0; }
    unsafe { DCPU32_GPI_SET_SEGMENT_MATRIX(segments, id as u32, count, matrix, mode) }
}

/// # Safety
/// For a positive count up to 9, a non-null output must point to count
/// writable LONG values disjoint from segments.
#[link_section = ".text.os2.79"]
#[no_mangle]
pub unsafe extern "C" fn GPIQUERYSEGMENTTRANSFORMMATRIX(
    segments: &SegmentStore<'_>, id: i32, count: i32, matrix: *mut i32,
) -> i32 {
    if id <= 0 { return 0; }
    unsafe { DCPU32_GPI_QUERY_SEGMENT_MATRIX(segments, id as u32, count, matrix) }
}

/// # Safety
/// For a positive count up to 9, a non-null input must point to count
/// initialized LONG values disjoint from ps and segments.
#[link_section = ".text.os2.82"]
#[no_mangle]
pub unsafe extern "C" fn GPICALLSEGMENTMATRIX(
    ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>, id: i32, count: i32, matrix: *const i32, mode: i32,
) -> i32 {
    if id <= 0 { return 0; }
    unsafe { DCPU32_GPI_CALL_SEGMENT_MATRIX(ps, segments, id as u32, count, matrix, mode) }
}

/// # Safety
/// For a positive count up to 9, a non-null input must point to count initialized LONG values.
#[link_section = ".text.os2.80"]
#[no_mangle]
pub unsafe extern "C" fn GPISETMODELTRANSFORMMATRIX(
    ps: &mut Gpi<'_>, count: i32, elements: *const i32, mode: i32,
    segments: Option<&mut SegmentStore<'_>>,
) -> i32 {
    unsafe {
        if let Some(segments) = segments {
            return DCPU32_GPI_SEGMENT_MODEL_MATRIX(ps, segments, count, elements, mode);
        }
        engine5((ps as *mut Gpi<'_>).cast(), elements.cast_mut().cast(), count, mode as u32,
            dcpu32_gpi::pmgre::SET_MODEL_MATRIX)
    }
}

/// # Safety
/// For a positive count up to 9, a non-null output must point to count writable LONG values.
#[link_section = ".text.os2.81"]
#[no_mangle]
pub unsafe extern "C" fn GPIQUERYMODELTRANSFORMMATRIX(
    ps: &mut Gpi<'_>, segments: &dcpu32_gpi::segments::SegmentStore<'_>, count: i32, elements: *mut i32,
) -> i32 {
    if segments.check_attribute_query().is_err() { return 0; }
    unsafe {
        engine4((ps as *mut Gpi<'_>).cast(), elements.cast(), count as u32,
            dcpu32_gpi::pmgre::QUERY_MODEL_MATRIX)
    }
}

#[link_section = ".text.os2.85"]
#[no_mangle]
pub extern "C" fn GPISETPAGEVIEWPORT(ps: &mut Gpi<'_>, viewport: Option<&Rect>) -> i32 {
    let Some(viewport) = viewport else { return 0 };
    unsafe {
        engine5((ps as *mut Gpi<'_>).cast(), core::ptr::from_ref(viewport).cast_mut().cast(),
            0, 0, dcpu32_gpi::pmgre::SET_PAGE_VIEWPORT)
    }
}

#[link_section = ".text.os2.86"]
#[no_mangle]
pub extern "C" fn GPIQUERYPAGEVIEWPORT(ps: &mut Gpi<'_>, viewport: Option<&mut Rect>) -> i32 {
    query_rectangle(ps, viewport, dcpu32_gpi::pmgre::QUERY_PAGE_VIEWPORT)
}

use dcpu32_gpi::transform::Space;

unsafe extern "C" {
    static DCPU32_GPI_SET_MATRIX: unsafe extern "C" fn(&mut Gpi<'_>, *const i32, i32, u32, Space) -> i32;
    static DCPU32_GPI_SEGMENT_MODEL_MATRIX: unsafe extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, i32, *const i32, i32) -> i32;
    static DCPU32_GPI_POP_ATTRIBUTES: extern "C" fn(&mut Gpi<'_>, i32, Option<&mut SegmentStore<'_>>) -> i32;
}

#[link_section = ".text.os2.94"]
#[no_mangle]
pub extern "C" fn GPISETATTRMODE(ps: &mut Gpi<'_>, mode: i32) -> i32 {
    i32::from(ps.set_attr_mode(mode).is_ok())
}

#[link_section = ".text.os2.95"]
#[no_mangle]
pub extern "C" fn GPIQUERYATTRMODE(ps: &Gpi<'_>) -> i32 {
    ps.attr_mode()
}

#[link_section = ".text.os2.96"]
#[no_mangle]
pub extern "C" fn GPIPOP(ps: &mut Gpi<'_>, count: i32, segments: Option<&mut SegmentStore<'_>>) -> i32 {
    unsafe { DCPU32_GPI_POP_ATTRIBUTES(ps, count, segments) }
}

/// # Safety
/// For a positive count up to 9, a non-null input must point to count initialized LONG values.
#[link_section = ".text.os2.83"]
#[no_mangle]
pub unsafe extern "C" fn GPISETDEFAULTVIEWMATRIX(
    ps: &mut Gpi<'_>, count: i32, elements: *const i32, mode: i32,
) -> i32 {
    unsafe { DCPU32_GPI_SET_MATRIX(ps, elements, count, mode as u32, Space::DefaultPage) }
}

/// # Safety
/// For a positive count up to 9, a non-null output must point to count writable LONG values.
#[link_section = ".text.os2.84"]
#[no_mangle]
pub unsafe extern "C" fn GPIQUERYDEFAULTVIEWMATRIX(
    ps: &mut Gpi<'_>, count: i32, elements: *mut i32,
) -> i32 {
    unsafe {
        engine4((ps as *mut Gpi<'_>).cast(), elements.cast(), count as u32,
            dcpu32_gpi::pmgre::QUERY_DEFAULT_VIEW_MATRIX)
    }
}

/// # Safety
/// For a positive count up to 9, a non-null input must point to count initialized LONG values.
#[link_section = ".text.os2.87"]
#[no_mangle]
pub unsafe extern "C" fn GPISETVIEWINGTRANSFORMMATRIX(
    ps: &mut Gpi<'_>, count: i32, elements: *const i32, mode: i32,
) -> i32 {
    unsafe { DCPU32_GPI_SET_MATRIX(ps, elements, count, mode as u32, Space::Model) }
}

/// # Safety
/// For a positive count up to 9, a non-null output must point to count writable LONG values.
#[link_section = ".text.os2.88"]
#[no_mangle]
pub unsafe extern "C" fn GPIQUERYVIEWINGTRANSFORMMATRIX(
    ps: &Gpi<'_>, count: i32, elements: *mut i32,
) -> i32 {
    if !(0..=9).contains(&count) || (count != 0 && (elements.is_null() || !elements.is_aligned())) {
        return 0;
    }
    let Ok(matrix) = ps.segment_viewing_transform() else { return 0; };
    for (index, value) in matrix.0.into_iter().take(count as usize).enumerate() {
        unsafe { elements.add(index).write(value) };
    }
    1
}

#[link_section = ".text.os2.89"]
#[no_mangle]
pub extern "C" fn GPISETGRAPHICSFIELD(ps: &mut Gpi<'_>, field: Option<&Rect>) -> i32 {
    set_engine_value(ps, field, dcpu32_gpi::pmgre::SET_GRAPHICS_FIELD)
}

#[link_section = ".text.os2.90"]
#[no_mangle]
pub extern "C" fn GPIQUERYGRAPHICSFIELD(ps: &mut Gpi<'_>, field: Option<&mut Rect>) -> i32 {
    query_rectangle(ps, field, dcpu32_gpi::pmgre::QUERY_GRAPHICS_FIELD)
}

#[link_section = ".text.os2.91"]
#[no_mangle]
pub extern "C" fn GPISETVIEWINGLIMITS(ps: &mut Gpi<'_>, limits: Option<&Rect>) -> i32 {
    set_engine_value(ps, limits, dcpu32_gpi::pmgre::SET_VIEWING_LIMITS)
}

#[link_section = ".text.os2.92"]
#[no_mangle]
pub extern "C" fn GPIQUERYVIEWINGLIMITS(
    ps: &mut Gpi<'_>, segments: &dcpu32_gpi::segments::SegmentStore<'_>, limits: Option<&mut Rect>,
) -> i32 {
    if segments.check_attribute_query().is_err() { return 0; }
    query_rectangle(ps, limits, dcpu32_gpi::pmgre::QUERY_VIEWING_LIMITS)
}

#[inline]
fn query_rectangle(ps: &mut Gpi<'_>, out: Option<&mut Rect>, selector: u32) -> i32 {
    let Some(out) = out else { return 0 };
    unsafe { engine4((ps as *mut Gpi<'_>).cast(), core::ptr::from_mut(out).cast(), 0, selector) }
}

#[link_section = ".text.os2.116"]
#[no_mangle]
pub extern "C" fn GPISETLINETYPE(ps: &mut Gpi<'_>, value: i32, segments: Option<&mut SegmentStore<'_>>) -> i32 {
    let value = if (1..=9).contains(&value) { value as u8 } else { 0 };
    if let Some(segments) = segments {
        return unsafe { DCPU32_GPI_SEGMENT_STYLE(ps, segments, 0x18, value) };
    }
    let mut bundle = [0; 26];
    bundle[20] = value;
    let defaults = if value == 0 { 0x40 } else { 0 };
    unsafe { engine7((ps as *mut Gpi<'_>).cast(), 1, defaults, 0x40,
        core::ptr::from_ref(&bundle).cast(), 0, 0x4218) }
}

#[link_section = ".text.os2.117"]
#[no_mangle]
pub extern "C" fn GPIQUERYLINETYPE(ps: &Gpi<'_>, segments: &dcpu32_gpi::segments::SegmentStore<'_>) -> i32 {
    if segments.check_attribute_query().is_err() { return -1; }
    ps.line_style().os2_code().map_or(-1, i32::from)
}

#[link_section = ".text.os2.124"]
#[no_mangle]
pub extern "C" fn GPISETLINEJOIN(ps: &mut Gpi<'_>, value: i32, segments: Option<&mut SegmentStore<'_>>) -> i32 {
    if !(0..=3).contains(&value) { return 0; }
    if segments.is_some() {
        return unsafe { DCPU32_GPI_LINE_ATTR(ps, 0x1b, value, segments) };
    }
    let mut bundle = [0; 26];
    bundle[24] = value as u8;
    let defaults = if value == 0 { 0x100 } else { 0 };
    unsafe { engine7((ps as *mut Gpi<'_>).cast(), 1, defaults, 0x100,
        core::ptr::from_ref(&bundle).cast(), 0, 0x4218) }
}

#[link_section = ".text.os2.125"]
#[no_mangle]
pub extern "C" fn GPIQUERYLINEJOIN(ps: &Gpi<'_>, segments: &dcpu32_gpi::segments::SegmentStore<'_>) -> i32 {
    if segments.check_attribute_query().is_err() { return -1; }
    ps.line_join()
}

#[link_section = ".text.os2.245"]
#[no_mangle]
pub extern "C" fn GPIBEGINPATH(ps: &mut Gpi<'_>, id: i32) -> i32 {
    unsafe { engine4((ps as *mut Gpi<'_>).cast(), core::ptr::without_provenance_mut(id as u32 as usize),
        0, dcpu32_gpi::pmgre::BEGIN_PATH) }
}

#[link_section = ".text.os2.246"]
#[no_mangle]
pub extern "C" fn GPIENDPATH(ps: &mut Gpi<'_>) -> i32 {
    unsafe { engine4((ps as *mut Gpi<'_>).cast(), core::ptr::null_mut(), 0, dcpu32_gpi::pmgre::END_PATH) }
}

#[link_section = ".text.os2.247"]
#[no_mangle]
pub extern "C" fn GPICLOSEFIGURE(ps: &mut Gpi<'_>) -> i32 {
    unsafe { engine3(core::ptr::from_mut(ps).cast(), core::ptr::null_mut(), pmgre::CLOSE_FIGURE) }
}

#[inline]
fn path_operation(ps: &mut Gpi<'_>, id: i32, options: i32, selector: u32) -> i32 {
    unsafe {
        engine5((ps as *mut Gpi<'_>).cast(), core::ptr::without_provenance_mut(id as u32 as usize),
            options, 0, selector)
    }
}

#[link_section = ".text.os2.251"]
#[no_mangle]
pub extern "C" fn GPIMODIFYPATH(ps: &mut Gpi<'_>, id: i32, options: i32) -> i32 {
    path_operation(ps, id, options, dcpu32_gpi::pmgre::MODIFY_PATH)
}

#[link_section = ".text.os2.253"]
#[no_mangle]
pub extern "C" fn GPIFILLPATH(ps: &mut Gpi<'_>, id: i32, options: i32) -> i32 {
    path_operation(ps, id, options, dcpu32_gpi::pmgre::FILL_PATH)
}

#[link_section = ".text.os2.285"]
#[no_mangle]
pub extern "C" fn GPISTROKEPATH(ps: &mut Gpi<'_>, id: i32, options: i32) -> i32 {
    path_operation(ps, id, options, dcpu32_gpi::pmgre::STROKE_PATH)
}

#[link_section = ".text.os2.244"]
#[no_mangle]
pub extern "C" fn GPISETCLIPPATH<'a>(
    ps: &mut Gpi<'a>, id: i32, options: u32, storage: Option<&'a mut dcpu32_gpi::path::ClipPath<'a>>,
) -> i32 {
    let storage = storage.map_or(core::ptr::null_mut(), |slot| core::ptr::from_mut(slot).cast());
    unsafe { engine5((ps as *mut Gpi<'_>).cast(), storage, id, options, dcpu32_gpi::pmgre::SET_CLIP_PATH) }
}

#[link_section = ".text.os2.150"]
#[no_mangle]
pub extern "C" fn GPIBEGINAREA(ps: &mut Gpi<'_>, options: u32) -> i32 {
    unsafe { engine4((ps as *mut Gpi<'_>).cast(), core::ptr::without_provenance_mut(options as usize),
        0, dcpu32_gpi::pmgre::BEGIN_AREA) }
}

#[link_section = ".text.os2.151"]
#[no_mangle]
pub extern "C" fn GPIENDAREA(ps: &mut Gpi<'_>) -> i32 {
    unsafe { engine4((ps as *mut Gpi<'_>).cast(), core::ptr::null_mut(), 0, dcpu32_gpi::pmgre::END_AREA) }
}
