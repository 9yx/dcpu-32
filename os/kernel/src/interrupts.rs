//! DCPU-32 exception and board IRQ adapter.
use crate::{memory::UserPage, scheduler::{FaultKind, Kernel, UserFault}};
use dcpu32_os_abi::vm::{PROT_EXEC, PROT_READ, PROT_WRITE};

pub const SYSCALL: u32 = 1;
pub const PAGE_WRITE: u32 = 9;
pub const EXTERNAL_IRQ: u32 = 0x8000_0000;
const TIMER: u32 = 1;
const UART: u32 = 2;
const KEYBOARD: u32 = 16;
const MASK: *mut u32 = 0xffff_000c as *mut u32;
const PENDING: *const u32 = 0xffff_0010 as *const u32;
const NOW_LO: *const u32 = 0xffff_1000 as *const u32;
const NOW_HI: *const u32 = 0xffff_1004 as *const u32;
const DELAY_LO: *mut u32 = 0xffff_1008 as *mut u32;
const TIMER_COMMAND: *mut u32 = 0xffff_1010 as *mut u32;
const REALTIME_LO: *const u32 = 0xffff_1018 as *const u32;
const REALTIME_HI: *const u32 = 0xffff_101c as *const u32;

pub fn user_fault(
    cause: u32, bad_address: u32, pc: u32, page: impl FnOnce(u32) -> UserPage,
) -> UserFault {
    let kind = match cause {
        2 => FaultKind::Illegal,
        3 => FaultKind::Privileged,
        4..=6 => FaultKind::Misaligned,
        7..=9 => {
            let access = [PROT_EXEC, PROT_READ, PROT_WRITE][(cause - 7) as usize];
            match page(bad_address) {
                UserPage::Unmapped => FaultKind::Unmapped,
                UserPage::FileEnd(protection) if protection & access != 0 => FaultKind::BusAccess,
                UserPage::Present | UserPage::FileEnd(_) => FaultKind::Protection,
            }
        }
        10..=12 => FaultKind::BusAccess,
        _ => FaultKind::Other,
    };
    // For illegal and privileged instructions BADADDR contains the opcode word.
    let address = if matches!(kind, FaultKind::Illegal | FaultKind::Privileged) { pc } else { bad_address };
    UserFault { kind, address }
}

pub fn device_mask(uart: bool, keyboard: bool) {
    let mask = TIMER | u32::from(uart) * UART | u32::from(keyboard) * KEYBOARD;
    unsafe { MASK.write_volatile(mask) };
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

pub fn service(kernel: &mut Kernel, timer_sample: impl FnOnce(&mut Kernel)) -> bool {
    let pending = unsafe { PENDING.read_volatile() };
    if pending & TIMER != 0 {
        timer_sample(kernel);
        kernel.sample_clock(now());
    }
    if pending & UART != 0 {
        kernel.uart_ready();
    }
    if pending & KEYBOARD != 0 {
        kernel.keyboard_ready();
    }
    pending & TIMER != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_access_fault_uses_the_effective_address_without_walking_pages() {
        let fault = user_fault(12, 0x1234, 0x400000, |_| unreachable!());
        assert!(matches!(fault.kind, FaultKind::BusAccess));
        assert_eq!(fault.address, 0x1234);
    }
}
