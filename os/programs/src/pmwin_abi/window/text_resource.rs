use dcpu32_win_user::pmwin::{TextResource, Thread};

use super::read_resource_module;

pub(in crate::pmwin_abi) unsafe extern "C" fn load_string(
    thread: &Thread<'_>, anchor: u32, fd: i32, id: u16, capacity: i16, output: *mut u8,
) -> i16 {
    unsafe { load(TextResource::String, thread, anchor, fd, id, capacity, output) }
}

pub(in crate::pmwin_abi) unsafe extern "C" fn load_message(
    thread: &Thread<'_>, anchor: u32, fd: i32, id: u16, capacity: i16, output: *mut u8,
) -> i16 {
    unsafe { load(TextResource::Message, thread, anchor, fd, id, capacity, output) }
}

unsafe fn load(
    resource: TextResource, thread: &Thread<'_>, anchor: u32, fd: i32, id: u16, capacity: i16, output: *mut u8,
) -> i16 {
    if !thread.valid_anchor(anchor) || capacity <= 0 || output.is_null() { return 0; }
    let Some(module) = read_resource_module(fd) else { return 0; };
    let output = unsafe { core::slice::from_raw_parts_mut(output, capacity as usize) };
    resource.load(&module, id, output).unwrap_or_default() as i16
}
