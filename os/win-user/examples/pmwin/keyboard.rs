use super::DCPU32_PMWIN_QUEUE;
use dcpu32_win_user::pmwin::{KeyboardLayout, KeyboardScanTable};

#[link_section = ".text.os2.202"]
#[no_mangle]
pub extern "C" fn WINLOADVKEYGLYPHXLATETBL(
    fd: i32, keyboard: u16, country: u16, selector: u16, out: &mut Option<KeyboardScanTable>,
) -> i32 {
    unsafe { (DCPU32_PMWIN_QUEUE.load_scan_table)(fd, keyboard, country, selector, out) }
}

#[link_section = ".text.os2.204"]
#[no_mangle]
pub extern "C" fn WINSETVKEYGLYPHXLATETBL<'a>(
    layout: &mut KeyboardLayout<'a>, selector: u16, table: Option<&'a KeyboardScanTable>,
    previous: &mut Option<&'a KeyboardScanTable>,
) -> i32 {
    unsafe { (DCPU32_PMWIN_QUEUE.set_scan_table)(layout, selector, table, previous) }
}

#[link_section = ".text.os2.206"]
#[no_mangle]
pub extern "C" fn WINQUERYVKEYGLYPHXLATETBL<'a>(
    layout: &KeyboardLayout<'a>, selector: u16, table: &mut Option<&'a KeyboardScanTable>,
) -> i32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_scan_table)(layout, selector, table) }
}

#[link_section = ".text.os2.209"]
#[no_mangle]
pub extern "C" fn WINVKEYTOSCANID(layout: &KeyboardLayout<'_>, virtual_key: u16) -> u16 {
    unsafe { (DCPU32_PMWIN_QUEUE.scan_id_from_virtual_key)(layout, virtual_key) }
}
