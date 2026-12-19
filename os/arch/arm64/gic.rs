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
    let mut info = [PPI, freq as u32, read(BOARD.gic().0, 0), u32::MAX,
                    u32::MAX, u32::MAX, timer as u32, (features >> 24) as u32 & 15];
    if let Some(r) = redistributor(cpu) {
        info[3] = read(r, 12);
        info[4] = read(r, 0x14);
        if info[4] & 6 == 0 { info[5] = read(r + 0x10000, 0x100); }
    }
    info
}
