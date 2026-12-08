//! Map position-independent entry points from a native DCPU-32 ELF object.
use dcpu32_gpi::{bitmap::{Bitmap, Compression}, font::ImageFont, logical_font::FontAttrs, pmgre::{self, AttributeInput, AttributeOutput, BitmapScans, BlitSource, CreateBitmap, FontDescriptions, FontList, FontQuery, ImageBits, LoadFonts, LogicalFont, PublicFontRequest, SetIds, TextBox, TextPositions, TextRun}, Gpi, GpiRequest, Point};
use dcpu32_user::{vm, EINVAL, O_RDONLY};
use dcpu32_gpi::pmgre::{ClipRegionEdit, ClipSelection, RegionOperation};
use dcpu32_gpi::{metafile::{CoordinateFormat, Metafile, MAX_ORDER_DATA}, segments::{ElementEdit, ElementStorage, GraphicsElement, PolylineStorage, SegmentAttr, SegmentChange, SegmentData, SegmentDraw, SegmentStore}};
use dcpu32_gpi::metafile::{GraphicsDataReader, GraphicsDescriptorInfo, LogicalColorTableInfo, MetafileFont, MetafileFonts, PlayMetafile};
use dcpu32_gpi::segments::{SegmentByteEdit, SegmentByteStorage, SegmentMoveData};
use dcpu32_gpi::segment_memory::ERROR_INVALID_PARAMETER;

type LoadMetafile = for<'a> unsafe extern "C" fn(*const core::ffi::c_char, *mut u8, i32, &mut Option<Metafile<'a>>) -> i32;
type CopyMetafile = for<'a> unsafe extern "C" fn(&Option<Metafile<'_>>, *mut u8, i32, &mut Option<Metafile<'a>>) -> i32;
static LOAD_METAFILE: LoadMetafile = load_metafile;
static COPY_METAFILE: CopyMetafile = copy_metafile;
static SAVE_METAFILE: unsafe extern "C" fn(&mut Option<Metafile<'_>>, *const core::ffi::c_char) -> i32 = save_metafile;
static OPEN_METAFILE: for<'a> extern "C" fn(
    &mut dcpu32_gpi::device::NativeDevice<'a, '_>, *const (), &mut dcpu32_gpi::device::MetafileOpen<'a, '_>,
) -> i32 = open_metafile;
static CLOSE_METAFILE: for<'a> extern "C" fn(
    &mut dcpu32_gpi::device::NativeDevice<'a, '_>, *const (), &mut Option<Metafile<'a>>,
) -> i32 = close_metafile;
static SET_METAFILE_RECORDING: extern "C" fn(
    &mut dcpu32_gpi::device::NativeDevice<'_, '_>, *const (), bool,
) -> i32 = set_metafile_recording;
static QUERY_METAFILE_BITS: unsafe extern "C" fn(&Option<Metafile<'_>>, i32, i32, *mut u8) -> i32 = query_metafile_bits;
static SET_METAFILE_BITS: unsafe extern "C" fn(&mut Option<Metafile<'_>>, i32, i32, *const u8) -> i32 = set_metafile_bits;
static GET_METAFILE_DESCRIPTION: unsafe extern "C" fn(&Option<Metafile<'_>>, *mut u8, &mut u16) -> i32 =
    get_metafile_description;
static GET_METAFILE_CODE_PAGE: extern "C" fn(&Option<Metafile<'_>>, &mut u32) -> i32 =
    get_metafile_code_page;
static GET_METAFILE_GDD: extern "C" fn(&Option<Metafile<'_>>, &mut GraphicsDescriptorInfo, &mut u16) -> i32 =
    get_metafile_gdd;
static CONVERT_GOCA_POLY: unsafe extern "C" fn(u16, *const u8, u16, *mut u8, u16) -> *mut u8 =
    convert_goca_poly;
static METAFILE_READ_REQUEST: extern "C" fn(&Metafile<'_>, bool) -> i32 = metafile_read_request;

static GRE_INITIALIZE: unsafe extern "C" fn(*mut ()) -> i32 = gre_initialize;

struct GreRegistration {
    process: u32,
    fd: i32,
}

impl Drop for GreRegistration {
    fn drop(&mut self) {
        let _ = dcpu32_user::close(self.fd);
    }
}

unsafe extern "C" fn gre_initialize(slot: *mut ()) -> i32 {
    let slot = slot.cast::<Option<GreRegistration>>();
    if !slot.is_aligned() {
        return 0;
    }
    let Some(slot) = (unsafe { slot.as_mut() }) else { return 0; };
    let Ok(process) = dcpu32_user::getpid() else { return 0; };
    if slot.as_ref().is_some_and(|registration| registration.process == process) {
        return 1;
    }
    let Ok(fd) = dcpu32_user::open(b"/dev/gresession", O_RDONLY | dcpu32_user::O_CLOEXEC) else {
        return 0;
    };
    let registration = GreRegistration { process, fd };
    let mut owner = [0; 4];
    if dcpu32_user::read(fd, &mut owner) != Ok(owner.len())
        || u32::from_le_bytes(owner) != process
    {
        return 0;
    }
    *slot = Some(registration);
    1
}

#[path = "gpi_segment_memory.rs"]
mod segment_memory_adapter;
pub use segment_memory_adapter::SegmentAllocation;

static SEGMENT_MEMORY: unsafe extern "C" fn(*mut (), u32) -> u32 = segment_memory_adapter::change;
static GIVE_SEGMENTS: extern "C" fn(u32) -> u32 = segment_memory_adapter::give;
static FLUSH_SEGMENTS: unsafe extern "C" fn(*mut (), u16) -> u32 = flush_segments;

unsafe extern "C" fn flush_segments(registration: *mut (), flags: u16) -> u32 {
    let registration = registration.cast::<Option<GreRegistration>>();
    if !registration.is_aligned() {
        return ERROR_INVALID_PARAMETER;
    }
    let Some(registration) = (unsafe { registration.as_mut() }) else {
        return ERROR_INVALID_PARAMETER;
    };
    let registered_here = registration.as_ref().is_some_and(|entry| dcpu32_user::getpid() == Ok(entry.process));
    if segment_memory_adapter::flush(registered_here).is_err() {
        return ERROR_INVALID_PARAMETER;
    }
    if flags == 1 {
        *registration = None;
    }
    0
}

static START_REQUEST: for<'call, 'storage> extern "C" fn(
    &mut Option<GpiRequest<'call, 'storage>>, &'call mut Gpi<'storage>, &SegmentStore<'_>, u32,
) -> u32 = start_request;

extern "C" fn start_request<'call, 'storage>(
    out: &mut Option<GpiRequest<'call, 'storage>>, ps: &'call mut Gpi<'storage>,
    segments: &SegmentStore<'_>, mask: u32,
) -> u32 {
    if out.is_some() {
        return 0x20dd;
    }
    match ps.start_request(segments, mask) {
        Ok(request) => {
            *out = Some(request);
            0
        }
        Err(error) => u32::from(error.0),
    }
}
static VECTOR_SYMBOL: unsafe extern "C" fn(&mut Gpi<'_>, *const u8, u32) -> i32 = vector_symbol;
static GET_METAFILE_LCT: unsafe extern "C" fn(&Option<Metafile<'_>>, &mut LogicalColorTableInfo, u16, *mut i32) -> i32 =
    get_metafile_lct;
static GET_FIRST_GRAPHICS_DATA: for<'a> unsafe extern "C" fn(
    &'a Option<Metafile<'_>>, &mut GraphicsDataReader<'a>, *mut u8, u16, &mut u16,
) -> i32 = get_first_graphics_data;
static GET_NEXT_GRAPHICS_DATA: unsafe extern "C" fn(
    &mut GraphicsDataReader<'_>, *mut u8, u16, &mut u16, &mut u16,
) -> i32 = get_next_graphics_data;
static GET_FIRST_METAFILE_FONT: for<'a> extern "C" fn(
    &'a Option<Metafile<'_>>, &mut MetafileFonts<'a>, &mut MetafileFont, &mut u16,
) -> i32 = get_first_metafile_font;
static GET_NEXT_METAFILE_FONT: extern "C" fn(&mut MetafileFonts<'_>, &mut MetafileFont, &mut u16) -> i32 =
    get_next_metafile_font;
static PLAY_METAFILE: extern "C" fn(
    &mut Gpi<'_>, &mut SegmentStore<'_>, &Option<Metafile<'_>>, &mut PlayMetafile<'_, '_>,
) -> i32 = play_metafile;

extern "C" fn open_metafile<'a>(
    device: &mut dcpu32_gpi::device::NativeDevice<'a, '_>, hdc: *const (),
    request: &mut dcpu32_gpi::device::MetafileOpen<'a, '_>,
) -> i32 {
    i32::from(device.device_slot().handle() == hdc && device.open_metafile(request).is_ok())
}

extern "C" fn set_metafile_recording(
    device: &mut dcpu32_gpi::device::NativeDevice<'_, '_>, hdc: *const (), recording: bool,
) -> i32 {
    i32::from(device.device_slot().handle() == hdc && device.set_metafile_recording(recording).is_ok())
}

extern "C" fn close_metafile<'a>(
    device: &mut dcpu32_gpi::device::NativeDevice<'a, '_>, hdc: *const (), slot: &mut Option<Metafile<'a>>,
) -> i32 {
    if device.device_slot().handle() != hdc || slot.is_some() {
        return 0;
    }
    let Ok(handle) = device.close_metafile() else { return 0; };
    *slot = Some(handle);
    1
}

extern "C" fn play_metafile(
    ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>, slot: &Option<Metafile<'_>>, request: &mut PlayMetafile<'_, '_>,
) -> i32 {
    let Some(handle) = slot.as_ref() else { return 0; };
    if request.options.get(4) == Some(&2) {
        // GRES_ALL disables correlation before playback.
        return i32::from(handle.play_with_options(ps, segments, request).is_ok());
    }
    ps.draw_status(|ps| handle.play_with_options(ps, segments, request)).unwrap_or(0)
}

unsafe fn metafile_buffer<'a>(buffer: *mut u8, count: i32) -> Option<&'a mut [u8]> {
    let len = usize::try_from(count).ok()?;
    if len == 0 { return Some(&mut []); }
    if buffer.is_null() || len > isize::MAX as usize { return None; }
    Some(unsafe { core::slice::from_raw_parts_mut(buffer, len) })
}

unsafe extern "C" fn vector_symbol(ps: &mut Gpi<'_>, orders: *const u8, len: u32) -> i32 {
    let len = len as usize;
    if orders.is_null() || len == 0 || len > MAX_ORDER_DATA {
        return 0;
    }
    let orders = unsafe { core::slice::from_raw_parts(orders, len) };
    ps.vector_symbol(orders).unwrap_or(0)
}

unsafe extern "C" fn get_first_graphics_data<'a>(
    slot: &'a Option<Metafile<'_>>, reader: &mut GraphicsDataReader<'a>,
    output: *mut u8, capacity: u16, count: &mut u16,
) -> i32 {
    let Some(handle) = slot.as_ref() else { return 0; };
    let Ok(mut next) = handle.first_graphics_data() else { return 0; };
    let Some(output) = (unsafe { metafile_buffer(output, i32::from(capacity)) }) else { return 0; };
    let Ok(written) = next.read(output) else { return 0; };
    *reader = next;
    *count = written.unwrap_or(0) as u16;
    1
}

unsafe extern "C" fn get_next_graphics_data(
    reader: &mut GraphicsDataReader<'_>, output: *mut u8, capacity: u16, count: &mut u16, found: &mut u16,
) -> i32 {
    let Some(output) = (unsafe { metafile_buffer(output, i32::from(capacity)) }) else { return 0; };
    let Ok(written) = reader.read(output) else { return 0; };
    *found = u16::from(written.is_some());
    if let Some(written) = written {
        *count = written as u16;
    }
    1
}

extern "C" fn get_first_metafile_font<'a>(
    slot: &'a Option<Metafile<'_>>, reader: &mut MetafileFonts<'a>, font: &mut MetafileFont, found: &mut u16,
) -> i32 {
    let Some(handle) = slot.as_ref() else { return 0; };
    let Ok(mut next) = handle.mapped_fonts() else { return 0; };
    if get_next_metafile_font(&mut next, font, found) == 0 { return 0; }
    *reader = next;
    1
}

extern "C" fn get_next_metafile_font(
    reader: &mut MetafileFonts<'_>, font: &mut MetafileFont, found: &mut u16,
) -> i32 {
    let Ok(mapped) = reader.read() else { return 0; };
    *found = u16::from(mapped.is_some());
    if let Some(mapped) = mapped {
        *font = mapped;
    }
    1
}

unsafe extern "C" fn get_metafile_description(
    slot: &Option<Metafile<'_>>, output: *mut u8, count: &mut u16,
) -> i32 {
    let Some(handle) = slot.as_ref() else { return 0; };
    let Some(output) = (unsafe { metafile_buffer(output, i32::from(*count)) }) else { return 0; };
    let Ok(written) = handle.query_description(output) else { return 0; };
    *count = written as u16;
    1
}

extern "C" fn get_metafile_code_page(slot: &Option<Metafile<'_>>, output: &mut u32) -> i32 {
    let Some(handle) = slot.as_ref() else { return 0; };
    let Ok(code_page) = handle.query_code_page() else { return 0; };
    *output = u32::from(code_page);
    1
}

extern "C" fn get_metafile_gdd(
    slot: &Option<Metafile<'_>>, output: &mut GraphicsDescriptorInfo, found: &mut u16,
) -> i32 {
    let Some(handle) = slot.as_ref() else { return 0; };
    let Ok(has_descriptor) = handle.query_graphics_descriptor(output) else { return 0; };
    *found = u16::from(has_descriptor);
    1
}

unsafe extern "C" fn get_metafile_lct(
    slot: &Option<Metafile<'_>>, info: &mut LogicalColorTableInfo, capacity: u16, table: *mut i32,
) -> i32 {
    *info = LogicalColorTableInfo::default();
    let Some(handle) = slot.as_ref() else { return 0; };
    let values = i32::from(capacity) / 8 * 2;
    let Some(count) = color_table_len(values, table) else { return 0; };
    let table = if count == 0 { &mut [] } else { unsafe { core::slice::from_raw_parts_mut(table, count) } };
    let Ok((format, written)) = handle.query_logical_color_table(table) else { return 0; };
    info.format = format as i32;
    info.values_written = written as u32;
    1
}

unsafe extern "C" fn load_metafile<'a>(
    path: *const core::ffi::c_char, storage: *mut u8, count: i32, slot: &mut Option<Metafile<'a>>,
) -> i32 {
    if path.is_null() || slot.is_some() { return 0; }
    let Some(storage) = (unsafe { metafile_buffer(storage, count) }) else { return 0; };
    let path = unsafe { core::ffi::CStr::from_ptr(path) }.to_bytes();
    let Ok(handle) = super::load_metafile(path, storage) else { return 0; };
    *slot = Some(handle);
    1
}

unsafe extern "C" fn save_metafile(slot: &mut Option<Metafile<'_>>, path: *const core::ffi::c_char) -> i32 {
    if path.is_null() { return 0; }
    let path = unsafe { core::ffi::CStr::from_ptr(path) }.to_bytes();
    i32::from(super::save_metafile(path, slot).is_ok())
}

extern "C" fn metafile_read_request(handle: &Metafile<'_>, start: bool) -> i32 {
    let result = if start { handle.start_read_request() } else { handle.end_read_request() };
    i32::from(result.is_ok())
}

unsafe extern "C" fn copy_metafile<'a>(
    source: &Option<Metafile<'_>>, storage: *mut u8, count: i32, slot: &mut Option<Metafile<'a>>,
) -> i32 {
    let Some(source) = source.as_ref() else { return 0; };
    if slot.is_some() { return 0; }
    let Some(storage) = (unsafe { metafile_buffer(storage, count) }) else { return 0; };
    let Ok(handle) = source.copy_to(storage) else { return 0; };
    *slot = Some(handle);
    1
}

unsafe extern "C" fn convert_goca_poly(
    count: u16, source: *const u8, source_format: u16, destination: *mut u8, destination_format: u16,
) -> *mut u8 {
    use dcpu32_gpi::metafile;
    if count == 0 {
        return destination;
    }
    let (Ok(source_width), Ok(destination_width)) = (
        metafile::goca_coordinate_width(source_format), metafile::goca_coordinate_width(destination_format),
    ) else {
        return core::ptr::null_mut();
    };
    let source_len = usize::from(count) * source_width;
    let destination_len = usize::from(count) * destination_width;
    let gap = source.addr().abs_diff(destination.addr());
    let earlier_len = if source.addr() <= destination.addr() { source_len } else { destination_len };
    if source.is_null() || destination.is_null() || gap < earlier_len {
        return core::ptr::null_mut();
    }
    let input = unsafe { core::slice::from_raw_parts(source, source_len) };
    let output = unsafe { core::slice::from_raw_parts_mut(destination, destination_len) };
    match metafile::convert_goca_poly(count, input, source_format, output, destination_format) {
        Ok(written) => destination.wrapping_add(written),
        Err(_) => core::ptr::null_mut(),
    }
}

unsafe extern "C" fn query_metafile_bits(
    slot: &Option<Metafile<'_>>, offset: i32, count: i32, output: *mut u8,
) -> i32 {
    let (Some(handle), Ok(offset)) = (slot.as_ref(), usize::try_from(offset)) else { return 0; };
    if offset >= handle.bytes().len() { return 0; }
    let Some(output) = (unsafe { metafile_buffer(output, count) }) else { return 0; };
    i32::from(handle.query_bits(offset, output).is_ok())
}

unsafe extern "C" fn set_metafile_bits(
    slot: &mut Option<Metafile<'_>>, offset: i32, count: i32, input: *const u8,
) -> i32 {
    let (Some(handle), Ok(offset), Ok(len)) = (slot.as_mut(), usize::try_from(offset), usize::try_from(count))
        else { return 0; };
    if offset >= handle.bytes().len() || len > handle.bytes().len() - offset { return 0; }
    let data = if len == 0 { &[] } else {
        if input.is_null() { return 0; }
        unsafe { core::slice::from_raw_parts(input, len) }
    };
    i32::from(handle.set_bits(offset, data).is_ok())
}

static SEGMENT_CHANGE: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, &SegmentChange) -> i32 = segment_change;
static COMMENT: for<'a> unsafe extern "C" fn(&mut SegmentStore<'a>, usize, *const u8) -> i32 =
    comment;

