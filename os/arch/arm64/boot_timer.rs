//! Exclusive CPU 0 timer handoff shared by scheduler and bounded IRQ probes.
use core::arch::asm;
use crate::{gic, BOARD};

// Only CPU 0 accesses this state, with IRQs masked.
pub(super) struct BootTimer {
    pub(super) sgi: usize,
    saved: (u64, u64),
    group: u32,
    priority: u8,
    interface: [u64; 3],
}

impl BootTimer {
    /// Distributor quiet, timer disabled, no other writers to this frame.
    pub(super) unsafe fn restore(self) -> bool {
        let Self { sgi, saved, group, priority, interface } = self;
        let bit = 1 << gic::PPI;
        if gic::read(BOARD.gic().0, 0) & 0x80000007 != 0
            || !gic::wait(|| gic::read(sgi - 0x10000, 0) & 8 == 0
                && (gic::read(sgi, 0x100) | gic::read(sgi, 0x300)) & bit == 0) {
            return false;
        }
        let addr = (sgi + 0x400 + gic::PPI as usize) as *mut u8;
        core::ptr::write_volatile(addr, priority);
        let current = gic::read(sgi, 0x80);
        gic::write(sgi, 0x80, (current & !bit) | group);
        let [ctl, pmr, enabled] = interface;
        asm!("dsb sy", "msr ICC_CTLR_EL1, {}", "isb", "msr ICC_PMR_EL1, {}", "isb",
             "msr ICC_IGRPEN1_EL1, {}", "isb", in(reg) ctl, in(reg) pmr, in(reg) enabled);
        gic::restore_timer(saved) && gic::read(sgi, 0x80) & bit == group
            && core::ptr::read_volatile(addr) == priority && cpu_interface() == interface
    }
}

unsafe fn cpu_interface() -> [u64; 3] {
    let (ctl, pmr, enabled);
    asm!("mrs {}, ICC_CTLR_EL1", "mrs {}, ICC_PMR_EL1", "mrs {}, ICC_IGRPEN1_EL1",
         out(reg) ctl, out(reg) pmr, out(reg) enabled);
    [ctl, pmr, enabled]
}

/// Called after topology validation, before enabling any forwarding.
/// Do not clear a pending edge. A stale level must drop by itself when
/// the inherited timer is stopped.
pub(super) unsafe fn claim() -> Option<BootTimer> {
    let daif: u64;
    asm!("mrs {}, daif", out(reg) daif);
    let saved = gic::timer_state();
    if daif & 0x80 == 0 || !dcpu32_arm64::boot_timer_available(saved.0)
        || gic::read(BOARD.gic().0, 0) & 0x80000007 != 0 { return None; }
    // The scheduler has no handler for firmware-owned SPIs. Reject them
    // before waking the redistributor or touching the inherited deadline.
    if gic::spi_state(gic::read(BOARD.gic().0, 4)) != [0, 0] { return None; }
    let sre: u64;
    asm!("mrs {}, ICC_SRE_EL1", out(reg) sre);
    if sre & 1 == 0 { return None; }
    let sgi = gic::wake_local(0)?;
    match gic::stop_boot_timer(sgi, saved) {
        Ok(()) => Some(BootTimer {
            sgi, saved,
            group: gic::read(sgi, 0x80) & (1 << gic::PPI),
            priority: core::ptr::read_volatile((sgi + 0x400 + gic::PPI as usize) as *const u8),
            interface: cpu_interface(),
        }),
        Err(gic::StopError::Restore) => panic!("boot timer restore failed"),
        Err(_) => None,
    }
}
