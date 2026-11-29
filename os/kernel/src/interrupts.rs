//! Board IRQ adapter. The driver owns the UART FIFO and its local IRQ enable.
use crate::scheduler::Kernel;

pub const EXTERNAL_IRQ: u32 = 0x8000_0000;
const TIMER: u32 = 1;
const UART: u32 = 2;
const MASK: *mut u32 = 0xffff_000c as *mut u32;
const PENDING: *const u32 = 0xffff_0010 as *const u32;
const NOW_LO: *const u32 = 0xffff_1000 as *const u32;
const NOW_HI: *const u32 = 0xffff_1004 as *const u32;
const DELAY_LO: *mut u32 = 0xffff_1008 as *mut u32;
const TIMER_COMMAND: *mut u32 = 0xffff_1010 as *mut u32;
const REALTIME_LO: *const u32 = 0xffff_1018 as *const u32;
const REALTIME_HI: *const u32 = 0xffff_101c as *const u32;

pub fn uart_mask(armed: bool) {
    unsafe { MASK.write_volatile(TIMER | if armed { UART } else { 0 }) };
}

pub fn now() -> u64 {
    let low = unsafe { NOW_LO.read_volatile() };
    let high = unsafe { NOW_HI.read_volatile() };
    u64::from(low) | (u64::from(high) << 32)
}

#[inline]
pub fn now_low() -> u32 {
    unsafe { NOW_LO.read_volatile() }
}

pub fn realtime_epoch() -> u64 {
    let low = unsafe { REALTIME_LO.read_volatile() };
    let high = unsafe { REALTIME_HI.read_volatile() };
    u64::from(low) | (u64::from(high) << 32)
}

pub fn arm(delay: u32) {
    // DELAY_HI is initialized to zero during boot.
    unsafe {
        DELAY_LO.write_volatile(delay);
        TIMER_COMMAND.write_volatile(1);
    }
}

pub fn service(kernel: &mut Kernel) -> bool {
    let pending = unsafe { PENDING.read_volatile() };
    if pending & TIMER != 0 {
        kernel.sample_clock(now());
    }
    if pending & UART != 0 {
        kernel.uart_ready();
    }
    pending & TIMER != 0
}
