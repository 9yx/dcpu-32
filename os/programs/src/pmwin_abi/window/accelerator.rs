use dcpu32_user::allocator::Buffer;
use dcpu32_win_user::pmwin::{AccelTable, Thread};

use super::{read_resource_module, WINDOWS};

pub(in crate::pmwin_abi) extern "C" fn load(thread: &Thread<'_>, anchor: u32, fd: i32, id: u16) -> u32 {
    if !thread.valid_anchor(anchor) { return 0; }
    let Some(file) = read_resource_module(fd) else { return 0; };
    AccelTable::from_module(&file, id).map_or(0, |table| insert(table.bytes()))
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
