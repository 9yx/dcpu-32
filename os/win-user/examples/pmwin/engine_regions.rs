use super::DCPU32_PMWIN_QUEUE;
use dcpu32_gpi::{
    pmgre::{self, ClipRegionEdit, RegionOperation},
    region::{ClipEdit, RegionHandle, RegionKind},
    Gpi, Point, Rect,
};

#[link_section = ".text.os2.515"]
#[no_mangle]
pub extern "C" fn ENGGETRGNBOX(ps: &mut Gpi<'_>, region: &RegionHandle, bounds: &mut Rect) -> i32 {
    unsafe { (DCPU32_PMWIN_QUEUE.engine_region)(ps, &mut RegionOperation::Bounds(region, bounds), pmgre::QUERY_REGION_BOX) }
}

#[link_section = ".text.os2.516"]
#[no_mangle]
pub extern "C" fn ENGSETRECTRGN(ps: &mut Gpi<'_>, region: &RegionHandle, rect: &Rect) -> i32 {
    let rects = core::slice::from_ref(rect);
    unsafe { (DCPU32_PMWIN_QUEUE.engine_region)(ps, &mut RegionOperation::Set(region, rects), pmgre::SET_REGION) }
}

#[link_section = ".text.os2.520"]
#[no_mangle]
pub extern "C" fn ENGOFFSETRGN(ps: &mut Gpi<'_>, region: &RegionHandle, delta: &Point) -> i32 {
    unsafe { (DCPU32_PMWIN_QUEUE.engine_region)(ps, &mut RegionOperation::Offset(region, delta), pmgre::OFFSET_REGION) }
}

#[link_section = ".text.os2.523"]
#[no_mangle]
pub extern "C" fn ENGCREATERECTRGN(ps: &mut Gpi<'_>, rect: &Rect, out: &mut Option<RegionHandle>) -> i32 {
    let rects = core::slice::from_ref(rect);
    unsafe { (DCPU32_PMWIN_QUEUE.engine_region)(ps, &mut RegionOperation::Create(rects, out), pmgre::CREATE_REGION) }
}

#[link_section = ".text.os2.524"]
#[no_mangle]
pub extern "C" fn ENGRECTINREGION(ps: &mut Gpi<'_>, region: &RegionHandle, rect: &Rect) -> i32 {
    unsafe { (DCPU32_PMWIN_QUEUE.engine_region)(ps, &mut RegionOperation::Rectangle(region, rect), pmgre::RECT_IN_REGION) }
}

#[link_section = ".text.os2.527"]
#[no_mangle]
pub extern "C" fn ENGCOMBINERGN(
    ps: &mut Gpi<'_>, dest: &RegionHandle, first: Option<&RegionHandle>, second: Option<&RegionHandle>, mode: i32,
) -> i32 {
    unsafe { (DCPU32_PMWIN_QUEUE.engine_region)(ps, &mut RegionOperation::Combine(dest, first, second, mode), pmgre::COMBINE_REGION) }
}

#[link_section = ".text.os2.531"]
#[no_mangle]
pub extern "C" fn ENGDESTROYRGN(ps: &mut Gpi<'_>, region: &RegionHandle) -> i32 {
    unsafe { (DCPU32_PMWIN_QUEUE.engine_region)(ps, &mut RegionOperation::Destroy(region), pmgre::DESTROY_REGION) }
}

#[link_section = ".text.os2.518"]
#[no_mangle]
pub extern "C" fn ENGGETCLIPBOX(ps: &mut Gpi<'_>, out: &mut Rect) -> i32 {
    let mut bounds = Rect::default();
    let kind = unsafe {
        (DCPU32_PMWIN_QUEUE.engine_region)(ps, &mut RegionOperation::DeviceClipBox(&mut bounds), pmgre::QUERY_CLIP_BOX)
    };
    if kind == RegionKind::Empty as i32 {
        *out = Rect::default();
    } else if kind != 0 {
        *out = Rect::new(bounds.left, bounds.bottom, bounds.right - 1, bounds.top - 1);
    }
    kind
}

fn exclusive(rect: Rect) -> Option<Rect> {
    Some(Rect::new(rect.left, rect.bottom, rect.right.checked_add(1)?, rect.top.checked_add(1)?))
}

#[link_section = ".text.os2.521"]
#[no_mangle]
pub extern "C" fn ENGINTERSECTCLIPRECT<'a>(ps: &mut Gpi<'a>, rect: &Rect, storage: Option<&'a RegionHandle>) -> i32 {
    let Some(rect) = exclusive(*rect) else { return 0; };
    unsafe { (DCPU32_PMWIN_QUEUE.engine_clip_edit)(ps, &ClipRegionEdit { edit: ClipEdit::Intersect(rect), storage }) }
}

#[link_section = ".text.os2.522"]
#[no_mangle]
pub extern "C" fn ENGEXCLUDECLIPRECT<'a>(ps: &mut Gpi<'a>, rect: &Rect, storage: Option<&'a RegionHandle>) -> i32 {
    let Some(rect) = exclusive(*rect) else { return 0; };
    unsafe { (DCPU32_PMWIN_QUEUE.engine_clip_edit)(ps, &ClipRegionEdit { edit: ClipEdit::Exclude(rect), storage }) }
}

#[link_section = ".text.os2.528"]
#[no_mangle]
pub extern "C" fn ENGGETCLIPRGN<'a>(ps: &Gpi<'a>) -> Option<&'a RegionHandle> {
    unsafe { (DCPU32_PMWIN_QUEUE.engine_clip_query)(ps) }
}

#[link_section = ".text.os2.529"]
#[no_mangle]
pub extern "C" fn ENGSETCLIPRGN<'a>(ps: &mut Gpi<'a>, next: Option<&'a RegionHandle>) -> i32 {
    unsafe { (DCPU32_PMWIN_QUEUE.engine_clip_select)(ps, next) }
}
