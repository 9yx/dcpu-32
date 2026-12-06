use super::DCPU32_PMWIN_QUEUE;
use dcpu32_gpi::{bitmap::Bitmap, device::{DeviceOpen, NativeDc, NativeDevice}, region::RegionHandle, Gpi, Point, Rect};
use dcpu32_win_user::pmwin::EngineString;

#[link_section = ".text.os2.517"]
#[no_mangle]
pub extern "C" fn ENGSETDCORG(ps: &mut Gpi<'_>, origin: &Point) -> i32 {
    unsafe { (DCPU32_PMWIN_QUEUE.engine_set_origin)(ps, origin) }
}

#[link_section = ".text.os2.525"]
#[no_mangle]
pub extern "C" fn ENGGETDCORG(ps: &Gpi<'_>, origin: &mut Point) {
    unsafe { (DCPU32_PMWIN_QUEUE.engine_query_origin)(ps, origin) }
}

#[link_section = ".text.os2.526"]
#[no_mangle]
pub extern "C" fn ENGGETVISRGN(ps: &mut Gpi<'_>, out: &mut Option<RegionHandle>) -> i32 {
    unsafe { (DCPU32_PMWIN_QUEUE.engine_visible_region)(ps, out) }
}

/// This engine call preserves the display service's visibility region.
#[link_section = ".text.os2.530"]
#[no_mangle]
pub extern "C" fn ENGSETVISRGN(_ps: &Gpi<'_>, _region: Option<&RegionHandle>) {}

/// The original engine entry preserves the device context state.
#[link_section = ".text.os2.538"]
#[no_mangle]
pub extern "C" fn ENGSETDCSTATE(_ps: &Gpi<'_>) {}

#[link_section = ".text.os2.549"]
#[no_mangle]
pub extern "C" fn ENGCREATEDC<'a>(
    dc: &mut NativeDevice<'a, '_>, driver: &EngineString<'_>, reference: Option<&NativeDc<'_>>, storage: &mut DeviceOpen<'a>,
) -> *const () {
    unsafe { (DCPU32_PMWIN_QUEUE.engine_create_dc)(dc, driver, reference, storage) }
}

#[link_section = ".text.os2.550"]
#[no_mangle]
pub extern "C" fn ENGDELETEDC<'a>(
    dc: &mut NativeDevice<'a, '_>, handle: *const (), released: &mut Option<Bitmap<'a>>,
) -> i32 {
    unsafe { (DCPU32_PMWIN_QUEUE.engine_delete_dc)(dc, handle, released) }
}

#[link_section = ".text.os2.541"]
#[no_mangle]
pub extern "C" fn ENGSETFILLCOLOR(ps: &mut Gpi<'_>, color: i32) -> i32 {
    unsafe { (DCPU32_PMWIN_QUEUE.engine_fill_color)(ps, color) }
}

#[link_section = ".text.os2.542"]
#[no_mangle]
pub extern "C" fn ENGSETFILLPATTERN<'a>(ps: &mut Gpi<'a>, bitmap: Option<&'a Bitmap<'a>>) -> i32 {
    unsafe { (DCPU32_PMWIN_QUEUE.engine_fill_pattern)(ps, bitmap) }
}

#[link_section = ".text.os2.543"]
#[no_mangle]
pub extern "C" fn ENGSETPOINTER(bitmap: Option<&Bitmap<'_>>, hotspot: Option<&Point>) -> i32 {
    unsafe { (DCPU32_PMWIN_QUEUE.engine_set_pointer)(bitmap, hotspot) }
}

#[link_section = ".text.os2.548"]
#[no_mangle]
pub extern "C" fn ENGGETDCBOUNDS(ps: &mut Gpi<'_>, out: &mut Rect) -> i32 {
    unsafe { (DCPU32_PMWIN_QUEUE.engine_take_bounds)(ps, out) }
}

#[link_section = ".text.os2.551"]
#[no_mangle]
pub extern "C" fn ENGSETPROCESSCONTROL(ps: &mut Gpi<'_>, mask: u32, flags: u32) -> i32 {
    unsafe { (DCPU32_PMWIN_QUEUE.engine_process_control)(ps, mask, flags) }
}
