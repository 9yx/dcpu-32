//! Physical GICv3 discovery on a topology-checked CPU before MMU enable.
use crate::psci::BOARD;
use core::{arch::{asm, global_asm}, ptr::{read_volatile, write_volatile}};
use dcpu32_arm64::topology::Board;

#[no_mangle]
#[link_section = ".cpu_mail"]
static LAST_IRQ: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

global_asm!(r#"
    .text
// EL1h vector. Only the local virtual timer is enabled during this interval.
// Stop the level source before EOI. Spurious IDs require no EOI.
.global local_irq
local_irq:
    stp x0, x1, [sp, #-16]!
    mrs x0, ICC_IAR1_EL1
    ldr x1, =ROUND_ACTIVE
    ldar w1, [x1]
    cmp w1, #{once}
    .if {test}
    b.ne 1f
    .else
    b.ne fault
    .endif
    ldr x1, =LAST_IRQ
    str w0, [x1]
1:  cmp x0, #1020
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
    .ltorg
"#, ppi = const PPI, once = const crate::handoff::IRQ_ONCE, test = const cfg!(feature = "irq-test") as usize);

pub const PPI: u32 = if matches!(BOARD, Board::Virt) { 27 } else { 19 };

pub unsafe fn read(base: usize, offset: usize) -> u32 {
    read_volatile((base + offset) as *const u32)
}

pub unsafe fn write(base: usize, offset: usize, value: u32) {
    write_volatile((base + offset) as *mut u32, value)
}
pub unsafe fn wait(mut ready: impl FnMut() -> bool) -> bool {
    let hz: u64;
    asm!("mrs {}, cntfrq_el0", out(reg) hz);
    let start = counter();
    while !ready() {
        if counter().wrapping_sub(start) >= hz { return false; }
        core::hint::spin_loop();
    }
    true
}

pub unsafe fn enable_timer(cpu: usize) -> Option<usize> {
    let mpidr: u64;
    asm!("mrs {}, mpidr_el1", out(reg) mpidr);
    let id = BOARD.affinity(cpu);
    if mpidr & 0xff00ffffff != id { return None; }
    let r = redistributor(cpu)?;
    write(r, 0x14, read(r, 0x14) & !2);
    if !wait(|| read(r, 0x14) & 4 == 0) { return None; }
    let sgi = r + 0x10000;
    let bit = 1 << PPI;
    if read(sgi, 0x100) != 0 { return None; }
    let mut sre: u64;
    asm!("mrs {}, ICC_SRE_EL1", out(reg) sre);
    if sre & 1 == 0 {
        asm!("msr ICC_SRE_EL1, {0}", "isb", "mrs {0}, ICC_SRE_EL1", inout(reg) sre | 1 => sre, options(nostack));
        if sre & 1 == 0 { return None; }
    }
    write(sgi, 0x80, read(sgi, 0x80) | bit);
    write_volatile((sgi + 0x400 + PPI as usize) as *mut u8, 0x80);
    write(sgi, 0x280, bit);
    write(sgi, 0x100, bit);
    let control: u64;
    asm!("mrs {}, ICC_CTLR_EL1", out(reg) control);
    asm!("dsb sy", "msr ICC_CTLR_EL1, {ctl}", "isb", "msr ICC_PMR_EL1, {pmr}",
         "msr ICC_IGRPEN1_EL1, {one}", "isb",
         ctl = in(reg) control & !2, one = in(reg) 1u64, pmr = in(reg) 0xffu64);
    Some(sgi)
}

pub unsafe fn disable_timer(sgi: usize) {
    asm!("msr cntv_ctl_el0, xzr", "isb");
    write(sgi, 0x180, 1 << PPI);
    asm!("msr ICC_IGRPEN1_EL1, xzr", "dsb sy", "isb");
}

pub unsafe fn redistributor(cpu: usize) -> Option<usize> {
    let (_, base, span) = BOARD.gic();
    let mut r = base;
    while r + 0x20000 <= base + span {
        let typer = read(r, 8);
        if read(r, 12) == BOARD.affinity(cpu) as u32 { return Some(r); }
        if typer & 16 != 0 { break; }
        r += if typer & 2 != 0 { 0x40000 } else { 0x20000 };
    }
    None
}

pub unsafe fn snapshot(cpu: usize) -> [u32; 8] {
    let (freq, timer, features): (u64, u64, u64);
    asm!("mrs {}, cntfrq_el0", "mrs {}, cntv_ctl_el0", "mrs {}, id_aa64pfr0_el1",
         out(reg) freq, out(reg) timer, out(reg) features);
    let timer = if timer & 1 == 0 { timer & 3 } else { timer & 7 };
    let mut info = [PPI, freq as u32, read(BOARD.gic().0, 0), u32::MAX,
                    u32::MAX, u32::MAX, timer as u32, (features >> 24) as u32 & 15];
    if let Some(r) = redistributor(cpu) {
        info[3] = read(r, 12);
        info[4] = read(r, 0x14);
        if info[4] & 6 == 0 { info[5] = read(r + 0x10000, 0x100); }
    }
    info
}

unsafe fn counter() -> u64 {
    let value;
    asm!("isb", "mrs {}, cntvct_el0", out(reg) value);
    value
}

unsafe fn timer_state() -> (u64, u64) {
    let (control, compare);
    asm!("isb", "mrs {}, cntv_ctl_el0", "mrs {}, cntv_cval_el0", out(reg) control, out(reg) compare);
    (control, compare)
}

/// Cold CPU only. Test the timer condition while keeping its output masked.
/// Never change distributor or redistributor state.
pub unsafe fn timer_test() -> [u32; 8] {
    let d = BOARD.gic().0;
    let pidr = read(d, 0xffe8);
    let typer = read(d, 4);
    let mut out = [1, 0, 0, 0, pidr, typer, 0, 0];
    if !matches!((pidr >> 4) & 15, 3 | 4) { return out; }
    // Exclude the banked SGI/PPI word and the reserved IDs 1020..1023.
    for word in 1..=(typer & 31) as usize {
        let valid = if word == 31 { 0x0fff_ffff } else { u32::MAX };
        out[6] += (read(d, 0x100 + word * 4) & valid).count_ones();
        out[7] += (read(d, 0x300 + word * 4) & valid).count_ones();
    }
    let hz: u64;
    asm!("mrs {}, cntfrq_el0", out(reg) hz);
    let (ctl, cval) = timer_state();
    if hz < 1000 || ctl & 1 != 0 { out[0] = 2; return out; }
    let ticks = hz / 1000;
    let start = counter();
    asm!("msr cntv_cval_el0, {}", "msr cntv_ctl_el0, {}", "isb",
         in(reg) start.wrapping_add(ticks), in(reg) 3u64);
    let mut elapsed = 0;
    let mut state = 0;
    for _ in 0..1_000_000 {
        state = timer_state().0 & 7;
        elapsed = counter().wrapping_sub(start);
        if state != 3 || elapsed >= ticks * 20 { break; }
    }
    // ISTATUS is unspecified while disabled. Restore only writable bits.
    asm!("msr cntv_ctl_el0, xzr", "isb", "msr cntv_cval_el0, {}", "msr cntv_ctl_el0, {}",
         "isb", in(reg) cval, in(reg) ctl & 3);
    let (after, restored) = timer_state();
    out[0] = if restored != cval || after & 3 != ctl & 3 { 4 }
        else if state != 7 || elapsed < ticks || elapsed >= ticks * 20 { 3 }
        else { 0 };
    out[1] = ticks as u32;
    out[2] = elapsed as u32;
    out[3] = state as u32;
    out
}

/// One cold CPU, no other workers, EL1 interrupts masked on the boot CPU.
/// ARE is a one-way transition. Disable forwarding after the experiment
/// without ever writing ARE back to zero.
pub unsafe fn irq_once(cpu: usize) -> [u32; 8] {
    use core::sync::atomic::Ordering;
    extern "C" { static vectors: u8; }
    let d = BOARD.gic().0;
    let info = snapshot(cpu);
    let ctl = info[2];
    let mut result = [1, ctl, ctl, u32::MAX, 0, 0, 0, ctl];
    if cpu != 1 || ctl & 0x80000007 != 0 || info[3] != 1 || info[7] == 0
        || info[6] & 1 != 0 { return result; }
    let check = timer_test();
    if check[0] != 0 || check[6] != 0 || check[7] != 0 { return result; }
    if BOARD == Board::Lenovo && (ctl != 0 || info[1] != 19_200_000
        || info[4] != 0 || info[5] != 0 || check[4] != 0x3b || check[5] != 0x7904f4) {
        return result;
    }
    let Some(r) = redistributor(cpu) else { return result; };
    let sgi = r + 0x10000;
    let bit = 1 << PPI;
    let (old_ctl, old_cval) = timer_state();
    asm!("msr vbar_el1, {}", "isb", in(reg) &raw const vectors);
    LAST_IRQ.store(u32::MAX, Ordering::Release);
    let routed = ctl | 0x10;
    write(d, 0, routed);
    asm!("dsb sy");
    if !wait(|| read(d, 0) & 0x80000000 == 0) || read(d, 0) != routed {
        result[0] = 2;
        result[7] = read(d, 0);
        return result;
    }
    let group = read(sgi, 0x80);
    let priority = (sgi + 0x400 + PPI as usize) as *mut u8;
    let saved_priority = read_volatile(priority);
    result[0] = 3;
    if read(sgi, 0x100) != 0 || (read(sgi, 0x200) | read(sgi, 0x300)) & bit != 0
        || enable_timer(cpu).is_none() {
        result[7] = read(d, 0);
        return result;
    }
    result[5] = read(sgi, 0x100);
    if result[5] == bit {
        write(d, 0, routed | 2);
        asm!("dsb sy", "isb");
        result[2] = read(d, 0);
        if result[2] == routed | 2 {
            let ticks = u64::from(check[1]);
            let start = counter();
            asm!("msr cntv_tval_el0, {}", "msr cntv_ctl_el0, {}", "isb", "msr daifclr, #2",
                 in(reg) ticks, in(reg) 1u64);
            while timer_state().0 & 1 != 0 && counter().wrapping_sub(start) < ticks * 50 {
                core::hint::spin_loop();
            }
            asm!("msr daifset, #2", "isb");
            let elapsed = counter().wrapping_sub(start);
            result[3] = LAST_IRQ.load(Ordering::Acquire);
            result[4] = elapsed as u32;
            result[6] = timer_state().0 as u32 & 3;
            result[0] = if result[3] == PPI && result[6] == 0
                && (ticks..ticks * 50).contains(&elapsed) { 0 } else { 5 };
        } else { result[0] = 4; }
    }
    disable_timer(sgi);
    write(d, 0, routed);
    asm!("dsb sy");
    let idle = wait(|| read(d, 0) & 0x80000000 == 0 && read(r, 0) & 8 == 0);
    write(sgi, 0x280, bit);
    write_volatile(priority, saved_priority);
    write(sgi, 0x80, group);
    asm!("msr cntv_cval_el0, {}", "msr cntv_ctl_el0, {}", "dsb sy", "isb",
         in(reg) old_cval, in(reg) old_ctl & 3);
    result[7] = read(d, 0);
    let (ctl_after, cval_after) = timer_state();
    if !idle || result[7] != routed || read(sgi, 0x100) != 0
        || (read(sgi, 0x300) | read(sgi, 0x200)) & bit != 0
        || read(sgi, 0x80) != group || read_volatile(priority) != saved_priority
        || ctl_after & 3 != old_ctl & 3 || cval_after != old_cval {
        result[0] = 6;
    }
    result
}
