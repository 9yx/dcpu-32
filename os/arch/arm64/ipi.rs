//! GICv3 Group 1 scheduler doorbell. The receiving CPU owns its SGI state.
use core::arch::asm;
use crate::gic::{read, write, wait, PPI};
use crate::BOARD;

pub(super) const RESCHEDULE: u32 = 1;

pub unsafe fn enable_reschedule(sgi: usize, priority_value: u8) -> Option<(u32, u8)> {
    let bit = 1 << RESCHEDULE;
    // Never discard a pending edge owned by an earlier user.
    if (read(sgi, 0x100) | read(sgi, 0x200) | read(sgi, 0x300)) & bit != 0 { return None; }
    let priority = (sgi + 0x400 + RESCHEDULE as usize) as *mut u8;
    let group = read(sgi, 0x80);
    let saved = (group & bit, core::ptr::read_volatile(priority));
    write(sgi, 0x80, group | bit);
    core::ptr::write_volatile(priority, priority_value);
    write(sgi, 0x100, bit);
    asm!("dsb sy", "isb");
    // With two security states IGROUPR0 is RAZ/WI to non-secure EL1,
    // including for Group 1 NS. ISENABLER0 still reads zero for secure SGIs.
    let single_security_state = read(BOARD.gic().0, 0) & (1 << 6) != 0;
    if read(sgi, 0x100) & bit == 0 || (single_security_state && read(sgi, 0x80) & bit == 0)
        || core::ptr::read_volatile(priority) != priority_value {
        assert!(restore_reschedule(sgi, saved, false));
        return None;
    }
    Some(saved)
}

pub unsafe fn restore_reschedule(sgi: usize, (group, priority): (u32, u8), coalesce: bool) -> bool {
    let bit = 1 << RESCHEDULE;
    write(sgi, 0x180, bit);
    // Only the timer-winning collision has one outstanding, owned edge.
    // Its reschedule is already satisfied by this return to the scheduler.
    let pending = read(sgi, 0x200) & bit != 0;
    if coalesce && pending { write(sgi, 0x280, bit); }
    asm!("dsb sy");
    if !wait(|| read(sgi - 0x10000, 0) & 8 == 0
        && read(sgi, 0x100) & bit == 0
        && (read(sgi, 0x200) | read(sgi, 0x300)) & (bit | (1 << PPI)) == 0) {
        return false;
    }
    let addr = (sgi + 0x400 + RESCHEDULE as usize) as *mut u8;
    core::ptr::write_volatile(addr, priority);
    write(sgi, 0x80, (read(sgi, 0x80) & !bit) | group);
    asm!("dsb sy", "isb");
    pending == coalesce && read(sgi, 0x80) & bit == group && core::ptr::read_volatile(addr) == priority
}

pub unsafe fn reschedule(sender: usize, active: u8, requested: u8) {
    BOARD.reschedule_targets(sender, active, requested, |targets| {
        asm!("dsb ishst", "msr ICC_SGI1R_EL1, {}", "isb",
             in(reg) (u64::from(RESCHEDULE) << 24) | targets);
    });
}

// DAIF.I stays set. Even if NEXT is already visible we must consume its
// edge before returning to EL0. Only our SGI and the stopped timer are enabled.
#[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
pub unsafe fn wait_for_command() -> bool {
    loop {
        let id: u64;
        asm!("dsb sy", "wfi", "mrs {}, ICC_IAR1_EL1", "isb", out(reg) id);
        if id >= 1020 { continue; }
        asm!("msr ICC_EOIR1_EL1, {}", "isb", in(reg) id);
        return id == u64::from(RESCHEDULE);
    }
}
