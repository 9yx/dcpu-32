//! Boot CPU only. The board must validate its GICv3 and virtual timer
//! resources before enabling the timer. Only the idle path unmasks EL1 IRQs.
use core::arch::asm;
use crate::{gic, Frame, Kernel, BOARD};

// Only CPU 0 accesses this state, with IRQs masked.
#[cfg_attr(feature = "virt-process", expect(dead_code, reason = "the process fixture exits via QEMU without scheduler shutdown"))]
pub(super) struct BootTimer {
    sgi: usize,
    saved: (u64, u64),
    group: u32,
    priority: u8,
    interface: [u64; 3],
}

#[cfg(not(feature = "tb128fu"))]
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

static mut TIMER: Option<(BootTimer, dcpu32_arm64::routing::Route)> = None;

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

pub(super) unsafe fn start(saved: BootTimer, route: dcpu32_arm64::routing::Route) {
    assert_eq!(gic::enable_timer(0), Some(saved.sgi));
    TIMER = Some((saved, route));
}

#[cfg(not(feature = "tb128fu"))]
pub(super) unsafe fn stop() {
    if let Some((saved, route)) = (*(&raw mut TIMER)).take() {
        gic::disable_timer(saved.sgi);
        gic::disable_distributor(route);
        assert!(saved.restore());
        #[cfg(feature = "irq-test")]
        {
            assert_eq!(gic::timer_state(), (5, 1));
            assert_eq!(gic::read(BOARD.gic().0, 0), 0x50);
            crate::irq::check_timer_owner();
            crate::virt::stage(b"Scheduler GIC forwarding stopped");
            crate::virt::stage(b"Expired boot timer restored");
        }
        crate::virt::stage(b"GICv3 scheduler timer OK");
    }
}

pub(super) unsafe fn dispatch(kernel: &Kernel, frame: &mut Frame) {
    if let Some(_) = TIMER {
        arm_timer(kernel.timer_deadline());
        frame.pstate &= !0x80;
    }
}

// The IRQ vector has already stopped its level source before EOI. A
// synchronous exception ends the current slice early, including IPC.
pub(super) unsafe fn enter_kernel(interrupted: bool) {
    let Some(_) = TIMER else {
        assert!(!interrupted);
        return;
    };
    #[cfg(any(feature = "irq-test", feature = "virt-process"))]
    assert_eq!(gic::timer_state().0 & 1 != 0, !interrupted);
    if !interrupted {
        asm!("msr cntv_ctl_el0, xzr", "isb");
        #[cfg(feature = "irq-test")]
        assert_eq!(gic::timer_state().0 & 1, 0);
    }
}

unsafe fn arm_timer(deadline: u64) {
    let hz: u64;
    asm!("mrs {}, cntfrq_el0", out(reg) hz);
    let compare = dcpu32_arm64::compare_ticks(deadline, hz as u32);
    asm!("msr cntv_cval_el0, {}", "msr cntv_ctl_el0, {}", "isb",
         in(reg) compare, in(reg) 1u64);
    #[cfg(feature = "irq-test")]
    {
        let (control, programmed) = gic::timer_state();
        assert_eq!(control & 3, 1);
        assert_eq!(programmed, compare);
    }
}

// CPU 0 is the only scheduler writer. Keep IRQs masked through WFI so a
// pending timer cannot be consumed between checking for work and sleeping.
// A spurious wake leaves the source armed. The EL1 handler stops it on EOI.
pub(super) unsafe fn idle(deadline: u64) {
    let Some(_) = TIMER else {
        core::hint::spin_loop();
        return;
    };
    arm_timer(deadline);
    loop {
        asm!("dsb sy", "wfi", "msr daifclr, #2", "isb", "msr daifset, #2", "isb");
        if gic::timer_state().0 & 1 == 0 { break; }
    }
    assert!(crate::micros() >= deadline);
}
