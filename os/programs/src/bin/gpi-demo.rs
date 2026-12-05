#![no_std]
#![no_main]

extern crate alloc;
use alloc::boxed::Box;

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

use dcpu32_gpi::{metafile::Recorder, BoxStyle, Gpi, Point, Rect, Rgb};
use dcpu32_programs::{
    gpi_files::{self, FileError},
    io::write_all,
    startup::Startup,
};
use dcpu32_user::ninep::{HGC_FRAME_BYTES, HGC_HEIGHT, HGC_WIDTH};

use dcpu32_gpi::segments::{DrawMode, Element, ElementStorage, GraphicsElement, PolylineStorage, SegmentAttr, SegmentStore};
use dcpu32_gpi::pmgre::{FontQuery, TextBox, TextPositions, TextRun};
static STROKE: GraphicsElement = GraphicsElement {
    kind: 42,
    description: b"stroke",
    orders: &[0x21, 8, 6, 0, 0, 0, 1, 0, 0, 0, 0xa1, 2, 2, 0],
    wide_coordinates: true,
};
static mut SEGMENTS: SegmentStore<'static> = SegmentStore::new();
const RETAINED_METAFILE_ORDER_BYTES: usize = 28;
static mut RETAINED_METAFILE_BYTES: [u8; RETAINED_METAFILE_ORDER_BYTES] =
    [0; RETAINED_METAFILE_ORDER_BYTES];
static mut RETAINED_METAFILE_CLIP_BYTES: [u8; 256] = [0; 256];
static mut POLYLINE_ORDERS: [u8; 260] = [0; 260];
static mut SPLINE_ORDERS: [u8; 26] = [0; 26];
static mut FILLET_ORDERS: [u8; 18] = [0; 18];
static mut SHARP_FILLET_ORDERS: [u8; 22] = [0; 22];
static mut PARTIAL_ARC_ORDERS: [u8; 44] = [0; 44];
static mut MARKER_ORDERS: [u8; 18] = [0; 18];
static mut TEXT_AT_ORDER: [u8; 10] = [0; 10];
static mut TEXT_ORDER: [u8; 3] = [0; 3];
static mut POSITIONED_AT_ORDER: [u8; 42] = [0; 42];
static mut POSITIONED_ORDER: [u8; 26] = [0; 26];
static mut ELEMENT_ORDERS: [Element<'static>; 2] = [Element::Label(0); 2];
static mut SEGMENT_EDIT_BYTES: [[u8; 32]; 6] = [[0; 32]; 6];
static mut SEGMENT_CHARACTERISTICS_BYTES: [u8; 5] = [0; 5];
static mut PIXELS: [u8; HGC_WIDTH * HGC_HEIGHT] = [0; HGC_WIDTH * HGC_HEIGHT];
static mut FONT_MODULE: [u8; 338000] = [0; 338000];
static mut FRAME: [u8; HGC_FRAME_BYTES] = [0; HGC_FRAME_BYTES];

dcpu32_programs::entry!(run);

#[inline(never)]
fn paint_demo_region(gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'_>) -> Option<()> {
    use dcpu32_gpi::{pmgre::{RegionRectQuery, RegionRects}, region::{RegionHandle, RegionRectControl}, Rect};
    let entry = |ordinal, name: &[u8]| {
        let address = gpi.entry_by_ordinal(ordinal)?;
        (Some(address) == gpi.entry(name)).then_some(address)
    };
    let create: extern "C" fn(&mut Gpi<'_>, &RegionRects<'_>, &mut Option<RegionHandle>) -> i32 =
        unsafe { core::mem::transmute(entry(218, b"GPICREATEREGION")?) };
    let set: extern "C" fn(&mut Gpi<'_>, &RegionHandle, &RegionRects<'_>) -> i32 =
        unsafe { core::mem::transmute(entry(219, b"GPISETREGION")?) };
    let destroy: extern "C" fn(&mut Gpi<'_>, &RegionHandle) -> i32 =
        unsafe { core::mem::transmute(entry(220, b"GPIDESTROYREGION")?) };
    let combine: extern "C" fn(&mut Gpi<'_>, &RegionHandle, Option<&RegionHandle>, Option<&RegionHandle>, i32) -> i32 =
        unsafe { core::mem::transmute(entry(221, b"GPICOMBINEREGION")?) };
    let equal: extern "C" fn(&mut Gpi<'_>, &RegionHandle, &RegionHandle) -> i32 =
        unsafe { core::mem::transmute(entry(222, b"GPIEQUALREGION")?) };
    let offset: extern "C" fn(&mut Gpi<'_>, &RegionHandle, &Point) -> i32 =
        unsafe { core::mem::transmute(entry(223, b"GPIOFFSETREGION")?) };
    let point: extern "C" fn(&mut Gpi<'_>, &RegionHandle, &Point) -> i32 =
        unsafe { core::mem::transmute(entry(224, b"GPIPTINREGION")?) };
    let rectangle: extern "C" fn(&mut Gpi<'_>, &RegionHandle, &Rect) -> i32 =
        unsafe { core::mem::transmute(entry(225, b"GPIRECTINREGION")?) };
    let bounds: extern "C" fn(&mut Gpi<'_>, &RegionHandle, &mut Rect) -> i32 =
        unsafe { core::mem::transmute(entry(226, b"GPIQUERYREGIONBOX")?) };
    let rects: extern "C" fn(&mut Gpi<'_>, &RegionHandle, &mut RegionRectQuery<'_>) -> i32 =
        unsafe { core::mem::transmute(entry(227, b"GPIQUERYREGIONRECTS")?) };
    let clip_box: extern "C" fn(&mut Gpi<'_>, &mut Rect) -> i32 =
        unsafe { core::mem::transmute(entry(230, b"GPIQUERYCLIPBOX")?) };
    let paint: extern "C" fn(&mut Gpi<'_>, &RegionHandle) -> i32 =
        unsafe { core::mem::transmute(entry(234, b"GPIPAINTREGION")?) };
    let point_visible: extern "C" fn(&Gpi<'_>, Option<&Point>) -> i32 =
        unsafe { core::mem::transmute(entry(132, b"GPIPTVISIBLE")?) };
    let rect_visible: extern "C" fn(&Gpi<'_>, Option<&Rect>) -> i32 =
        unsafe { core::mem::transmute(entry(133, b"GPIRECTVISIBLE")?) };

    // Both handles contain full region storage, which should not use the guest stack.
    let mut first = Box::write(Box::new_uninit(), None);
    let mut second = Box::write(Box::new_uninit(), None);
    let expected = Rect::new(211, 12, 214, 14);
    let empty = RegionRects { rects: &[] };
    if create(ps, &empty, &mut first) != 1
        || create(ps, &RegionRects { rects: &[expected] }, &mut second) != 1
        || create(ps, &empty, &mut second) != 0
    {
        return None;
    }
    let first = first.as_mut().as_mut()?;
    let second = second.as_mut().as_mut()?;
    let mut actual = expected;
    if bounds(ps, first, &mut actual) != 1 || !actual.is_empty()
        || equal(ps, first, second) != 1
        || set(ps, first, &RegionRects { rects: &[expected] }) != 1
        || bounds(ps, first, &mut actual) != 2 || actual != expected
        || equal(ps, first, second) != 2
        || point(ps, first, &Point::new(211, 12)) != 2
        || point(ps, first, &Point::new(214, 12)) != 1
        || rectangle(ps, first, &expected) != 3
        || rectangle(ps, first, &Rect::new(212, 12, 215, 14)) != 2
        || rectangle(ps, first, &Rect::new(214, 12, 215, 14)) != 1
        || paint(ps, first) != 1
    {
        return None;
    }
    let moved = Rect::new(216, 7, 219, 9);
    if offset(ps, second, &Point::new(5, -5)) != 1
        || offset(ps, second, &Point::new(i32::MAX, 0)) != 0
        || bounds(ps, second, &mut actual) != 2 || actual != moved
        || combine(ps, first, None, Some(second), 0) != 0
        || bounds(ps, first, &mut actual) != 2 || actual != expected
        || combine(ps, first, None, Some(second), 1) != 3
        || bounds(ps, first, &mut actual) != 3 || actual != Rect::new(211, 7, 219, 14)
    {
        return None;
    }
    let mut control = RegionRectControl { start: 2, count: 1, returned: 0, direction: 1 };
    let mut samples = [expected; 2];
    let mut query = RegionRectQuery { bounds: None, control: &mut control, rects: &mut samples };
    if rects(ps, first, &mut query) != 1 || control.returned != 1 || samples != [moved, expected]
        || bounds(ps, second, &mut actual) != 2 || actual != moved
        || destroy(ps, second) != 1
        || combine(ps, first, None, Some(second), 2) != 3
        || destroy(ps, first) != 1 || destroy(ps, first) != 0
        || bounds(ps, first, &mut actual) != 0 || actual != moved
    {
        return None;
    }
    let saved = ps.save().ok()?;
    ps.reset_clip(expected).ok()?;
    let kind = clip_box(ps, &mut actual);
    ps.set_model_transform(&[65536, 0, 0, 0, 65536, 0, 1],
        dcpu32_gpi::transform::MatrixMode::Replace).ok()?;
    if point_visible(ps, None) != 0
        || point_visible(ps, Some(&Point::new(210, 12))) != 2
        || point_visible(ps, Some(&Point::new(213, 12))) != 1
        || rect_visible(ps, None) != 0
        || rect_visible(ps, Some(&Rect::new(210, 12, 213, 14))) != 3
        || rect_visible(ps, Some(&Rect::new(211, 12, 214, 14))) != 2
        || rect_visible(ps, Some(&Rect::new(213, 12, 214, 14))) != 1
    {
        return None;
    }
    ps.restore(saved).ok()?;
    if kind != 2 || actual != expected { return None; }
    Some(())
}

#[inline(never)]
fn check_clip_region<'a>(
    gpi: &gpi_files::NativeModule<'_>,
    ps: &mut Gpi<'a>,
    segments: &mut SegmentStore<'_>,
    first: &'a dcpu32_gpi::region::RegionHandle,
    scratch: &'a dcpu32_gpi::region::RegionHandle,
) -> Option<()> {
    use dcpu32_gpi::{pmgre::ClipSelection, region::RegionHandle, Rect};
    let entry = |ordinal, name: &[u8]| {
        let address = gpi.entry_by_ordinal(ordinal)?;
        (Some(address) == gpi.entry(name)).then_some(address)
    };
    type ClipRect = for<'clip> extern "C" fn(&mut Gpi<'clip>, &Rect, Option<&'clip RegionHandle>) -> i32;
    let set: for<'clip> extern "C" fn(&mut Gpi<'clip>, &mut ClipSelection<'clip>) -> i32 =
        unsafe { core::mem::transmute(entry(228, b"GPISETCLIPREGION")?) };
    let query: extern "C" fn(&Gpi<'_>) -> i32 =
        unsafe { core::mem::transmute(entry(229, b"GPIQUERYCLIPREGION")?) };
    let query_box: extern "C" fn(&mut Gpi<'_>, &mut Rect) -> i32 =
        unsafe { core::mem::transmute(entry(230, b"GPIQUERYCLIPBOX")?) };
    let intersect: ClipRect =
        unsafe { core::mem::transmute(entry(231, b"GPIINTERSECTCLIPRECTANGLE")?) };
    let exclude: ClipRect =
        unsafe { core::mem::transmute(entry(232, b"GPIEXCLUDECLIPRECTANGLE")?) };
    let offset: for<'clip> extern "C" fn(&mut Gpi<'clip>, &Point, Option<&'clip RegionHandle>) -> i32 =
        unsafe { core::mem::transmute(entry(233, b"GPIOFFSETCLIPREGION")?) };
    let destroy: extern "C" fn(&mut Gpi<'_>, &RegionHandle) -> i32 =
        unsafe { core::mem::transmute(entry(220, b"GPIDESTROYREGION")?) };
    let save: extern "C" fn(&mut Gpi<'_>, &SegmentStore<'_>) -> i32 =
        unsafe { core::mem::transmute(entry(12, b"GPISAVEPS")?) };
    let restore: extern "C" fn(&mut Gpi<'_>, &SegmentStore<'_>, i32) -> i32 =
        unsafe { core::mem::transmute(entry(13, b"GPIRESTOREPS")?) };

    let bounds = Rect::new(211, 12, 218, 14);
    let mut selection = ClipSelection { handle: Some(first), previous: None };
    let mut actual = Rect::default();
    if query(ps) != 0 || set(ps, &mut selection) != 2 || selection.previous.is_some()
        || query(ps) != core::ptr::from_ref(first).addr() as i32
        || destroy(ps, first) != 0
        || exclude(ps, &Rect::new(214, 12, 216, 14), None) != 3
        || offset(ps, &Point::new(-1, 1), None) != 3
        || offset(ps, &Point::new(i32::MAX, 0), None) != 0
        || query_box(ps, &mut actual) != 3 || actual != Rect::new(210, 13, 217, 15)
        || ps.point_visible(Point::new(213, 13)).ok()?
    {
        return None;
    }
    selection.handle = None;
    let position = ps.position();
    let base = save(ps, segments);
    if base <= 0 || save(ps, segments) != base + 1
        || set(ps, &mut selection) != 2 || query(ps) != 0
    {
        return None;
    }
    let probe = Point::new(7, 17);
    ps.set_position(probe).ok()?;
    let mode = segments.draw_mode();
    segments.set_draw_mode(dcpu32_gpi::segments::DrawMode::Retain).ok()?;
    segments.open(413).ok()?;
    if save(ps, segments) != 0 || restore(ps, segments, -1) != 0 {
        return None;
    }
    segments.close().ok()?;
    segments.delete_segment(413).ok()?;
    segments.set_draw_mode(mode).ok()?;
    if restore(ps, segments, 0) != 0 || restore(ps, segments, i32::MIN) != 0
        || ps.position() != probe || query(ps) != 0
        || restore(ps, segments, -2) != 1
        || ps.position() != position || query(ps) != core::ptr::from_ref(first).addr() as i32
        || restore(ps, segments, base + 1) != 0
    {
        return None;
    }
    if set(ps, &mut selection) != 2 || !core::ptr::eq(selection.previous?, first)
        || destroy(ps, selection.previous?) != 1 || query(ps) != 0
        || intersect(ps, &bounds, Some(scratch)) != 2
        || query(ps) != core::ptr::from_ref(scratch).addr() as i32
        || query_box(ps, &mut actual) != 2 || actual != bounds
        || set(ps, &mut selection) != 2 || !core::ptr::eq(selection.previous?, scratch)
        || query(ps) != 0
    {
        return None;
    }
    Some(())
}

#[inline(never)]
fn check_segment_exports(gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>) -> Option<()> {
    let entry = |ordinal, name: &[u8]| {
        let address = gpi.entry_by_ordinal(ordinal)?;
        (Some(address) == gpi.entry(name)).then_some(address)
    };
    type Change = extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, i32) -> i32;
    type QueryMode = extern "C" fn(&SegmentStore<'_>) -> i32;
    let set_draw: Change = unsafe { core::mem::transmute(entry(26, b"GPISETDRAWINGMODE")?) };
    let query_draw: QueryMode = unsafe { core::mem::transmute(entry(27, b"GPIQUERYDRAWINGMODE")?) };
    let open: Change = unsafe { core::mem::transmute(entry(44, b"GPIOPENSEGMENT")?) };
    let close: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>) -> i32 =
        unsafe { core::mem::transmute(entry(46, b"GPICLOSESEGMENT")?) };
    let delete: Change = unsafe { core::mem::transmute(entry(47, b"GPIDELETESEGMENT")?) };
    let delete_range: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, i32, i32) -> i32 =
        unsafe { core::mem::transmute(entry(48, b"GPIDELETESEGMENTS")?) };
    let names: NativeSegmentNames =
        unsafe { core::mem::transmute(entry(49, b"GPIQUERYSEGMENTNAMES")?) };
    let set_edit: Change = unsafe { core::mem::transmute(entry(57, b"GPISETEDITMODE")?) };
    let query_edit: QueryMode = unsafe { core::mem::transmute(entry(58, b"GPIQUERYEDITMODE")?) };

    use dcpu32_gpi::transform::{MatrixLf, MatrixMode};
    let draw = query_draw(segments);
    let edit = query_edit(segments);
    let dynamic = segments.initial_segment_attr(SegmentAttr::Dynamic);
    let mut ids = [-1; 3];
    if set_draw(ps, segments, 0) != 0 || query_draw(segments) != draw
        || set_draw(ps, segments, 3) != 1 || query_draw(segments) != 3
        || open(ps, segments, -1) != 0
        || (dynamic && open(ps, segments, 711) != 0)
    {
        return None;
    }
    segments.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    if open(ps, segments, 711) != 1
        || set_draw(ps, segments, 2) != 0 || open(ps, segments, 712) != 0
        || set_edit(ps, segments, 2) != 1 || query_edit(segments) != 2
        || set_edit(ps, segments, -1) != 0
    {
        return None;
    }
    let mut translated = MatrixLf::IDENTITY.0;
    translated[6] = 1;
    ps.set_viewing_transform(&translated, MatrixMode::Replace).ok()?;
    if close(ps, segments) != 1 || ps.viewing_transform() != MatrixLf::IDENTITY
        || close(ps, segments) != 0 || open(ps, segments, 711) != 0
        || set_draw(ps, segments, 2) != 1 || open(ps, segments, 711) != 1
        || close(ps, segments) != 1 || open(ps, segments, 712) != 1
        || unsafe { names(ps, segments, 711, 712, 1, ids.as_mut_ptr()) } != 1 || ids[1..] != [-1, -1]
        || unsafe { names(ps, segments, 712, 711, 3, ids.as_mut_ptr()) } != 1 || ids[0] != 712
        || unsafe { names(ps, segments, 0, 712, 3, ids.as_mut_ptr()) } != -1
        || unsafe { names(ps, segments, -1, -1, 3, ids.as_mut_ptr()) } != -1
        || unsafe { names(ps, segments, 711, 712, 1, core::ptr::null_mut()) } != -1
        || delete_range(ps, segments, 712, 711) != 1 || segments.has_open_segment()
        || unsafe { names(ps, segments, 711, 712, 3, ids.as_mut_ptr()) } != 1 || ids[0] != 711
        || delete(ps, segments, 711) != 1 || delete(ps, segments, 711) != 0
        || unsafe { names(ps, segments, 711, 712, 3, ids.as_mut_ptr()) } != 0
        || set_draw(ps, segments, draw) != 1 || set_edit(ps, segments, edit) != 1
    {
        return None;
    }
    segments.set_initial_segment_attr(SegmentAttr::Dynamic, dynamic);
    Some(())
}

#[inline(never)]
fn check_segment_attributes(
    gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>,
    first: i32, second: i32,
) -> Option<()> {
    use dcpu32_gpi::segments::SegmentChange;
    let entry = |ordinal, name: &[u8]| {
        let address = gpi.entry_by_ordinal(ordinal)?;
        (Some(address) == gpi.entry(name)).then_some(address)
    };
    type SetInitial = extern "C" fn(&mut SegmentStore<'_>, i32, i32) -> i32;
    type QueryInitial = extern "C" fn(&SegmentStore<'_>, i32) -> i32;
    type Change = extern "C" fn(&mut SegmentStore<'_>, i32, i32, i32) -> i32;
    type Query = extern "C" fn(&SegmentStore<'_>, i32, i32) -> i32;
    let set_initial: SetInitial = unsafe { core::mem::transmute(entry(51, b"GPISETINITIALSEGMENTATTRS")?) };
    let query_initial: QueryInitial = unsafe { core::mem::transmute(entry(52, b"GPIQUERYINITIALSEGMENTATTRS")?) };
    let set_attr: Change = unsafe { core::mem::transmute(entry(53, b"GPISETSEGMENTATTRS")?) };
    let query_attr: Query = unsafe { core::mem::transmute(entry(54, b"GPIQUERYSEGMENTATTRS")?) };
    let set_priority: Change = unsafe { core::mem::transmute(entry(55, b"GPISETSEGMENTPRIORITY")?) };
    let query_priority: Query = unsafe { core::mem::transmute(entry(56, b"GPIQUERYSEGMENTPRIORITY")?) };
    let draw_chain: extern "C" fn(&mut Gpi<'_>, &SegmentStore<'_>) -> i32 =
        unsafe { core::mem::transmute(entry(19, b"GPIDRAWCHAIN")?) };

    let saved = ps.save().ok()?;
    let initial = [(1, 0), (2, 1), (6, 1), (8, 0)];
    let previous = initial.map(|(attribute, _)| query_initial(segments, attribute));
    for (attribute, enabled) in initial {
        if set_initial(segments, attribute, enabled) != 1 || query_initial(segments, attribute) != enabled {
            return None;
        }
    }
    let first_position = Point::new(1, 2);
    let second_position = Point::new(3, 4);
    if set_initial(segments, 3, 1) != 0 || query_initial(segments, 3) != -1
        || set_initial(segments, 1, -1) != 0 || query_initial(segments, 1) != 0
    {
        return None;
    }
    ps.change_segment(segments, SegmentChange::Open(first as u32)).ok()?;
    segments.record(Element::Move(first_position)).ok()?;
    segments.close().ok()?;
    if set_initial(segments, 1, 1) != 1 { return None; }
    ps.change_segment(segments, SegmentChange::Open(second as u32)).ok()?;
    segments.record(Element::Move(second_position)).ok()?;
    if query_attr(segments, first, 1) != 0 || query_attr(segments, second, 1) != 1 {
        return None;
    }
    segments.close().ok()?;
    let (a, b) = (first, second);
    ps.set_foreground(-2).ok()?;
    if query_priority(segments, 0, -1) != a || query_priority(segments, 0, 1) != b
        || query_priority(segments, a, -1) != 0 || query_priority(segments, a, 1) != b
        || set_priority(segments, a, a, 1) != 0 || query_priority(segments, a, 0) != -1
        || set_priority(segments, a, b, 1) != 1 || query_priority(segments, b, 1) != a
        || draw_chain(ps, segments) != 1 || ps.position() != first_position
        || set_priority(segments, a, 0, 1) != 1 || query_priority(segments, 0, -1) != a
        || draw_chain(ps, segments) != 1 || ps.position() != second_position
        || set_attr(segments, b, 2, 0) != 1 || query_attr(segments, b, 2) != 0
        || set_attr(segments, b, 9, 1) != 1
        || draw_chain(ps, segments) != 1 || ps.position() != second_position
        || ps.foreground() != -2
        || set_attr(segments, b, 9, 0) != 1
        || draw_chain(ps, segments) != 1 || ps.position() != second_position
        || ps.foreground() != -3
        || set_attr(segments, a, 6, 0) != 1 || query_attr(segments, a, 6) != 0
        || set_priority(segments, a, b, -1) != 0 || query_priority(segments, a, 1) != -1
        || set_attr(segments, a, 6, 1) != 1 || query_priority(segments, b, 1) != a
    {
        return None;
    }
    segments.delete_segment(first as u32).ok()?;
    segments.delete_segment(second as u32).ok()?;
    for ((attribute, _), enabled) in initial.into_iter().zip(previous) {
        if set_initial(segments, attribute, enabled) != 1 { return None; }
    }
    ps.restore(saved).ok()?;
    Some(())
}

#[inline(never)]
fn check_element_edits(gpi: &gpi_files::NativeModule<'_>, segments: &mut SegmentStore<'_>) -> Option<()> {
    let entry = |ordinal, name: &[u8]| {
        let address = gpi.entry_by_ordinal(ordinal)?;
        (Some(address) == gpi.entry(name)).then_some(address)
    };
    type Pointer = extern "C" fn(&mut SegmentStore<'_>, i32) -> i32;
    type Label = extern "C" fn(&mut SegmentStore<'_>, u32) -> i32;
    let set: Pointer = unsafe { core::mem::transmute(entry(59, b"GPISETELEMENTPOINTER")?) };
    let query: extern "C" fn(&SegmentStore<'_>) -> i32 =
        unsafe { core::mem::transmute(entry(60, b"GPIQUERYELEMENTPOINTER")?) };
    let offset: Pointer = unsafe { core::mem::transmute(entry(61, b"GPIOFFSETELEMENTPOINTER")?) };
    let delete: extern "C" fn(&mut SegmentStore<'_>) -> i32 =
        unsafe { core::mem::transmute(entry(62, b"GPIDELETEELEMENT")?) };
    let delete_range: extern "C" fn(&mut SegmentStore<'_>, i32, i32) -> i32 =
        unsafe { core::mem::transmute(entry(63, b"GPIDELETEELEMENTRANGE")?) };
    let label: Label = unsafe { core::mem::transmute(entry(64, b"GPILABEL")?) };
    let seek: Label = unsafe { core::mem::transmute(entry(65, b"GPISETELEMENTPOINTERATLABEL")?) };
    let delete_between: extern "C" fn(&mut SegmentStore<'_>, u32, u32) -> i32 =
        unsafe { core::mem::transmute(entry(66, b"GPIDELETEELEMENTSBETWEENLABELS")?) };
    let id = 713;
    let first = u32::MAX;
    let last = 0x8000_0000;
    if query(segments) != -1 || offset(segments, i32::MAX) != 1
        || set(segments, 0) != 0 || delete(segments) != 0 || label(segments, first) != 1
    {
        return None;
    }
    segments.open(id).ok()?;
    if label(segments, first) != 1 || query(segments) != 1 {
        return None;
    }
    segments.record(Element::Move(Point::new(1, 2))).ok()?;
    if label(segments, last) != 1 || label(segments, 7) != 1 || query(segments) != 4
        || set(segments, i32::MIN) != 1 || query(segments) != 0
        || delete(segments) != 1 || segments.element_count(id) != Ok(4)
        || delete_between(segments, first, 0) != 0 || query(segments) != 0
        || segments.element_count(id) != Ok(4)
        || delete_between(segments, first, last) != 1 || query(segments) != 1
        || segments.element_count(id) != Ok(3) || segments.query_element() != Ok(Element::Label(first))
        || seek(segments, first) != 0 || query(segments) != 1
        || seek(segments, last) != 1 || query(segments) != 2
        || delete(segments) != 1 || query(segments) != 1
        || offset(segments, i32::MAX) != 1 || query(segments) != 2
        || segments.query_element() != Ok(Element::Label(7))
        || offset(segments, -1) != 1 || query(segments) != 1
        || delete_range(segments, -4, -1) != 1 || query(segments) != 0
        || segments.element_count(id) != Ok(2)
        || offset(segments, 1) != 1 || delete_range(segments, 50, 60) != 1
        || query(segments) != 0 || segments.element_count(id) != Ok(2)
        || delete_range(segments, i32::MAX, -20) != 1 || query(segments) != 0
        || segments.element_count(id) != Ok(0)
    {
        return None;
    }
    segments.close().ok()?;
    segments.delete_segment(id).ok()?;
    Some(())
}

#[inline(never)]
fn check_segment_replay(
    gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>, pick: Point,
) -> Option<()> {
    use dcpu32_gpi::transform::{MatrixLf, MatrixMode};
    use dcpu32_gpi::DCTL_DYNAMIC;
    let entry = |ordinal, name: &[u8]| {
        let address = gpi.entry_by_ordinal(ordinal)?;
        (Some(address) == gpi.entry(name)).then_some(address)
    };
    type Draw = extern "C" fn(&mut Gpi<'_>, &SegmentStore<'_>) -> i32;
    let erase: extern "C" fn(&mut Gpi<'_>) -> i32 =
        unsafe { core::mem::transmute(entry(16, b"GPIERASE")?) };
    let chain: Draw = unsafe { core::mem::transmute(entry(19, b"GPIDRAWCHAIN")?) };
    let from: extern "C" fn(&mut Gpi<'_>, &SegmentStore<'_>, i32, i32) -> i32 =
        unsafe { core::mem::transmute(entry(20, b"GPIDRAWFROM")?) };
    let single: extern "C" fn(&mut Gpi<'_>, &SegmentStore<'_>, i32) -> i32 =
        unsafe { core::mem::transmute(entry(21, b"GPIDRAWSEGMENT")?) };
    let set_stop: extern "C" fn(&Gpi<'_>, i32) -> i32 =
        unsafe { core::mem::transmute(entry(22, b"GPISETSTOPDRAW")?) };
    let query_stop: extern "C" fn(&Gpi<'_>) -> i32 =
        unsafe { core::mem::transmute(entry(23, b"GPIQUERYSTOPDRAW")?) };
    let remove: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, i32, i32) -> i32 =
        unsafe { core::mem::transmute(entry(24, b"GPIREMOVEDYNAMICS")?) };
    let dynamics: Draw = unsafe { core::mem::transmute(entry(25, b"GPIDRAWDYNAMICS")?) };
    let set_control: extern "C" fn(&mut Gpi<'_>, &SegmentStore<'_>, i32, i32) -> i32 =
        unsafe { core::mem::transmute(entry(17, b"GPISETDRAWCONTROL")?) };

    let original = ps.pel_at(pick).ok()?;
    let position = ps.position();
    if query_stop(ps) != 0 || set_stop(ps, 1) != 1 || set_stop(ps, -1) != 0
        || query_stop(ps) != 1 || chain(ps, segments) != 0 || single(ps, segments, 1) != 0
        || from(ps, segments, 1, 99) != 0 || dynamics(ps, segments) != 0
        || ps.position() != position || ps.pel_at(pick).ok()? != original
        || set_stop(ps, 0) != 1 || query_stop(ps) != 0
        || single(ps, segments, -1) != 0 || single(ps, segments, 99) != 0
        || from(ps, segments, 1, 0) != 0 || from(ps, segments, 2, 99) != 0
        || chain(ps, segments) != 1 || ps.position() != position || ps.pel_at(pick).ok()? != original
        || set_control(ps, segments, DCTL_DYNAMIC, 1) != 1
        || chain(ps, segments) != 1 || ps.position() != Point::new(7, 3)
    {
        return None;
    }
    let drawn = ps.pel_at(pick).ok()?;
    if drawn == original
        || remove(ps, segments, 0, 1) != 0 || remove(ps, segments, 99, 1) != 1
        || dynamics(ps, segments) != 1
        || ps.pel_at(pick).ok()? != drawn
        || remove(ps, segments, 1, 99) != 1 || ps.pel_at(pick).ok()? != original
        || from(ps, segments, 1, 99) != 1 || ps.pel_at(pick).ok()? != drawn
        || remove(ps, segments, 1, 1) != 1 || ps.pel_at(pick).ok()? != original
        || set_control(ps, segments, DCTL_DYNAMIC, 0) != 1
        || dynamics(ps, segments) != 1 || ps.pel_at(pick).ok()? != drawn
        || ps.position() != Point::default() || ps.foreground() != -3
        || dynamics(ps, segments) != 1 || ps.pel_at(pick).ok()? != original
        || dynamics(ps, segments) != 1 || ps.pel_at(pick).ok()? != drawn
    {
        return None;
    }
    let full = ps.graphics_field();
    ps.set_graphics_field(Rect::new(0, 0, 1, 1)).ok()?;
    let erased = erase(ps);
    ps.set_graphics_field(full).ok()?;
    if erased != 1
        || ps.pel_at(pick).ok()? != drawn
        || remove(ps, segments, 1, 1) != 1 || ps.pel_at(pick).ok()? != drawn
        || dynamics(ps, segments) != 1 || ps.pel_at(pick).ok()? != original
        || remove(ps, segments, 1, 1) != 1 || ps.pel_at(pick).ok()? != drawn
    {
        return None;
    }
    if dynamics(ps, segments) != 1 || dynamics(ps, segments) != 1 {
        return None;
    }
    let mut model = MatrixLf::IDENTITY.0;
    model[6] = 2 * ps.width();
    ps.save().ok()?;
    ps.set_model_transform(&model, MatrixMode::Replace).ok()?;
    let removed = remove(ps, segments, 1, 1);
    ps.restore(-1).ok()?;
    (removed == 1 && ps.pel_at(pick).ok()? == drawn).then_some(())
}

#[inline(never)]
fn check_segment_data_write(
    gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'_>, segments: &mut SegmentStore<'static>,
) -> Option<()> {
    use dcpu32_gpi::segments::SegmentData;
    type Put = for<'a> extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'a>, i32, Option<&mut i32>, &SegmentData<'a>) -> i32;
    let address = gpi.entry_by_ordinal(29)?;
    if Some(address) != gpi.entry(b"GPIPUTDATA") { return None; }
    let put: Put = unsafe { core::mem::transmute(address) };
    let data = SegmentData { bytes: &[0x21, 4, 0, 7, 0, 3, 0x81] };
    let pointer = segments.element_pointer();
    let mut count = 8;
    if put(ps, segments, 1, Some(&mut count), &data) != 0 || count != 8
        || put(ps, segments, 1, None, &data) != 0
    {
        return None;
    }
    count = 1;
    if put(ps, segments, 1, Some(&mut count), &data) != 0 || count != 1
        || segments.element_pointer() != pointer
    {
        return None;
    }
    count = 7;
    if put(ps, segments, 3, Some(&mut count), &data) != 0 || count != 7
        || segments.element_pointer() != pointer
        || put(ps, segments, 1, Some(&mut count), &data) != 1 || count != 6
        || segments.element_pointer() != pointer + 1
    {
        return None;
    }
    Some(())
}

type NativeGetData = unsafe extern "C" fn(
    &SegmentStore<'_>, i32, Option<&mut i32>, i32, i32, *mut u8,
) -> i32;
type NativeSegmentNames = unsafe extern "C" fn(&Gpi<'_>, &SegmentStore<'_>, i32, i32, i32, *mut i32) -> i32;
type NativeSegmentLength = extern "C" fn(&Gpi<'_>, &SegmentStore<'_>, i32) -> i32;
type NativeSetSegmentOffset = extern "C" fn(&Gpi<'_>, &mut SegmentStore<'_>, i32) -> i32;
type NativeQuerySegmentOffset = extern "C" fn(&Gpi<'_>, &SegmentStore<'_>) -> i32;

#[inline(never)]
fn check_short_ps(
    gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>,
) -> Option<()> {
    use dcpu32_gpi::{device::{GPIF_SHORT, PU_PELS}, segments::SegmentData};
    let query: extern "C" fn(&mut Gpi<'_>, Option<&mut Point>) -> u32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(9)?) };
    let open: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, i32) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(44)?) };
    let close: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(46)?) };
    let put: for<'a> extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'a>, i32, Option<&mut i32>, &SegmentData<'a>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(29)?) };
    let get: NativeGetData = unsafe { core::mem::transmute(gpi.entry_by_ordinal(28)?) };
    let length: NativeSegmentLength = unsafe { core::mem::transmute(gpi.entry_by_ordinal(50)?) };
    let mut size = Point::default();
    let id = 128;
    if query(ps, Some(&mut size)) != (PU_PELS | GPIF_SHORT) || size != Point::new(3, 2)
        || open(ps, segments, -id) != 0 || length(ps, segments, id) != -1 || open(ps, segments, id) != 1
        || length(ps, segments, id) != 0
    {
        return None;
    }
    let wire = SegmentData { bytes: &[0x21, 4, 0xfe, 0xff, 3, 0] };
    let mut count = 6;
    if put(ps, segments, 0, Some(&mut count), &wire) != 1 || count != 6
        || segments.query_element_info().ok()? != (0x21, &[][..], 6)
        || close(ps, segments) != 1 || length(ps, segments, id) != 6
    {
        return None;
    }
    let mut bytes = [0xff; 8];
    let mut offset = 0;
    if unsafe { get(segments, id, Some(&mut offset), 0, 8, bytes.as_mut_ptr()) } != 6
        || offset != 6 || bytes[..6] != *wire.bytes || bytes[6..] != [0xff; 2]
    {
        return None;
    }
    segments.delete_segment(id as u32).ok()?;
    Some(())
}

#[inline(never)]
fn check_compatible_ps(
    gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>,
) -> Option<()> {
    use dcpu32_gpi::segments::SegmentData;
    type Open = extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, i32) -> i32;
    type OpenCompat = extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, i32, u32) -> i32;
    let address = gpi.entry_by_ordinal(45)?;
    if Some(address) != gpi.entry(b"GPIOPENCOMPATSEGMENT") {
        return None;
    }
    let open_compat: OpenCompat = unsafe { core::mem::transmute(address) };
    let open: Open = unsafe { core::mem::transmute(gpi.entry_by_ordinal(44)?) };
    let close: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(46)?) };
    let delete: Open = unsafe { core::mem::transmute(gpi.entry_by_ordinal(47)?) };
    let get: NativeGetData = unsafe { core::mem::transmute(gpi.entry_by_ordinal(28)?) };
    let length: NativeSegmentLength = unsafe { core::mem::transmute(gpi.entry_by_ordinal(50)?) };
    let put: for<'a> extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'a>, i32, Option<&mut i32>, &SegmentData<'a>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(29)?) };
    let draw: extern "C" fn(&mut Gpi<'_>, &SegmentStore<'_>, i32) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(21)?) };
    let draw_from: extern "C" fn(&mut Gpi<'_>, &SegmentStore<'_>, i32, i32) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(20)?) };
    let id = -128;
    const WIRE: [u8; 12] = [0x21, 4, 0, 0, 0, 0, 0x81, 4, 2, 0, 0, 0];
    let mut count = WIRE.len() as i32;
    if open_compat(ps, segments, id, 512) != 1 {
        write_all(2, b"compatible segment open failed\n").ok()?;
        return None;
    }
    if put(ps, segments, 0, Some(&mut count), &SegmentData { bytes: &WIRE }) != 1
        || count != WIRE.len() as i32 {
        write_all(2, b"compatible segment record failed\n").ok()?;
        return None;
    }
    if close(ps, segments) != 1 || open(ps, segments, id) != 1 || close(ps, segments) != 1 {
        write_all(2, b"compatible segment reopen failed\n").ok()?;
        return None;
    }
    if length(ps, segments, id) != count {
        write_all(2, b"compatible segment length failed\n").ok()?;
        return None;
    }
    let mut bytes = [0; 12];
    let mut offset = 0;
    ps.set_foreground(-2).ok()?;
    if unsafe { get(segments, id, Some(&mut offset), 0, count, bytes.as_mut_ptr()) } != count
        || offset != count || bytes != WIRE {
        write_all(2, b"compatible segment read failed\n").ok()?;
        return None;
    }
    if draw(ps, segments, id) != 1 || ps.pel_at(Point::new(1, 0)) != Ok(Rgb::WHITE) {
        write_all(2, b"compatible segment draw failed\n").ok()?;
        return None;
    }
    ps.erase();
    segments.set_segment_attr(id as u32, SegmentAttr::Dynamic, false).ok()?;
    if draw_from(ps, segments, id, id) != 1 || ps.pel_at(Point::new(1, 0)) != Ok(Rgb::WHITE) {
        write_all(2, b"compatible segment draw from failed\n").ok()?;
        return None;
    }
    if delete(ps, segments, id) != 1 || length(ps, segments, id) != -1 {
        write_all(2, b"compatible segment delete failed\n").ok()?;
        return None;
    }
    ps.erase();
    Some(())
}

#[inline(never)]
fn check_compatible_segment_range(
    gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>,
) -> Option<()> {
    use dcpu32_gpi::segments::SegmentChange;
    let names: NativeSegmentNames = unsafe { core::mem::transmute(gpi.entry_by_ordinal(49)?) };
    let delete: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, i32, i32) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(48)?) };
    for id in [-20, i32::MAX, -21] {
        ps.change_segment(segments, SegmentChange::Open(id as u32)).ok()?;
        ps.change_segment(segments, SegmentChange::Close).ok()?;
    }
    let mut ids = [42; 4];
    if unsafe { names(ps, segments, i32::MAX, -20, 2, ids.as_mut_ptr()) } != 2
        || ids != [i32::MAX, -21, 42, 42]
        || unsafe { names(ps, segments, -20, -21, 4, ids.as_mut_ptr()) } != 1
        || ids[0] != -20
        || unsafe { names(ps, segments, 0, -20, 0, core::ptr::null_mut()) } != 0
    {
        return None;
    }
    ps.change_segment(segments, SegmentChange::Open((-21_i32) as u32)).ok()?;
    if delete(ps, segments, -21, -20) != 1 || segments.has_open_segment()
        || unsafe { names(ps, segments, i32::MAX, -20, 4, ids.as_mut_ptr()) } != 1
        || ids[0] != i32::MAX || delete(ps, segments, i32::MAX, i32::MAX) != 1
    {
        return None;
    }
    Some(())
}

#[inline(never)]
fn check_segment_offsets(
    gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>,
) -> Option<()> {
    use dcpu32_gpi::segments::SegmentChange;
    let set = gpi.entry_by_ordinal(72)?;
    let query = gpi.entry_by_ordinal(73)?;
    if Some(set) != gpi.entry(b"GPISETSEGMENTOFFSET") || Some(query) != gpi.entry(b"GPIQUERYSEGMENTOFFSET") {
        return None;
    }
    let set: NativeSetSegmentOffset = unsafe { core::mem::transmute(set) };
    let query: NativeQuerySegmentOffset = unsafe { core::mem::transmute(query) };
    let seek_element: extern "C" fn(&mut SegmentStore<'_>, i32) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(59)?) };
    if query(ps, segments) != -1 || set(ps, segments, 0) != 0 {
        return None;
    }
    ps.change_segment(segments, SegmentChange::Open(128)).ok()?;
    if query(ps, segments) != -14 {
        return None;
    }
    segments.move_to(ps, Point::new(1, 2)).ok()?;
    if query(ps, segments) != 0 {
        return None;
    }
    segments.record(Element::Label(7)).ok()?;
    if query(ps, segments) != 6
        || set(ps, segments, 3) != 1 || query(ps, segments) != 3 || segments.element_pointer() != 2
        || set(ps, segments, 12) != 1 || set(ps, segments, 13) != 0 || query(ps, segments) != 12
        || set(ps, segments, -15) != 0 || query(ps, segments) != 12
        || seek_element(segments, 1) != 1 || query(ps, segments) != 0
        || seek_element(segments, 0) != 1 || query(ps, segments) != -14
    {
        return None;
    }
    ps.change_segment(segments, SegmentChange::Close).ok()?;
    segments.delete_segment(128).ok()
}

#[inline(never)]
fn check_segment_control_orders(
    gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'_>, segments: &mut SegmentStore<'static>,
) -> Option<()> {
    use dcpu32_gpi::segments::{SegmentByteStorage, SegmentChange, SegmentData};
    type Control = extern "C" fn(&Gpi<'_>, &mut SegmentStore<'_>) -> i32;
    type Characteristics = for<'a> extern "C" fn(
        &Gpi<'_>, &mut SegmentStore<'a>, i32, &SegmentData<'_>, &mut SegmentByteStorage<'a>,
    ) -> i32;
    let end_prolog = gpi.entry_by_ordinal(203)?;
    let noop = gpi.entry_by_ordinal(204)?;
    if Some(end_prolog) != gpi.entry(b"GPIENDPROL") || Some(noop) != gpi.entry(b"GPINOOP1") {
        return None;
    }
    let end_prolog: Control = unsafe { core::mem::transmute(end_prolog) };
    let noop: Control = unsafe { core::mem::transmute(noop) };
    let characteristics = gpi.entry_by_ordinal(205)?;
    if Some(characteristics) != gpi.entry(b"GPISEGMENTCHARACTERISTICS") {
        return None;
    }
    let characteristics: Characteristics = unsafe { core::mem::transmute(characteristics) };
    let mut storage = SegmentByteStorage {
        bytes: Some(unsafe { &mut *core::ptr::addr_of_mut!(SEGMENT_CHARACTERISTICS_BYTES) }),
    };
    let mut parameters = [0xa1, 0x5c];
    if end_prolog(ps, segments) != 1 || noop(ps, segments) != 1
        || characteristics(ps, segments, 0x107, &SegmentData { bytes: &parameters }, &mut storage) != 0
    {
        return None;
    }
    let id = 128;
    ps.change_segment(segments, SegmentChange::Open(id)).ok()?;
    if characteristics(ps, segments, 0x107, &SegmentData { bytes: &parameters }, &mut storage) != 1
        || storage.bytes.is_some() || noop(ps, segments) != 1 || end_prolog(ps, segments) != 1
        || segments.element_count(id) != Ok(3)
    {
        return None;
    }
    parameters.fill(0);
    ps.change_segment(segments, SegmentChange::Close).ok()?;
    let get: NativeGetData = unsafe { core::mem::transmute(gpi.entry_by_ordinal(28)?) };
    let draw: extern "C" fn(&mut Gpi<'_>, &SegmentStore<'_>, i32) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(21)?) };
    let mut bytes = [0xff; 9];
    if unsafe { get(segments, id as i32, Some(&mut 0), 0, 9, bytes.as_mut_ptr()) } != 8
        || bytes != [0x04, 3, 7, 0xa1, 0x5c, 0, 0x3e, 0, 0xff] || draw(ps, segments, id as i32) != 1
    {
        return None;
    }
    segments.delete_segment(id).ok()
}

#[inline(never)]
fn check_segment_byte_edits(
    gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'_>, segments: &mut SegmentStore<'static>,
    source: i32, destination: i32,
) -> Option<()> {
    use dcpu32_gpi::segments::{SegmentByteStorage, SegmentChange, SegmentData, SegmentMoveData};
    type Transfer = for<'a> extern "C" fn(
        &Gpi<'_>, &mut SegmentStore<'a>, u16, &SegmentData<'_>, &mut SegmentByteStorage<'a>,
    ) -> i32;
    type Delete = for<'a> extern "C" fn(&Gpi<'_>, &mut SegmentStore<'a>, i32, &mut SegmentByteStorage<'a>) -> i32;
    type MoveData = for<'a> extern "C" fn(
        &Gpi<'_>, &mut SegmentStore<'a>, &mut SegmentMoveData, &mut SegmentByteStorage<'a>,
    ) -> i32;
    let entry = |ordinal, name: &[u8]| {
        let address = gpi.entry_by_ordinal(ordinal)?;
        (Some(address) == gpi.entry(name)).then_some(address)
    };
    let insert: Transfer = unsafe { core::mem::transmute(entry(74, b"GPIINSERTDATA")?) };
    let delete: Delete = unsafe { core::mem::transmute(entry(75, b"GPIDELETEDATA")?) };
    let move_data: MoveData = unsafe { core::mem::transmute(entry(76, b"GPIMOVEDATA")?) };
    let write: Transfer = unsafe { core::mem::transmute(entry(77, b"GPIWRITEDATA")?) };
    let get: NativeGetData = unsafe { core::mem::transmute(gpi.entry_by_ordinal(28)?) };
    let [inserted, written, deleted, moved, header_write, header_move] =
        unsafe { &mut *core::ptr::addr_of_mut!(SEGMENT_EDIT_BYTES) };
    let mut inserted = SegmentByteStorage { bytes: Some(inserted) };
    let mut written = SegmentByteStorage { bytes: Some(written) };
    let mut deleted = SegmentByteStorage { bytes: Some(deleted) };
    let mut moved = SegmentByteStorage { bytes: Some(moved) };
    ps.change_segment(segments, SegmentChange::Open(source as u32)).ok()?;
    segments.move_to(ps, Point::new(1, 2)).ok()?;
    segments.set_segment_offset(6).ok()?;
    let label = SegmentData { bytes: &[0xd3, 4, 7, 0, 0, 0] };
    if insert(ps, segments, 6, &label, &mut inserted) != 1
        || segments.segment_data_len(source as u32) != Ok(12)
        || segments.query_segment_offset() != Ok(6)
    {
        return None;
    }
    segments.set_segment_offset(2).ok()?;
    let coordinate = SegmentData { bytes: &[4] };
    if write(ps, segments, 1, &coordinate, &mut written) != 1 {
        return None;
    }
    segments.set_segment_offset(6).ok()?;
    if delete(ps, segments, 10, &mut deleted) != 1 || segments.element_count(source as u32) != Ok(1) {
        return None;
    }
    ps.change_segment(segments, SegmentChange::Close).ok()?;
    ps.change_segment(segments, SegmentChange::Open(destination as u32)).ok()?;
    segments.move_to(ps, Point::new(5, 6)).ok()?;
    ps.change_segment(segments, SegmentChange::Close).ok()?;
    let mut request = SegmentMoveData {
        source, source_offset: 4, destination, destination_offset: 4, count: 8,
    };
    let mut first = [0; 6];
    let mut second = [0; 6];
    if move_data(ps, segments, &mut request, &mut moved) != 2 || request.count != 2
        || unsafe { get(segments, source, Some(&mut 0), 0, 6, first.as_mut_ptr()) } != 6
        || unsafe { get(segments, destination, Some(&mut 0), 0, 6, second.as_mut_ptr()) } != 6
        || first != [0x21, 4, 4, 0, 2, 0] || second != [0x21, 4, 5, 0, 2, 0]
    {
        return None;
    }
    ps.change_segment(segments, SegmentChange::Open(source as u32)).ok()?;
    segments.set_segment_attr(source as u32, SegmentAttr::Dynamic, true).ok()?;
    segments.set_segment_offset(-2).ok()?;
    let attributes_and_order = SegmentData { bytes: &[0x06, 0, 0x21] };
    if write(ps, segments, 3, &attributes_and_order, &mut SegmentByteStorage { bytes: Some(header_write) }) != 1
        || segments.segment_attr(source as u32, SegmentAttr::Dynamic) != Ok(false)
    {
        return None;
    }
    ps.change_segment(segments, SegmentChange::Close).ok()?;
    let mut request = SegmentMoveData {
        source, source_offset: -6, destination, destination_offset: 0, count: 6,
    };
    if move_data(ps, segments, &mut request, &mut SegmentByteStorage { bytes: Some(header_move) }) != 1
        || unsafe { get(segments, source, Some(&mut 0), 0, 6, first.as_mut_ptr()) } != 6
        || unsafe { get(segments, destination, Some(&mut 0), 0, 6, second.as_mut_ptr()) } != 6
        || first != [0x21, 4, 4, 0, 2, 0] || second[..4] != source.to_le_bytes() || second[4..] != [6, 0]
    {
        return None;
    }
    segments.delete_segment(source as u32).ok()?;
    segments.delete_segment(destination as u32).ok()
}

#[inline(never)]
fn check_associate_ps<'a, 'slot>(
    gpi: &gpi_files::NativeModule<'_>,
    device: &mut dcpu32_gpi::device::NativeDevice<'a, 'slot>,
    other_device: &mut dcpu32_gpi::device::NativeDevice<'a, 'slot>,
    hps: *const (),
    other_hdc: *const (),
    segments: &mut SegmentStore<'_>,
) -> Option<()> {
    use dcpu32_gpi::device::{NativeDc, NativeDevice};
    type Associate = for<'a, 'slot> extern "C" fn(
        &mut NativeDevice<'a, 'slot>, *const (), Option<&'slot NativeDc<'a>>, &mut SegmentStore<'_>,
    ) -> i32;
    let address = gpi.entry_by_ordinal(14)?;
    if Some(address) != gpi.entry(b"GPIASSOCIATE") {
        return None;
    }
    let associate: Associate = unsafe { core::mem::transmute(address) };
    let query: extern "C" fn(Option<&Gpi<'_>>) -> *const () =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(255)?) };
    let caps: unsafe extern "C" fn(Option<&NativeDc<'_>>, i32, i32, *mut i32) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(6)?) };
    let close: extern "C" fn(&mut NativeDevice<'_, '_>, *const ()) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(2)?) };
    let destroy: extern "C" fn(&mut NativeDevice<'_, '_>, *const (), Option<&mut SegmentStore<'_>>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(10)?) };
    let hdc = device.device_slot();
    let foreign = other_device.device_slot();
    if query(None).addr() != usize::MAX
        || !query(Some(device.presentation()?)).is_null()
        || associate(device, hps, None, segments) != 1
        || associate(device, core::ptr::null(), Some(hdc), segments) != 0
        || associate(device, hps, Some(hdc), segments) != 1
        || query(Some(device.presentation()?)) != hdc.handle()
        || associate(device, hps, Some(foreign), segments) != 0
    {
        return None;
    }
    device.presentation()?.set_position(Point::new(1, 1)).ok()?;
    segments.open(128).ok()?;
    let mut width = 0;
    if associate(device, hps, None, segments) != 1
        || !query(Some(device.presentation()?)).is_null()
        || device.presentation()?.position() != Point::default()
        || segments.has_open_segment()
        || segments.element_count(128).ok()? != 0
        || associate(device, hps, Some(foreign), segments) != 1
        || query(Some(device.presentation()?)) != other_hdc
        || unsafe { caps(Some(foreign), dcpu32_gpi::device::CAPS_WIDTH, 1, &mut width) } != 1
        || width != HGC_WIDTH as i32
        || device.presentation()?.width() != HGC_WIDTH as i32
        || close(other_device, other_hdc) != 0
        || associate(device, hps, None, segments) != 1
        || associate(device, hps, Some(hdc), segments) != 1
    {
        return None;
    }
    let hdc = unsafe { query(Some(device.presentation()?)).cast::<NativeDc<'_>>().as_ref() };
    if unsafe { caps(hdc, dcpu32_gpi::device::CAPS_WIDTH, 1, &mut width) } != 1 || width != 3 {
        return None;
    }
    segments.delete_segment(128).ok()?;
    if associate(device, hps, None, segments) != 1
        || associate(device, hps, Some(foreign), segments) != 1
        || destroy(device, hps, None) != 1
    {
        return None;
    }
    Some(())
}

#[inline(never)]
fn check_micro_ps(
    gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>,
) -> Option<()> {
    use dcpu32_gpi::{
        device::{GPIT_MICRO, PU_PELS}, segments::SegmentData,
        DCTL_BOUNDARY, DCTL_CORRELATE, DCTL_DISPLAY, DCTL_DYNAMIC, DCTL_ERASE,
    };
    let query: extern "C" fn(&mut Gpi<'_>, Option<&mut Point>) -> u32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(9)?) };
    let open: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, i32) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(44)?) };
    let draw: extern "C" fn(&mut Gpi<'_>, &SegmentStore<'_>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(19)?) };
    let put: for<'a> extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'a>, i32, Option<&mut i32>, &SegmentData<'a>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(29)?) };
    let data = SegmentData { bytes: &[0x21, 4, 1, 0, 1, 0] };
    let element: for<'a> extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'a>, &'a GraphicsElement<'a>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(69)?) };
    let length: NativeSegmentLength = unsafe { core::mem::transmute(gpi.entry_by_ordinal(50)?) };
    let set_offset: NativeSetSegmentOffset = unsafe { core::mem::transmute(gpi.entry_by_ordinal(72)?) };
    let query_offset: NativeQuerySegmentOffset = unsafe { core::mem::transmute(gpi.entry_by_ordinal(73)?) };
    let set_control: extern "C" fn(&mut Gpi<'_>, &SegmentStore<'_>, i32, i32) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(17)?) };
    let query_control: extern "C" fn(&Gpi<'_>, i32) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(18)?) };
    for control in [DCTL_ERASE, DCTL_DYNAMIC] {
        if set_control(ps, segments, control, 1) != 0 || query_control(ps, control) != -1 {
            return None;
        }
    }
    for (control, value) in [(DCTL_DISPLAY, 0), (DCTL_BOUNDARY, 1), (DCTL_CORRELATE, 1)] {
        if set_control(ps, segments, control, value) != 1 || query_control(ps, control) != value
            || set_control(ps, segments, control, 1 - value) != 1
        {
            return None;
        }
    }
    segments.open(128).ok()?;
    segments.close().ok()?;
    let mut count = 6;
    let mut size = Point::default();
    if query(ps, Some(&mut size)) != (PU_PELS | GPIT_MICRO) || size != Point::new(3, 2)
        || open(ps, segments, 128) != 0 || segments.has_open_segment()
        || draw(ps, segments) != 0 || element(ps, segments, &STROKE) != 0
        || put(ps, segments, 2, Some(&mut count), &data) != 0 || count != 6
        || length(ps, segments, 128) != -1
    {
        return None;
    }
    segments.open(128).ok()?;
    if set_offset(ps, segments, 0) != 0 || query_offset(ps, segments) != -1 {
        return None;
    }
    segments.close().ok()?;
    segments.delete_segment(128).ok()
}

#[inline(never)]
fn check_segment_data_read(gpi: &gpi_files::NativeModule<'_>, ps: &Gpi<'_>, segments: &SegmentStore<'_>) -> Option<()> {
    let address = gpi.entry_by_ordinal(28)?;
    if Some(address) != gpi.entry(b"GPIGETDATA") { return None; }
    let get: NativeGetData = unsafe { core::mem::transmute(address) };
    let address = gpi.entry_by_ordinal(50)?;
    if Some(address) != gpi.entry(b"GPIQUERYSEGMENTLENGTH") { return None; }
    let length: NativeSegmentLength = unsafe { core::mem::transmute(address) };
    let mut bytes = [0xff; 10];
    let mut offset = 0;
    if length(ps, segments, 2) != 10 || length(ps, segments, 0) != -1 || length(ps, segments, -1) != -1
        || unsafe { get(segments, 2, Some(&mut offset), 1, 3, bytes.as_mut_ptr()) } != -1
        || unsafe { get(segments, 2, Some(&mut offset), 0, 3, core::ptr::null_mut()) } != -1
        || offset != 0 || bytes != [0xff; 10]
        || unsafe { get(segments, 2, Some(&mut offset), 0, 3, bytes.as_mut_ptr()) } != 3
        || offset != 3 || bytes[..3] != [0x21, 8, 0xfe]
        || unsafe { get(segments, 2, Some(&mut offset), 0, 7, bytes[3..].as_mut_ptr()) } != 7
        || offset != 10 || bytes != [0x21, 8, 0xfe, 0xff, 0xff, 0xff, 3, 0, 0, 0]
        || unsafe { get(segments, 2, Some(&mut offset), 0, 1, bytes.as_mut_ptr()) } != 0
        || offset != 10
    {
        return None;
    }
    offset = 0;
    let mut uninitialized = core::mem::MaybeUninit::<[u8; 10]>::uninit();
    if unsafe { get(segments, 2, Some(&mut offset), 0, 10, uninitialized.as_mut_ptr().cast()) } != 10
        || unsafe { uninitialized.assume_init() } != bytes
    {
        return None;
    }
    Some(())
}

#[inline(never)]
fn check_graphics_element(
    gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'_>, segments: &mut SegmentStore<'static>,
) -> Option<()> {
    let entry = |ordinal, name: &[u8]| {
        let address = gpi.entry_by_ordinal(ordinal)?;
        (Some(address) == gpi.entry(name)).then_some(address)
    };
    type QueryType = unsafe extern "C" fn(&SegmentStore<'_>, Option<&mut i32>, i32, *mut u8) -> i32;
    type Query = unsafe extern "C" fn(&SegmentStore<'_>, i32, i32, *mut u8) -> i32;
    type Record = for<'a> extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'a>, &'a GraphicsElement<'a>) -> i32;
    let query_type: QueryType = unsafe { core::mem::transmute(entry(67, b"GPIQUERYELEMENTTYPE")?) };
    let query: Query = unsafe { core::mem::transmute(entry(68, b"GPIQUERYELEMENT")?) };
    let record: Record = unsafe { core::mem::transmute(entry(69, b"GPIELEMENT")?) };
    type Begin = for<'a> extern "C" fn(&mut SegmentStore<'a>, i32, &'a [u8], &mut ElementStorage<'a>) -> i32;
    let begin: Begin = unsafe { core::mem::transmute(entry(70, b"GPIBEGINELEMENT")?) };
    let end: extern "C" fn(&mut SegmentStore<'_>) -> i32 =
        unsafe { core::mem::transmute(entry(71, b"GPIENDELEMENT")?) };
    let comment: unsafe extern "C" fn(&mut SegmentStore<'static>, i32, *const u8) -> i32 =
        unsafe { core::mem::transmute(entry(283, b"GPICOMMENT")?) };
    static INCOMPLETE: GraphicsElement = GraphicsElement {
        kind: 42,
        description: b"",
        orders: &[0x21, 8, 6],
        wide_coordinates: true,
    };

    let pointer = segments.element_pointer();
    segments.set_element_pointer(1).ok()?;
    let mut kind = -1;
    if unsafe { query_type(segments, Some(&mut kind), 0, core::ptr::null_mut()) } != 6 || kind != 0x23 {
        return None;
    }
    segments.set_element_pointer(pointer as i32).ok()?;
    if record(ps, segments, &INCOMPLETE) != 0 || segments.element_pointer() != pointer
        || record(ps, segments, &STROKE) != 1 || segments.element_pointer() != pointer + 1
    {
        return None;
    }
    let mut description = core::mem::MaybeUninit::<[u8; 4]>::uninit();
    let mut tail = core::mem::MaybeUninit::<[u8; 2]>::uninit();
    if unsafe { query_type(segments, Some(&mut kind), 4, description.as_mut_ptr().cast()) } != 14
        || kind != 42 || unsafe { description.assume_init() } != *b"str\0"
        || unsafe { query(segments, 12, 2, tail.as_mut_ptr().cast()) } != 2
        || unsafe { tail.assume_init() } != [2, 0]
        || unsafe { query(segments, 14, 0, core::ptr::null_mut()) } != -1
        || unsafe { query(segments, 0, 1, core::ptr::null_mut()) } != -1
        || unsafe { query_type(segments, None, 0, core::ptr::null_mut()) } != -1
    {
        return None;
    }
    let mut bytes = [0xff; 5];
    static COMMENT: [u8; 3] = [b'G', 0, b'I'];
    static MAX_COMMENT: [u8; 255] = [0x55; 255];
    let pointer = segments.element_pointer();
    if unsafe { comment(segments, 256, COMMENT.as_ptr()) } != 0
        || unsafe { comment(segments, -1, COMMENT.as_ptr()) } != 0
        || unsafe { comment(segments, 1, core::ptr::null()) } != 0
        || segments.element_pointer() != pointer
        || unsafe { comment(segments, 3, COMMENT.as_ptr()) } != 1
        || segments.element_pointer() != pointer + 1
        || unsafe { query(segments, 0, 5, bytes.as_mut_ptr()) } != 5
        || bytes != [1, 3, b'G', 0, b'I']
        || unsafe { comment(segments, MAX_COMMENT.len() as i32, MAX_COMMENT.as_ptr()) } != 1
        || unsafe { query(segments, 0, 5, bytes.as_mut_ptr()) } != 5
        || bytes != [1, 255, 0x55, 0x55, 0x55]
        || unsafe { comment(segments, 0, core::ptr::null()) } != 1
        || unsafe { query(segments, 0, 5, bytes.as_mut_ptr()) } != 2
        || bytes[..2] != [1, 0]
    {
        return None;
    }
    let pointer = segments.element_pointer();
    let mut storage = ElementStorage {
        elements: Some(unsafe { &mut *core::ptr::addr_of_mut!(ELEMENT_ORDERS) }),
    };
    if end(segments) != 0 || begin(segments, -7, b"notes", &mut storage) != 1
        || begin(segments, 0, b"", &mut storage) != 0
        || unsafe { query_type(segments, Some(&mut kind), 0, core::ptr::null_mut()) } != -1
        || unsafe { comment(segments, 3, COMMENT.as_ptr()) } != 1
        || unsafe { comment(segments, 0, core::ptr::null_mut()) } != 1
        || end(segments) != 1 || segments.element_pointer() != pointer + 1
        || unsafe { query_type(segments, Some(&mut kind), 4, description.as_mut_ptr().cast()) } != 7
        || kind != -7 || unsafe { description.assume_init() } != *b"not\0"
        || unsafe { query(segments, 2, 5, bytes.as_mut_ptr()) } != 5
        || bytes != [b'G', 0, b'I', 1, 0]
    {
        return None;
    }
    Some(())
}

#[inline(never)]
fn check_segment_matrix_exports(
    gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>,
) -> Option<()> {
    use dcpu32_gpi::{transform::{MatrixLf, MatrixMode}, MixMode};
    let entry = |ordinal, name: &[u8]| {
        let address = gpi.entry_by_ordinal(ordinal)?;
        (Some(address) == gpi.entry(name)).then_some(address)
    };
    type Set = unsafe extern "C" fn(&mut SegmentStore<'_>, i32, i32, *const i32, i32) -> i32;
    type Query = unsafe extern "C" fn(&SegmentStore<'_>, i32, i32, *mut i32) -> i32;
    type Call = unsafe extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, i32, i32, *const i32, i32) -> i32;
    type PickChain = unsafe extern "C" fn(&mut Gpi<'_>, &SegmentStore<'_>, i32, Option<&Point>, i32, i32, *mut [i32; 2]) -> i32;
    type PickFrom = unsafe extern "C" fn(&mut Gpi<'_>, &SegmentStore<'_>, i32, i32, i32, Option<&Point>, i32, i32, *mut [i32; 2]) -> i32;
    type PickSegment = unsafe extern "C" fn(&mut Gpi<'_>, &SegmentStore<'_>, i32, i32, Option<&Point>, i32, i32, *mut [i32; 2]) -> i32;
    let set: Set = unsafe { core::mem::transmute(entry(78, b"GPISETSEGMENTTRANSFORMMATRIX")?) };
    let query: Query = unsafe { core::mem::transmute(entry(79, b"GPIQUERYSEGMENTTRANSFORMMATRIX")?) };
    let call: Call = unsafe { core::mem::transmute(entry(82, b"GPICALLSEGMENTMATRIX")?) };
    let draw_segment: extern "C" fn(&mut Gpi<'_>, &SegmentStore<'_>, i32) -> i32 =
        unsafe { core::mem::transmute(entry(21, b"GPIDRAWSEGMENT")?) };
    let pick_chain: PickChain = unsafe { core::mem::transmute(entry(36, b"GPICORRELATECHAIN")?) };
    let pick_from: PickFrom = unsafe { core::mem::transmute(entry(37, b"GPICORRELATEFROM")?) };
    let pick_segment: PickSegment = unsafe { core::mem::transmute(entry(38, b"GPICORRELATESEGMENT")?) };
    let pick_data: extern "C" fn(&Gpi<'_>, i32, Option<&mut dcpu32_gpi::PickData>) -> i32 =
        unsafe { core::mem::transmute(entry(40, b"GPIQUERYPICKDATA")?) };
    let stack_format: unsafe extern "C" fn(&Gpi<'_>, i32, u16, *mut u8, Option<&mut u32>) -> i32 =
        unsafe { core::mem::transmute(entry(41, b"GPIQUERYSTACKFORMAT0")?) };
    let get_data: NativeGetData = unsafe { core::mem::transmute(entry(28, b"GPIGETDATA")?) };
    let shift = [1 << 16, 0, 0, 0, 1 << 16, 0, 162, 12];
    let mut scale = MatrixLf::IDENTITY.0;
    scale[0] = 2 << 16;
    let mut actual = [-1; 9];
    if unsafe { set(segments, 1, 0, core::ptr::null(), 0) } != 1
        || unsafe { query(segments, 1, 7, actual.as_mut_ptr()) } != 1
        || actual[..7] != MatrixLf::IDENTITY.0[..7] || actual[7..] != [-1, -1]
        || unsafe { set(segments, 1, 1, core::ptr::null(), 0) } != 0
        || unsafe { set(segments, 1, 8, shift.as_ptr(), -1) } != 0
        || unsafe { query(segments, 1, 10, core::ptr::null_mut()) } != 0
        || unsafe { set(segments, 1, 1, scale.as_ptr(), 0) } != 1
        || unsafe { set(segments, 1, 8, shift.as_ptr(), 1) } != 1
        || unsafe { query(segments, 1, 9, actual.as_mut_ptr()) } != 1
        || actual != [2 << 16, 0, 0, 0, 1 << 16, 0, 162, 12, 1]
        || unsafe { set(segments, 1, 1, scale.as_ptr(), 0) } != 1
        || unsafe { set(segments, 1, 8, shift.as_ptr(), 2) } != 1
        || unsafe { query(segments, 1, 9, actual.as_mut_ptr()) } != 1
        || actual != [2 << 16, 0, 0, 0, 1 << 16, 0, 324, 12, 1]
        || unsafe { set(segments, 1, 8, shift.as_ptr(), 0) } != 1
    {
        return None;
    }

    let saved = ps.save().ok()?;
    let pick = Point::new(163, 13);
    let original = ps.pel_at(pick).ok()?;
    ps.set_mix(MixMode::Xor).ok()?;
    ps.set_model_transform(&scale, MatrixMode::Replace).ok()?;
    segments.set_segment_attr(1, SegmentAttr::Chained, true).ok()?;
    if unsafe { call(ps, segments, 1, 0, core::ptr::null(), 0) } != 0
        || ps.model_transform() != MatrixLf(scale) || ps.pel_at(pick).ok()? != original
    {
        return None;
    }
    segments.set_segment_attr(1, SegmentAttr::Chained, false).ok()?;
    if unsafe { call(ps, segments, 99, 0, core::ptr::null(), 0) } != 0
        || ps.model_transform() != MatrixLf(scale)
        || unsafe { call(ps, segments, 1, 0, core::ptr::null(), 0) } != 1
        || ps.model_transform() != MatrixLf(scale)
    {
        return None;
    }
    ps.set_model_transform(&[], MatrixMode::Replace).ok()?;
    if ps.pel_at(pick).ok()? == original
        || unsafe { call(ps, segments, 1, 0, core::ptr::null(), 0) } != 1
    {
        return None;
    }
    ps.restore(saved).ok()?;
    if ps.pel_at(pick).ok()? != original { return None; }
    let saved = ps.save().ok()?;
    ps.set_pick_aperture_size(2, Some(Point::new(1, 1))).ok()?;
    ps.set_pick_aperture_position(pick).ok()?;
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_DISPLAY, 0).ok()?;
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_CORRELATE, 1).ok()?;
    let pick_count = ps.query_pick_count().ok()?;
    if unsafe { call(ps, segments, 1, 0, core::ptr::null(), 0) } != 2
        || ps.query_pick_count().ok()? != pick_count || ps.pel_at(pick).ok()? != original
    {
        return None;
    }
    ps.set_pick_aperture_position(Point::new(40, 40)).ok()?;
    if unsafe { call(ps, segments, 1, 0, core::ptr::null(), 0) } != 1
        || ps.query_pick_count().ok()? != pick_count
    {
        return None;
    }
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_CORRELATE, 0).ok()?;
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_DISPLAY, 1).ok()?;
    ps.restore(saved).ok()?;
    let saved = ps.save().ok()?;
    let implicit_line = 725;
    segments.open(implicit_line).ok()?;
    segments.record(Element::Line(Point::new(32, 15))).ok()?;
    segments.close().ok()?;
    segments.set_segment_attr(implicit_line, SegmentAttr::Chained, false).ok()?;
    let caller = Point::new(12, 15);
    ps.set_position(caller).ok()?;
    ps.reset_boundary_data().ok()?;
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_BOUNDARY, 1).ok()?;
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_DISPLAY, 0).ok()?;
    if unsafe { call(ps, segments, implicit_line as i32, 0, core::ptr::null(), 0) } != 1
        || ps.position() != caller || ps.query_boundary_data().ok()? != dcpu32_gpi::Rect::new(0, 0, 32, 15)
    {
        return None;
    }
    ps.reset_boundary_data().ok()?;
    if draw_segment(ps, segments, implicit_line as i32) != 1 || ps.position() != Point::new(32, 15)
        || ps.query_boundary_data().ok()? != dcpu32_gpi::Rect::new(12, 15, 32, 15)
    {
        return None;
    }
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_BOUNDARY, 0).ok()?;
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_DISPLAY, 1).ok()?;
    segments.delete_segment(implicit_line).ok()?;
    ps.restore(saved).ok()?;
    let saved = ps.save().ok()?;
    ps.set_mix(MixMode::Xor).ok()?;
    let parent = 724;
    segments.set_segment_attr(1, SegmentAttr::Chained, true).ok()?;
    segments.open(parent as u32).ok()?;
    if unsafe { call(ps, segments, 1, 0, core::ptr::null(), 1) } != 1
        || segments.element_pointer() != 1 || ps.pel_at(pick).ok()? != original
    {
        return None;
    }
    segments.close().ok()?;
    let mut rejected_hits = [[-1; 2]];
    if draw_segment(ps, segments, parent) != 0
        || unsafe { pick_segment(ps, segments, parent, 1, Some(&pick), 1, 1, rejected_hits.as_mut_ptr()) } != -1
        || rejected_hits != [[-1; 2]] || ps.pel_at(pick).ok()? != original
    {
        return None;
    }
    segments.set_segment_attr(1, SegmentAttr::Chained, false).ok()?;
    segments.set_segment_attr(parent as u32, SegmentAttr::Chained, true).ok()?;
    let mut encoded = [0; 48];
    let mut offset = 0;
    if unsafe { get_data(segments, parent, Some(&mut offset), 0, 48, encoded.as_mut_ptr()) } != 48
        || offset != 48 || encoded[..12] != [0xd2, 4, 7, 0, 0, 0, 0x64, 28, 0, 1, 0xcc, 0x0c]
        || encoded[36..] != [0x07, 6, 0, 0, 1, 0, 0, 0, 0x3f, 0, 0x49, 0]
    {
        return None;
    }
    let mut hits = [[-1; 2]; 3];
    let mut data = dcpu32_gpi::PickData::default();
    let mut stack = [0xff; 7];
    let mut depth = 0;
    if unsafe { pick_segment(ps, segments, parent, 1, Some(&pick), 1, 3, hits.as_mut_ptr()) } != 1
        || hits != [[1, 57], [parent, 0], [0, 0]]
        || pick_data(ps, 1, Some(&mut data)) != 1
        || data.segment != 1 || data.tag != 57 || data.depth != 1
        || unsafe { stack_format(ps, 1, 1, stack.as_mut_ptr(), Some(&mut depth)) } != 2 || depth != 1
        || stack[1] != 0xff
        || unsafe { stack_format(ps, 1, 6, stack.as_mut_ptr(), Some(&mut depth)) } != 1
        || stack != [6, 0, 0, 0, 0, 0, 0xff]
        || unsafe { stack_format(ps, 2, 6, stack.as_mut_ptr(), Some(&mut depth)) } != 0
        || stack != [6, 0, 0, 0, 0, 0, 0xff]
        || unsafe { pick_from(ps, segments, parent, parent, 1, Some(&pick), 1, 1, hits.as_mut_ptr()) } != 1
        || hits[0] != [1, 57]
        || unsafe { pick_chain(ps, segments, 1, Some(&pick), 1, 0, hits.as_mut_ptr()) } != -1
        || unsafe { pick_chain(ps, segments, 1, Some(&pick), 1, 1, hits.as_mut_ptr()) } < 1
        || ps.pel_at(pick).ok()? != original
    {
        return None;
    }
    segments.open(1).ok()?;
    if unsafe { call(ps, segments, parent, 0, core::ptr::null(), 1) } != 0
        || segments.element_pointer() != 0
    {
        return None;
    }
    segments.close().ok()?;
    segments.set_segment_attr(parent as u32, SegmentAttr::Chained, false).ok()?;
    if unsafe { call(ps, segments, parent, 0, core::ptr::null(), 1) } != 1
        || ps.pel_at(pick).ok()? == original
        || unsafe { call(ps, segments, parent, 0, core::ptr::null(), 1) } != 1
    {
        return None;
    }
    segments.delete_segment(parent as u32).ok()?;
    ps.restore(saved).ok()?;
    (ps.pel_at(pick).ok()? == original).then_some(())
}

#[inline(never)]
fn check_pick_setup(
    gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>,
) -> Option<()> {
    let entry = |ordinal, name: &[u8]| {
        let address = gpi.entry_by_ordinal(ordinal)?;
        (Some(address) == gpi.entry(name)).then_some(address)
    };
    type QueryPoint = extern "C" fn(&Gpi<'_>, Option<&mut Point>) -> i32;
    type Pick = unsafe extern "C" fn(
        &mut Gpi<'_>, &SegmentStore<'_>, i32, i32, Option<&Point>, i32, i32, *mut [i32; 2],
    ) -> i32;
    let set_size: extern "C" fn(&mut Gpi<'_>, i32, Option<&Point>) -> i32 =
        unsafe { core::mem::transmute(entry(30, b"GPISETPICKAPERTURESIZE")?) };
    let query_size: QueryPoint =
        unsafe { core::mem::transmute(entry(31, b"GPIQUERYPICKAPERTURESIZE")?) };
    let set_position: extern "C" fn(&mut Gpi<'_>, Option<&Point>) -> i32 =
        unsafe { core::mem::transmute(entry(32, b"GPISETPICKAPERTUREPOSITION")?) };
    let query_position: QueryPoint =
        unsafe { core::mem::transmute(entry(33, b"GPIQUERYPICKAPERTUREPOSITION")?) };
    let set_tag: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, i32) -> i32 =
        unsafe { core::mem::transmute(entry(34, b"GPISETTAG")?) };
    let query_tag: extern "C" fn(&Gpi<'_>, &SegmentStore<'_>, Option<&mut i32>) -> i32 =
        unsafe { core::mem::transmute(entry(35, b"GPIQUERYTAG")?) };
    let query_marker_set: extern "C" fn(&Gpi<'_>, &SegmentStore<'_>) -> i32 =
        unsafe { core::mem::transmute(entry(194, b"GPIQUERYMARKERSET")?) };
    let pick: Pick = unsafe { core::mem::transmute(entry(38, b"GPICORRELATESEGMENT")?) };

    let saved = ps.save().ok()?;
    let stored_center = Point::new(161, 13);
    let center = Point::new(162, 13);
    let pel = Point::new(163, 13);
    let original = ps.pel_at(pel).ok()?;
    let mut tag = 0;
    if set_tag(ps, segments, -17) != 1
        || query_tag(ps, segments, Some(&mut tag)) != 1 || tag != -17
        || query_tag(ps, segments, None) != 0
    {
        return None;
    }
    let id = 725;
    segments.open(id as u32).ok()?;
    if set_tag(ps, segments, -42) != 1
        || query_tag(ps, segments, Some(&mut tag)) != 0 || tag != -17
        || query_marker_set(ps, segments) != -1
    {
        return None;
    }
    segments.record(Element::Pel(pel)).ok()?;
    segments.close().ok()?;
    let small = Point::new(1, 1);
    let wide = Point::new(3, 3);
    let mut actual = Point::default();
    let mut hits = [[-1; 2]];
    if set_position(ps, Some(&stored_center)) != 1 || set_position(ps, None) != 0
        || set_size(ps, 0, None) != 1
        || set_size(ps, 2, Some(&small)) != 1 || set_size(ps, 2, None) != 0
        || query_size(ps, Some(&mut actual)) != 1 || actual != small
        || unsafe { pick(ps, segments, id, 1, Some(&center), 1, 1, hits.as_mut_ptr()) } != 0
        || hits != [[-1, -1]]
        || set_size(ps, 2, Some(&wide)) != 1
        || unsafe { pick(ps, segments, id, 1, Some(&center), 1, 1, hits.as_mut_ptr()) } != 1
        || hits != [[id, -42]]
        || query_position(ps, Some(&mut actual)) != 1 || actual != stored_center
        || ps.pel_at(pel).ok()? != original
    {
        return None;
    }
    segments.delete_segment(id as u32).ok()?;
    ps.restore(saved).ok()?;
    Some(())
}

#[inline(never)]
fn check_color_queries(
    gpi: &gpi_files::NativeModule<'_>, gre: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'_>,
) -> Option<()> {
    use dcpu32_gpi::color::{INDEX, REALIZABLE};
    let entry = |ordinal, name: &[u8]| {
        let address = gpi.entry_by_ordinal(ordinal)?;
        (Some(address) == gpi.entry(name)).then_some(address)
    };
    type QueryData = unsafe extern "C" fn(&Gpi<'_>, i32, *mut i32) -> i32;
    type QueryColor = extern "C" fn(&Gpi<'_>, u32, i32) -> i32;
    type QueryTable = unsafe extern "C" fn(&Gpi<'_>, u32, i32, i32, *mut i32) -> i32;
    type CreateTable = unsafe extern "C" fn(&mut Gpi<'_>, u32, i32, i32, i32, *const i32) -> i32;
    type Realize = extern "C" fn(&mut Gpi<'_>) -> i32;
    type Engine = unsafe extern "C" fn(*mut (), *mut (), i32, u32, u32) -> i32;
    let create: CreateTable = unsafe { core::mem::transmute(entry(99, b"GPICREATELOGCOLORTABLE")?) };
    let realize: Realize = unsafe { core::mem::transmute(entry(100, b"GPIREALIZECOLORTABLE")?) };
    let unrealize: Realize = unsafe { core::mem::transmute(entry(101, b"GPIUNREALIZECOLORTABLE")?) };
    let query_data: QueryData = unsafe { core::mem::transmute(entry(102, b"GPIQUERYCOLORDATA")?) };
    let logical: QueryTable = unsafe { core::mem::transmute(entry(103, b"GPIQUERYLOGCOLORTABLE")?) };
    let physical: QueryTable = unsafe { core::mem::transmute(entry(104, b"GPIQUERYREALCOLORS")?) };
    let nearest: QueryColor = unsafe { core::mem::transmute(entry(105, b"GPIQUERYNEARESTCOLOR")?) };
    let index: QueryColor = unsafe { core::mem::transmute(entry(106, b"GPIQUERYCOLORINDEX")?) };
    let rgb: QueryColor = unsafe { core::mem::transmute(entry(107, b"GPIQUERYRGBCOLOR")?) };
    let engine = gre.entry_by_ordinal(15)?;
    if Some(engine) != gre.entry(b"GREENTRY5") {
        return None;
    }
    let engine: Engine = unsafe { core::mem::transmute(engine) };
    let colors = [30, 0xf0f0f0, 32, 1];
    if unsafe { create(ps, REALIZABLE, 1, 0, 4, colors.as_ptr()) } != 1
        || unsafe { create(ps, 0, 1, 0, 3, colors.as_ptr()) } != 0
        || realize(ps) != 0 || unrealize(ps) != 0
    {
        return None;
    }
    let handle = core::ptr::from_ref(ps).cast_mut().cast();
    let mut data = [-7; 3];
    let mut table = [-7; 6];
    if unsafe { query_data(ps, 2, data.as_mut_ptr()) } != 1 || data != [1, 0, -7]
        || unsafe { query_data(ps, 4, data.as_mut_ptr()) } != 0 || data != [1, 0, -7]
        || unsafe { query_data(ps, 3, core::ptr::null_mut()) } != 0
        || unsafe {
            engine(handle, data.as_mut_ptr().cast(), 3, 0, dcpu32_gpi::pmgre::QUERY_COLOR_DATA)
        } != 1 || data != [1, 0, 32]
        || unsafe { logical(ps, INDEX, 30, 3, table.as_mut_ptr()) } != -1 || table != [-7; 6]
        || unsafe { logical(ps, 0, 30, 3, table.as_mut_ptr()) } != 3
        || table != [0xf0f0f0, -1, 1, -7, -7, -7]
        || unsafe { logical(ps, INDEX, 30, 6, table.as_mut_ptr()) } != 4
        || table != [30, 0xf0f0f0, 32, 1, -7, -7]
        || unsafe { physical(ps, INDEX, 1, 4, table.as_mut_ptr()) } != 2
        || table != [7, 0xffffff, 32, 1, -7, -7]
        || nearest(ps, 0, 0xf0f0f0) != 0xffffff
        || index(ps, 0, 0xf0f0f0) != 7
        || rgb(ps, 0, 30) != 0xffffff
        || rgb(ps, 0, 31) != -1
        || nearest(ps, 0, -1) != -1
        || index(ps, 2, 0) != -1
    {
        return None;
    }
    Some(())
}

#[inline(never)]
fn check_metafile_colors(
    gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>,
) -> Option<()> {
    use dcpu32_gpi::color::ColorFormat;
    use dcpu32_gpi::metafile::{LogicalColorTableInfo, Metafile, PlayMetafile};
    let address = gpi.entry_by_ordinal(269)?;
    if Some(address) != gpi.entry(b"MTGETLCT") { return None; }
    let query: unsafe extern "C" fn(&Option<Metafile<'_>>, &mut LogicalColorTableInfo, u16, *mut i32) -> i32 =
        unsafe { core::mem::transmute(address) };
    let mut bytes = [
        0, 8, 0xd3, 0xa8, 0xa8, 0, 0, 0,
        0, 41, 0xd3, 0xb0, 0x77, 0, 0, 0,
        0, 0, 0,
        15, 1, 0, 1, 0, 0, 30, 8, 8, 8, 4, 0, 0xca, 0xfe, 0xd1,
        15, 1, 0, 1, 0, 0, 32, 8, 8, 8, 4, 0, 0x12, 0x34, 0x56,
        0, 8, 0xd3, 0xa9, 0xa8, 0, 0, 0,
    ];
    let mut metafile = Some(Metafile::load(&mut bytes).ok()?);
    let mut info = LogicalColorTableInfo::default();
    let mut table = [-1; 4];
    if unsafe { query(&metafile, &mut info, 12, table.as_mut_ptr()) } != 1
        || info.options != 0 || info.format != ColorFormat::Indexed as i32 || info.values_written != 2
        || table != [30, 0xcafed1, -1, -1]
        || unsafe { query(&metafile, &mut info, 16, table.as_mut_ptr()) } != 1
        || info.values_written != 4 || table != [30, 0xcafed1, 32, 0x123456]
    {
        return None;
    }

    let create: unsafe extern "C" fn(&mut Gpi<'_>, u32, i32, i32, i32, *const i32) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(99)?) };
    let saved = ps.save().ok()?;
    let status = unsafe { create(ps, info.options, info.format, 0, info.values_written as i32, table.as_ptr()) };
    let mut logical = [0; 4];
    let queried = ps.query_log_color_table(dcpu32_gpi::color::INDEX, 30, &mut logical).ok();
    ps.restore(saved).ok()?;
    if status != 1 || queried != Some(4) || logical != table { return None; }

    let play: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, &Option<Metafile<'_>>, &mut PlayMetafile<'_, '_>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(237)?) };
    let saved = ps.save().ok()?;
    let mut request = PlayMetafile {
        printer: None, options: &[0, 0, 0, 0, 0, 0, 3, 2],
        renumbered_segments: None, description: &mut [], scratch: &mut [],
    };
    let status = play(ps, segments, &metafile, &mut request);
    let queried = ps.query_log_color_table(dcpu32_gpi::color::INDEX, 30, &mut logical).ok();
    ps.restore(saved).ok()?;
    if status != 1 || queried != Some(4) || logical != table { return None; }

    metafile.as_mut()?.set_bits(19, &[0xff]).ok()?;
    if unsafe { query(&metafile, &mut info, 16, table.as_mut_ptr()) } != 0
        || info != LogicalColorTableInfo::default() || table != [30, 0xcafed1, 32, 0x123456]
    {
        return None;
    }
    metafile.as_mut()?.set_bits(18, &[1]).ok()?;
    if unsafe { query(&metafile, &mut info, 0, core::ptr::null_mut()) } != 1
        || info != LogicalColorTableInfo::default()
    {
        return None;
    }

    let mut bytes = [
        0, 8, 0xd3, 0xa8, 0xa8, 0, 0, 0,
        0, 21, 0xd3, 0xb0, 0x77, 0, 0, 0,
        0, 0, 0,
        10, 2, 0, 1, 0, 0, 0, 8, 8, 8,
        0, 8, 0xd3, 0xa9, 0xa8, 0, 0, 0,
    ];
    let metafile = Some(Metafile::load(&mut bytes).ok()?);
    (unsafe { query(&metafile, &mut info, 0, core::ptr::null_mut()) } == 1
        && info.format == ColorFormat::Rgb as i32 && info.values_written == 0).then_some(())
}

#[inline(never)]
fn check_metafile_reset(
    gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>,
) -> Option<()> {
    use dcpu32_gpi::device::PU_LOMETRIC;
    use dcpu32_gpi::metafile::{Metafile, PlayMetafile};
    let play: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, &Option<Metafile<'_>>, &mut PlayMetafile<'_, '_>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(237)?) };
    let mut bytes = [
        0, 8, 0xd3, 0xa8, 0xa8, 0, 0, 0,
        0, 32, 0xd3, 0xa6, 0xbb, 0, 0, 0,
        0xf6, 22, 0x40, 0, 4, 1,
        0x03, 0xe8, 0x03, 0xe8, 0x03, 0xe8,
        0, 0, 0x04, 0xb0, 0, 0, 0x02, 0xbc, 0, 0, 0, 0,
        0, 8, 0xd3, 0xa9, 0xa8, 0, 0, 0,
    ];
    let metafile = Some(Metafile::load(&mut bytes).ok()?);
    segments.open(301).ok()?;
    segments.close().ok()?;
    ps.set_tag(71).ok()?;
    let mut request = PlayMetafile {
        printer: None, options: &[0, 0, 0, 0, 2, 2], renumbered_segments: None, description: &mut [], scratch: &mut [],
    };
    let mut size = Point::default();
    (play(ps, segments, &metafile, &mut request) == 1
        && ps.query_ps(&mut size).ok()? & 0xfc == PU_LOMETRIC
        && size == Point::new(1200, 700)
        && ps.page_viewport() == dcpu32_gpi::Rect::new(0, 0, 360, 174)
        && ps.tag() == 0 && segments.element_count(301).is_err()).then_some(())
}

#[inline(never)]
fn check_metafile_retention(
    gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'_>, segments: &mut SegmentStore<'static>,
) -> Option<()> {
    use dcpu32_gpi::metafile::{Metafile, PlayMetafile};
    let play: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, &Option<Metafile<'_>>, &mut PlayMetafile<'_, '_>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(237)?) };
    let delete: extern "C" fn(&mut Option<Metafile<'_>>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(239)?) };
    let draw: extern "C" fn(&mut Gpi<'_>, &SegmentStore<'_>, i32) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(21)?) };
    let mut bytes = [
        0, 8, 0xd3, 0xa8, 0xa8, 0, 0, 0,
        0, 8, 0xd3, 0xa8, 0xbb, 0, 0, 0,
        0, 17, 0xd3, 0xa6, 0xbb, 0, 0, 0, 0xf7, 7, 0xb0, 0, 0, 0x23, 1, 1, 4,
        0, (24 + RETAINED_METAFILE_ORDER_BYTES) as u8, 0xd3, 0xee, 0xbb, 0, 0, 0,
        0x70, 0x0e, 0, 0, 0, 199, 0x51, 0, 0, RETAINED_METAFILE_ORDER_BYTES as u8, 0, 0, 0, 0, 0, 0,
        0x0a, 9,
        // GpiPop discards both unavailable color indices before drawing.
        0x66, 2, 0xff, 2,
        0xe7, 4, 0, 0xff, 2, 0,
        0x3f, 0,
        0x3f, 0,
        0x21, 4, 120, 0, 100, 0,
        0x81, 4, 140, 0, 100, 0,
        0, 8, 0xd3, 0xa9, 0xbb, 0, 0, 0,
        0, 8, 0xd3, 0xa9, 0xa8, 0, 0, 0,
    ];
    let mut metafile = Some(Metafile::load(&mut bytes).ok()?);
    segments.provide_metafile_storage(unsafe { &mut *core::ptr::addr_of_mut!(RETAINED_METAFILE_BYTES) });
    segments.set_draw_mode(DrawMode::Retain).ok()?;
    let mut request = PlayMetafile {
        printer: None, options: &[],
        renumbered_segments: None,
        description: &mut [],
        scratch: &mut [0; 16 + RETAINED_METAFILE_ORDER_BYTES],
    };
    let probe = Point::new(130, 100);
    if ps.pel_at(probe) != Ok(Rgb::BLACK)
        || play(ps, segments, &metafile, &mut request) != 1
        || ps.pel_at(probe) != Ok(Rgb::BLACK)
        || delete(&mut metafile) != 1
    {
        return None;
    }
    bytes.fill(0);
    (draw(ps, segments, 199) == 1 && ps.pel_at(probe) == Ok(Rgb::WHITE)).then_some(())
}

#[inline(never)]
fn check_metafile_fonts(gpi: &gpi_files::NativeModule<'_>) -> Option<()> {
    use dcpu32_gpi::logical_font::FontAttrs;
    use dcpu32_gpi::metafile::{Metafile, MetafileFont, MetafileFonts};
    let first = gpi.entry_by_ordinal(272)?;
    let next = gpi.entry_by_ordinal(276)?;
    if Some(first) != gpi.entry(b"MTGETFIRSTFONT") || Some(next) != gpi.entry(b"MTGETNEXTFONT") {
        return None;
    }
    let first: for<'a> extern "C" fn(
        &'a Option<Metafile<'_>>, &mut MetafileFonts<'a>, &mut MetafileFont, &mut u16,
    ) -> i32 = unsafe { core::mem::transmute(first) };
    let next: extern "C" fn(&mut MetafileFonts<'_>, &mut MetafileFont, &mut u16) -> i32 =
        unsafe { core::mem::transmute(next) };
    let mut bytes = [0; 8 + 83 + 8 + 83 + 8];
    bytes[..5].copy_from_slice(&[0, 8, 0xd3, 0xa8, 0xa8]);
    bytes[91..96].copy_from_slice(&[0, 8, 0xd3, 0xee, 0xee]);
    bytes[182..187].copy_from_slice(&[0, 8, 0xd3, 0xa9, 0xa8]);
    for (offset, id, name, face, cp, registry) in [
        (8, 14, b"COURIER ", b"Courier".as_slice(), 850u16, 0x8002u16),
        (99, 28, b"SYSTEM  ", b"System".as_slice(), 437, 0),
    ] {
        let field = &mut bytes[offset..offset + 83];
        field[..5].copy_from_slice(&[0, 83, 0xd3, 0xab, 0x8a]);
        field[14..22].copy_from_slice(name);
        field[25] = id;
        let details = &mut field[26..];
        details[19..19 + face.len()].copy_from_slice(face);
        details[2] = 6;
        details[4..8].copy_from_slice(&[1, 2, 0, 8]);
        details[8] = 0xc8;
        details[9] = 9;
        details[12] = 3;
        details[51..53].copy_from_slice(&registry.to_be_bytes());
        details[53..55].copy_from_slice(&cp.to_be_bytes());
        details[56] = 2;
    }
    let metafile = Some(Metafile::load(&mut bytes).ok()?);
    let mut reader = MetafileFonts::default();
    let mut font = MetafileFont { name: [0; 8], local_id: 0, attributes: [0; 58] };
    let mut found = 0;
    if first(&metafile, &mut reader, &mut font, &mut found) != 1
        || found != 1 || font.name != *b"COURIER " || font.local_id != 14
    {
        return None;
    }
    let attrs = FontAttrs::parse(&font.attributes).ok()?;
    if attrs.face != b"Courier" || attrs.code_page != 850 || attrs.registry != 0x8002
        || attrs.match_id != 0xffff8002 || attrs.selection != 0x33
        || attrs.height != 258 || attrs.width != 8 || attrs.font_type != 9 || attrs.font_use != 2
        || font.attributes[54..56] != [3, 0]
        || next(&mut reader, &mut font, &mut found) != 1
        || found != 1 || font.name != *b"SYSTEM  " || font.local_id != 28
        || FontAttrs::parse(&font.attributes).ok()?.code_page != 437
    {
        return None;
    }
    let last = font;
    if next(&mut reader, &mut font, &mut found) != 1 || found != 0 || font != last {
        return None;
    }
    let mut truncated = [
        0, 8, 0xd3, 0xa8, 0xa8, 0, 0, 0,
        0, 8, 0xd3, 0xab, 0x8a, 0, 0, 0,
        0, 8, 0xd3, 0xa9, 0xa8, 0, 0, 0,
    ];
    let truncated = Some(Metafile::load(&mut truncated).ok()?);
    (first(&truncated, &mut reader, &mut font, &mut found) == 0 && found == 0 && font == last)
        .then_some(())
}

#[inline(never)]
fn check_metafile_graphics_data(gpi: &gpi_files::NativeModule<'_>) -> Option<()> {
    use dcpu32_gpi::metafile::{GraphicsDataReader, Metafile};
    let first = gpi.entry_by_ordinal(275)?;
    let next = gpi.entry_by_ordinal(277)?;
    if Some(first) != gpi.entry(b"MTGETFIRSTGRAPHICSDATA")
        || Some(next) != gpi.entry(b"MTGETNEXTGRAPHICSDATA")
    {
        return None;
    }
    let first: for<'a> unsafe extern "C" fn(
        &'a Option<Metafile<'_>>, &mut GraphicsDataReader<'a>, *mut u8, u16, &mut u16,
    ) -> i32 = unsafe { core::mem::transmute(first) };
    let next: unsafe extern "C" fn(
        &mut GraphicsDataReader<'_>, *mut u8, u16, &mut u16, &mut u16,
    ) -> i32 = unsafe { core::mem::transmute(next) };
    let mut bytes = [
        0, 8, 0xd3, 0xa8, 0xa8, 0, 0, 0,
        0, 8, 0xd3, 0xa8, 0xbb, 0, 0, 0,
        0, 11, 0xd3, 0xee, 0xbb, 0, 0, 0, 1, 2, 3,
        0, 8, 0xd3, 0xee, 0xbb, 0, 0, 0,
        0, 10, 0xd3, 0xee, 0xbb, 0, 0, 0, 4, 5,
        0, 8, 0xd3, 0xa9, 0xbb, 0, 0, 0,
        0, 8, 0xd3, 0xa8, 0xbb, 0, 0, 0,
        0, 9, 0xd3, 0xee, 0xbb, 0, 0, 0, 9,
        0, 8, 0xd3, 0xa9, 0xbb, 0, 0, 0,
        0, 8, 0xd3, 0xa9, 0xa8, 0, 0, 0,
    ];
    let metafile = Some(Metafile::load(&mut bytes).ok()?);
    let mut reader = GraphicsDataReader::default();
    let mut data = [0xff; 4];
    let mut count = 0xff;
    if unsafe { first(&metafile, &mut reader, data.as_mut_ptr(), 2, &mut count) } != 1
        || count != 2 || data != [1, 2, 0xff, 0xff]
    {
        return None;
    }
    let mut found = 0xff;
    if unsafe { next(&mut reader, data.as_mut_ptr(), 4, &mut count, &mut found) } != 1
        || found != 1 || count != 1 || data[0] != 3
        || unsafe { next(&mut reader, core::ptr::null_mut(), 0, &mut count, &mut found) } != 1
        || found != 1 || count != 0
        || unsafe { next(&mut reader, data.as_mut_ptr(), 4, &mut count, &mut found) } != 1
        || found != 1 || count != 2 || data != [4, 5, 0xff, 0xff]
        || unsafe { next(&mut reader, data.as_mut_ptr(), 4, &mut count, &mut found) } != 1
        || found != 0 || count != 2 || data != [4, 5, 0xff, 0xff]
    {
        return None;
    }
    let mut empty_bytes = [
        0, 8, 0xd3, 0xa8, 0xa8, 0, 0, 0,
        0, 8, 0xd3, 0xa9, 0xa8, 0, 0, 0,
    ];
    let empty = Some(Metafile::load(&mut empty_bytes).ok()?);
    if unsafe { first(&empty, &mut reader, data.as_mut_ptr(), 4, &mut count) } != 1
        || count != 0 || data != [4, 5, 0xff, 0xff]
    {
        return None;
    }
    Some(())
}

#[inline(never)]
fn check_segment_window(gpi: &gpi_files::NativeModule<'_>) -> Option<()> {
    use dcpu32_gpi::segments::SegmentWindow;
    let open = gpi.entry_by_ordinal(264)?;
    let advance = gpi.entry_by_ordinal(273)?;
    if Some(open) != gpi.entry(b"SEGSGWOPENSEGMENTWINDOW")
        || Some(advance) != gpi.entry(b"SEGSGWNEWPARTDATA")
    {
        return None;
    }
    let open: for<'a> extern "C" fn(&mut Option<SegmentWindow<'a>>, &'a [&'a [u8]], u16, u16) -> i32 =
        unsafe { core::mem::transmute(open) };
    let advance: extern "C" fn(&mut Option<SegmentWindow<'_>>) -> i32 = unsafe { core::mem::transmute(advance) };
    let parts: [&[u8]; 3] = [b"abc", b"", b"de"];
    let mut slot = None;
    if advance(&mut slot) != 0 || open(&mut slot, &parts, 2, 0xffff) != 1 {
        return None;
    }
    let window = slot.as_ref()?;
    if window.kind() != 2 || window.flags() != 1 || window.offset() != 0
        || window.remaining() != 5 || window.current() != b"abc" || window.is_last()
        || advance(&mut slot) != 1
    {
        return None;
    }
    let window = slot.as_ref()?;
    if window.offset() != 3 || window.remaining() != 2 || !window.current().is_empty()
        || window.is_last() || advance(&mut slot) != 1 || advance(&mut slot) != 0
        || open(&mut slot, &[], 0, 0) != 0
    {
        return None;
    }
    let window = slot.as_ref()?;
    (window.is_last() && window.offset() == 3 && window.remaining() == 2 && window.current() == b"de")
        .then_some(())
}

#[inline(never)]
fn check_gdd(
    gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>,
) -> Option<()> {
    use dcpu32_gpi::device::{GPIF_LONG, GPIF_SHORT, PU_LOENGLISH, PU_TWIPS};
    use dcpu32_gpi::metafile::{GraphicsDescriptorInfo, Metafile, PlayMetafile};
    let address = gpi.entry_by_ordinal(270)?;
    if Some(address) != gpi.entry(b"MTGETGDDINFO") { return None; }
    let query: extern "C" fn(&Option<Metafile<'_>>, &mut GraphicsDescriptorInfo, &mut u16) -> i32 =
        unsafe { core::mem::transmute(address) };
    let mut info = GraphicsDescriptorInfo::default();
    let mut found = 0;
    for (width, x, y, resolution, geometry, options) in [
        (2, -513i32, 257i32, 1000i32, 5, GPIF_LONG | PU_LOENGLISH),
        (4, 67001, -84901, 14400, 4, GPIF_SHORT | PU_TWIPS),
    ] {
        let mut bytes = [0; 128];
        bytes[..5].copy_from_slice(&[0, 8, 0xd3, 0xa8, 0xa8]);
        let size = 6 + 9 * width;
        let defaults = 16 + size;
        let end = defaults + 9 + 30 + 8;
        bytes[8..13].copy_from_slice(&[0, (end - 8) as u8, 0xd3, 0xa6, 0xbb]);
        bytes[16..22].copy_from_slice(&[0xf6, (size - 2) as u8, 0x40, 0, (width / 2 + 3) as u8, 0]);
        for (index, value) in [(0, resolution), (4, x), (6, y)] {
            let start = 22 + index * width;
            bytes[start..start + width].copy_from_slice(&value.to_be_bytes()[4 - width..]);
        }
        bytes[defaults..defaults + 9].copy_from_slice(&[0x21, 7, 8, 0xe0, 0, 0x8f, 0, 5, geometry]);
        bytes[defaults + 9..defaults + 15].copy_from_slice(&[0x21, 28, 7, 0xcc, 0x0c, 0x8f]);
        bytes[defaults + 15..defaults + 39].fill(0x33);
        bytes[end - 8..end].copy_from_slice(&[0x21, 6, 0x0f, 0, 0, 0, if width == 2 { 0x40 } else { 0 }, 0]);
        bytes[end..end + 5].copy_from_slice(&[0, 8, 0xd3, 0xa9, 0xa8]);

        let mut metafile = Some(Metafile::load(&mut bytes[..end + 8]).ok()?);
        let expected = GraphicsDescriptorInfo {
            ps_options: options, upper_right: Point::new(x, y), viewing_transform: [0x33; 24],
            default_format_0f: u32::from(width == 4),
        };
        if query(&metafile, &mut info, &mut found) != 1 || found != 1 || info != expected {
            return None;
        }
        metafile.as_mut()?.set_bits(defaults + 1, &[0xff]).ok()?;
        if query(&metafile, &mut info, &mut found) != 0 || found != 1 || info != expected {
            return None;
        }
        metafile.as_mut()?.set_bits(11, &[0xee, 0xee]).ok()?;
        if query(&metafile, &mut info, &mut found) != 1 || found != 0 || info != expected {
            return None;
        }
    }
    let mut bytes = [
        0, 8, 0xd3, 0xa8, 0xa8, 0, 0, 0,
        0, 8, 0xd3, 0xa8, 0xbb, 0, 0, 0,
        0, 46, 0xd3, 0xa6, 0xbb, 0, 0, 0,
        0x21, 28, 0x07, 0xcc, 0x0c, 0x8f,
        0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 1, 0, 7, 0, 0, 0, 0, 0, 0, 0,
        0x21, 6, 0x0f, 0x80, 0, 0x8f, 0x40, 0,
        0, 64, 0xd3, 0xee, 0xbb, 0, 0, 0,
        0x70, 0x0e, 0, 0, 0, 1, 0xd1, 0, 0, 20, 0, 0, 0, 0, 0, 0,
        0x21, 8, 2, 0, 0, 0, 1, 0, 0, 0,
        0x81, 8, 4, 0, 0, 0, 1, 0, 0, 0,
        0x70, 0x0e, 0, 0, 0, 2, 0x51, 0x80, 0, 4, 0, 0, 0, 0, 0, 0,
        0xfe, 0xff, 0xff, 0xff,
        0, 8, 0xd3, 0xa9, 0xbb, 0, 0, 0,
        0, 8, 0xd3, 0xa9, 0xa8, 0, 0, 0,
    ];
    let display_offset = bytes.windows(8).position(|p| p == [0x21, 6, 0x0f, 0x80, 0, 0x8f, 0x40, 0])? + 6;
    let mut metafile = Some(Metafile::load(&mut bytes).ok()?);
    let play: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, &Option<Metafile<'_>>, &mut PlayMetafile<'_, '_>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(237)?) };
    let saved = ps.save().ok()?;
    let display = ps.query_draw_control(dcpu32_gpi::DCTL_DISPLAY).ok()?;
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_DISPLAY, 1).ok()?;
    let mut scratch = [0; 56];
    let mut request = PlayMetafile {
        printer: None, options: &[0, 4], renumbered_segments: None, description: &mut [], scratch: &mut scratch,
    };
    let status = play(ps, segments, &metafile, &mut request);
    let view = ps.viewing_transform();
    let recorded_display = ps.query_draw_control(dcpu32_gpi::DCTL_DISPLAY).ok()?;
    metafile.as_mut()?.set_bits(display_offset, &[0]).ok()?;
    ps.set_foreground(-2).ok()?;
    let probe = Point::new(3, 1);
    let hidden_play = ps.pel_at(probe) == Ok(Rgb::BLACK)
        && play(ps, segments, &metafile, &mut request) == 1
        && ps.position() == Point::new(4, 1)
        && ps.pel_at(probe) == Ok(Rgb::BLACK)
        && ps.query_draw_control(dcpu32_gpi::DCTL_DISPLAY) == Ok(1);
    ps.restore(saved).ok()?;
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_DISPLAY, display).ok()?;
    (status == 1 && recorded_display == 0 && hidden_play
        && view.0 == [65536, 0, 0, 0, 65536, 0, 7, 0, 1]).then_some(())
}

#[inline(never)]
fn check_native_metafile_clip(
    gpi: &gpi_files::NativeModule<'_>, segments: &mut SegmentStore<'static>,
) -> Option<()> {
    use dcpu32_gpi::bitmap::BitmapInfo;
    use dcpu32_gpi::device::{DeviceOpen, NativeDc, NativeDevice, GPIA_ASSOC, OD_MEMORY, OD_METAFILE, PU_PELS};
    use dcpu32_gpi::metafile::{Metafile, PlayMetafile};
    use dcpu32_gpi::path::ClipPath;

    let clip = gpi.entry_by_ordinal(244)?;
    let play = gpi.entry_by_ordinal(237)?;
    let draw = gpi.entry_by_ordinal(21)?;
    if Some(clip) != gpi.entry(b"GPISETCLIPPATH") || Some(play) != gpi.entry(b"GPIPLAYMETAFILE")
        || Some(draw) != gpi.entry(b"GPIDRAWSEGMENT")
    {
        return None;
    }
    let clip: for<'a> extern "C" fn(&mut Gpi<'a>, i32, u32, Option<&'a mut ClipPath<'a>>) -> i32 =
        unsafe { core::mem::transmute(clip) };
    let play: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, &Option<Metafile<'_>>, &mut PlayMetafile<'_, '_>) -> i32 =
        unsafe { core::mem::transmute(play) };
    let draw: extern "C" fn(&mut Gpi<'_>, &SegmentStore<'_>, i32) -> i32 =
        unsafe { core::mem::transmute(draw) };
    let mut buffer = [0; 1024];
    let size = Point::new(12, 10);
    let mut state = presentation_storage();
    let dc = NativeDc::default();
    let mut device = NativeDevice::unopened(&dc, &mut state).ok()?;
    device.open(OD_METAFILE, &mut DeviceOpen { pixels: Some(&mut buffer), size, colors: &[] }).ok()?;
    let ps = device.create(size, GPIA_ASSOC | PU_PELS).ok()?;
    ps.begin_path(1).ok()?;
    ps.set_position(Point::new(3, 2)).ok()?;
    ps.line(Point::new(8, 2)).ok()?;
    ps.line(Point::new(8, 6)).ok()?;
    ps.line(Point::new(3, 6)).ok()?;
    ps.end_path().ok()?;
    if clip(ps, 1, 4, None) != 1 {
        return None;
    }
    let inside = Point::new(8, 6);
    let outside = Point::new(2, 1);
    ps.set_foreground(-2).ok()?;
    ps.set_pel_at(inside).ok()?;
    ps.set_pel_at(outside).ok()?;
    device.destroy(None).ok()?;
    device.close().ok()?;
    let mut met = Some(device.close_metafile().ok()?);

    let mut slots = [ClipPath::default(), ClipPath::default()];
    let mut caller_clip = ClipPath::default();
    let mut pixels = [0; 120];
    let mut bitmap_bytes = [0; 40];
    let mut bitmap_colors = [Rgb::BLACK, Rgb::WHITE];
    let mut replay_state = presentation_storage();
    let replay_dc = NativeDc::default();
    let mut replay_device = NativeDevice::unopened(&replay_dc, &mut replay_state).ok()?;
    replay_device.open(OD_MEMORY, &mut DeviceOpen {
        pixels: Some(&mut pixels), size, colors: &[Rgb::BLACK, Rgb::WHITE],
    }).ok()?;
    let replay = replay_device.create(size, GPIA_ASSOC | PU_PELS).ok()?;
    let format = BitmapInfo { width: 12, height: 10, bits: 1 };
    let mut bitmap = Some(replay.create_bitmap(format, None, &mut bitmap_bytes, &mut bitmap_colors).ok()?);
    replay.set_bitmap(&mut bitmap).ok()?;
    replay.begin_path(1).ok()?;
    replay.set_position(Point::new(1, 1)).ok()?;
    replay.line(Point::new(2, 1)).ok()?;
    replay.line(Point::new(2, 2)).ok()?;
    replay.line(Point::new(1, 2)).ok()?;
    replay.end_path().ok()?;
    if clip(replay, 1, 4, Some(&mut caller_clip)) != 1
        || replay.point_visible(inside) != Ok(false)
    {
        return None;
    }
    replay.provide_metafile_clip_storage(&mut slots);
    let mut request = PlayMetafile {
        printer: None, options: &[], renumbered_segments: None, description: &mut [], scratch: &mut [0; 256],
    };
    if play(replay, segments, &met, &mut request) != 1 {
        write_all(2, b"native MET clip playback failed\n").ok()?;
        return None;
    }
    if replay.pel_at(inside) != Ok(Rgb::WHITE) || replay.point_visible(outside) != Ok(false) {
        write_all(2, b"native MET clip coverage differs\n").ok()?;
        return None;
    }
    if clip(replay, 0, 0, None) != 1 || replay.pel_at(outside) != Ok(Rgb::BLACK) {
        return None;
    }

    let file = met.as_mut()?;
    let header = file.bytes().windows(6).position(|order| order == [0x70, 0x0e, 0, 0, 0, 0])?;
    let name = 198;
    file.set_bits(header + 5, &[name as u8]).ok()?;
    segments.provide_metafile_storage(unsafe { &mut *core::ptr::addr_of_mut!(RETAINED_METAFILE_CLIP_BYTES) });
    let mode = segments.draw_mode();
    segments.set_draw_mode(DrawMode::Retain).ok()?;
    replay.erase();
    if play(replay, segments, &met, &mut request) != 1 || replay.pel_at(inside) != Ok(Rgb::BLACK) {
        return None;
    }
    drop(met);
    if draw(replay, segments, name) != 1 || replay.pel_at(inside) != Ok(Rgb::WHITE)
        || replay.point_visible(outside) != Ok(false)
    {
        return None;
    }
    segments.delete_segment(name as u32).ok()?;
    segments.set_draw_mode(mode).ok()
}

#[inline(never)]
fn check_native_metafile(
    gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>,
) -> Option<()> {
    use core::ffi::c_char;
    use dcpu32_gpi::metafile::{GraphicsDescriptorInfo, Metafile, PlayMetafile};
    let entry = |ordinal, name: &[u8]| {
        let address = gpi.entry_by_ordinal(ordinal)?;
        (Some(address) == gpi.entry(name)).then_some(address)
    };
    type Load = for<'a> unsafe extern "C" fn(*const c_char, *mut u8, i32, &mut Option<Metafile<'a>>) -> i32;
    type Copy = for<'a> unsafe extern "C" fn(&Option<Metafile<'_>>, *mut u8, i32, &mut Option<Metafile<'a>>) -> i32;
    type Save = unsafe extern "C" fn(&mut Option<Metafile<'_>>, *const c_char) -> i32;
    type Query = unsafe extern "C" fn(&Option<Metafile<'_>>, i32, i32, *mut u8) -> i32;
    type Set = unsafe extern "C" fn(&mut Option<Metafile<'_>>, i32, i32, *const u8) -> i32;
    let load: Load = unsafe { core::mem::transmute(entry(235, b"GPILOADMETAFILE")?) };
    let copy: Copy = unsafe { core::mem::transmute(entry(236, b"GPICOPYMETAFILE")?) };
    let play: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, &Option<Metafile<'_>>, &mut PlayMetafile<'_, '_>) -> i32 =
        unsafe { core::mem::transmute(entry(237, b"GPIPLAYMETAFILE")?) };
    let save: Save = unsafe { core::mem::transmute(entry(238, b"GPISAVEMETAFILE")?) };
    let delete: extern "C" fn(&mut Option<Metafile<'_>>) -> i32 =
        unsafe { core::mem::transmute(entry(239, b"GPIDELETEMETAFILE")?) };
    let query: Query = unsafe { core::mem::transmute(entry(240, b"GPIQUERYMETAFILEBITS")?) };
    let set: Set = unsafe { core::mem::transmute(entry(241, b"GPISETMETAFILEBITS")?) };
    let length: extern "C" fn(&Option<Metafile<'_>>) -> i32 =
        unsafe { core::mem::transmute(entry(242, b"GPIQUERYMETAFILELENGTH")?) };
    let access: extern "C" fn(&Option<Metafile<'_>>) -> i32 =
        unsafe { core::mem::transmute(entry(280, b"GPIACCESSMETAFILE")?) };
    let start_read: extern "C" fn(Option<&Option<Metafile<'_>>>) -> *const () =
        unsafe { core::mem::transmute(entry(274, b"MTSTARTREADREQUEST")?) };
    let end_read: extern "C" fn(Option<&Option<Metafile<'_>>>) =
        unsafe { core::mem::transmute(entry(265, b"MTENDREADREQUEST")?) };
    let describe: unsafe extern "C" fn(&Option<Metafile<'_>>, *mut u8, &mut u16) -> i32 =
        unsafe { core::mem::transmute(entry(266, b"MTGETDESCRIPTION")?) };
    let get_code_page: extern "C" fn(&Option<Metafile<'_>>, &mut u32) -> i32 =
        unsafe { core::mem::transmute(entry(268, b"MTGETCODEPAGE")?) };
    let query_gdd: extern "C" fn(&Option<Metafile<'_>>, &mut GraphicsDescriptorInfo, &mut u16) -> i32 =
        unsafe { core::mem::transmute(entry(270, b"MTGETGDDINFO")?) };
    let convert_poly: unsafe extern "C" fn(u16, *const u8, u16, *mut u8, u16) -> *mut u8 =
        unsafe { core::mem::transmute(entry(271, b"FMTCONVERTGOCAPOLY")?) };
    let order_table = gpi.data_export(b"FMTORDERTABLE")?;
    let ordinal_table = gpi.data_export_by_ordinal(267)?;
    let checksum = order_table.iter().fold(0x811c_9dc5u32, |hash, &value| {
        (hash ^ u32::from(value)).wrapping_mul(0x0100_0193)
    });
    if order_table.len() != 256 || !core::ptr::eq(order_table, ordinal_table) || checksum != 0x0a58_2704
        || gpi.entry(b"FMTORDERTABLE").is_some() || gpi.entry_by_ordinal(267).is_some()
        || gpi.data_export(b"FMTCONVERTGOCAPOLY").is_some() || gpi.data_export_by_ordinal(271).is_some()
    {
        return None;
    }

    let source = [0xff, 0x80, 0x12, 0x34];
    let mut coordinates = [0x55; 9];
    let destination = coordinates.as_mut_ptr();
    if unsafe { convert_poly(2, source.as_ptr(), 1, destination, 4) } != destination.wrapping_add(8)
        || coordinates != [0x80, 0xff, 0xff, 0xff, 0x34, 0x12, 0, 0, 0x55]
        || !unsafe { convert_poly(2, destination, 4, destination, 1) }.is_null()
        || !unsafe { convert_poly(2, source.as_ptr(), 0, destination, 4) }.is_null()
        || unsafe { convert_poly(0, core::ptr::null(), 0, destination, 0) } != destination
        || coordinates != [0x80, 0xff, 0xff, 0xff, 0x34, 0x12, 0, 0, 0x55]
    {
        return None;
    }

    let mut buffer = [0; 320];
    let mut recorder = Recorder::begin_for_ps(&mut buffer, ps, b"GPI demo").ok()?;
    recorder.move_to(Point::new(16, 12)).ok()?;
    recorder.set_tag(-37).ok()?;
    recorder.comment(b"GPI").ok()?;
    recorder.relative_line(48, 0).ok()?;
    recorder.set_marker(9).ok()?;
    recorder.marker(Point::new(67, 12)).ok()?;
    let mut recorded = Some(recorder.finish().ok()?);
    let size = i32::try_from(recorded.as_ref()?.bytes().len()).ok()?;
    let path = c"/tmp/gpi-demo.met";
    if access(&recorded) != 1 || length(&recorded) != size
        || unsafe { save(&mut recorded, c"/tmp/gpi-missing-dir/demo.met".as_ptr()) } != 0
        || length(&recorded) != size
        || unsafe { save(&mut recorded, path.as_ptr()) } != 1
        || access(&recorded) != 0 || length(&recorded) != -1 || unsafe { save(&mut recorded, path.as_ptr()) } != 0
    {
        return None;
    }

    let mut storage = [0; 320];
    let mut loaded = None;
    if unsafe { load(path.as_ptr(), storage.as_mut_ptr(), size - 1, &mut loaded) } != 0
        || loaded.is_some()
        || unsafe { load(path.as_ptr(), storage.as_mut_ptr(), storage.len() as i32, &mut loaded) } != 1
        || access(&loaded) != 1 || length(&loaded) != size
        || unsafe { load(path.as_ptr(), core::ptr::null_mut(), 0, &mut loaded) } != 0
    {
        return None;
    }
    let mut page_size = Point::default();
    let ps_options = ps.query_ps(&mut page_size).ok()?;
    let mut descriptor = GraphicsDescriptorInfo::default();
    let mut found = 0;
    if query_gdd(&loaded, &mut descriptor, &mut found) != 1
        || found != 1 || descriptor.upper_right != page_size
        || descriptor.ps_options != (ps_options & 0xfc) | dcpu32_gpi::device::GPIF_LONG
    {
        return None;
    }
    let mut code_page = u32::MAX;
    if get_code_page(&loaded, &mut code_page) != 1 || code_page != 0 {
        return None;
    }

    let mut font_document = [0; 8 + 83 + 8];
    font_document[..5].copy_from_slice(&[0, 8, 0xd3, 0xa8, 0xa8]);
    font_document[8..13].copy_from_slice(&[0, 83, 0xd3, 0xab, 0x8a]);
    font_document[8 + 79..8 + 81].copy_from_slice(&932u16.to_be_bytes());
    font_document[91..96].copy_from_slice(&[0, 8, 0xd3, 0xa9, 0xa8]);
    let mut font_metafile = Some(Metafile::load(&mut font_document).ok()?);
    if get_code_page(&font_metafile, &mut code_page) != 1 || code_page != 932 {
        return None;
    }
    let font_field = font_metafile.as_mut()?;
    font_field.set_bits(8, &[0, 8]).ok()?;
    font_field.set_bits(16, &[0, 75, 0xd3, 0xee, 0xee]).ok()?;
    if get_code_page(&font_metafile, &mut code_page) != 0 || code_page != 932 {
        return None;
    }

    let mut description = [0xff; 10];
    let mut description_len = description.len() as u16;
    if unsafe { describe(&loaded, description.as_mut_ptr(), &mut description_len) } != 1
        || description_len != 9 || description != *b"GPI demo\0\xff"
    {
        return None;
    }
    description.fill(0xff);
    description_len = 4;
    if unsafe { describe(&loaded, description.as_mut_ptr(), &mut description_len) } != 1
        || description_len != 4 || description != *b"GPI\0\xff\xff\xff\xff\xff\xff"
    {
        return None;
    }
    let mut copy_storage = [0; 320];
    let mut copied = None;
    let mut first = 0xff;
    let mut changed = 0xff;
    let comment = loaded.as_ref()?.bytes().windows(10).position(|bytes| bytes == b"\x0a\x65GPI demo")?;
    let comment_id = i32::try_from(comment + 1).ok()?;
    let handle = core::ptr::from_ref(&loaded).cast();
    if !start_read(Some(&copied)).is_null() || !start_read(None).is_null()
        || start_read(Some(&loaded)) != handle || start_read(Some(&loaded)) != handle
        || unsafe { copy(&loaded, copy_storage.as_mut_ptr(), copy_storage.len() as i32, &mut copied) } != 1
        || length(&copied) != size || delete(&mut loaded) != 0
        || unsafe { set(&mut loaded, 0, 1, &0xff) } != 0
        || unsafe { save(&mut loaded, c"/tmp/gpi-demo-read.met".as_ptr()) } != 0
    {
        return None;
    }
    let written = dcpu32_user::open(b"/tmp/gpi-demo-read.met", dcpu32_user::O_RDONLY).ok()?;
    let written_len = dcpu32_user::fstat(written).ok().map(|stat| stat.st_size);
    if dcpu32_user::close(written).is_err() || written_len != Some(i64::from(size)) {
        return None;
    }
    end_read(Some(&loaded));
    if delete(&mut loaded) != 0 || unsafe { set(&mut loaded, 0, 1, &0xff) } != 0 {
        return None;
    }
    end_read(Some(&loaded));
    end_read(Some(&loaded));
    if unsafe { query(&loaded, 0, 1, &mut first) } != 1
        || unsafe { set(&mut loaded, 0, 1, &first) } != 1
        || unsafe { set(&mut copied, comment_id, 1, &0x66) } != 1
        || unsafe { describe(&copied, description.as_mut_ptr(), &mut description_len) } != 1
        || description_len != 1 || description[0] != 0
        || unsafe { query(&loaded, 0, 1, &mut first) } != 1
        || unsafe { query(&copied, 0, 1, &mut changed) } != 1 || changed != first
        || unsafe { query(&copied, size, 1, &mut changed) } != 0 || changed != first
        || unsafe { set(&mut copied, 0, 1, &!first) } != 1
        || unsafe { describe(&copied, description.as_mut_ptr(), &mut description_len) } != 0
        || description_len != 1 || description[0] != 0
        || unsafe { query(&copied, 0, 1, &mut changed) } != 1 || changed != !first
        || unsafe { query(&loaded, 0, 1, &mut changed) } != 1 || changed != first
        || access(&copied) != 1 || delete(&mut copied) != 1 || access(&copied) != 0 || delete(&mut copied) != 0
    {
        return None;
    }

    let mut description = [0xff; 4];
    let mut count = -1;
    let mut scratch = [0; 48];
    let start = ps.position();
    let tag = ps.tag();
    let saved = ps.save().ok()?;
    let hit = Point::new(32, 12);
    ps.set_pick_aperture_size(2, Some(Point::new(1, 1))).ok()?;
    ps.set_pick_aperture_position(hit).ok()?;
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_CORRELATE, 1).ok()?;
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_DISPLAY, 0).ok()?;
    let before = ps.pel_at(hit).ok()?;
    let mut request = PlayMetafile {
        printer: None, options: &[0, 0, 0, 0, 0, 2],
        renumbered_segments: Some(&mut count),
        description: &mut description,
        scratch: &mut [],
    };
    if play(ps, segments, &loaded, &mut request) != 1
        || ps.position() != start || ps.tag() != tag
        || request.description != b"GPI\0" || request.renumbered_segments.as_deref() != Some(&0)
    {
        return None;
    }
    request.options = &[0, 0, 0, 0, 3];
    if play(ps, segments, &loaded, &mut request) != 0 || ps.position() != start {
        return None;
    }
    request.options = &[];
    request.scratch = &mut scratch;
    ps.set_stop_draw(true);
    if !ps.query_stop_draw()
        || play(ps, segments, &loaded, &mut request) != 0 || ps.position() != start
    {
        return None;
    }
    ps.set_stop_draw(false);
    if play(ps, segments, &loaded, &mut request) != 2 || ps.pel_at(hit).ok()? != before
        || ps.tag() != -37
    {
        return None;
    }
    ps.set_pick_aperture_position(Point::new(32, 13)).ok()?;
    if play(ps, segments, &loaded, &mut request) != 1 {
        return None;
    }
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_CORRELATE, 0).ok()?;
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_DISPLAY, 1).ok()?;
    ps.restore(saved).ok()?;
    if play(ps, segments, &loaded, &mut request) != 1 || ps.tag() != -37
        || delete(&mut loaded) != 1 || length(&loaded) != -1
    {
        return None;
    }
    dcpu32_user::unlink(path.to_bytes()).ok()
}

#[inline(never)]
fn clip_storage(ps: &mut Gpi<'_>, rects: &[dcpu32_gpi::Rect]) -> Box<dcpu32_gpi::region::RegionHandle> {
    Box::new(ps.create_region(rects).unwrap())
}

#[inline(never)]
fn check_raster_baseline(
    gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>,
    at: NativeTextAt, positions: NativeTextPositions,
) -> Option<()> {
    use dcpu32_gpi::{CHDIRN_LEFTRIGHT, CM_MODE1, CM_MODE2, CM_MODE3};
    let entry = |ordinal, name: &[u8]| {
        let address = gpi.entry_by_ordinal(ordinal)?;
        (Some(address) == gpi.entry(name)).then_some(address)
    };
    type SetPoint = extern "C" fn(&mut Gpi<'_>, Option<&Point>, Option<&mut SegmentStore<'_>>) -> i32;
    type QueryPoint = extern "C" fn(&Gpi<'_>, &SegmentStore<'_>, Option<&mut Point>) -> i32;
    type SetScalar = extern "C" fn(&mut Gpi<'_>, i32) -> i32;
    type SetTextScalar = extern "C" fn(&mut Gpi<'_>, i32, Option<&mut SegmentStore<'_>>) -> i32;
    type QueryScalar = extern "C" fn(&Gpi<'_>, &SegmentStore<'_>) -> i32;
    let set_box: SetPoint = unsafe { core::mem::transmute(entry(173, b"GPISETCHARBOX")?) };
    let query_box: QueryPoint = unsafe { core::mem::transmute(entry(174, b"GPIQUERYCHARBOX")?) };
    let set_angle: SetPoint = unsafe { core::mem::transmute(entry(175, b"GPISETCHARANGLE")?) };
    let query_angle: QueryPoint = unsafe { core::mem::transmute(entry(176, b"GPIQUERYCHARANGLE")?) };
    let set_shear: SetPoint = unsafe { core::mem::transmute(entry(177, b"GPISETCHARSHEAR")?) };
    let query_shear: QueryPoint = unsafe { core::mem::transmute(entry(178, b"GPIQUERYCHARSHEAR")?) };
    let set_direction: SetTextScalar = unsafe { core::mem::transmute(entry(179, b"GPISETCHARDIRECTION")?) };
    let query_direction: QueryScalar = unsafe { core::mem::transmute(entry(180, b"GPIQUERYCHARDIRECTION")?) };
    let set_mode: SetTextScalar = unsafe { core::mem::transmute(entry(181, b"GPISETCHARMODE")?) };
    let query_mode: QueryScalar = unsafe { core::mem::transmute(entry(182, b"GPIQUERYCHARMODE")?) };
    let mut point = Point::default();
    let shear = Point::new(-1, 2);
    let vertical = Point::new(0, 1);
    if set_direction(ps, 5, None) != 0 || set_direction(ps, CHDIRN_LEFTRIGHT, None) != 1
        || query_direction(ps, segments) != CHDIRN_LEFTRIGHT
        || set_shear(ps, Some(&shear), None) != 1 || query_shear(ps, segments, Some(&mut point)) != 1 || point != shear
        || set_shear(ps, Some(&Point::default()), None) != 1 || query_shear(ps, segments, Some(&mut point)) != 1 || point != vertical
        || set_mode(ps, CM_MODE3, None) != 1
    {
        return None;
    }
    if ps.char_string_at(Point::new(1, 1), None, b"A") != Err(dcpu32_gpi::GpiError::UNSUPPORTED) {
        write_all(2, b"raster mode 3 accepted Courier\n").unwrap();
        return None;
    }
    if set_mode(ps, CM_MODE2, None) != 1 || query_mode(ps, segments) != CM_MODE2 {
        write_all(2, b"character mode query failed\n").unwrap();
        return None;
    }
    if set_angle(ps, Some(&vertical), None) != 1 || query_angle(ps, segments, Some(&mut point)) != 1 || point != vertical {
        return None;
    }
    let mut origins = [Point::default(); 2];
    let start = ps.position();
    let mut query = TextPositions { bytes: b"AA", flags: dcpu32_gpi::font::CHS_VECTOR,
        increments: &[8, 8], points: &mut origins };
    if positions(ps, segments, &mut query) != 1
        || origins != [start, Point::new(start.x, start.y + 8)] || ps.position() != start
    {
        write_all(2, b"vertical glyph origins differ\n").unwrap();
        return None;
    }
    let size = Point::new(12 << 16, 10 << 16);
    if set_box(ps, Some(&size), None) != 1 || query_box(ps, segments, Some(&mut point)) != 1 || point != size {
        return None;
    }
    let set_attr_mode: SetScalar = unsafe { core::mem::transmute(entry(94, b"GPISETATTRMODE")?) };
    let pop: extern "C" fn(&mut Gpi<'_>, i32, Option<&mut SegmentStore<'_>>) -> i32 =
        unsafe { core::mem::transmute(entry(96, b"GPIPOP")?) };
    let fraction = Point::new(-(1 << 15), (2 << 16) + (1 << 14));
    if set_attr_mode(ps, 1) != 1 || set_box(ps, Some(&fraction), None) != 1
        || query_box(ps, segments, Some(&mut point)) != 1 || point != fraction
        || pop(ps, 1, None) != 1 || query_box(ps, segments, Some(&mut point)) != 1 || point != size
    {
        return None;
    }
    let diagonal = Point::new(2, -1);
    if set_angle(ps, Some(&diagonal), None) != 1 || set_shear(ps, Some(&shear), None) != 1
        || (ps.char_angle(), ps.char_shear()) != (diagonal, shear) || pop(ps, 2, None) != 1
        || (ps.char_angle(), ps.char_shear()) != (vertical, vertical)
    {
        return None;
    }
    if set_mode(ps, CM_MODE1, None) != 1 || set_direction(ps, 0, None) != 1
        || query_direction(ps, segments) != 0 || pop(ps, 1, None) != 1
        || query_direction(ps, segments) != CHDIRN_LEFTRIGHT || ps.char_mode() != CM_MODE1
        || pop(ps, 1, None) != 1 || ps.char_mode() != CM_MODE2
    {
        return None;
    }
    let old_mode = segments.draw_mode();
    segments.set_draw_mode(DrawMode::Retain).ok()?;
    segments.open(86).ok()?;
    if set_box(ps, Some(&fraction), Some(segments)) != 1
        || set_angle(ps, Some(&diagonal), Some(segments)) != 1
        || set_shear(ps, Some(&shear), Some(segments)) != 1
        || set_mode(ps, CM_MODE3, Some(segments)) != 1
        || set_direction(ps, dcpu32_gpi::CHDIRN_BOTTOMTOP, Some(segments)) != 1
        || query_mode(ps, segments) != -1 || query_direction(ps, segments) != -1
        || query_box(ps, segments, Some(&mut point)) != 0 || point != size
        || query_angle(ps, segments, Some(&mut point)) != 0 || query_shear(ps, segments, Some(&mut point)) != 0
        || pop(ps, 5, Some(segments)) != 1 || set_attr_mode(ps, 0) != 1
    {
        return None;
    }
    segments.close().ok()?;
    let mut orders = [0; 50];
    if segments.get_data(86, &mut 0, &mut None, &mut orders).ok()? != orders.len()
        || orders != [0x03, 14, 0xff, 0xff, 0xff, 0xff, 2, 0, 0, 0, 0, 0x80, 0, 0x40, 0x80, 0,
                      0x74, 8, 2, 0, 0, 0, 0xff, 0xff, 0xff, 0xff,
                      0x75, 8, 0xff, 0xff, 0xff, 0xff, 2, 0, 0, 0,
                      0x79, 3, 0x7a, 4, 0x3f, 0, 0x3f, 0, 0x3f, 0, 0x3f, 0, 0x3f, 0]
    {
        return None;
    }
    segments.delete_segment(86).ok()?;
    segments.set_draw_mode(old_mode).ok()?;
    let text = TextRun { bytes: b"AA", flags: 0, rect: None, increments: &[] };
    if at(ps, Some(&Point::new(220, 50)), &text, None, None) != 1 || ps.position() != Point::new(220, 74) {
        write_all(2, b"vertical text endpoint differs\n").unwrap();
        return None;
    }
    if set_angle(ps, Some(&Point::default()), None) != 1 || query_angle(ps, segments, Some(&mut point)) != 1
        || point != Point::new(1, 0) || set_mode(ps, CM_MODE1, None) != 1 || query_mode(ps, segments) != CM_MODE1
    {
        return None;
    }
    Some(())
}

type NativeTextAt = for<'a> extern "C" fn(
    &mut Gpi<'_>, Option<&Point>, &TextRun<'_>, Option<&mut SegmentStore<'a>>,
    Option<&mut PolylineStorage<'a>>,
) -> i32;
type NativeText = for<'a> extern "C" fn(
    &mut Gpi<'_>, &TextRun<'_>, Option<&mut SegmentStore<'a>>, Option<&mut PolylineStorage<'a>>,
) -> i32;
type NativeTextPositions = extern "C" fn(&mut Gpi<'_>, &SegmentStore<'_>, &mut TextPositions<'_>) -> i32;

#[inline(never)]
fn check_native_text(gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>) -> Option<()> {
    use dcpu32_gpi::font::{CHS_CLIP, CHS_LEAVEPOS, CHS_OPAQUE, CHS_VECTOR};
    use dcpu32_gpi::Rect;
    let entry = |ordinal, name: &[u8]| {
        let address = gpi.entry_by_ordinal(ordinal)?;
        (Some(address) == gpi.entry(name)).then_some(address)
    };
    let draw: NativeText = unsafe { core::mem::transmute(entry(189, b"GPICHARSTRING")?) };
    let at: NativeTextAt = unsafe { core::mem::transmute(entry(190, b"GPICHARSTRINGAT")?) };
    let pos: NativeText = unsafe { core::mem::transmute(entry(191, b"GPICHARSTRINGPOS")?) };
    let pos_at: NativeTextAt =
        unsafe { core::mem::transmute(entry(192, b"GPICHARSTRINGPOSAT")?) };
    let query: extern "C" fn(&mut Gpi<'_>, &SegmentStore<'_>, &mut TextBox<'_>) -> i32 =
        unsafe { core::mem::transmute(entry(166, b"GPIQUERYTEXTBOX")?) };
    let positions: NativeTextPositions = unsafe { core::mem::transmute(entry(260, b"GPIQUERYCHARSTRINGPOS")?) };
    let positions_at: extern "C" fn(&mut Gpi<'_>, &SegmentStore<'_>, Option<&Point>, &mut TextPositions<'_>) -> i32 =
        unsafe { core::mem::transmute(entry(261, b"GPIQUERYCHARSTRINGPOSAT")?) };
    check_raster_baseline(gpi, ps, segments, at, positions)?;
    let start = Point::new(300, 60);
    let pen = ps.position();
    let mut origins = [Point::new(-1, -1); 3];
    let mut query_positions = TextPositions { bytes: b"AA", flags: CHS_VECTOR,
        increments: &[-5, 1], points: &mut origins };
    if positions_at(ps, segments, Some(&start), &mut query_positions) != 1
        || origins != [start, Point::new(295, 60), Point::new(296, 60)]
        || ps.position() != pen
    {
        return None;
    }

    type QueryFont = extern "C" fn(&mut Gpi<'_>, &mut FontQuery<'_>) -> i32;
    let metrics: QueryFont = unsafe { core::mem::transmute(entry(159, b"GPIQUERYFONTMETRICS")?) };
    let kerning: QueryFont = unsafe { core::mem::transmute(entry(160, b"GPIQUERYKERNINGPAIRS")?) };
    let widths: QueryFont = unsafe { core::mem::transmute(entry(161, b"GPIQUERYWIDTHTABLE")?) };
    let mut bytes = [0xffu8; 41];
    let mut values = [-1; 3];
    if metrics(ps, &mut FontQuery::Metrics(&mut bytes[..40])) != 1
        || &bytes[32..39] != b"Courier" || bytes[40] != 0xff
        || kerning(ps, &mut FontQuery::Kerning(&mut [])) != 1
        || widths(ps, &mut FontQuery::Widths { first: 255, widths: &mut values[..2] }) != 0
        || values != [-1; 3]
        || widths(ps, &mut FontQuery::Widths { first: i32::from(b'A'), widths: &mut values[..2] }) != 1
        || values[0] <= 0 || values[0] != values[1] || values[2] != -1
    {
        return None;
    }
    let mut corners = [Point::default(); 5];
    let mut prefix = [Point::new(-1, -1); 3];
    if query(ps, segments, &mut TextBox { bytes: b"A", points: &mut corners }) != 1
        || query(ps, segments, &mut TextBox { bytes: b"A", points: &mut prefix[..2] }) != 1
        || prefix[..2] != corners[..2] || prefix[2] != Point::new(-1, -1)
    {
        return None;
    }
    let opaque_bounds = Rect::new(-8, -9, -3, -2);
    let opaque = TextRun { bytes: b"A", flags: CHS_OPAQUE | CHS_CLIP | CHS_LEAVEPOS,
        rect: Some(opaque_bounds), increments: &[] };
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_BOUNDARY, 1).ok()?;
    if pos_at(ps, Some(&start), &opaque, None, None) != 1
        || ps.query_boundary_data().ok()? != opaque_bounds
    {
        return None;
    }
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_BOUNDARY, 0).ok()?;
    ps.set_position(pen).ok()?;
    let start = Point::new(80, 60);
    let clip = Rect::new(start.x + corners[1].x, start.y + corners[1].y,
        start.x + corners[2].x, start.y + corners[2].y);
    let text = TextRun { bytes: b"AA", flags: CHS_CLIP | CHS_OPAQUE | CHS_VECTOR,
        rect: Some(clip), increments: &[12, 12] };
    let clipped = TextRun { bytes: b"A", flags: CHS_CLIP | CHS_LEAVEPOS,
        rect: Some(Rect::new(0, 0, 1, 1)), increments: &[] };
    let before = ps.position();
    let old_mode = segments.draw_mode();
    segments.set_draw_mode(DrawMode::Retain).ok()?;
    let id = 84;
    segments.open(id).ok()?;
    segments.set_segment_attr(id, SegmentAttr::Dynamic, false).ok()?;
    let mut at_order = PolylineStorage { bytes: Some(unsafe { &mut *core::ptr::addr_of_mut!(POSITIONED_AT_ORDER) }) };
    let mut text_order = PolylineStorage { bytes: Some(unsafe { &mut *core::ptr::addr_of_mut!(POSITIONED_ORDER) }) };
    if pos_at(ps, Some(&start), &text, Some(segments), Some(&mut at_order)) != 1
        || pos(ps, &clipped, Some(segments), Some(&mut text_order)) != 1 || ps.position() != before
    {
        return None;
    }
    segments.close().ok()?;
    let mut data = [0; 68];
    if segments.get_data(id, &mut 0, &mut None, &mut data).ok()? != data.len()
        || data[..4] != [0xfe, 0xf0, 0, 38] || data[12..14] != [0xc0, 0]
        || data[42..48] != [0xfe, 0xb0, 0, 22, 0x50, 0]
    {
        return None;
    }
    segments.draw_segment(id, ps).ok()?;
    if ps.position() != Point::new(104, 60) { return None; }
    segments.delete_segment(id).ok()?;
    segments.set_draw_mode(old_mode).ok()?;
    ps.set_cp(437).ok()?;
    let start = Point::new(100, 60);
    let before = ps.position();
    let old_mode = segments.draw_mode();
    segments.set_draw_mode(DrawMode::Retain).ok()?;
    let id = 84;
    segments.open(id).ok()?;
    segments.set_segment_attr(id, SegmentAttr::Dynamic, false).ok()?;
    let mut at_order = PolylineStorage { bytes: Some(unsafe { &mut *core::ptr::addr_of_mut!(TEXT_AT_ORDER) }) };
    let mut text_order = PolylineStorage { bytes: Some(unsafe { &mut *core::ptr::addr_of_mut!(TEXT_ORDER) }) };
    let empty = TextRun { bytes: b"", flags: 0, rect: None, increments: &[] };
    let alpha = TextRun { bytes: &[0xe0], flags: 0, rect: None, increments: &[] };
    if at(ps, Some(&start), &empty, Some(segments), Some(&mut at_order)) != 1
        || draw(ps, &alpha, Some(segments), Some(&mut text_order)) != 1
        || ps.position() != before
    {
        return None;
    }
    segments.close().ok()?;
    let mut data = [0; 13];
    if segments.get_data(id, &mut 0, &mut None, &mut data).ok()? != data.len()
        || data != [0xf1, 8, 100, 0, 0, 0, 60, 0, 0, 0, 0xb1, 1, 0xe0]
    {
        return None;
    }
    segments.draw_segment(id, ps).ok()?;
    if ps.position().x <= start.x || ps.position().y != start.y { return None; }
    segments.delete_segment(id).ok()?;
    segments.set_draw_mode(old_mode).ok()?;
    Some(())
}

#[inline(never)]
fn check_native_font_lifecycle<'a>(
    gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'a>, segments: &mut SegmentStore<'_>,
    unload: NativeUnloadFonts, loaded: &mut Option<&'a [dcpu32_gpi::font::ImageFont<'a>]>,
) -> Option<()> {
    use dcpu32_gpi::{logical_font::SetId, pmgre::{FontList, LogicalFont, SetIds}};
    let entry = |ordinal, name: &[u8]| {
        let address = gpi.entry_by_ordinal(ordinal)?;
        (Some(address) == gpi.entry(name)).then_some(address)
    };
    let create: extern "C" fn(&mut Gpi<'_>, i32, &LogicalFont<'_>) -> i32 =
        unsafe { core::mem::transmute(entry(154, b"GPICREATELOGFONT")?) };
    type SetIdOperation = extern "C" fn(&mut Gpi<'_>, i32) -> i32;
    let delete: SetIdOperation = unsafe { core::mem::transmute(entry(155, b"GPIDELETESETID")?) };
    let count: extern "C" fn(&mut Gpi<'_>) -> i32 =
        unsafe { core::mem::transmute(entry(156, b"GPIQUERYNUMBERSETIDS")?) };
    let sets: extern "C" fn(&mut Gpi<'_>, &mut SetIds<'_>) -> i32 =
        unsafe { core::mem::transmute(entry(157, b"GPIQUERYSETIDS")?) };
    let fonts: extern "C" fn(&mut Gpi<'_>, &mut FontList<'_>) -> i32 =
        unsafe { core::mem::transmute(entry(158, b"GPIQUERYFONTS")?) };
    type RetainedAttribute = extern "C" fn(&mut Gpi<'_>, i32, Option<&mut SegmentStore<'_>>) -> i32;
    let select: RetainedAttribute = unsafe { core::mem::transmute(entry(171, b"GPISETCHARSET")?) };
    let selected: extern "C" fn(&Gpi<'_>, &SegmentStore<'_>) -> i32 =
        unsafe { core::mem::transmute(entry(172, b"GPIQUERYCHARSET")?) };
    let set_marker_set: RetainedAttribute =
        unsafe { core::mem::transmute(entry(193, b"GPISETMARKERSET")?) };
    let query_marker_set: extern "C" fn(&Gpi<'_>, &SegmentStore<'_>) -> i32 =
        unsafe { core::mem::transmute(entry(194, b"GPIQUERYMARKERSET")?) };
    let set_marker: RetainedAttribute =
        unsafe { core::mem::transmute(entry(195, b"GPISETMARKER")?) };
    let marker: extern "C" fn(&mut Gpi<'_>, Option<&Point>, Option<&mut SegmentStore<'_>>) -> i32 =
        unsafe { core::mem::transmute(entry(199, b"GPIMARKER")?) };

    let mut list = FontList { options: 2, face: None, stride: 0, metrics: &mut [], written: usize::MAX };
    if fonts(ps, &mut list) != 18 || list.written != 0 { return None; }
    let mut metrics = [0; 208];
    let mut courier = FontList { options: 2, face: Some(b"Courier"), stride: 208, metrics: &mut metrics, written: 0 };
    if fonts(ps, &mut courier) < 0 || courier.written != 1 || &metrics[32..39] != b"Courier" { return None; }

    let mut attributes = [0; 58];
    attributes[8..15].copy_from_slice(b"Courier");
    let name = b"COURIER1";
    if create(ps, 1, &LogicalFont { name: Some(name), attributes: &attributes }) != 0 || count(ps) != 1 {
        return None;
    }
    attributes[0] = 58;
    let font = LogicalFont { name: Some(name), attributes: &attributes };
    let mut ids = [SetId { id: 0, kind: 0, name: [0; 8] }; 2];
    if create(ps, 1, &font) != 2 || create(ps, 1, &font) != 0 || count(ps) != 2
        || sets(ps, &mut SetIds { entries: &mut ids }) != 1
        || ids != [SetId { id: 1, kind: 6, name: *name }, SetId { id: 2, kind: 7, name: [0; 8] }]
        || select(ps, 2, None) != 0 || select(ps, 1, None) != 1 || selected(ps, segments) != 1
        || delete(ps, 1) != 0
        || unload(ps, loaded) != 0 || loaded.is_none()
    {
        return None;
    }
    let saved = ps.save().ok()?;
    let center = Point::new(400, 100);
    let sample = |ps: &Gpi<'_>| -> Option<u64> {
        let mut bits = 0u64;
        for y in -3..=3 {
            for x in -3..=3 {
                bits = (bits << 1) | u64::from(
                    ps.pel_at(Point::new(center.x + x, center.y + y)).ok()? == Rgb::WHITE
                );
            }
        }
        Some(bits)
    };
    let before = sample(ps)?;
    ps.set_foreground(-2).ok()?;
    ps.set_mix(dcpu32_gpi::MixMode::Xor).ok()?;
    ps.set_back_mix(0);
    if set_marker_set(ps, 2, None) != 0 || set_marker_set(ps, 255, None) != 0
        || set_marker_set(ps, 1, None) != 1 || query_marker_set(ps, segments) != 1
        || set_marker(ps, i32::from(b'A'), None) != 1
        || marker(ps, Some(&center), None) != 1 || sample(ps)? == before
    {
        return None;
    }
    let direct = sample(ps)?;
    if marker(ps, Some(&center), None) != 1 || sample(ps)? != before
        || set_marker_set(ps, 0, None) != 1 || query_marker_set(ps, segments) != 0
        || selected(ps, segments) != 1
    {
        return None;
    }
    let marker_segment = 84;
    segments.open(marker_segment).ok()?;
    segments.set_segment_attr(marker_segment, SegmentAttr::Dynamic, false).ok()?;
    if set_marker_set(ps, 2, Some(segments)) != 0 || segments.element_pointer() != 0
        || set_marker_set(ps, 1, Some(segments)) != 1
        || segments.query_element_info().ok()? != (0x3c, &[][..], 2)
        || set_marker(ps, i32::from(b'A'), Some(segments)) != 1
        || segments.query_element_info().ok()? != (0x29, &[][..], 2)
        || marker(ps, Some(&center), Some(segments)) != 1
        || ps.marker_set() != 0 || sample(ps)? != before
    {
        return None;
    }
    segments.close().ok()?;
    segments.draw_segment(marker_segment, ps).ok()?;
    if sample(ps)? != direct { return None; }
    segments.draw_segment(marker_segment, ps).ok()?;
    if sample(ps)? != before { return None; }
    segments.delete_segment(marker_segment).ok()?;
    ps.restore(saved).ok()?;
    let mode: SetIdOperation = unsafe { core::mem::transmute(entry(94, b"GPISETATTRMODE")?) };
    let pop: RetainedAttribute = unsafe { core::mem::transmute(entry(96, b"GPIPOP")?) };
    if mode(ps, 1) != 1 || select(ps, 0, None) != 1 || selected(ps, segments) != 0
        || delete(ps, 1) != 0 || pop(ps, 1, None) != 1 || selected(ps, segments) != 1
    {
        return None;
    }
    let old_draw = segments.draw_mode();
    segments.set_draw_mode(dcpu32_gpi::segments::DrawMode::Retain).ok()?;
    segments.open(marker_segment).ok()?;
    segments.set_segment_attr(marker_segment, SegmentAttr::Dynamic, false).ok()?;
    if select(ps, 2, Some(segments)) != 0 || segments.element_pointer() != 0
        || select(ps, 0, Some(segments)) != 1 || selected(ps, segments) != -1
        || pop(ps, 1, Some(segments)) != 1 || mode(ps, 0) != 1
    {
        return None;
    }
    segments.close().ok()?;
    let mut font_orders = [0; 4];
    if segments.get_data(marker_segment, &mut 0, &mut None, &mut font_orders).ok()? != font_orders.len()
        || font_orders != [0x78, 0, 0x3f, 0]
    {
        return None;
    }
    segments.draw_segment(marker_segment, ps).ok()?;
    if selected(ps, segments) != 1 { return None; }
    segments.delete_segment(marker_segment).ok()?;
    segments.set_draw_mode(old_draw).ok()?;
    ps.set_char_direction(dcpu32_gpi::CHDIRN_LEFTRIGHT).ok()?;
    let mut bundle = [0; 42];
    ps.set_foreground(-1).ok()?;
    bundle[..4].copy_from_slice(&(-2i32).to_le_bytes());
    dcpu32_gpi::pmgre::gre_entry7(ps, 2, 0x200, 0x201, &bundle, 0, 0x4218).ok()?;
    if segments.query_char_direction(ps) != Ok(dcpu32_gpi::CHDIRN_DEFAULT) { return None; }
    check_native_text(gpi, ps, segments)?;
    if select(ps, 0, None) != 1 || selected(ps, segments) != 0
        || delete(ps, 1) != 1 || delete(ps, 1) != 0 || count(ps) != 1
    {
        return None;
    }
    Some(())
}

type NativeUnloadFonts = for<'a> extern "C" fn(
    &mut Gpi<'a>, &mut Option<&'a [dcpu32_gpi::font::ImageFont<'a>]>,
) -> i32;

#[inline(never)]
fn record_bitmap_on_hdc<'met>(
    gpi: &gpi_files::NativeModule<'_>, storage: &'met mut [u8], bitmap: &dcpu32_gpi::bitmap::Bitmap<'_>, points: &[Point; 4],
    automatic: bool, segments: &SegmentStore<'_>,
) -> Option<dcpu32_gpi::metafile::Metafile<'met>> {
    use dcpu32_gpi::device::{DeviceOpen, MetafileOpen, NativeDc, NativeDevice, GPIA_ASSOC, GPIF_LONG, OD_METAFILE, PU_PELS};
    use dcpu32_gpi::metafile::{GraphicsDescriptorInfo, LogicalColorTableInfo, Metafile};
    let open_dc: for<'a> extern "C" fn(&mut NativeDevice<'a, '_>, i32, Option<&mut DeviceOpen<'a>>) -> *mut () =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(1)?) };
    let close_dc: extern "C" fn(&mut NativeDevice<'_, '_>, *const ()) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(2)?) };
    let open_met: for<'a> extern "C" fn(&mut NativeDevice<'a, '_>, *const (), &mut MetafileOpen<'a, '_>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry(b"GPIOPENMETAFILE")?) };
    let close_met: for<'a> extern "C" fn(&mut NativeDevice<'a, '_>, *const (), &mut Option<Metafile<'a>>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(258)?) };
    let create: extern "C" fn(&mut NativeDevice<'_, '_>, Option<&Point>, u32) -> *mut () =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(7)?) };
    let blt: for<'a> extern "C" fn(
        &mut Gpi<'_>, Option<&'a dcpu32_gpi::bitmap::Bitmap<'a>>, &[Point; 4], i32, u32, Option<&mut SegmentStore<'a>>,
    ) -> i32 = unsafe { core::mem::transmute(gpi.entry_by_ordinal(284)?) };
    type SetAttribute = extern "C" fn(&mut Gpi<'_>, i32, Option<&mut SegmentStore<'_>>) -> i32;
    let attributes: [(u16, i32, &[u8]); 6] = [
        (112, 4, &[0x0c, 4]),
        (116, 2, &[0x18, 2]),
        (118, 0x18000, &[0x11, 2, 0x80, 1]),
        (120, 0x12345, &[0x15, 5, 0, 0x45, 0x23, 1, 0]),
        (122, 2, &[0x1a, 2]),
        (124, 3, &[0x1b, 3]),
    ];
    let dc = NativeDc::default();
    let mut slot = presentation_storage();
    let mut device = NativeDevice::unopened(&dc, &mut slot).ok()?;
    let size = Point::new(720, 348);
    let mut request = MetafileOpen { storage: Some(storage), description: b"HDC bitmap" };
    let mut input = DeviceOpen { pixels: if automatic { request.storage.take() } else { None }, size, colors: &[] };
    let hdc = open_dc(&mut device, OD_METAFILE, Some(&mut input));
    if hdc.is_null() || create(&mut device, Some(&size), GPIA_ASSOC | PU_PELS).is_null() {
        return None;
    }
    if input.pixels.is_some() || (!automatic && open_met(&mut device, hdc, &mut request) != 1) || request.storage.is_some() {
        return None;
    }
    let ps = device.presentation()?;
    for (ordinal, value, _) in attributes {
        let set: SetAttribute = unsafe { core::mem::transmute(gpi.entry_by_ordinal(ordinal)?) };
        if set(ps, value, None) != 1 {
            return None;
        }
    }
    if blt(ps, Some(bitmap), points, 0x66, 2, None) != 1 {
        return None;
    }
    type PlotPoint = extern "C" fn(&mut Gpi<'_>, Option<&Point>, Option<&mut SegmentStore<'_>>) -> i32;
    type PlotSpline = for<'a> unsafe extern "C" fn(
        &mut Gpi<'_>, i32, *const Point, Option<&mut SegmentStore<'a>>,
        Option<&mut dcpu32_gpi::segments::PolylineStorage<'a>>,
    ) -> i32;
    type PathOperation = extern "C" fn(&mut Gpi<'_>, i32, i32) -> i32;
    let begin: extern "C" fn(&mut Gpi<'_>, i32) -> i32 = unsafe { core::mem::transmute(gpi.entry_by_ordinal(245)?) };
    let end: extern "C" fn(&mut Gpi<'_>) -> i32 = unsafe { core::mem::transmute(gpi.entry_by_ordinal(246)?) };
    let modify: PathOperation = unsafe { core::mem::transmute(gpi.entry_by_ordinal(251)?) };
    let fill: PathOperation = unsafe { core::mem::transmute(gpi.entry_by_ordinal(253)?) };
    let move_to: PlotPoint = unsafe { core::mem::transmute(gpi.entry_by_ordinal(128)?) };
    let spline: PlotSpline = unsafe { core::mem::transmute(gpi.entry_by_ordinal(141)?) };
    let set_width: SetAttribute = unsafe { core::mem::transmute(gpi.entry_by_ordinal(120)?) };
    let control = [Point::new(611, 150), Point::new(613, 150), Point::new(614, 150)];
    if set_width(ps, 2, None) != 1 || begin(ps, 1) != 1
        || move_to(ps, Some(&Point::new(610, 150)), None) != 1
        || unsafe { spline(ps, 3, control.as_ptr(), None, None) } != 1
        || end(ps) != 1 || modify(ps, 1, dcpu32_gpi::path::MPATH_STROKE) != 1 || fill(ps, 1, 2) != 1
    {
        return None;
    }
    type MtAssociation = extern "C" fn(&mut NativeDevice<'_, '_>, *const ()) -> i32;
    let resume = gpi.entry_by_ordinal(281)?;
    let pause = gpi.entry_by_ordinal(282)?;
    if Some(resume) != gpi.entry(b"GPIMTASSOCIATE") || Some(pause) != gpi.entry(b"GPIMTDISASSOCIATE") {
        return None;
    }
    let resume: MtAssociation = unsafe { core::mem::transmute(resume) };
    let pause: MtAssociation = unsafe { core::mem::transmute(pause) };
    let set_cp: extern "C" fn(&mut Gpi<'_>, u16) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(164)?) };
    let set_draw: extern "C" fn(&mut Gpi<'_>, &SegmentStore<'_>, i32, i32) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(17)?) };
    let pel: extern "C" fn(&mut Gpi<'_>, Option<&Point>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(216)?) };
    let set_field: extern "C" fn(&mut Gpi<'_>, Option<&Rect>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(89)?) };
    let set_view: unsafe extern "C" fn(&mut Gpi<'_>, i32, *const i32, i32) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(83)?) };
    if set_cp(device.presentation()?, 437) != 1
        || set_draw(device.presentation()?, segments, dcpu32_gpi::DCTL_DISPLAY, 0) != 1
        || pel(device.presentation()?, Some(&Point::new(626, 150))) != 1
        || set_draw(device.presentation()?, segments, dcpu32_gpi::DCTL_DISPLAY, 1) != 1
        || pause(&mut device, core::ptr::null()) != 0 || pause(&mut device, hdc) != 1
        || pel(device.presentation()?, Some(&Point::new(622, 150))) != 1
        || set_cp(device.presentation()?, 500) != 1
        || resume(&mut device, hdc) != 1
        || pel(device.presentation()?, Some(&Point::new(620, 150))) != 1
    {
        return None;
    }
    let mut view = dcpu32_gpi::transform::MatrixLf::IDENTITY;
    view.0[6] = 2;
    if unsafe { set_view(device.presentation()?, 9, view.0.as_ptr(), 0) } != 1
        || set_field(device.presentation()?, Some(&Rect::new(610, 0, 630, 348))) != 1
        || pel(device.presentation()?, Some(&Point::new(627, 150))) != 1
        || pel(device.presentation()?, Some(&Point::new(628, 150))) != 1
    {
        return None;
    }
    let create_colors: unsafe extern "C" fn(&mut Gpi<'_>, u32, i32, i32, i32, *const i32) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(99)?) };
    let set_foreground: SetAttribute = unsafe { core::mem::transmute(gpi.entry_by_ordinal(108)?) };
    let ps = device.presentation()?;
    if unsafe { create_colors(ps, 0, 2, 42, 1, [0].as_ptr()) } != 1
        || set_foreground(ps, 42, None) != 1 || pel(ps, Some(&Point::new(616, 150))) != 1
        || unsafe { create_colors(ps, 0, 2, 42, 1, [0xffffff].as_ptr()) } != 1
        || pel(ps, Some(&Point::new(617, 150))) != 1
    {
        return None;
    }
    device.destroy(None).ok()?;
    if automatic && close_dc(&mut device, hdc) != 1 {
        return None;
    }
    let mut metafile = None;
    if close_met(&mut device, hdc, &mut metafile) != 1 {
        return None;
    }
    if !automatic && close_dc(&mut device, hdc) != 1 {
        return None;
    }
    let query: extern "C" fn(&Option<Metafile<'_>>, &mut GraphicsDescriptorInfo, &mut u16) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(270)?) };
    let mut info = GraphicsDescriptorInfo::default();
    let mut found = 0;
    if query(&metafile, &mut info, &mut found) != 1 || found != 1
        || info.ps_options != GPIF_LONG | PU_PELS || info.upper_right != size
    {
        return None;
    }
    let query_colors: unsafe extern "C" fn(&Option<Metafile<'_>>, &mut LogicalColorTableInfo, u16, *mut i32) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(269)?) };
    let mut info = LogicalColorTableInfo::default();
    let mut table = [-1; 34];
    if unsafe { query_colors(&metafile, &mut info, 136, table.as_mut_ptr()) } != 1
        || info.format != dcpu32_gpi::color::ColorFormat::Indexed as i32 || info.values_written != 32
        || table[..4] != [0, 0, 1, 0x0000ff] || table[32..] != [-1, -1]
    {
        return None;
    }
    let query_cp: extern "C" fn(&Option<Metafile<'_>>, &mut u32) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(268)?) };
    let mut code_page = 0;
    if query_cp(&metafile, &mut code_page) != 1 || code_page != 850 {
        return None;
    }
    let mut orders = metafile.as_ref()?.first_graphics_data().ok()?;
    let mut segment = [0; 16];
    if orders.read(&mut segment).ok()? != Some(segment.len()) || segment[..8] != [0x70, 0x0e, 0, 0, 0, 0, 0x70, 0]
        || u16::from_be_bytes([segment[8], segment[9]]) <= 54 || segment[14..] != [0, 0]
    {
        return None;
    }
    let mut page = [0; 10];
    if orders.read(&mut page).ok()? != Some(page.len()) || page != [0xfe, 0xd5, 0, 6, 6, 0, 1, 0, 0, 0] {
        return None;
    }
    if orders.read(&mut page).ok()? != Some(page.len()) || page != [0xfe, 0xd5, 0, 6, 8, 0, 0x52, 3, 0, 0] {
        return None;
    }
    let mut geometry = [0; 56];
    if orders.read(&mut geometry).ok()? != Some(geometry.len())
        || geometry[..6] != [0xfe, 0xd5, 0, 18, 10, 0]
        || geometry[22..28] != [0xfe, 0xd5, 0, 30, 9, 0]
    {
        return None;
    }
    let mut order = [0; 8];
    for (_, _, expected) in attributes {
        let read = orders.read(&mut order).ok()??;
        if order.get(..read)? != expected {
            return None;
        }
    }
    metafile
}

#[inline(never)]
fn check_metafile_bitmap_playback(
    gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>,
) -> Option<()> {
    use dcpu32_gpi::bitmap::{Bitmap, BitmapInfo, Compression};
    use dcpu32_gpi::metafile::{Metafile, PlayMetafile, Recorder};
    let play: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, &Option<Metafile<'_>>, &mut PlayMetafile<'_, '_>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(237)?) };
    let mut bytes = [
        0, 8, 0xd3, 0xa8, 0xa8, 0, 0, 0,
        0, 16, 0xd3, 0xa8, 0xfb, 0, 0, 0, b'0', b'1', b'0', b'0', b'0', b'0', b'0', b'0',
        0, 17, 0xd3, 0xa6, 0xfb, 0, 0, 0, 1, 0, 0, 0, 0, 0, 2, 0, 2,
        0, 36, 0xd3, 0xee, 0xfb, 0, 0, 0,
        0x91, 1, 0xff, 0x94, 9, 2, 0, 0, 0, 0, 0, 2, 0, 2,
        0x95, 2, 3, 3, 0x96, 1, 1, 0x98, 2, 1, 1, 0x97, 1, 0,
        0, 22, 0xd3, 0xee, 0xfb, 0, 0, 0, 0xfe, 0x92, 0, 8, 0x80, 0, 0, 0, 0x40, 0, 0, 0, 0x93, 0,
        0, 16, 0xd3, 0xa9, 0xfb, 0, 0, 0, b'0', b'1', b'0', b'0', b'0', b'0', b'0', b'0',
        0, 8, 0xd3, 0xa8, 0xbb, 0, 0, 0,
        0, 17, 0xd3, 0xa6, 0xbb, 0, 0, 0, 0xf7, 7, 0xb0, 0, 0, 0x23, 1, 1, 4,
        0, 54, 0xd3, 0xee, 0xbb, 0, 0, 0,
        0xd2, 4, 0, 0, 0, 0,
        0xd6, 38, 0, 0, 0x66, 0, 1, 0, 0, 0, 2, 0, 0, 0,
        0x58, 2, 150, 0, 0x5a, 2, 152, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0,
        0x49, 0,
        0, 8, 0xd3, 0xa9, 0xbb, 0, 0, 0,
        0, 8, 0xd3, 0xa9, 0xa8, 0, 0, 0,
    ];
    let metafile = Some(Metafile::load(&mut bytes).ok()?);
    let saved = ps.save().ok()?;
    ps.set_background(0).ok()?;
    let lower = Point::new(600, 150);
    let upper = Point::new(601, 151);
    let off = Point::new(601, 150);
    let contour = Point::new(612, 150);
    let resumed = Point::new(620, 150);
    let paused = Point::new(622, 150);
    let hidden = Point::new(626, 150);
    let shifted = Point::new(629, 150);
    let clipped = Point::new(630, 150);
    let black = Point::new(618, 150);
    let white = Point::new(619, 150);
    let before = [ps.pel_at(lower).ok()?, ps.pel_at(upper).ok()?, ps.pel_at(off).ok()?];
    let stroke_before = ps.pel_at(contour).ok()?;
    let resumed_before = ps.pel_at(resumed).ok()?;
    let paused_before = ps.pel_at(paused).ok()?;
    let hidden_before = ps.pel_at(hidden).ok()?;
    let shifted_before = ps.pel_at(shifted).ok()?;
    let clipped_before = ps.pel_at(clipped).ok()?;
    let black_before = ps.pel_at(black).ok()?;
    let white_before = ps.pel_at(white).ok()?;
    let sample_view = ps.default_view();
    let sample_field = ps.graphics_field();
    let mut replay = |metafile: &Option<Metafile<'_>>, has_contour: bool, segments: &mut SegmentStore<'_>| {
        let mut request = PlayMetafile {
            printer: None, options: &[0, 4, 0, 3, 0, 0, 3, 2], renumbered_segments: None, description: &mut [], scratch: &mut [0; 736],
        };
        let mut play_once = |ps: &mut Gpi<'_>| {
            ps.set_foreground(-2).ok()?;
            if play(ps, segments, metafile, &mut request) != 1
                || (has_contour && (ps.default_view().0[6] != 2 || ps.graphics_field() != Rect::new(610, 0, 630, 348)))
            {
                return None;
            }
            ps.set_default_view(&sample_view.0, dcpu32_gpi::transform::MatrixMode::Replace).ok()?;
            ps.set_graphics_field(sample_field).ok()
        };
        play_once(ps)?;
        if ps.pel_at(lower).ok()? == before[0]
            || ps.pel_at(upper).ok()? == before[1] || ps.pel_at(off).ok()? != before[2]
            || (ps.pel_at(contour).ok()? != stroke_before) != has_contour
            || (ps.pel_at(resumed).ok()? != resumed_before) != has_contour || ps.pel_at(paused).ok()? != paused_before
            || ps.pel_at(hidden).ok()? != hidden_before
            || (ps.pel_at(shifted).ok()? != shifted_before) != has_contour || ps.pel_at(clipped).ok()? != clipped_before
            || ps.pel_at(black).ok()? != black_before || (ps.pel_at(white).ok()? != white_before) != has_contour
        {
            return None;
        }
        play_once(ps)?;
        if ps.pel_at(lower).ok()? != before[0]
            || ps.pel_at(upper).ok()? != before[1] || ps.pel_at(contour).ok()? != stroke_before
            || ps.pel_at(resumed).ok()? != resumed_before || ps.pel_at(paused).ok()? != paused_before
            || ps.pel_at(hidden).ok()? != hidden_before
            || ps.pel_at(shifted).ok()? != shifted_before || ps.pel_at(clipped).ok()? != clipped_before
            || ps.pel_at(black).ok()? != black_before || ps.pel_at(white).ok()? != white_before
            || (has_contour && ps.query_cp() != 500)
        {
            return None;
        }
        Some(())
    };
    replay(&metafile, false, segments)?;
    let bitmap = Bitmap::new(BitmapInfo { width: 2, height: 2, bits: 1 }, &[], &[0x80, 0, 0, 0, 0x40, 0, 0, 0]).ok()?;
    let mut storage = [0; 512];
    let mut recorder = Recorder::begin(&mut storage).ok()?;
    let points = [lower, Point::new(602, 152), Point::default(), Point::new(2, 2)];
    recorder.wc_bit_blt(Some(&bitmap), &points, 0x66, Compression::Ignore).ok()?;
    replay(&Some(recorder.finish().ok()?), false, segments)?;
    let mut hdc_storage = [0; 2048];
    let recorded = record_bitmap_on_hdc(gpi, &mut hdc_storage, &bitmap, &points, false, segments)?;
    replay(&Some(recorded), true, segments)?;
    let recorded = record_bitmap_on_hdc(gpi, &mut hdc_storage, &bitmap, &points, true, segments)?;
    replay(&Some(recorded), true, segments)?;
    ps.restore(saved).ok()
}

#[inline(never)]
fn check_metafile_font_playback(
    gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>,
) -> Option<()> {
    use dcpu32_gpi::logical_font::{FontAttrs, SetId};
    use dcpu32_gpi::metafile::{Metafile, PlayMetafile};
    const ID: u8 = 197;
    let play: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, &Option<Metafile<'_>>, &mut PlayMetafile<'_, '_>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(237)?) };
    let mut bytes = [0; 8 + 83 + 83 + 8 + 13 + 8 + 8];
    bytes[..5].copy_from_slice(&[0, 8, 0xd3, 0xa8, 0xa8]);
    bytes[8..13].copy_from_slice(&[0, 83, 0xd3, 0xab, 0x8a]);
    bytes[8 + 79..8 + 81].copy_from_slice(&437u16.to_be_bytes());
    let font = &mut bytes[91..174];
    font[..5].copy_from_slice(&[0, 83, 0xd3, 0xab, 0x8a]);
    font[14..22].copy_from_slice(b"METCOURI");
    font[25] = ID;
    font[45..52].copy_from_slice(b"Courier");
    font[77..79].copy_from_slice(&0x8002u16.to_be_bytes());
    font[79..81].copy_from_slice(&850u16.to_be_bytes());
    bytes[174..179].copy_from_slice(&[0, 8, 0xd3, 0xa8, 0xbb]);
    bytes[182..195].copy_from_slice(&[0, 13, 0xd3, 0xee, 0xbb, 0, 0, 0, 0x38, ID, 0xb1, 1, b'A']);
    bytes[195..200].copy_from_slice(&[0, 8, 0xd3, 0xa9, 0xbb]);
    bytes[203..208].copy_from_slice(&[0, 8, 0xd3, 0xa9, 0xa8]);
    let mut metafile = Some(Metafile::load(&mut bytes).ok()?);
    let old_page = ps.query_cp();
    let saved = ps.save().ok()?;
    ps.create_log_font(ID, Some(*b"OLD FONT"), &FontAttrs { match_id: 1, ..FontAttrs::default() }).ok()?;
    let binding_name = |ps: &Gpi<'_>| {
        let mut ids = [SetId { id: 0, kind: 0, name: [0; 8] }; 8];
        let ids = ids.get_mut(..ps.number_set_ids())?;
        ps.query_set_ids(ids).ok()?;
        ids.iter().find(|id| id.id == ID).map(|id| id.name)
    };
    let start = Point::new(600, 150);
    let sample = Point::new(601, 156);
    let original_pel = ps.pel_at(sample).ok()?;
    ps.set_position(start).ok()?;
    ps.set_foreground(-2).ok()?;
    ps.set_mix(dcpu32_gpi::MixMode::Xor).ok()?;
    let mut request = PlayMetafile {
        printer: None, options: &[0, 0, 0, 3, 0, 2], renumbered_segments: None, description: &mut [], scratch: &mut [0; 16],
    };
    if play(ps, segments, &metafile, &mut request) != 1
        || ps.query_cp() != old_page || binding_name(ps) != Some(*b"OLD FONT")
        || ps.position() != start
    {
        return None;
    }
    request.options = &[0, 0, 0, 3];
    metafile.as_mut()?.set_bits(91 + 25, &[255]).ok()?;
    if play(ps, segments, &metafile, &mut request) != 0
        || ps.query_cp() != old_page || binding_name(ps) != Some(*b"OLD FONT")
        || ps.position() != start
    {
        return None;
    }
    metafile.as_mut()?.set_bits(91 + 25, &[ID]).ok()?;
    if play(ps, segments, &metafile, &mut request) != 1
        || ps.query_cp() != 437 || binding_name(ps) != Some(*b"METCOURI")
        || ps.char_set() != ID || ps.current_font().ok()?.face() != b"Courier"
        || ps.position().x <= start.x || ps.pel_at(sample).ok()? == original_pel
    {
        return None;
    }
    ps.set_position(start).ok()?;
    if play(ps, segments, &metafile, &mut request) != 1
        || ps.pel_at(sample).ok()? != original_pel
    {
        return None;
    }
    ps.restore(saved).ok()?;
    ps.delete_set_id(i32::from(ID)).ok()?;

    let mut bytes = [0; 8 + 8 + 8 + 76 + 76 + 10 + 8 + 8];
    bytes[..5].copy_from_slice(&[0, 8, 0xd3, 0xa8, 0xa8]);
    bytes[8..13].copy_from_slice(&[0, 8, 0xd3, 0xa8, 0xbb]);
    bytes[16..21].copy_from_slice(&[0, 170, 0xd3, 0xee, 0xbb]);
    for (offset, id) in [(24, ID), (100, ID + 1)] {
        let order = &mut bytes[offset..offset + 76];
        order[..6].copy_from_slice(&[0xfe, 0xd5, 0, 72, 2, 0]);
        order[6..14].copy_from_slice(b"INLFONT ");
        order[14] = id;
        order[18] = 58;
        order[26..33].copy_from_slice(b"Courier");
    }
    bytes[176..186].copy_from_slice(&[0xfe, 0xd5, 0, 6, 3, 0, ID, 0, 0, 0]);
    bytes[186..191].copy_from_slice(&[0, 8, 0xd3, 0xa9, 0xbb]);
    bytes[194..199].copy_from_slice(&[0, 8, 0xd3, 0xa9, 0xa8]);
    let metafile = Some(Metafile::load(&mut bytes).ok()?);
    let before = ps.number_set_ids();
    let mut request = PlayMetafile {
        printer: None, options: &[0, 0, 0, 0], renumbered_segments: None, description: &mut [], scratch: &mut [0; 192],
    };
    if play(ps, segments, &metafile, &mut request) != 1 || ps.number_set_ids() != before {
        return None;
    }
    request.options = &[0, 0, 0, 3];
    if play(ps, segments, &metafile, &mut request) != 1 || ps.number_set_ids() != before + 1 || binding_name(ps).is_some() {
        return None;
    }
    ps.delete_set_id(i32::from(ID + 1)).ok()
}

#[inline(never)]
fn check_native_recorded_text<'a>(
    gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'a>, segments: &mut SegmentStore<'_>,
    fonts: &'a [dcpu32_gpi::font::ImageFont<'a>],
) -> Option<()> {
    use dcpu32_gpi::device::{DeviceOpen, NativeDc, NativeDevice, GPIA_ASSOC, OD_METAFILE, PU_PELS};
    use dcpu32_gpi::logical_font::FontCatalog;
    use dcpu32_gpi::metafile::{Metafile, MetafileFont, MetafileFonts, PlayMetafile};
    use dcpu32_gpi::pmgre::{AttributeInput, LogicalFont, TextRun};
    const ID: i32 = 197;
    let create: extern "C" fn(&mut Gpi<'_>, i32, &LogicalFont<'_>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(154)?) };
    let delete: extern "C" fn(&mut Gpi<'_>, i32) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(155)?) };
    let reset: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, u32) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(11)?) };
    let select: extern "C" fn(&mut Gpi<'_>, i32, Option<&mut SegmentStore<'_>>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(171)?) };
    let set_mode: extern "C" fn(&mut Gpi<'_>, i32, Option<&mut SegmentStore<'_>>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(181)?) };
    let set_angle: extern "C" fn(&mut Gpi<'_>, Option<&Point>, Option<&mut SegmentStore<'_>>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(175)?) };
    let set_box: extern "C" fn(&mut Gpi<'_>, Option<&Point>, Option<&mut SegmentStore<'_>>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(173)?) };
    let set_attrs: extern "C" fn(&mut Gpi<'_>, u32, u32, u32, &AttributeInput<'_>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(97)?) };
    let attr_mode: extern "C" fn(&mut Gpi<'_>, i32) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(94)?) };
    let pop: extern "C" fn(&mut Gpi<'_>, i32, Option<&mut SegmentStore<'_>>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(96)?) };
    let draw: extern "C" fn(&mut Gpi<'_>, Option<&Point>, &TextRun<'_>,
        Option<&mut SegmentStore<'_>>, Option<&mut dcpu32_gpi::segments::PolylineStorage<'_>>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(190)?) };
    let play: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, &Option<Metafile<'_>>, &mut PlayMetafile<'_, '_>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(237)?) };
    let mut buffer = [0; 2048];
    let dc = NativeDc::default();
    let mut slot = presentation_storage();
    let mut device = NativeDevice::unopened(&dc, &mut slot).ok()?;
    let size = Point::new(720, 348);
    device.open(OD_METAFILE, &mut DeviceOpen { pixels: Some(&mut buffer), size, colors: &[] }).ok()?;
    let record = device.create(size, GPIA_ASSOC | PU_PELS).ok()?;
    record.set_font_catalog(FontCatalog { public: &[], private: fonts }).ok()?;
    let mut attributes = [0; 58];
    attributes[0] = 58;
    attributes[8..15].copy_from_slice(b"Courier");
    let font = LogicalFont { name: Some(b"HDCTEXT "), attributes: &attributes };
    let start = Point::new(600, 150);
    let text = TextRun { bytes: b"AB", flags: 0, rect: None, increments: &[] };
    let unused = LogicalFont { name: Some(b"UNUSED  "), attributes: &attributes };
    if create(record, ID, &font) != 2 || create(record, ID + 1, &unused) != 2 {
        return None;
    }
    record.set_foreground(-1).ok()?;
    let char_paint = AttributeInput { bytes: &[0xfe, 0xff, 0xff, 0xff, 0, 0, 0, 0, 4, 0] };
    if select(record, ID, None) != 1
        || set_mode(record, dcpu32_gpi::CM_MODE2, None) != 1
        || set_angle(record, Some(&Point::new(0, 1)), None) != 1
        || set_box(record, Some(&Point::new(0x68000, 0x90000)), None) != 1
        || set_attrs(record, 2, 5, 0, &char_paint) != 1
        || draw(record, Some(&start), &text, None, None) != 1
        || attr_mode(record, dcpu32_gpi::AM_PRESERVE) != 1
        || select(record, 0, None) != 1 || pop(record, 1, None) != 1
        || record.char_set() != ID as u8
    {
        return None;
    }
    let end = record.position();
    if create(record, ID + 2, &font) != 2 || delete(record, ID + 2) != 1 {
        return None;
    }
    static mut RESET_SEGMENTS: SegmentStore<'static> = SegmentStore::new();
    let reset_segments = unsafe { &mut *core::ptr::addr_of_mut!(RESET_SEGMENTS) };
    if select(record, ID, None) != 1
        || reset(record, reset_segments, dcpu32_gpi::device::GRES_ALL) != 1
        || record.number_set_ids() != 0
        || create(record, ID, &font) != 2 || create(record, ID + 1, &unused) != 2
        || select(record, ID, None) != 1
    {
        return None;
    }
    record.set_position(end).ok()?;
    let metafile = Some(device.close_metafile().ok()?);
    let bytes = metafile.as_ref()?.bytes();
    let created = [0xfe, 0xd5, 0, 72, 2, 0, b'H', b'D', b'C', b'T', b'E', b'X', b'T', b' ', (ID + 2) as u8];
    let deleted = [0xfe, 0xd5, 0, 6, 3, 0, (ID + 2) as u8, 0, 0, 0];
    let creation = bytes.windows(created.len()).position(|order| order == created)?;
    let deletion = bytes.windows(deleted.len()).position(|order| order == deleted)?;
    let reset_deletion = [0xfe, 0xd5, 0, 6, 3, 0, ID as u8, 0, 0, 0];
    let reset_recreation = [0xfe, 0xd5, 0, 72, 2, 0, b'H', b'D', b'C', b'T', b'E', b'X', b'T', b' ', ID as u8];
    if creation >= deletion {
        return None;
    }
    let reset_deletion = bytes.windows(reset_deletion.len()).position(|order| order == reset_deletion)?;
    let reset_recreation = bytes.windows(reset_recreation.len()).position(|order| order == reset_recreation)?;
    if reset_deletion >= reset_recreation {
        return None;
    }
    let first: for<'met> extern "C" fn(
        &'met Option<Metafile<'_>>, &mut MetafileFonts<'met>, &mut MetafileFont, &mut u16,
    ) -> i32 = unsafe { core::mem::transmute(gpi.entry_by_ordinal(272)?) };
    let next: extern "C" fn(&mut MetafileFonts<'_>, &mut MetafileFont, &mut u16) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(276)?) };
    let mut reader = MetafileFonts::default();
    let mut mapped = MetafileFont { name: [0; 8], local_id: 0, attributes: [0; 58] };
    let mut found = 0;
    if first(&metafile, &mut reader, &mut mapped, &mut found) != 1 || found != 1 || mapped.local_id != 0
        || next(&mut reader, &mut mapped, &mut found) != 1 || found != 1 || mapped.name != *b"HDCTEXT "
        || next(&mut reader, &mut mapped, &mut found) != 1 || found != 1
        || mapped.local_id != (ID + 1) as u8 || mapped.name != *b"UNUSED  "
        || next(&mut reader, &mut mapped, &mut found) != 1 || found != 0
    {
        return None;
    }
    let saved = ps.save().ok()?;
    ps.set_foreground(-1).ok()?;
    ps.set_mix(dcpu32_gpi::MixMode::Overwrite).ok()?;
    let sample = Point::new(601, 156);
    let before = ps.pel_at(sample).ok()?;
    let existing_ids = ps.number_set_ids();
    let mut request = PlayMetafile {
        printer: None, options: &[0, 0, 0, 3], renumbered_segments: None, description: &mut [], scratch: &mut [0; 512],
    };
    if play(ps, segments, &metafile, &mut request) != 1 || ps.position() != end || end != Point::new(600, 163)
        || ps.pel_at(sample).ok()? == before || ps.char_set() != ID as u8
        || ps.foreground() != -1 || ps.mix() != dcpu32_gpi::MixMode::Overwrite
        || ps.number_set_ids() != existing_ids + 2
        || play(ps, segments, &metafile, &mut request) != 1 || ps.pel_at(sample).ok()? != before
    {
        return None;
    }
    ps.restore(saved).ok()?;
    ps.delete_set_id(ID + 1).ok()?;
    ps.delete_set_id(ID).ok()
}

#[inline(never)]
fn check_native_outline_font(gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'_>) -> Option<()> {
    use dcpu32_gpi::{logical_font::{FontAttrs, FontMatch}, MixMode};

    let address = gpi.entry_by_ordinal(190)?;
    if Some(address) != gpi.entry(b"GPICHARSTRINGAT") {
        return None;
    }
    let draw: NativeTextAt = unsafe { core::mem::transmute(address) };
    let address = gpi.entry_by_ordinal(161)?;
    if Some(address) != gpi.entry(b"GPIQUERYWIDTHTABLE") {
        return None;
    }
    let widths: extern "C" fn(&mut Gpi<'_>, &mut FontQuery<'_>) -> i32 =
        unsafe { core::mem::transmute(address) };
    let saved = ps.save().ok()?;
    let id = 253;
    if ps.create_log_font(id, Some(*b"OUTLINE "), &FontAttrs {
        face: b"Courier", code_page: 850, font_use: 4, ..FontAttrs::default()
    }).ok()? != FontMatch::Exact {
        return None;
    }
    ps.set_char_set(id).ok()?;
    let mut values = [0; 2];
    for (width, height) in [(32, 32), (12, 20)] {
        ps.set_char_box(width << 16, height << 16).ok()?;
        if widths(ps, &mut FontQuery::Widths { first: i32::from(b'A'), widths: &mut values }) != 1
            || values != [width; 2]
        {
            return None;
        }
    }
    ps.set_char_box(32 << 16, 32 << 16).ok()?;
    ps.set_char_mode(dcpu32_gpi::CM_MODE3).ok()?;
    ps.set_foreground(-2).ok()?;
    ps.set_mix(MixMode::Xor).ok()?;
    let start = Point::new(400, 220);
    let sample = Point::new(414, 231);
    let before = ps.pel_at(sample).ok()?;
    let text = TextRun { bytes: b"AO", flags: 0, rect: None, increments: &[] };
    if draw(ps, Some(&start), &text, None, None) != 1
        || ps.position() != Point::new(464, 220) || ps.pel_at(sample).ok()? == before
        || draw(ps, Some(&start), &text, None, None) != 1 || ps.pel_at(sample).ok()? != before
    {
        return None;
    }
    let direction: extern "C" fn(&mut Gpi<'_>, i32, Option<&mut SegmentStore<'_>>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(179)?) };
    let vertical_sample = Point::new(414, 170);
    let before_vertical = ps.pel_at(vertical_sample).ok()?;
    if direction(ps, dcpu32_gpi::CHDIRN_TOPBOTTOM, None) != 1
        || draw(ps, Some(&start), &text, None, None) != 1
        || ps.position() != Point::new(400, 99) || ps.pel_at(vertical_sample).ok()? == before_vertical
        || draw(ps, Some(&start), &text, None, None) != 1 || ps.pel_at(vertical_sample).ok()? != before_vertical
        || direction(ps, dcpu32_gpi::CHDIRN_DEFAULT, None) != 1
    {
        return None;
    }
    let ring = TextRun { bytes: b"O", flags: 0, rect: None, increments: &[] };
    // Courier O on an EGA memory PS in OS/2 4.99.
    let rows = [
        0x00fe00u32, 0x03ff80, 0x0783c0, 0x0c0060, 0x180030, 0x180030,
        0x300018, 0x300018, 0x70001c, 0x60000c, 0x60000c, 0x60000c,
        0x60000c, 0x60000c, 0x60000c, 0x60000c, 0x70001c, 0x300018,
        0x300018, 0x180030, 0x180030, 0x0c0060, 0x0783c0, 0x03ff80, 0x00fe00,
    ];
    let sheared_rows = [
        0x00e0, 0x03f0, 0x0718, 0x0608, 0x060c, 0x0c0c, 0x0c04, 0x0c04,
        0x1804, 0x1804, 0x1804, 0x1804, 0x1804, 0x180c, 0x180c, 0x1808,
        0x1c18, 0x0c10, 0x0e30, 0x07e0, 0x03c0, 0,
    ];
    let address = gpi.entry_by_ordinal(177)?;
    if Some(address) != gpi.entry(b"GPISETCHARSHEAR") {
        return None;
    }
    let set_shear: extern "C" fn(&mut Gpi<'_>, Option<&Point>, Option<&mut SegmentStore<'_>>) -> i32 =
        unsafe { core::mem::transmute(address) };
    let mut before_ring = [Rgb::BLACK; 25 * 25];
    for (width, height, shear, stride, rows) in [
        (24, 24, Point::new(0, 1), 25, rows.as_slice()),
        (12, 20, Point::new(1, 8), 14, sheared_rows.as_slice()),
    ] {
        ps.set_char_box(width << 16, height << 16).ok()?;
        if set_shear(ps, Some(&shear), None) != 1 {
            return None;
        }
        let pixels = &mut before_ring[..stride * rows.len()];
        let ring_point = |i| Point::new(start.x + (i % stride) as i32, start.y + (i / stride) as i32);
        for (i, pel) in pixels.iter_mut().enumerate() {
            *pel = ps.pel_at(ring_point(i)).ok()?;
        }
        if draw(ps, Some(&start), &ring, None, None) != 1
            || ps.position() != Point::new(start.x + width, start.y)
        {
            return None;
        }
        for (i, &pel) in pixels.iter().enumerate() {
            let changed = ps.pel_at(ring_point(i)).ok()? != pel;
            if changed != (rows[i / stride] & (1 << (i % stride)) != 0) {
                return None;
            }
        }
        if draw(ps, Some(&start), &ring, None, None) != 1 {
            return None;
        }
    }
    if set_shear(ps, Some(&Point::new(0, 1)), None) != 1 {
        return None;
    }
    let address = gpi.entry_by_ordinal(199)?;
    if Some(address) != gpi.entry(b"GPIMARKER") {
        return None;
    }
    let marker: extern "C" fn(&mut Gpi<'_>, Option<&Point>, Option<&mut SegmentStore<'_>>) -> i32 =
        unsafe { core::mem::transmute(address) };
    ps.set_marker_set(id).ok()?;
    ps.set_marker(b'A').ok()?;
    ps.set_marker_box(12 << 16, 12 << 16).ok()?;
    let before_marker = ps.pel_at(start).ok()?;
    if marker(ps, Some(&start), None) != 1 || ps.position() != start
        || ps.pel_at(start).ok()? == before_marker
        || marker(ps, Some(&start), None) != 1 || ps.pel_at(start).ok()? != before_marker
    {
        return None;
    }
    ps.set_marker_set(0).ok()?;
    ps.set_char_box(32 << 16, 32 << 16).ok()?;
    ps.set_char_set(0).ok()?;
    ps.delete_set_id(i32::from(id)).ok()?;
    if ps.create_log_font(id, Some(*b"SANS    "), &FontAttrs {
        face: b"SANS", code_page: 850, font_use: 4, ..FontAttrs::default()
    }).ok()? != FontMatch::Exact {
        return None;
    }
    ps.set_char_set(id).ok()?;
    if widths(ps, &mut FontQuery::Widths { first: i32::from(b'A'), widths: &mut values }) != 1
        || values != [27; 2]
        || draw(ps, Some(&start), &text, None, None) != 1
        || ps.position() != Point::new(459, 220) || ps.pel_at(sample).ok()? == before
        || draw(ps, Some(&start), &text, None, None) != 1 || ps.pel_at(sample).ok()? != before
    {
        return None;
    }
    ps.restore(saved).ok()?;
    ps.delete_set_id(i32::from(id)).ok()
}

#[inline(never)]
fn check_native_font_module<'a>(
    gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'a>, segments: &mut SegmentStore<'_>,
    libpath: &[u8], bytes: &'a mut [u8],
    entries: &'a mut [core::mem::MaybeUninit<dcpu32_gpi::font::ImageFont<'a>>],
) -> Option<()> {
    use dcpu32_gpi::pmgre::{FontDescriptions, FontStorage, LoadFonts};
    let entry = |ordinal, name: &[u8]| {
        let address = gpi.entry_by_ordinal(ordinal)?;
        (Some(address) == gpi.entry(name)).then_some(address)
    };
    let descriptions: extern "C" fn(&mut FontDescriptions<'_>) -> i32 =
        unsafe { core::mem::transmute(entry(170, b"GPIQUERYFONTFILEDESCRIPTIONS")?) };
    let load: for<'font> extern "C" fn(&mut Gpi<'font>, &mut LoadFonts<'_, 'font>) -> i32 =
        unsafe { core::mem::transmute(entry(152, b"GPILOADFONTS")?) };
    let unload: NativeUnloadFonts = unsafe { core::mem::transmute(entry(153, b"GPIUNLOADFONTS")?) };
    let mut names = [[[0xff; 32]; 2]; 2];
    let mut description = FontDescriptions { name: b"FONTS", libpath, scratch: bytes,
        entries: &mut names[..1], written: 0, file_error: 0 };
    match descriptions(&mut description) {
        -1 if description.file_error == dcpu32_user::ENOENT => return Some(()),
        17 if description.written == 1 => (),
        _ => return None,
    }
    if &names[0][1][..8] != b"Courier\0" || names[1] != [[0xff; 32]; 2] { return None; }
    let mut loaded = None;
    let mut request = LoadFonts { name: b"FONTS", libpath,
        storage: Some(FontStorage { bytes, entries }), loaded: &mut loaded, file_error: 0 };
    if load(ps, &mut request) != 1 || request.loaded.as_ref().map(|fonts| fonts.len()) != Some(18) {
        return None;
    }
    let mode = segments.draw_mode();
    segments.set_draw_mode(DrawMode::Draw).ok()?;
    check_native_outline_font(gpi, ps)?;
    check_metafile_font_playback(gpi, ps, segments)?;
    check_native_recorded_text(gpi, ps, segments, loaded?)?;
    check_metafile_bitmap_playback(gpi, ps, segments)?;
    segments.set_draw_mode(mode).ok()?;
    check_native_font_lifecycle(gpi, ps, segments, unload, &mut loaded)?;
    if unload(ps, &mut loaded) != 1 || loaded.is_some() || unload(ps, &mut loaded) != 0
        || ps.query_fonts(2, None, 0, &mut []) != Ok((0, 0))
    {
        return None;
    }
    Some(())
}

#[inline(never)]
fn check_public_fonts(gpi: &gpi_files::NativeModule<'_>, bytes: &mut [u8]) -> Option<()> {
    use dcpu32_gpi::logical_font::FontCatalog;
    use dcpu32_gpi::pmgre::{FontStorage, PublicFontRequest};
    use dcpu32_user::{close, exit, fork, pipe, waitpid, ENOENT};

    fn public_count(bytes: &mut [u8]) -> Option<usize> {
        let mut entries = [const { core::mem::MaybeUninit::uninit() }; 18];
        let public = gpi_files::read_public_fonts(FontStorage { bytes, entries: &mut entries }).ok()?;
        let catalog = FontCatalog { public, private: &[] };
        catalog.query_fonts(1, None, 0, &mut []).ok().map(|(_, total)| total)
    }

    #[inline(never)]
    fn use_public_font(bytes: &mut [u8], ready: i32, proceed: i32) -> Option<()> {
        use dcpu32_gpi::device::{NativeDc, NativeDevice, GPIF_LONG, PU_PELS};
        use dcpu32_gpi::logical_font::FontAttrs;
        use dcpu32_programs::io::read_byte;

        let mut entries = [const { core::mem::MaybeUninit::uninit() }; 18];
        let public = gpi_files::read_public_fonts(FontStorage { bytes, entries: &mut entries }).ok()?;
        if public.len() != 18 {
            return None;
        }
        let mut state = presentation_storage();
        let dc = NativeDc::default();
        let mut device = NativeDevice::unopened(&dc, &mut state).ok()?;
        let ps = device.create(Point::new(1, 1), GPIF_LONG | PU_PELS).ok()?;
        ps.set_font_catalog(FontCatalog { public, private: &[] }).ok()?;
        ps.create_log_font(1, None, &FontAttrs::default()).ok()?;
        ps.set_char_set(1).ok()?;
        write_all(ready, &[1]).ok()?;
        if read_byte(proceed).ok()? != Some(1) || ps.current_font().ok()?.face() != b"Courier" {
            return None;
        }
        ps.set_char_set(0).ok()?;
        ps.delete_set_id(1).ok()
    }

    let load = gpi.entry_by_ordinal(278)?;
    let unload = gpi.entry_by_ordinal(279)?;
    if Some(load) != gpi.entry(b"GPILOADPUBLICFONTS") || Some(unload) != gpi.entry(b"GPIUNLOADPUBLICFONTS") {
        return None;
    }
    let load: extern "C" fn(&mut PublicFontRequest<'_>) -> i32 = unsafe { core::mem::transmute(load) };
    let unload: extern "C" fn(&mut PublicFontRequest<'_>) -> i32 = unsafe { core::mem::transmute(unload) };
    let mut add = PublicFontRequest {
        name: b"FONTS", libpath: b"/OS2/DLL", scratch: Some(bytes), file_error: 0,
    };
    if load(&mut add) != 1 {
        return (add.file_error == ENOENT).then_some(());
    }
    if load(&mut add) != 1 {
        return None;
    }
    let (ready_in, ready_out) = pipe().ok()?;
    let (proceed_in, proceed_out) = pipe().ok()?;
    let child = fork().ok()?;
    if child == 0 {
        let _ = close(ready_in);
        let _ = close(proceed_out);
        exit(i32::from(use_public_font(bytes, ready_out, proceed_in).is_none()));
    }
    let _ = close(ready_out);
    let _ = close(proceed_in);
    let checked = (|| {
        if dcpu32_programs::io::read_byte(ready_in).ok()? != Some(1) {
            return None;
        }
        let mut remove = PublicFontRequest { name: b"fonts", libpath: b"", scratch: None, file_error: 0 };
        if unload(&mut remove) != 1 || public_count(bytes) != Some(18)
            || unload(&mut remove) != 1 || public_count(bytes) != Some(0)
            || unload(&mut remove) != 0 || remove.file_error != ENOENT
        {
            return None;
        }
        write_all(proceed_out, &[1]).ok()
    })();
    let _ = close(proceed_out);
    let _ = close(ready_in);
    if waitpid(child, 0).ok()? != (child, 0) || checked.is_none() {
        return None;
    }
    write_all(1, b"native public GPI fonts shared across processes\n").ok()
}

#[inline(never)]
fn presentation_storage<'a>() -> Box<Option<Gpi<'a>>> {
    Box::write(Box::new_uninit(), None)
}

type NativeBitBlt = unsafe extern "C" fn(
    &mut Gpi<'_>, &mut dcpu32_gpi::pmgre::BlitSource<'_, '_>, i32, *const Point, i32, u32,
) -> i32;

#[inline(never)]
fn check_native_bitmaps<'a>(
    gpi: &gpi_files::NativeModule<'_>, memory: &mut Gpi<'a>,
    request: &mut dcpu32_gpi::pmgre::CreateBitmap<'_, 'a>,
) -> Option<()> {
    use dcpu32_gpi::{bitmap::Bitmap, pmgre::{BitmapScans, BlitSource, CreateBitmap, CBM_INIT}};
    let entry = |ordinal, name: &[u8]| {
        let address = gpi.entry_by_ordinal(ordinal)?;
        (Some(address) == gpi.entry(name)).then_some(address)
    };
    let delete: extern "C" fn(&mut Option<Bitmap<'_>>) -> i32 =
        unsafe { core::mem::transmute(entry(207, b"GPIDELETEBITMAP")?) };
    let create: extern "C" fn(&mut Gpi<'_>, u32, &mut CreateBitmap<'_, '_>) -> i32 =
        unsafe { core::mem::transmute(entry(206, b"GPICREATEBITMAP")?) };
    type Transfer = extern "C" fn(&mut Gpi<'_>, i32, i32, &mut BitmapScans<'_>) -> i32;
    let set_bits: Transfer = unsafe { core::mem::transmute(entry(213, b"GPISETBITMAPBITS")?) };
    let query_bits: Transfer = unsafe { core::mem::transmute(entry(214, b"GPIQUERYBITMAPBITS")?) };
    let bit_blt: NativeBitBlt = unsafe { core::mem::transmute(entry(215, b"GPIBITBLT")?) };
    let select: for<'bitmap> extern "C" fn(&mut Gpi<'bitmap>, &mut Option<Bitmap<'bitmap>>) -> i32 =
        unsafe { core::mem::transmute(entry(208, b"GPISETBITMAP")?) };
    let set_size: extern "C" fn(Option<&Bitmap<'_>>, Option<&Point>) -> i32 =
        unsafe { core::mem::transmute(entry(209, b"GPISETBITMAPDIMENSION")?) };
    let query_size: extern "C" fn(Option<&Bitmap<'_>>, Option<&mut Point>) -> i32 =
        unsafe { core::mem::transmute(entry(210, b"GPIQUERYBITMAPDIMENSION")?) };
    let query_info: extern "C" fn(Option<&Bitmap<'_>>, Option<&mut [u8; 12]>) -> i32 =
        unsafe { core::mem::transmute(entry(212, b"GPIQUERYBITMAPPARAMETERS")?) };
    let set_line_type: extern "C" fn(&mut Gpi<'_>, i32, Option<&mut SegmentStore<'_>>) -> i32 =
        unsafe { core::mem::transmute(entry(116, b"GPISETLINETYPE")?) };
    let line: extern "C" fn(&mut Gpi<'_>, Option<&Point>, Option<&mut SegmentStore<'_>>) -> i32 =
        unsafe { core::mem::transmute(entry(129, b"GPILINE")?) };
    let set_marker_box: extern "C" fn(&mut Gpi<'_>, Option<&Point>, Option<&mut SegmentStore<'_>>) -> i32 =
        unsafe { core::mem::transmute(entry(197, b"GPISETMARKERBOX")?) };
    let marker: extern "C" fn(&mut Gpi<'_>, Option<&Point>, Option<&mut SegmentStore<'_>>) -> i32 =
        unsafe { core::mem::transmute(entry(199, b"GPIMARKER")?) };

    let mut size = Point::new(-1, -1);
    let physical = Point::new(305, 197);
    let mut header = [0xff; 12];
    let initial = request.initial;
    request.initial = Some((&[0x20], &[Rgb::BLACK, Rgb::WHITE]));
    if create(memory, CBM_INIT, request) != 0 || request.slot.is_some() || request.storage.is_none()
    {
        return None;
    }
    request.initial = initial;
    if create(memory, CBM_INIT, request) != 1 || request.storage.is_some() { return None; }
    let slot = &mut *request.slot;
    if query_size(slot.as_ref(), Some(&mut size)) != 1 || size != Point::default()
        || set_size(slot.as_ref(), Some(&physical)) != 1
        || query_size(slot.as_ref(), Some(&mut size)) != 1 || size != physical
        || query_size(None, Some(&mut size)) != 0 || size != physical
        || query_info(slot.as_ref(), None) != 0
        || query_info(slot.as_ref(), Some(&mut header)) != 1
        || header != [12, 0, 0, 0, 3, 0, 2, 0, 1, 0, 1, 0]
    {
        return None;
    }

    let info = request.format;
    let mut deleted = Some(Bitmap::new(info, &[Rgb::BLACK, Rgb::WHITE], &[0; 8]).ok()?);
    if select(memory, slot) != 1 || slot.is_some() || memory.width() != 3 || memory.height() != 2 {
        return None;
    }
    memory.set_foreground(-2).ok()?;
    memory.set_pel_at(Point::default()).ok()?;
    let mut scans = [0; 8];
    let mut table = [Rgb::BLACK; 2];
    let mut write = BitmapScans::Write {
        format: info, palette: &[Rgb::BLACK, Rgb::WHITE], bytes: &[0x40, 0, 0, 0],
    };
    if set_bits(memory, -1, 1, &mut write) != -1 || set_bits(memory, 1, 1, &mut write) != 1
        || query_bits(memory, 0, 2, &mut write) != -1
        || query_bits(memory, 0, 2, &mut BitmapScans::Read { bits: 1, palette: &mut table, bytes: &mut scans }) != 2
        || scans != [0xa0, 0, 0, 0, 0x40, 0, 0, 0] || table != [Rgb::BLACK, Rgb::WHITE]
    {
        return None;
    }

    let points = [Point::new(1, 0), Point::new(3, 1), Point::default()];
    let mut scratch = [0; 6];
    let mut source = BlitSource::WithinTarget(&mut scratch);
    if unsafe { bit_blt(memory, &mut source, 3, points.as_ptr(), 0x100, 2) } != 0
        || unsafe { bit_blt(memory, &mut source, 3, points.as_ptr(), 0xcc, 3) } != 0
        || unsafe { bit_blt(memory, &mut source, 3, points.as_ptr(), 0xcc, 2) } != 1
        || query_bits(memory, 0, 2, &mut BitmapScans::Read { bits: 1, palette: &mut table, bytes: &mut scans }) != 2
        || scans != [0xc0, 0, 0, 0, 0x40, 0, 0, 0]
    {
        return None;
    }
    memory.set_position(Point::default()).ok()?;
    if set_line_type(memory, 1, None) != 1
        || line(memory, Some(&Point::new(2, 0)), None) != 1
        || query_bits(memory, 0, 2, &mut BitmapScans::Read { bits: 1, palette: &mut table, bytes: &mut scans }) != 2
        || scans != [0xe0, 0, 0, 0, 0x40, 0, 0, 0]
        || set_bits(memory, 0, 2, &mut BitmapScans::Write { format: info, palette: &table, bytes: &[0; 8] }) != 2
        || set_marker_box(memory, Some(&Point::new(-1, 5 << 16)), None) != 1
        || marker(memory, Some(&Point::new(1, 0)), None) != 1
        || query_bits(memory, 0, 2, &mut BitmapScans::Read { bits: 1, palette: &mut table, bytes: &mut scans }) != 2
        || scans != [0x40, 0, 0, 0, 0xa0, 0, 0, 0]
        || set_bits(memory, 0, 2, &mut BitmapScans::Write {
            format: info, palette: &table, bytes: &[0xa0, 0, 0, 0, 0x40, 0, 0, 0],
        }) != 2
        || select(memory, slot) != 1 || memory.width() != 0
        || query_size(slot.as_ref(), Some(&mut size)) != 1 || size != physical
        || delete(&mut deleted) != 1 || deleted.is_some() || delete(&mut deleted) != 0
    {
        return None;
    }
    Some(())
}

fn check_native_modules(
    ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>,
    gpi: &gpi_files::NativeModule<'_>, gre: &gpi_files::NativeModule<'_>, display_hdc: *const (),
) -> Option<()> {
    use dcpu32_gpi::arc::ArcParams;
    type SetArc = extern "C" fn(&mut Gpi<'_>, Option<&ArcParams>, Option<&mut SegmentStore<'_>>) -> i32;
    type QueryArc = extern "C" fn(&Gpi<'_>, Option<&mut ArcParams>) -> i32;
    let drawing_entry = |ordinal, name: &[u8]| {
        let address = gpi.entry_by_ordinal(ordinal)?;
        (Some(address) == gpi.entry(name)).then_some(address)
    };
    let set_cp: extern "C" fn(&mut Gpi<'_>, u16) -> i32 =
        unsafe { core::mem::transmute(drawing_entry(164, b"GPISETCP")?) };
    let query_cp: extern "C" fn(&Gpi<'_>) -> u16 =
        unsafe { core::mem::transmute(drawing_entry(165, b"GPIQUERYCP")?) };
    let default_page = ps.query_cp();
    if query_cp(ps) != default_page || set_cp(ps, 500) != 1 || query_cp(ps) != 500
        || set_cp(ps, 0) != 0 || set_cp(ps, 999) != 0 || query_cp(ps) != 500
        || set_cp(ps, default_page) != 1 || query_cp(ps) != default_page
    {
        return None;
    }
    let query_formats: unsafe extern "C" fn(&mut Gpi<'_>, i32, *mut i32) -> i32 =
        unsafe { core::mem::transmute(drawing_entry(211, b"GPIQUERYDEVICEBITMAPFORMATS")?) };
    let mut formats = [-1; 12];
    if unsafe { query_formats(ps, 10, formats.as_mut_ptr()) } != 1
        || formats != [1, 1, 1, 4, 1, 8, 1, 24, 0, 0, -1, -1]
        || unsafe { query_formats(ps, 3, formats.as_mut_ptr()) } != 0
        || unsafe { query_formats(ps, -2, formats.as_mut_ptr()) } != 0
        || unsafe { query_formats(ps, 2, core::ptr::null_mut()) } != 0
        || unsafe { query_formats(ps, 0, core::ptr::null_mut()) } != 1
        || formats != [1, 1, 1, 4, 1, 8, 1, 24, 0, 0, -1, -1]
    {
        return None;
    }
    use dcpu32_gpi::device::NativeDc;
    type QueryCaps = unsafe extern "C" fn(Option<&NativeDc<'_>>, i32, i32, *mut i32) -> i32;
    let query_caps: QueryCaps = unsafe { core::mem::transmute(drawing_entry(6, b"DEVQUERYCAPS")?) };
    type QueryDevice = extern "C" fn(Option<&Gpi<'_>>) -> *const ();
    let query_device: QueryDevice = unsafe { core::mem::transmute(drawing_entry(255, b"GPIQUERYDEVICE")?) };
    let dc = query_device(Some(ps));
    if dc != display_hdc { return None; }
    let dc = unsafe { dc.cast::<NativeDc<'_>>().as_ref() };
    let mut caps = [0; 6];
    let count = caps.len() as i32;
    let width_cap = dcpu32_gpi::device::CAPS_WIDTH;
    if unsafe { query_caps(dc, width_cap, count, caps.as_mut_ptr()) } != 1
        || caps != [720, 348, 80, 24, 3000, 2486]
        || unsafe { query_caps(dc, -1, count, caps.as_mut_ptr()) } != 0
        || unsafe { query_caps(dc, width_cap, -1, caps.as_mut_ptr()) } != 0
        || unsafe { query_caps(dc, width_cap, count, core::ptr::null_mut()) } != 0
        || unsafe { query_caps(None, width_cap, count, caps.as_mut_ptr()) } != 0
        || caps != [720, 348, 80, 24, 3000, 2486]
    {
        return None;
    }
    let begin_area: extern "C" fn(&mut Gpi<'_>, u32) -> i32 =
        unsafe { core::mem::transmute(drawing_entry(150, b"GPIBEGINAREA")?) };
    let end_area: extern "C" fn(&mut Gpi<'_>) -> i32 =
        unsafe { core::mem::transmute(drawing_entry(151, b"GPIENDAREA")?) };
    let erase: extern "C" fn(&mut Gpi<'_>) -> i32 =
        unsafe { core::mem::transmute(drawing_entry(16, b"GPIERASE")?) };
    let probe = Point::new(4, 4);
    let initial = ps.foreground();
    ps.set_foreground(-2).ok()?;
    ps.set_pel_at(probe).ok()?;
    ps.set_foreground(initial).ok()?;
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_DISPLAY, 0).ok()?;
    if ps.pel_at(probe) != Ok(Rgb::WHITE) || erase(ps) != 1 || ps.pel_at(probe) != Ok(Rgb::BLACK) {
        return None;
    }
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_DISPLAY, 1).ok()?;
    type DrawBox = extern "C" fn(&mut Gpi<'_>, i32, Option<&Point>, i32, i32, Option<&mut SegmentStore<'_>>) -> i32;
    let draw_box: DrawBox = unsafe { core::mem::transmute(drawing_entry(131, b"GPIBOX")?) };
    let position_before_box = ps.position();
    let start = Point::new(280, 20);
    let end = Point::new(283, 23);
    ps.set_position(start).ok()?;
    if draw_box(ps, 2, Some(&end), 0, 0, None) != 1 || ps.pel_at(Point::new(281, 21)) != Ok(Rgb::BLACK)
        || draw_box(ps, 1, Some(&end), 0, 0, None) != 1 || ps.pel_at(Point::new(281, 21)) != Ok(Rgb::WHITE)
        || draw_box(ps, 3, Some(&end), 2, 0, None) != 1 || ps.position() != start
        || draw_box(ps, 3, Some(&end), 2, 2, None) != 1 || ps.position() != start
        || draw_box(ps, 3, Some(&end), 2, -2, None) != 0 || draw_box(ps, 0, Some(&end), 0, 0, None) != 0
    {
        return None;
    }
    ps.set_position(position_before_box).ok()?;
    if end_area(ps) != 0 || begin_area(ps, 4) != 0 { return None; }
    for (x, options, center_color) in [(320, 0, Rgb::BLACK), (332, 3, Rgb::WHITE)] {
        if begin_area(ps, options) != 1 || begin_area(ps, options) != 0 { return None; }
        for (left, bottom, right, top) in [(x, 30, x + 6, 36), (x + 2, 32, x + 4, 34)] {
            ps.set_position(Point::new(left, bottom)).ok()?;
            ps.poly_line(&[Point::new(right, bottom), Point::new(right, top), Point::new(left, top)]).ok()?;
        }
        let center = Point::new(x + 3, 33);
        if ps.pel_at(Point::new(x + 1, 31)) != Ok(Rgb::BLACK) || end_area(ps) != 1
            || ps.pel_at(center) != Ok(center_color) || ps.position() != Point::new(x + 2, 32)
        {
            return None;
        }
    }
    ps.set_position(position_before_box).ok()?;
    let set = gpi.entry_by_ordinal(134)?;
    let query = gpi.entry_by_ordinal(135)?;
    if set != gpi.entry(b"GPISETARCPARAMS")? || query != gpi.entry(b"GPIQUERYARCPARAMS")? { return None; }
    let set_arc: SetArc = unsafe { core::mem::transmute(set) };
    let query_arc: QueryArc = unsafe { core::mem::transmute(query) };
    let previous = ps.arc_params();
    let arc = ArcParams { p: 3, q: -5, r: 7, s: -2 };
    let mut result = ArcParams::CIRCLE;
    if set_arc(ps, Some(&arc), None) != 1 || set_arc(ps, None, None) != 0 || query_arc(ps, None) != 0
        || query_arc(ps, Some(&mut result)) != 1 || result != arc { return None; }
    type PartialArc = for<'a> extern "C" fn(
        &mut Gpi<'_>, Option<&Point>, i32, i32, i32, Option<&mut SegmentStore<'a>>,
        Option<&mut PolylineStorage<'a>>,
    ) -> i32;
    let partial_arc: PartialArc = unsafe { core::mem::transmute(drawing_entry(138, b"GPIPARTIALARC")?) };
    let center = Point::new(10, 10);
    let origin = ps.position();
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_DISPLAY, 0).ok()?;
    if partial_arc(ps, Some(&center), 1 << 16, 0, 0, None, None) != 1 || ps.position() != Point::new(13, 8)
        || partial_arc(ps, Some(&center), 1 << 16, 0, 90 << 16, None, None) != 1 || ps.position() != Point::new(17, 5)
        || partial_arc(ps, Some(&center), 1 << 16, 0, -1, None, None) != 0 || ps.position() != Point::new(17, 5)
    {
        return None;
    }
    ps.set_position(origin).ok()?;
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_DISPLAY, 1).ok()?;
    if set_arc(ps, Some(&previous), None) != 1 { return None; }
    type FullArc = extern "C" fn(&mut Gpi<'_>, i32, i32, Option<&mut SegmentStore<'_>>) -> i32;
    let full_arc: FullArc = unsafe { core::mem::transmute(drawing_entry(137, b"GPIFULLARC")?) };
    let circle_center = Point::new(100, 12);
    ps.set_position(circle_center).ok()?;
    if full_arc(ps, 2, 1 << 16, None) != 1 || full_arc(ps, 2, 0, None) != 0
        || full_arc(ps, 0, 1 << 16, None) != 0 || ps.position() != circle_center
    {
        return None;
    }
    ps.set_position(origin).ok()?;
    type Move = extern "C" fn(&mut Gpi<'_>, Option<&Point>) -> i32;
    type SegmentPoint = extern "C" fn(&mut Gpi<'_>, Option<&Point>, Option<&mut SegmentStore<'_>>) -> i32;
    if gre.entry_by_ordinal(17)? != gre.entry(b"GREENTRY7")? { return None; }
    let set_symbol: extern "C" fn(&mut Gpi<'_>, i32, Option<&mut SegmentStore<'_>>) -> i32 =
        unsafe { core::mem::transmute(drawing_entry(195, b"GPISETMARKER")?) };
    let get_symbol: extern "C" fn(&Gpi<'_>) -> i32 =
        unsafe { core::mem::transmute(drawing_entry(196, b"GPIQUERYMARKER")?) };
    let set_box: SegmentPoint = unsafe { core::mem::transmute(drawing_entry(197, b"GPISETMARKERBOX")?) };
    let get_box: extern "C" fn(&Gpi<'_>, Option<&mut Point>, Option<&SegmentStore<'_>>) -> i32 =
        unsafe { core::mem::transmute(drawing_entry(198, b"GPIQUERYMARKERBOX")?) };
    let mut previous_box = Point::default();
    let mut actual = Point::default();
    let size = Point::new(5 << 16, (9 << 16) + 32768);
    if get_box(ps, Some(&mut previous_box), None) != 1 || set_box(ps, Some(&size), None) != 1
        || set_box(ps, Some(&Point::new(-1, size.y)), None) != 0 || get_box(ps, Some(&mut actual), None) != 1
        || actual != size || set_box(ps, Some(&previous_box), None) != 1 || get_box(ps, None, None) != 0
        || set_symbol(ps, 2, None) != 1 || get_symbol(ps) != 2 || set_symbol(ps, 256, None) != 0
        || get_symbol(ps) != 2 || set_symbol(ps, 0, None) != 1 || get_symbol(ps) != 0 { return None; }
    let set_box_mode: extern "C" fn(&mut Gpi<'_>, i32) -> i32 =
        unsafe { core::mem::transmute(drawing_entry(94, b"GPISETATTRMODE")?) };
    let pop_box: extern "C" fn(&mut Gpi<'_>, i32, Option<&mut SegmentStore<'_>>) -> i32 =
        unsafe { core::mem::transmute(drawing_entry(96, b"GPIPOP")?) };
    if set_box_mode(ps, 1) != 1 || set_box(ps, Some(&size), None) != 1
        || pop_box(ps, 1, None) != 1 || ps.marker_box() != (previous_box.x, previous_box.y)
    { return None; }
    let marker_box_mode = segments.draw_mode();
    segments.set_draw_mode(DrawMode::Retain).ok()?;
    segments.open(87).ok()?;
    let integral = Point::new(5 << 16, 9 << 16);
    if set_box(ps, Some(&size), Some(segments)) != 0 || set_box(ps, Some(&integral), Some(segments)) != 1
        || get_box(ps, Some(&mut actual), Some(segments)) != 0 || actual != size
        || pop_box(ps, 1, Some(segments)) != 1 || set_box_mode(ps, 0) != 1
    { return None; }
    segments.close().ok()?;
    let mut marker_box_orders = [0; 14];
    if segments.get_data(87, &mut 0, &mut None, &mut marker_box_orders) != Ok(14)
        || marker_box_orders != [0x77, 10, 5, 0, 0, 0, 9, 0, 0, 0, 0x80, 0, 0x3f, 0]
    { return None; }
    segments.delete_segment(87).ok()?;
    segments.set_draw_mode(marker_box_mode).ok()?;
    if gre.entry_by_ordinal(15)? != gre.entry(b"GREENTRY5")? { return None; }
    type PolyLine = for<'a> unsafe extern "C" fn(
        &mut Gpi<'_>, i32, *const Point, Option<&mut SegmentStore<'a>>, Option<&mut PolylineStorage<'a>>,
    ) -> i32;
    let marker: SegmentPoint = unsafe { core::mem::transmute(drawing_entry(199, b"GPIMARKER")?) };
    let poly_marker: PolyLine = unsafe { core::mem::transmute(drawing_entry(200, b"GPIPOLYMARKER")?) };
    let before = ps.position();
    if set_symbol(ps, 2, None) != 1 || marker(ps, Some(&Point::new(120, 12)), None) != 1
        || marker(ps, None, None) != 0 || ps.position() != Point::new(120, 12)
        || set_symbol(ps, 9, None) != 1 {
        return None;
    }
    let dots = [Point::new(128, 11), Point::new(129, 13)];
    if unsafe { poly_marker(ps, dots.len() as i32, dots.as_ptr(), None, None) } != 1
        || unsafe { poly_marker(ps, 0, core::ptr::null(), None, None) } != 1
        || ps.position() != dots[1] || set_symbol(ps, 0, None) != 1 {
        return None;
    }
    let move_to: SegmentPoint = unsafe { core::mem::transmute(drawing_entry(128, b"GPIMOVE")?) };
    let line: SegmentPoint = unsafe { core::mem::transmute(drawing_entry(129, b"GPILINE")?) };
    let poly_line: PolyLine = unsafe { core::mem::transmute(drawing_entry(130, b"GPIPOLYLINE")?) };
    let fillet: PolyLine = unsafe { core::mem::transmute(drawing_entry(139, b"GPIPOLYFILLET")?) };
    let fillet_sharp: for<'a> unsafe extern "C" fn(
        &mut Gpi<'_>, i32, *const Point, *const i32, Option<&mut SegmentStore<'a>>,
        Option<&mut PolylineStorage<'a>>,
    ) -> i32 =
        unsafe { core::mem::transmute(drawing_entry(140, b"GPIPOLYFILLETSHARP")?) };
    let spline: PolyLine = unsafe { core::mem::transmute(drawing_entry(141, b"GPIPOLYSPLINE")?) };
    ps.set_position(Point::new(182, 10)).ok()?;
    let corner = Point::new(184, 10);
    if line(ps, None, None) != 0 || line(ps, Some(&corner), None) != 1 || ps.position() != corner {
        return None;
    }
    let ends = [Point::new(185, 10), Point::new(185, 12)];
    if unsafe { poly_line(ps, 2, ends.as_ptr(), None, None) } != 1 || ps.position() != ends[1] {
        return None;
    }
    let start = Point::new(187, 8);
    let controls = [Point::new(188, 8), Point::new(189, 8), Point::new(190, 8)];
    ps.set_position(start).ok()?;
    if unsafe { spline(ps, 2, controls.as_ptr(), None, None) } != 0 || ps.position() != start
        || unsafe { spline(ps, 3, controls.as_ptr(), None, None) } != 1 || ps.position() != controls[2] {
        return None;
    }
    ps.set_position(before).ok()?;
    type SetPaint = extern "C" fn(&mut Gpi<'_>, i32, Option<&mut SegmentStore<'_>>) -> i32;
    let set_color: SetPaint = unsafe { core::mem::transmute(drawing_entry(108, b"GPISETCOLOR")?) };
    let set_back_color: SetPaint = unsafe { core::mem::transmute(drawing_entry(110, b"GPISETBACKCOLOR")?) };
    let set_pel: Move = unsafe { core::mem::transmute(drawing_entry(216, b"GPISETPEL")?) };
    let query_pel: Move = unsafe { core::mem::transmute(drawing_entry(217, b"GPIQUERYPEL")?) };
    let pel = Point::new(192, 12);
    let clipped = Point::new(-1, 12);
    let original_ink = ps.foreground();
    if set_color(ps, -2, None) != 1 { return None; }
    if query_pel(ps, Some(&pel)) != ps.query_color_index(0, 0).ok()?
        || set_pel(ps, Some(&pel)) != 1
        || query_pel(ps, Some(&pel)) != ps.query_color_index(0, 0xffffff).ok()?
        || set_pel(ps, Some(&clipped)) != 1 || query_pel(ps, Some(&clipped)) != -1
        || set_pel(ps, None) != 0 || query_pel(ps, None) != -1
        || ps.position() != before
    {
        return None;
    }
    if set_color(ps, original_ink, None) != 1 { return None; }
    use dcpu32_gpi::Rect;
    let reset_bounds: extern "C" fn(&mut Gpi<'_>) -> i32 =
        unsafe { core::mem::transmute(drawing_entry(42, b"GPIRESETBOUNDARYDATA")?) };
    let query_bounds: extern "C" fn(&mut Gpi<'_>, Option<&mut Rect>) -> i32 =
        unsafe { core::mem::transmute(drawing_entry(43, b"GPIQUERYBOUNDARYDATA")?) };
    let mut bounds = Rect::default();
    let empty = Rect::new(i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    if reset_bounds(ps) != 1 || query_bounds(ps, Some(&mut bounds)) != 1 || bounds != empty {
        return None;
    }
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_BOUNDARY, 1).ok()?;
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_DISPLAY, 0).ok()?;
    ps.set_position(Point::new(-8, 24)).ok()?;
    let end = Point::new(4, -3);
    if line(ps, Some(&end), None) != 1 || query_bounds(ps, None) != 0
        || query_bounds(ps, Some(&mut bounds)) != 1 || bounds != Rect::new(-8, -3, 4, 24)
        || reset_bounds(ps) != 1 || query_bounds(ps, Some(&mut bounds)) != 1
        || bounds != empty || ps.position() != end
    {
        return None;
    }
    let fillet_points = [Point::new(8, 8), Point::new(16, 0)];
    ps.set_position(Point::default()).ok()?;
    if unsafe { fillet(ps, 1, fillet_points.as_ptr(), None, None) } != 0
        || unsafe { fillet_sharp(ps, 2, fillet_points.as_ptr(), core::ptr::null(), None, None) } != 0
        || unsafe { fillet_sharp(ps, 1, fillet_points.as_ptr(), &0, None, None) } != 0
        || unsafe { fillet_sharp(ps, 2, fillet_points.as_ptr(), &-1, None, None) } != 0
        || ps.position() != Point::default()
        || query_bounds(ps, Some(&mut bounds)) != 1 || bounds != empty
        || unsafe { fillet(ps, 2, fillet_points.as_ptr(), None, None) } != 1
        || ps.position() != fillet_points[1]
        || query_bounds(ps, Some(&mut bounds)) != 1 || bounds != Rect::new(0, 0, 16, 3)
        || reset_bounds(ps) != 1
    {
        return None;
    }
    ps.set_position(Point::default()).ok()?;
    if unsafe { fillet_sharp(ps, 2, fillet_points.as_ptr(), &0, None, None) } != 1
        || ps.position() != fillet_points[1]
        || query_bounds(ps, Some(&mut bounds)) != 1 || bounds != Rect::new(0, 0, 16, 0)
        || reset_bounds(ps) != 1
    {
        return None;
    }
    let aperture_size = ps.pick_aperture_size();
    let aperture_position = ps.pick_aperture_position();
    ps.set_pick_aperture_size(2, Some(Point::new(3, 3))).ok()?;
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_CORRELATE, 1).ok()?;
    for (point, smooth, sharp) in [(Point::new(8, 4), 2, 1), (Point::new(8, 0), 1, 2)] {
        ps.set_pick_aperture_position(point).ok()?;
        ps.set_position(Point::default()).ok()?;
        if unsafe { fillet(ps, 2, fillet_points.as_ptr(), None, None) } != smooth
            || ps.position() != fillet_points[1]
        {
            return None;
        }
        ps.set_position(Point::default()).ok()?;
        if unsafe { fillet_sharp(ps, 2, fillet_points.as_ptr(), &0, None, None) } != sharp
            || ps.position() != fillet_points[1]
        {
            return None;
        }
    }
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_CORRELATE, 0).ok()?;
    if reset_bounds(ps) != 1 {
        return None;
    }
    let point_arc: extern "C" fn(&mut Gpi<'_>, Option<&[Point; 2]>, Option<&mut SegmentStore<'_>>) -> i32 =
        unsafe { core::mem::transmute(drawing_entry(136, b"GPIPOINTARC")?) };
    let previous_arc = ps.arc_params();
    let ellipse = ArcParams { p: 2, q: 1, r: 0, s: 0 };
    let singular = ArcParams { p: 1, q: 1, r: 1, s: 1 };
    let start = Point::new(18, 10);
    let points = [Point::new(2, 10), Point::new(10, 14)];
    ps.set_position(start).ok()?;
    if point_arc(ps, None, None) != 0 || ps.position() != start
        || set_arc(ps, Some(&singular), None) != 0 || ps.arc_params() != previous_arc
        || set_arc(ps, Some(&ellipse), None) != 1
        || point_arc(ps, Some(&points), None) != 1 || ps.position() != points[1]
        || query_bounds(ps, Some(&mut bounds)) != 1 || bounds != Rect::new(2, 6, 18, 14)
        || set_arc(ps, Some(&previous_arc), None) != 1 || reset_bounds(ps) != 1
    {
        return None;
    }
    let put_arc: for<'a> extern "C" fn(
        &mut Gpi<'_>, &mut SegmentStore<'a>, i32, Option<&mut i32>, &dcpu32_gpi::segments::SegmentData<'a>,
    ) -> i32 = unsafe { core::mem::transmute(drawing_entry(29, b"GPIPUTDATA")?) };
    let arc_orders = dcpu32_gpi::segments::SegmentData {
        bytes: &[
            0x22, 8, 2, 0, 1, 0, 0, 0, 0, 0,
            0xc6, 12, 18, 0, 10, 0, 2, 0, 10, 0, 10, 0, 14, 0,
        ],
    };
    let mut consumed = arc_orders.bytes.len() as i32;
    if put_arc(ps, segments, 2, Some(&mut consumed), &arc_orders) != 1
        || consumed as usize != arc_orders.bytes.len() || ps.position() != points[1]
        || query_bounds(ps, Some(&mut bounds)) != 1 || bounds != Rect::new(2, 6, 18, 14)
        || set_arc(ps, Some(&previous_arc), None) != 1 || reset_bounds(ps) != 1
    {
        return None;
    }
    let full_ellipse = dcpu32_gpi::segments::SegmentData {
        bytes: &[0x22, 8, 6, 0, 4, 0, 0, 0, 0, 0, 0xc7, 6, 8, 0, 7, 0, 0x80, 0],
    };
    let mut consumed = full_ellipse.bytes.len() as i32;
    if put_arc(ps, segments, 2, Some(&mut consumed), &full_ellipse) != 1
        || consumed as usize != full_ellipse.bytes.len() || ps.position() != Point::new(8, 7)
        || query_bounds(ps, Some(&mut bounds)) != 1 || bounds != Rect::new(5, 5, 11, 9)
        || set_arc(ps, Some(&previous_arc), None) != 1 || reset_bounds(ps) != 1
    {
        return None;
    }
    let partial_ellipse = dcpu32_gpi::segments::SegmentData {
        bytes: &[
            0x22, 8, 6, 0, 4, 0, 0, 0, 0, 0,
            0xe3, 18, 1, 0, 1, 0, 8, 0, 7, 0, 0x80, 0,
            0, 0, 0, 0, 0, 0, 90, 0,
            0xa1, 2, 2, 0,
        ],
    };
    let mut consumed = partial_ellipse.bytes.len() as i32;
    if put_arc(ps, segments, 2, Some(&mut consumed), &partial_ellipse) != 1
        || consumed as usize != partial_ellipse.bytes.len() || ps.position() != Point::new(10, 9)
        || query_bounds(ps, Some(&mut bounds)) != 1 || bounds != Rect::new(1, 1, 11, 9)
        || set_arc(ps, Some(&previous_arc), None) != 1 || reset_bounds(ps) != 1
    {
        return None;
    }
    let original_mode = segments.draw_mode();
    segments.set_draw_mode(DrawMode::Retain).ok()?;
    let partial_segment = 91;
    let shape = ArcParams { p: 6, q: 4, r: 0, s: 0 };
    let center = Point::new(10, 10);
    if set_arc(ps, Some(&shape), None) != 1 { return None; }
    ps.set_position(Point::new(16, 10)).ok()?;
    segments.open(partial_segment).ok()?;
    segments.set_segment_attr(partial_segment, SegmentAttr::Dynamic, false).ok()?;
    let mut storage = PolylineStorage {
        bytes: Some(unsafe { &mut *core::ptr::addr_of_mut!(PARTIAL_ARC_ORDERS) }),
    };
    if partial_arc(ps, Some(&center), 1 << 16, 0, 450 << 16, Some(segments), Some(&mut storage)) != 1
        || ps.position() != Point::new(16, 10)
        || segments.query_element_info().ok()? != (0xa3, &[][..], 44)
    {
        return None;
    }
    segments.close().ok()?;
    segments.draw_segment(partial_segment, ps).ok()?;
    if ps.position() != Point::new(10, 14) || query_bounds(ps, Some(&mut bounds)) != 1
        || bounds != Rect::new(4, 6, 16, 14) || set_arc(ps, Some(&previous_arc), None) != 1
        || reset_bounds(ps) != 1
    {
        return None;
    }
    segments.delete_segment(partial_segment).ok()?;
    let full_segment = 90;
    if set_arc(ps, Some(&shape), None) != 1 { return None; }
    ps.set_position(center).ok()?;
    segments.open(full_segment).ok()?;
    segments.set_segment_attr(full_segment, SegmentAttr::Dynamic, false).ok()?;
    if full_arc(ps, 3, 1 << 16, Some(segments)) != 1
        || ps.position() != center
        || segments.query_element_info().ok()? != (0x68, &[][..], 10)
        || query_bounds(ps, Some(&mut bounds)) != 1 || bounds != empty
    {
        return None;
    }
    segments.close().ok()?;
    segments.draw_segment(full_segment, ps).ok()?;
    if ps.position() != center || query_bounds(ps, Some(&mut bounds)) != 1
        || bounds != Rect::new(4, 6, 16, 14) || set_arc(ps, Some(&previous_arc), None) != 1
        || reset_bounds(ps) != 1
    {
        return None;
    }
    segments.delete_segment(full_segment).ok()?;
    let marker_segment = 89;
    let idle = ps.position();
    segments.open(marker_segment).ok()?;
    segments.set_segment_attr(marker_segment, SegmentAttr::Dynamic, false).ok()?;
    let mut storage = PolylineStorage {
        bytes: Some(unsafe { &mut *core::ptr::addr_of_mut!(MARKER_ORDERS) }),
    };
    if marker(ps, Some(&center), Some(segments)) != 1
        || segments.query_element_info().ok()? != (0xc2, &[][..], 10)
        || unsafe { poly_marker(ps, 2, dots.as_ptr(), Some(segments), Some(&mut storage)) } != 1
        || segments.query_element_info().ok()? != (0xc2, &[][..], 18)
        || ps.position() != idle
    {
        return None;
    }
    segments.close().ok()?;
    segments.draw_segment(marker_segment, ps).ok()?;
    if ps.position() != dots[1] || reset_bounds(ps) != 1 { return None; }
    segments.delete_segment(marker_segment).ok()?;
    let box_segment = 88;
    let first = Point::new(8, 8);
    let diagonal = Point::new(20, 18);
    ps.set_position(first).ok()?;
    segments.open(box_segment).ok()?;
    segments.set_segment_attr(box_segment, SegmentAttr::Dynamic, false).ok()?;
    if draw_box(ps, 3, Some(&diagonal), 10, 8, Some(segments)) != 1
        || segments.query_element_info().ok()? != (0x80, &[][..], 20)
        || query_bounds(ps, Some(&mut bounds)) != 1 || bounds != empty
    {
        return None;
    }
    segments.close().ok()?;
    segments.draw_segment(box_segment, ps).ok()?;
    if ps.position() != first || query_bounds(ps, Some(&mut bounds)) != 1
        || bounds != Rect::new(8, 8, 20, 18) || reset_bounds(ps) != 1
    {
        return None;
    }
    segments.delete_segment(box_segment).ok()?;
    let color_segment = 87;
    let original_background = ps.background();
    segments.open(color_segment).ok()?;
    segments.set_segment_attr(color_segment, SegmentAttr::Dynamic, false).ok()?;
    if set_color(ps, 1, Some(segments)) != 1
        || segments.query_element_info().ok()? != (0xa6, &[][..], 6)
        || set_back_color(ps, -2, Some(segments)) != 1
        || segments.query_element_info().ok()? != (0xa7, &[][..], 6)
        || ps.foreground() != original_ink || ps.background() != original_background
    {
        return None;
    }
    segments.close().ok()?;
    segments.draw_segment(color_segment, ps).ok()?;
    if ps.foreground() != 1 || ps.background() != -2
        || set_color(ps, original_ink, None) != 1
        || set_back_color(ps, original_background, None) != 1
    {
        return None;
    }
    segments.delete_segment(color_segment).ok()?;
    let arc_segment = 97;
    let initial_dynamic = segments.initial_segment_attr(SegmentAttr::Dynamic);
    segments.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    for (mode, status, count) in [(DrawMode::Retain, 1, 1), (DrawMode::DrawAndRetain, 0, 0)] {
        segments.set_draw_mode(mode).ok()?;
        segments.open(arc_segment).ok()?;
        if set_arc(ps, Some(&singular), Some(segments)) != status
            || segments.element_count(arc_segment).ok()? != count || ps.arc_params() != previous_arc
        {
            return None;
        }
        segments.close().ok()?;
        if count == 1
            && (segments.draw_segment(arc_segment, ps).is_ok() || ps.arc_params() != previous_arc)
        {
            return None;
        }
        segments.delete_segment(arc_segment).ok()?;
    }
    segments.set_initial_segment_attr(SegmentAttr::Dynamic, initial_dynamic);
    segments.set_draw_mode(DrawMode::Retain).ok()?;
    let overshoot = [Point::new(30, 25), Point::new(20, 25)];
    ps.set_position(Point::new(10, 25)).ok()?;
    if point_arc(ps, Some(&overshoot), None) != 1 || ps.position() != overshoot[1]
        || query_bounds(ps, Some(&mut bounds)) != 1 || bounds != Rect::new(10, 25, 30, 25)
        || reset_bounds(ps) != 1
    {
        return None;
    }
    segments.open(arc_segment).ok()?;
    segments.set_segment_attr(arc_segment, SegmentAttr::Dynamic, false).ok()?;
    let idle = Point::new(1, 1);
    ps.set_position(idle).ok()?;
    let tail = Point::new(20, 16);
    if move_to(ps, Some(&start), Some(segments)) != 1
        || set_arc(ps, Some(&ellipse), Some(segments)) != 1
        || point_arc(ps, Some(&points), Some(segments)) != 1
        || segments.query_element_info().ok()? != (0x86, &[][..], 18)
        || line(ps, Some(&tail), Some(segments)) != 1
        || ps.position() != idle || ps.arc_params() != previous_arc
        || query_bounds(ps, Some(&mut bounds)) != 1 || bounds != empty
        || segments.query_element_info().ok()? != (0x81, &[][..], 10)
    {
        return None;
    }
    segments.close().ok()?;
    segments.draw_segment(arc_segment, ps).ok()?;
    let mut output = [0; 32];
    let mut coordinate_format = Some(dcpu32_gpi::metafile::CoordinateFormat::PcShort);
    if ps.position() != tail || ps.arc_params() != ellipse
        || query_bounds(ps, Some(&mut bounds)) != 1 || bounds != Rect::new(2, 6, 20, 16)
        || segments.get_data(arc_segment, &mut 0, &mut coordinate_format, &mut output).ok()? != output.len()
        || output != [
            0x21, 4, 18, 0, 10, 0,
            0x22, 8, 2, 0, 1, 0, 0, 0, 0, 0,
            0x86, 8, 2, 0, 10, 0, 10, 0, 14, 0,
            0x81, 4, 20, 0, 16, 0,
        ]
        || set_arc(ps, Some(&previous_arc), None) != 1 || reset_bounds(ps) != 1
    {
        return None;
    }
    segments.delete_segment(arc_segment).ok()?;
    let polyline_segment = 96;
    segments.open(polyline_segment).ok()?;
    segments.set_segment_attr(polyline_segment, SegmentAttr::Dynamic, false).ok()?;
    let mut vertices: [Point; 32] = core::array::from_fn(|i| Point::new(i as i32 + 1, 0));
    let mut storage = PolylineStorage {
        bytes: Some(unsafe { &mut *core::ptr::addr_of_mut!(POLYLINE_ORDERS) }),
    };
    ps.set_position(Point::default()).ok()?;
    if unsafe { poly_line(ps, 32, vertices.as_ptr(), Some(segments), None) } != 0
        || unsafe { poly_line(ps, 32, vertices.as_ptr(), Some(segments), Some(&mut storage)) } != 1
        || storage.bytes.is_some() || segments.element_count(polyline_segment).ok()? != 1
        || ps.position() != Point::default()
    {
        return None;
    }
    vertices.fill(Point::new(0, 100));
    segments.close().ok()?;
    segments.draw_segment(polyline_segment, ps).ok()?;
    let mut orders = [0; 260];
    if ps.position() != Point::new(32, 0)
        || query_bounds(ps, Some(&mut bounds)) != 1 || bounds != Rect::new(0, 0, 32, 0)
        || segments.get_data(polyline_segment, &mut 0, &mut None, &mut orders).ok()? != orders.len()
        || orders[..2] != [0x81, 248] || orders[250..254] != [0x81, 8, 32, 0]
        || reset_bounds(ps) != 1
    {
        return None;
    }
    segments.delete_segment(polyline_segment).ok()?;
    let spline_segment = 95;
    segments.open(spline_segment).ok()?;
    segments.set_segment_attr(spline_segment, SegmentAttr::Dynamic, false).ok()?;
    ps.set_position(Point::default()).ok()?;
    let mut storage = PolylineStorage {
        bytes: Some(unsafe { &mut *core::ptr::addr_of_mut!(SPLINE_ORDERS) }),
    };
    let controls = [Point::new(0, 8), Point::new(8, 8), Point::new(8, 0)];
    if unsafe { spline(ps, 2, controls.as_ptr(), Some(segments), Some(&mut storage)) } != 0
        || unsafe { spline(ps, 3, controls.as_ptr(), Some(segments), Some(&mut storage)) } != 1
        || ps.position() != Point::default()
        || segments.query_element_info().ok()? != (0xa5, &[][..], 26)
    {
        return None;
    }
    segments.close().ok()?;
    segments.draw_segment(spline_segment, ps).ok()?;
    if ps.position() != controls[2] || query_bounds(ps, Some(&mut bounds)) != 1
        || bounds != Rect::new(0, 0, 8, 6) || reset_bounds(ps) != 1
    {
        return None;
    }
    segments.delete_segment(spline_segment).ok()?;
    ps.set_pick_aperture_position(Point::new(8, 4)).ok()?;
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_CORRELATE, 1).ok()?;
    let fillet_segment = 94;
    segments.open(fillet_segment).ok()?;
    segments.set_segment_attr(fillet_segment, SegmentAttr::Dynamic, false).ok()?;
    ps.set_position(Point::default()).ok()?;
    let mut storage = PolylineStorage {
        bytes: Some(unsafe { &mut *core::ptr::addr_of_mut!(FILLET_ORDERS) }),
    };
    if unsafe { fillet(ps, 2, fillet_points.as_ptr(), Some(segments), Some(&mut storage)) } != 1
        || ps.position() != Point::default()
        || segments.query_element_info().ok()? != (0x85, &[][..], 18)
    {
        return None;
    }
    segments.close().ok()?;
    segments.draw_segment(fillet_segment, ps).ok()?;
    if ps.position() != fillet_points[1] || query_bounds(ps, Some(&mut bounds)) != 1
        || bounds != Rect::new(0, 0, 16, 3) || reset_bounds(ps) != 1
    {
        return None;
    }
    segments.delete_segment(fillet_segment).ok()?;
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_CORRELATE, 0).ok()?;
    let sharp_segment = 93;
    let weight = 2 << 16;
    let mut expected = Rect::default();
    ps.set_position(Point::default()).ok()?;
    if unsafe { fillet_sharp(ps, 2, fillet_points.as_ptr(), &weight, None, None) } != 1
        || query_bounds(ps, Some(&mut expected)) != 1 || expected.top <= 4 || reset_bounds(ps) != 1
    {
        return None;
    }
    ps.set_pick_aperture_position(Point::new(8, expected.top)).ok()?;
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_CORRELATE, 1).ok()?;
    segments.set_draw_mode(DrawMode::DrawAndRetain).ok()?;
    let dynamic = segments.initial_segment_attr(SegmentAttr::Dynamic);
    segments.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    segments.open(sharp_segment).ok()?;
    segments.set_initial_segment_attr(SegmentAttr::Dynamic, dynamic);
    ps.set_position(Point::default()).ok()?;
    let mut storage = PolylineStorage {
        bytes: Some(unsafe { &mut *core::ptr::addr_of_mut!(SHARP_FILLET_ORDERS) }),
    };
    if unsafe { fillet_sharp(ps, 2, fillet_points.as_ptr(), &weight, Some(segments), Some(&mut storage)) } != 2
        || ps.position() != fillet_points[1]
        || segments.element_count(sharp_segment) != Ok(1)
        || query_bounds(ps, Some(&mut bounds)) != 1 || bounds != expected || reset_bounds(ps) != 1
    {
        return None;
    }
    segments.close().ok()?;
    ps.set_position(Point::default()).ok()?;
    segments.draw_segment(sharp_segment, ps).ok()?;
    let mut order = [0; 22];
    if ps.position() != fillet_points[1] || query_bounds(ps, Some(&mut bounds)) != 1 || bounds != expected
        || segments.get_data(sharp_segment, &mut 0, &mut None, &mut order).ok()? != order.len()
        || order[..2] != [0xa4, 20] || order[18..] != weight.to_le_bytes() || reset_bounds(ps) != 1
    {
        return None;
    }
    segments.delete_segment(sharp_segment).ok()?;
    segments.set_draw_mode(DrawMode::Retain).ok()?;
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_CORRELATE, 0).ok()?;
    ps.set_pick_aperture_size(2, Some(aperture_size)).ok()?;
    ps.set_pick_aperture_position(aperture_position).ok()?;
    let diagnostic_segment = 92;
    segments.open(diagnostic_segment).ok()?;
    let diagnostic = dcpu32_gpi::segments::SegmentData { bytes: &[0, 0x86, 4, 0, 0, 0, 0] };
    let mut consumed = diagnostic.bytes.len() as i32;
    let query_segment_error: extern "C" fn(&SegmentStore<'_>, Option<&mut i32>, Option<&mut i32>) -> i32 =
        unsafe { core::mem::transmute(drawing_entry(15, b"GPIERRORSEGMENTDATA")?) };
    let (mut segment, mut context) = (-1, -1);
    if put_arc(ps, segments, 4, Some(&mut consumed), &diagnostic) != 0 || consumed != 1
        || query_segment_error(segments, Some(&mut segment), None) != -1 || segment != -1
        || query_segment_error(segments, Some(&mut segment), Some(&mut context)) != 1
        || (segment, context) != (92, 2)
    {
        return None;
    }
    segments.close().ok()?;
    segments.delete_segment(diagnostic_segment).ok()?;
    segments.set_draw_mode(original_mode).ok()?;
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_BOUNDARY, 0).ok()?;
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_DISPLAY, 1).ok()?;
    ps.set_position(before).ok()?;
    let read = gpi.entry_by_ordinal(127)?;
    if read != gpi.entry(b"GPIQUERYCURRENTPOSITION")? || gre.entry_by_ordinal(14)? != gre.entry(b"GREENTRY4")? {
        return None;
    }
    let position: extern "C" fn(&Gpi<'_>, Option<&mut Point>, Option<&SegmentStore<'_>>) -> i32 =
        unsafe { core::mem::transmute(read) };
    let original = ps.position();
    let set_position: extern "C" fn(&mut Gpi<'_>, Option<&Point>, Option<&mut SegmentStore<'_>>) -> i32 =
        unsafe { core::mem::transmute(drawing_entry(126, b"GPISETCURRENTPOSITION")?) };
    let origin = Point::new(-41, 301);
    let target = Point::new(73, -19);
    let mut actual = Point::default();
    if set_position(ps, Some(&origin), None) != 1 || set_position(ps, None, None) != 0
        || position(ps, Some(&mut actual), None) != 1 || actual != origin
        || move_to(ps, Some(&target), None) != 1 || move_to(ps, None, None) != 0
        || position(ps, Some(&mut actual), None) != 1 || actual != target || position(ps, None, None) != 0
    {
        return None;
    }
    let set_attr_mode: extern "C" fn(&mut Gpi<'_>, i32) -> i32 =
        unsafe { core::mem::transmute(drawing_entry(94, b"GPISETATTRMODE")?) };
    let pop: extern "C" fn(&mut Gpi<'_>, i32, Option<&mut SegmentStore<'_>>) -> i32 =
        unsafe { core::mem::transmute(drawing_entry(96, b"GPIPOP")?) };
    if set_attr_mode(ps, 1) != 1 || set_position(ps, Some(&origin), None) != 1
        || move_to(ps, Some(&original), None) != 1 || pop(ps, 1, None) != 1 || ps.position() != target
    {
        return None;
    }
    let position_mode = segments.draw_mode();
    segments.set_draw_mode(DrawMode::Retain).ok()?;
    segments.open(91).ok()?;
    actual = original;
    if set_position(ps, Some(&origin), Some(segments)) != 1
        || move_to(ps, Some(&target), Some(segments)) != 1 || pop(ps, 1, Some(segments)) != 1
        || position(ps, Some(&mut actual), Some(segments)) != 0 || actual != original
        || ps.position() != target || set_attr_mode(ps, 0) != 1
    {
        return None;
    }
    segments.close().ok()?;
    let mut order = [0; 22];
    if segments.get_data(91, &mut 0, &mut None, &mut order).ok()? != order.len()
        || order[..2] != [0x61, 8] || order[10..12] != [0x21, 8] || order[20..] != [0x3f, 0]
    {
        return None;
    }
    segments.delete_segment(91).ok()?;
    segments.set_draw_mode(position_mode).ok()?;
    ps.set_position(original).ok()?;
    type QueryControl = extern "C" fn(&Gpi<'_>, i32) -> i32;
    let control = gpi.entry_by_ordinal(18)?;
    if control != gpi.entry(b"GPIQUERYDRAWCONTROL")? { return None; }
    let query: QueryControl = unsafe { core::mem::transmute(control) };
    type SetControl = extern "C" fn(&mut Gpi<'_>, &SegmentStore<'_>, i32, i32) -> i32;
    let set_control: SetControl = unsafe { core::mem::transmute(drawing_entry(17, b"GPISETDRAWCONTROL")?) };
    use dcpu32_gpi::{DCTL_BOUNDARY, DCTL_DISPLAY, DCTL_DYNAMIC, DCTL_ERASE};
    for (flag, original) in [(DCTL_DISPLAY, 1), (DCTL_BOUNDARY, 0), (DCTL_ERASE, 0), (DCTL_DYNAMIC, 0)] {
        if query(ps, flag) != original || set_control(ps, segments, flag, 1 - original) != 1
            || query(ps, flag) != 1 - original || set_control(ps, segments, flag, 2) != 0
            || query(ps, flag) != 1 - original || set_control(ps, segments, flag, original) != 1
            || query(ps, flag) != original
        {
            return None;
        }
    }
    let segment = 99;
    segments.open(segment).ok()?;
    let result = set_control(ps, segments, DCTL_DISPLAY, 0);
    segments.close().ok()?;
    segments.delete_segment(segment).ok()?;
    if result != 0 || query(ps, DCTL_DISPLAY) != 1 || set_control(ps, segments, -1, 0) != 0
        || query(ps, -1) >= 0
    {
        return None;
    }
    type QueryAttribute = extern "C" fn(&Gpi<'_>) -> i32;
    for (ordinal, set_name, query_name, changed) in [
        (118, b"GPISETLINEWIDTH".as_slice(), b"GPIQUERYLINEWIDTH".as_slice(), 1 << 15),
        (120, b"GPISETLINEWIDTHGEOM", b"GPIQUERYLINEWIDTHGEOM", 9),
        (122, b"GPISETLINEEND", b"GPIQUERYLINEEND", 2),
    ] {
        let setter = gpi.entry_by_ordinal(ordinal)?;
        let getter = gpi.entry_by_ordinal(ordinal + 1)?;
        if setter != gpi.entry(set_name)? || getter != gpi.entry(query_name)? { return None; }
        let set: SetPaint = unsafe { core::mem::transmute(setter) };
        let get: QueryAttribute = unsafe { core::mem::transmute(getter) };
        let original = get(ps);
        if set(ps, changed, None) != 1 || get(ps) != changed || set(ps, -1, None) != 0
            || get(ps) != changed || set(ps, original, None) != 1 || get(ps) != original {
            return None;
        }
    }
    let line_mode = segments.draw_mode();
    segments.set_draw_mode(DrawMode::Retain).ok()?;
    segments.open(89).ok()?;
    if set_attr_mode(ps, 1) != 1 { return None; }
    for (ordinal, name, value) in [
        (118, b"GPISETLINEWIDTH".as_slice(), 1 << 15),
        (120, b"GPISETLINEWIDTHGEOM", 9),
        (122, b"GPISETLINEEND", 2),
        (124, b"GPISETLINEJOIN", 3),
    ] {
        let set: SetPaint = unsafe { core::mem::transmute(drawing_entry(ordinal, name)?) };
        if set(ps, value, Some(segments)) != 1 { return None; }
    }
    if pop(ps, 4, Some(segments)) != 1 || set_attr_mode(ps, 0) != 1 { return None; }
    segments.close().ok()?;
    let mut widths = [0; 23];
    if segments.get_data(89, &mut 0, &mut None, &mut widths) != Ok(widths.len())
        || widths != [0x51, 2, 0x80, 0, 0x55, 5, 0, 9, 0, 0, 0, 0x5a, 2, 0x5b, 3,
                      0x3f, 0, 0x3f, 0, 0x3f, 0, 0x3f, 0]
    {
        return None;
    }
    segments.delete_segment(89).ok()?;
    segments.set_draw_mode(line_mode).ok()?;
    if gre.entry_by_ordinal(16)? != gre.entry(b"GREENTRY6")? { return None; }
    let draw_mode = segments.draw_mode();
    segments.set_draw_mode(DrawMode::Retain).ok()?;
    for (ordinal, setter, getter, active, default) in [
        (112, b"GPISETMIX".as_slice(), b"GPIQUERYMIX".as_slice(), 4, 2),
        (114, b"GPISETBACKMIX", b"GPIQUERYBACKMIX", 1, 5),
    ] {
        let write = gpi.entry_by_ordinal(ordinal)?;
        let read = gpi.entry_by_ordinal(ordinal + 1)?;
        if write != gpi.entry(setter)? || read != gpi.entry(getter)? { return None; }
        let set: SetPaint = unsafe { core::mem::transmute(write) };
        let get: QueryAttribute = unsafe { core::mem::transmute(read) };
        let original = get(ps);
        if set(ps, active, None) != 1 || get(ps) != active { return None; }
        if ordinal == 112 {
            let at = Point::new(1, 1);
            let ink = ps.foreground();
            ps.set_foreground(-2).ok()?; // CLR_WHITE
            let before = ps.pel_at(at).ok()?;
            ps.set_pel_at(at).ok()?;
            if ps.pel_at(at).ok()? == before { return None; }
            ps.set_pel_at(at).ok()?;
            if ps.pel_at(at).ok()? != before { return None; }
            ps.set_foreground(ink).ok()?;
        }
        let invalid = set(ps, -1, None);
        if ordinal == 112 {
            if invalid != 0 || get(ps) != active { return None; }
        } else if invalid != 1 || get(ps) != 5 { return None; }
        if set(ps, 0, None) != 1 || get(ps) != default { return None; }
        let mix_segment = 86;
        segments.open(mix_segment).ok()?;
        segments.set_segment_attr(mix_segment, SegmentAttr::Dynamic, false).ok()?;
        if set(ps, active, Some(segments)) != 1
            || segments.query_element_info().ok()? != (if ordinal == 112 { 0x0c } else { 0x0d }, &[][..], 2)
            || get(ps) != default
        {
            return None;
        }
        segments.close().ok()?;
        segments.draw_segment(mix_segment, ps).ok()?;
        if get(ps) != active || set(ps, original, None) != 1 { return None; }
        segments.delete_segment(mix_segment).ok()?;
    }
    segments.set_draw_mode(draw_mode).ok()?;
    type GreEntry3 = unsafe extern "C" fn(*mut Gpi<'_>, u32, u32) -> i32;
    // The guest archive supplies both modules from this application's build.
    let front = gpi.entry_by_ordinal(109)?;
    let back = gpi.entry_by_ordinal(111)?;
    let engine = gre.entry_by_ordinal(13)?;
    if front != gpi.entry(b"GPIQUERYCOLOR")? || back != gpi.entry(b"GPIQUERYBACKCOLOR")?
        || engine != gre.entry(b"GREENTRY3")?
        || gre.entry_by_ordinal(109).is_some() || gpi.entry_by_ordinal(0).is_some() {
        return None;
    }
    let foreground: QueryAttribute = unsafe { core::mem::transmute(front) };
    let background: QueryAttribute = unsafe { core::mem::transmute(back) };
    let flags: GreEntry3 = unsafe { core::mem::transmute(engine) };
    if set_color(ps, 1, None) != 1 || foreground(ps) != 1
        || set_color(ps, 767, None) != 1 || foreground(ps) != 767
        || set_color(ps, i32::MAX, None) != 0 || foreground(ps) != 767
        || set_color(ps, -3, None) != 1 || foreground(ps) != -3
        || set_color(ps, original_ink, None) != 1
        || set_back_color(ps, -2, None) != 1 || background(ps) != -2
        || set_back_color(ps, i32::MAX, None) != 0 || background(ps) != -2
        || set_back_color(ps, 767, None) != 1 || background(ps) != 767
        || set_back_color(ps, -3, None) != 1 || background(ps) != -3
    {
        return None;
    }
    let on = unsafe { flags(ps, 0, dcpu32_gpi::pmgre::QUERY_DRAW_CONTROL) };
    let invalid = unsafe { flags(ps, 1, dcpu32_gpi::pmgre::QUERY_DRAW_CONTROL) };
    (on == 1 && invalid == -1).then_some(())
}

fn check_native_transforms(
    ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>, gpi: &gpi_files::NativeModule<'_>,
) -> Option<()> {
    use dcpu32_gpi::{Rect, transform::{MatrixLf, Space}};
    let entry = |ordinal, name: &[u8]| {
        let address = gpi.entry_by_ordinal(ordinal)?;
        (Some(address) == gpi.entry(name)).then_some(address)
    };
    type SetModel = unsafe extern "C" fn(&mut Gpi<'_>, i32, *const i32, i32) -> i32;
    type QueryModel = unsafe extern "C" fn(&mut Gpi<'_>, &SegmentStore<'_>, i32, *mut i32) -> i32;
    type SetViewport = extern "C" fn(&mut Gpi<'_>, Option<&Rect>) -> i32;
    type QueryViewport = extern "C" fn(&mut Gpi<'_>, Option<&mut Rect>) -> i32;
    type Convert = unsafe extern "C" fn(&mut Gpi<'_>, i32, i32, i32, *mut Point) -> i32;
    let set_model: unsafe extern "C" fn(&mut Gpi<'_>, i32, *const i32, i32, Option<&mut SegmentStore<'_>>) -> i32 =
        unsafe { core::mem::transmute(entry(80, b"GPISETMODELTRANSFORMMATRIX")?) };
    let query_model: QueryModel = unsafe { core::mem::transmute(entry(81, b"GPIQUERYMODELTRANSFORMMATRIX")?) };
    let set_viewport: SetViewport = unsafe { core::mem::transmute(entry(85, b"GPISETPAGEVIEWPORT")?) };
    let query_viewport: QueryViewport = unsafe { core::mem::transmute(entry(86, b"GPIQUERYPAGEVIEWPORT")?) };
    let convert: Convert = unsafe { core::mem::transmute(entry(93, b"GPICONVERT")?) };

    let matrix = [2 << 16, 0, 0, 0, 1 << 16, 0, 120, 80, 1];
    let mut buffer = [-1; 9];
    if unsafe { set_model(ps, 8, matrix.as_ptr(), 0, None) } != 1
        || unsafe { query_model(ps, segments, 8, buffer.as_mut_ptr()) } != 1
        || buffer[..8] != matrix[..8] || buffer[8] != -1
        || unsafe { set_model(ps, 9, matrix.as_ptr(), -1, None) } != 0
        || unsafe { query_model(ps, segments, 9, buffer.as_mut_ptr()) } != 1
        || buffer != matrix
    {
        return None;
    }

    type QueryDefault = unsafe extern "C" fn(&mut Gpi<'_>, i32, *mut i32) -> i32;
    type QueryViewing = unsafe extern "C" fn(&Gpi<'_>, i32, *mut i32) -> i32;
    let set_default: SetModel = unsafe { core::mem::transmute(entry(83, b"GPISETDEFAULTVIEWMATRIX")?) };
    let get_default: QueryDefault = unsafe { core::mem::transmute(entry(84, b"GPIQUERYDEFAULTVIEWMATRIX")?) };
    let set_viewing: SetModel = unsafe { core::mem::transmute(entry(87, b"GPISETVIEWINGTRANSFORMMATRIX")?) };
    let get_viewing: QueryViewing = unsafe { core::mem::transmute(entry(88, b"GPIQUERYVIEWINGTRANSFORMMATRIX")?) };
    type SegmentChange = extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, i32) -> i32;
    let open: SegmentChange = unsafe { core::mem::transmute(entry(44, b"GPIOPENSEGMENT")?) };
    let close: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>) -> i32 =
        unsafe { core::mem::transmute(entry(46, b"GPICLOSESEGMENT")?) };
    let delete: SegmentChange = unsafe { core::mem::transmute(entry(47, b"GPIDELETESEGMENT")?) };
    let viewing = [1 << 16, 0, 0, 0, 1 << 16, 0, 40, -20, 1];
    let default = [1 << 15, 0, 0, 0, 2 << 16, 0, 0, 0, 1];
    let invalid = [1 << 16, 0, 1];
    buffer = [-1; 9];
    if unsafe { set_viewing(ps, 8, viewing.as_ptr(), 1) } != 0
        || unsafe { set_viewing(ps, 8, viewing.as_ptr(), 0) } != 1
        || unsafe { get_viewing(ps, 8, buffer.as_mut_ptr()) } != 1
        || buffer[..8] != viewing[..8] || buffer[8] != -1
        || unsafe { set_default(ps, 5, default.as_ptr(), 0) } != 1
        || unsafe { set_default(ps, 3, invalid.as_ptr(), 0) } != 0
        || unsafe { get_default(ps, 9, buffer.as_mut_ptr()) } != 1 || buffer != default
        || unsafe { get_viewing(ps, 9, buffer.as_mut_ptr()) } != 1 || buffer != viewing
    {
        return None;
    }

    let mut original_viewport = Rect::default();
    let mut actual = Rect::default();
    let viewport = Rect::new(5, 7, 365, 181);
    let mut point = Point::new(540, 620);
    if query_viewport(ps, Some(&mut original_viewport)) != 1
        || set_viewport(ps, Some(&viewport)) != 1
        || set_viewport(ps, Some(&Rect::default())) != 0
        || query_viewport(ps, Some(&mut actual)) != 1
        || actual != viewport
        || unsafe { convert(ps, Space::World as i32, Space::Device as i32, 1, &mut point) } != 1
        || point != Point::new(95, 181)
    {
        return None;
    }
    let old_mode = segments.draw_mode();
    let dynamic = segments.initial_segment_attr(SegmentAttr::Dynamic);
    segments.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    for mode in [DrawMode::Draw, DrawMode::Retain, DrawMode::DrawAndRetain] {
        segments.set_draw_mode(mode).ok()?;
        let mut point = Point::new(540, 620);
        let expected = if mode.retains() { point } else { Point::new(98, 176) };
        if open(ps, segments, 1) != 1
            || unsafe { set_viewing(ps, 0, core::ptr::null(), 0) } != 0
            || unsafe { convert(ps, Space::World as i32, Space::Device as i32, 1, &mut point) } != i32::from(!mode.retains())
            || point != expected
            || close(ps, segments) != 1
            || delete(ps, segments, 1) != 1
        {
            return None;
        }
    }
    segments.set_draw_mode(old_mode).ok()?;
    segments.set_initial_segment_attr(SegmentAttr::Dynamic, dynamic);
    if unsafe { set_viewing(ps, 0, core::ptr::null(), 0) } != 1
        || unsafe { set_default(ps, 0, core::ptr::null(), 0) } != 1
        || set_viewport(ps, Some(&original_viewport)) != 1
        || unsafe { set_model(ps, 0, core::ptr::null(), 0, None) } != 1
        || unsafe { query_model(ps, segments, 9, buffer.as_mut_ptr()) } != 1
        || buffer != MatrixLf::IDENTITY.0
    {
        return None;
    }
    let set_attr_mode: extern "C" fn(&mut Gpi<'_>, i32) -> i32 =
        unsafe { core::mem::transmute(entry(94, b"GPISETATTRMODE")?) };
    let attr_mode: extern "C" fn(&Gpi<'_>) -> i32 =
        unsafe { core::mem::transmute(entry(95, b"GPIQUERYATTRMODE")?) };
    let pop: extern "C" fn(&mut Gpi<'_>, i32, Option<&mut SegmentStore<'_>>) -> i32 =
        unsafe { core::mem::transmute(entry(96, b"GPIPOP")?) };
    type SetPaint = extern "C" fn(&mut Gpi<'_>, i32, Option<&mut SegmentStore<'_>>) -> i32;
    let set_color: SetPaint = unsafe { core::mem::transmute(entry(108, b"GPISETCOLOR")?) };
    let set_back_mix: SetPaint = unsafe { core::mem::transmute(entry(114, b"GPISETBACKMIX")?) };
    if attr_mode(ps) != 0 || set_attr_mode(ps, 1) != 1 || set_attr_mode(ps, -1) != 0
        || attr_mode(ps) != 1 || unsafe { set_model(ps, 8, matrix.as_ptr(), 0, None) } != 1
        || ps.model_transform() != MatrixLf(matrix) || pop(ps, 2, None) != 0
        || pop(ps, 1, None) != 1 || ps.model_transform() != MatrixLf::IDENTITY
    {
        return None;
    }
    let paint = (ps.foreground(), ps.back_mix());
    if set_color(ps, -1, None) != 1 || set_back_mix(ps, 2, None) != 1
        || ps.foreground() != -1 || ps.back_mix() != dcpu32_gpi::MixMode::Overwrite
        || pop(ps, 2, None) != 1 || (ps.foreground(), ps.back_mix()) != paint
    {
        return None;
    }
    let set_line_type: SetPaint = unsafe { core::mem::transmute(entry(116, b"GPISETLINETYPE")?) };
    let set_marker: SetPaint = unsafe { core::mem::transmute(entry(195, b"GPISETMARKER")?) };
    let set_marker_set: SetPaint = unsafe { core::mem::transmute(entry(193, b"GPISETMARKERSET")?) };
    type ArcParams = dcpu32_gpi::arc::ArcParams;
    let set_arc: extern "C" fn(&mut Gpi<'_>, Option<&ArcParams>, Option<&mut SegmentStore<'_>>) -> i32 =
        unsafe { core::mem::transmute(entry(134, b"GPISETARCPARAMS")?) };
    let shape = (ps.line_style(), ps.query_marker(), ps.marker_set(), ps.arc_params());
    let ellipse = ArcParams { p: 2, q: 1, r: 0, s: 0 };
    if set_line_type(ps, 8, None) != 1 || set_marker(ps, 9, None) != 1
        || set_marker_set(ps, 0, None) != 1 || set_arc(ps, Some(&ellipse), None) != 1
        || (ps.line_style(), ps.query_marker(), ps.marker_set(), ps.arc_params())
            != (dcpu32_gpi::LineStyle::Invisible, 9, 0, ellipse)
        || pop(ps, 4, None) != 1
        || (ps.line_style(), ps.query_marker(), ps.marker_set(), ps.arc_params()) != shape
    {
        return None;
    }
    let original_mode = segments.draw_mode();
    segments.set_draw_mode(dcpu32_gpi::segments::DrawMode::Retain).ok()?;
    segments.open(1).ok()?;
    if unsafe { set_model(ps, 8, matrix.as_ptr(), 0, Some(segments)) } != 1
        || set_color(ps, -1, Some(segments)) != 1 || set_back_mix(ps, 2, Some(segments)) != 1
        || ps.model_transform() != MatrixLf::IDENTITY || (ps.foreground(), ps.back_mix()) != paint
        || pop(ps, 3, Some(segments)) != 1
    {
        return None;
    }
    segments.close().ok()?;
    let mut order = [0; 44];
    if segments.get_data(1, &mut 0, &mut None, &mut order).ok()? != order.len()
        || order[..6] != [0x64, 28, 0, 3, 0xcc, 0x0c]
        || order[22..26] != 120i32.to_le_bytes()
        || order[30..] != [0xe6, 4, 1, 1, 0, 0, 0x4d, 2, 0x3f, 0, 0x3f, 0, 0x3f, 0]
        || set_attr_mode(ps, 0) != 1
    {
        return None;
    }
    segments.delete_segment(1).ok()?;
    segments.set_draw_mode(original_mode).ok()
}

#[inline(never)]
fn check_native_raster<'a>(
    gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'a>, segments: &mut SegmentStore<'_>,
    tile: &'a dcpu32_gpi::bitmap::Bitmap<'a>,
) -> bool {
    use dcpu32_gpi::{bitmap::Bitmap, pmgre::{BlitSource, ImageBits}};
    let pattern_entry = |ordinal, name: &[u8]| {
        let address = gpi.entry_by_ordinal(ordinal)?;
        (Some(address) == gpi.entry(name)).then_some(address)
    };
    let (Some(set_pattern_set), Some(query_pattern_set), Some(set_pattern), Some(query_pattern),
         Some(set_pattern_ref), Some(query_pattern_ref), Some(image), Some(set_bitmap_id),
         Some(query_bitmap), Some(delete_id)) = (
        pattern_entry(144, b"GPISETPATTERNSET"), pattern_entry(145, b"GPIQUERYPATTERNSET"),
        pattern_entry(146, b"GPISETPATTERN"), pattern_entry(147, b"GPIQUERYPATTERN"),
        pattern_entry(148, b"GPISETPATTERNREFPOINT"), pattern_entry(149, b"GPIQUERYPATTERNREFPOINT"),
        pattern_entry(201, b"GPIIMAGE"),
        pattern_entry(142, b"GPISETBITMAPID"), pattern_entry(143, b"GPIQUERYBITMAPHANDLE"),
        pattern_entry(155, b"GPIDELETESETID"),
    ) else { return false; };
    type SetPattern = extern "C" fn(&mut Gpi<'_>, i32, Option<&mut SegmentStore<'_>>) -> i32;
    type QueryPattern = extern "C" fn(&Gpi<'_>, &SegmentStore<'_>) -> i32;
    let set_pattern_set: SetPattern = unsafe { core::mem::transmute(set_pattern_set) };
    let query_pattern_set: QueryPattern = unsafe { core::mem::transmute(query_pattern_set) };
    let set_pattern: SetPattern = unsafe { core::mem::transmute(set_pattern) };
    let query_pattern: QueryPattern = unsafe { core::mem::transmute(query_pattern) };
    let set_pattern_ref: extern "C" fn(&mut Gpi<'_>, Option<&Point>, Option<&mut SegmentStore<'_>>) -> i32 =
        unsafe { core::mem::transmute(set_pattern_ref) };
    let query_pattern_ref: extern "C" fn(&Gpi<'_>, &SegmentStore<'_>, Option<&mut Point>) -> i32 =
        unsafe { core::mem::transmute(query_pattern_ref) };
    let image: extern "C" fn(&mut Gpi<'_>, i32, Option<&ImageBits<'_>>) -> i32 =
        unsafe { core::mem::transmute(image) };
    let set_bitmap_id: extern "C" fn(&mut Gpi<'a>, Option<&'a Bitmap<'a>>, i32) -> i32 =
        unsafe { core::mem::transmute(set_bitmap_id) };
    let query_bitmap: extern "C" fn(&Gpi<'_>, i32) -> i32 =
        unsafe { core::mem::transmute(query_bitmap) };
    let delete_id: extern "C" fn(&mut Gpi<'_>, i32) -> i32 = unsafe { core::mem::transmute(delete_id) };
    let reference = Point::new(1, 0);
    let mut actual = Point::new(-1, -1);
    if set_pattern_set(ps, 0, None) != 1 || query_pattern_set(ps, segments) != 0
        || set_pattern(ps, 255, None) != 1 || query_pattern(ps, segments) != 0
        || set_pattern(ps, 17, None) != 1 || query_pattern(ps, segments) != 17
        || set_pattern_ref(ps, None, None) != 0 || set_pattern_ref(ps, Some(&reference), None) != 1
        || query_pattern_ref(ps, segments, Some(&mut actual)) != 1 || actual != reference
    {
        return false;
    }
    let (Some(mode), Some(pop)) = (pattern_entry(94, b"GPISETATTRMODE"), pattern_entry(96, b"GPIPOP"))
        else { return false; };
    let set_attr_mode: extern "C" fn(&mut Gpi<'_>, i32) -> i32 = unsafe { core::mem::transmute(mode) };
    let pop: extern "C" fn(&mut Gpi<'_>, i32, Option<&mut SegmentStore<'_>>) -> i32 = unsafe { core::mem::transmute(pop) };
    let alternate = Point::new(2, 1);
    if set_attr_mode(ps, 1) != 1 || set_pattern(ps, 9, None) != 1
        || set_pattern_ref(ps, Some(&alternate), None) != 1 || pop(ps, 2, None) != 1
        || (ps.pattern(), ps.pattern_ref_point()) != (17, reference)
    {
        return false;
    }
    let draw_mode = segments.draw_mode();
    if segments.set_draw_mode(DrawMode::Retain).is_err() || segments.open(90).is_err()
        || set_pattern_set(ps, 0, Some(segments)) != 1 || set_pattern(ps, 9, Some(segments)) != 1
        || set_pattern_ref(ps, Some(&alternate), Some(segments)) != 1 || pop(ps, 3, Some(segments)) != 1
        || (ps.pattern(), ps.pattern_ref_point()) != (17, reference) || segments.close().is_err()
    {
        return false;
    }
    let mut order = [0; 22];
    if segments.get_data(90, &mut 0, &mut None, &mut order) != Ok(22)
        || order[..8] != [0x48, 0, 0x09, 9, 0xe0, 10, 0, 0]
        || order[8..16] != [2, 0, 0, 0, 1, 0, 0, 0]
        || order[16..] != [0x3f, 0, 0x3f, 0, 0x3f, 0]
        || segments.delete_segment(90).is_err() || segments.set_draw_mode(draw_mode).is_err()
        || set_attr_mode(ps, 0) != 1
    {
        return false;
    }
    type NativeWorldBlit = for<'a> extern "C" fn(
        &mut Gpi<'_>, Option<&'a Bitmap<'a>>, &[Point; 4], i32, u32, Option<&mut SegmentStore<'a>>,
    ) -> i32;
    let (Some(bit_blt), Some(world_blt)) = (gpi.entry_by_ordinal(215), gpi.entry_by_ordinal(284)) else { return false; };
    if Some(world_blt) != gpi.entry(b"GPIWCBITBLT") { return false; }
    let bit_blt: NativeBitBlt = unsafe { core::mem::transmute(bit_blt) };
    let world_blt: NativeWorldBlit = unsafe { core::mem::transmute(world_blt) };
    let mut source = BlitSource::Surface(None);
    let shade = [Point::new(132, 10), Point::new(140, 14)];
    if ps.set_draw_control(segments, dcpu32_gpi::DCTL_BOUNDARY, 1).is_err()
        || unsafe { bit_blt(ps, &mut source, 2, shade.as_ptr(), 0xf0, 2) } != 1
        || ps.query_boundary_data() != Ok(dcpu32_gpi::Rect::new(132, 10, 139, 13))
        || ps.set_draw_control(segments, dcpu32_gpi::DCTL_BOUNDARY, 0).is_err()
    {
        return false;
    }
    if query_bitmap(ps, 2) != 0
        || set_bitmap_id(ps, None, 2) != 0
        || set_bitmap_id(ps, Some(tile), 255) != 0
        || set_bitmap_id(ps, Some(tile), 2) != 1
        || query_bitmap(ps, 2) != core::ptr::from_ref(tile).addr() as i32
        || set_bitmap_id(ps, Some(tile), 2) != 0
        || delete_id(ps, 2) != 1 || query_bitmap(ps, 2) != 0
        || set_bitmap_id(ps, Some(tile), 2) != 1
    {
        return false;
    }
    if set_pattern_set(ps, 2, None) != 1 || query_pattern_set(ps, segments) != 2
        || set_pattern_ref(ps, Some(&Point::new(145, 10)), None) != 1
    {
        return false;
    }
    let patterned = [Point::new(145, 10), Point::new(151, 14)];
    if unsafe { bit_blt(ps, &mut source, 2, patterned.as_ptr(), 0xf0, 2) } != 1 { return false; }
    let dest = [
        Point::new(175, 10), Point::new(178, 12), Point::default(), Point::new(3, 2),
    ];
    let Ok(saved) = ps.save() else { return false; };
    let prior = ps.pel_at(dest[0]);
    if ps.set_pick_aperture_size(2, Some(Point::new(1, 1))).is_err()
        || ps.set_pick_aperture_position(dest[0]).is_err()
        || ps.set_draw_control(segments, dcpu32_gpi::DCTL_CORRELATE, 1).is_err()
        || ps.set_draw_control(segments, dcpu32_gpi::DCTL_DISPLAY, 0).is_err()
        || world_blt(ps, Some(tile), &dest, 0xcc, 2, None) != 2 || ps.pel_at(dest[0]) != prior
        || unsafe { bit_blt(ps, &mut source, 2, dest.as_ptr(), 0xf0, 2) } != 1
        || ps.set_pick_aperture_position(Point::new(dest[1].x, dest[0].y)).is_err()
        || world_blt(ps, Some(tile), &dest, 0xcc, 2, None) != 1
        || ps.set_draw_control(segments, dcpu32_gpi::DCTL_DISPLAY, 1).is_err()
        || ps.set_draw_control(segments, dcpu32_gpi::DCTL_CORRELATE, 0).is_err()
        || ps.restore(saved).is_err()
        || ps.set_draw_control(segments, dcpu32_gpi::DCTL_BOUNDARY, 1).is_err()
        || world_blt(ps, Some(tile), &dest, 0xcc, 2, None) != 1
        || ps.query_boundary_data() != Ok(dcpu32_gpi::Rect::new(175, 10, 177, 11))
        || ps.reset_boundary_data().is_err()
    {
        return false;
    }
    let origin = Point::new(156, 14);
    ps.set_position(origin).unwrap();
    let size = Point::new(3, 2);
    let truncated = ImageBits { size, bytes: &[0xa0] };
    let data = ImageBits { size, bytes: &[0xa0, 0x40] };
    if image(ps, 0, Some(&truncated)) != 0 || ps.pel_at(origin) != Ok(Rgb::BLACK)
        || image(ps, 1, Some(&data)) != 0 || image(ps, 0, Some(&data)) != 1
        || ps.position() != origin
        || ps.query_boundary_data() != Ok(dcpu32_gpi::Rect::new(156, 13, 158, 14))
    {
        return false;
    }
    let blank = ImageBits { size, bytes: &[0, 0] };
    let Ok(saved) = ps.save() else { return false; };
    if ps.set_draw_control(segments, dcpu32_gpi::DCTL_DISPLAY, 0).is_err()
        || ps.reset_boundary_data().is_err()
        || image(ps, 0, Some(&blank)) != 1
        || ps.query_boundary_data() != Ok(dcpu32_gpi::Rect::new(156, 13, 158, 14))
        || ps.reset_boundary_data().is_err()
        || ps.set_default_view(&[1 << 16, 0, 0, 0, 0], dcpu32_gpi::transform::MatrixMode::Replace).is_err()
        || image(ps, 0, Some(&data)) != 0
        || unsafe { bit_blt(ps, &mut source, 2, shade.as_ptr(), 0xf0, 2) } != 0
        || ps.query_boundary_data() != Ok(dcpu32_gpi::Rect::new(i32::MAX, i32::MAX, i32::MIN, i32::MIN))
        || ps.set_draw_control(segments, dcpu32_gpi::DCTL_BOUNDARY, 0).is_err()
        || image(ps, 0, Some(&data)) != 1
        || unsafe { bit_blt(ps, &mut source, 2, shade.as_ptr(), 0xf0, 2) } != 1
        || ps.restore(saved).is_err()
        || ps.set_draw_control(segments, dcpu32_gpi::DCTL_DISPLAY, 1).is_err()
    {
        return false;
    }
    true
}

#[inline(never)]
fn check_native_bundles(gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'_>, segments: &SegmentStore<'_>) -> Option<()> {
    use dcpu32_gpi::pmgre::{AttributeInput, AttributeOutput, CHAR_ANGLE_MASK, CHAR_DIRECTION_MASK, CHAR_MODE_MASK};
    type SetAttrs = extern "C" fn(&mut Gpi<'_>, u32, u32, u32, &AttributeInput<'_>) -> i32;
    type QueryAttrs = extern "C" fn(&mut Gpi<'_>, &SegmentStore<'_>, u32, u32, &mut AttributeOutput<'_>) -> i32;
    let set = gpi.entry_by_ordinal(97)?;
    let query = gpi.entry_by_ordinal(98)?;
    if Some(set) != gpi.entry(b"GPISETATTRS") || Some(query) != gpi.entry(b"GPIQUERYATTRS") {
        return None;
    }
    let set: SetAttrs = unsafe { core::mem::transmute(set) };
    let query: QueryAttrs = unsafe { core::mem::transmute(query) };
    let mut line = [0; 26];
    line[12..16].copy_from_slice(&(2i32 << 16).to_le_bytes());
    line[16..20].copy_from_slice(&3i32.to_le_bytes());
    line[22..24].copy_from_slice(&1u16.to_le_bytes());
    let mut actual_line = [0xaa; 24];
    if set(ps, 1, 0xb0, 0, &AttributeInput { bytes: &line }) != 1
        || query(ps, segments, 1, 0xb0, &mut AttributeOutput { bytes: &mut actual_line }) & 0xb0 != 0
        || actual_line[12..20] != line[12..20]
        || actual_line[22..24] != line[22..24]
        || actual_line[20..22] != [0xaa; 2]
    {
        return None;
    }

    let saved = ps.save().ok()?;
    let mask = CHAR_ANGLE_MASK | CHAR_MODE_MASK;
    let mut chars = [0; 42];
    chars[14] = 2;
    chars[28] = 1;
    chars[40] = 5;
    let mut actual_chars = [0xaa; 42];
    if set(ps, 2, mask, 0, &AttributeInput { bytes: &chars }) != 1
        || query(ps, segments, 2, mask, &mut AttributeOutput { bytes: &mut actual_chars }) & mask as i32 != 0
        || actual_chars[14..16] != [2, 0] || actual_chars[24..32] != chars[24..32]
        || actual_chars[16..24] != [0xaa; 8]
        || query(ps, segments, 2, 0, &mut AttributeOutput { bytes: &mut [] }) < 0
    {
        return None;
    }
    chars[14] = 3;
    if set(ps, 2, CHAR_MODE_MASK | CHAR_DIRECTION_MASK, 0, &AttributeInput { bytes: &chars }) != 0
        || ps.char_mode() != 2
        || set(ps, 2, mask, mask, &AttributeInput { bytes: &[] }) != 1
        || query(ps, segments, 2, 0, &mut AttributeOutput { bytes: &mut actual_chars }) & mask as i32 != mask as i32
        || actual_chars[14..16] != [2, 0] || actual_chars[24..32] != chars[24..32]
        || query(ps, segments, 2, CHAR_MODE_MASK, &mut AttributeOutput { bytes: &mut actual_chars[..15] }) != -1
        || actual_chars[14] != 2
    {
        return None;
    }
    ps.restore(saved).ok()?;
    Some(())
}

#[inline(never)]
fn check_world_blt_order(
    gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>,
) -> Option<()> {
    use dcpu32_gpi::segments::SegmentData;
    static ORDER: [u8; 38] = [
        0xd6, 38, 0, 0, 4, 0, 0, 0, 0, 0, 0xff, 0, 0, 0,
        1, 0, 0, 0, 3, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ];
    let put: for<'a> extern "C" fn(
        &mut Gpi<'_>, &mut SegmentStore<'a>, i32, Option<&mut i32>, &SegmentData<'a>,
    ) -> i32 = unsafe { core::mem::transmute(gpi.entry_by_ordinal(29)?) };
    let draw: extern "C" fn(&mut Gpi<'_>, &SegmentStore<'_>, i32) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(21)?) };
    let blt: for<'a> extern "C" fn(
        &mut Gpi<'_>, Option<&'a dcpu32_gpi::bitmap::Bitmap<'a>>, &[Point; 4], i32, u32,
        Option<&mut SegmentStore<'a>>,
    ) -> i32 = unsafe { core::mem::transmute(gpi.entry_by_ordinal(284)?) };
    let get: NativeGetData = unsafe { core::mem::transmute(gpi.entry_by_ordinal(28)?) };
    let id = 130;
    let mut count = ORDER.len() as i32;
    let point = Point::new(1, 1);
    segments.open(id).ok()?;
    if put(ps, segments, 2, Some(&mut count), &SegmentData { bytes: &ORDER }) != 1
        || count != ORDER.len() as i32 || ps.pel_at(point).ok()? != Rgb::BLACK
    {
        return None;
    }
    segments.close().ok()?;
    if draw(ps, segments, id as i32) != 1 || ps.pel_at(point).ok()? != Rgb::WHITE {
        return None;
    }
    segments.delete_segment(id).ok()?;
    ps.erase();
    let mode = segments.draw_mode();
    let dynamic = segments.initial_segment_attr(SegmentAttr::Dynamic);
    segments.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    let points = [Point::new(1, 0), Point::new(3, 2), Point::default(), Point::default()];
    for (mode, pixel_before_replay) in [(DrawMode::Retain, Rgb::BLACK), (DrawMode::DrawAndRetain, Rgb::WHITE)] {
        segments.set_draw_mode(mode).ok()?;
        segments.open(id).ok()?;
        if blt(ps, None, &points, 0xcc, 0, Some(segments)) != 0 || segments.element_count(id) != Ok(0)
            || blt(ps, None, &points, 0xff, 0, Some(segments)) != 1 || ps.pel_at(point).ok()? != pixel_before_replay
        {
            return None;
        }
        segments.close().ok()?;
        let mut bytes = [0; 46];
        if unsafe { get(segments, id as i32, Some(&mut 0), 0, 46, bytes.as_mut_ptr()) } != 46
            || bytes[..14] != [0xd6, 46, 0, 0, 0xff, 0, 0, 0, 0, 0, 0, 0, 0, 0]
            || bytes[14..30] != [1, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0, 2, 0, 0, 0]
            || bytes[30..] != [0; 16]
            || draw(ps, segments, id as i32) != 1 || ps.pel_at(point).ok()? != Rgb::WHITE
        {
            return None;
        }
        segments.delete_segment(id).ok()?;
        ps.erase();
    }
    segments.set_initial_segment_attr(SegmentAttr::Dynamic, dynamic);
    segments.set_draw_mode(mode).ok()?;
    Some(())
}

#[inline(never)]
fn check_retained_bitmap(
    gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>,
) -> Option<()> {
    use dcpu32_gpi::bitmap::{Bitmap, BitmapInfo};
    use dcpu32_gpi::segments::SegmentData;
    static mut BITMAP: Option<Bitmap<'static>> = None;
    static mut IMPORT: [u8; 46] = [0; 46];
    static mut IMPORT_GROUP: [u8; 60] = [0; 60];
    let slot = unsafe { &mut *core::ptr::addr_of_mut!(BITMAP) };
    *slot = Some(Bitmap::new(
        BitmapInfo { width: 2, height: 2, bits: 1 }, &[Rgb::BLACK, Rgb::WHITE],
        &[0x80, 0, 0, 0, 0x40, 0, 0, 0],
    ).ok()?);
    let bitmap = slot.as_ref()?;
    let blt: for<'a> extern "C" fn(
        &mut Gpi<'_>, Option<&'a Bitmap<'a>>, &[Point; 4], i32, u32, Option<&mut SegmentStore<'a>>,
    ) -> i32 = unsafe { core::mem::transmute(gpi.entry_by_ordinal(284)?) };
    let draw: extern "C" fn(&mut Gpi<'_>, &SegmentStore<'_>, i32) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(21)?) };
    let get: NativeGetData = unsafe { core::mem::transmute(gpi.entry_by_ordinal(28)?) };
    let put: for<'a> extern "C" fn(
        &mut Gpi<'_>, &mut SegmentStore<'a>, i32, Option<&mut i32>, &SegmentData<'a>,
    ) -> i32 = unsafe { core::mem::transmute(gpi.entry_by_ordinal(29)?) };
    let saved = ps.save().ok()?;
    ps.set_foreground(-2).ok()?;
    let mode = segments.draw_mode();
    segments.set_draw_mode(DrawMode::Retain).ok()?;
    let id = 130;
    let point = Point::new(1, 0);
    let points = [point, Point::new(3, 2), Point::default(), Point::new(2, 2)];
    segments.open(id).ok()?;
    if blt(ps, Some(bitmap), &points, 0xcc, 0, Some(segments)) != 1 || ps.pel_at(point).ok()? != Rgb::BLACK {
        return None;
    }
    segments.close().ok()?;
    if draw(ps, segments, id as i32) != 1 || ps.pel_at(point).ok()? != Rgb::WHITE
        || ps.pel_at(Point::new(2, 0)).ok()? != Rgb::BLACK
        || ps.pel_at(Point::new(2, 1)).ok()? != Rgb::WHITE
    {
        return None;
    }
    let draw_dynamics: extern "C" fn(&mut Gpi<'_>, &SegmentStore<'_>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(25)?) };
    let remove_dynamics: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, i32, i32) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(24)?) };
    segments.set_segment_attr(id, SegmentAttr::Dynamic, true).ok()?;
    ps.erase();
    ps.set_pel_at(point).ok()?;
    let other = Point::new(2, 1);
    if draw_dynamics(ps, segments) != 1 || ps.pel_at(point).ok()? != Rgb::BLACK
        || ps.pel_at(other).ok()? != Rgb::WHITE
        || remove_dynamics(ps, segments, id as i32, id as i32) != 1
        || ps.pel_at(point).ok()? != Rgb::WHITE || ps.pel_at(other).ok()? != Rgb::BLACK
    {
        return None;
    }
    let mut bytes = [0; 46];
    if unsafe { get(segments, id as i32, Some(&mut 0), 0, 46, bytes.as_mut_ptr()) } != 46
        || bytes[..2] != [0xd6, 46]
    {
        return None;
    }
    bytes[1] = 44;
    let source = unsafe {
        core::ptr::addr_of_mut!(IMPORT).write(bytes);
        &*core::ptr::addr_of!(IMPORT)
    };
    let copy = id + 1;
    segments.open(copy).ok()?;
    let mut count = 46;
    if put(ps, segments, 4, Some(&mut count), &SegmentData { bytes: source }) != 1 || count != 46 {
        return None;
    }
    segments.close().ok()?;
    segments.delete_segment(id).ok()?;
    ps.erase();
    if unsafe { get(segments, copy as i32, Some(&mut 0), 0, 46, bytes.as_mut_ptr()) } != 46
        || bytes != *source
        || draw(ps, segments, copy as i32) != 1
        || ps.pel_at(point).ok()? != Rgb::WHITE
        || ps.pel_at(other).ok()? != Rgb::WHITE
    {
        return None;
    }
    segments.delete_segment(copy).ok()?;
    let mut group = [0; 60];
    group[..12].copy_from_slice(b"\xd2\x0a\x07\0\0\0bitmap");
    group[12..58].copy_from_slice(source);
    group[58..].copy_from_slice(&[0x49, 0]);
    let payload = unsafe {
        core::ptr::addr_of_mut!(IMPORT_GROUP).write(group);
        &*core::ptr::addr_of!(IMPORT_GROUP)
    };
    let grouped = copy + 1;
    ps.set_bitmap_id(253, bitmap).ok()?;
    segments.open(grouped).ok()?;
    segments.set_tag(ps, 57).ok()?;
    let mut count = 60;
    if put(ps, segments, 4, Some(&mut count), &SegmentData { bytes: payload }) != 1
        || count != 60 || segments.query_element_info().ok()? != (7, &b"bitmap"[..], 46)
    {
        return None;
    }
    segments.close().ok()?;
    ps.erase();
    ps.set_pick_aperture_size(2, Some(Point::new(1, 1))).ok()?;
    let mut hits = [[0; 2]];
    if unsafe { get(segments, grouped as i32, Some(&mut 6), 0, 60, group.as_mut_ptr()) } != 60
        || group != *payload
        || segments.correlate_segment(grouped, 1, point, 1, 1, &mut hits, ps).ok()? != 1
        || hits != [[grouped as i32, 57]] || ps.pel_at(point).ok()? != Rgb::BLACK
        || draw(ps, segments, grouped as i32) != 1 || ps.pel_at(point).ok()? != Rgb::WHITE
    {
        return None;
    }
    ps.delete_set_id(253).ok()?;
    ps.erase();
    if draw(ps, segments, grouped as i32) != 0 || ps.pel_at(point).ok()? != Rgb::BLACK {
        return None;
    }
    segments.delete_segment(grouped).ok()?;
    segments.set_draw_mode(mode).ok()?;
    ps.erase();
    ps.restore(saved).ok()?;
    ps.reset_ps(segments, dcpu32_gpi::device::GRES_SEGMENTS).ok()
}

#[inline(never)]
fn check_direct_pick(gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'_>, segments: &mut SegmentStore<'_>) -> Option<()> {
    use dcpu32_gpi::{PickData, DCTL_CORRELATE, DCTL_DISPLAY};
    let set: extern "C" fn(&mut Gpi<'_>, &SegmentStore<'_>, i32, i32) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(17)?) };
    let query: extern "C" fn(&Gpi<'_>, i32) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(18)?) };
    let line: extern "C" fn(&mut Gpi<'_>, Option<&Point>, Option<&mut SegmentStore<'_>>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(129)?) };
    let count = gpi.entry_by_ordinal(39)?;
    let data = gpi.entry_by_ordinal(40)?;
    if Some(count) != gpi.entry(b"GPIQUERYPICKCOUNT") || Some(data) != gpi.entry(b"GPIQUERYPICKDATA") {
        return None;
    }
    let count: extern "C" fn(&Gpi<'_>) -> i32 = unsafe { core::mem::transmute(count) };
    let data: extern "C" fn(&Gpi<'_>, i32, Option<&mut PickData>) -> i32 = unsafe { core::mem::transmute(data) };
    let start = Point::new(0, 0);
    let end = Point::new(2, 0);
    let hit = Point::new(1, 0);
    let saved = ps.save().ok()?;
    ps.set_pick_aperture_size(2, Some(Point::new(1, 1))).ok()?;
    ps.set_pick_aperture_position(hit).ok()?;
    ps.set_foreground(-2).ok()?;
    ps.erase();
    ps.set_position(start).ok()?;
    let initial = count(ps);
    ps.set_tag(-37).ok()?;
    if initial < 0 || query(ps, DCTL_CORRELATE) != 0 || set(ps, segments, DCTL_CORRELATE, 1) != 1
        || query(ps, DCTL_CORRELATE) != 1 || set(ps, segments, DCTL_DISPLAY, 0) != 1
        || line(ps, Some(&end), None) != 2 || ps.pel_at(hit).ok()? != Rgb::BLACK
        || count(ps) != initial + 1
    {
        return None;
    }
    if line(ps, Some(&Point::new(2, 1)), None) != 1 || set(ps, segments, DCTL_DISPLAY, 1) != 1 {
        return None;
    }
    ps.set_position(start).ok()?;
    if line(ps, Some(&end), None) != 2 || ps.pel_at(hit).ok()? != Rgb::WHITE || count(ps) != initial + 1 {
        return None;
    }
    ps.erase();
    ps.set_position(start).ok()?;
    let mode = segments.draw_mode();
    segments.set_draw_mode(DrawMode::Retain).ok()?;
    segments.open(130).ok()?;
    if line(ps, Some(&end), Some(segments)) != 1 || ps.pel_at(hit).ok()? != Rgb::BLACK {
        return None;
    }
    segments.close().ok()?;
    segments.delete_segment(130).ok()?;
    let dynamic = segments.initial_segment_attr(SegmentAttr::Dynamic);
    segments.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    segments.set_draw_mode(DrawMode::DrawAndRetain).ok()?;
    ps.set_tag(42).ok()?;
    segments.open(130).ok()?;
    if line(ps, Some(&end), Some(segments)) != 2 || ps.pel_at(hit).ok()? != Rgb::WHITE
        || segments.element_count(130) != Ok(1)
    {
        return None;
    }
    segments.close().ok()?;
    segments.delete_segment(130).ok()?;
    segments.set_initial_segment_attr(SegmentAttr::Dynamic, dynamic);
    segments.set_draw_mode(mode).ok()?;
    if set(ps, segments, DCTL_CORRELATE, 0) != 1 || query(ps, DCTL_CORRELATE) != 0 {
        return None;
    }
    if count(ps) != initial + 2 {
        return None;
    }
    let mut entry = PickData::default();
    for (index, tag) in [(initial + 1, -37), (initial + 2, 42)] {
        if data(ps, index, Some(&mut entry)) != 1
            || entry.tag != tag || entry.segment != 0 || entry.element != 0 || entry.depth != 0
        {
            return None;
        }
    }
    if data(ps, 0, Some(&mut entry)) != 0 || data(ps, initial + 3, Some(&mut entry)) != 0
        || data(ps, initial + 1, None) != 0 || entry.tag != 42
    {
        return None;
    }
    let vector = gpi.entry_by_ordinal(256)?;
    if Some(vector) != gpi.entry(b"GPIVECTORSYMBOL") {
        return None;
    }
    let vector: unsafe extern "C" fn(&mut Gpi<'_>, *const u8, u32) -> i32 =
        unsafe { core::mem::transmute(vector) };
    let symbol = [0xc1, 8, 0, 0, 0, 0, 2, 0, 0, 0, 0xff];
    ps.set_tag(-17).ok()?;
    if set(ps, segments, DCTL_CORRELATE, 1) != 1
        || unsafe { vector(ps, symbol.as_ptr(), 10) } != 0
        || count(ps) != initial + 2
        || unsafe { vector(ps, symbol.as_ptr(), symbol.len() as u32) } != 2
        || count(ps) != initial + 3
        || data(ps, initial + 3, Some(&mut entry)) != 1 || entry.tag != -17
        || ps.position() != end
        || set(ps, segments, DCTL_CORRELATE, 0) != 1
    {
        return None;
    }
    let point_arc: extern "C" fn(&mut Gpi<'_>, Option<&[Point; 2]>, Option<&mut SegmentStore<'_>>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(136)?) };
    let arc_start = Point::new(10, 8);
    let arc_points = [Point::new(20, 12), Point::new(30, 8)];
    ps.set_pick_aperture_position(arc_points[1]).ok()?;
    ps.set_position(arc_start).ok()?;
    if set(ps, segments, DCTL_CORRELATE, 1) != 1 || set(ps, segments, DCTL_DISPLAY, 0) != 1
        || point_arc(ps, Some(&arc_points), None) != 2 || ps.position() != arc_points[1]
        || ps.pel_at(arc_points[1]).ok()? != Rgb::BLACK || count(ps) != initial + 3
    {
        return None;
    }
    ps.set_pick_aperture_position(Point::new(31, 8)).ok()?;
    ps.set_position(arc_start).ok()?;
    if point_arc(ps, Some(&arc_points), None) != 1
        || set(ps, segments, DCTL_CORRELATE, 0) != 1 || set(ps, segments, DCTL_DISPLAY, 1) != 1
    {
        return None;
    }
    let start = Point::new(10, 3);
    let joint = Point::new(14, 3);
    let end = Point::new(12, 3);
    ps.set_mix(dcpu32_gpi::MixMode::Invert).ok()?;
    for restart in [false, true] {
        ps.erase();
        ps.set_position(start).ok()?;
        if line(ps, Some(&joint), None) != 1 || ps.pel_at(joint).ok()? != Rgb::WHITE {
            return None;
        }
        if restart {
            ps.set_position(joint).ok()?;
        }
        let expected = if restart { Rgb::BLACK } else { Rgb::WHITE };
        if line(ps, Some(&end), None) != 1 || ps.pel_at(joint).ok()? != expected
            || ps.pel_at(end).ok()? != Rgb::BLACK || ps.position() != end
        {
            return None;
        }
    }
    ps.erase();
    ps.restore(saved).ok()
}

#[inline(never)]
fn check_device_names(gpi: &gpi_files::NativeModule<'_>) -> Option<()> {
    use dcpu32_gpi::device::DeviceNames;
    let address = gpi.entry_by_ordinal(167)?;
    if Some(address) != gpi.entry(b"DEVQUERYDEVICENAMES") {
        return None;
    }
    let query: extern "C" fn(Option<&mut DeviceNames<'_>>) -> i32 = unsafe { core::mem::transmute(address) };
    let mut names = [[0x55; 32]; 2];
    let mut descriptions = [[0x55; 64]; 2];
    let mut types = [[0x55; 16]];
    let mut request = DeviceNames {
        driver: b"DISPLAY", name_count: 0, names: &mut names, descriptions: &mut descriptions,
        data_type_count: 0, data_types: &mut types,
    };
    if query(None) != 0 || query(Some(&mut request)) != 1
        || request.name_count != 1 || request.data_type_count != 0
        || request.names[0] != [0x55; 32] || request.descriptions[0] != [0x55; 64]
        || request.data_types[0] != [0x55; 16]
    {
        return None;
    }
    request.name_count = 2;
    request.data_type_count = 1;
    if query(Some(&mut request)) != 1 || request.name_count != 1 || request.data_type_count != 0
        || &request.names[0][..4] != b"HGC\0" || request.names[1] != [0x55; 32]
        || &request.descriptions[0][..23] != b"Hercules Graphics Card\0"
        || request.descriptions[1] != [0x55; 64] || request.data_types[0] != [0x55; 16]
    {
        return None;
    }
    request.driver = b"UNKNOWN";
    request.name_count = 2;
    if query(Some(&mut request)) != 0 || request.name_count != 2 {
        return None;
    }
    request.driver = b"DISPLAY";
    request.descriptions = &mut [];
    if query(Some(&mut request)) != 0 || request.name_count != 2 {
        return None;
    }

    let mut names = [[0xa5; 32]; 3];
    let mut descriptions = [[0xa5; 64]; 3];
    let mut types = [[0xa5; 16]; 3];
    let mut printer = DeviceNames {
        driver: b"ibm4201", name_count: 0, names: &mut names, descriptions: &mut descriptions,
        data_type_count: 0, data_types: &mut types,
    };
    if query(Some(&mut printer)) != 0 || (printer.name_count, printer.data_type_count) != (2, 2)
        || printer.names != [[0xa5; 32]; 3] || printer.descriptions != [[0xa5; 64]; 3]
        || printer.data_types != [[0xa5; 16]; 3]
    {
        return None;
    }

    let record = |bytes: &[u8], text: &[u8]| {
        bytes.starts_with(text) && bytes[text.len()..].iter().all(|&byte| byte == 0xa5)
    };
    for (capacity, count) in [(1, 1), (3, 2)] {
        printer.name_count = capacity;
        printer.data_type_count = capacity;
        if query(Some(&mut printer)) != 0 || (printer.name_count, printer.data_type_count) != (count, count)
            || !record(&printer.names[0], b"IBM4201\0")
            || !record(&printer.descriptions[0], b"IBM 4201 Proprinter\0")
            || !record(&printer.data_types[0], b"IBM_Q_STD\0")
        {
            return None;
        }
        let next = count as usize;
        if printer.names[next] != [0xa5; 32] || printer.descriptions[next] != [0xa5; 64]
            || printer.data_types[next] != [0xa5; 16]
        {
            return None;
        }
    }
    (record(&printer.names[1], b"IBM4201\0")
        && record(&printer.descriptions[1], b"IBM 4201 Proprinter II\0")
        && record(&printer.data_types[1], b"IBM_Q_RAW\0")).then_some(())
}

#[inline(never)]
fn check_device_modes(gpi: &gpi_files::NativeModule<'_>, gre: &gpi_files::NativeModule<'_>) -> Option<()> {
    use dcpu32_gpi::device::{DeviceModes, DPDM_ERROR, DPDM_NONE};
    type Post = extern "C" fn(Option<&mut DeviceModes<'_>>) -> i32;
    let api = gpi.entry_by_ordinal(3)?;
    let engine = gre.entry_by_ordinal(32)?;
    if Some(api) != gpi.entry(b"DEVPOSTDEVICEMODES") || Some(engine) != gre.entry(b"POSTDEVICEMODES") {
        return None;
    }
    let post: Post = unsafe { core::mem::transmute(api) };
    let post_engine: Post = unsafe { core::mem::transmute(engine) };
    let mut request = DeviceModes {
        driver: b"display", device: b"HGC", logical_address: b"", mode: 0, driver_data: None,
    };
    if post(None) != DPDM_ERROR || post_engine(None) != DPDM_ERROR || post(Some(&mut request)) != DPDM_NONE {
        return None;
    }
    let mut data = [0x55; 8];
    request.logical_address = b"/dev/hgc";
    request.mode = 2;
    request.driver_data = Some(&mut data);
    if post_engine(Some(&mut request)) != DPDM_NONE {
        return None;
    }
    request.mode = 3;
    if post(Some(&mut request)) != DPDM_ERROR {
        return None;
    }
    request.mode = 1;
    request.driver = b"IBMPRINT";
    if post(Some(&mut request)) != DPDM_ERROR {
        return None;
    }
    request.driver = b"DISPLAY";
    request.logical_address = b"/dev/other";
    if post(Some(&mut request)) != DPDM_ERROR {
        return None;
    }
    request.logical_address = b"/dev/hgc";
    request.device = b"OTHER";
    (post(Some(&mut request)) == DPDM_ERROR && data == [0x55; 8]).then_some(())
}

#[inline(never)]
fn check_device_escape<'a>(
    gpi: &gpi_files::NativeModule<'_>, display: &dcpu32_gpi::device::NativeDc<'a>,
    memory: &dcpu32_gpi::device::NativeDc<'a>,
) -> Option<()> {
    use dcpu32_gpi::device::{DeviceEscape, HardcopyInfo, NativeDc, DEVESC_QUERYESCSUPPORT, DEVESC_QUERYVIOCELLSIZES};
    type Escape = for<'a> extern "C" fn(Option<&NativeDc<'a>>, i32, Option<&mut DeviceEscape<'_, 'a>>) -> i32;
    let address = gpi.entry_by_ordinal(4)?;
    if Some(address) != gpi.entry(b"DEVESCAPE") {
        return None;
    }
    let escape: Escape = unsafe { core::mem::transmute(address) };
    let address = gpi.entry_by_ordinal(5)?;
    if Some(address) != gpi.entry(b"DEVQUERYHARDCOPYCAPS") {
        return None;
    }
    let hardcopy: extern "C" fn(Option<&NativeDc<'_>>, i32, i32, *mut HardcopyInfo) -> i32 =
        unsafe { core::mem::transmute(address) };
    let sentinel = HardcopyInfo { form_name: [0xff; 32], attributes: -1, ..HardcopyInfo::default() };
    let mut form = sentinel;
    if hardcopy(Some(display), 0, 0, core::ptr::null_mut()) != 0
        || hardcopy(Some(memory), 0, 1, &mut form) != 0 || form != sentinel
        || hardcopy(Some(display), 0, 1, core::ptr::null_mut()) != -1
        || hardcopy(Some(display), -1, 0, core::ptr::null_mut()) != -1
        || hardcopy(Some(display), 0, -1, &mut form) != -1 || form != sentinel
        || hardcopy(None, 0, 0, core::ptr::null_mut()) != -1
        || hardcopy(Some(&NativeDc::default()), 0, 0, core::ptr::null_mut()) != -1
    {
        return None;
    }
    let query = DEVESC_QUERYVIOCELLSIZES.to_le_bytes();
    let mut support = DeviceEscape { input: &query, output: &mut [], written: usize::MAX, presentation: None };
    if escape(Some(display), DEVESC_QUERYESCSUPPORT, Some(&mut support)) != 1
        || escape(Some(memory), DEVESC_QUERYESCSUPPORT, Some(&mut support)) != 0
        || escape(None, DEVESC_QUERYESCSUPPORT, Some(&mut support)) != -1
        || support.written != usize::MAX
    {
        return None;
    }
    let mut bytes = [0xff; 20];
    let mut cells = DeviceEscape { input: &[], output: &mut bytes, written: usize::MAX, presentation: None };
    if escape(Some(memory), DEVESC_QUERYVIOCELLSIZES, Some(&mut cells)) != 0
        || cells.written != usize::MAX || cells.output != [0xff; 20]
        || escape(Some(display), DEVESC_QUERYVIOCELLSIZES, Some(&mut cells)) != 1
        || cells.written != 16
        || cells.output != [1, 0, 0, 0, 1, 0, 0, 0, 9, 0, 0, 0, 14, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]
    {
        return None;
    }
    Some(())
}

#[inline(never)]
fn check_metafile_device_escape(gpi: &gpi_files::NativeModule<'_>) -> Option<()> {
    use dcpu32_gpi::device::{DeviceEscape, DeviceOpen, NativeDc, NativeDevice, GPIA_ASSOC, OD_METAFILE, PU_PELS};
    let address = gpi.entry_by_ordinal(4)?;
    if Some(address) != gpi.entry(b"DEVESCAPE") {
        return None;
    }
    let escape: for<'a> extern "C" fn(Option<&NativeDc<'a>>, i32, Option<&mut DeviceEscape<'_, 'a>>) -> i32 =
        unsafe { core::mem::transmute(address) };
    let mut storage = [0; 1024];
    let mut slot = presentation_storage();
    let device = NativeDc::default();
    let mut dc = NativeDevice::unopened(&device, &mut slot).ok()?;
    let size = Point::new(4, 1);
    dc.open(OD_METAFILE, &mut DeviceOpen { pixels: Some(&mut storage), size, colors: &[] }).ok()?;
    let ps = dc.create(size, GPIA_ASSOC | PU_PELS).ok()?;
    ps.set_pel_at(Point::new(1, 0)).ok()?;
    let mut data = DeviceEscape {
        input: &[0xab, 0x80, 0, 0x99, 0x78], output: &mut [], written: usize::MAX, presentation: Some(ps),
    };
    if escape(Some(&device), 16303, Some(&mut data)) != 0 || data.written != usize::MAX {
        return None;
    }
    dc.presentation()?.set_pel_at(Point::new(3, 0)).ok()?;
    dc.set_metafile_recording(false).ok()?;
    let mut paused = DeviceEscape {
        input: &[], output: &mut [], written: usize::MAX, presentation: dc.presentation(),
    };
    if escape(Some(&device), 16300, Some(&mut paused)) != 0 || paused.written != usize::MAX {
        return None;
    }
    let metafile = dc.close_metafile().ok()?;
    let order = [0xfe, 0xd5, 0, 15, 0, 0x13, 0xaf, 0x3f, 0, 0, 5, 0, 0, 0, 0xab, 0x80, 0, 0x99, 0x78];
    let page = [0xfe, 0xd5, 0, 10, 0, 0x13, 0xac, 0x3f, 0, 0, 0, 0, 0, 0];
    (metafile.bytes().windows(order.len()).any(|bytes| bytes == order)
        && metafile.bytes().windows(page.len()).any(|bytes| bytes == page)).then_some(())
}

#[inline(never)]
fn check_printer_journal(gpi: &gpi_files::NativeModule<'_>) -> Option<()> {
    use dcpu32_gpi::device::{
        DeviceEscape, DeviceOpen, NativeDc, NativeDevice, DEVESC_QUERYESCSUPPORT, DEVESC_STD_JOURNAL, OD_DIRECT,
    };
    use dcpu32_user::{close, lseek, read, temporary::mkstemp, unlink, SEEK_SET};
    let address = gpi.entry_by_ordinal(4)?;
    if Some(address) != gpi.entry(b"DEVESCAPE") {
        return None;
    }
    let escape: for<'a> extern "C" fn(Option<&NativeDc<'a>>, i32, Option<&mut DeviceEscape<'_, 'a>>) -> i32 =
        unsafe { core::mem::transmute(address) };
    let mut name = *b"/tmp/gpi-journal.XXXXXX";
    let fd = mkstemp(&mut name).ok()?;
    let result = (|| {
        unlink(&name).ok()?;
        let append = |bytes: &[u8]| write_all(fd, bytes).is_ok();
        let dc = NativeDc::with_direct_printer(|_| false).with_printer_journal(&append);
        let mut slot = presentation_storage();
        let mut device = NativeDevice::unopened(&dc, &mut slot).ok()?;
        device.open(OD_DIRECT, &mut DeviceOpen { pixels: None, size: Point::default(), colors: &[] }).ok()?;
        let query = DEVESC_STD_JOURNAL.to_le_bytes();
        let mut output = [0xa5; 8];
        let mut data = DeviceEscape {
            input: &query, output: &mut output, written: usize::MAX, presentation: None,
        };
        if escape(Some(&dc), DEVESC_QUERYESCSUPPORT, Some(&mut data)) != 1 {
            return None;
        }
        let payload = [0, 0x7f, 0xd5, 0, 0x99];
        data.input = &payload;
        if escape(Some(&dc), DEVESC_STD_JOURNAL, Some(&mut data)) != 1
            || data.written != usize::MAX || output != [0xa5; 8]
        {
            return None;
        }
        device.close().ok()?;
        lseek(fd, 0, SEEK_SET).ok()?;
        let mut saved = [0xff; 8];
        let count = read(fd, &mut saved).ok()?;
        (saved.get(..count)? == payload).then_some(())
    })();
    let closed = close(fd).ok();
    result.and(closed)
}

#[inline(never)]
fn check_metafile_printer(gpi: &gpi_files::NativeModule<'_>, dc: &dcpu32_gpi::device::NativeDc<'_>, ps: &mut Gpi<'_>)
    -> Option<()>
{
    // One binary escape in a hidden segment, with the original 4.99 payload.
    let mut image = [
        0, 8, 0xd3, 0xa8, 0xa8, 0, 0, 0,
        0, 8, 0xd3, 0xa8, 0xbb, 0, 0, 0,
        0, 44, 0xd3, 0xee, 0xbb, 0, 0, 0,
        0x70, 0x0e, 0, 0, 0, 0, 0xf0, 0, 0, 20, 0, 0, 0, 0, 0, 0,
        0xfe, 0xd5, 0, 16, 0, 0x13, 0xaf, 0x3f, 0, 0, 6, 0, 0, 0, 0xab, 0x80, 0, 0x99, 0x78, 0x56,
        0, 8, 0xd3, 0xa9, 0xbb, 0, 0, 0,
        0, 8, 0xd3, 0xa9, 0xa8, 0, 0, 0,
    ];
    play_printer_metafile(gpi, dc, ps, &mut image, &mut [0; 128], &[])
}

#[inline(never)]
fn play_printer_metafile(
    gpi: &gpi_files::NativeModule<'_>, dc: &dcpu32_gpi::device::NativeDc<'_>, ps: &mut Gpi<'_>,
    image: &mut [u8], scratch: &mut [u8], options: &[i32],
) -> Option<()> {
    use dcpu32_gpi::metafile::{Metafile, PlayMetafile};
    let address = gpi.entry_by_ordinal(237)?;
    if Some(address) != gpi.entry(b"GPIPLAYMETAFILE") {
        return None;
    }
    let play: extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, &Option<Metafile<'_>>, &mut PlayMetafile<'_, '_>) -> i32 =
        unsafe { core::mem::transmute(address) };
    let met = Some(Metafile::load(image).ok()?);
    static mut MET_PRINT_SEGMENTS: SegmentStore<'static> = SegmentStore::new();
    // The guest runs this check on its main thread before other graphics calls.
    let segments = unsafe { &mut *core::ptr::addr_of_mut!(MET_PRINT_SEGMENTS) };
    let mut request = PlayMetafile {
        printer: Some(dc), options, renumbered_segments: None, description: &mut [], scratch,
    };
    (play(ps, segments, &met, &mut request) == 1).then_some(())
}

#[inline(never)]
fn record_standard_printer_job(
    gpi: &gpi_files::NativeModule<'_>, path: &[u8],
    public: &[dcpu32_gpi::font::ImageFont<'_>],
) -> Option<()> {
    use dcpu32_gpi::device::{
        DeviceEscape, DeviceOpen, NativeDc, NativeDevice, DEVESC_ENDDOC, DEVESC_NEWFRAME,
        DEVESC_STARTDOC, GPIA_ASSOC, OD_QUEUED, PU_PELS,
    };
    use dcpu32_programs::gpi_printer::publish_standard_spool;

    let open: for<'a> extern "C" fn(&mut NativeDevice<'a, '_>, i32, Option<&mut DeviceOpen<'a>>) -> *mut () =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(1)?) };
    type Escape = for<'a> extern "C" fn(Option<&NativeDc<'a>>, i32, Option<&mut DeviceEscape<'_, 'a>>) -> i32;
    let escape: Escape = unsafe { core::mem::transmute(gpi.entry_by_ordinal(4)?) };
    let create: extern "C" fn(&mut NativeDevice<'_, '_>, Option<&Point>, u32) -> *mut () =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(7)?) };
    let mut buffer = alloc::vec![0; 4096];
    let publish = |bytes: &[u8]| publish_standard_spool(path, bytes).is_ok();
    let dc = NativeDc::with_standard_spool(&mut buffer, &publish);
    let mut slot = presentation_storage();
    let mut device = NativeDevice::unopened(&dc, &mut slot).ok()?;
    let mut request = DeviceOpen { pixels: None, size: Point::default(), colors: &[] };
    if open(&mut device, OD_QUEUED, Some(&mut request)) != dc.handle().cast_mut()
        || create(&mut device, Some(&Point::default()), GPIA_ASSOC | PU_PELS).is_null()
    {
        return None;
    }
    let ps = device.presentation()?;
    fn command<'a>(escape: Escape, dc: &NativeDc<'a>, ps: &mut Gpi<'a>, code: i32, input: &[u8]) -> i32 {
        let mut data = DeviceEscape { input, output: &mut [], written: 0, presentation: Some(ps) };
        escape(Some(dc), code, Some(&mut data))
    }
    if command(escape, &dc, ps, DEVESC_STARTDOC, b"Recorded job\0") != 1 {
        return None;
    }
    ps.set_foreground(-1).ok()?;
    if public.is_empty() {
        use dcpu32_gpi::path::FillMode;
        // Both intersections are needed to crop the raster row to x=1 through x=12.
        for (left, right, mode) in [(1, 18, FillMode::Alternate), (0, 12, FillMode::Winding)] {
            ps.begin_path(1).ok()?;
            ps.set_position(Point::new(left, 0)).ok()?;
            ps.line(Point::new(right, 0)).ok()?;
            ps.line(Point::new(right, 2)).ok()?;
            ps.line(Point::new(left, 2)).ok()?;
            ps.end_path().ok()?;
            ps.set_clip_path(1, mode, None).ok()?;
        }
        ps.set_position(Point::new(0, 1)).ok()?;
        use dcpu32_gpi::pmgre::ImageBits;
        let image: extern "C" fn(&mut Gpi<'_>, i32, Option<&ImageBits<'_>>) -> i32 =
            unsafe { core::mem::transmute(gpi.entry_by_ordinal(201)?) };
        let row = ImageBits { size: Point::new(21, 1), bytes: &[0xff, 0xff, 0xf8] };
        if image(ps, 0, Some(&row)) != 1 {
            return None;
        }
    } else {
        use dcpu32_gpi::logical_font::{FontAttrs, FontCatalog, FontMatch};
        ps.set_font_catalog(FontCatalog { public, private: &[] }).ok()?;
        if ps.create_log_font(1, Some(*b"QUEUE   "), &FontAttrs { face: b"Courier", ..FontAttrs::default() }).ok()? != FontMatch::Exact {
            return None;
        }
        ps.set_char_set(1).ok()?;
        ps.char_string_at(Point::new(1, 20), None, b"A").ok()?;
    }
    if command(escape, &dc, ps, DEVESC_NEWFRAME, &[]) != 1 || command(escape, &dc, ps, DEVESC_ENDDOC, &[]) != 1 {
        return None;
    }
    device.destroy(None).ok()?;
    device.close().ok()
}

#[inline(never)]
fn check_spooler_process(gpi: &gpi_files::NativeModule<'_>) -> Option<()> {
    use dcpu32_programs::{gpi_printer::publish_standard_spool, io::read_bounded_file};
    use dcpu32_user::{
        close, execve, exit, fork, lstat, mkdir, open, read_dir, rmdir, unlink, waitpid,
        dirent::DirEntry,
        select::{select, Timeval},
        signal::{kill, SIGTERM},
        ENOENT, O_DIRECTORY, O_RDONLY,
    };

    const QUEUE: &[u8] = b"/tmp/gpi-queue";
    const PROGRAM: &[u8] = b"/gpi-spooler";
    let launch = |once| -> Option<i32> {
        let pid = fork().ok()?;
        if pid == 0 {
            let result = if once {
                execve(PROGRAM, &[PROGRAM, b"--once", QUEUE], &[])
            } else {
                execve(PROGRAM, &[PROGRAM, QUEUE], &[])
            };
            match result {
                Ok(never) => match never {},
                Err(_) => exit(126),
            }
        }
        Some(pid)
    };
    let queue_entry = || -> Option<Option<DirEntry>> {
        let fd = open(QUEUE, O_RDONLY | O_DIRECTORY).ok()?;
        let mut entries = [DirEntry::EMPTY; 8];
        let read = read_dir(fd, &mut entries, 0).ok();
        let closed = close(fd).ok();
        let count = read.and_then(|count| closed.map(|()| count))?;
        let mut jobs = entries[..count].iter().filter(|entry| !matches!(entry.name(), b"." | b".."));
        let job = jobs.next().copied();
        jobs.next().is_none().then_some(job)
    };
    mkdir(QUEUE, 0o700).ok()?;
    let bad = b"/tmp/gpi-queue/00-bad.met";
    publish_standard_spool(bad, b"broken job").ok()?;
    let once = launch(true)?;
    if waitpid(once, 0).ok()? != (once, 1 << 8) || lstat(bad).err()? != ENOENT {
        return None;
    }
    let failed = queue_entry()??;
    if !failed.name().starts_with(b".printing-") {
        return None;
    }
    let mut path = b"/tmp/gpi-queue/.printing-XXXXXX".to_vec();
    path.get_mut(QUEUE.len() + 1..)?.copy_from_slice(failed.name());
    let mut data = [0; 10];
    if read_bounded_file(&path, &mut data).ok()? != Some(data.len()) || &data != b"broken job" {
        return None;
    }
    unlink(&path).ok()?;

    let watch = launch(false)?;
    let printed = (|| {
        let delay = Timeval { tv_sec: 0, tv_usec: 50_000 };
        select(0, None, None, None, Some(delay)).ok()?;
        let drain = || {
            for _ in 0..100 {
                if queue_entry()?.is_none() {
                    return Some(());
                }
                select(0, None, None, None, Some(delay)).ok()?;
            }
            None
        };
        record_standard_printer_job(gpi, b"/tmp/gpi-queue/01-line.met", &[])?;
        drain()?;
        use dcpu32_gpi::pmgre::{FontStorage, PublicFontRequest};
        let load: extern "C" fn(&mut PublicFontRequest<'_>) -> i32 = unsafe { core::mem::transmute(gpi.entry_by_ordinal(278)?) };
        let unload: extern "C" fn(&mut PublicFontRequest<'_>) -> i32 = unsafe { core::mem::transmute(gpi.entry_by_ordinal(279)?) };
        let mut bytes = alloc::vec![0; 338000];
        let mut add = PublicFontRequest { name: b"FONTS", libpath: b"/OS2/DLL", scratch: Some(&mut bytes), file_error: 0 };
        if load(&mut add) != 1 {
            return (add.file_error == ENOENT).then_some(());
        }
        let result = (|| {
            let mut entries = [const { core::mem::MaybeUninit::uninit() }; 18];
            let fonts = gpi_files::read_public_fonts(FontStorage { bytes: &mut bytes, entries: &mut entries }).ok()?;
            if fonts.is_empty() {
                return None;
            }
            record_standard_printer_job(gpi, b"/tmp/gpi-queue/02-font.met", fonts)?;
            drain()
        })();
        let mut remove = PublicFontRequest { name: b"FONTS", libpath: b"", scratch: None, file_error: 0 };
        if unload(&mut remove) != 1 {
            return None;
        }
        result
    })();
    let stopped = kill(watch, SIGTERM).ok().and_then(|()| waitpid(watch, 0).ok());
    if stopped != Some((watch, SIGTERM as i32)) {
        return None;
    }
    printed.and(rmdir(QUEUE).ok())
}

#[inline(never)]
fn check_raster_printer(gpi: &gpi_files::NativeModule<'_>, kind: i32) -> Option<()> {
    use dcpu32_gpi::device::{
        DeviceEscape, DeviceOpen, NativeDc, NativeDevice, DEVESC_ENDDOC, DEVESC_FLUSHOUTPUT,
        DEVESC_GETSCALINGFACTOR, DEVESC_NEWFRAME, DEVESC_NEXTBAND, DEVESC_QUERYESCSUPPORT, DEVESC_STARTDOC,
        GPIA_ASSOC, IBM4201_PAGE_BYTES, IBM4201_PAGE_PELS, OD_QUEUED, PU_PELS,
    };
    use dcpu32_programs::gpi_printer::{
        print_standard_spool, publish_standard_spool, write_lpt1, PosixPrinterQueue,
    };

    let open: for<'a> extern "C" fn(&mut NativeDevice<'a, '_>, i32, Option<&mut DeviceOpen<'a>>) -> *mut () =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(1)?) };
    let close: extern "C" fn(&mut NativeDevice<'_, '_>, *const ()) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(2)?) };
    let escape: for<'a> extern "C" fn(Option<&NativeDc<'a>>, i32, Option<&mut DeviceEscape<'_, 'a>>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(4)?) };
    let create: extern "C" fn(&mut NativeDevice<'_, '_>, Option<&Point>, u32) -> *mut () =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(7)?) };
    let query: extern "C" fn(&mut Gpi<'_>, Option<&mut Point>) -> u32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(9)?) };
    let query_cell: extern "C" fn(&mut Gpi<'_>, Option<&mut Point>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(169)?) };
    let destroy: extern "C" fn(&mut NativeDevice<'_, '_>, *const (), Option<&mut SegmentStore<'_>>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(10)?) };
    type Plot = extern "C" fn(&mut Gpi<'_>, Option<&Point>, Option<&mut SegmentStore<'_>>) -> i32;
    let move_to: Plot = unsafe { core::mem::transmute(gpi.entry_by_ordinal(128)?) };
    let line: Plot = unsafe { core::mem::transmute(gpi.entry_by_ordinal(129)?) };

    let mut raster = alloc::vec![0; IBM4201_PAGE_PELS];
    let mut encoded = alloc::vec![0; IBM4201_PAGE_BYTES];
    let queue = PosixPrinterQueue::default();
    let mut dc = NativeDc::with_raster_printer(write_lpt1, &mut raster, &mut encoded).ok()?;
    if kind == OD_QUEUED {
        dc = dc.with_printer_queue(&queue);
    }
    let mut ps = presentation_storage();
    let mut device = NativeDevice::unopened(&dc, &mut ps).ok()?;
    let mut request = DeviceOpen { pixels: None, size: Point::default(), colors: &[] };
    let hdc = open(&mut device, kind, Some(&mut request));
    if hdc != dc.handle().cast_mut() {
        return None;
    }
    let hps = create(&mut device, Some(&Point::default()), GPIA_ASSOC | PU_PELS);
    {
        let ps = device.presentation()?;
        if hps != core::ptr::from_mut(ps).cast() {
            return None;
        }
        let mut size = Point::default();
        let mut cell = Point::default();
        let mut job = DeviceEscape { input: b"Raster\0", output: &mut [0xa5; 2], written: 0, presentation: None };
        if query(ps, Some(&mut size)) & 0xfc != PU_PELS || size != Point::new(960, 792)
            || query_cell(ps, Some(&mut cell)) != 1 || cell != Point::new(12, 9)
            || (kind != OD_QUEUED && (move_to(ps, Some(&Point::new(1, 1)), None) != 1
                || line(ps, Some(&Point::new(12, 1)), None) != 1))
            || escape(Some(&dc), DEVESC_STARTDOC, Some(&mut job)) != 1
        {
            return None;
        }
        for (code, support, result) in [(DEVESC_NEXTBAND, 1, -1), (DEVESC_GETSCALINGFACTOR, 0, 0)] {
            let query = code.to_le_bytes();
            let mut band = [0xa5; 16];
            let mut data = DeviceEscape {
                input: &query, output: &mut band, written: usize::MAX, presentation: None,
            };
            if escape(Some(&dc), DEVESC_QUERYESCSUPPORT, Some(&mut data)) != support {
                return None;
            }
            data.input = &[];
            if escape(Some(&dc), code, Some(&mut data)) != result
                || data.written != usize::MAX || band != [0xa5; 16]
            {
                return None;
            }
        }
        check_metafile_printer(gpi, &dc, ps)?;
        job.input = &[];
        if kind == OD_QUEUED {
            let mut image = *include_bytes!("../../../gpi/tests/fixtures/ibm4201-std-line.met");
            let mut scratch = [0; 818];
            play_printer_metafile(gpi, &dc, ps, &mut image, &mut scratch, &[0, 4])?;
        } else if escape(Some(&dc), DEVESC_NEWFRAME, Some(&mut job)) != 1 {
            return None;
        }
        if move_to(ps, Some(&Point::new(20, 2)), None) != 1
            || line(ps, Some(&Point::new(30, 2)), None) != 1
            || escape(Some(&dc), DEVESC_FLUSHOUTPUT, Some(&mut job)) != 1
        {
            return None;
        }
        if kind == OD_QUEUED {
            write_all(1, b"native GPI LPT1 queued staged\n").ok()?;
        }
        if escape(Some(&dc), DEVESC_ENDDOC, Some(&mut job)) != 1
            || (kind == OD_QUEUED && (job.written != 2 || job.output == [0, 0]))
        {
            return None;
        }
        let output = [job.output[0], job.output[1]];
        let written = job.written;
        if escape(Some(&dc), DEVESC_FLUSHOUTPUT, Some(&mut job)) != 1712
            || job.written != written || job.output != &output
        {
            return None;
        }
        if kind == OD_QUEUED {
            let mut file = [0; 818];
            let mut scratch = [0; 818];
            print_standard_spool(b"/ibm4201-std-line.met", b"Archive job\0", &dc, ps,
                &mut file, &mut scratch).ok()?;
            let path = b"/tmp/gpi-standard-job.met";
            record_standard_printer_job(gpi, path, &[])?;
            if publish_standard_spool(path, b"collision") != Err(dcpu32_user::EEXIST) {
                return None;
            }
            dcpu32_user::unlink(path).ok()?;
            check_spooler_process(gpi)?;
        }
    }
    (close(&mut device, hdc) == 0 && destroy(&mut device, hps, None) == 1
        && close(&mut device, hdc) == 1).then_some(())
}

#[inline(never)]
fn check_discarded_printer_job(gpi: &gpi_files::NativeModule<'_>) -> Option<()> {
    use dcpu32_gpi::device::{
        DeviceEscape, DeviceOpen, NativeDc, NativeDevice, DEVESC_ABORTDOC, DEVESC_RAWDATA,
        DEVESC_STARTDOC, OD_QUEUED,
    };
    use dcpu32_programs::gpi_printer::{write_lpt1, PosixPrinterQueue};
    let open: for<'a> extern "C" fn(&mut NativeDevice<'a, '_>, i32, Option<&mut DeviceOpen<'a>>) -> *mut () =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(1)?) };
    let close: extern "C" fn(&mut NativeDevice<'_, '_>, *const ()) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(2)?) };
    let escape: for<'a> extern "C" fn(Option<&NativeDc<'a>>, i32, Option<&mut DeviceEscape<'_, 'a>>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(4)?) };
    let caps: unsafe extern "C" fn(Option<&NativeDc<'_>>, i32, i32, *mut i32) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(6)?) };
    let queue = PosixPrinterQueue::default();
    let dc = NativeDc::with_direct_printer(write_lpt1).with_printer_queue(&queue);
    let mut ps = presentation_storage();
    let mut device = NativeDevice::unopened(&dc, &mut ps).ok()?;
    let mut request = DeviceOpen { pixels: None, size: Point::default(), colors: &[] };
    let hdc = open(&mut device, OD_QUEUED, Some(&mut request));
    let mut family = -1;
    if hdc != dc.handle().cast_mut() || unsafe { caps(Some(&dc), 1, 1, &mut family) } != 1
        || family != OD_QUEUED
    {
        return None;
    }
    let mut data = DeviceEscape { input: b"Cancel\0", output: &mut [], written: 0, presentation: None };
    if escape(Some(&dc), DEVESC_STARTDOC, Some(&mut data)) != 1 {
        return None;
    }
    let bytes = alloc::vec![0xa5; 64 * 1024 + 1];
    data.input = &bytes;
    if escape(Some(&dc), DEVESC_RAWDATA, Some(&mut data)) != 1
        || escape(Some(&dc), DEVESC_ABORTDOC, Some(&mut data)) != 1
    {
        return None;
    }
    (close(&mut device, hdc) == 1).then_some(())
}

#[inline(never)]
fn check_direct_printer(gpi: &gpi_files::NativeModule<'_>) -> Option<()> {
    use dcpu32_gpi::device::{
        DeviceEscape, DeviceOpen, NativeDc, NativeDevice, DEVESC_ABORTDOC, DEVESC_DRAFTMODE,
        DEVESC_ENDDOC, DEVESC_FLUSHOUTPUT, DEVESC_NEWFRAME, DEVESC_QUERYESCSUPPORT, DEVESC_RAWDATA,
        DEVESC_STARTDOC, OD_DIRECT, OD_INFO, OD_QUEUED,
    };
    use dcpu32_programs::gpi_printer::write_lpt1;
    let open: for<'a> extern "C" fn(&mut NativeDevice<'a, '_>, i32, Option<&mut DeviceOpen<'a>>) -> *mut () =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(1)?) };
    let close: extern "C" fn(&mut NativeDevice<'_, '_>, *const ()) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(2)?) };
    let escape: for<'a> extern "C" fn(Option<&NativeDc<'a>>, i32, Option<&mut DeviceEscape<'_, 'a>>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(4)?) };
    let caps: unsafe extern "C" fn(Option<&NativeDc<'_>>, i32, i32, *mut i32) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(6)?) };
    let dc = NativeDc::with_direct_printer(write_lpt1);
    let other = NativeDc::with_direct_printer(write_lpt1);
    let mut ps = presentation_storage();
    let mut other_ps = presentation_storage();
    let mut device = NativeDevice::unopened(&dc, &mut ps).ok()?;
    let mut other_device = NativeDevice::unopened(&other, &mut other_ps).ok()?;
    let mut open_request = DeviceOpen { pixels: None, size: Point::default(), colors: &[] };
    let hdc = open(&mut device, OD_DIRECT, Some(&mut open_request));
    let other_hdc = open(&mut other_device, OD_QUEUED, Some(&mut open_request));
    if hdc != dc.handle().cast_mut() || !dc.is_open()
        || other_hdc != other.handle().cast_mut() || !other.is_open()
    {
        return None;
    }
    let mut values = [-1; 37];
    if unsafe { caps(Some(&dc), 1, 36, values.as_mut_ptr()) } != 1
        || values != [
            5, 2, 3, 65536, 792, 960, 88, 80, 2835, 4724, 9, 12,
            0, 0, 2, 1, 1, 0, 0, 127, 127, 0, 0, 1, 23, 8, 8, 1,
            0, 0, 0, 0, 2, 2, 2, 63, -1,
        ]
    {
        return None;
    }
    let mut invalid = [-1; 2];
    for (first, count) in [(0, 2), (36, 2), (1, 0)] {
        if unsafe { caps(Some(&dc), first, count, invalid.as_mut_ptr()) } != 0 || invalid != [-1; 2] {
            return None;
        }
    }

    for code in [DEVESC_STARTDOC, DEVESC_ENDDOC, DEVESC_ABORTDOC, DEVESC_RAWDATA,
        DEVESC_NEWFRAME, DEVESC_DRAFTMODE, DEVESC_FLUSHOUTPUT]
    {
        let query = code.to_le_bytes();
        let mut support = DeviceEscape { input: &query, output: &mut [], written: usize::MAX, presentation: None };
        if escape(Some(&dc), DEVESC_QUERYESCSUPPORT, Some(&mut support)) != 1
            || support.written != usize::MAX
        {
            return None;
        }
    }
    let mut job = DeviceEscape { input: b"Print test\0", output: &mut [0xa5; 2], written: usize::MAX, presentation: None };
    if escape(Some(&dc), DEVESC_STARTDOC, Some(&mut job)) != 1
        || escape(Some(&dc), DEVESC_STARTDOC, Some(&mut job)) != 1710
        || escape(Some(&other), DEVESC_STARTDOC, Some(&mut job)) != 1
    {
        return None;
    }
    let mut raw = DeviceEscape { input: &[], output: &mut [0xff], written: usize::MAX, presentation: None };
    write_all(1, b"native GPI LPT1 raw starting\n").ok()?;
    for (handle, bytes) in [(&dc, b"PAGE-ONE\0\r\n".as_slice()), (&other, b"B"), (&dc, b"C")] {
        raw.input = bytes;
        if escape(Some(handle), DEVESC_RAWDATA, Some(&mut raw)) != 1
            || raw.written != usize::MAX || raw.output != [0xff]
        {
            return None;
        }
    }
    job.input = &[];
    if escape(Some(&dc), DEVESC_NEWFRAME, Some(&mut job)) != 1
        || escape(Some(&dc), DEVESC_DRAFTMODE, Some(&mut job)) != 1
        || escape(Some(&other), DEVESC_FLUSHOUTPUT, Some(&mut job)) != 1
        || escape(Some(&dc), DEVESC_ABORTDOC, Some(&mut job)) != 1
        || escape(Some(&dc), DEVESC_FLUSHOUTPUT, Some(&mut job)) != 1712
        || escape(Some(&dc), DEVESC_ENDDOC, Some(&mut job)) != 1712
        || escape(Some(&other), DEVESC_ENDDOC, Some(&mut job)) != 1
        || job.written != usize::MAX || job.output != [0xa5; 2]
    {
        return None;
    }
    check_raster_printer(gpi, OD_DIRECT)?;
    check_raster_printer(gpi, OD_INFO)?;
    check_discarded_printer_job(gpi)?;
    check_raster_printer(gpi, OD_QUEUED)?;
    write_all(1, b"native GPI LPT1 raw delivered\n").ok()?;
    if close(&mut device, hdc) != 1 || dc.is_open()
        || escape(Some(&dc), DEVESC_RAWDATA, Some(&mut raw)) != -1
        || close(&mut other_device, other_hdc) != 1 || other.is_open()
    {
        return None;
    }
    let info_hdc = open(&mut other_device, OD_INFO, Some(&mut open_request));
    job.input = b"Info\0";
    if info_hdc != other.handle().cast_mut()
        || unsafe { caps(Some(&other), 1, 2, invalid.as_mut_ptr()) } != 1 || invalid != [6, 2]
        || escape(Some(&other), DEVESC_STARTDOC, Some(&mut job)) != 1
        || escape(Some(&other), DEVESC_RAWDATA, Some(&mut raw)) != 1
        || escape(Some(&other), DEVESC_NEWFRAME, Some(&mut job)) != 1
        || escape(Some(&other), DEVESC_ENDDOC, Some(&mut job)) != 1
        || close(&mut other_device, info_hdc) != 1
        || unsafe { caps(Some(&other), 1, 1, invalid.as_mut_ptr()) } != 0 || invalid != [6, 2]
    {
        return None;
    }
    let fd = dcpu32_user::open(dcpu32_user::ninep::LPT1_PATH, dcpu32_user::O_WRONLY).ok()?;
    dcpu32_user::close(fd).ok()
}

#[inline(never)]
fn check_driver_info(
    gre: &gpi_files::NativeModule<'_>, ps: &Gpi<'_>,
    display: &dcpu32_gpi::device::NativeDc<'_>, memory: &dcpu32_gpi::device::NativeDc<'_>,
) -> Option<()> {
    use dcpu32_gpi::bitmap::BitmapInfo;
    use dcpu32_gpi::device::{DriverInfoTarget, NativeDc};
    type Get = extern "C" fn(Option<&NativeDc<'_>>, Option<&DriverInfoTarget<'_, '_>>) -> u32;
    type Set = extern "C" fn(Option<&NativeDc<'_>>, Option<&DriverInfoTarget<'_, '_>>, u32) -> u32;
    let get = gre.entry_by_ordinal(30)?;
    let set = gre.entry_by_ordinal(31)?;
    if Some(get) != gre.entry(b"GETDRIVERINFO") || Some(set) != gre.entry(b"SETDRIVERINFO") {
        return None;
    }
    let get: Get = unsafe { core::mem::transmute(get) };
    let set: Set = unsafe { core::mem::transmute(set) };
    let dc = DriverInfoTarget::Device(memory);
    let mut pixels = [0; 4];
    let mut colors = [Rgb::BLACK; 2];
    let bitmap = ps.create_bitmap(
        BitmapInfo { width: 1, height: 1, bits: 1 }, None, &mut pixels, &mut colors,
    ).ok()?;
    let bitmap = DriverInfoTarget::Bitmap(&bitmap);
    let closed = NativeDc::default();
    let invalid = DriverInfoTarget::Device(&closed);
    let failure = u32::MAX;
    if get(None, Some(&dc)) != failure || get(Some(memory), None) != failure
        || get(Some(&closed), Some(&dc)) != failure || get(Some(memory), Some(&invalid)) != failure
        || get(Some(display), Some(&dc)) != failure || get(Some(display), Some(&bitmap)) != failure
        || set(Some(display), Some(&dc), 99) != failure || set(Some(display), Some(&bitmap), 99) != failure
        || get(Some(memory), Some(&dc)) != 0 || get(Some(memory), Some(&bitmap)) != 0
        || set(Some(memory), Some(&dc), 0x8765_4321) != 0
        || set(Some(memory), Some(&bitmap), 0x1234_5678) != 0
        || set(Some(memory), Some(&bitmap), 0x1020_3040) != 0x1234_5678
        || get(Some(memory), Some(&dc)) != 0x8765_4321
        || get(Some(memory), Some(&bitmap)) != 0x1020_3040
    {
        return None;
    }
    Some(())
}

#[inline(never)]
fn check_engine_entry2(gre: &gpi_files::NativeModule<'_>, dc: &dcpu32_gpi::device::NativeDc<'_>) -> Option<()> {
    use dcpu32_gpi::device::NativeDc;
    let address = gre.entry_by_ordinal(12)?;
    if Some(address) != gre.entry(b"GREENTRY2") {
        return None;
    }
    let entry: extern "C" fn(Option<&NativeDc<'_>>, u32) -> i32 = unsafe { core::mem::transmute(address) };
    let closed = NativeDc::default();
    (entry(Some(dc), 0x020a) == 0
        && entry(None, 0x420a) == 0
        && entry(Some(&closed), 0x420a) == 0
        && entry(None, 0x020a) == -1
        && entry(Some(&closed), 0x020a) == -1
        && entry(Some(dc), dcpu32_gpi::pmgre::QUERY_CODE_PAGE) == -1)
        .then_some(())
}

#[inline(never)]
fn check_dev_std_open(gpi: &gpi_files::NativeModule<'_>, gre: &gpi_files::NativeModule<'_>) -> Option<()> {
    use dcpu32_gpi::device::{DeviceOpen, NativeDc, NativeDevice, DC_OPEN, DC_STANDARD_CLOSE, OD_METAFILE};
    use dcpu32_gpi::metafile::Metafile;
    use dcpu32_gpi::pmgre::{DC_LIFECYCLE_SLOT, QUERY_DC_DATA, SET_DC_DATA};

    let address = gpi.entry_by_ordinal(259)?;
    if Some(address) != gpi.entry(b"DEVSTDOPEN") {
        return None;
    }
    let mark: extern "C" fn(Option<&NativeDc<'_>>) -> i32 = unsafe { core::mem::transmute(address) };
    let query: unsafe extern "C" fn(*mut (), *mut (), u32, u32) -> i32 =
        unsafe { core::mem::transmute(gre.entry_by_ordinal(14)?) };
    let set: unsafe extern "C" fn(*mut (), *mut (), i32, u32, u32) -> i32 =
        unsafe { core::mem::transmute(gre.entry_by_ordinal(15)?) };
    let open: for<'a> extern "C" fn(&mut NativeDevice<'a, '_>, i32, Option<&mut DeviceOpen<'a>>) -> *mut () =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(1)?) };
    let close: extern "C" fn(&mut NativeDevice<'_, '_>, *const ()) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(2)?) };
    let finish: for<'a> extern "C" fn(&mut NativeDevice<'a, '_>, *const (), &mut Option<Metafile<'a>>) -> i32 =
        unsafe { core::mem::transmute(gpi.entry_by_ordinal(258)?) };
    let mut buffers = [[0; 1024]; 2];
    let dc = NativeDc::default();
    let mut storage = presentation_storage();
    let mut device = NativeDevice::unopened(&dc, &mut storage).ok()?;
    let index = core::ptr::without_provenance_mut(DC_LIFECYCLE_SLOT as usize);
    if mark(None) != 0 || mark(Some(&dc)) != 0 {
        return None;
    }
    for (scratch, explicit) in buffers.iter_mut().zip([false, true]) {
        let mut request = DeviceOpen { pixels: Some(scratch), size: Point::new(32, 32), colors: &[] };
        let hdc = open(&mut device, OD_METAFILE, Some(&mut request));
        if hdc.is_null()
            || unsafe { query(hdc, index, 0, QUERY_DC_DATA) } != DC_OPEN as i32
            || unsafe { set(hdc, core::ptr::null_mut(), DC_LIFECYCLE_SLOT, 0, SET_DC_DATA) } != 0
            || mark(Some(&dc)) != 1 || mark(Some(&dc)) != 1
            || unsafe { query(hdc, index, 0, QUERY_DC_DATA) } != (DC_OPEN | DC_STANDARD_CLOSE) as i32
        {
            return None;
        }
        let mut metafile = None;
        if explicit && (finish(&mut device, hdc, &mut metafile) != 1 || metafile.is_none()) {
            return None;
        }
        if close(&mut device, hdc) != 1 || mark(Some(&dc)) != 0
            || unsafe { query(hdc, index, 0, QUERY_DC_DATA) } != -1
            || (!explicit && (finish(&mut device, hdc, &mut metafile) != 0 || metafile.is_some()))
        {
            return None;
        }
    }
    Some(())
}

#[inline(never)]
fn check_gre_segment_memory(gre: &mut gpi_files::NativeModule<'_>) -> Option<()> {
    use dcpu32_gpi::segment_memory::{ERROR_INVALID_PARAMETER, SEGMENT_BYTES};
    use gpi_files::SegmentAllocation;
    use dcpu32_user::{exit, fork, vm, waitpid};

    let initialize = gre.entry_by_ordinal(4)?;
    if Some(initialize) != gre.entry(b"GREINITIALIZE") || !gre.initialize_pmgre() {
        return None;
    }
    let alloc = gre.entry_by_ordinal(100)?;
    let huge = gre.entry_by_ordinal(101)?;
    let free = gre.entry_by_ordinal(102)?;
    let flush = gre.entry_by_ordinal(103)?;
    if Some(alloc) != gre.entry(b"SSALLOCSEG") || Some(huge) != gre.entry(b"SSALLOCHUGE")
        || Some(free) != gre.entry(b"SSFREESEG") || Some(flush) != gre.entry(b"SSFLUSHSEGS")
    {
        return None;
    }
    let alloc: unsafe extern "C" fn(*mut (), u16, u16) -> u32 =
        unsafe { core::mem::transmute(alloc) };
    let huge: unsafe extern "C" fn(*mut (), u16, u16, u16, u16) -> u32 =
        unsafe { core::mem::transmute(huge) };
    let free: unsafe extern "C" fn(*mut ()) -> u32 =
        unsafe { core::mem::transmute(free) };
    let alloc = |slot: &mut Option<SegmentAllocation>, size, flags| unsafe {
        alloc(core::ptr::from_mut(slot).cast(), size, flags)
    };
    let huge = |slot: &mut Option<SegmentAllocation>, full, partial, maximum, flags| unsafe {
        huge(core::ptr::from_mut(slot).cast(), full, partial, maximum, flags)
    };
    let free = |slot: &mut Option<SegmentAllocation>| unsafe {
        free(core::ptr::from_mut(slot).cast())
    };
    let mut slot = None;
    if free(&mut slot) != ERROR_INVALID_PARAMETER || huge(&mut slot, 256, 0, 0, 0) != ERROR_INVALID_PARAMETER
        || slot.is_some() || alloc(&mut slot, 0, 0) != 0 || slot.as_ref()?.size() != SEGMENT_BYTES
        || alloc(&mut slot, 1, 0) != ERROR_INVALID_PARAMETER || free(&mut slot) != 0 || slot.is_some()
        || huge(&mut slot, 1, 17, 0, 0) != 0
    {
        return None;
    }
    let mut extra = None;
    if alloc(&mut extra, 17, 0) != 0 {
        return None;
    }
    let old = extra.as_ref()?.address();
    let mapping = slot.as_ref()?;
    if mapping.size() != SEGMENT_BYTES + 17 {
        return None;
    }
    let before = unsafe { mapping.address().add(SEGMENT_BYTES as usize - 1) };
    let after = unsafe { mapping.address().add(SEGMENT_BYTES as usize + 16) };
    if unsafe { before.read_volatile() | after.read_volatile() } != 0 {
        return None;
    }
    unsafe { before.write_volatile(19); }
    let child = fork().ok()?;
    if child == 0 {
        if !gre.initialize_pmgre() || unsafe { before.read_volatile() } != 19 {
            exit(1);
        }
        unsafe { after.write_volatile(23); }
        if unsafe { gre.flush_pmgre_segments(1) } != 0
            || !mapping.address().is_null() || extra.as_ref().map(SegmentAllocation::size) != Some(0)
            || unsafe { vm::mprotect(old, 17, vm::PROT_READ) }.is_ok()
            || !gre.initialize_pmgre()
        {
            exit(1);
        }
        exit(0);
    }
    if waitpid(child, 0).ok()? != (child, 0) || !gre.initialize_pmgre() || unsafe { after.read_volatile() } != 23
        || extra.as_ref()?.address() != old || free(&mut slot) != 0 || slot.is_some()
        || free(&mut slot) != ERROR_INVALID_PARAMETER || unsafe { gre.flush_pmgre_segments(0) } != 0
        || !extra.as_ref()?.address().is_null() || unsafe { vm::mprotect(old, 17, vm::PROT_READ) }.is_ok()
        || alloc(&mut slot, 17, 0) != 0 || free(&mut extra) != ERROR_INVALID_PARAMETER
        || extra.is_some() || slot.as_ref()?.size() != 17 || free(&mut slot) != 0
    {
        return None;
    }
    Some(())
}

#[inline(never)]
fn check_gre_segment_grant(gre: &mut gpi_files::NativeModule<'_>) -> Option<()> {
    use dcpu32_gpi::segment_memory::{ERROR_INVALID_PARAMETER, SEGMENT_BYTES};
    use dcpu32_user::{close, exit, fork, pipe, waitpid, EACCES};
    use gpi_files::SegmentAllocation;

    let alloc = gre.entry_by_ordinal(101)?;
    let server = gre.entry_by_ordinal(104)?;
    if Some(alloc) != gre.entry(b"SSALLOCHUGE") || Some(server) != gre.entry(b"SSSERVER") {
        return None;
    }
    let alloc: unsafe extern "C" fn(*mut (), u16, u16, u16, u16) -> u32 =
        unsafe { core::mem::transmute(alloc) };
    let grant: extern "C" fn(u32) -> u32 = unsafe { core::mem::transmute(server) };
    let size = SEGMENT_BYTES * 17 + 1;
    let mut slot = None::<SegmentAllocation>;
    if unsafe { alloc(core::ptr::from_mut(&mut slot).cast(), 17, 1, 0, 0) } != 0
        || grant(0) != ERROR_INVALID_PARAMETER
    {
        return None;
    }
    let source = slot.as_ref()?;
    let id = source.shared_id()?;
    if source.size() != size {
        return None;
    }

    let outsider = fork().ok()?;
    if outsider == 0 {
        if !gre.initialize_pmgre() || unsafe { gre.flush_pmgre_segments(0) } != 0 {
            exit(1);
        }
        exit(i32::from(!matches!(SegmentAllocation::attach(id), Err(EACCES))));
    }
    if waitpid(outsider, 0).ok()? != (outsider, 0) {
        return None;
    }
    let (ready_in, ready_out) = pipe().ok()?;
    let (granted_in, granted_out) = pipe().ok()?;
    let recipient = fork().ok()?;
    if recipient == 0 {
        let _ = close(ready_in);
        let _ = close(granted_out);
        let used = (|| {
            if !gre.initialize_pmgre() || unsafe { gre.flush_pmgre_segments(0) } != 0
                || !source.address().is_null()
            {
                return None;
            }
            write_all(ready_out, &[1]).ok()?;
            if dcpu32_programs::io::read_byte(granted_in).ok()? != Some(1) {
                return None;
            }
            let mapping = SegmentAllocation::attach(id).ok()?;
            if mapping.size() != size {
                return None;
            }
            let last = unsafe { mapping.address().add(size as usize - 1) };
            if unsafe { last.read_volatile() } != 19 {
                return None;
            }
            unsafe { last.write_volatile(23); }
            (unsafe { gre.flush_pmgre_segments(0) } == 0 && mapping.address().is_null()
                && matches!(SegmentAllocation::attach(id), Err(EACCES))).then_some(())
        })();
        exit(i32::from(used.is_none()));
    }

    let _ = close(ready_out);
    let _ = close(granted_in);
    let last = unsafe { source.address().add(size as usize - 1) };
    unsafe { last.write_volatile(19); }
    let signaled = dcpu32_programs::io::read_byte(ready_in).ok() == Some(Some(1))
        && grant(recipient as u32) == 0 && write_all(granted_out, &[1]).is_ok();
    let _ = close(granted_out);
    let _ = close(ready_in);
    let status = waitpid(recipient, 0).ok()?;
    (signaled && status == (recipient, 0) && unsafe { last.read_volatile() } == 23).then_some(())
}

#[inline(never)]
fn check_inner_gre_entry(
    gre: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'_>, dc: &dcpu32_gpi::device::NativeDc<'_>,
) -> Option<()> {
    use dcpu32_gpi::device::{DeviceNames, CAPS_WIDTH, DC_OPEN};
    use dcpu32_gpi::pmgre::{
        CHAR_STRING_POS, CONVERT_POINTS, DC_LIFECYCLE_SLOT, QUERY_CODE_PAGE, QUERY_DC_DATA,
        QUERY_DEVICE_CAPS, QUERY_DEVICE_NAMES, QUERY_TEXT_POSITIONS, SET_DC_DATA,
    };
    use dcpu32_gpi::transform::Space;

    let address = gre.entry_by_ordinal(3)?;
    if Some(address) != gre.entry(b"INNERGREENTRY") {
        return None;
    }
    let dispatch: unsafe extern "C" fn(u32, *const *mut (), u32) -> i32 =
        unsafe { core::mem::transmute(address) };
    let call = |selector, args: &[*mut ()]| unsafe { dispatch(selector, args.as_ptr(), args.len() as u32) };
    let zero = core::ptr::null_mut();
    let word = core::ptr::without_provenance_mut;
    let hdc = dc.handle().cast_mut();
    let code_page = ps.query_cp();
    let hps = core::ptr::from_mut(ps).cast();
    let caps = dc.capabilities()?;
    let mut width = 0;
    let original = Point::new(4, 7);
    let mut point = original;
    let mut names = DeviceNames {
        driver: b"DISPLAY", name_count: 0, names: &mut [], descriptions: &mut [],
        data_type_count: 0, data_types: &mut [],
    };
    if call(0x020a, &[zero]) != 0 || call(0x420a, &[zero]) != 0
        || call(QUERY_CODE_PAGE, &[hps, zero]) != i32::from(code_page)
        || call(QUERY_DC_DATA, &[hdc, word(DC_LIFECYCLE_SLOT as usize), zero]) != DC_OPEN as i32
        || call(SET_DC_DATA, &[hdc, word(DC_OPEN as usize), word(DC_LIFECYCLE_SLOT as usize), zero]) != 1
        || call(QUERY_DEVICE_CAPS, &[core::ptr::from_ref(&caps).cast_mut().cast(), word(CAPS_WIDTH as usize),
            core::ptr::from_mut(&mut width).cast(), word(1), zero]) != 1
        || width != HGC_WIDTH as i32
        || call(CONVERT_POINTS, &[hps, word(Space::World as usize), word(Space::World as usize), word(1),
            core::ptr::from_mut(&mut point).cast(), zero]) != 1 || point != original
        || call(QUERY_DEVICE_NAMES, &[zero, zero, zero, zero, core::ptr::from_mut(&mut names).cast(), zero, zero]) != 1
        || names.name_count != 1 || names.data_type_count != 0
        || call(QUERY_TEXT_POSITIONS, &[hps, zero, zero, zero, zero, zero, zero, zero]) != 0
        || call(CHAR_STRING_POS, &[hps, zero, zero, zero, zero, zero, zero, zero, zero]) != 0
        || call(QUERY_CODE_PAGE, &[zero]) != -1 || call(QUERY_DC_DATA, &[zero, zero]) != -1
        || call(u32::MAX, &[zero, zero]) != -1 || call(QUERY_CODE_PAGE, &[zero; 10]) != -1
        || unsafe { dispatch(QUERY_CODE_PAGE, core::ptr::null(), 2) } != -1
    {
        return None;
    }
    Some(())
}

#[inline(never)]
fn check_start_request(gpi: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'_>, segments: &SegmentStore<'_>) -> Option<()> {
    use dcpu32_gpi::GpiRequest;
    let address = gpi.entry_by_ordinal(254)?;
    if Some(address) != gpi.entry(b"GPISTARTREQUEST") {
        return None;
    }
    let start: for<'a, 'b> extern "C" fn(
        &mut Option<GpiRequest<'a, 'b>>, Option<&'a mut Gpi<'b>>, &SegmentStore<'_>, u32,
    ) -> u32 = unsafe { core::mem::transmute(address) };
    {
        let mut out = None;
        if start(&mut out, None, segments, 0) != 0x2070 {
            return None;
        }
    }
    {
        let mut out = None;
        if start(&mut out, Some(ps), segments, 0x40040) != 0x20c7 || out.is_some() {
            return None;
        }
    }
    {
        let mut out = None;
        if start(&mut out, Some(ps), segments, 0) != 0 {
            return None;
        }
        let mut nested = None;
        if start(&mut nested, Some(out.as_mut()?.presentation()), segments, 0) != 0x20dd || nested.is_some() {
            return None;
        }
    }
    let mut out = None;
    (start(&mut out, Some(ps), segments, 0) == 0 && out.is_some()).then_some(())
}

#[inline(never)]
fn check_engine_ps_handle(
    gpi: &gpi_files::NativeModule<'_>, gre: &gpi_files::NativeModule<'_>, ps: &mut Gpi<'_>,
) -> Option<()> {
    let address = gpi.entry_by_ordinal(262)?;
    if Some(address) != gpi.entry(b"GPICONVPSH") {
        return None;
    }
    let convert: extern "C" fn(Option<&mut Gpi<'_>>) -> *mut () =
        unsafe { core::mem::transmute(address) };
    if !convert(None).is_null() {
        return None;
    }
    let micro = ps.is_micro();
    let expected = core::ptr::from_mut(&mut *ps).cast::<()>();
    let code_page = ps.query_cp();
    let engine_handle = convert(Some(ps));
    if micro {
        return engine_handle.is_null().then_some(());
    }
    let query: unsafe extern "C" fn(*mut (), *mut (), u32) -> i32 =
        unsafe { core::mem::transmute(gre.entry_by_ordinal(13)?) };
    (engine_handle == expected
        && unsafe { query(engine_handle, core::ptr::null_mut(), dcpu32_gpi::pmgre::QUERY_CODE_PAGE) }
            == i32::from(code_page)).then_some(())
}

fn run(_: &Startup<'_>) -> i32 {
    // The guest entry point has exclusive access to these frame buffers.
    let pixels = unsafe { &mut *core::ptr::addr_of_mut!(PIXELS) };
    let frame = unsafe { &mut *core::ptr::addr_of_mut!(FRAME) };
    let mut tile_pixels = [0; 8];
    let mut tile_palette = [Rgb::BLACK; 2];
    let mut memory_pixels = [0; 6];
    let mut tile = None;
    let mut font_entries = Box::new_uninit_slice(18);
    let (clip, clip_scratch);
    let (mut path_clip, mut second_path_clip);
    let segments = unsafe { &mut *core::ptr::addr_of_mut!(SEGMENTS) };
    let Ok(mut gre) = gpi_files::NativeModule::open_pmgre(b"/native") else { return 1 };
    if check_gre_segment_memory(&mut gre).is_none() {
        write_all(2, b"native PMGRE segment allocation failed\n").unwrap();
        return 1;
    }
    if check_gre_segment_grant(&mut gre).is_none() {
        write_all(2, b"native PMGRE segment grant failed\n").unwrap();
        return 1;
    }
    if gpi_files::NativeModule::open(b"PMGPI", b"/native").is_ok() { return 1; }
    let Ok(gpi) = gpi_files::NativeModule::load(b"PMGPI", b"/native", Some(&gre)) else { return 1 };
    if check_public_fonts(&gpi, unsafe { &mut *core::ptr::addr_of_mut!(FONT_MODULE) }).is_none() {
        write_all(2, b"native public GPI fonts failed
").unwrap();
        return 1;
    }
    if check_device_names(&gpi).is_none() {
        write_all(2, b"native device name query failed\n").unwrap();
        return 1;
    }
    if check_device_modes(&gpi, &gre).is_none() {
        write_all(2, b"native device modes query failed\n").unwrap();
        return 1;
    }
    if check_dev_std_open(&gpi, &gre).is_none() {
        write_all(2, b"native DevStdOpen failed\n").unwrap();
        return 1;
    }
    use dcpu32_gpi::device::{DeviceOpen, NativeDc, NativeDevice, CAPS_WIDTH, GPIA_ASSOC, GPIF_LONG, GPIF_SHORT, GPIT_MICRO, OD_DIRECT, OD_MEMORY, PU_PELS};
    type OpenDc = for<'a> extern "C" fn(&mut NativeDevice<'a, '_>, i32, Option<&mut DeviceOpen<'a>>) -> *mut ();
    type CloseDc = extern "C" fn(&mut NativeDevice<'_, '_>, *const ()) -> i32;
    type CreatePs = extern "C" fn(&mut NativeDevice<'_, '_>, Option<&Point>, u32) -> *mut ();
    type DestroyPs = extern "C" fn(&mut NativeDevice<'_, '_>, *const (), Option<&mut SegmentStore<'_>>) -> i32;
    let (Some(create), Some(destroy)) = (gpi.entry_by_ordinal(7), gpi.entry_by_ordinal(10)) else { return 1; };
    if Some(create) != gpi.entry(b"GPICREATEPS") || Some(destroy) != gpi.entry(b"GPIDESTROYPS") {
        return 1;
    }
    let create: CreatePs = unsafe { core::mem::transmute(create) };
    let destroy: DestroyPs = unsafe { core::mem::transmute(destroy) };
    let (Some(open_dc), Some(close_dc), Some(caps)) = (gpi.entry_by_ordinal(1), gpi.entry_by_ordinal(2), gpi.entry_by_ordinal(6))
    else { return 1; };
    if Some(open_dc) != gpi.entry(b"DEVOPENDC") || Some(close_dc) != gpi.entry(b"DEVCLOSEDC") {
        return 1;
    }
    let open_dc: OpenDc = unsafe { core::mem::transmute(open_dc) };
    let close_dc: CloseDc = unsafe { core::mem::transmute(close_dc) };
    let caps: unsafe extern "C" fn(Option<&NativeDc<'_>>, i32, i32, *mut i32) -> i32 =
        unsafe { core::mem::transmute(caps) };
    let mut storage = presentation_storage();
    let mut memory_storage = presentation_storage();
    let display_dc = NativeDc::default();
    let memory_dc = NativeDc::default();
    let mut display_device = NativeDevice::unopened(&display_dc, &mut storage).unwrap();
    let mut display_request = DeviceOpen { pixels: Some(pixels), size: Point::default(), colors: &[] };
    if !open_dc(&mut display_device, -1, Some(&mut display_request)).is_null() || display_request.pixels.is_none() {
        return 1;
    }
    let display_hdc = open_dc(&mut display_device, OD_DIRECT, Some(&mut display_request));
    let mut raster_size = [0; 2];
    if display_hdc.is_null() || display_request.pixels.is_some()
        || unsafe { caps(display_hdc.cast::<NativeDc<'_>>().as_ref(), CAPS_WIDTH, 2, raster_size.as_mut_ptr()) } != 1
        || raster_size != [HGC_WIDTH as i32, HGC_HEIGHT as i32]
    {
        return 1;
    }
    let options = PU_PELS | GPIF_LONG | GPIA_ASSOC;
    if !create(&mut display_device, Some(&Point::new(-1, 0)), options).is_null() {
        return 1;
    }
    let Ok(mut memory_device) = NativeDevice::unopened(&memory_dc, &mut memory_storage) else { return 1; };
    let mut memory_request = DeviceOpen { pixels: Some(&mut memory_pixels), size: Point::new(3, 2),
        colors: &[Rgb::BLACK, Rgb::WHITE] };
    let memory_hdc = open_dc(&mut memory_device, OD_MEMORY, Some(&mut memory_request));
    if memory_hdc.is_null() || close_dc(&mut memory_device, display_hdc) != 0 {
        return 1;
    }
    if check_device_escape(&gpi, &display_dc, &memory_dc).is_none() {
        write_all(2, b"native device escape failed\n").unwrap();
        return 1;
    }
    if check_metafile_device_escape(&gpi).is_none() {
        write_all(2, b"native MET device escape failed\n").unwrap();
        return 1;
    }
    if check_printer_journal(&gpi).is_none() {
        write_all(2, b"native printer journal write failed\n").unwrap();
        return 1;
    }
    if check_direct_printer(&gpi).is_none() {
        write_all(2, b"native direct printer failed\n").unwrap();
        return 1;
    }
    if check_engine_entry2(&gre, &display_dc).is_none() {
        write_all(2, b"native GREENTRY2 failed\n").unwrap();
        return 1;
    }
    let memory_hps = create(&mut memory_device, Some(&Point::new(3, 2)), PU_PELS);
    if memory_device.presentation().and_then(|ps| check_engine_ps_handle(&gpi, &gre, ps)).is_none() {
        write_all(2, b"native engine presentation handle failed\n").unwrap();
        return 1;
    }
    if memory_hps.is_null()
        || check_associate_ps(&gpi, &mut memory_device, &mut display_device, memory_hps, display_hdc, segments).is_none()
    {
        write_all(2, b"native PS association failed\n").unwrap();
        return 1;
    }
    let memory_hps = create(&mut memory_device, Some(&Point::default()), PU_PELS | GPIA_ASSOC);
    let Some(memory) = memory_device.presentation() else { return 1; };
    if memory_hps.is_null() || check_short_ps(&gpi, memory, segments).is_none()
        || check_segment_offsets(&gpi, memory, segments).is_none()
        || check_segment_byte_edits(&gpi, memory, segments, 128, 129).is_none()
        || check_segment_control_orders(&gpi, memory, segments).is_none()
        || destroy(&mut memory_device, memory_hps, None) != 1
    {
        write_all(2, b"native short PS calls failed\n").unwrap();
        return 1;
    }
    let size = Point::default();
    let Some(create_compat) = gpi.entry_by_ordinal(8) else { return 1; };
    if Some(create_compat) != gpi.entry(b"GPICREATEPSCOMPAT") {
        return 1;
    }
    let create_compat: CreatePs = unsafe { core::mem::transmute(create_compat) };
    let compatible_hps = create_compat(&mut display_device, Some(&size), PU_PELS | GPIA_ASSOC);
    let Some(compatible) = display_device.presentation() else { return 1; };
    if compatible_hps.is_null() || check_compatible_ps(&gpi, compatible, segments).is_none()
        || check_compatible_segment_range(&gpi, compatible, segments).is_none()
        || check_segment_byte_edits(&gpi, compatible, segments, i32::MIN, -129).is_none()
        || check_segment_attributes(&gpi, compatible, segments, i32::MIN, -129).is_none()
        || destroy(&mut display_device, compatible_hps, None) != 1
    {
        write_all(2, b"native compatible PS calls failed\n").unwrap();
        return 1;
    }
    let micro = PU_PELS | GPIT_MICRO;
    if !create(&mut memory_device, Some(&size), micro).is_null()
        || !create(&mut memory_device, Some(&size), micro | GPIA_ASSOC | GPIF_SHORT).is_null()
        || !create(&mut memory_device, Some(&size), micro | GPIA_ASSOC | GPIF_LONG).is_null()
    {
        return 1;
    }
    let memory_hps = create(&mut memory_device, Some(&size), micro | GPIA_ASSOC);
    let Some(memory) = memory_device.presentation() else { return 1; };
    let mut request = dcpu32_gpi::pmgre::CreateBitmap {
        format: dcpu32_gpi::bitmap::BitmapInfo { width: 3, height: 2, bits: 1 },
        initial: Some((&[0x20, 0, 0, 0, 0, 0, 0, 0], &[Rgb::BLACK, Rgb::WHITE])),
        storage: Some((&mut tile_pixels, &mut tile_palette)),
        slot: &mut tile,
    };
    if memory_hps.is_null() || check_micro_ps(&gpi, memory, segments).is_none()
        || check_engine_ps_handle(&gpi, &gre, memory).is_none()
        || check_driver_info(&gre, memory, &display_dc, &memory_dc).is_none()
        || check_native_bitmaps(&gpi, memory, &mut request).is_none()
        || destroy(&mut memory_device, memory_hps, None) != 1
        || close_dc(&mut memory_device, memory_hdc) != 1 || close_dc(&mut memory_device, memory_hdc) != 0
    {
        write_all(2, b"native bitmap calls failed\n").unwrap();
        return 1;
    }
    let hps = create(&mut display_device, Some(&Point::default()), options);
    if hps.is_null() || !create(&mut display_device, Some(&Point::default()), options).is_null()
        || destroy(&mut display_device, core::ptr::null(), None) != 0
        || close_dc(&mut display_device, display_hdc) != 0
    {
        return 1;
    }
    let Some(mut ps) = display_device.presentation() else { return 1; };
    if check_inner_gre_entry(&gre, ps, &display_dc).is_none() {
        write_all(2, b"native InnerGreEntry failed\n").unwrap();
        return 1;
    }
    if check_direct_pick(&gpi, ps, segments).is_none() || check_world_blt_order(&gpi, ps, segments).is_none()
        || check_retained_bitmap(&gpi, ps, segments).is_none()
    {
        write_all(2, b"native direct correlation failed\n").unwrap();
        return 1;
    }
    if check_start_request(&gpi, ps, segments).is_none() {
        write_all(2, b"native GpiStartRequest failed\n").unwrap();
        return 1;
    }
    ps.save().unwrap();
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_BOUNDARY, 1).unwrap();
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_DISPLAY, 0).unwrap();
    ps.set_position(Point::new(-20, -8)).unwrap();
    ps.line(Point::new(-3, -13)).unwrap();
    if ps.query_boundary_data() != Ok(dcpu32_gpi::Rect::new(-20, -13, -3, -8)) {
        return 1;
    }
    ps.reset_boundary_data().unwrap();
    ps.set_position(Point::default()).unwrap();
    ps.poly_spline(&[Point::new(0, 30), Point::new(12, -30), Point::new(12, 0)]).unwrap();
    if ps.query_boundary_data() != Ok(dcpu32_gpi::Rect::new(0, -9, 12, 9)) {
        return 1;
    }
    ps.reset_boundary_data().unwrap();
    ps.set_position(Point::new(4, 8)).unwrap();
    ps.set_arc_params(dcpu32_gpi::arc::ArcParams { p: 3, q: 2, r: 4, s: 1 }).unwrap();
    ps.full_arc(BoxStyle::Fill, 1 << 16).unwrap();
    if ps.query_boundary_data() != Ok(dcpu32_gpi::Rect::new(-1, 5, 9, 11)) {
        return 1;
    }
    let Some(partial_arc) = gpi.entry(b"GPIPARTIALARC") else { return 1; };
    let partial_arc: for<'a> extern "C" fn(
        &mut Gpi<'_>, Option<&Point>, i32, i32, i32,
        Option<&mut SegmentStore<'a>>, Option<&mut PolylineStorage<'a>>,
    ) -> i32 = unsafe { core::mem::transmute(partial_arc) };
    ps.reset_boundary_data().unwrap();
    ps.set_position(Point::new(-2, 7)).unwrap();
    if partial_arc(ps, Some(&Point::new(4, 8)), 1 << 16, 0, 90 << 16, None, None) <= 0
        || ps.query_boundary_data() != Ok(dcpu32_gpi::Rect::new(-2, 7, 9, 11))
    {
        return 1;
    }
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_BOUNDARY, 0).unwrap();
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_DISPLAY, 1).unwrap();
    let probe = Point::new(2, 1);
    ps.set_foreground(-2).unwrap();
    ps.set_pel_at(probe).unwrap();
    if ps.pel_at(probe) != Ok(Rgb::WHITE) {
        return 1;
    }
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_ERASE, 1).unwrap();
    segments.draw_chain(ps).unwrap();
    if ps.pel_at(probe) != Ok(Rgb::BLACK) {
        return 1;
    }
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_ERASE, 0).unwrap();
    ps.restore(-1).unwrap();
    if check_native_modules(&mut ps, segments, &gpi, &gre, display_hdc).is_none() {
        write_all(2, b"native module call failed\n").unwrap();
        return 1;
    }
    write_all(1, b"native PMGPI and PMGRE exports executed\n").unwrap();
    type QueryPs = extern "C" fn(&mut Gpi<'_>, Option<&mut Point>) -> u32;
    type SetPs = extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, Option<&Point>, u32) -> i32;
    let (Some(query), Some(set)) = (gpi.entry_by_ordinal(9), gpi.entry_by_ordinal(263)) else { return 1 };
    if Some(query) != gpi.entry(b"GPIQUERYPS") || Some(set) != gpi.entry(b"GPISETPS") { return 1; }
    let query_ps: QueryPs = unsafe { core::mem::transmute(query) };
    let set_ps: SetPs = unsafe { core::mem::transmute(set) };
    let mut page_size = Point::default();
    let pixel_options = dcpu32_gpi::device::PU_PELS | dcpu32_gpi::device::GPIF_LONG;
    if query_ps(&mut ps, None) != 0 || query_ps(&mut ps, Some(&mut page_size)) != pixel_options
        || page_size != Point::new(720, 348)
    {
        return 1;
    }
    if check_color_queries(&gpi, &gre, &mut ps).is_none() {
        write_all(2, b"native color queries failed\n").unwrap();
        return 1;
    }
    let gre6 = dcpu32_gpi::pmgre::resolve_entry6(16).unwrap();
    gre6(&mut ps, 1, 30, 0, 0, 0x4219).unwrap();
    let mode = segments.draw_mode();
    segments.set_draw_mode(DrawMode::Draw).unwrap();
    if check_native_metafile_clip(&gpi, segments).is_none() {
        write_all(2, b"native MET clip calls failed\n").unwrap();
        return 1;
    }
    if check_native_metafile(&gpi, &mut ps, segments).is_none()
        || check_gdd(&gpi, &mut ps, segments).is_none()
        || check_metafile_colors(&gpi, &mut ps, segments).is_none()
        || check_metafile_fonts(&gpi).is_none()
        || check_metafile_graphics_data(&gpi).is_none()
        || check_segment_window(&gpi).is_none()
    {
        write_all(2, b"native metafile calls failed\n").unwrap();
        return 1;
    }
    segments.set_draw_mode(mode).unwrap();
    if paint_demo_region(&gpi, &mut ps).is_none() {
        write_all(2, b"native region calls failed\n").unwrap();
        return 1;
    }
    clip = clip_storage(&mut ps, &[dcpu32_gpi::Rect::new(211, 12, 218, 14)]);
    clip_scratch = clip_storage(&mut ps, &[]);
    if check_clip_region(&gpi, &mut ps, segments, &clip, &clip_scratch).is_none() {
        write_all(2, b"native clip region calls failed\n").unwrap();
        return 1;
    }
    if check_segment_exports(&gpi, &mut ps, segments).is_none() {
        write_all(2, b"native segment exports failed\n").unwrap();
        return 1;
    }
    if check_segment_attributes(&gpi, &mut ps, segments, 721, 722).is_none() {
        write_all(2, b"native segment attributes failed\n").unwrap();
        return 1;
    }
    if check_element_edits(&gpi, segments).is_none() {
        write_all(2, b"native element edits failed\n").unwrap();
        return 1;
    }
    if ps.tag() != -37 {
        return 1;
    }
    let path_entry = |ordinal, name: &[u8]| {
        let address = gpi.entry_by_ordinal(ordinal)?;
        (Some(address) == gpi.entry(name)).then_some(address)
    };
    type BeginPath = extern "C" fn(&mut Gpi<'_>, i32) -> i32;
    type PathBracket = extern "C" fn(&mut Gpi<'_>) -> i32;
    type PathOperation = extern "C" fn(&mut Gpi<'_>, i32, i32) -> i32;
    let (Some(begin), Some(end), Some(close), Some(modify), Some(fill), Some(stroke)) = (
        path_entry(245, b"GPIBEGINPATH"), path_entry(246, b"GPIENDPATH"),
        path_entry(247, b"GPICLOSEFIGURE"), path_entry(251, b"GPIMODIFYPATH"),
        path_entry(253, b"GPIFILLPATH"), path_entry(285, b"GPISTROKEPATH"),
    ) else { return 1 };
    let begin_path: BeginPath = unsafe { core::mem::transmute(begin) };
    let end_path: PathBracket = unsafe { core::mem::transmute(end) };
    let close_figure: PathBracket = unsafe { core::mem::transmute(close) };
    let modify_path: PathOperation = unsafe { core::mem::transmute(modify) };
    let fill_path: PathOperation = unsafe { core::mem::transmute(fill) };
    let stroke_path: PathOperation = unsafe { core::mem::transmute(stroke) };
    type SetClipPath = for<'a> extern "C" fn(
        &mut Gpi<'a>, i32, u32, Option<&'a mut dcpu32_gpi::path::ClipPath<'a>>,
    ) -> i32;
    let Some(address) = path_entry(244, b"GPISETCLIPPATH") else { return 1 };
    let set_clip_path: SetClipPath = unsafe { core::mem::transmute(address) };
    path_clip = dcpu32_gpi::path::ClipPath::default();
    if begin_path(&mut ps, 0) != 0 || close_figure(&mut ps) != 0 || begin_path(&mut ps, 1) != 1
        || begin_path(&mut ps, 1) != 0
    {
        return 1;
    }
    let start = Point::new(17, 32);
    ps.set_position(start).unwrap();
    ps.poly_line(&[Point::new(19, 32), Point::new(19, 34), Point::new(17, 34)]).unwrap();
    if close_figure(&mut ps) != 1 || ps.position() != start
        || end_path(&mut ps) != 1 || end_path(&mut ps) != 0
    {
        return 1;
    }
    if set_clip_path(&mut ps, 0, 4, None) != 0
        || set_clip_path(&mut ps, 1, 4, None) != 0
        || set_clip_path(&mut ps, 1, 4, Some(&mut path_clip)) != 1
        || begin_path(&mut ps, 1) != 1
    {
        return 1;
    }
    second_path_clip = dcpu32_gpi::path::ClipPath::default();
    ps.set_position(Point::new(16, 31)).unwrap();
    ps.draw_box(Point::new(20, 35), BoxStyle::Frame).unwrap();
    if end_path(&mut ps) != 1 || set_clip_path(&mut ps, 1, 6, Some(&mut second_path_clip)) != 1 {
        return 1;
    }
    use dcpu32_gpi::Rect;
    type SetRect = extern "C" fn(&mut Gpi<'_>, Option<&Rect>) -> i32;
    type QueryField = extern "C" fn(&mut Gpi<'_>, Option<&mut Rect>) -> i32;
    type QueryLimits = extern "C" fn(&mut Gpi<'_>, &SegmentStore<'_>, Option<&mut Rect>) -> i32;
    let (Some(set_field), Some(query_field), Some(set_limits), Some(query_limits)) = (
        gpi.entry_by_ordinal(89), gpi.entry_by_ordinal(90), gpi.entry_by_ordinal(91), gpi.entry_by_ordinal(92),
    ) else { return 1 };
    if Some(set_field) != gpi.entry(b"GPISETGRAPHICSFIELD")
        || Some(query_field) != gpi.entry(b"GPIQUERYGRAPHICSFIELD")
        || Some(set_limits) != gpi.entry(b"GPISETVIEWINGLIMITS")
        || Some(query_limits) != gpi.entry(b"GPIQUERYVIEWINGLIMITS")
    {
        return 1;
    }
    let set_field: SetRect = unsafe { core::mem::transmute(set_field) };
    let query_field: QueryField = unsafe { core::mem::transmute(query_field) };
    let set_limits: SetRect = unsafe { core::mem::transmute(set_limits) };
    let query_limits: QueryLimits = unsafe { core::mem::transmute(query_limits) };
    let mut queried = Rect::default();
    let limits = Rect::new(0, 0, 18, 33);
    let reversed = Rect::new(2, 0, 1, 3);
    if set_limits(&mut ps, Some(&limits)) != 1
        || set_limits(&mut ps, Some(&reversed)) != 0
        || query_limits(&mut ps, segments, Some(&mut queried)) != 1 || queried != limits
    {
        return 1;
    }
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_DISPLAY, 0).unwrap();
    ps.save().unwrap();
    let field = Rect::new(264, 14, 268, 16);
    if set_field(&mut ps, Some(&field)) != 1 || set_field(&mut ps, Some(&reversed)) != 0
        || query_field(&mut ps, Some(&mut queried)) != 1 || queried != field
    {
        return 1;
    }
    ps.set_logical_color(0, Rgb::WHITE).unwrap();
    dcpu32_gpi::pmgre::gre_entry3(&mut ps, 0, dcpu32_gpi::pmgre::ERASE).unwrap();
    ps.restore(-1).unwrap();
    let hidden = Point::new(17, 32);
    ps.save().unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_mix(dcpu32_gpi::MixMode::Overwrite);
    ps.set_position(Point::new(16, 32)).unwrap();
    ps.line(hidden).unwrap();
    ps.set_pel_at(hidden).unwrap();
    if ps.position() != hidden
        || ps.pel_at(hidden) != Ok(Rgb::BLACK)
        || ps.query_draw_control(dcpu32_gpi::DCTL_DISPLAY) != Ok(0)
    {
        return 1;
    }
    ps.restore(-1).unwrap();
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_DISPLAY, 1)
        .unwrap();
    ps.set_pel_at(Point::new(18, 32)).unwrap();
    let gre = dcpu32_gpi::pmgre::resolve_entry4(14).unwrap();
    let point = Point::new(17, 32);
    ps.set_pick_aperture_position(point).unwrap();
    ps.set_pick_aperture_size(2, Some(Point::new(5, 3)))
        .unwrap();
    let mut aperture = dcpu32_gpi::Rect::default();
    dcpu32_gpi::pmgre::gre_entry4_rect(&mut ps, &mut aperture, 0, 0x40ac).unwrap();
    if aperture != dcpu32_gpi::Rect::new(15, 31, 20, 34) {
        return 1;
    }
    gre6(&mut ps, 3, 4, 0, 0, 0x4219).unwrap();
    gre(&mut ps, point, 0, 0x4028).unwrap();
    gre(&mut ps, point, 0, 0x4028).unwrap();
    if gre(&mut ps, point, 0, 0x4027) != ps.query_color_index(0, 0) {
        return 1;
    }
    gre6(&mut ps, 3, 0, 1, 0, 0x4219).unwrap();
    if gre(&mut ps, point, 0, 0x4028) != Ok(1)
        || gre(&mut ps, point, 0, 0x4027) != ps.query_color_index(0, 0xffffff)
    {
        return 1;
    }
    ps.set_pel_at(Point::new(16, 32)).unwrap();
    if set_clip_path(&mut ps, 0, 0, None) != 1
        || ps.pel_at(Point::new(16, 32)) != Ok(Rgb::BLACK)
    {
        return 1;
    }
    if set_limits(&mut ps, None) != 1
        || query_limits(&mut ps, segments, Some(&mut queried)) != 1
        || queried != dcpu32_gpi::pmgre::UNBOUNDED_VIEWING_LIMITS
    {
        return 1;
    }
    if check_native_bundles(&gpi, &mut ps, segments).is_none() {
        write_all(2, b"native attribute bundles failed\n").unwrap();
        return 1;
    }
    if begin_path(&mut ps, 1) != 1 { return 1; }
    ps.set_position(Point::new(200, 12)).unwrap();
    ps.line(Point::new(204, 12)).unwrap();
    if end_path(&mut ps) != 1 || stroke_path(&mut ps, 1, 0) != 1 || stroke_path(&mut ps, 1, 0) != 0 {
        return 1;
    }
    ps.save().unwrap();
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_BOUNDARY, 1).unwrap();
    ps.set_line_width_geom(3).unwrap();
    ps.set_line_end(1).unwrap();
    if begin_path(&mut ps, 1) != 1 { return 1; }
    ps.set_position(Point::new(-8, -9)).unwrap();
    ps.line(Point::new(-3, -9)).unwrap();
    if end_path(&mut ps) != 1 || stroke_path(&mut ps, 1, 0) != 1
        || ps.query_boundary_data() != Ok(Rect::new(-8, -11, -3, -8))
    {
        return 1;
    }
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_BOUNDARY, 0).unwrap();
    ps.restore(-1).unwrap();
    type SetLineAttribute = extern "C" fn(&mut Gpi<'_>, i32, Option<&mut SegmentStore<'_>>) -> i32;
    type QueryLineAttribute = extern "C" fn(&Gpi<'_>, &SegmentStore<'_>) -> i32;
    let (Some(set_line_type), Some(query_line_type), Some(set_line_join), Some(query_line_join)) = (
        gpi.entry_by_ordinal(116), gpi.entry_by_ordinal(117),
        gpi.entry_by_ordinal(124), gpi.entry_by_ordinal(125),
    ) else { return 1 };
    if Some(set_line_type) != gpi.entry(b"GPISETLINETYPE")
        || Some(query_line_type) != gpi.entry(b"GPIQUERYLINETYPE")
        || Some(set_line_join) != gpi.entry(b"GPISETLINEJOIN")
        || Some(query_line_join) != gpi.entry(b"GPIQUERYLINEJOIN")
    {
        return 1;
    }
    let set_line_type: extern "C" fn(&mut Gpi<'_>, i32, Option<&mut SegmentStore<'_>>) -> i32 =
        unsafe { core::mem::transmute(set_line_type) };
    let query_line_type: QueryLineAttribute = unsafe { core::mem::transmute(query_line_type) };
    let set_line_join: SetLineAttribute = unsafe { core::mem::transmute(set_line_join) };
    let query_line_join: QueryLineAttribute = unsafe { core::mem::transmute(query_line_join) };
    let line_segment = 85;
    segments.open(line_segment).unwrap();
    segments.set_segment_attr(line_segment, SegmentAttr::Dynamic, false).unwrap();
    if set_line_type(&mut ps, 1, Some(segments)) != 1
        || segments.query_element_info().ok() != Some((0x18, &[][..], 2))
    {
        return 1;
    }
    segments.close().unwrap();
    segments.draw_segment(line_segment, ps).unwrap();
    segments.delete_segment(line_segment).unwrap();
    if query_line_type(&ps, segments) != 1 {
        return 1;
    }
    ps.set_position(Point::new(300, 30)).unwrap();
    ps.line(Point::new(309, 30)).unwrap();
    if set_line_type(&mut ps, i32::MAX, None) != 1 || query_line_type(&ps, segments) != 7
        || set_line_join(&mut ps, 3, None) != 1 || query_line_join(&ps, segments) != 3
        || set_line_join(&mut ps, 4, None) != 0 || query_line_join(&ps, segments) != 3
    {
        return 1;
    }
    ps.set_line_width_geom(5).unwrap();
    if begin_path(&mut ps, 1) != 1 { return 1; }
    ps.set_position(Point::new(246, 20)).unwrap();
    ps.poly_line(&[Point::new(250, 20), Point::new(250, 24)]).unwrap();
    if end_path(&mut ps) != 1 || modify_path(&mut ps, 1, dcpu32_gpi::path::MPATH_STROKE) != 1 {
        return 1;
    }
    ps.set_line_width_geom(1).unwrap();
    if fill_path(&mut ps, 1, 1) != 0 || fill_path(&mut ps, 1, 0) != 1 { return 1; }
    let position = ps.position();
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_BOUNDARY, 1).unwrap();
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_DISPLAY, 0).unwrap();
    let line_end = ps.line_end();
    ps.set_line_end(2).unwrap();
    ps.set_line_width_geom(9).unwrap();
    if begin_path(&mut ps, 1) != 1 { return 1; }
    ps.set_position(Point::new(10, 20)).unwrap();
    ps.line(Point::new(30, 20)).unwrap();
    if end_path(&mut ps) != 1 || modify_path(&mut ps, 1, dcpu32_gpi::path::MPATH_STROKE) != 1 {
        return 1;
    }
    ps.set_line_width_geom(3).unwrap();
    if stroke_path(&mut ps, 1, 0) != 1
        || ps.query_boundary_data() != Ok(Rect::new(3, 13, 35, 25))
    {
        return 1;
    }
    ps.set_line_width_geom(1).unwrap();
    ps.set_line_end(line_end).unwrap();
    ps.reset_boundary_data().unwrap();
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_DISPLAY, 1).unwrap();
    if begin_path(&mut ps, 1) != 1 { return 1; }
    ps.set_position(Point::new(-8, -9)).unwrap();
    ps.poly_line(&[Point::new(-3, -9), Point::new(-4, -2)]).unwrap();
    if end_path(&mut ps) != 1 || fill_path(&mut ps, 1, 0) != 1
        || ps.query_boundary_data() != Ok(Rect::new(-8, -9, -3, -2))
    {
        return 1;
    }
    ps.set_draw_control(segments, dcpu32_gpi::DCTL_BOUNDARY, 0).unwrap();
    ps.set_position(position).unwrap();
    if !check_native_raster(&gpi, &mut ps, segments, tile.as_ref().unwrap()) {
        write_all(2, b"native raster calls failed\n").unwrap();
        return 1;
    }
    segments.set_initial_segment_attr(SegmentAttr::Chained, false);
    segments.open(1).unwrap();
    segments.set_tag(&mut ps, 57).unwrap();
    segments.record(Element::Pel(Point::new(1, 1))).unwrap();
    if check_graphics_element(&gpi, &mut ps, segments).is_none() {
        write_all(2, b"native graphics element failed\n").unwrap();
        return 1;
    }
    if check_segment_data_write(&gpi, &mut ps, segments).is_none() {
        write_all(2, b"native segment data write failed\n").unwrap();
        return 1;
    }
    segments.close().unwrap();
    if check_segment_matrix_exports(&gpi, &mut ps, segments).is_none() {
        write_all(2, b"native segment matrix failed\n").unwrap();
        return 1;
    }
    if check_pick_setup(&gpi, &mut ps, segments).is_none() {
        write_all(2, b"native pick aperture and tag failed\n").unwrap();
        return 1;
    }
    segments
        .set_segment_attr(1, SegmentAttr::Chained, true)
        .unwrap();
    segments.open(2).unwrap();
    segments.record(Element::Move(Point::new(-2, 3))).unwrap();
    segments.close().unwrap();
    if check_segment_data_read(&gpi, &ps, segments).is_none() {
        write_all(2, b"native segment data read failed\n").unwrap();
        return 1;
    }
    let pick = Point::new(163, 13);
    let pixel = ps.pel_at(pick).unwrap();
    let mut hits = [[-1; 2]; 2];
    if segments.correlate_segment(1, 0, pick, 1, 2, &mut hits, &mut ps) != Ok(0)
        || segments.correlate_segment(1, 1, pick, 1, 2, &mut hits, &mut ps) != Ok(1)
        || segments.correlate_chain(1, pick, 0, 1, &mut [], &mut ps) != Ok(1)
        || segments.correlate_from(1, 99, 1, pick, 1, 2, &mut hits, &mut ps) != Ok(1)
        || hits != [[1, 57], [0, 0]]
        || ps.pel_at(pick) != Ok(pixel)
    {
        return 1;
    }
    if check_segment_replay(&gpi, &mut ps, segments, pick).is_none() {
        write_all(2, b"native segment replay failed\n").unwrap();
        return 1;
    }
    let module = unsafe { &mut *core::ptr::addr_of_mut!(FONT_MODULE) };
    let mut config = [0; 1024];
    let Ok(Some(used)) = dcpu32_programs::io::read_bounded_file(b"/CONFIG.SYS", &mut config) else {
        return 1;
    };
    let Some(libpath) = dcpu32_programs::gpi_path::os2_libpath(&config[..used]) else {
        return 1;
    };
    match gpi_files::load_exports_by_name(b"PMGPI", libpath, module) {
        Ok(exports) => {
            dcpu32_gpi::resolve_point(&exports, b"GPISETPEL").unwrap();
            let entry = exports.named_entry(b"GPIQUERYPEL").unwrap().unwrap();
            let (dependency, ordinal) = exports
                .far_import(u16::from(entry.segment), entry.offset + 0x20)
                .unwrap()
                .unwrap();
            if dependency != b"PMGRE" {
                return 1;
            }
            let exports = gpi_files::load_exports_by_name(b"PMGRE", libpath, module).unwrap();
            if exports.module != b"PMGRE" {
                return 1;
            }
            if exports.named_entry(b"GREENTRY4").unwrap().unwrap().ordinal != ordinal {
                return 1;
            }
            let ordinal3 = exports.named_entry(b"GREENTRY3").unwrap().unwrap().ordinal;
            let gre3 = dcpu32_gpi::pmgre::resolve_entry3(ordinal3).unwrap();
            if gre3(&mut ps, 0, dcpu32_gpi::pmgre::REALIZE_COLOR_TABLE) != Err(dcpu32_gpi::GpiError::UNSUPPORTED)
                || ps.unrealize_color_table() != Err(dcpu32_gpi::GpiError::UNSUPPORTED)
            {
                return 1;
            }
            write_all(1, b"PMGPI and PMGRE names resolved\n").unwrap();
        }
        Err(FileError::Posix(dcpu32_user::ENOENT)) => (),
        Err(_) => return 1,
    }
    if check_native_font_module(&gpi, &mut ps, segments, libpath, module, &mut font_entries).is_none() {
        write_all(2, b"native font module failed\n").unwrap();
        return 1;
    }
    type ResetPs = extern "C" fn(&mut Gpi<'_>, &mut SegmentStore<'_>, u32) -> i32;
    let Some(reset) = gpi.entry_by_ordinal(11) else { return 1 };
    if Some(reset) != gpi.entry(b"GPIRESETPS") { return 1; }
    let reset_ps: ResetPs = unsafe { core::mem::transmute(reset) };
    let marker = Point::new(7, 17);
    ps.set_position(marker).unwrap();
    if reset_ps(&mut ps, segments, 8) != 0 || ps.position() != marker
        || reset_ps(&mut ps, segments, dcpu32_gpi::device::GRES_ATTRS) != 1
        || ps.position() != Point::default() || segments.element_count(1).is_err()
        || query_ps(&mut ps, Some(&mut page_size)) != pixel_options
        || page_size != Point::new(720, 348)
    {
        return 1;
    }
    ps.set_position(marker).unwrap();
    let units = dcpu32_gpi::device::PU_LOMETRIC;
    if set_ps(&mut ps, segments, Some(&Point::new(-1, 0)), units) != 0
        || query_ps(&mut ps, Some(&mut page_size)) != pixel_options
        || page_size != Point::new(720, 348) || segments.element_count(1).is_err()
        || set_ps(&mut ps, segments, Some(&Point::default()), units) != 1
    {
        return 1;
    }
    use dcpu32_gpi::transform::Space;
    type Convert = unsafe extern "C" fn(&mut Gpi<'_>, i32, i32, i32, *mut Point) -> i32;
    let Some(address) = gpi.entry_by_ordinal(93) else { return 1 };
    if Some(address) != gpi.entry(b"GPICONVERT") { return 1; }
    let convert: Convert = unsafe { core::mem::transmute(address) };
    let page = Space::Page as i32;
    let device = Space::Device as i32;
    let mut points = [Point::new(1200, 700), Point::new(2400, 1400)];
    let expected = [Point::new(360, 174), Point::new(720, 348)];
    let original = [Point::new(360, 174), Point::new(i32::MAX, i32::MAX)];
    let mut overflow = original;
    if unsafe { convert(&mut ps, page, device, 2, points.as_mut_ptr()) } != 1
        || points != expected
        || unsafe { convert(&mut ps, device, page, 2, overflow.as_mut_ptr()) } != 0
        || overflow != original
        || unsafe { convert(&mut ps, -1, device, 2, points.as_mut_ptr()) } != 0
        || unsafe { convert(&mut ps, page, device, -1, points.as_mut_ptr()) } != 0
        || unsafe { convert(&mut ps, page, device, 1, core::ptr::null_mut()) } != 0
        || points != expected
    {
        return 1;
    }
    let Some(address) = gpi.entry_by_ordinal(169) else { return 1 };
    if Some(address) != gpi.entry(b"GPIQUERYDEFCHARBOX") { return 1; }
    let query_cell: extern "C" fn(&mut Gpi<'_>, Option<&mut Point>) -> i32 =
        unsafe { core::mem::transmute(address) };
    let mut cell = Point::default();
    if query_ps(&mut ps, Some(&mut page_size))
        != (units | dcpu32_gpi::device::GPIF_LONG)
        || page_size != Point::new(2400, 1400)
        || query_cell(&mut ps, None) != 0
        || query_cell(&mut ps, Some(&mut cell)) != 1
        || cell != Point::new(27, 53)
    {
        return 1;
    }
    use dcpu32_gpi::transform::MatrixMode;
    ps.set_model_transform(&[0], MatrixMode::Replace).unwrap();
    if query_cell(&mut ps, Some(&mut cell)) != 0 || cell != Point::new(27, 53) {
        return 1;
    }
    ps.set_model_transform(&[], MatrixMode::Replace).unwrap();
    if ps.position() != Point::default()
        || segments.element_count(1).is_ok()
        || ps.number_set_ids() != 0
    {
        return 1;
    }
    if check_native_transforms(&mut ps, segments, &gpi).is_none() {
        write_all(2, b"native model and viewport check failed\n").unwrap();
        return 1;
    }
    dcpu32_programs::hgc::publish_gpi_frame(&ps, frame).unwrap();
    let sample = (347 - 12) * 720 + 16;
    let pel = ps.pixels()[sample];
    if check_metafile_reset(&gpi, &mut ps, segments).is_none() {
        write_all(2, b"native metafile reset failed\n").unwrap();
        return 1;
    }
    if check_metafile_retention(&gpi, &mut ps, segments).is_none() {
        write_all(2, b"native metafile retention failed\n").unwrap();
        return 1;
    }
    if segments.open(117).is_err() || destroy(&mut display_device, hps, Some(segments)) != 1
        || segments.element_count(117).is_ok() || destroy(&mut display_device, hps, None) != 0
    {
        return 1;
    }
    let reopened = create(&mut display_device, Some(&Point::default()), options);
    let Some(ps) = display_device.presentation() else { return 1; };
    if reopened.is_null() || ps.pixels()[sample] != pel || ps.position() != Point::default()
        || destroy(&mut display_device, reopened, None) != 1
        || close_dc(&mut display_device, display_hdc) != 1
        || unsafe { caps(Some(&display_dc), CAPS_WIDTH, 2, raster_size.as_mut_ptr()) } != 0
        || raster_size != [HGC_WIDTH as i32, HGC_HEIGHT as i32]
        || !create(&mut display_device, Some(&Point::default()), options).is_null()
    {
        return 1;
    }
    write_all(1, b"native GPI frame published\n").unwrap();
    0
}