unsafe extern "C" fn comment<'a>(segments: &mut SegmentStore<'a>, length: usize, data: *const u8) -> i32 {
    let data = if length == 0 { &[] } else { unsafe { core::slice::from_raw_parts(data, length) } };
    i32::from(segments.comment(data).is_ok())
}

static SEGMENT_CHARACTERISTICS: for<'a> extern "C" fn(
    &Gpi<'_>, &mut SegmentStore<'a>, i32, &SegmentData<'_>, &mut SegmentByteStorage<'a>,
) -> i32 = segment_characteristics;

extern "C" fn segment_characteristics<'a>(
    ps: &Gpi<'_>, segments: &mut SegmentStore<'a>, id: i32,
    parameters: &SegmentData<'_>, storage: &mut SegmentByteStorage<'a>,
) -> i32 {
    i32::from(segments.segment_characteristics(ps, id, parameters.bytes, storage).is_ok())
}

static SET_SEGMENT_ATTR: extern "C" fn(&mut SegmentStore<'_>, u32, SegmentAttr, bool) -> i32 = set_segment_attr;
static QUERY_SEGMENT_ATTR: extern "C" fn(&SegmentStore<'_>, u32, SegmentAttr) -> i32 = query_segment_attr;
static SET_SEGMENT_PRIORITY: extern "C" fn(&mut SegmentStore<'_>, u32, u32, bool) -> i32 = set_segment_priority;
static QUERY_SEGMENT_PRIORITY: extern "C" fn(&SegmentStore<'_>, u32, bool) -> i32 = query_segment_priority;

extern "C" fn set_segment_attr(segments: &mut SegmentStore<'_>, id: u32, attr: SegmentAttr, enabled: bool) -> i32 {
    if id == 0 {
        segments.set_initial_segment_attr(attr, enabled);
        1
    } else {
        i32::from(segments.set_segment_attr(id, attr, enabled).is_ok())
    }
}

extern "C" fn query_segment_attr(segments: &SegmentStore<'_>, id: u32, attr: SegmentAttr) -> i32 {
    if id == 0 {
        i32::from(segments.initial_segment_attr(attr))
    } else {
        segments.segment_attr(id, attr).map_or(-1, i32::from)
    }
}

extern "C" fn set_segment_priority(segments: &mut SegmentStore<'_>, id: u32, reference: u32, higher: bool) -> i32 {
    i32::from(segments.set_priority(id, reference, higher).is_ok())
}

extern "C" fn query_segment_priority(segments: &SegmentStore<'_>, reference: u32, higher: bool) -> i32 {
    segments.query_priority(reference, higher).map_or(-1, |id| id.unwrap_or(0) as i32)
}

static EDIT_ELEMENT: extern "C" fn(&mut SegmentStore<'_>, &ElementEdit) -> i32 = edit_element;
static QUERY_ELEMENT_POINTER: extern "C" fn(&SegmentStore<'_>) -> i32 = query_element_pointer;
static QUERY_ELEMENT_TYPE: unsafe extern "C" fn(&SegmentStore<'_>, &mut i32, u16, *mut u8) -> i32 = query_element_type;
static QUERY_ELEMENT: unsafe extern "C" fn(&SegmentStore<'_>, u16, u16, *mut u8) -> i32 = query_element;
static RECORD_ELEMENT: for<'a> extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'a>, &'a GraphicsElement<'a>) -> i32 = record_element;
static BEGIN_ELEMENT: for<'a> extern "C" fn(&mut SegmentStore<'a>, i32, &'a [u8], &mut ElementStorage<'a>) -> i32 = begin_element;
static END_ELEMENT: extern "C" fn(&mut SegmentStore<'_>) -> i32 = end_element;

unsafe extern "C" fn query_element_type(
    segments: &SegmentStore<'_>, kind: &mut i32, capacity: u16, description: *mut u8,
) -> i32 {
    let Ok((element_kind, text, length)) = segments.query_element_info() else { return -1; };
    if capacity != 0 {
        let count = text.len().min(usize::from(capacity) - 1);
        unsafe {
            core::ptr::copy_nonoverlapping(text.as_ptr(), description, count);
            description.add(count).write(0);
        }
    }
    *kind = element_kind;
    length as i32
}

unsafe extern "C" fn query_element(segments: &SegmentStore<'_>, offset: u16, capacity: u16, out: *mut u8) -> i32 {
    let Ok((_, _, length)) = segments.query_element_info() else { return -1; };
    if usize::from(offset) >= length { return -1; }
    segments.query_element_into(offset.into(), capacity.into(), |index, bytes| {
        unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), out.add(index), bytes.len()) };
    }).map_or(-1, |count| count as i32)
}

extern "C" fn record_element<'a>(
    ps: &mut Gpi<'_>, segments: &mut SegmentStore<'a>, element: &'a GraphicsElement<'a>,
) -> i32 {
    ps.draw_status(|ps| segments.element(element, ps)).unwrap_or(0)
}

extern "C" fn begin_element<'a>(
    segments: &mut SegmentStore<'a>, kind: i32, description: &'a [u8], storage: &mut ElementStorage<'a>,
) -> i32 {
    i32::from(segments.begin_element(kind, description, storage).is_ok())
}

extern "C" fn end_element(segments: &mut SegmentStore<'_>) -> i32 {
    i32::from(segments.end_element().is_ok())
}

extern "C" fn edit_element(segments: &mut SegmentStore<'_>, edit: &ElementEdit) -> i32 {
    i32::from(segments.edit_element(*edit).is_ok())
}

extern "C" fn query_element_pointer(segments: &SegmentStore<'_>) -> i32 {
    segments.query_element_pointer().map_or(-1, |position| position as i32)
}

extern "C" fn segment_change(ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>, change: &SegmentChange) -> i32 {
    i32::from(ps.change_segment(segments, *change).is_ok())
}

static SEGMENT_DRAW: extern "C" fn(&mut Gpi<'_>, &SegmentStore<'_>, &SegmentDraw) -> i32 = segment_draw;

static SET_STOP_DRAW: extern "C" fn(&Gpi<'_>, bool) = set_stop_draw;
static QUERY_STOP_DRAW: extern "C" fn(&Gpi<'_>) -> i32 = query_stop_draw;

extern "C" fn set_stop_draw(ps: &Gpi<'_>, stop: bool) {
    ps.set_stop_draw(stop);
}

extern "C" fn query_stop_draw(ps: &Gpi<'_>) -> i32 {
    i32::from(ps.query_stop_draw())
}

extern "C" fn segment_draw(ps: &mut Gpi<'_>, segments: &SegmentStore<'_>, draw: &SegmentDraw) -> i32 {
    let result = match *draw {
        SegmentDraw::Chain => segments.draw_chain(ps),
        SegmentDraw::From(first, last) => segments.draw_from(first, last, ps),
        SegmentDraw::Single(id) => segments.draw_segment(id, ps),
        SegmentDraw::Dynamics => segments.draw_dynamics(ps),
    };
    i32::from(result.is_ok())
}

static SEGMENT_NAMES: unsafe extern "C" fn(&Gpi<'_>, &SegmentStore<'_>, i32, i32, i32, *mut i32) -> i32 = segment_names;
static SEGMENT_LENGTH: extern "C" fn(&Gpi<'_>, &SegmentStore<'_>, i32) -> i32 = segment_length;
static SET_SEGMENT_OFFSET: extern "C" fn(&Gpi<'_>, &mut SegmentStore<'_>, i32) -> i32 = set_segment_offset;
static QUERY_SEGMENT_OFFSET: extern "C" fn(&Gpi<'_>, &SegmentStore<'_>) -> i32 = query_segment_offset;
static EDIT_SEGMENT_BYTES: for<'a> extern "C" fn(
    &Gpi<'_>, &mut SegmentStore<'a>, &SegmentByteEdit<'_>, &mut SegmentByteStorage<'a>,
) -> i32 = edit_segment_bytes;
static MOVE_SEGMENT_BYTES: for<'a> extern "C" fn(
    &Gpi<'_>, &mut SegmentStore<'a>, &mut SegmentMoveData, &mut SegmentByteStorage<'a>,
) -> i32 = move_segment_bytes;

extern "C" fn edit_segment_bytes<'a>(
    ps: &Gpi<'_>, segments: &mut SegmentStore<'a>, edit: &SegmentByteEdit<'_>, storage: &mut SegmentByteStorage<'a>,
) -> i32 {
    i32::from(!ps.is_micro() && segments.edit_segment_bytes(*edit, &mut storage.bytes).is_ok())
}

extern "C" fn move_segment_bytes<'a>(
    ps: &Gpi<'_>, segments: &mut SegmentStore<'a>, request: &mut SegmentMoveData, storage: &mut SegmentByteStorage<'a>,
) -> i32 {
    if ps.is_micro() || request.source == 0 || request.destination == 0
        || !ps.allows_segment_name(request.source) || !ps.allows_segment_name(request.destination)
    {
        return 0;
    }
    let Ok(count) = usize::try_from(request.count) else { return 0; };
    let Ok(moved) = segments.move_segment_bytes(
        (request.source as u32, request.source_offset),
        (request.destination as u32, request.destination_offset),
        count, &mut storage.bytes,
    ) else { return 0; };
    request.count = moved as i32;
    if moved == count { 1 } else { 2 }
}

extern "C" fn set_segment_offset(ps: &Gpi<'_>, segments: &mut SegmentStore<'_>, offset: i32) -> i32 {
    i32::from(!ps.is_micro() && segments.set_segment_offset(offset).is_ok())
}

extern "C" fn query_segment_offset(ps: &Gpi<'_>, segments: &SegmentStore<'_>) -> i32 {
    if ps.is_micro() {
        return -1;
    }
    segments.query_segment_offset().unwrap_or(-1)
}

extern "C" fn segment_length(ps: &Gpi<'_>, segments: &SegmentStore<'_>, id: i32) -> i32 {
    if ps.is_micro() || id == 0 || !ps.allows_segment_name(id) {
        return -1;
    }
    segments.native_segment_length(id as u32).unwrap_or(-1)
}

static GET_DATA: unsafe extern "C" fn(&SegmentStore<'_>, i32, &mut i32, i32, *mut u8) -> i32 = get_data;
static PUT_DATA: for<'a> extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'a>, i32, &mut i32, &SegmentData<'a>) -> i32 = put_data;

unsafe extern "C" fn get_data(
    segments: &SegmentStore<'_>, id: i32, offset: &mut i32, capacity: i32, out: *mut u8,
) -> i32 {
    let (Ok(capacity), Ok(mut next)) = (usize::try_from(capacity), usize::try_from(*offset)) else { return -1; };
    if id == 0 || capacity > MAX_ORDER_DATA || (capacity != 0 && out.is_null()) {
        return -1;
    }
    let result = segments.get_data_into(id as u32, &mut next, &mut None, capacity, |index, bytes| {
        unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), out.add(index), bytes.len()) };
    });
    let Ok(written) = result else { return -1; };
    let Ok(next) = i32::try_from(next) else { return -1; };
    *offset = next;
    written as i32
}

extern "C" fn put_data<'a>(
    ps: &mut Gpi<'_>, segments: &mut SegmentStore<'a>, format: i32, count: &mut i32, data: &SegmentData<'a>,
) -> i32 {
    if ps.is_micro() {
        return 0;
    }
    let format = match format {
        0 => ps.coordinate_format(),
        4 => CoordinateFormat::PcLong,
        1 => CoordinateFormat::S370Short,
        2 => CoordinateFormat::PcShort,
        _ => return 0,
    };
    let Ok(length) = usize::try_from(*count) else { return 0; };
    if length > MAX_ORDER_DATA {
        return 0;
    }
    let Some(bytes) = data.bytes.get(..length) else { return 0; };
    let mut consumed = 0;
    let result = ps.draw_status(|ps| segments.put_data(format, bytes, &mut consumed, ps));
    if consumed == 0 {
        return 0;
    }
    *count = consumed as i32;
    result.unwrap_or(0)
}

unsafe extern "C" fn segment_names(
    ps: &Gpi<'_>, segments: &SegmentStore<'_>, first: i32, last: i32, capacity: i32, out: *mut i32,
) -> i32 {
    if !ps.allows_segment_name_range(first, last) || capacity < 0 {
        return -1;
    }
    if capacity == 0 {
        return 0;
    }
    if out.is_null() || !out.is_aligned() {
        return -1;
    }
    let mut count = 0;
    for id in segments.segment_names(first as u32, last as u32).take(capacity as usize) {
        unsafe { out.add(count).write(id as i32) };
        count += 1;
    }
    count as i32
}

pub struct NativeModule<'a> {
    mapping: Mapping,
    gre_registration: Option<GreRegistration>,
    name: &'a [u8],
    _dependency: Option<&'a NativeModule<'a>>,
}

struct Mapping {
    address: *mut u8,
    length: usize,
}

impl Mapping {
    fn unmap(&mut self) -> Result<(), u32> {
        if self.length != 0 {
            unsafe { vm::munmap(self.address, self.length)?; }
            self.length = 0;
        }
        Ok(())
    }

    fn bytes(&self) -> &[u8] {
        unsafe { core::slice::from_raw_parts(self.address, self.length) }
    }
}

