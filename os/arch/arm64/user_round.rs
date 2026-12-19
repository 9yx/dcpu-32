//! QEMU only. Exercise EL0 migration with one translation tree per CPU.
//! CPU 0 owns Kernel. Each worker touches only its assigned ARM64 frame.
//! The normal trap and restore paths save the full register set.
use super::{Frame, KERNEL};
use crate::mmu::{self, Tables, PAGE, RAM, USER, RO, XN, PXN, UXN};
use core::arch::{asm, global_asm};
use core::sync::atomic::{AtomicU64, Ordering};
use super::handoff::{ROUND_ACTIVE, round_enter};

static TLS: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
#[repr(C, align(4096))]
struct Barrier([AtomicU64; 8]);
static ARRIVED: Barrier = Barrier([const { AtomicU64::new(0) }; 8]);
const MARKER: usize = (PAGE - (dcpu32_os_abi::THREAD_CONTROL_BYTES
    + dcpu32_os_abi::ENTRY_ARGUMENT_HOME_BYTES) as usize) / 8;
const STACK: usize = 0x41000000;
const SHARED: usize = STACK + PAGE;
#[repr(C, align(4096))]
struct Stack([u64; PAGE / 8]);
static mut STACKS: [Stack; 8] = [const { Stack([0; PAGE / 8]) }; 8];
static mut TREES: [Tables<11>; 8] = [const { Tables::empty() }; 8];
const BLANK: Frame = Frame { x: [0; 31], sp: 0, pc: 0, pstate: 0x3c0 };
static mut LANES: [Frame; 8] = [BLANK; 8];

