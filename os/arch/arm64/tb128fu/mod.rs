//! Early TB128FU console. Use only a matching, loader-reserved splash surface.
use core::{arch::asm, ptr};

mod services;
mod health;
mod battery;
mod wires;
pub(super) use services::dispatch as board_call;
mod fdt;

mod adreno;
mod display;
mod process_ram;
mod process_tables;
pub(crate) mod memory;

// Start the second cluster at its lowest affinity. On a cold boot,
// starting CPU 5 first left a later CPU 4 launch stuck in ON_PENDING.
pub(crate) const FORK_CPUS: [usize; 2] = [1, 4];
use display::{draw, BASE, HEIGHT, SIZE, WIDTH};
pub use memory::publish;

static mut CAN_RESET: bool = false;
static mut READY: bool = false;

pub unsafe fn init(dtb: usize) -> u32 {
    // Limit this experiment to a low, aligned FDT outside the image and splash.
    if !(0x4100_0000..=0x7fff_ffd8).contains(&dtb) || dtb % 8 != 0 {
        halt();
    }
    let size = u32::from_be((dtb as *const u32).add(1).read()) as usize;
    if !(40..=0x20_0000).contains(&size)
        || dtb + size > 0x8000_0000
        || (dtb < BASE + SIZE && dtb + size > BASE)
    {
        halt();
    }
    let Some((mut devices, sensors)) = fdt::matches(core::slice::from_raw_parts(dtb as *const u8, size)) else {
        halt()
    };
    if dtb < 0x42800000 && dtb + size > 0x42000000 {
        devices &= !(1 << 25);
    }
    if dtb < 0x45000000 && dtb + size > 0x42000000 { devices &= !(1 << 26); }
    if process_ram::overlaps(dtb as u64, size as u64) {
        devices &= !process_ram::EXTENDED;
    }
    if dtb < adreno::ZAP + 8192 && dtb + size > adreno::ZAP {
        devices &= !adreno::RPM_LINK;
    }
    CAN_RESET = devices & 4 != 0;
    let topology = dcpu32_arm64::topology::detect(
        core::slice::from_raw_parts(dtb as *const u8, size), crate::psci::BOARD,
    );
    #[cfg(feature = "virt-process")]
    {
        // Only validated synthetic virt topologies, never the physical GIC.
        let Some(count @ (1 | 4 | 8)) = topology else { halt(); };
        crate::monitor::set_workers(count);
        let saved = crate::preemption::claim().unwrap();
        crate::preemption::start(saved, crate::gic::enable_distributor());
    }
    // Physical board probes must stay disabled even on an eight-CPU virt.
    #[cfg(feature = "virt-process")]
    let cpus = 0;
    #[cfg(not(feature = "virt-process"))]
    let cpus = topology.filter(|&n| n == 8).unwrap_or(0);
    memory::enable(devices, sensors, cpus == 8);
    services::init(devices, sensors, cpus);
    #[cfg(all(feature = "tablet-smp", not(feature = "worker-probe")))]
    if cpus == 8 { crate::monitor::set_workers(cpus); }
    READY = true;
    for i in 0..WIDTH * HEIGHT {
        ptr::write_volatile((BASE as *mut u32).add(i), 0xff181818);
    }
    draw(0, 0, b"DCPU-32   ARM64");
    #[cfg(feature = "panic-probe")]
    panic!("QEMU panic probe");
    #[cfg(feature = "fault-probe")]
    crate::fault();
    #[cfg(feature = "vector-probe")]
    asm!("brk #0x321", options(noreturn));
    #[cfg(feature = "irq-fault-probe")]
    asm!("msr spsr_el1, xzr", "msr elr_el1, xzr", "mov x0, #57", "b user_irq_fault", options(noreturn));
    #[cfg(not(any(feature = "panic-probe", feature = "fault-probe", feature = "vector-probe", feature = "irq-fault-probe")))]
    devices
}

fn halt() -> ! {
    loop {
        unsafe { asm!("wfe") }
    }
}

pub enum Failure<'a> {
    Panic(Option<&'a core::panic::Location<'a>>),
    Check(&'a core::panic::Location<'a>),
    Vector(u8, u64),
}

