use core::{ffi::CStr, ptr, slice};

use dcpu32_gpi::{bitmap::{Bitmap, BitmapInfo, BitmapResource}, Rgb};
use dcpu32_win_user::pmwin::{
    ClassInfo, CreateWindow, MenuItemInfo, MenuTemplate, Thread, HWND_OBJECT, HWND_TOP,
    MM_DELETEITEM, MM_ENDMENUMODE, MM_INSERTITEM, MM_ITEMIDFROMPOSITION, MM_ITEMPOSITIONFROMID, MM_QUERYITEM,
    MM_QUERYITEMATTR, MM_QUERYITEMCOUNT, MM_QUERYITEMTEXT, MM_QUERYITEMTEXTLENGTH, MM_REMOVEITEM,
    MM_QUERYSELITEMID, MM_SELECTITEM, MM_SETITEM, MM_SETITEMATTR, MM_SETITEMHANDLE, MM_SETITEMTEXT,
    MM_STARTMENUMODE, MIS_BITMAP, OBJECT_WINDOW, QW_OWNER, QW_PARENT, FID_SYSMENU, WM_CHAR, WM_DESTROY,
    WM_DRAWITEM, WM_MEASUREITEM, WM_PAINT, WM_SETFOCUS,
};

use super::{
    alloc::vec::Vec,
    create_named_window, def_window_proc, destroy_window, invalidate_rect, query_window,
    queue_descriptor, read_resource_module, set_owner, show_window, window_from_id, ProcessWindows, WINDOWS,
};

pub(super) const CLASS_NAME: &[u8] = b"#4";
pub(super) const CLASS: ClassInfo = ClassInfo { style: 0x0200_0014, proc: Some(procedure), window_data: 22 };
const MIS_TEXT: u16 = 1;
const MIS_SUBMENU: u16 = 0x0010;
const MENU_ATTRIBUTES: u16 = 0xf000;
const MID_ERROR: usize = u16::MAX as usize;

pub(super) mod paint;
pub(super) mod tracking;
mod owner_draw;

pub(super) struct Item {
    info: MenuItemInfo,
    text: Vec<u8>,
    bitmap: Option<MenuBitmap>,
    owner_size: Option<dcpu32_win_user::Point>,
    painted_attributes: Option<u16>,
}

struct MenuBitmap {
    info: BitmapInfo,
    colors: Vec<Rgb>,
    pixels: Vec<u8>,
}

impl MenuBitmap {
    fn copy(resource: BitmapResource<'_>) -> Option<Self> {
        Self::copy_raster(resource.info, resource.pixels,
            resource.colors.iter().map(|&[blue, green, red]| Rgb::new(red, green, blue)))
    }

    fn copy_raster(info: BitmapInfo, raster: &[u8], palette: impl ExactSizeIterator<Item = Rgb>) -> Option<Self> {
        let mut colors = Vec::new();
        let mut pixels = Vec::new();
        colors.try_reserve_exact(palette.len()).ok()?;
        pixels.try_reserve_exact(raster.len()).ok()?;
        colors.extend(palette);
        pixels.extend_from_slice(raster);
        Some(Self { info, colors, pixels })
    }

    fn from_local_handle(style: u16, handle: u32) -> Option<Option<Self>> {
        if style & MIS_BITMAP == 0 || handle == 0 { return Some(None); }
        let pointer = handle as usize as *const Bitmap<'_>;
        if !pointer.is_aligned() { return None; }
        // The native synchronous caller supplies a live Bitmap until the copy returns.
        let bitmap = unsafe { &*pointer };
        let (raster, palette) = bitmap.raster();
        Self::copy_raster(bitmap.parameters(), raster, palette.iter().copied()).map(Some)
    }

    fn view(&self) -> Option<Bitmap<'_>> {
        Bitmap::new(self.info, &self.colors, &self.pixels).ok()
    }
}

impl Item {
    pub(super) fn submenu(&self) -> u32 {
        self.info.submenu
    }

    pub(super) fn forget_submenu(&mut self, hwnd: u32) {
        if self.info.submenu == hwnd {
            self.info.submenu = 0;
        }
    }
}