// The guest and both graphics modules share the PS layout from the same build.
type DrawPoints = unsafe extern "C" fn(&mut dcpu32_gpi::Gpi<'_>, *const dcpu32_gpi::Point, i32, u32) -> i32;

static DRAW_POINTS: DrawPoints = draw_points;
static FILLET_SHARP: unsafe extern "C" fn(&mut Gpi<'_>, *const Point, i32, *const i32) -> i32 =
    draw_fillet_sharp;
static SEGMENT_FILLET_SHARP: for<'a> unsafe extern "C" fn(
    &mut Gpi<'_>, &mut SegmentStore<'a>, *const Point, i32, *const i32, Option<&mut PolylineStorage<'a>>,
) -> i32 = segment_fillet_sharp;

// For nonzero count the caller supplies count initialized points.
unsafe fn point_input<'a>(points: *const Point, count: i32) -> Option<&'a [Point]> {
    let len = usize::try_from(count).ok()?;
    if len == 0 { return Some(&[]); }
    if points.is_null() || !points.is_aligned() || len > isize::MAX as usize / core::mem::size_of::<Point>() {
        return None;
    }
    Some(unsafe { core::slice::from_raw_parts(points, len) })
}

unsafe extern "C" fn draw_points(
    ps: &mut dcpu32_gpi::Gpi<'_>, points: *const dcpu32_gpi::Point, count: i32, selector: u32,
) -> i32 {
    let Some(points) = (unsafe { point_input(points, count) }) else { return 0; };
    pmgre::gre_entry5(ps, points, count, 0, selector).unwrap_or(0)
}

unsafe fn sharp_fillet_input<'a>(
    points: *const Point, count: i32, sharpness: *const i32,
) -> Option<(&'a [Point], &'a [i32])> {
    if count < 2 || count % 2 != 0 || sharpness.is_null() || !sharpness.is_aligned() {
        return None;
    }
    let points = unsafe { point_input(points, count) }?;
    let sharpness = unsafe { core::slice::from_raw_parts(sharpness, points.len() / 2) };
    Some((points, sharpness))
}

unsafe extern "C" fn draw_fillet_sharp(
    ps: &mut Gpi<'_>, points: *const Point, count: i32, sharpness: *const i32,
) -> i32 {
    let Some((points, sharpness)) = (unsafe { sharp_fillet_input(points, count, sharpness) }) else { return 0; };
    ps.draw_status(|ps| ps.poly_fillet_sharp(points, sharpness)).unwrap_or(0)
}

unsafe extern "C" fn segment_fillet_sharp<'a>(
    ps: &mut Gpi<'_>, segments: &mut SegmentStore<'a>, points: *const Point, count: i32,
    sharpness: *const i32, storage: Option<&mut PolylineStorage<'a>>,
) -> i32 {
    let Some((points, sharpness)) = (unsafe { sharp_fillet_input(points, count, sharpness) }) else { return 0; };
    ps.draw_status(|ps| segments.poly_fillet_sharp(ps, points, sharpness, storage)).unwrap_or(0)
}
type PelOperation = extern "C" fn(&mut dcpu32_gpi::Gpi<'_>, &dcpu32_gpi::Point, u32) -> i32;

static PEL_OPERATION: PelOperation = pel_operation;

extern "C" fn pel_operation(ps: &mut dcpu32_gpi::Gpi<'_>, at: &dcpu32_gpi::Point, selector: u32) -> i32 {
    use dcpu32_gpi::pmgre;
    let error = if selector == pmgre::QUERY_PEL { -1 } else { 0 };
    pmgre::gre_entry4(ps, *at, 0, selector).unwrap_or(error)
}

static REGION_OPERATION: extern "C" fn(&mut Gpi<'_>, &mut RegionOperation<'_>, u32) -> i32 = region_operation;

type ClipEditFn = for<'a> extern "C" fn(&mut Gpi<'a>, &ClipRegionEdit<'a>) -> i32;
static CLIP_EDIT: ClipEditFn = clip_edit;

extern "C" fn clip_edit<'a>(ps: &mut Gpi<'a>, request: &ClipRegionEdit<'a>) -> i32 {
    ps.edit_clip_region(request.edit, request.storage).map_or(0, |kind| kind as i32)
}

type ClipSelectFn = for<'a> extern "C" fn(&mut Gpi<'a>, &mut ClipSelection<'a>) -> i32;
static CLIP_SELECT: ClipSelectFn = clip_select;

extern "C" fn clip_select<'a>(ps: &mut Gpi<'a>, selection: &mut ClipSelection<'a>) -> i32 {
    let Ok((kind, previous)) = ps.select_clip_region(selection.handle) else { return 0; };
    selection.previous = previous;
    kind as i32
}

pub(crate) extern "C" fn region_operation(ps: &mut Gpi<'_>, op: &mut RegionOperation<'_>, selector: u32) -> i32 {
    use dcpu32_gpi::region::{CombineMode, Coverage};
    match (selector, op) {
        (pmgre::CREATE_REGION, RegionOperation::Create(rects, slot)) if slot.is_none() => {
            let Ok(region) = ps.create_region(rects) else { return 0; };
            **slot = Some(region);
            1
        }
        (pmgre::SET_REGION, RegionOperation::Set(region, rects)) => i32::from(ps.set_region(region, rects).is_ok()),
        (pmgre::DESTROY_REGION, RegionOperation::Destroy(region)) => i32::from(ps.destroy_region(region).is_ok()),
        (pmgre::PAINT_REGION, RegionOperation::Paint(region)) => {
            let Ok(region) = ps.resolve_region(region) else { return 0; };
            i32::from(ps.paint_region(&region).is_ok())
        }
        (pmgre::EQUAL_REGION, RegionOperation::Equal(first, second)) => {
            let (Ok(first), Ok(second)) = (ps.resolve_region(first), ps.resolve_region(second)) else { return 0; };
            1 + i32::from(*first == *second)
        }
        (pmgre::POINT_IN_REGION, RegionOperation::Point(region, point)) => {
            let Ok(region) = ps.resolve_region(region) else { return 0; };
            1 + i32::from(region.contains(**point))
        }
        (pmgre::RECT_IN_REGION, RegionOperation::Rectangle(region, rect)) => {
            let Ok(region) = ps.resolve_region(region) else { return 0; };
            match region.coverage(**rect) {
                Coverage::Outside => 1,
                Coverage::Partial => 2,
                Coverage::Inside => 3,
            }
        }
        (pmgre::QUERY_REGION_BOX, RegionOperation::Bounds(region, out)) => {
            let Ok(region) = ps.resolve_region(region) else { return 0; };
            **out = region.bounds();
            region.kind() as i32
        }
        (pmgre::QUERY_REGION_RECTS, RegionOperation::Rectangles(region, query)) => {
            let Ok(region) = ps.resolve_region(region) else { return 0; };
            i32::from(region.query_rectangles(query.bounds, query.control, query.rects).is_ok())
        }
        (pmgre::OFFSET_REGION, RegionOperation::Offset(region, delta)) => {
            i32::from(ps.offset_region(region, **delta).is_ok())
        }
        (pmgre::COMBINE_REGION, RegionOperation::Combine(dest, first, second, mode)) => {
            let mode = match *mode {
                1 => CombineMode::Or,
                2 => CombineMode::Copy,
                4 => CombineMode::Xor,
                6 => CombineMode::And,
                7 => CombineMode::Diff,
                _ => return 0,
            };
            ps.combine_regions(dest, *first, *second, mode).map(|kind| kind as i32).unwrap_or(0)
        }
        (pmgre::QUERY_CLIP_BOX, RegionOperation::ClipBox(out)) => {
            let Ok((kind, bounds)) = ps.query_clip_box() else { return 0; };
            **out = bounds;
            kind as i32
        }
        (pmgre::QUERY_CLIP_BOX, RegionOperation::DeviceClipBox(out)) => {
            let Ok((kind, bounds)) = ps.query_device_clip_box() else { return 0; };
            **out = bounds;
            kind as i32
        }
        _ => 0,
    }
}

type ColorOperation = extern "C" fn(&mut dcpu32_gpi::Gpi<'_>, u32, i32, u32) -> i32;

static COLOR_OPERATION: ColorOperation = color_operation;

static MARKER_SET: extern "C" fn(&mut Gpi<'_>, u8) -> i32 = set_marker_set;
static MARKER_SYMBOL: extern "C" fn(&mut Gpi<'_>, u8) -> i32 = set_marker_symbol;
static MARKER_BOX: extern "C" fn(&mut Gpi<'_>, &Point, Option<&mut SegmentStore<'_>>) -> i32 = set_marker_box;

extern "C" fn set_marker_box(ps: &mut Gpi<'_>, size: &Point, segments: Option<&mut SegmentStore<'_>>) -> i32 {
    let result = match segments {
        Some(segments) => segments.set_marker_box(ps, *size),
        None => ps.set_marker_box(size.x, size.y),
    };
    i32::from(result.is_ok())
}

extern "C" fn set_marker_symbol(ps: &mut Gpi<'_>, symbol: u8) -> i32 {
    i32::from(ps.set_marker(symbol).is_ok())
}

extern "C" fn set_marker_set(ps: &mut Gpi<'_>, id: u8) -> i32 {
    i32::from(ps.set_marker_set(id).is_ok())
}

static SET_BITMAP_ID: for<'a> extern "C" fn(&mut Gpi<'a>, &'a Bitmap<'a>, i32) -> i32 =
    set_bitmap_id;
static QUERY_BITMAP_HANDLE: extern "C" fn(&Gpi<'_>, i32) -> i32 = query_bitmap_handle;

extern "C" fn set_bitmap_id<'a>(ps: &mut Gpi<'a>, bitmap: &'a Bitmap<'a>, id: i32) -> i32 {
    let Ok(id) = u8::try_from(id) else { return 0; };
    i32::from(ps.set_bitmap_id(id, bitmap).is_ok())
}

extern "C" fn query_bitmap_handle(ps: &Gpi<'_>, id: i32) -> i32 {
    let Ok(id) = u8::try_from(id) else { return 0; };
    ps.query_bitmap_handle(id)
        .map_or(0, |bitmap| core::ptr::from_ref(bitmap).expose_provenance() as i32)
}

static VISIBILITY: unsafe extern "C" fn(&Gpi<'_>, *const (), u32) -> i32 = visibility;
static POINT_ARC: extern "C" fn(&mut Gpi<'_>, &[Point; 2]) -> i32 = point_arc;
static ARC_PARAMS: extern "C" fn(&mut Gpi<'_>, &dcpu32_gpi::arc::ArcParams) -> i32 = set_arc_params;

extern "C" fn set_arc_params(ps: &mut Gpi<'_>, params: &dcpu32_gpi::arc::ArcParams) -> i32 {
    i32::from(!params.is_degenerate() && ps.set_arc_params(*params).is_ok())
}
static SEGMENT_POINT: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, &Point, u32) -> i32 =
    segment_point;
static SET_POSITION: extern "C" fn(&mut Gpi<'_>, &Point, Option<&mut SegmentStore<'_>>) -> i32 =
    set_position;
static SEGMENT_POINT_ORDERS: for<'a> unsafe extern "C" fn(
    &mut Gpi<'_>, &mut SegmentStore<'a>, *const Point, i32, Option<&mut PolylineStorage<'a>>, u32,
) -> i32 = segment_point_orders;
static SEGMENT_TEXT: for<'a> extern "C" fn(
    &mut Gpi<'_>, &mut SegmentStore<'a>, Option<&Point>, &pmgre::TextRun<'_>,
    Option<&mut PolylineStorage<'a>>, u32,
) -> i32 = segment_text;
static SEGMENT_POINT_ARC: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, &[Point; 2]) -> i32 =
    segment_point_arc;
static SEGMENT_ARC_PARAMS: extern "C" fn(
    &mut Gpi<'_>, &mut SegmentStore<'_>, &dcpu32_gpi::arc::ArcParams,
) -> i32 = segment_arc_params;

extern "C" fn point_arc(ps: &mut Gpi<'_>, points: &[Point; 2]) -> i32 {
    ps.draw_status(|ps| ps.point_arc(points[0], points[1])).unwrap_or(0)
}

extern "C" fn segment_point(
    ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>, point: &Point, selector: u32,
) -> i32 {
    ps.draw_status(|ps| match selector {
        pmgre::MOVE => segments.move_to(ps, *point),
        pmgre::POLY_LINE => segments.line_to(ps, *point),
        pmgre::POLY_MARKER => segments.marker(ps, *point),
        _ => Err(dcpu32_gpi::GpiError::UNSUPPORTED),
    }).unwrap_or(0)
}

extern "C" fn set_position(ps: &mut Gpi<'_>, point: &Point, segments: Option<&mut SegmentStore<'_>>) -> i32 {
    let result = if let Some(segments) = segments {
        segments.set_current_position(ps, *point)
    } else {
        ps.set_current_position(*point)
    };
    i32::from(result.is_ok())
}

unsafe extern "C" fn segment_point_orders<'a>(
    ps: &mut Gpi<'_>, segments: &mut SegmentStore<'a>, points: *const Point, count: i32,
    storage: Option<&mut PolylineStorage<'a>>, selector: u32,
) -> i32 {
    let Some(points) = (unsafe { point_input(points, count) }) else { return 0; };
    ps.draw_status(|ps| match selector {
        pmgre::POLY_LINE => segments.poly_line(ps, points, storage),
        pmgre::POLY_MARKER => segments.poly_marker(ps, points, storage),
        pmgre::POLY_SPLINE => segments.poly_spline(ps, points, storage),
        pmgre::POLY_FILLET => segments.poly_fillet(ps, points, storage),
        _ => Err(dcpu32_gpi::GpiError::UNSUPPORTED),
    }).unwrap_or(0)
}

extern "C" fn segment_point_arc(ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>, points: &[Point; 2]) -> i32 {
    ps.draw_status(|ps| segments.point_arc(ps, *points)).unwrap_or(0)
}

extern "C" fn segment_text<'a>(
    ps: &mut Gpi<'_>, segments: &mut SegmentStore<'a>, start: Option<&Point>, text: &pmgre::TextRun<'_>,
    storage: Option<&mut PolylineStorage<'a>>, selector: u32,
) -> i32 {
    ps.draw_status(|ps| match selector {
        pmgre::CHAR_STRING => segments.character_string(ps, start.copied(), text.bytes, storage),
        pmgre::CHAR_STRING_POS => segments.character_string_pos(ps, start.copied(), text, storage),
        _ => Err(dcpu32_gpi::GpiError::UNSUPPORTED),
    }).unwrap_or(0)
}

extern "C" fn segment_arc_params(
    ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>, params: &dcpu32_gpi::arc::ArcParams,
) -> i32 {
    i32::from(segments.set_arc_params(ps, *params).is_ok())
}

unsafe extern "C" fn visibility(ps: &Gpi<'_>, argument: *const (), selector: u32) -> i32 {
    use dcpu32_gpi::{region::Coverage, Rect};
    match selector {
        pmgre::POINT_VISIBLE => {
            let point = argument.cast::<Point>();
            if point.is_null() || !point.is_aligned() { return 0; }
            ps.point_visible(unsafe { point.read() }).map_or(0, |visible| 1 + i32::from(visible))
        }
        pmgre::RECT_VISIBLE => {
            let rect = argument.cast::<Rect>();
            if rect.is_null() || !rect.is_aligned() { return 0; }
            match ps.rect_visible(unsafe { rect.read() }) {
                Ok(Coverage::Outside) => 1,
                Ok(Coverage::Partial) => 2,
                Ok(Coverage::Inside) => 3,
                Err(_) => 0,
            }
        }
        _ => 0,
    }
}