pub fn fault(reason: Failure<'_>) -> ! {
    if unsafe { READY } {
        // Also works after the USB service has stopped. For software panics
        // these are the last exception registers, not the panic location.
        let (cpu, esr, pc, far): (u64, u64, u64, u64);
        unsafe {
            asm!("mrs {}, mpidr_el1", "mrs {}, esr_el1", "mrs {}, elr_el1", "mrs {}, far_el1",
                 out(reg) cpu, out(reg) esr, out(reg) pc, out(reg) far);
        }
        // Never format the panic payload here. It can call arbitrary Display
        // implementations or expose application data on screen.
        let source = |title: &[u8], location: Option<&core::panic::Location<'_>>| {
            draw(1, 0, title);
            draw(2, 0, b"                        ");
            draw(3, 0, b"                        ");
            if let Some(loc) = location {
                let file = loc.file().as_bytes();
                draw(2, 0, &file[file.len().saturating_sub(24)..]);
                let mut line = *b"LINE 0000000000";
                let mut n = loc.line();
                for digit in line[5..].iter_mut().rev() {
                    *digit += (n % 10) as u8;
                    n /= 10;
                }
                draw(3, 0, &line);
            }
            draw(4, 0, b"LAST EXCEPTION          ");
            5
        };
        let mut syndrome = (b"ESR  ", esr);
        let mut detail = Some((b"FAR  ", far));
        let first = match reason {
            Failure::Panic(loc) => source(b"KERNEL PANIC            ", loc),
            Failure::Check(loc) => source(b"KERNEL FAULT            ", Some(loc)),
            Failure::Vector(slot, intid) => {
                // IRQ/FIQ do not write ESR or FAR. Only our two GIC
                // handlers have already acknowledged an interrupt.
                if matches!(slot & 3, 1 | 2) {
                    let status: u64;
                    unsafe { asm!("mrs {}, spsr_el1", out(reg) status); }
                    syndrome = (b"SPSR ", status);
                    detail = matches!(slot, 5 | 9).then_some((b"INTID", intid));
                }
                let mut title = *b"KERNEL VECTOR 00        ";
                title[14] += slot / 10;
                title[15] += slot % 10;
                let kind = [b"SYNC   ", b"IRQ    ", b"FIQ    ", b"SERROR "][usize::from(slot & 3)];
                title[17..].copy_from_slice(kind);
                draw(1, 0, &title);
                2
            }
        };
        let registers = [Some((b"MPIDR", cpu)), Some(syndrome), Some((b"ELR  ", pc)), detail];
        for (row, register) in registers.into_iter().enumerate() {
            let Some((name, value)) = register else {
                draw(row + first, 0, b"                        ");
                continue;
            };
            let mut line = [b' '; 24];
            line[..5].copy_from_slice(name);
            for (i, digit) in line[6..22].iter_mut().rev().enumerate() {
                *digit = b"0123456789ABCDEF"[((value >> (4 * i)) & 15) as usize];
            }
            draw(row + first, 0, &line);
        }
    }
    halt()
}
// The probe runs before the first syscall, while the monitor is blocked.
// Do not replay an accepted slice or resume with a possibly live worker.
pub unsafe fn handoff_fault(cpu: usize, stage: u32) -> ! {
    let mut line = *b"CPU 0 STAGE 0 RESET";
    line[4] += cpu as u8;
    line[12] += stage as u8;
    draw(1, 0, &line);
    let start = crate::micros();
    // ROUND_ACTIVE is still set. Enter the dedicated monitor on CPU 0,
    // leaving the possibly live worker stacks and mailboxes untouched.
    extern "C" { static monitor_sp: u8; }
    let mut report = crate::Frame {
        sp: &raw const monitor_sp as u64, pc: 0x40500010, ..crate::Frame::EMPTY
    };
    report.x[0] = cpu as u64;
    report.x[1] = stage as u64;
    report.x[2] = crate::psci::affinity(cpu) as u64;
    crate::handoff::round_enter(&raw mut report);
    while crate::micros().wrapping_sub(start) < 5_000_000 { core::hint::spin_loop(); }
    // Normal reset, without changing the bootloader reason or slot.
    crate::psci::call(0x84000009, 0, 0, 0);
    crate::fault()
}

pub fn ipc_ok() {
    draw(1, 0, b"EL0 IPC 41 -> 42 OK");
}

// Only the loader-owned restart reason. Never modify download-mode flags.
pub unsafe fn bootloader() {
    if !CAN_RESET {
        return;
    }
    let reason = 0x0c12565c as *mut u32;
    let old = reason.read_volatile();
    reason.write_volatile(0x77665500);
    asm!("dsb sy");
    if reason.read_volatile() == 0x77665500 {
        // PSCI SYSTEM_RESET2 architectural warm reset, then SYSTEM_RESET
        // only if firmware returns (e.g. PSCI 1.0).
        for call in [0xc4000012u64, 0x84000009] {
            asm!("smc #0", inout("x0") call=>_,inout("x1") 0u64=>_,inout("x2") 0u64=>_,inout("x3") 0u64=>_,clobber_abi("C"));
        }
    }
    reason.write_volatile(old);
    asm!("dsb sy");
}
