//! Boot CPU only. The board must validate its GICv3 and virtual timer
//! resources before enabling the timer. Only the idle path unmasks EL1 IRQs.
use core::arch::asm;
use crate::{gic, Frame, Kernel, BOARD};

static mut TIMER: Option<usize> = None;

pub(super) unsafe fn enable_distributor() {
    let dist = BOARD.gic().0;
    gic::write(dist, 0, gic::read(dist, 0) | 0x12);
    assert!(gic::wait(|| gic::read(dist, 0) >> 31 == 0));
    asm!("dsb sy");
}

pub(super) unsafe fn start() {
    TIMER = Some(gic::enable_timer(0).unwrap());
}

#[cfg(not(feature = "tb128fu"))]
pub(super) unsafe fn stop() {
    if let Some(sgi) = TIMER {
        gic::disable_timer(sgi);
        TIMER = None;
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