static QUERY_COLOR: unsafe extern "C" fn(&Gpi<'_>, *mut i32, i32, u32) -> i32 = query_color;
static QUERY_COLOR_TABLE: unsafe extern "C" fn(&Gpi<'_>, u32, i32, i32, *mut i32, u32) -> i32 =
    query_color_table;
static CREATE_COLOR_TABLE: unsafe extern "C" fn(&mut Gpi<'_>, u32, i32, i32, i32, *const i32) -> i32 =
    create_color_table;

fn color_table_len(count: i32, values: *const i32) -> Option<usize> {
    let count = usize::try_from(count).ok()?;
    (count == 0 || (!values.is_null() && values.is_aligned()
        && count <= isize::MAX as usize / core::mem::size_of::<i32>()))
        .then_some(count)
}

unsafe extern "C" fn query_color_table(
    ps: &Gpi<'_>, options: u32, start: i32, count: i32, output: *mut i32, selector: u32,
) -> i32 {
    let Some(count) = color_table_len(count, output) else { return -1; };
    if start < 0 { return -1; }
    let output = if count == 0 { &mut [] } else { unsafe { core::slice::from_raw_parts_mut(output, count) } };
    match selector {
        pmgre::QUERY_LOG_COLOR_TABLE => ps.query_log_color_table(options, start, output).unwrap_or(-1),
        pmgre::QUERY_REAL_COLORS => ps.query_real_colors(options, start as usize, output)
            .map_or(-1, |written| written as i32),
        _ => -1,
    }
}

unsafe extern "C" fn create_color_table(
    ps: &mut Gpi<'_>, options: u32, format: i32, start: i32, count: i32, table: *const i32,
) -> i32 {
    use dcpu32_gpi::color::ColorFormat;
    let format = match format {
        0 => ColorFormat::Default,
        1 => ColorFormat::Indexed,
        2 => ColorFormat::Consecutive,
        3 => ColorFormat::Rgb,
        _ => return 0,
    };
    let Some(count) = color_table_len(count, table) else { return 0; };
    let table = if count == 0 { &[] } else { unsafe { core::slice::from_raw_parts(table, count) } };
    i32::from(ps.create_log_color_table(options, format, start, table).is_ok())
}

unsafe extern "C" fn query_color(
    ps: &Gpi<'_>, argument: *mut i32, value: i32, selector: u32,
) -> i32 {
    if selector == pmgre::QUERY_COLOR_DATA {
        if !(0..=3).contains(&value) {
            return 0;
        }
        let out = if value == 0 {
            &mut []
        } else {
            if argument.is_null() || !argument.is_aligned() {
                return 0;
            }
            unsafe { core::slice::from_raw_parts_mut(argument, value as usize) }
        };
        return i32::from(ps.query_color_data(out).is_ok());
    }
    let options = argument.addr() as u32;
    match selector {
        pmgre::QUERY_NEAREST_COLOR => ps.query_nearest_color(options, value).map(|rgb| rgb.to_u32() as i32),
        pmgre::QUERY_COLOR_INDEX => ps.query_color_index(options, value),
        pmgre::QUERY_RGB_COLOR => ps.query_rgb_color(options, value).map(|rgb| rgb.to_u32() as i32),
        _ => return -1,
    }
    .unwrap_or(-1)
}

extern "C" fn color_operation(ps: &mut dcpu32_gpi::Gpi<'_>, attribute: u32, color: i32, default: u32) -> i32 {
    use dcpu32_gpi::pmgre;
    pmgre::gre_entry6(ps, attribute, color, default, 0, pmgre::SET_ATTRIBUTE).unwrap_or(0)
}

static SEGMENT_PAINT: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, u32, i32) -> i32 = segment_paint;
static SEGMENT_STYLE: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, u32, u8) -> i32 = segment_style;
static LINE_ATTR: extern "C" fn(&mut Gpi<'_>, u32, i32, Option<&mut SegmentStore<'_>>) -> i32 = line_attr;

extern "C" fn line_attr(ps: &mut Gpi<'_>, opcode: u32, value: i32, segments: Option<&mut SegmentStore<'_>>) -> i32 {
    use dcpu32_gpi::LineAttribute;
    let attr = match opcode {
        0x11 => LineAttribute::CosmeticWidth(value),
        0x15 => LineAttribute::GeometricWidth(value),
        0x1a => LineAttribute::End(value),
        0x1b => LineAttribute::Join(value),
        _ => return 0,
    };
    let result = match segments {
        Some(segments) => segments.set_line_attribute(ps, attr),
        None => ps.set_line_attribute(attr),
    };
    i32::from(result.is_ok())
}

extern "C" fn segment_paint(ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>, attribute: u32, value: i32) -> i32 {
    let result = match attribute {
        1 | 2 => segments.set_color(ps, value, attribute == 2),
        3 | 4 => segments.set_mix(ps, value, attribute == 4),
        _ => return 0,
    };
    i32::from(result.is_ok())
}

extern "C" fn segment_style(ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>, opcode: u32, value: u8) -> i32 {
    let result = match opcode {
        0x18 => segments.set_line_type(ps, value),
        0x29 => segments.set_marker_symbol(ps, value),
        0x38 => segments.set_character_set(ps, value),
        0x39 => segments.set_character_mode(ps, i32::from(value)),
        0x3a => segments.set_character_direction(ps, i32::from(value)),
        0x3c => segments.set_marker_set(ps, value),
        _ => return 0,
    };
    i32::from(result.is_ok())
}

static SIMPLE_DRAW: extern "C" fn(&mut dcpu32_gpi::Gpi<'_>, u32) -> i32 = simple_draw;
static SET_CODE_PAGE: extern "C" fn(&mut Gpi<'_>, u16) -> i32 = set_code_page;
static DRAW_CONTROL: extern "C" fn(&mut Gpi<'_>, u32, u32, u32) -> i32 = draw_control;

extern "C" fn set_code_page(ps: &mut Gpi<'_>, page: u16) -> i32 {
    i32::from(ps.set_cp(page).is_ok())
}

extern "C" fn draw_control(ps: &mut Gpi<'_>, mask: u32, value: u32, reserved: u32) -> i32 {
    pmgre::gre_entry5_draw_control(ps, mask, value, reserved, pmgre::SET_DRAW_CONTROL).unwrap_or(0)
}

static PS_STACK: extern "C" fn(&mut Gpi<'_>, i32, u32) -> i32 = ps_stack;

extern "C" fn ps_stack(ps: &mut Gpi<'_>, id: i32, selector: u32) -> i32 {
    match selector {
        pmgre::SAVE_PS => pmgre::gre_entry3(ps, 0, selector).unwrap_or(0),
        pmgre::RESTORE_PS => i32::from(ps.restore(id).is_ok()),
        _ => 0,
    }
}

extern "C" fn simple_draw(ps: &mut dcpu32_gpi::Gpi<'_>, selector: u32) -> i32 {
    dcpu32_gpi::pmgre::gre_entry3(ps, 0, selector).unwrap_or(0)
}

type SetClipPath = for<'a> extern "C" fn(
    &mut dcpu32_gpi::Gpi<'a>, i32, u32, Option<&'a mut dcpu32_gpi::path::ClipPath<'a>>,
) -> i32;
static SET_CLIP_PATH: SetClipPath = set_clip_path;

extern "C" fn set_clip_path<'a>(
    ps: &mut dcpu32_gpi::Gpi<'a>, id: i32, options: u32, storage: Option<&'a mut dcpu32_gpi::path::ClipPath<'a>>,
) -> i32 {
    use dcpu32_gpi::path::FillMode;
    let mode = match (id, options) {
        (0, 0) | (1, 4) => FillMode::Alternate,
        (1, 6) => FillMode::Winding,
        _ => return 0,
    };
    i32::from(ps.set_clip_path(id, mode, storage).is_ok())
}

static PATH_OPERATION: extern "C" fn(&mut dcpu32_gpi::Gpi<'_>, i32, i32, u32) -> i32 = path_operation;

extern "C" fn path_operation(ps: &mut dcpu32_gpi::Gpi<'_>, id: i32, options: i32, selector: u32) -> i32 {
    use dcpu32_gpi::{path::FillMode, pmgre};
    let result = match selector {
        pmgre::BEGIN_AREA if 0 <= id && id <= 3 => {
            let mode = if id & 2 == 0 { FillMode::Alternate } else { FillMode::Winding };
            ps.begin_area(mode, id & 1 != 0)
        }
        pmgre::END_AREA if id == 0 => return ps.draw_status(|ps| ps.end_area()).unwrap_or(0),
        pmgre::BEGIN_PATH => ps.begin_path(id),
        pmgre::END_PATH if id == 0 => ps.end_path(),
        pmgre::FILL_PATH => {
            let mode = match options {
                0 => FillMode::Alternate,
                2 => FillMode::Winding,
                _ => return 0,
            };
            return ps.draw_status(|ps| ps.fill_path(id, mode)).unwrap_or(0);
        }
        pmgre::MODIFY_PATH => pmgre::gre_entry5_modify_path(ps, id, options, 0, selector).map(|_| ()),
        pmgre::STROKE_PATH => return ps.draw_status(|ps| ps.stroke_path(id, options as u32)).unwrap_or(0),
        _ => return 0,
    };
    i32::from(result.is_ok())
}

static DRAW_BOX: extern "C" fn(&mut Gpi<'_>, &[i32; 4], u32) -> i32 = draw_box;
static SEGMENT_BOX: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, &[i32; 4], u32) -> i32 = segment_box;

fn box_style(selector: u32) -> Option<dcpu32_gpi::BoxStyle> {
    use dcpu32_gpi::BoxStyle;
    Some(match selector {
        pmgre::FILL_BOX => BoxStyle::Fill,
        pmgre::FRAME_BOX => BoxStyle::Frame,
        pmgre::FRAME_FILL_BOX => BoxStyle::FrameFill,
        _ => return None,
    })
}

extern "C" fn draw_box(ps: &mut Gpi<'_>, &[x, y, horizontal, vertical]: &[i32; 4], selector: u32) -> i32 {
    let Some(style) = box_style(selector) else { return 0; };
    ps.draw_status(|ps| ps.rounded_box(Point::new(x, y), Point::new(horizontal, vertical), style)).unwrap_or(0)
}

extern "C" fn segment_box(
    ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>, &[x, y, horizontal, vertical]: &[i32; 4], selector: u32,
) -> i32 {
    let Some(style) = box_style(selector) else { return 0; };
    ps.draw_status(|ps| segments.rounded_box(ps, Point::new(x, y), Point::new(horizontal, vertical), style)).unwrap_or(0)
}

static FULL_ARC: extern "C" fn(&mut dcpu32_gpi::Gpi<'_>, i32, u32) -> i32 = full_arc;
static SEGMENT_FULL_ARC: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, i32, u32) -> i32 =
    segment_full_arc;

fn full_arc_style(selector: u32) -> Option<dcpu32_gpi::BoxStyle> {
    use dcpu32_gpi::{BoxStyle, pmgre};
    Some(match selector {
        pmgre::FILL_ARC => BoxStyle::Fill,
        pmgre::FRAME_ARC => BoxStyle::Frame,
        pmgre::FRAME_FILL_ARC => BoxStyle::FrameFill,
        _ => return None,
    })
}

extern "C" fn full_arc(ps: &mut Gpi<'_>, scale: i32, selector: u32) -> i32 {
    let Some(style) = full_arc_style(selector) else { return 0; };
    ps.draw_status(|ps| ps.full_arc(style, scale)).unwrap_or(0)
}

extern "C" fn segment_full_arc(ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>, scale: i32, selector: u32) -> i32 {
    let Some(style) = full_arc_style(selector) else { return 0; };
    ps.draw_status(|ps| segments.full_arc(ps, style, scale)).unwrap_or(0)
}
static PARTIAL_ARC: extern "C" fn(&mut dcpu32_gpi::Gpi<'_>, &dcpu32_gpi::Point, i32, i32, i32) -> i32 = partial_arc;
static SEGMENT_PARTIAL_ARC: for<'a> extern "C" fn(
    &mut Gpi<'_>, &mut SegmentStore<'a>, &Point, &[i32; 3], Option<&mut PolylineStorage<'a>>,
) -> i32 = segment_partial_arc;

extern "C" fn partial_arc(
    ps: &mut dcpu32_gpi::Gpi<'_>, center: &dcpu32_gpi::Point, scale: i32, start: i32, sweep: i32,
) -> i32 {
    ps.draw_status(|ps| ps.partial_arc(*center, scale, start, sweep)).unwrap_or(0)
}

extern "C" fn segment_partial_arc<'a>(
    ps: &mut Gpi<'_>, segments: &mut SegmentStore<'a>, center: &Point,
    &[scale, start, sweep]: &[i32; 3], storage: Option<&mut PolylineStorage<'a>>,
) -> i32 {
    ps.draw_status(|ps| segments.partial_arc(ps, *center, scale, start, sweep, storage)).unwrap_or(0)
}

static SET_BITMAP: for<'a> extern "C" fn(&mut Gpi<'a>, &mut Option<Bitmap<'a>>) -> i32 = set_bitmap;

pub(crate) extern "C" fn set_bitmap<'a>(ps: &mut Gpi<'a>, slot: &mut Option<Bitmap<'a>>) -> i32 {
    i32::from(ps.set_bitmap(slot).is_ok())
}

static DRAW_IMAGE: extern "C" fn(&mut Gpi<'_>, &ImageBits<'_>) -> i32 = draw_image;

extern "C" fn draw_image(ps: &mut Gpi<'_>, image: &ImageBits<'_>) -> i32 {
    ps.draw_status(|ps| ps.image(0, image.size.x, image.size.y, image.bytes)).unwrap_or(0)
}

static DRAW_TEXT: extern "C" fn(&mut Gpi<'_>, &TextRun<'_>, u32) -> i32 = draw_text;

extern "C" fn draw_text(ps: &mut Gpi<'_>, text: &TextRun<'_>, selector: u32) -> i32 {
    ps.draw_status(|ps| match selector {
        pmgre::CHAR_STRING => ps.char_string(None, text.bytes),
        pmgre::CHAR_STRING_POS => ps.char_string_pos(None, text.bytes, text.flags, text.rect, text.increments),
        _ => Err(dcpu32_gpi::GpiError::UNSUPPORTED),
    }).unwrap_or(0)
}

static QUERY_TEXT_BOX: extern "C" fn(&Gpi<'_>, &mut TextBox<'_>) -> i32 = query_text_box;

extern "C" fn query_text_box(ps: &Gpi<'_>, query: &mut TextBox<'_>) -> i32 {
    i32::from(ps.query_text_box(None, query.bytes, query.points).is_ok())
}

static FONT_QUERY: extern "C" fn(&Gpi<'_>, &mut FontQuery<'_>, u32) -> i32 = font_query;

static LOAD_FONTS: for<'a> extern "C" fn(&mut Gpi<'a>, &mut LoadFonts<'_, 'a>) -> i32 = load_fonts;

extern "C" fn load_fonts<'a>(ps: &mut Gpi<'a>, request: &mut LoadFonts<'_, 'a>) -> i32 {
    request.file_error = 0;
    if request.loaded.is_some() { return 0; }
    let Some(storage) = request.storage.take() else { return 0; };
    let mut count = 0;
    if let Err(error) = super::load_image_fonts_by_name(request.name, request.libpath, storage.bytes, |font| {
        let entry = storage.entries.get_mut(count).ok_or(dcpu32_gpi::GpiError::CAPACITY)?;
        entry.write(font);
        count += 1;
        Ok(())
    }) {
        if let super::FileError::Posix(errno) = error { request.file_error = errno; }
        return 0;
    }
    // Every element in this prefix is initialized and the application lent the storage for 'a.
    let fonts = unsafe { core::slice::from_raw_parts(storage.entries.as_ptr().cast::<ImageFont<'a>>(), count) };
    if ps.load_private_fonts(fonts).is_err() { return 0; }
    *request.loaded = Some(fonts);
    1
}

static PUBLIC_FONTS: extern "C" fn(&mut PublicFontRequest<'_>, u32) -> i32 = public_fonts;

extern "C" fn public_fonts(request: &mut PublicFontRequest<'_>, selector: u32) -> i32 {
    match super::change_public_fonts(request, selector == pmgre::LOAD_PUBLIC_FONTS) {
        Ok(()) => {
            request.file_error = 0;
            1
        }
        Err(error) => {
            request.file_error = error;
            0
        }
    }
}

static UNLOAD_FONTS: for<'a> extern "C" fn(&mut Gpi<'a>, &mut Option<&'a [ImageFont<'a>]>) -> i32 = unload_fonts;

extern "C" fn unload_fonts<'a>(ps: &mut Gpi<'a>, loaded: &mut Option<&'a [ImageFont<'a>]>) -> i32 {
    let Some(fonts) = *loaded else { return 0; };
    if ps.unload_private_fonts(fonts).is_err() { return 0; }
    *loaded = None;
    1
}

