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

pub(in crate::pmwin_abi) unsafe extern "C" fn substitute_strings(
    thread: &mut Thread<'_>, hwnd: u32, source: *const u8, capacity: i16, output: *mut u8,
) -> i16 {
    use dcpu32_user::ninep::pm_queue as wire;
    use dcpu32_win_user::pmwin::WM_SUBSTITUTESTRING;

    if capacity <= 0 || output.is_null() || source.is_null() { return 0; }
    let source = unsafe { core::ffi::CStr::from_ptr(source.cast()) }.to_bytes();
    let Ok(mut buffer) = super::text_buffer(capacity as usize) else { return 0; };
    let hwnd = super::session_window(hwnd);
    let used = dcpu32_win_user::pmwin::substitute_strings(source, &mut buffer, |digit, remaining| {
        if let Some(proc) = thread.window_proc(hwnd) {
            let result = proc(thread, hwnd, WM_SUBSTITUTESTRING, usize::from(digit), 0);
            return unsafe { copy_replacement(result, remaining) };
        }
        let queue = super::queue_descriptor(thread).map_or(0, |(id, _)| id);
        let fields = u32::from(digit) << 16 | remaining.len() as u32;
        let request = wire::window_text_request(wire::SUBSTITUTE_WINDOW_TEXT, hwnd, queue, fields);
        let response = unsafe {
            super::read_window_text_response(thread, &request, remaining.as_mut_ptr(), remaining.len())
        }.ok()?;
        ((response >> 16) as usize).checked_sub(1)
    });
    unsafe { core::ptr::copy_nonoverlapping(buffer.as_ptr(), output, used + 1); }
    used as i16
}

/// A nonzero result must point to a readable null-terminated string.
pub(super) unsafe fn copy_replacement(result: usize, output: &mut [u8]) -> Option<usize> {
    if result == 0 { return None; }
    let source = result as *const u8;
    let (terminator, data) = output.split_last_mut()?;
    for (offset, byte) in data.iter_mut().enumerate() {
        *byte = unsafe { source.add(offset).read() };
        if *byte == 0 { return Some(offset); }
    }
    *terminator = 0;
    Some(data.len())
}