pub(in crate::pmwin_abi) fn local_pointer_message(message: u32) -> bool {
    matches!(message, MM_INSERTITEM | MM_QUERYITEM | MM_SETITEM | MM_QUERYITEMTEXT | MM_SETITEMHANDLE | MM_SETITEMTEXT
        | WM_MEASUREITEM | WM_DRAWITEM)
}

pub(in crate::pmwin_abi) unsafe extern "C" fn create(
    thread: &mut Thread<'_>, parent: u32, template: *const u8, size: usize,
) -> u32 {
    if template.is_null() || size > isize::MAX as usize {
        return 0;
    }
    let bytes = unsafe { slice::from_raw_parts(template, size) };
    let Ok(template) = MenuTemplate::parse(bytes) else { return 0; };
    action_bar(thread, parent, template, None, 0)
}

pub(in crate::pmwin_abi) extern "C" fn load(thread: &mut Thread<'_>, parent: u32, fd: i32, id: u16) -> u32 {
    load_with_id(thread, parent, fd, id, 0)
}

pub(super) fn load_with_id(thread: &mut Thread<'_>, parent: u32, fd: i32, id: u16, window_id: u16) -> u32 {
    let Some(module) = read_resource_module(fd) else { return 0; };
    let Ok(Some(template)) = MenuTemplate::from_module(&module, id) else { return 0; };
    action_bar(thread, parent, template, Some(&module), window_id)
}

fn action_bar(thread: &mut Thread<'_>, parent: u32, template: MenuTemplate<'_>, module: Option<&[u8]>, id: u16) -> u32 {
    let Some((_, queue)) = queue_descriptor(thread) else { return 0; };
    if thread.window_proc(parent).is_none() || !thread.window_child_allowed(parent) {
        return 0;
    }
    let Some(hwnd) = instantiate(thread, queue, parent, parent, template, module, id) else { return 0; };
    if show_window(thread, hwnd, 1) == 0 {
        destroy_window(thread, hwnd);
        return 0;
    }
    hwnd
}

fn instantiate(
    thread: &mut Thread<'_>, queue: i32, parent: u32, owner: u32, template: MenuTemplate<'_>,
    module: Option<&[u8]>, id: u16,
) -> Option<u32> {
    let mut records = Vec::new();
    records.try_reserve_exact(template.items().len()).ok()?;
    for (position, item) in template.items().enumerate() {
        let mut text = Vec::new();
        let mut bitmap = None;
        if item.flags & MIS_BITMAP != 0 {
            if let Some(module) = module {
                if let Some(bytes) = item.bitmap(module).ok()? {
                    bitmap = Some(MenuBitmap::copy(BitmapResource::parse(bytes).ok()?)?);
                }
            }
        } else {
            text.try_reserve_exact(item.text.len()).ok()?;
            text.extend_from_slice(item.text);
        }
        records.push(Item {
            info: MenuItemInfo {
                position: position as i16,
                style: item.flags & !MENU_ATTRIBUTES,
                attributes: item.flags & MENU_ATTRIBUTES,
                id: item.id,
                ..MenuItemInfo::default()
            },
            text,
            bitmap,
            owner_size: None,
            painted_attributes: None,
        });
    }

    let create = CreateWindow {
        parent,
        owner,
        class: ptr::null(),
        text: ptr::null(),
        style: u32::from(parent != HWND_OBJECT),
        x: 0, y: 0, width: 0, height: 0,
        behind: HWND_TOP,
        id: u32::from(id),
        control: ptr::null(),
        presentation: ptr::null(),
    };
    let hwnd = create_named_window(thread, queue, &create, CLASS_NAME, CLASS);
    if hwnd == 0 {
        return None;
    }
    if edit_menu(hwnd, |items| *items = records).is_none() {
        destroy_window(thread, hwnd);
        return None;
    }
    for (index, item) in template.items().enumerate() {
        let Some(submenu) = item.submenu else { continue; };
        let Some(child) = instantiate(thread, queue, HWND_OBJECT, hwnd, submenu, module, 0) else {
            destroy_window(thread, hwnd);
            return None;
        };
        if edit_menu(hwnd, |items| items[index].info.submenu = child).is_none() {
            destroy_window(thread, child);
            destroy_window(thread, hwnd);
            return None;
        }
    }
    owner_draw::measure(thread, hwnd);
    Some(hwnd)
}

