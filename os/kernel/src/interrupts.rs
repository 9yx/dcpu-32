//! Board IRQ adapter. The driver owns the UART FIFO and its local IRQ enable.
use crate::scheduler::Kernel;

pub const EXTERNAL_IRQ: u32 = 0x8000_0000;
const TIMER: u32 = 1;
const UART: u32 = 2;
const MASK: *mut u32 = 0xffff_000c as *mut u32;
const PENDING: *const u32 = 0xffff_0010 as *const u32;
const TIMER_COMMAND: *mut u32 = 0xffff_1010 as *mut u32;

pub fn uart_mask(armed: bool) {
    unsafe { MASK.write_volatile(TIMER | if armed { UART } else { 0 }) };
}

pub fn service(kernel: &mut Kernel) {
    let pending = unsafe { PENDING.read_volatile() };
    if pending & TIMER != 0 {
        // Rearming the one-shot timer also clears its previous interrupt.
        unsafe { TIMER_COMMAND.write_volatile(1) };
    }
    if pending & UART != 0 {
        uart_mask(false);
        kernel.uart_ready();
    }
}
