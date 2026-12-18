//! PSCI calls shared by the interrupt test and the live board monitor.
use core::arch::{asm, global_asm};
use core::sync::atomic::{AtomicU64, Ordering};
use dcpu32_arm64::topology::Board;

#[cfg(feature = "tb128fu")]
pub const BOARD: Board = Board::Lenovo;
#[cfg(not(feature = "tb128fu"))]
pub const BOARD: Board = Board::Virt;

pub unsafe fn call(function: u64, target: u64, entry: u64, context: u64) -> i64 {
    let rc;
    macro_rules! invoke {
        ($op:literal) => {
            asm!($op, inlateout("x0") function => rc, in("x1") target,
                 in("x2") entry, in("x3") context, clobber_abi("C"))
        }
    }
    match BOARD {
        Board::Virt => invoke!("hvc #0"),
        Board::Lenovo => invoke!("smc #0"),
    }
    rc
}

pub unsafe fn affinity(cpu: usize) -> i64 {
    call(0xc4000004, BOARD.affinity(cpu), 0, 0)
}

// One dedicated, EL1-only non-cacheable page. No EL0 pointers, stacks,
// page tables or scheduler state are accessed by the cold secondary.
#[link_section = ".cpu_mail"]
static MAIL: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];

macro_rules! probe_entry {
    ($conduit:literal) => {
        global_asm!(concat!(r#"
            .text
            .balign 16
            .global probe_secondary
        probe_secondary:
            msr daifset, #15
            mrs x1, midr_el1
            mrs x2, mpidr_el1
            bfi x1, x2, #32, #16
            str x1, [x0]
            dsb sy
            mov x0, #0x84000000
            add x0, x0, #2
            mov x1, xzr
            mov x2, xzr
            mov x3, xzr
            "#, $conduit, r#"
        1:  wfe
            b 1b
        "#));
    }
}
#[cfg(feature = "tb128fu")]
probe_entry!("smc #0");
#[cfg(not(feature = "tb128fu"))]
probe_entry!("hvc #0");

pub unsafe fn states(count: usize) -> [u32; 8] {
    core::array::from_fn(|cpu| {
        if cpu < count { affinity(cpu) as u32 } else { u32::MAX }
    })
}

/// Only an explicit diagnostic may wake an offline CPU. Abort on the first
/// unexpected state. Always verify CPU_OFF before reusing a mailbox.
pub unsafe fn probe(count: usize) -> [u32; 8] {
    extern "C" { fn probe_secondary(); }
    let mut result = [u32::MAX; 8];
    let (here, midr): (u64, u64);
    asm!("mrs {}, mpidr_el1", "mrs {}, midr_el1", out(reg) here, out(reg) midr);
    if count == 0 || count > 8 || here & 0xff00ffffff != 0 || affinity(0) != 0 {
        return result;
    }
    result[0] = midr as u32;
    for cpu in 1..count {
        if affinity(cpu) != 1 { result[cpu] = 0xfffffffe; break; }
        let slot = &MAIL[cpu];
        slot.store(0, Ordering::Relaxed);
        asm!("dsb sy");
        let rc = call(0xc4000003, BOARD.affinity(cpu),
            probe_secondary as *const () as u64, slot.as_ptr() as u64);
        if rc != 0 { result[cpu] = rc as u32; break; }
        let start = crate::micros();
        loop {
            let msg = slot.load(Ordering::Acquire);
            if msg != 0 && affinity(cpu) == 1 {
                if msg >> 32 != BOARD.affinity(cpu) { result[cpu] = 0xfffffffc; return result; }
                result[cpu] = msg as u32;
                break;
            }
            if crate::micros().wrapping_sub(start) >= 500_000 {
                result[cpu] = 0xfffffffd;
                return result;
            }
            core::hint::spin_loop();
        }
    }
    result
}
