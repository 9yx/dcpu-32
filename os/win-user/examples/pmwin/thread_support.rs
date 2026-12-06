use super::DCPU32_PMWIN_QUEUE;
use dcpu32_win_user::pmwin::FsrSemaphoreHandle;

/// The handle must come from a live native FsrSemaphore.
#[link_section = ".text.os2.251"]
#[no_mangle]
pub unsafe extern "C" fn FSRSEMENTER(handle: *const FsrSemaphoreHandle) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.fsr_semaphore_enter)(handle) }
}

/// The handle must come from a live native FsrSemaphore.
#[link_section = ".text.os2.252"]
#[no_mangle]
pub unsafe extern "C" fn FSRSEMLEAVE(handle: *const FsrSemaphoreHandle) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.fsr_semaphore_leave)(handle) }
}

/// The handle must come from a live native FsrSemaphore.
#[link_section = ".text.os2.253"]
#[no_mangle]
pub unsafe extern "C" fn FSRSEMEXIT(handle: *const FsrSemaphoreHandle) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.fsr_semaphore_exit)(handle) }
}

/// The handle must come from a live native FsrSemaphore.
#[link_section = ".text.os2.254"]
#[no_mangle]
pub unsafe extern "C" fn FSRSEMCHECK(handle: *const FsrSemaphoreHandle) -> u64 {
    unsafe { (DCPU32_PMWIN_QUEUE.fsr_semaphore_check)(handle) }
}

#[link_section = ".text.os2.255"]
#[no_mangle]
pub extern "C" fn AABALLOCREG(count: u16) -> u16 {
    unsafe { (DCPU32_PMWIN_QUEUE.allocate_thread_registers)(count) }
}

#[link_section = ".text.os2.256"]
#[no_mangle]
pub extern "C" fn AABGETREG(index: u16) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.get_thread_register)(index) }
}

#[link_section = ".text.os2.257"]
#[no_mangle]
pub extern "C" fn AABSETREG(index: u16, value: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.set_thread_register)(index, value) }
}