fn edit_menu<T>(hwnd: u32, action: impl FnOnce(&mut Vec<Item>) -> T) -> Option<T> {
    WINDOWS.with_table(|table| {
        let entry = table.procedures.iter_mut().flatten().find(|entry| entry.hwnd == hwnd)?;
        entry.menu.as_mut().map(action)
    }).flatten()
}

fn items(table: &ProcessWindows, hwnd: u32) -> Option<&[Item]> {
    let entry = table.procedures.iter().flatten().find(|entry| entry.hwnd == hwnd)?;
    entry.menu.as_deref()
}

fn find_position(table: &ProcessWindows, hwnd: u32, id: u16, nested: bool) -> Option<(u32, usize)> {
    let items = items(table, hwnd)?;
    items.iter().position(|item| item.info.id == id).map(|index| (hwnd, index)).or_else(|| {
        if !nested { return None; }
        items.iter().filter(|item| item.info.submenu != 0)
            .find_map(|item| find_position(table, item.info.submenu, id, true))
    })
}

pub(super) extern "C" fn procedure(thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize) -> usize {
    match message {
        WM_PAINT => paint::paint(thread, hwnd),
        WM_CHAR => tracking::key(thread, hwnd, first, second),
        dcpu32_win_user::pmwin::WM_HELP => tracking::help(thread, hwnd),
        0x70..=0x72 => tracking::pointer(thread, hwnd, message, first),
        MM_STARTMENUMODE => tracking::begin(thread, hwnd, first as u16 != 0, (first >> 16) as u16 != 0),
        MM_ENDMENUMODE => {
            tracking::end_from(thread, hwnd, first as u16 != 0);
            0
        }
        MM_SELECTITEM => tracking::select(thread, hwnd, first, second as u16 != 0),
        MM_QUERYSELITEMID => tracking::selected_id(hwnd),
        WM_SETFOCUS if second == 0 => {
            tracking::end(thread, hwnd, true, false);
            0
        }
        WM_DESTROY => {
            tracking::destroyed(thread, hwnd);
            def_window_proc(thread, hwnd, message, first, second)
        }
        MM_INSERTITEM => insert(thread, hwnd, first, second),
        MM_DELETEITEM | MM_REMOVEITEM => remove(thread, hwnd, first, message == MM_DELETEITEM),
        MM_SETITEM => replace(thread, hwnd, first, second),
        MM_SETITEMATTR | MM_SETITEMHANDLE | MM_SETITEMTEXT => update(thread, hwnd, message, first, second),
        MM_QUERYITEMCOUNT | MM_ITEMIDFROMPOSITION | MM_ITEMPOSITIONFROMID | MM_QUERYITEM |
        MM_QUERYITEMATTR | MM_QUERYITEMTEXT | MM_QUERYITEMTEXTLENGTH => {
            WINDOWS.with_table(|table| query(table, hwnd, message, first, second)).unwrap_or(0)
        }
        _ => def_window_proc(thread, hwnd, message, first, second),
    }
}

fn query(table: &ProcessWindows, hwnd: u32, message: u32, first: usize, second: usize) -> usize {
    let id = first as u16;
    let high = (first >> 16) as u16;
    if message == MM_QUERYITEMCOUNT {
        return items(table, hwnd).map_or(0, <[Item]>::len);
    }
    if message == MM_ITEMIDFROMPOSITION {
        return items(table, hwnd).and_then(|items| items.get(usize::from(id)))
            .map_or(MID_ERROR, |item| usize::from(item.info.id));
    }
    let nested = high != 0 && !matches!(message, MM_QUERYITEMTEXT | MM_QUERYITEMTEXTLENGTH);
    let Some((menu, index)) = find_position(table, hwnd, id, nested) else {
        return if message == MM_ITEMPOSITIONFROMID { MID_ERROR } else { 0 };
    };
    let item = &items(table, menu).unwrap()[index];
    match message {
        MM_ITEMPOSITIONFROMID => item.info.position as usize,
        MM_QUERYITEM if second != 0 => {
            // These messages are only dispatched by a synchronous local call.
            unsafe { (second as *mut MenuItemInfo).write_unaligned(item.info); }
            1
        }
        MM_QUERYITEMATTR => usize::from(item.info.attributes & second as u16),
        MM_QUERYITEMTEXTLENGTH if item.info.style & MIS_TEXT != 0 => item.text.len(),
        MM_QUERYITEMTEXT if item.info.style & MIS_TEXT != 0 && second != 0 && (high as i16) > 0 => {
            let capacity = usize::from(high);
            let count = item.text.len().min(capacity);
            let output = second as *mut u8;
            unsafe {
                ptr::copy_nonoverlapping(item.text.as_ptr(), output, count);
                if count < capacity {
                    output.add(count).write(0);
                }
            }
            // Build 4.99 reserves one byte in the reported count even when
            // the text fills the buffer and the terminator does not fit.
            count.min(capacity - 1)
        }
        _ => 0,
    }
}