static FONT_DESCRIPTIONS: extern "C" fn(&mut FontDescriptions<'_>) -> i32 = font_descriptions;

extern "C" fn font_descriptions(request: &mut FontDescriptions<'_>) -> i32 {
    request.file_error = 0;
    match super::query_font_file_descriptions_by_name(request.name, request.libpath, request.scratch, request.entries) {
        Ok((written, remaining)) => {
            request.written = written;
            remaining as i32
        }
        Err(error) => {
            if let super::FileError::Posix(errno) = error { request.file_error = errno; }
            -1
        }
    }
}

static CREATE_LOG_FONT: extern "C" fn(&mut Gpi<'_>, i32, &LogicalFont<'_>) -> i32 = create_log_font;

extern "C" fn create_log_font(ps: &mut Gpi<'_>, id: i32, font: &LogicalFont<'_>) -> i32 {
    let Ok(id) = u8::try_from(id) else { return 0; };
    let Ok(attributes) = FontAttrs::parse(font.attributes) else { return 0; };
    ps.create_log_font(id, font.name.copied(), &attributes).map(|matched| matched as i32).unwrap_or(0)
}

static CHAR_ATTR: unsafe extern "C" fn(&mut Gpi<'_>, u32, u32, *const u8) -> i32 = char_attr;

unsafe extern "C" fn char_attr(ps: &mut Gpi<'_>, defaults: u32, mask: u32, data: *const u8) -> i32 {
    let (offset, length) = match mask {
        pmgre::CHAR_SET_MASK => (12, 2),
        pmgre::CHAR_MODE_MASK => (14, 2),
        pmgre::CHAR_BOX_MASK => (16, 8),
        pmgre::CHAR_ANGLE_MASK => (24, 8),
        pmgre::CHAR_SHEAR_MASK => (32, 8),
        pmgre::CHAR_DIRECTION_MASK => (40, 2),
        _ => return 0,
    };
    let mut bundle = [0; 42];
    if defaults == 0 {
        let field = unsafe { core::slice::from_raw_parts(data.add(offset), length) };
        bundle[offset..offset + length].copy_from_slice(field);
    } else if defaults != mask {
        return 0;
    }
    pmgre::gre_entry7(ps, 2, defaults, mask, &bundle, 0, 0x4218).unwrap_or(0)
}

static QUERY_CHAR_BOX: extern "C" fn(&Gpi<'_>, &mut Point) -> i32 = query_char_box;
static SEGMENT_CHAR_POINT: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, &Point, u32) -> i32 = segment_char_point;

extern "C" fn segment_char_point(ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>, point: &Point, mask: u32) -> i32 {
    let result = match mask {
        pmgre::CHAR_BOX_MASK => segments.set_character_box(ps, *point),
        pmgre::CHAR_ANGLE_MASK => segments.set_character_angle(ps, *point),
        pmgre::CHAR_SHEAR_MASK => segments.set_character_shear(ps, *point),
        _ => return 0,
    };
    i32::from(result.is_ok())
}

extern "C" fn query_char_box(ps: &Gpi<'_>, out: &mut Point) -> i32 {
    let Ok(size) = ps.char_box() else { return 0; };
    *out = size;
    1
}

static SET_ID: extern "C" fn(&mut Gpi<'_>, i32, u32) -> i32 = set_id;

extern "C" fn set_id(ps: &mut Gpi<'_>, id: i32, selector: u32) -> i32 {
    match selector {
        pmgre::DELETE_SET_ID => i32::from(ps.delete_set_id(id).is_ok()),
        pmgre::QUERY_NUMBER_SET_IDS if id == 0 => ps.number_set_ids() as i32,
        _ => -1,
    }
}

static SET_IDS: extern "C" fn(&Gpi<'_>, &mut SetIds<'_>) -> i32 = set_ids;

extern "C" fn set_ids(ps: &Gpi<'_>, sets: &mut SetIds<'_>) -> i32 {
    i32::from(ps.query_set_ids(sets.entries).is_ok())
}

static FONT_LIST: extern "C" fn(&Gpi<'_>, &mut FontList<'_>) -> i32 = font_list;

extern "C" fn font_list(ps: &Gpi<'_>, fonts: &mut FontList<'_>) -> i32 {
    let Ok((written, remaining)) = ps.query_fonts(fonts.options, fonts.face, fonts.stride, fonts.metrics)
        else { return -1; };
    fonts.written = written;
    remaining as i32
}

extern "C" fn font_query(ps: &Gpi<'_>, query: &mut FontQuery<'_>, selector: u32) -> i32 {
    let result = match (selector, query) {
        (pmgre::QUERY_FONT_METRICS, FontQuery::Metrics(out)) => ps.current_font_metrics(out),
        (pmgre::QUERY_KERNING_PAIRS, FontQuery::Kerning(out)) => {
            ps.current_font().and_then(|font| font.query_kerning_pairs(out))
        }
        (pmgre::QUERY_WIDTH_TABLE, FontQuery::Widths { first, widths }) => {
            let Ok(first) = u16::try_from(*first) else { return 0; };
            ps.current_width_table(first, widths)
        }
        _ => return 0,
    };
    i32::from(result.is_ok())
}

static TEXT_POSITIONS: extern "C" fn(&Gpi<'_>, Option<&Point>, &mut TextPositions<'_>) -> i32 =
    text_positions;

extern "C" fn text_positions(ps: &Gpi<'_>, start: Option<&Point>, query: &mut TextPositions<'_>) -> i32 {
    let increments = match query.flags {
        0 => None,
        dcpu32_gpi::font::CHS_VECTOR => Some(query.increments),
        _ => return 0,
    };
    let start = start.copied().unwrap_or_else(|| ps.position());
    i32::from(ps.query_char_string_pos_at(start, None, query.bytes, increments, query.points).is_ok())
}

static AREA_ATTR: extern "C" fn(
    &mut Gpi<'_>, &pmgre::AreaBundle, u32, u32, Option<&mut SegmentStore<'_>>,
) -> i32 = area_attr;

extern "C" fn area_attr(
    ps: &mut Gpi<'_>, bundle: &pmgre::AreaBundle, mask: u32, defaults: u32,
    segments: Option<&mut SegmentStore<'_>>,
) -> i32 {
    if defaults != 0 && defaults != mask { return 0; }
    let reset = defaults == mask;
    let result = match mask {
        pmgre::AREA_SET_MASK => {
            let Ok(set) = u8::try_from(if reset { 0 } else { bundle.set }) else { return 0; };
            match segments {
                Some(segments) => segments.set_pattern_set(ps, set),
                None => ps.set_pattern_set(set),
            }
        }
        pmgre::AREA_SYMBOL_MASK => {
            let Ok(symbol) = u8::try_from(if reset { 0 } else { bundle.symbol }) else { return 0; };
            match segments {
                Some(segments) => segments.set_pattern(ps, symbol),
                None => ps.set_pattern(symbol),
            }
        }
        pmgre::AREA_REFERENCE_MASK => {
            let point = if reset { Point::default() } else { bundle.reference };
            match segments {
                Some(segments) => segments.set_pattern_ref_point(ps, point),
                None => ps.set_pattern_ref_point(point),
            }
        }
        _ => return 0,
    };
    i32::from(result.is_ok())
}

static CREATE_BITMAP: extern "C" fn(&Gpi<'_>, u32, &mut CreateBitmap<'_, '_>) -> i32 = create_bitmap;

extern "C" fn create_bitmap(ps: &Gpi<'_>, options: u32, request: &mut CreateBitmap<'_, '_>) -> i32 {
    i32::from(request.initialize(ps, options).is_ok())
}

static BITMAP_SCANS: extern "C" fn(&mut Gpi<'_>, u16, u16, &mut BitmapScans<'_>, u32) -> i32 =
    bitmap_scans;

extern "C" fn bitmap_scans(ps: &mut Gpi<'_>, start: u16, count: u16, scans: &mut BitmapScans<'_>, selector: u32) -> i32 {
    bitmap_scans_for(ps, None, start, count, scans, selector)
}

pub(crate) fn bitmap_scans_for(
    ps: &mut Gpi<'_>, bitmap: Option<&mut Bitmap<'_>>, start: u16, count: u16,
    scans: &mut BitmapScans<'_>, selector: u32,
) -> i32 {
    let result = match (selector, scans) {
        (pmgre::SET_BITMAP_BITS, BitmapScans::Write { format, palette, bytes }) => {
            ps.write_bitmap_scans_to(bitmap, start, count, *format, palette, bytes)
        }
        (pmgre::QUERY_BITMAP_BITS, BitmapScans::Read { bits, palette, bytes }) => {
            ps.read_bitmap_scans_from(bitmap.as_deref(), start, count, *bits, palette, bytes)
        }
        _ => return -1,
    };
    result.map(|rows| rows as i32).unwrap_or(-1)
}

static BIT_BLT: unsafe extern "C" fn(&mut Gpi<'_>, &mut BlitSource<'_, '_>, *const Point, i32, i32, u32) -> i32 =
    bit_blt;
static SEGMENT_WCBITBLT: for<'a> extern "C" fn(
    &mut Gpi<'_>, &mut SegmentStore<'a>, Option<&'a Bitmap<'a>>, &[Point; 4], i32, u32,
) -> i32 = segment_wc_bit_blt;

extern "C" fn segment_wc_bit_blt<'a>(
    ps: &mut Gpi<'_>, segments: &mut SegmentStore<'a>, bitmap: Option<&'a Bitmap<'a>>,
    points: &[Point; 4], rop: i32, options: u32,
) -> i32 {
    let (Ok(rop), Ok(options)) = (u8::try_from(rop), u8::try_from(options)) else { return 0; };
    if ps.is_micro() && segments.has_open_segment() {
        return 0;
    }
    ps.draw_status(|ps| segments.wc_bit_blt(ps, bitmap, *points, rop, options)).unwrap_or(0)
}

pub(crate) unsafe extern "C" fn bit_blt(
    ps: &mut Gpi<'_>, source: &mut BlitSource<'_, '_>, points: *const Point, count: i32, rop: i32, options: u32,
) -> i32 {
    let Ok(rop) = u8::try_from(rop) else { return 0; };
    let compression = match options {
        0 => Compression::Or,
        1 => Compression::And,
        2 => Compression::Ignore,
        _ => return 0,
    };
    if !(2..=4).contains(&count) || points.is_null() || !points.is_aligned() { return 0; }
    let points = unsafe { core::slice::from_raw_parts(points, count as usize) };
    let result = match source {
        BlitSource::Surface(surface) => ps.bit_blt(*surface, points, rop, compression),
        BlitSource::WithinTarget(scratch) => ps.bit_blt_within(points, rop, compression, scratch),
        BlitSource::Bitmap(bitmap) => {
            let Ok(corners) = points.try_into() else { return 0; };
            return ps.draw_status(|ps| ps.wc_bit_blt(*bitmap, corners, rop, compression)).unwrap_or(0);
        }
    };
    i32::from(result.is_ok())
}

static QUERY_BITMAP_FORMATS: unsafe extern "C" fn(&Gpi<'_>, *mut i32, i32) -> i32 =
    query_bitmap_formats;

unsafe extern "C" fn query_bitmap_formats(ps: &dcpu32_gpi::Gpi<'_>, out: *mut i32, count: i32) -> i32 {
    let Ok(length) = usize::try_from(count) else { return 0 };
    if length % 2 != 0 || length > isize::MAX as usize / core::mem::size_of::<i32>() {
        return 0;
    }
    let formats = if length == 0 {
        &mut []
    } else {
        if out.is_null() || !out.is_aligned() { return 0; }
        unsafe { core::slice::from_raw_parts_mut(out, length) }
    };
    i32::from(ps.query_device_bitmap_formats(formats).is_ok())
}

type QueryCaps = unsafe extern "C" fn(&dcpu32_gpi::device::DeviceCaps, i32, *mut i32, i32) -> i32;

static QUERY_CAPS: QueryCaps = query_caps;
static DC_CAPS: extern "C" fn(
    &dcpu32_gpi::device::NativeDc<'_>, &mut core::mem::MaybeUninit<dcpu32_gpi::device::DeviceCaps>,
) -> i32 = dc_caps;
static QUERY_DC_LIFECYCLE: extern "C" fn(&dcpu32_gpi::device::NativeDc<'_>) -> i32 = query_dc_lifecycle;
static SET_DC_LIFECYCLE: extern "C" fn(&dcpu32_gpi::device::NativeDc<'_>, u32) -> i32 = set_dc_lifecycle;
static DC_ESCAPE: for<'a> extern "C" fn(
    &dcpu32_gpi::device::NativeDc<'a>, i32, &mut dcpu32_gpi::device::DeviceEscape<'_, 'a>,
) -> i32 = dc_escape;

extern "C" fn dc_escape<'a>(
    dc: &dcpu32_gpi::device::NativeDc<'a>, code: i32, request: &mut dcpu32_gpi::device::DeviceEscape<'_, 'a>,
) -> i32 {
    dc.escape(code, request)
}

extern "C" fn dc_caps(
    dc: &dcpu32_gpi::device::NativeDc<'_>,
    out: &mut core::mem::MaybeUninit<dcpu32_gpi::device::DeviceCaps>,
) -> i32 {
    let Some(caps) = dc.capabilities() else { return 0; };
    out.write(caps);
    1
}

extern "C" fn query_dc_lifecycle(dc: &dcpu32_gpi::device::NativeDc<'_>) -> i32 {
    dc.lifecycle_flags().map_or(-1, |flags| flags as i32)
}

extern "C" fn set_dc_lifecycle(dc: &dcpu32_gpi::device::NativeDc<'_>, flags: u32) -> i32 {
    i32::from(dc.set_lifecycle_flags(flags))
}

unsafe extern "C" fn query_caps(
    dc: &dcpu32_gpi::device::DeviceCaps, first: i32, out: *mut i32, count: i32,
) -> i32 {
    use dcpu32_gpi::device::CAP_COUNT;
    let Ok(length) = usize::try_from(count) else { return 0 };
    if length > CAP_COUNT || (length != 0 && (out.is_null() || !out.is_aligned())) {
        return 0;
    }
    let mut values = [0; CAP_COUNT];
    if dc.query(first, &mut values[..length]).is_err() {
        return 0;
    }
    if length != 0 {
        unsafe { core::ptr::copy_nonoverlapping(values.as_ptr(), out, length) };
    }
    1
}

static SET_PAGE: extern "C" fn(&mut dcpu32_gpi::Gpi<'_>, u32, i32, i32) -> i32 = set_page;

extern "C" fn set_page(ps: &mut dcpu32_gpi::Gpi<'_>, options: u32, width: i32, height: i32) -> i32 {
    use dcpu32_gpi::pmgre;
    pmgre::gre_entry6(ps, options, width, height as u32, 0, pmgre::SET_PS).unwrap_or(0)
}

type ResetPs = extern "C" fn(&mut dcpu32_gpi::Gpi<'_>, &mut dcpu32_gpi::segments::SegmentStore<'_>, u32) -> i32;

static RESET_PS: ResetPs = reset_ps;
type OpenDc = for<'a> extern "C" fn(
    &mut dcpu32_gpi::device::NativeDevice<'a, '_>, i32, &mut dcpu32_gpi::device::DeviceOpen<'a>,
) -> *mut ();
static OPEN_DC: OpenDc = open_dc;
static CLOSE_DC: extern "C" fn(&mut dcpu32_gpi::device::NativeDevice<'_, '_>, *const ()) -> i32 = close_dc;
type CreatePs = extern "C" fn(&mut dcpu32_gpi::device::NativeDevice<'_, '_>, &Point, u32, bool) -> *mut ();
type DestroyPs = extern "C" fn(&mut dcpu32_gpi::device::NativeDevice<'_, '_>, *const (), Option<&mut SegmentStore<'_>>) -> i32;
static CREATE_PS: CreatePs = create_ps;
static DESTROY_PS: DestroyPs = destroy_ps;
type AssociatePs = for<'a, 'slot> extern "C" fn(
    &mut dcpu32_gpi::device::NativeDevice<'a, 'slot>, *const (),
    Option<&'slot dcpu32_gpi::device::NativeDc<'a>>, &mut SegmentStore<'_>,
) -> i32;
static ASSOCIATE_PS: AssociatePs = associate_ps;

extern "C" fn associate_ps<'a, 'slot>(
    device: &mut dcpu32_gpi::device::NativeDevice<'a, 'slot>,
    ps: *const (),
    hdc: Option<&'slot dcpu32_gpi::device::NativeDc<'a>>,
    segments: &mut SegmentStore<'_>,
) -> i32 {
    if device.presentation().is_none_or(|current| core::ptr::from_ref(current).cast::<()>() != ps) {
        return 0;
    }
    i32::from(device.associate(hdc, segments).is_ok())
}

static DEVICE_NAMES: extern "C" fn(&mut dcpu32_gpi::device::DeviceNames<'_>) -> i32 = device_names;

extern "C" fn device_names(request: &mut dcpu32_gpi::device::DeviceNames<'_>) -> i32 {
    if request.driver.eq_ignore_ascii_case(dcpu32_gpi::device::IBM4201_DRIVER) {
        // Build 4.99 populates the IBM4201 records and returns FALSE.
        let _ = request.query_ibm4201();
        return 0;
    }
    i32::from(hercules_available() && request.query_hercules().is_ok())
}

static DEVICE_MODES: extern "C" fn(&mut dcpu32_gpi::device::DeviceModes<'_>) -> i32 = device_modes;

static DRIVER_INFO: extern "C" fn(
    &dcpu32_gpi::device::NativeDc<'_>, &dcpu32_gpi::device::DriverInfoTarget<'_, '_>, Option<u32>,
) -> u32 = driver_info;

extern "C" fn driver_info(
    caller: &dcpu32_gpi::device::NativeDc<'_>, target: &dcpu32_gpi::device::DriverInfoTarget<'_, '_>, value: Option<u32>,
) -> u32 {
    caller.driver_info(target, value).unwrap_or(u32::MAX)
}

extern "C" fn device_modes(request: &mut dcpu32_gpi::device::DeviceModes<'_>) -> i32 {
    let result = request.post_hercules();
    if result == dcpu32_gpi::device::DPDM_NONE && hercules_available() {
        result
    } else {
        dcpu32_gpi::device::DPDM_ERROR
    }
}

fn hercules_available() -> bool {
    let activation = dcpu32_gdi::DeviceActivation {
        mode: dcpu32_gdi::DeviceOpenMode::Information,
        request: dcpu32_gdi::DeviceRequest::new(dcpu32_gdi::DeviceProfile::Hercules),
    };
    crate::hgc::activate_device(activation).is_ok()
}

extern "C" fn open_dc<'a>(
    device: &mut dcpu32_gpi::device::NativeDevice<'a, '_>, kind: i32,
    request: &mut dcpu32_gpi::device::DeviceOpen<'a>,
) -> *mut () {
    if kind == dcpu32_gpi::device::OD_DIRECT && !device.device_slot().has_direct_printer() && !hercules_available() {
        return core::ptr::null_mut();
    }
    if device.open(kind, request).is_err() {
        return core::ptr::null_mut();
    }
    device.device_slot().handle().cast_mut()
}

extern "C" fn close_dc(device: &mut dcpu32_gpi::device::NativeDevice<'_, '_>, hdc: *const ()) -> i32 {
    i32::from(device.device_slot().handle() == hdc && device.close().is_ok())
}

#[inline(never)]
extern "C" fn create_ps(
    device: &mut dcpu32_gpi::device::NativeDevice<'_, '_>, size: &Point, options: u32, compatible_segments: bool,
) -> *mut () {
    device.create_with_compatibility(*size, options, compatible_segments)
        .map_or(core::ptr::null_mut(), |ps| core::ptr::from_mut(ps).cast())
}

#[inline(never)]
extern "C" fn destroy_ps(
    device: &mut dcpu32_gpi::device::NativeDevice<'_, '_>, ps: *const (), segments: Option<&mut SegmentStore<'_>>,
) -> i32 {
    if device.presentation().is_none_or(|current| core::ptr::from_ref(current).cast::<()>() != ps) {
        return 0;
    }
    i32::from(device.destroy(segments).is_ok())
}

extern "C" fn reset_ps(
    ps: &mut dcpu32_gpi::Gpi<'_>, segments: &mut dcpu32_gpi::segments::SegmentStore<'_>, options: u32,
) -> i32 {
    i32::from(ps.reset_ps(segments, options).is_ok())
}

type ConvertPoints = unsafe extern "C" fn(&dcpu32_gpi::Gpi<'_>, u32, u32, i32, *mut dcpu32_gpi::Point) -> i32;

static CONVERT_POINTS: ConvertPoints = convert_points;

unsafe extern "C" fn convert_points(
    ps: &dcpu32_gpi::Gpi<'_>, from: u32, to: u32, count: i32, points: *mut dcpu32_gpi::Point,
) -> i32 {
    use dcpu32_gpi::{Point, pmgre};
    let Ok(length) = usize::try_from(count) else { return 0 };
    if length > isize::MAX as usize / core::mem::size_of::<Point>() {
        return 0;
    }
    let points = if length == 0 {
        &mut []
    } else {
        if points.is_null() || !points.is_aligned() { return 0; }
        unsafe { core::slice::from_raw_parts_mut(points, length) }
    };
    pmgre::gre_entry7_convert(ps, from, to, points, count, 0, pmgre::CONVERT_POINTS).unwrap_or(0)
}

type SetMatrix = unsafe extern "C" fn(
    &mut dcpu32_gpi::Gpi<'_>, *const i32, i32, u32, dcpu32_gpi::transform::Space,
) -> i32;
static SET_MATRIX: SetMatrix = set_matrix;

static SET_SEGMENT_MATRIX: unsafe extern "C" fn(&mut SegmentStore<'_>, u32, i32, *const i32, i32) -> i32 = set_segment_matrix;
static QUERY_SEGMENT_MATRIX: unsafe extern "C" fn(&SegmentStore<'_>, u32, i32, *mut i32) -> i32 = query_segment_matrix;
static CALL_SEGMENT_MATRIX: unsafe extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, u32, i32, *const i32, i32) -> i32 = call_segment_matrix;
static SEGMENT_MODEL_MATRIX: unsafe extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, i32, *const i32, i32) -> i32 = segment_model_matrix;
static POP_ATTRIBUTES: extern "C" fn(&mut Gpi<'_>, i32, Option<&mut SegmentStore<'_>>) -> i32 = pop_attributes;

type Correlate = unsafe extern "C" fn(
    &mut Gpi<'_>, &SegmentStore<'_>, u32, u32, i32, Option<&Point>, i32, i32, *mut [i32; 2],
) -> i32;
static CORRELATE: Correlate = correlate;
static QUERY_STACK_FORMAT0: unsafe extern "C" fn(&Gpi<'_>, i32, u16, *mut u8, Option<&mut u32>) -> i32 =
    query_stack_format0;

static SET_APERTURE_SIZE: extern "C" fn(&mut Gpi<'_>, i32, Option<&Point>) -> i32 = set_aperture_size;
static SET_APERTURE_POSITION: extern "C" fn(&mut Gpi<'_>, Option<&Point>) -> i32 = set_aperture_position;
static QUERY_APERTURE: extern "C" fn(&Gpi<'_>, Option<&mut Point>, bool) -> i32 = query_aperture;
static SET_TAG: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, i32) -> i32 = set_tag;
static QUERY_TAG: extern "C" fn(&Gpi<'_>, &SegmentStore<'_>, Option<&mut i32>) -> i32 = query_tag;

extern "C" fn set_aperture_size(ps: &mut Gpi<'_>, option: i32, size: Option<&Point>) -> i32 {
    i32::from(ps.set_pick_aperture_size(option, size.filter(|_| option == 2).copied()).is_ok())
}

extern "C" fn set_aperture_position(ps: &mut Gpi<'_>, center: Option<&Point>) -> i32 {
    let Some(&center) = center else { return 0 };
    i32::from(ps.set_pick_aperture_position(center).is_ok())
}

extern "C" fn query_aperture(ps: &Gpi<'_>, out: Option<&mut Point>, size: bool) -> i32 {
    let Some(out) = out else { return 0 };
    *out = if size { ps.pick_aperture_size() } else { ps.pick_aperture_position() };
    1
}

extern "C" fn set_tag(ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>, tag: i32) -> i32 {
    i32::from(segments.set_tag(ps, tag).is_ok())
}

extern "C" fn query_tag(ps: &Gpi<'_>, segments: &SegmentStore<'_>, out: Option<&mut i32>) -> i32 {
    let (Some(out), Ok(tag)) = (out, segments.query_tag(ps)) else { return 0 };
    *out = tag;
    1
}

unsafe extern "C" fn correlate(
    ps: &mut Gpi<'_>, segments: &SegmentStore<'_>, first: u32, last: u32, selection: i32,
    center: Option<&Point>, max_hits: i32, max_depth: i32, output: *mut [i32; 2],
) -> i32 {
    let Some(&center) = center else { return -1 };
    if max_hits <= 0 || max_depth <= 0 || output.is_null() || !output.is_aligned() {
        return -1;
    }
    let max_hits = max_hits as usize;
    let max_depth = max_depth as usize;
    let Some(len) = max_hits.checked_mul(max_depth) else { return -1 };
    if len > isize::MAX as usize / core::mem::size_of::<[i32; 2]>() {
        return -1;
    }
    let output = unsafe { core::slice::from_raw_parts_mut(output, len) };
    let result = match (first, last) {
        (0, 0) => segments.correlate_chain(selection, center, max_hits, max_depth, output, ps),
        (id, 0) => segments.correlate_segment(id, selection, center, max_hits, max_depth, output, ps),
        _ => segments.correlate_from(first, last, selection, center, max_hits, max_depth, output, ps),
    };
    result.ok().and_then(|count| i32::try_from(count).ok()).unwrap_or(-1)
}

unsafe extern "C" fn query_stack_format0(
    ps: &Gpi<'_>, index: i32, capacity: u16, output: *mut u8, depth: Option<&mut u32>,
) -> i32 {
    let Some(depth) = depth else { return 0 };
    let output = if capacity == 0 {
        &mut []
    } else {
        if output.is_null() { return 0; }
        unsafe { core::slice::from_raw_parts_mut(output, usize::from(capacity)) }
    };
    let Ok((full_depth, truncated)) = ps.query_stack_format0(index, output) else {
        *depth &= 0xffff;
        return 0;
    };
    *depth = full_depth as u32;
    1 + i32::from(truncated)
}

unsafe extern "C" fn set_segment_matrix(
    segments: &mut SegmentStore<'_>, id: u32, count: i32, matrix: *const i32, mode: i32,
) -> i32 {
    let Some((elements, mode)) = (unsafe { matrix_input(matrix, count, mode as u32) }) else { return 0; };
    i32::from(segments.set_segment_transform(id, elements, mode).is_ok())
}

unsafe extern "C" fn query_segment_matrix(
    segments: &SegmentStore<'_>, id: u32, count: i32, out: *mut i32,
) -> i32 {
    if !(0..=9).contains(&count) || (count != 0 && (out.is_null() || !out.is_aligned())) { return 0; }
    let Ok(matrix) = segments.segment_transform(id) else { return 0; };
    if count != 0 {
        unsafe { core::ptr::copy_nonoverlapping(matrix.0.as_ptr(), out, count as usize) };
    }
    1
}

unsafe extern "C" fn call_segment_matrix(
    ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>, id: u32, count: i32, matrix: *const i32, mode: i32,
) -> i32 {
    let Some((elements, mode)) = (unsafe { matrix_input(matrix, count, mode as u32) }) else { return 0; };
    segments.record_segment_call_status(id, elements, mode, ps).unwrap_or(0)
}

unsafe extern "C" fn segment_model_matrix(
    ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>, count: i32, matrix: *const i32, mode: i32,
) -> i32 {
    let Some((elements, mode)) = (unsafe { matrix_input(matrix, count, mode as u32) }) else { return 0; };
    i32::from(segments.set_model_transform(ps, elements, mode).is_ok())
}

extern "C" fn pop_attributes(ps: &mut Gpi<'_>, count: i32, segments: Option<&mut SegmentStore<'_>>) -> i32 {
    let result = if let Some(segments) = segments {
        segments.pop_attributes(ps, count)
    } else {
        usize::try_from(count).map_err(|_| dcpu32_gpi::GpiError::INVALID_PARAMETER)
            .and_then(|count| ps.pop_attributes(count))
    };
    i32::from(result.is_ok())
}

unsafe fn matrix_input<'a>(
    elements: *const i32, count: i32, mode: u32,
) -> Option<(&'a [i32], dcpu32_gpi::transform::MatrixMode)> {
    use dcpu32_gpi::transform::MatrixMode;
    if !(0..=9).contains(&count) { return None; }
    let mode = match mode {
        0 => MatrixMode::Replace,
        1 => MatrixMode::Add,
        2 => MatrixMode::Preempt,
        _ => return None,
    };
    let elements = if count == 0 {
        &[]
    } else {
        if elements.is_null() || !elements.is_aligned() { return None; }
        unsafe { core::slice::from_raw_parts(elements, count as usize) }
    };
    Some((elements, mode))
}

unsafe extern "C" fn set_matrix(
    ps: &mut dcpu32_gpi::Gpi<'_>, elements: *const i32, count: i32, mode: u32,
    space: dcpu32_gpi::transform::Space,
) -> i32 {
    use dcpu32_gpi::transform::Space;
    let Some((elements, mode)) = (unsafe { matrix_input(elements, count, mode) }) else { return 0; };
    let result = match space {
        Space::World => ps.set_model_transform(elements, mode),
        Space::Model => ps.set_segment_viewing_transform(elements, mode),
        Space::DefaultPage => ps.set_default_view(elements, mode),
        _ => return 0,
    };
    i32::from(result.is_ok())
}

static SET_RECT: extern "C" fn(&mut dcpu32_gpi::Gpi<'_>, Option<&dcpu32_gpi::Rect>, u32) -> i32 = set_rect;

extern "C" fn set_rect(
    ps: &mut dcpu32_gpi::Gpi<'_>, rect: Option<&dcpu32_gpi::Rect>, selector: u32,
) -> i32 {
    use dcpu32_gpi::pmgre;
    let result = match (selector, rect.copied()) {
        (pmgre::SET_PAGE_VIEWPORT, Some(viewport)) => ps.set_page_viewport(viewport),
        (pmgre::SET_GRAPHICS_FIELD, Some(field)) => ps.set_graphics_field(field),
        (pmgre::SET_VIEWING_LIMITS, limits) => {
            ps.set_viewing_limits(limits.filter(|rect| *rect != pmgre::UNBOUNDED_VIEWING_LIMITS))
        }
        _ => return 0,
    };
    i32::from(result.is_ok())
}

static SET_ATTRS: extern "C" fn(&mut Gpi<'_>, u32, u32, u32, &AttributeInput<'_>) -> i32 = set_attrs;

extern "C" fn set_attrs(ps: &mut Gpi<'_>, primitive: u32, defaults: u32, mask: u32, bundle: &AttributeInput<'_>) -> i32 {
    pmgre::gre_entry7(ps, primitive, defaults, mask, bundle.bytes, 0, pmgre::SET_ATTRS).unwrap_or(0)
}

static QUERY_ATTRS: extern "C" fn(&Gpi<'_>, u32, u32, &mut AttributeOutput<'_>) -> i32 = query_attrs;

extern "C" fn query_attrs(ps: &Gpi<'_>, primitive: u32, mask: u32, bundle: &mut AttributeOutput<'_>) -> i32 {
    pmgre::gre_entry6_query(ps, primitive, mask, bundle.bytes, 0, pmgre::QUERY_ATTRS)
        .map(|defaults| defaults as i32).unwrap_or(-1)
}

impl<'a> NativeModule<'a> {
    pub fn open_pmgre(libpath: &[u8]) -> Result<Self, u32> {
        let mut module = Self::map(b"PMGRE", libpath, None, true)?;
        module.initialize_pmgre().then_some(module).ok_or(EINVAL)
    }

    pub fn initialize_pmgre(&mut self) -> bool {
        if self.name != b"PMGRE" {
            return false;
        }
        let Some(run) = self.entry_by_ordinal(4) else { return false; };
        let initialize: unsafe extern "C" fn(*mut ()) -> i32 = unsafe { core::mem::transmute(run) };
        unsafe { initialize(core::ptr::from_mut(&mut self.gre_registration).cast()) == 1 }
    }

    /// # Safety
    /// The caller must end all uses of PMGRE segment addresses in this process
    /// before flushing them.
    pub unsafe fn flush_pmgre_segments(&mut self, flags: u16) -> u32 {
        if self.name != b"PMGRE" {
            return ERROR_INVALID_PARAMETER;
        }
        let Some(run) = self.entry_by_ordinal(103) else { return ERROR_INVALID_PARAMETER; };
        let flush: unsafe extern "C" fn(*mut (), u16) -> u32 = unsafe { core::mem::transmute(run) };
        unsafe { flush(core::ptr::from_mut(&mut self.gre_registration).cast(), flags) }
    }

    pub fn open(name: &'a [u8], libpath: &[u8]) -> Result<Self, u32> {
        Self::load(name, libpath, None)
    }

    pub fn load(name: &'a [u8], libpath: &[u8], dependency: Option<&'a Self>) -> Result<Self, u32> {
        Self::map(name, libpath, dependency, false)
    }

    fn map(name: &'a [u8], libpath: &[u8], dependency: Option<&'a Self>, bind_raster: bool) -> Result<Self, u32> {
        let fd = crate::gpi_path::open_os2_module(name, libpath, |path| dcpu32_user::open(path, O_RDONLY))?;
        let mapping = (|| {
            let length = usize::try_from(dcpu32_user::fstat(fd)?.st_size).map_err(|_| EINVAL)?;
            if length < 52 || length > isize::MAX as usize {
                return Err(EINVAL);
            }
            let address = unsafe {
                vm::mmap(core::ptr::null_mut(), length, vm::PROT_READ | vm::PROT_EXEC,
                         vm::MAP_PRIVATE, fd, 0)
            }?;
            Ok(Mapping { address, length })
        })();
        let _ = dcpu32_user::close(fd);
        let mut mapping = mapping?;
        let file = mapping.bytes();
        let sections = section_table(file).ok_or(EINVAL)?;
        if sections.clone().any(|s| matches!(word(s, 4), Some(4 | 9))) {
            let length = mapping.length;
            let address = unsafe { vm::mmap(core::ptr::null_mut(), length, vm::PROT_READ | vm::PROT_WRITE,
                vm::MAP_PRIVATE | vm::MAP_ANONYMOUS, -1, 0) }?;
            let linked = Mapping { address, length };
            let output = unsafe { core::slice::from_raw_parts_mut(address, length) };
            output.copy_from_slice(file);
            relocate(file, output, dependency, bind_raster, name).ok_or(EINVAL)?;
            unsafe { vm::mprotect(address, length, vm::PROT_READ | vm::PROT_EXEC) }?;
            mapping = linked;
        }
        Ok(Self { mapping, gre_registration: None, name, _dependency: dependency })
    }

    /// The caller checks the native function signature and keeps the module mapped during use.
    pub fn entry(&self, name: &[u8]) -> Option<*const u8> {
        self.resolve(Export::Name(name))
    }

    pub fn entry_by_ordinal(&self, ordinal: u16) -> Option<*const u8> {
        self.resolve(Export::Ordinal(ordinal))
    }

    pub fn data_export(&self, name: &[u8]) -> Option<&[u8]> {
        exported_symbol(self.mapping.bytes(), Export::Name(name), ExportKind::ReadOnlyData)
    }

    pub fn data_export_by_ordinal(&self, ordinal: u16) -> Option<&[u8]> {
        exported_symbol(self.mapping.bytes(), Export::Ordinal(ordinal), ExportKind::ReadOnlyData)
    }

    fn resolve(&self, export: Export<'_>) -> Option<*const u8> {
        let code = exported_symbol(self.mapping.bytes(), export, ExportKind::Code)?;
        Some(code.as_ptr())
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        let _ = self.unmap();
    }
}

fn half(data: &[u8], offset: usize) -> Option<usize> {
    Some(u16::from_le_bytes(data.get(offset..)?.get(..2)?.try_into().ok()?) as usize)
}

fn word(data: &[u8], offset: usize) -> Option<usize> {
    Some(u32::from_le_bytes(data.get(offset..)?.get(..4)?.try_into().ok()?) as usize)
}

fn contents<'a>(file: &'a [u8], section: &[u8]) -> Option<&'a [u8]> {
    file.get(word(section, 16)?..)?.get(..word(section, 20)?)
}

enum Export<'a> {
    Name(&'a [u8]),
    Ordinal(u16),
}

fn string_at(table: &[u8], offset: usize) -> Option<&[u8]> {
    let tail = table.get(offset..)?;
    tail.get(..tail.iter().position(|&b| b == 0)?)
}

fn section_table(file: &[u8]) -> Option<core::slice::ChunksExact<'_, u8>> {
    if !file.starts_with(b"\x7fELF\x01\x01\x01") || half(file, 16)? != 1
        || half(file, 18)? != 0 || word(file, 20)? != 1 || word(file, 36)? != 0x4443_0101
        || half(file, 46)? != 40
    {
        return None;
    }
    let table = file.get(word(file, 32)?..)?.get(..half(file, 48)? * 40)?;
    Some(table.chunks_exact(40))
}

// DCPU-32 RELA type 2 encodes a signed 26-bit PC-relative word displacement.
fn relocate(file: &[u8], output: &mut [u8], dependency: Option<&NativeModule<'_>>, bind_raster: bool, module: &[u8]) -> Option<()> {
    let sections = section_table(file)?;
    for rel in sections.clone() {
        match word(rel, 4)? {
            4 => (),
            9 => return None,
            _ => continue,
        }
        let target = sections.clone().nth(word(rel, 28)?)?;
        let symbols = sections.clone().nth(word(rel, 24)?)?;
        if word(target, 4)? != 1 || word(target, 8)? != 6 || word(rel, 36)? != 12
            || word(symbols, 4)? != 2 || word(symbols, 36)? != 16 {
            return None;
        }
        let strings = sections.clone().nth(word(symbols, 24)?)?;
        if word(strings, 4)? != 3 { return None; }
        let records = contents(file, rel)?.chunks_exact(12);
        if !records.remainder().is_empty() { return None; }
        for r in records {
            let info = word(r, 4)?;
            let addend = word(r, 8)?;
            let symbol = contents(file, symbols)?.chunks_exact(16).nth(info >> 8)?;
            let offset = word(r, 0)?;
            let old = word(contents(file, target)?, offset)? as u32;
            let at = word(target, 16)?.checked_add(offset)?;
            let base = output.as_ptr() as usize;
            let field = output.get_mut(at..)?.get_mut(..4)?;
            let place = field.as_ptr() as usize;
            if place % 4 != 0 { return None; }
            let instruction = match info & 255 {
                2 => {
                    if addend != 0 { return None; }
                    let section_index = half(symbol, 14)?;
                    let destination = if section_index == 0 {
                        let dependency = dependency?;
                        if symbol[12] >> 4 != 1 { return None; }
                        let import = string_at(contents(file, strings)?, word(symbol, 0)?)?;
                        let suffix = import.strip_prefix(dependency.name)?.strip_prefix(b".")?;
                        let ordinal = core::str::from_utf8(suffix).ok()?.parse::<u16>().ok()?;
                        dependency.entry_by_ordinal(ordinal)? as usize
                    } else {
                        let section = sections.clone().nth(section_index as usize)?;
                        if symbol[12] & 15 != 2 || word(section, 4)? != 1 || word(section, 8)? != 6 {
                            return None;
                        }
                        let offset = word(symbol, 4)?;
                        let size = word(symbol, 8)?;
                        if size < 4 { return None; }
                        contents(file, section)?.get(offset..offset.checked_add(size)?)?;
                        base.checked_add(word(section, 16)?)?.checked_add(offset)?
                    };
                    let delta = destination as i64 - (place as i64 + 4);
                    if delta % 4 != 0 || !(-(1 << 27)..(1 << 27)).contains(&delta) { return None; }
                    (old & !0x03ff_ffff) | ((delta / 4) as u32 & 0x03ff_ffff)
                }
                kind @ (4 | 5) => {
                    let section_index = half(symbol, 14)?;
                    let address = if section_index == 0 {
                        let name = string_at(contents(file, strings)?, word(symbol, 0)?)?;
                        if symbol[12] >> 4 != 1 {
                            return None;
                        }
                        match name {
                            b"DCPU32_PMWIN_QUEUE" if module == b"PMWIN" => {
                                let slot_size = core::mem::size_of::<usize>();
                                let table_size = core::mem::size_of::<dcpu32_win_user::pmwin::QueueApi>();
                                if addend % slot_size != 0 || addend >= table_size {
                                    return None;
                                }
                                (core::ptr::addr_of!(crate::pmwin_abi::QUEUE_API) as usize).checked_add(addend)?
                            }
                            _ if addend != 0 => return None,
                            b"DCPU32_GPI_CLIP_PATH" if bind_raster => core::ptr::addr_of!(SET_CLIP_PATH) as usize,
                            b"DCPU32_GPI_SET_ATTRS" if bind_raster => core::ptr::addr_of!(SET_ATTRS) as usize,
                            b"DCPU32_GPI_QUERY_ATTRS" if bind_raster => core::ptr::addr_of!(QUERY_ATTRS) as usize,
                            b"DCPU32_GPI_REGION" if bind_raster => core::ptr::addr_of!(REGION_OPERATION) as usize,
                            b"DCPU32_GPI_CLIP_EDIT" if bind_raster => core::ptr::addr_of!(CLIP_EDIT) as usize,
                            b"DCPU32_GPI_CLIP_SELECT" if bind_raster => core::ptr::addr_of!(CLIP_SELECT) as usize,
                            b"DCPU32_GPI_SET_MATRIX" if bind_raster || (module == b"PMGPI" && dependency.is_some()) => {
                                core::ptr::addr_of!(SET_MATRIX) as usize
                            }
                            b"DCPU32_GPI_SET_SEGMENT_MATRIX" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(SET_SEGMENT_MATRIX) as usize
                            }
                            b"DCPU32_GPI_QUERY_SEGMENT_MATRIX" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(QUERY_SEGMENT_MATRIX) as usize
                            }
                            b"DCPU32_GPI_CALL_SEGMENT_MATRIX" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(CALL_SEGMENT_MATRIX) as usize
                            }
                            b"DCPU32_GPI_SEGMENT_MODEL_MATRIX" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(SEGMENT_MODEL_MATRIX) as usize
                            }
                            b"DCPU32_GPI_POP_ATTRIBUTES" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(POP_ATTRIBUTES) as usize
                            }
                            b"DCPU32_GPI_CORRELATE" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(CORRELATE) as usize
                            }
                            b"DCPU32_GPI_QUERY_STACK_FORMAT0" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(QUERY_STACK_FORMAT0) as usize
                            }
                            b"DCPU32_GPI_SET_APERTURE_SIZE" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(SET_APERTURE_SIZE) as usize,
                            b"DCPU32_GPI_SET_APERTURE_POSITION" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(SET_APERTURE_POSITION) as usize,
                            b"DCPU32_GPI_QUERY_APERTURE" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(QUERY_APERTURE) as usize,
                            b"DCPU32_GPI_SET_TAG" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(SET_TAG) as usize,
                            b"DCPU32_GPI_SEGMENT_POINT" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(SEGMENT_POINT) as usize,
                            b"DCPU32_GPI_SET_POSITION" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(SET_POSITION) as usize,
                            b"DCPU32_GPI_SEGMENT_POINT_ORDERS" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(SEGMENT_POINT_ORDERS) as usize,
                            b"DCPU32_GPI_SEGMENT_TEXT" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(SEGMENT_TEXT) as usize,
                            b"DCPU32_GPI_SEGMENT_FILLET_SHARP" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(SEGMENT_FILLET_SHARP) as usize,
                            b"DCPU32_GPI_SEGMENT_PARTIAL_ARC" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(SEGMENT_PARTIAL_ARC) as usize,
                            b"DCPU32_GPI_SEGMENT_BOX" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(SEGMENT_BOX) as usize,
                            b"DCPU32_GPI_SEGMENT_WCBITBLT" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(SEGMENT_WCBITBLT) as usize,
                            b"DCPU32_GPI_SEGMENT_PAINT" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(SEGMENT_PAINT) as usize,
                            b"DCPU32_GPI_SEGMENT_STYLE" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(SEGMENT_STYLE) as usize,
                            b"DCPU32_GPI_LINE_ATTR" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(LINE_ATTR) as usize,
                            b"DCPU32_GPI_SEGMENT_FULL_ARC" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(SEGMENT_FULL_ARC) as usize,
                            b"DCPU32_GPI_SEGMENT_ARC_PARAMS" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(SEGMENT_ARC_PARAMS) as usize,
                            b"DCPU32_GPI_SEGMENT_POINT_ARC" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(SEGMENT_POINT_ARC) as usize,
                            b"DCPU32_GPI_QUERY_TAG" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(QUERY_TAG) as usize,
                            b"DCPU32_GPI_COMMENT" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(COMMENT) as usize,
                            b"DCPU32_GPI_SEGMENT_CHARACTERISTICS" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(SEGMENT_CHARACTERISTICS) as usize
                            }
                            b"DCPU32_GPI_LOAD_METAFILE" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(LOAD_METAFILE) as usize,
                            b"DCPU32_GPI_SAVE_METAFILE" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(SAVE_METAFILE) as usize,
                            b"DCPU32_GPI_OPEN_METAFILE" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(OPEN_METAFILE) as usize,
                            b"DCPU32_GPI_CLOSE_METAFILE" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(CLOSE_METAFILE) as usize,
                            b"DCPU32_GPI_SET_METAFILE_RECORDING" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(SET_METAFILE_RECORDING) as usize,
                            b"DCPU32_GPI_PLAY_METAFILE" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(PLAY_METAFILE) as usize,
                            b"DCPU32_GPI_COPY_METAFILE" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(COPY_METAFILE) as usize,
                            b"DCPU32_GPI_QUERY_METAFILE_BITS" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(QUERY_METAFILE_BITS) as usize,
                            b"DCPU32_GPI_GET_METAFILE_DESCRIPTION" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(GET_METAFILE_DESCRIPTION) as usize,
                            b"DCPU32_GPI_GET_METAFILE_CODE_PAGE" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(GET_METAFILE_CODE_PAGE) as usize,
                            b"DCPU32_GPI_GET_METAFILE_GDD" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(GET_METAFILE_GDD) as usize,
                            b"DCPU32_GPI_CONVERT_GOCA_POLY" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(CONVERT_GOCA_POLY) as usize,
                            b"DCPU32_GPI_METAFILE_READ_REQUEST" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(METAFILE_READ_REQUEST) as usize,
                            b"DCPU32_GPI_START_REQUEST" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(START_REQUEST) as usize,
                            b"DCPU32_GPI_VECTOR_SYMBOL" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(VECTOR_SYMBOL) as usize,
                            b"DCPU32_GPI_GET_METAFILE_LCT" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(GET_METAFILE_LCT) as usize,
                            b"DCPU32_GPI_GET_FIRST_GRAPHICS_DATA" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(GET_FIRST_GRAPHICS_DATA) as usize,
                            b"DCPU32_GPI_GET_NEXT_GRAPHICS_DATA" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(GET_NEXT_GRAPHICS_DATA) as usize,
                            b"DCPU32_GPI_GET_FIRST_METAFILE_FONT" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(GET_FIRST_METAFILE_FONT) as usize,
                            b"DCPU32_GPI_GET_NEXT_METAFILE_FONT" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(GET_NEXT_METAFILE_FONT) as usize,
                            b"DCPU32_GPI_SET_METAFILE_BITS" if module == b"PMGPI" && dependency.is_some() => core::ptr::addr_of!(SET_METAFILE_BITS) as usize,
                            b"DCPU32_GPI_SET_RECT" if bind_raster => core::ptr::addr_of!(SET_RECT) as usize,
                            b"DCPU32_GPI_CONVERT" if bind_raster => core::ptr::addr_of!(CONVERT_POINTS) as usize,
                            b"DCPU32_GPI_CAPS" if bind_raster => core::ptr::addr_of!(QUERY_CAPS) as usize,
                            b"DCPU32_GPI_BITMAP_FORMATS" if bind_raster => core::ptr::addr_of!(QUERY_BITMAP_FORMATS) as usize,
                            b"DCPU32_GPI_SET_BITMAP" if bind_raster => core::ptr::addr_of!(SET_BITMAP) as usize,
                            b"DCPU32_GPI_CREATE_BITMAP" if bind_raster => core::ptr::addr_of!(CREATE_BITMAP) as usize,
                            b"DCPU32_GPI_BITMAP_SCANS" if bind_raster => core::ptr::addr_of!(BITMAP_SCANS) as usize,
                            b"DCPU32_GPI_DEVICE_NAMES" if bind_raster => core::ptr::addr_of!(DEVICE_NAMES) as usize,
                            b"DCPU32_GPI_DEVICE_MODES" if bind_raster => core::ptr::addr_of!(DEVICE_MODES) as usize,
                            b"DCPU32_GPI_QUERY_DC_LIFECYCLE" if bind_raster => core::ptr::addr_of!(QUERY_DC_LIFECYCLE) as usize,
                            b"DCPU32_GPI_SET_DC_LIFECYCLE" if bind_raster => core::ptr::addr_of!(SET_DC_LIFECYCLE) as usize,
                            b"DCPU32_GPI_DC_ESCAPE" if bind_raster => core::ptr::addr_of!(DC_ESCAPE) as usize,
                            b"DCPU32_GPI_DRIVER_INFO" if bind_raster => core::ptr::addr_of!(DRIVER_INFO) as usize,
                            b"DCPU32_GRE_INITIALIZE" if bind_raster => core::ptr::addr_of!(GRE_INITIALIZE) as usize,
                            b"DCPU32_GPI_GIVE_SEGMENTS" if bind_raster => core::ptr::addr_of!(GIVE_SEGMENTS) as usize,
                            b"DCPU32_GPI_FLUSH_SEGMENTS" if bind_raster => core::ptr::addr_of!(FLUSH_SEGMENTS) as usize,
                            b"DCPU32_GPI_SEGMENT_MEMORY" if bind_raster => core::ptr::addr_of!(SEGMENT_MEMORY) as usize,
                            b"DCPU32_GPI_BIT_BLT" if bind_raster => core::ptr::addr_of!(BIT_BLT) as usize,
                            b"DCPU32_GPI_IMAGE" if bind_raster => core::ptr::addr_of!(DRAW_IMAGE) as usize,
                            b"DCPU32_GPI_TEXT" if bind_raster => core::ptr::addr_of!(DRAW_TEXT) as usize,
                            b"DCPU32_GPI_TEXT_BOX" if bind_raster => core::ptr::addr_of!(QUERY_TEXT_BOX) as usize,
                            b"DCPU32_GPI_FONT_QUERY" if bind_raster => core::ptr::addr_of!(FONT_QUERY) as usize,
                            b"DCPU32_GPI_PUBLIC_FONTS" if bind_raster => core::ptr::addr_of!(PUBLIC_FONTS) as usize,
                            b"DCPU32_GPI_LOAD_FONTS" if bind_raster => core::ptr::addr_of!(LOAD_FONTS) as usize,
                            b"DCPU32_GPI_UNLOAD_FONTS" if bind_raster => core::ptr::addr_of!(UNLOAD_FONTS) as usize,
                            b"DCPU32_GPI_FONT_DESCRIPTIONS" if bind_raster => core::ptr::addr_of!(FONT_DESCRIPTIONS) as usize,
                            b"DCPU32_GPI_CREATE_LOG_FONT" if bind_raster => core::ptr::addr_of!(CREATE_LOG_FONT) as usize,
                            b"DCPU32_GPI_CHAR_ATTR" if bind_raster => core::ptr::addr_of!(CHAR_ATTR) as usize,
                            b"DCPU32_GPI_QUERY_CHAR_BOX" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(QUERY_CHAR_BOX) as usize
                            }
                            b"DCPU32_GPI_SEGMENT_CHAR_POINT" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(SEGMENT_CHAR_POINT) as usize
                            }
                            b"DCPU32_GPI_SET_ID" if bind_raster => core::ptr::addr_of!(SET_ID) as usize,
                            b"DCPU32_GPI_SET_IDS" if bind_raster => core::ptr::addr_of!(SET_IDS) as usize,
                            b"DCPU32_GPI_FONT_LIST" if bind_raster => core::ptr::addr_of!(FONT_LIST) as usize,
                            b"DCPU32_GPI_TEXT_POSITIONS" if bind_raster => core::ptr::addr_of!(TEXT_POSITIONS) as usize,
                            b"DCPU32_GPI_AREA_ATTR" if bind_raster || (module == b"PMGPI" && dependency.is_some()) => {
                                core::ptr::addr_of!(AREA_ATTR) as usize
                            }
                            b"DCPU32_GPI_FULL_ARC" if bind_raster => core::ptr::addr_of!(FULL_ARC) as usize,
                            b"DCPU32_GPI_PARTIAL_ARC" if bind_raster => core::ptr::addr_of!(PARTIAL_ARC) as usize,
                            b"DCPU32_GPI_SIMPLE_DRAW" if bind_raster => core::ptr::addr_of!(SIMPLE_DRAW) as usize,
                            b"DCPU32_GPI_SET_CODE_PAGE" if bind_raster => core::ptr::addr_of!(SET_CODE_PAGE) as usize,
                            b"DCPU32_GPI_DRAW_CONTROL" if bind_raster => core::ptr::addr_of!(DRAW_CONTROL) as usize,
                            b"DCPU32_GPI_PS_STACK" if bind_raster => core::ptr::addr_of!(PS_STACK) as usize,
                            b"DCPU32_GPI_PATH" if bind_raster => core::ptr::addr_of!(PATH_OPERATION) as usize,
                            b"DCPU32_GPI_BOX" if bind_raster => core::ptr::addr_of!(DRAW_BOX) as usize,
                            b"DCPU32_GPI_COLOR" if bind_raster => core::ptr::addr_of!(COLOR_OPERATION) as usize,
                            b"DCPU32_GPI_VISIBILITY" if bind_raster => core::ptr::addr_of!(VISIBILITY) as usize,
                            b"DCPU32_GPI_POINT_ARC" if bind_raster => core::ptr::addr_of!(POINT_ARC) as usize,
                            b"DCPU32_GPI_ARC_PARAMS" if bind_raster => core::ptr::addr_of!(ARC_PARAMS) as usize,
                            b"DCPU32_GPI_FILLET_SHARP" if bind_raster => core::ptr::addr_of!(FILLET_SHARP) as usize,
                            b"DCPU32_GPI_MARKER_SET" if bind_raster => core::ptr::addr_of!(MARKER_SET) as usize,
                            b"DCPU32_GPI_MARKER_SYMBOL" if bind_raster => core::ptr::addr_of!(MARKER_SYMBOL) as usize,
                            b"DCPU32_GPI_MARKER_BOX" if bind_raster || (module == b"PMGPI" && dependency.is_some()) => {
                                core::ptr::addr_of!(MARKER_BOX) as usize
                            }
                            b"DCPU32_GPI_SET_BITMAP_ID" if bind_raster => core::ptr::addr_of!(SET_BITMAP_ID) as usize,
                            b"DCPU32_GPI_QUERY_BITMAP_HANDLE" if bind_raster => core::ptr::addr_of!(QUERY_BITMAP_HANDLE) as usize,
                            b"DCPU32_GPI_QUERY_COLOR" if bind_raster => core::ptr::addr_of!(QUERY_COLOR) as usize,
                            b"DCPU32_GPI_QUERY_COLOR_TABLE" if bind_raster => core::ptr::addr_of!(QUERY_COLOR_TABLE) as usize,
                            b"DCPU32_GPI_CREATE_COLOR_TABLE" if bind_raster => core::ptr::addr_of!(CREATE_COLOR_TABLE) as usize,
                            b"DCPU32_GPI_POINTS" if bind_raster => core::ptr::addr_of!(DRAW_POINTS) as usize,
                            b"DCPU32_GPI_PEL" if bind_raster => core::ptr::addr_of!(PEL_OPERATION) as usize,
                            b"DCPU32_GPI_PAGE" if bind_raster => core::ptr::addr_of!(SET_PAGE) as usize,
                            b"DCPU32_GPI_RESET_PS" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(RESET_PS) as usize
                            }
                            b"DCPU32_GPI_OPEN_DC" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(OPEN_DC) as usize
                            }
                            b"DCPU32_GPI_CLOSE_DC" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(CLOSE_DC) as usize
                            }
                            b"DCPU32_GPI_CREATE_PS" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(CREATE_PS) as usize
                            }
                            b"DCPU32_GPI_DESTROY_PS" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(DESTROY_PS) as usize
                            }
                            b"DCPU32_GPI_ASSOCIATE_PS" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(ASSOCIATE_PS) as usize
                            }
                            b"DCPU32_GPI_DC_CAPS" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(DC_CAPS) as usize
                            }
                            b"DCPU32_GPI_SEGMENT_CHANGE" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(SEGMENT_CHANGE) as usize
                            }
                            b"DCPU32_GPI_SET_SEGMENT_ATTR" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(SET_SEGMENT_ATTR) as usize
                            }
                            b"DCPU32_GPI_QUERY_SEGMENT_ATTR" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(QUERY_SEGMENT_ATTR) as usize
                            }
                            b"DCPU32_GPI_SET_SEGMENT_PRIORITY" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(SET_SEGMENT_PRIORITY) as usize
                            }
                            b"DCPU32_GPI_QUERY_SEGMENT_PRIORITY" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(QUERY_SEGMENT_PRIORITY) as usize
                            }
                            b"DCPU32_GPI_SEGMENT_DRAW" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(SEGMENT_DRAW) as usize
                            }
                            b"DCPU32_GPI_SET_STOP_DRAW" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(SET_STOP_DRAW) as usize
                            }
                            b"DCPU32_GPI_QUERY_STOP_DRAW" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(QUERY_STOP_DRAW) as usize
                            }
                            b"DCPU32_GPI_SEGMENT_NAMES" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(SEGMENT_NAMES) as usize
                            }
                            b"DCPU32_GPI_SEGMENT_LENGTH" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(SEGMENT_LENGTH) as usize
                            }
                            b"DCPU32_GPI_SET_SEGMENT_OFFSET" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(SET_SEGMENT_OFFSET) as usize
                            }
                            b"DCPU32_GPI_QUERY_SEGMENT_OFFSET" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(QUERY_SEGMENT_OFFSET) as usize
                            }
                            b"DCPU32_GPI_EDIT_SEGMENT_BYTES" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(EDIT_SEGMENT_BYTES) as usize
                            }
                            b"DCPU32_GPI_MOVE_SEGMENT_BYTES" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(MOVE_SEGMENT_BYTES) as usize
                            }
                            b"DCPU32_GPI_GET_DATA" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(GET_DATA) as usize
                            }
                            b"DCPU32_GPI_PUT_DATA" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(PUT_DATA) as usize
                            }
                            b"DCPU32_GPI_EDIT_ELEMENT" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(EDIT_ELEMENT) as usize
                            }
                            b"DCPU32_GPI_QUERY_ELEMENT_POINTER" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(QUERY_ELEMENT_POINTER) as usize
                            }
                            b"DCPU32_GPI_QUERY_ELEMENT_TYPE" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(QUERY_ELEMENT_TYPE) as usize
                            }
                            b"DCPU32_GPI_QUERY_ELEMENT" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(QUERY_ELEMENT) as usize
                            }
                            b"DCPU32_GPI_ELEMENT" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(RECORD_ELEMENT) as usize
                            }
                            b"DCPU32_GPI_BEGIN_ELEMENT" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(BEGIN_ELEMENT) as usize
                            }
                            b"DCPU32_GPI_END_ELEMENT" if module == b"PMGPI" && dependency.is_some() => {
                                core::ptr::addr_of!(END_ELEMENT) as usize
                            }
                            _ => return None,
                        }
                    } else {
                        let section = sections.clone().nth(section_index)?;
                        if symbol[12] != 1 || word(section, 4)? != 1 || word(section, 8)? & 7 != 2 {
                            return None;
                        }
                        let value = word(symbol, 4)?;
                        let size = word(symbol, 8)?;
                        contents(file, section)?.get(value..)?.get(..size)?;
                        if addend >= size {
                            return None;
                        }
                        base.checked_add(word(section, 16)?)?.checked_add(value)?.checked_add(addend)?
                    } as u32;
                    if kind == 4 { (old & !0x003f_ffff) | (address >> 10) }
                    else { (old & !0x3ff) | (address & 0x3ff) }
                }
                _ => return None,
            };
            field.copy_from_slice(&instruction.to_le_bytes());
        }
    }
    Some(())
}

