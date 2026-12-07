use dcpu32_user::allocator::Buffer;
use dcpu32_win_user::pmwin::{
    AccelTable, Message, Thread, HWND_DESKTOP, WM_CHAR, WM_HELP,
    WM_QUERYACCELTABLE, WM_SETACCELTABLE, WM_TRANSLATEACCEL,
};

use super::{queue_descriptor, read_resource_module, WINDOWS};

pub(in crate::pmwin_abi) extern "C" fn load(thread: &Thread<'_>, anchor: u32, fd: i32, id: u16) -> u32 {
    if !thread.valid_anchor(anchor) { return 0; }
    let Some(file) = read_resource_module(fd) else { return 0; };
    load_resource(&file, id)
}

pub(super) fn load_resource(file: &[u8], id: u16) -> u32 {
    AccelTable::from_module(file, id).map_or(0, |table| insert(table.bytes()))
}

pub(in crate::pmwin_abi) unsafe extern "C" fn create(
    thread: &Thread<'_>, anchor: u32, input: *const u8,
) -> u32 {
    if !thread.valid_anchor(anchor) || input.is_null() { return 0; }
    let count = u16::from_le(unsafe { input.cast::<u16>().read_unaligned() });
    let Some(length) = AccelTable::byte_len(count) else { return 0; };
    insert(unsafe { core::slice::from_raw_parts(input, length) })
}

fn insert(bytes: &[u8]) -> u32 {
    let mut buffer = Buffer::new();
    if buffer.extend(bytes).is_err() { return 0; }
    WINDOWS.with_table(|table| {
        let handle = table.last_accelerator.checked_add(1)?;
        table.accelerators.try_reserve(1).ok()?;
        table.accelerators.push((handle, buffer));
        table.last_accelerator = handle;
        Some(handle)
    }).flatten().unwrap_or_default()
}

pub(in crate::pmwin_abi) extern "C" fn destroy(handle: u32) -> u32 {
    WINDOWS.with_table(|table| {
        let Some(index) = table.accelerators.iter().position(|(id, _)| *id == handle) else { return 0; };
        table.accelerators.swap_remove(index);
        1
    }).unwrap_or_default()
}

pub(in crate::pmwin_abi) unsafe extern "C" fn copy(handle: u32, output: *mut u8, capacity: u16) -> u16 {
    WINDOWS.with_table(|table| {
        let Some((_, bytes)) = table.accelerators.iter().find(|(id, _)| *id == handle) else { return 0; };
        if output.is_null() { return bytes.len() as u16; }
        let count = bytes.len().min(usize::from(capacity));
        unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), output, count); }
        count as u16
    }).unwrap_or_default()
}

pub(in crate::pmwin_abi) extern "C" fn translate(
    thread: &Thread<'_>, anchor: u32, window: u32, handle: u32, message: Option<&mut Message>,
) -> u32 {
    if !thread.valid_anchor(anchor) { return 0; }
    let Some(message) = message else { return 0; };
    u32::from(translate_message(handle, window, message))
}

pub(super) fn translate_message(handle: u32, window: u32, message: &mut Message) -> bool {
    if handle == 0 { return false; }
    WINDOWS.with_table(|table| {
        table.accelerators.iter().find(|(id, _)| *id == handle)
            .and_then(|(_, bytes)| AccelTable::parse(bytes))
            .is_some_and(|table| table.translate(window, message))
    }).unwrap_or(false)
}

pub(in crate::pmwin_abi) fn translate_input(thread: &mut Thread<'_>, message: &mut Message) {
    let target = message.window;
    if translate_at_window(thread, target, message) { return; }
    let active = super::query_active_window(thread, HWND_DESKTOP, 0);
    let destination = if thread.window_proc(active).is_some() { active } else { target };
    if destination != target && translate_at_window(thread, destination, message) { return; }
    if translate_message(thread.queue_accelerator(), destination, message) { return; }
    // The default system accelerator handles unmodified F1 after application tables.
    if message.id == WM_CHAR && message.param1 & 0x7a == 2 && message.param2 >> 16 == 0x20 {
        message.id = WM_HELP;
        message.param1 = 0;
        message.param2 = 3;
    }
}

fn translate_at_window(thread: &mut Thread<'_>, window: u32, message: &mut Message) -> bool {
    let Some(proc) = thread.window_proc(window) else { return false; };
    let mut candidate = *message;
    if proc(thread, window, WM_TRANSLATEACCEL, core::ptr::from_mut(&mut candidate) as usize, 0) == 0 {
        return false;
    }
    *message = candidate;
    true
}

pub(in crate::pmwin_abi) extern "C" fn set_table(
    thread: &mut Thread<'_>, anchor: u32, handle: u32, frame: u32,
) -> u32 {
    if !thread.valid_anchor(anchor) || queue_descriptor(thread).is_none() { return 0; }
    if handle != 0 && !WINDOWS.with_table(|table| {
        table.accelerators.iter().any(|(id, _)| *id == handle)
    }).unwrap_or(false) {
        return 0;
    }
    if frame == 0 {
        thread.set_queue_accelerator(handle);
        return 1;
    }
    if super::registered_window_proc(frame).is_none() { return 0; }
    super::super::send_window(thread, frame, WM_SETACCELTABLE as u16, handle as usize, 0);
    1
}

pub(in crate::pmwin_abi) extern "C" fn query_table(thread: &mut Thread<'_>, anchor: u32, frame: u32) -> u32 {
    if !thread.valid_anchor(anchor) || queue_descriptor(thread).is_none() { return 0; }
    if frame == 0 { return thread.queue_accelerator(); }
    super::super::send_window(thread, frame, WM_QUERYACCELTABLE as u16, 0, 0) as u32
}

pub(super) fn set_frame_table(frame: u32, handle: u32) {
    WINDOWS.with_table(|table| {
        if let Some(window) = table.procedures.iter_mut().flatten().find(|entry| entry.hwnd == frame) {
            window.accelerator = handle;
        }
    });
}

pub(super) fn frame_table(frame: u32) -> u32 {
    WINDOWS.with_table(|table| {
        table.procedures.iter().flatten().find(|entry| entry.hwnd == frame)
            .map_or(0, |entry| entry.accelerator)
    }).unwrap_or_default()
}