fn position(hwnd: u32, id: u16, nested: bool) -> Option<(u32, usize)> {
    WINDOWS.with_table(|table| find_position(table, hwnd, id, nested)).flatten()
}

fn read_item(pointer: usize) -> Option<MenuItemInfo> {
    if pointer == 0 { return None; }
    // Pointer-bearing menu messages only reach the procedure from a local call.
    let item = unsafe { (pointer as *const MenuItemInfo).read_unaligned() };
    ((item.style & MIS_SUBMENU != 0) == (item.submenu != 0)).then_some(item)
}

fn read_text(pointer: usize) -> Option<Vec<u8>> {
    let mut text = Vec::new();
    if pointer != 0 {
        let bytes = unsafe { CStr::from_ptr(pointer as *const core::ffi::c_char) }.to_bytes();
        text.try_reserve_exact(bytes.len()).ok()?;
        text.extend_from_slice(bytes);
    }
    Some(text)
}

fn reaches(table: &ProcessWindows, from: u32, target: u32) -> bool {
    from == target || items(table, from).is_some_and(|items| {
        items.iter().filter(|item| item.submenu() != 0).any(|item| reaches(table, item.submenu(), target))
    })
}

fn attach(thread: &Thread<'_>, menu: u32, submenu: u32) -> Option<u32> {
    if submenu == 0 {
        return Some(0);
    }
    if !thread.window_child_allowed(submenu) || query_window(thread, submenu, QW_PARENT, 0) != OBJECT_WINDOW {
        return None;
    }
    let free = WINDOWS.with_table(|table| {
        items(table, submenu).is_some() && !reaches(table, submenu, menu)
            && !table.procedures.iter().flatten().filter_map(|entry| entry.menu.as_ref())
                .flatten().any(|item| item.submenu() == submenu)
    }).unwrap_or(false);
    if !free {
        return None;
    }
    let previous = query_window(thread, submenu, QW_OWNER, 0);
    (set_owner(thread, submenu, menu) != 0).then_some(previous)
}

fn renumber(items: &mut [Item], start: usize) {
    for (index, item) in items.iter_mut().enumerate().skip(start) {
        item.info.position = index as i16;
    }
}

fn insert(thread: &mut Thread<'_>, hwnd: u32, first: usize, second: usize) -> usize {
    let Some(info) = read_item(first) else { return MID_ERROR; };
    let Some(text) = read_text(if info.style & MIS_TEXT != 0 { second } else { 0 }) else { return MID_ERROR; };
    let Some(bitmap) = MenuBitmap::from_local_handle(info.style, info.handle) else { return MID_ERROR; };
    let Some(index) = edit_menu(hwnd, |items| {
        let index = if info.position == -1 { items.len() } else { usize::try_from(info.position).ok()? };
        if index > items.len() || items.len() > i16::MAX as usize { return None; }
        items.try_reserve(1).ok()?;
        Some(index)
    }).flatten() else { return MID_ERROR; };
    let Some(previous_owner) = attach(thread, hwnd, info.submenu) else { return MID_ERROR; };
    if edit_menu(hwnd, |items| {
        items.insert(index, Item { info, text, bitmap, owner_size: None, painted_attributes: None });
        renumber(items, index);
    }).is_none() {
        if info.submenu != 0 { set_owner(thread, info.submenu, previous_owner); }
        return MID_ERROR;
    }
    redraw(thread, hwnd, true);
    index
}

