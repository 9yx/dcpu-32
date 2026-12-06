use super::DCPU32_PMWIN_QUEUE;
use dcpu32_gpi::{bitmap::{Bitmap, BitmapInfo}, pmgre::{self, BitmapScans, CreateBitmap}, Gpi};

#[link_section = ".text.os2.532"]
#[no_mangle]
pub extern "C" fn ENGCREATEBITMAP(ps: &Gpi<'_>, flags: u32, request: &mut CreateBitmap<'_, '_>) -> i32 {
    unsafe { (DCPU32_PMWIN_QUEUE.engine_bitmap_create)(ps, flags, request) }
}

#[link_section = ".text.os2.533"]
#[no_mangle]
pub extern "C" fn ENGDELETEBITMAP(slot: &mut Option<Bitmap<'_>>) -> i32 {
    unsafe { (DCPU32_PMWIN_QUEUE.engine_bitmap_delete)(slot) }
}

#[link_section = ".text.os2.534"]
#[no_mangle]
pub extern "C" fn ENGSETBITMAP<'a>(ps: &mut Gpi<'a>, slot: &mut Option<Bitmap<'a>>) -> i32 {
    unsafe { (DCPU32_PMWIN_QUEUE.engine_bitmap_select)(ps, slot) }
}

#[link_section = ".text.os2.535"]
#[no_mangle]
pub extern "C" fn ENGSETBITMAPBITS(
    ps: &mut Gpi<'_>, bitmap: Option<&mut Bitmap<'_>>, rows: u16, scans: &mut BitmapScans<'_>,
) -> i32 {
    unsafe { (DCPU32_PMWIN_QUEUE.engine_bitmap_scans)(ps, bitmap, rows, scans, pmgre::SET_BITMAP_BITS) }
}

#[link_section = ".text.os2.536"]
#[no_mangle]
pub extern "C" fn ENGGETBITMAPBITS(
    ps: &mut Gpi<'_>, bitmap: Option<&mut Bitmap<'_>>, rows: u16, scans: &mut BitmapScans<'_>,
) -> i32 {
    unsafe { (DCPU32_PMWIN_QUEUE.engine_bitmap_scans)(ps, bitmap, rows, scans, pmgre::QUERY_BITMAP_BITS) }
}

#[link_section = ".text.os2.537"]
#[no_mangle]
pub extern "C" fn ENGGETBITMAPPARAMS(bitmap: Option<&Bitmap<'_>>, out: &mut BitmapInfo) -> i32 {
    unsafe { (DCPU32_PMWIN_QUEUE.engine_bitmap_parameters)(bitmap, out) }
}
