use core::{ptr, slice};

use dcpu32_win_user::pmwin::{
    ClassInfo, CreateWindow, MenuItemInfo, MenuTemplate, Thread, HWND_OBJECT, HWND_TOP,
    MM_ITEMIDFROMPOSITION, MM_ITEMPOSITIONFROMID, MM_QUERYITEM, MM_QUERYITEMATTR,
    MM_QUERYITEMCOUNT, MM_QUERYITEMTEXT, MM_QUERYITEMTEXTLENGTH,
};

use super::{
    alloc::vec::Vec,
    create_named_window, def_window_proc, destroy_window, queue_descriptor, read_resource_module,
    show_window, ProcessWindows, WINDOWS,
};

pub(super) const CLASS_NAME: &[u8] = b"#4";
pub(super) const CLASS: ClassInfo = ClassInfo { style: 0x0200_0014, proc: Some(procedure), window_data: 22 };
const MIS_TEXT: u16 = 1;
const MENU_ATTRIBUTES: u16 = 0xf000;
const MID_ERROR: usize = u16::MAX as usize;

pub(super) struct Item {
    info: MenuItemInfo,
    text: Vec<u8>,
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
    matches!(message, MM_QUERYITEM | MM_QUERYITEMTEXT)
}

pub(in crate::pmwin_abi) unsafe extern "C" fn create(
    thread: &mut Thread<'_>, parent: u32, template: *const u8, size: usize,
) -> u32 {
    if template.is_null() || size > isize::MAX as usize {
        return 0;
    }
    let bytes = unsafe { slice::from_raw_parts(template, size) };
    let Ok(template) = MenuTemplate::parse(bytes) else { return 0; };
    action_bar(thread, parent, template, 0)
}

pub(in crate::pmwin_abi) extern "C" fn load(thread: &mut Thread<'_>, parent: u32, fd: i32, id: u16) -> u32 {
    load_with_id(thread, parent, fd, id, 0)
}

pub(super) fn load_with_id(thread: &mut Thread<'_>, parent: u32, fd: i32, id: u16, window_id: u16) -> u32 {
    let Some(module) = read_resource_module(fd) else { return 0; };
    let Ok(Some(template)) = MenuTemplate::from_module(&module, id) else { return 0; };
    action_bar(thread, parent, template, window_id)
}

fn action_bar(thread: &mut Thread<'_>, parent: u32, template: MenuTemplate<'_>, id: u16) -> u32 {
    let Some((_, queue)) = queue_descriptor(thread) else { return 0; };
    if thread.window_proc(parent).is_none() || !thread.window_child_allowed(parent) {
        return 0;
    }
    let Some(hwnd) = instantiate(thread, queue, parent, parent, template, id) else { return 0; };
    if show_window(thread, hwnd, 1) == 0 {
        destroy_window(thread, hwnd);
        return 0;
    }
    hwnd
}

fn instantiate(
    thread: &mut Thread<'_>, queue: i32, parent: u32, owner: u32, template: MenuTemplate<'_>, id: u16,
) -> Option<u32> {
    let mut records = Vec::new();
    records.try_reserve_exact(template.items().len()).ok()?;
    for (position, item) in template.items().enumerate() {
        let mut text = Vec::new();
        text.try_reserve_exact(item.text.len()).ok()?;
        text.extend_from_slice(item.text);
        records.push(Item {
            info: MenuItemInfo {
                position: position as i16,
                style: item.flags & !MENU_ATTRIBUTES,
                attributes: item.flags & MENU_ATTRIBUTES,
                id: item.id,
                ..MenuItemInfo::default()
            },
            text,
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
        let Some(child) = instantiate(thread, queue, HWND_OBJECT, hwnd, submenu, 0) else {
            destroy_window(thread, hwnd);
            return None;
        };
        if edit_menu(hwnd, |items| items[index].info.submenu = child).is_none() {
            destroy_window(thread, child);
            destroy_window(thread, hwnd);
            return None;
        }
    }
    Some(hwnd)
}

fn edit_menu<T>(hwnd: u32, action: impl FnOnce(&mut Vec<Item>) -> T) -> Option<T> {
    WINDOWS.with_table(|table| {
        let entry = table.procedures.iter_mut().flatten().find(|entry| entry.hwnd == hwnd)?;
        Some(action(&mut entry.menu))
    }).flatten()
}

fn items(table: &ProcessWindows, hwnd: u32) -> Option<&[Item]> {
    let entry = table.procedures.iter().flatten().find(|entry| entry.hwnd == hwnd)?;
    Some(&entry.menu)
}

fn find_item(table: &ProcessWindows, hwnd: u32, id: u16, nested: bool) -> Option<&Item> {
    for item in items(table, hwnd)? {
        if item.info.id == id {
            return Some(item);
        }
        if nested && item.info.submenu != 0 {
            if let Some(child) = find_item(table, item.info.submenu, id, true) {
                return Some(child);
            }
        }
    }
    None
}

extern "C" fn procedure(thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize) -> usize {
    match message {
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
    let Some(item) = find_item(table, hwnd, id, nested) else {
        return if message == MM_ITEMPOSITIONFROMID { MID_ERROR } else { 0 };
    };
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