fn remove(thread: &mut Thread<'_>, hwnd: u32, first: usize, delete: bool) -> usize {
    let id = first as u16;
    let nested = (first >> 16) as u16 != 0;
    let Some((menu, index)) = position(hwnd, id, nested) else {
        return edit_menu(hwnd, |items| items.len()).unwrap_or_default();
    };
    let Some((item, count)) = edit_menu(menu, |items| {
        let item = items.remove(index);
        renumber(items, index);
        (item, items.len())
    }) else { return 0; };
    let submenu = item.submenu();
    if submenu != 0 {
        tracking::detach_popup(thread, submenu);
        let released = if delete { destroy_window(thread, submenu) } else { set_owner(thread, submenu, 0) };
        if released == 0 {
            return edit_menu(menu, |items| {
                let index = index.min(items.len());
                if items.try_reserve(1).is_ok() {
                    items.insert(index, item);
                    renumber(items, index);
                }
                items.len()
            }).unwrap_or_default();
        }
    }
    redraw(thread, menu, true);
    count
}

fn replace(thread: &mut Thread<'_>, hwnd: u32, first: usize, second: usize) -> usize {
    let Some(mut info) = read_item(second) else { return 0; };
    let Some((menu, index)) = position(hwnd, info.id, (first >> 16) as u16 != 0) else { return 0; };
    let Some(old) = edit_menu(menu, |items| items[index].info) else { return 0; };
    let replace_bitmap = (info.style ^ old.style) & MIS_BITMAP != 0 || info.handle != old.handle;
    let bitmap = if replace_bitmap {
        let Some(bitmap) = MenuBitmap::from_local_handle(info.style, info.handle) else { return 0; };
        bitmap
    } else {
        None
    };
    let previous_owner = if old.submenu == info.submenu {
        0
    } else {
        let Some(owner) = attach(thread, menu, info.submenu) else { return 0; };
        owner
    };
    info.position = old.position;
    if edit_menu(menu, |items| {
        if replace_bitmap {
            items[index].bitmap = bitmap;
        }
        items[index].info = info;
        items[index].owner_size = None;
        items[index].painted_attributes = None;
    }).is_none() {
        if info.submenu != 0 && info.submenu != old.submenu { set_owner(thread, info.submenu, previous_owner); }
        return 0;
    }
    if old.submenu != 0 && old.submenu != info.submenu {
        tracking::detach_popup(thread, old.submenu);
    }
    redraw(thread, menu, true);
    1
}

fn update(thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize) -> usize {
    let nested = message == MM_SETITEMATTR && (first >> 16) as u16 != 0;
    let Some((menu, index)) = position(hwnd, first as u16, nested) else { return 0; };
    let updated = edit_menu(menu, |items| {
        let item = &mut items[index];
        match message {
            MM_SETITEMATTR => {
                let mask = second as u16;
                let value = (second >> 16) as u16;
                item.info.attributes = (item.info.attributes & !mask) | (value & mask);
            }
            MM_SETITEMHANDLE => {
                let Ok(handle) = u32::try_from(second) else { return false; };
                let Some(bitmap) = MenuBitmap::from_local_handle(item.info.style, handle) else { return false; };
                item.bitmap = bitmap;
                item.info.handle = handle;
                item.owner_size = None;
            }
            MM_SETITEMTEXT if item.info.style & MIS_TEXT != 0 => {
                let Some(text) = read_text(second) else { return false; };
                item.text = text;
                item.owner_size = None;
            }
            _ => return false,
        }
        true
    }).unwrap_or(false);
    if updated { redraw(thread, menu, matches!(message, MM_SETITEMTEXT | MM_SETITEMHANDLE)); }
    usize::from(updated)
}

fn redraw(thread: &mut Thread<'_>, menu: u32, layout_changed: bool) {
    if layout_changed {
        owner_draw::measure(thread, menu);
        let frame = query_window(thread, menu, QW_PARENT, 0);
        if frame != 0 && window_from_id(thread, frame, FID_SYSMENU + 3) == menu {
            super::frame::reformat_frame(thread, frame);
        }
    }
    invalidate_rect(thread, menu, None, 0);
}

pub(super) fn measure_owner_items(thread: &mut Thread<'_>, menu: u32) {
    owner_draw::measure(thread, menu);
}
