use super::DCPU32_PMWIN_QUEUE;
use dcpu32_gpi::{Gpi, Point, Rect, pmgre::{self, RegionOperation}, region::RegionHandle};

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
