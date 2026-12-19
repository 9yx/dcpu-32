//! Early per-CPU bring-up with the MMU off. No scheduler state is shared.
//! A secondary must take three local timer IRQs before reporting success.
use core::arch::{asm, global_asm};
use crate::gic::{read, write, wait, enable_timer, disable_timer, PPI};
use core::sync::atomic::{AtomicU64, Ordering};
use dcpu32_arm64::topology::{self, Board};

use crate::psci::{self, BOARD};

#[repr(align(64))]
struct ResultSlot(AtomicU64);
static RESULTS: [ResultSlot; 8] = [const { ResultSlot(AtomicU64::new(0)) }; 8];

// QEMU virt has one affinity group with Aff0 equal to the CPU index.
pub const RESCHEDULE: u32 = 1;

pub unsafe fn enable_reschedule(sgi: usize) {
    let bit = 1 << RESCHEDULE;
    write(sgi, 0x80, read(sgi, 0x80) | bit);
    core::ptr::write_volatile((sgi + 0x400 + RESCHEDULE as usize) as *mut u8, 0x80);
    write(sgi, 0x280, bit);
    write(sgi, 0x100, bit);
    asm!("dsb sy", "isb");
}

pub unsafe fn reschedule(active: u32) {
    let targets = active & 0xfe; // exclude the coordinator and absent CPUs
    if targets == 0 { return; }
    asm!("dsb ishst", "msr ICC_SGI1R_EL1, {}", "isb",
         in(reg) (u64::from(RESCHEDULE) << 24) | u64::from(targets));
}

global_asm!(r#"
.section .text
.balign 16
.global secondary
secondary:
    msr daifset, #15
    cmp x0, #8
    b.hs 1f
    cbz x0, 1f
    msr spsel, #1
    ldr x1, =secondary_stacks
    add x1, x1, x0, lsl #14
    mov sp, x1
    adr x1, vectors
    msr vbar_el1, x1
    isb
    bl secondary_main
1:  wfe
    b 1b

// An EL0 timer or reschedule IPI yields the interrupted PC, never the stale synchronous ESR.
// Only a running test round can return to the saved EL1 stack.
.global user_irq
user_irq:
    sub sp, sp, #272
    stp x0, x1, [sp]
    mrs x0, ICC_IAR1_EL1
    cmp x0, #1020
    b.hs 4f
    cmp x0, #{ipi}
    b.eq 6f
    cmp x0, #{ppi}
    b.ne 5f
    msr cntv_ctl_el0, xzr
    isb
    msr ICC_EOIR1_EL1, x0
    ldr x0, =ROUND_ACTIVE
    ldar w0, [x0]
    cbz w0, fault
    mov x1, #-1
    b save_el0
6:  msr ICC_EOIR1_EL1, x0
    ldr x0, =ROUND_ACTIVE
    ldar w0, [x0]
    cmp w0, #{round}
    b.ne fault
    mov x1, #-2
    b save_el0
5:  msr ICC_EOIR1_EL1, x0
    b fault
4:  ldp x0, x1, [sp]
    add sp, sp, #272
    eret
.ltorg
.section .bss
.balign 64
secondary_stacks:
    .skip 7 * 16384
.text
"#, ppi = const PPI, ipi = const RESCHEDULE, round = const crate::user_round::IPI_ROUND);

unsafe fn timer_test(cpu: usize) -> bool {
    let Some(sgi) = enable_timer(cpu) else { return false; };
    let mut ok = true;
    for _ in 0..3 {
        asm!("msr cntv_tval_el0, {}", "msr cntv_ctl_el0, {}", "isb", "msr daifclr, #2",
             in(reg) 20000u64, in(reg) 1u64);
        ok = wait(|| {
            let ctl: u64;
            asm!("mrs {}, cntv_ctl_el0", out(reg) ctl);
            ctl & 1 == 0
        });
        asm!("msr daifset, #2", "msr cntv_ctl_el0, xzr", "isb");
        if !ok { break; }
    }
    disable_timer(sgi);
    ok
}

#[no_mangle]
unsafe extern "C" fn secondary_main(cpu: usize) {
    let result = if timer_test(cpu) { 1 } else { 2 };
    RESULTS[cpu].0.store(result, Ordering::Release);
    asm!("dsb sy", "sev");
    psci::call(0x84000002, 0, 0, 0);
}

pub unsafe fn run(data: &[u8]) -> Option<usize> {
    extern "C" { fn secondary(); }
    let count = topology::detect(data, BOARD)?;
    let (dist, _, _) = BOARD.gic();
    let ctl = read(dist, 0);
    // Only the emulated board starts with an unconfigured distributor.
    if BOARD == Board::Virt {
        if count > 1 {
            let first = crate::handoff::irq_once(count);
            if first[0] != 0 || first[3] != PPI || first[7] != ctl | 0x10
                || crate::handoff::irq_once(count) != [u32::MAX; 8] { return None; }
        }
        write(dist, 0, ctl | 0x12);
    } else if ctl & 0x12 != 0x12 { return None; }
    if !wait(|| read(dist, 0) >> 31 == 0) { return None; }
    asm!("dsb sy");
    for cpu in 1..count {
        if psci::call(0xc4000003, BOARD.affinity(cpu), secondary as *const () as u64, cpu as u64) != 0 {
            return None;
        }
    }
    if !timer_test(0) { return None; }
    for cpu in 1..count {
        if !wait(|| RESULTS[cpu].0.load(Ordering::Acquire) != 0)
            || RESULTS[cpu].0.load(Ordering::Acquire) != 1
            || !wait(|| psci::affinity(cpu) == 1) {
            return None;
        }
    }
    Some(count)
}
