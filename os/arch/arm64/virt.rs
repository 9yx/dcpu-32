//! QEMU virt FDT check, PL011 and semihosting exit.
use super::fault;
use core::arch::asm;

pub(super) unsafe fn stage(name: &[u8]) {
    for &byte in name { core::ptr::write_volatile(0x0900_0000 as *mut u32, byte as u32); }
    core::ptr::write_volatile(0x0900_0000 as *mut u32, 10);
}

pub(super) unsafe fn check_virt(dtb: usize) {
    if !(0x4000_0000..=0x47ff_ffd8).contains(&dtb) || dtb % 8 != 0 {
        fault();
    }
    let header = dtb as *const u32;
    let size = u32::from_be(header.add(1).read()) as usize;
    if u32::from_be(header.read()) != 0xd00d_feed || !(40..=0x4800_0000 - dtb).contains(&size) {
        fault();
    }
    let data = core::slice::from_raw_parts(dtb as *const u8, size);
    let Some(count) = dcpu32_arm64::topology::detect(data, crate::BOARD) else {
        if cfg!(feature = "irq-test") { fault(); }
        return;
    };
    #[cfg(feature = "irq-test")]
    crate::irq::inherited_timer();
    let Some(saved) = crate::preemption::claim() else {
        if cfg!(feature = "irq-test") { fault(); }
        return;
    };
    #[cfg(not(feature = "irq-test"))]
    let route = {
        let _ = count;
        crate::gic::enable_distributor()
    };
    #[cfg(feature = "irq-test")]
    let route = {
        let Some(route) = super::irq::run(count) else {
            stage(b"timer");
            fault()
        };
        if !crate::smp::interrupted_start(count) { fault(); }
        for pass in 0..2 {
            if pass == 0 {
                // A caller can abandon a session between assignments.
                // The next probe needs every stack and CPU released.
                let mut ran = false;
                let success = crate::smp::with_workers(count, |dispatch| {
                    ran = dispatch();
                    false
                });
                if success || !ran { stage(b"worker shutdown"); fault(); }
            } else if crate::smp::test(count)[2] != 0 { stage(b"batch"); fault(); }
            let ids = crate::psci::probe(count);
            let states = crate::psci::states(count);
            for cpu in 0..count {
                if ids[cpu] != ids[0] || ids[cpu] >> 24 != 0x41 || states[cpu] != (cpu != 0) as u32 {
                    stage(b"identity");
                    fault();
                }
            }
        }
        if !crate::user_round::check(count) { stage(b"user round"); fault(); }
        if count > 1 {
            stage(b"EL0 reschedule SGI worker -> CPU 0 -> workers OK");
            stage(b"EL0 SGI and timer both pending, both priorities OK");
        }
        let mut line = *b"GICv3 timer x3 CPU=0 PSCI SMP EL0 x5 OK\n";
        line[19] = b'0' + count as u8;
        for byte in line { core::ptr::write_volatile(0x0900_0000 as *mut u32, byte as u32); }
        route
    };
    crate::preemption::start(saved, route);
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