global_asm!(r#"
    .section .fixture, "ax"
    .global round_client
round_client:
    mov x0, #0
4:  mrs x8, tpidr_el0
    sub x9, x8, x14
    msr tpidr_el0, x9
    ldr x11, [sp]
    cmp x11, x19
    b.ne 3f
    .global denied_read
denied_read:
    ldr x12, [x10]
    .global denied_write
denied_write:
    str xzr, [x13]
    // Every CPU must actually enter EL0 before any can yield successfully.
    add x4, x2, x1, lsl #3
    mov x5, #1
    stlr x5, [x4]
    mov x6, #0x1000000
    mov x7, x3
2:  subs x6, x6, #1
    b.eq 3f
    sub x4, x7, #1
    add x4, x2, x4, lsl #3
    ldar x5, [x4]
    cbz x5, 2b
    subs x7, x7, #1
    b.ne 2b
    add x0, x0, #1
    add x19, x19, #3
    str x19, [sp]
    svc #7
    b 4b
3:  svc #8
    .text
"#);

pub fn active() -> bool {
    ROUND_ACTIVE.load(Ordering::Acquire) != 0
}

// Called only between batches with every secondary offline and MMU off.
unsafe fn prepare(cpu: usize, root: usize) {
    extern "C" { static text_end: u8; static kernel_sp: u8; }
    let text = &raw const text_end as usize;
    let end = &raw const kernel_sp as usize;
    assert!(end <= STACK);
    let tables = &mut TREES[cpu];
    tables.0.fill([0; 512]);
    let mut next = 1;
    tables.map(&mut next, 0x40080000, text, RAM | RO | UXN);
    tables.map(&mut next, text, 0x404ff000, RAM | XN);
    tables.map(&mut next, 0x404ff000, 0x40500000, RAM | USER | RO | PXN);
    tables.map(&mut next, 0x40500000, end, RAM | XN);
    tables.map_range(&mut next, STACK, SHARED, &raw const STACKS[root] as usize, RAM | USER | XN);
    tables.map_range(&mut next, SHARED, SHARED + PAGE, &raw const ARRIVED as usize, RAM | USER | XN);
}

pub unsafe fn enter(cpu: usize) -> bool {
    let original: u64;
    let tp: u64;
    asm!("mrs {}, tpidr_el0", "msr tpidr_el0, {}", out(reg) original,
         in(reg) TLS[cpu].load(Ordering::Acquire));
    extern "C" { fn denied_read(); fn denied_write(); }
    let lane = (&raw mut LANES).cast::<Frame>().add(cpu);
    let (control, tcr, mair, ttbr): (u64, u64, u64, u64);
    asm!("mrs {}, sctlr_el1", "mrs {}, tcr_el1", "mrs {}, mair_el1", "mrs {}, ttbr0_el1",
         out(reg) control, out(reg) tcr, out(reg) mair, out(reg) ttbr);
    mmu::enable(&raw const TREES[cpu] as usize, false);
    // Resume only from the two deliberate L3 permission faults. Validate
    // both the faulting instruction and the actual address on each CPU.
    let denied = [
        (denied_read as *const () as u64, (*lane).x[10], 0x9200000f),
        (denied_write as *const () as u64, (*lane).x[13], 0x9200004f),
    ].into_iter().all(|(pc, address, expected)| {
        let abort = round_enter(lane);
        let far: u64;
        asm!("mrs {}, far_el1", out(reg) far);
        if abort != expected || (*lane).pc != pc || far != address { return false; }
        (*lane).pc += 4;
        true
    });
    let esr = if denied { round_enter(lane) } else { 0 };
    asm!("dsb sy", "msr sctlr_el1, {}", "isb", "tlbi vmalle1", "dsb sy", "isb",
         "msr tcr_el1, {}", "msr mair_el1, {}", "msr ttbr0_el1, {}", "isb",
         in(reg) control, in(reg) tcr, in(reg) mair, in(reg) ttbr);
    asm!("mrs {}, tpidr_el0", "msr tpidr_el0, {}", out(reg) tp, in(reg) original);
    TLS[cpu].store(tp, Ordering::Release);
    esr == (0x15 << 26 | 1 << 25 | 7)
}

pub unsafe fn check(count: usize) -> bool {
    extern "C" { fn round_client(); }
    let pc = round_client as *const () as u32;
    let entries: [_; 8] = core::array::from_fn(|i| [i as u32, pc, SHARED as u32]);
    // Exercise the same cold handoff used after publication on Lenovo.
    for cpu in 1..count {
        prepare(cpu, cpu);
        let ttbr = (&raw const TREES[cpu] as u64) | ((cpu as u64) << 48);
        use super::handoff::{fixture, translate, probe, Mapping};
        let sp = STACK + MARKER * 8;
        let marker = &raw mut STACKS[cpu].0[MARKER];
        marker.write_volatile(0x1234);
        let good = Mapping { text: fixture(), stack: (sp, marker as usize) };
        let bad = Mapping { stack: (sp, marker as usize + PAGE), ..good };
        if probe(cpu, ttbr, bad, marker) != 9
            || translate(cpu, ttbr, good.text, good.stack) != 0
            || probe(cpu, ttbr, good, marker) != 0
            || marker.read_volatile() != 0x1234 { return false; }
    }
    if count >= 4 {
        let cpus = [1, count - 1];
        let roots = cpus.map(|i| (&raw const TREES[i] as u64) | ((i as u64) << 48));
        let markers = cpus.map(|i| &raw mut STACKS[i].0[MARKER]);
        let sp = STACK + MARKER * 8;
        for flag in &ARRIVED.0[..2] { flag.store(0, Ordering::Release); }
        if super::handoff::pair(cpus, [roots[0]; 2], sp, SHARED, markers) != 1
            || super::handoff::pair(cpus, roots, sp, SHARED, [markers[0], markers[0].add(1)]) != 24
            || ARRIVED.0[0].load(Ordering::Acquire) != 0
            || super::handoff::pair(cpus, roots, sp, SHARED, markers) != 0
            || markers.iter().any(|p| p.read_volatile() != 0x1234) { return false; }
    }
    let kernel = &mut *(&raw mut KERNEL);
    kernel.start(&entries[..count], 0);
    let mut saved = [BLANK; 8];
    for (i, f) in saved.iter_mut().enumerate() {
        f.x[19] = 100 * i as u64 + 1;
        STACKS[i].0[MARKER] = f.x[19];
    }
    for pass in 0..3 {
        let n = kernel.cooperative_round::<8>(|_, _, _| Err(14), |contexts| {
            if contexts.len() != count { return false; }
            for (cpu, ctx) in contexts.iter().enumerate() {
                let root = ctx.root as usize;
                if root != (cpu + pass) % count { return false; }
                let mut f = saved[root];
                f.pc = ctx.pc.into();
                f.sp = ctx.regs[15].into();
                TLS[cpu].store(ctx.regs[13].into(), Ordering::Relaxed);
                f.x[0] = ctx.regs[0].into();
                f.x[1] = cpu as u64;
                prepare(cpu, root);
                f.x[2] = SHARED as u64;
                f.x[10] = &raw const STACKS[(root + 1) % count] as u64;
                f.x[3] = count as u64;
                f.x[13] = pc as u64;
                f.x[14] = (root as u64 + 1) * 16;
                LANES[cpu] = f;
                ARRIVED.0[cpu].store(0, Ordering::Relaxed);
            }
            ROUND_ACTIVE.store(1, Ordering::Release);
            let result = crate::smp::test(count);
            ROUND_ACTIVE.store(0, Ordering::Release);
            if result[2] != 0 { return false; }
            for (cpu, ctx) in contexts.iter_mut().enumerate() {
                let f = LANES[cpu];
                let root = ctx.root as usize;
                let tp = TLS[cpu].load(Ordering::Acquire);
                if f.x[0] != pass as u64 + 1 || f.x[19] != saved[root].x[19] + 3
                    || STACKS[root].0[MARKER] != f.x[19]
                    || f.sp != u64::from(ctx.regs[15]) || f.x[8] != u64::from(ctx.regs[13])
                    || tp != f.x[8] - (root as u64 + 1) * 16 || f.pstate & 15 != 0
                    || f.pc <= pc as u64 || f.pc >= pc as u64 + 128 { return false; }
                saved[root] = f;
                ctx.pc = f.pc as u32;
                ctx.regs[13] = tp as u32;
                ctx.regs[0] = f.x[0] as u32;
            }
            true
        });
        if n != Some(count) { return false; }
    }
    true
}
