use dcpu32_gpi::{bitmap::Bitmap, Gpi, Point};
use dcpu32_win_user::pmwin::{PointerImage, DESKTOP_WINDOW, HWND_DESKTOP};

use super::{query_sys_value, WINDOWS};

pub(in crate::pmwin_abi) extern "C" fn create(
    desktop: u32, bitmap: Option<&Bitmap<'_>>, pointer: u32, x_hotspot: i16, y_hotspot: i16,
) -> u32 {
    let Some(bitmap) = bitmap else { return 0; };
    if !matches!(desktop, DESKTOP_WINDOW | HWND_DESKTOP) { return 0; }
    let index = if pointer == 0 { 38 } else { 40 };
    let size = Point::new(query_sys_value(desktop, index), query_sys_value(desktop, index + 1));
    let hotspot = Point::new(i32::from(x_hotspot), i32::from(y_hotspot));
    let Some(image) = PointerImage::from_bitmap(bitmap, size, hotspot, pointer != 0) else { return 0; };
    WINDOWS.with_table(|table| {
        let handle = table.last_pointer.checked_add(1)?;
        table.pointers.try_reserve(1).ok()?;
        table.pointers.push((handle, image));
        table.last_pointer = handle;
        Some(handle)
    }).flatten().unwrap_or_default()
}

pub(in crate::pmwin_abi) extern "C" fn destroy(handle: u32) -> u32 {
    WINDOWS.with_table(|table| {
        let Some(index) = table.pointers.iter().position(|&(id, _)| id == handle) else { return 0; };
        table.pointers.swap_remove(index);
        1
    }).unwrap_or_default()
}

pub(super) fn query(handle: u32) -> Option<PointerImage> {
    if handle == 0 { return None; }
    WINDOWS.with_table(|table| {
        table.pointers.iter().find(|&(id, _)| *id == handle).map(|&(_, image)| image)
    }).flatten()
}

pub(in crate::pmwin_abi) extern "C" fn draw(
    ps: Option<&mut Gpi<'_>>, x: i16, y: i16, handle: u32, flags: u32,
) -> u32 {
    let (Some(ps), Some(image)) = (ps, query(handle)) else { return 0; };
    u32::from(image.draw(ps, Point::new(i32::from(x), i32::from(y)), flags))
}