enum ExportKind {
    Code,
    ReadOnlyData,
}

fn exported_symbol<'a>(file: &'a [u8], export: Export<'_>, kind: ExportKind) -> Option<&'a [u8]> {
    let (symbol_type, section_flags, ordinal_prefix): (_, _, &[u8]) = match kind {
        ExportKind::Code => (0x12, 6, b".text.os2."), // STB_GLOBAL | STT_FUNC
        ExportKind::ReadOnlyData => (0x11, 2, b".rodata.os2."), // STB_GLOBAL | STT_OBJECT
    };
    let sections = section_table(file)?;
    let symbols = sections.clone().find(|s| word(s, 4) == Some(2))?;
    if word(symbols, 36)? != 16 {
        return None;
    }
    let strings = sections.clone().nth(word(symbols, 24)?)?;
    if word(strings, 4)? != 3 {
        return None;
    }
    let names = contents(file, strings)?;
    for sym in contents(file, symbols)?.chunks_exact(16) {
        if sym[12] != symbol_type {
            continue;
        }
        let Some(section) = sections.clone().nth(half(sym, 14)?) else { continue };
        let matches = match export {
            Export::Name(name) => string_at(names, word(sym, 0)?)? == name,
            Export::Ordinal(n) => {
                let strings = sections.clone().nth(half(file, 50)?)?;
                let name = string_at(contents(file, strings)?, word(section, 0)?)?;
                let ordinal = name.strip_prefix(ordinal_prefix)
                    .and_then(|digits| core::str::from_utf8(digits).ok()?.parse::<u16>().ok());
                n != 0 && ordinal == Some(n)
            }
        };
        if !matches {
            continue;
        }
        if word(section, 4)? != 1 || word(section, 8)? != section_flags {
            return None;
        }
        let data = contents(file, section)?.get(word(sym, 4)?..)?.get(..word(sym, 8)?)?;
        if data.is_empty()
            || matches!(kind, ExportKind::Code) && (data.as_ptr() as usize % 4 != 0 || data.len() % 4 != 0)
        {
            return None;
        }
        return Some(data);
    }
    None
}
