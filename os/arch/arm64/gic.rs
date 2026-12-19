//! Physical GICv3 discovery on a topology-checked CPU before MMU enable.
use crate::psci::BOARD;
use core::{arch::asm, ptr::read_volatile};
use dcpu32_arm64::topology::Board;

pub const PPI: u32 = if matches!(BOARD, Board::Virt) { 27 } else { 19 };

pub unsafe fn read(base: usize, offset: usize) -> u32 {
    read_volatile((base + offset) as *const u32)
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
