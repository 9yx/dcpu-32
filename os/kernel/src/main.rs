//! DCPU-32 supervisor entry points. Assembly owns the trap stack and ERET.
#![cfg_attr(not(test), no_std)]
#![cfg_attr(not(test), no_main)]

mod scheduler;
mod interrupts;

use core::ptr;
use scheduler::{Context, Kernel};

/// The image builder installs two { PTBR, EPC, USP } triples here before reset.
const BOOT_TASKS: *const [[u32; 3]; 2] = 0x1000 as *const _;

// Single CPU. Boot and trap glue enter K with interrupts disabled. No reference
// to this object survives a return to user mode.
static mut KERNEL: Kernel = Kernel::new();

#[no_mangle]
pub unsafe extern "C" fn kernel_boot() -> *mut Context {
    let entries = unsafe { ptr::read_volatile(BOOT_TASKS) };
    let kernel = unsafe { &mut *ptr::addr_of_mut!(KERNEL) };
    kernel.start(entries);
    kernel.selected()
}

/// `saved` points to a complete snapshot on the private supervisor stack.
#[no_mangle]
pub unsafe extern "C" fn kernel_trap(saved: *const Context, cause: u32) -> *mut Context {
    let kernel = unsafe { &mut *ptr::addr_of_mut!(KERNEL) };
    let frame = unsafe { ptr::read(saved) };
    let waiting = kernel.waiting_for_uart();
    if cause == interrupts::EXTERNAL_IRQ {
        interrupts::service(kernel);
    }
    kernel.trap(frame, cause);
    if waiting != kernel.waiting_for_uart() {
        interrupts::uart_mask(kernel.waiting_for_uart());
    }
    kernel.selected()
}

/// Called after WFI with IE clear. There is no user frame to save.
#[no_mangle]
pub extern "C" fn kernel_wake() -> *mut Context {
    let kernel = unsafe { &mut *ptr::addr_of_mut!(KERNEL) };
    interrupts::service(kernel);
    kernel.selected()
}

#[cfg(not(test))]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    unsafe extern "C" {
        fn abort() -> !;
    }
    unsafe { abort() }
}
