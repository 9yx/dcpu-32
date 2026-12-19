//! Tiny signed ELF for the 64 KiB /tmp fixture. Inspect the raw entry ABI.
#![no_std]
#![no_main]
use dcpu32_user as os;
#[global_allocator]
static HEAP: os::allocator::tablet::TabletAllocator =
    unsafe { os::allocator::tablet::TabletAllocator::new() };

#[link_section = ".entry"]
#[no_mangle]
unsafe extern "C" fn app_main(
    bytes: *const u8,
    len: usize,
    _env: *const os::ffi::Environment,
    port: os::console_requests::BufferPort,
) -> i32 {
    unsafe {
        os::console_requests::use_port(port);
    }
    let argv = unsafe { core::slice::from_raw_parts(bytes, len) };
    if argv
        .get(5..)
        .is_some_and(|s| s.starts_with(b"/tmp/execprobe\0abcdefghijk\0"))
    {
        return 0;
    }
    if argv == b"\0\x02\0\x01\0/tmp/execprobe\0ok\0K=v\0" {
        return 35;
    }
    if argv != b"\0\x03\0\x01\0alias\0a b\0\0K=v\0" {
        return 80;
    }
    // proctest leaves both values nonzero before successful exec.
    let (lane, status): (u64, u64);
    unsafe {
        core::arch::asm!(".arch_extension fp", "fmov {0}, d31", "mrs {1}, fpsr", out(reg) lane, out(reg) status);
    }
    if (lane, status) != (0, 0) { return 83; }
    if os::fcntl(9, os::F_GETFD, 0) != Err(os::EBADF) || os::fcntl(10, os::F_GETFD, 0) != Ok(0) {
        return 81;
    }
    73
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    os::exit(127)
}
