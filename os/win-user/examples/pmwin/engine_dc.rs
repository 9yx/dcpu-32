use super::DCPU32_PMWIN_QUEUE;
use dcpu32_gpi::{bitmap::Bitmap, device::{DeviceOpen, NativeDc, NativeDevice}, region::RegionHandle, Gpi};
use dcpu32_win_user::pmwin::EngineString;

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
