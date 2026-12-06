use dcpu32_gpi::{bitmap::{Bitmap, BitmapInfo}, pointer::DESKTOP_POINTER_SIDE, Gpi, Point};
use dcpu32_user::ninep::pm_queue::{self, pointer::{PointerShape, POINTER_SHAPE_BYTES, SHARED_POINTER, SYSTEM_POINTER}};
use dcpu32_user::{fstat, pread, stat::{S_IFMT, S_IFREG}, EINTR};
use dcpu32_win_user::pmwin::{system_pointer_size, PointerImage, PointerResource, DESKTOP_WINDOW, HWND_DESKTOP};

use super::{alloc::vec::Vec, desktop_record, desktop_result, query_sys_value, session_window, WINDOWS};

fn dimensions(desktop: u32, pointer_size: bool) -> Point {
    let index = if pointer_size { 40 } else { 38 };
    Point::new(query_sys_value(desktop, index), query_sys_value(desktop, index + 1))
}

pub(in crate::pmwin_abi) extern "C" fn create(
    desktop: u32, bitmap: Option<&Bitmap<'_>>, pointer: u32, x_hotspot: i16, y_hotspot: i16,
) -> u32 {
    let Some(bitmap) = bitmap else { return 0; };
    if !matches!(desktop, DESKTOP_WINDOW | HWND_DESKTOP) { return 0; }
    let size = dimensions(desktop, pointer != 0);
    let hotspot = Point::new(i32::from(x_hotspot), i32::from(y_hotspot));
    PointerImage::from_bitmap(bitmap, size, hotspot, pointer != 0).map_or(0, insert)
}

pub(in crate::pmwin_abi) extern "C" fn load(desktop: u32, module_fd: i32, id: u16) -> u32 {
    if !matches!(desktop, DESKTOP_WINDOW | HWND_DESKTOP) { return 0; }
    let Ok(stat) = fstat(module_fd) else { return 0; };
    let Ok(length) = usize::try_from(stat.st_size) else { return 0; };
    if stat.st_mode & S_IFMT != S_IFREG || length < 64 || length > isize::MAX as usize { return 0; }
    let mut file = Vec::new();
    if file.try_reserve_exact(length).is_err() { return 0; }
    file.resize(length, 0);
    let mut offset = 0;
    while offset < length {
        match pread(module_fd, &mut file[offset..], offset as i64) {
            Ok(0) => return 0,
            Ok(count) => offset += count,
            Err(EINTR) => continue,
            Err(_) => return 0,
        }
    }
    let Some(resource) = PointerResource::from_module(&file, id) else { return 0; };
    let size = dimensions(desktop, resource.pointer_size);
    resource.image(size).map_or(0, insert)
}

fn insert(image: PointerImage) -> u32 {
    WINDOWS.with_table(|table| {
        let handle = table.last_pointer.checked_add(1).filter(|&id| id < SHARED_POINTER)?;
        table.pointers.try_reserve(1).ok()?;
        table.pointers.push((handle, image));
        table.last_pointer = handle;
        Some(handle)
    }).flatten().unwrap_or_default()
}

pub(in crate::pmwin_abi) extern "C" fn query_system(desktop: u32, id: i16, copy: u32) -> u32 {
    if !matches!(desktop, DESKTOP_WINDOW | HWND_DESKTOP) { return 0; }
    let Some(pointer_size) = system_pointer_size(id) else { return 0; };
    if copy == 0 { return SYSTEM_POINTER | id as u32; }
    let size = dimensions(desktop, pointer_size);
    PointerImage::from_system(id, size).map_or(0, insert)
}

pub(in crate::pmwin_abi) extern "C" fn query_info(handle: u32, output: Option<&mut PointerImage>) -> u32 {
    let (Some(output), Some(image)) = (output, query(handle)) else { return 0; };
    *output = image;
    1
}

pub(in crate::pmwin_abi) extern "C" fn destroy(handle: u32) -> u32 {
    if handle >= SHARED_POINTER { return 0; }
    WINDOWS.with_table(|table| {
        let Some(index) = table.pointers.iter().position(|&(id, _)| id == handle) else { return 0; };
        table.pointers.swap_remove(index);
        1
    }).unwrap_or_default()
}

pub(super) fn query(handle: u32) -> Option<PointerImage> {
    if handle == 0 { return None; }
    if handle & SYSTEM_POINTER != 0 {
        let id = i16::try_from(handle & !SYSTEM_POINTER).ok()?;
        let size = dimensions(HWND_DESKTOP, system_pointer_size(id)?);
        return PointerImage::from_system(id, size);
    }
    if handle < SHARED_POINTER { return local_image(handle); }
    let request = pm_queue::window_relation(pm_queue::QUERY_POINTER_SHAPE, HWND_DESKTOP, handle);
    let response = desktop_record::<{pm_queue::SEND_RESULT_BYTES + POINTER_SHAPE_BYTES}>(&request)?;
    let shape = PointerShape::decode(response[pm_queue::SEND_RESULT_BYTES..].try_into().ok()?)?;
    let side = DESKTOP_POINTER_SIDE as u16;
    let bitmap = Bitmap::new(BitmapInfo { width: side, height: side * 2, bits: 1 }, &[], &shape.masks).ok()?;
    let [x, y] = shape.hotspot.map(i32::from);
    PointerImage::from_bitmap(&bitmap, Point::new(i32::from(side), i32::from(side)), Point::new(x, y), shape.mouse)
}

fn local_image(handle: u32) -> Option<PointerImage> {
    if handle == 0 || handle >= SHARED_POINTER { return None; }
    WINDOWS.with_table(|table| {
        table.pointers.iter().find(|&(id, _)| *id == handle).map(|&(_, image)| image)
    }).flatten()
}

pub(in crate::pmwin_abi) extern "C" fn set_desktop(desktop: u32, handle: u32) -> u32 {
    let desktop = session_window(desktop);
    if desktop != HWND_DESKTOP { return 0; }
    if let Some(image) = local_image(handle) {
        let Some(bitmap) = image.bitmap() else { return 0; };
        let info = bitmap.parameters();
        if usize::from(info.width) != DESKTOP_POINTER_SIDE || usize::from(info.height) != DESKTOP_POINTER_SIDE * 2 {
            return 0;
        }
        let Some((masks, _)) = bitmap.monochrome_rows() else { return 0; };
        let Ok(masks) = masks.try_into() else { return 0; };
        let shape = PointerShape {
            hotspot: [image.hotspot.x as i16, image.hotspot.y as i16], mouse: image.pointer_size, masks,
        };
        return desktop_result(&shape.set_request(desktop, handle)).unwrap_or_default();
    }
    let request = pm_queue::window_relation(pm_queue::SET_POINTER, desktop, handle);
    desktop_result(&request).unwrap_or_default()
}

pub(in crate::pmwin_abi) extern "C" fn query_desktop(desktop: u32) -> u32 {
    let request = pm_queue::window_relation(pm_queue::QUERY_POINTER, session_window(desktop), 0);
    desktop_result(&request).unwrap_or_default()
}

pub(in crate::pmwin_abi) extern "C" fn draw(
    ps: Option<&mut Gpi<'_>>, x: i16, y: i16, handle: u32, flags: u32,
) -> u32 {
    let (Some(ps), Some(image)) = (ps, query(handle)) else { return 0; };
    u32::from(image.draw(ps, Point::new(i32::from(x), i32::from(y)), flags))
}
