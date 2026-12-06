use super::DCPU32_PMWIN_QUEUE;
use dcpu32_win_user::pmwin::{HeapOptions, NativeHeap};

#[link_section = ".text.os2.225"]
#[no_mangle]
pub extern "C" fn WINCREATEHEAP(options: &HeapOptions, out: &mut Option<NativeHeap>) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.create_heap)(options, out) }
}

#[link_section = ".text.os2.226"]
#[no_mangle]
pub extern "C" fn WINDESTROYHEAP(out: &mut Option<NativeHeap>) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.destroy_heap)(out) }
}

#[link_section = ".text.os2.227"]
#[no_mangle]
pub extern "C" fn WINAVAILMEM(heap: Option<&mut NativeHeap>, compact: u32, _minimum: usize) -> usize {
    unsafe { (DCPU32_PMWIN_QUEUE.available_heap_memory)(heap, compact) }
}

#[link_section = ".text.os2.228"]
#[no_mangle]
pub extern "C" fn WINALLOCMEM(heap: Option<&mut NativeHeap>, size: usize) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.allocate_heap_memory)(heap, size) }
}

#[link_section = ".text.os2.229"]
#[no_mangle]
pub extern "C" fn WINREALLOCMEM(heap: Option<&mut NativeHeap>, block: u32, old: usize, new: usize) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.resize_heap_memory)(heap, block, old, new) }
}

#[link_section = ".text.os2.230"]
#[no_mangle]
pub extern "C" fn WINFREEMEM(heap: Option<&mut NativeHeap>, block: u32, size: usize) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.free_heap_memory)(heap, block, size) }
}

#[link_section = ".text.os2.231"]
#[no_mangle]
pub extern "C" fn WINLOCKHEAP(heap: Option<&mut NativeHeap>) -> *mut u8 {
    unsafe { (DCPU32_PMWIN_QUEUE.lock_heap)(heap) }
}
