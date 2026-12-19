//! Early per-CPU bring-up with the MMU off. No scheduler state is shared.
//! A secondary must take three local timer IRQs before reporting success.
use core::{arch::{asm, global_asm}, ptr::write_volatile};
use crate::gic::{read, PPI};
use core::sync::atomic::{AtomicU64, Ordering};
use dcpu32_arm64::topology::{self, Board};

use crate::psci::{self, BOARD};

#[repr(align(64))]
struct ResultSlot(AtomicU64);
static RESULTS: [ResultSlot; 8] = [const { ResultSlot(AtomicU64::new(0)) }; 8];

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

// EL1h vector. Only the local virtual timer is enabled during this interval.
// Stop the level source before EOI. Spurious IDs require no EOI.
.global local_irq
local_irq:
    stp x0, x1, [sp, #-16]!
    mrs x0, ICC_IAR1_EL1
    cmp x0, #1020
    b.hs 3f
    cmp x0, #{ppi}
    b.ne 2f
    msr cntv_ctl_el0, xzr
    isb
    msr ICC_EOIR1_EL1, x0
3:  ldp x0, x1, [sp], #16
    eret
2:  msr ICC_EOIR1_EL1, x0
    mrs x1, spsr_el1
    orr x1, x1, #0x80
    msr spsr_el1, x1
    b 3b
// EL0 timer yields the interrupted PC, never the stale synchronous ESR.
// Only a running test round can return to the saved EL1 stack.
.global user_irq
user_irq:
    sub sp, sp, #272
    stp x0, x1, [sp]
    mrs x0, ICC_IAR1_EL1
    cmp x0, #1020
    b.hs 4f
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
"#, ppi = const PPI);

unsafe fn write(base: usize, offset: usize, value: u32) {
    write_volatile((base + offset) as *mut u32, value)
}
unsafe fn now() -> u64 {
    let v;
    asm!("isb", "mrs {}, cntvct_el0", out(reg) v);
    v
}
unsafe fn wait(mut ready: impl FnMut() -> bool) -> bool {
    let hz: u64;
    asm!("mrs {}, cntfrq_el0", out(reg) hz);
    let start = now();
    while !ready() {
        if now().wrapping_sub(start) >= hz { return false; }
        core::hint::spin_loop();
    }
    true
}

pub unsafe fn enable_timer(cpu: usize) -> Option<usize> {
    let mpidr: u64;
    asm!("mrs {}, mpidr_el1", out(reg) mpidr);
    let id = BOARD.affinity(cpu);
    if mpidr & 0xff00ffffff != id { return None; }
    let r = crate::gic::redistributor(cpu)?;
    write(r, 0x14, read(r, 0x14) & !2);
    if !wait(|| read(r, 0x14) & 4 == 0) { return None; }
    let sgi = r + 0x10000;
    let bit = 1 << PPI;
    if read(sgi, 0x100) != 0 { return None; }
    write(sgi, 0x80, read(sgi, 0x80) | bit);
    write_volatile((sgi + 0x400 + PPI as usize) as *mut u8, 0x80);
    write(sgi, 0x280, bit);
    write(sgi, 0x100, bit);
    asm!("dsb sy", "msr ICC_SRE_EL1, {one}", "isb",
         "msr ICC_CTLR_EL1, xzr", "msr ICC_PMR_EL1, {pmr}",
         "msr ICC_IGRPEN1_EL1, {one}", "isb",
         one = in(reg) 1u64, pmr = in(reg) 0xffu64);
    Some(sgi)
}

pub unsafe fn disable_timer(sgi: usize) {
    asm!("msr cntv_ctl_el0, xzr", "isb");
    write(sgi, 0x180, 1 << PPI);
    asm!("msr ICC_IGRPEN1_EL1, xzr", "dsb sy", "isb");
}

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
