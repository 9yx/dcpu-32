//! QEMU virt FDT check, PL011 and semihosting exit.
use super::fault;
use core::arch::asm;

pub(super) unsafe fn check_virt(dtb: usize) {
    if !(0x4000_0000..=0x47ff_ffd8).contains(&dtb) || dtb % 8 != 0 {
        fault();
    }
    let header = dtb as *const u32;
    let size = u32::from_be(header.add(1).read()) as usize;
    if u32::from_be(header.read()) != 0xd00d_feed || !(40..=0x4800_0000 - dtb).contains(&size) {
        fault();
    }
}

pub(super) fn finish(ok: bool) -> ! {
    let message = if ok {
        "ARM64 EL0 IPC 41 -> 42 OK\n"
    } else {
        "ARM64 fault\n"
    };
    for byte in message.bytes() {
        unsafe { core::ptr::write_volatile(0x0900_0000 as *mut u32, u32::from(byte)) };
    }
    // AArch64 semihosting SYS_EXIT, ADP_Stopped_ApplicationExit.
    let args = [0x20026_u64, u64::from(!ok)];
    unsafe { asm!("hlt #0xf000", in("x0") 0x18_u64, in("x1") &args, options(noreturn)) }
}
