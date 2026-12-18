//! QEMU only. Run trusted, stackless EL0 tasks with translation disabled.
//! CPU 0 owns Kernel. Each worker touches only its assigned ARM64 frame.
//! The normal trap and restore paths save the full register set.
use super::{Frame, KERNEL};
use core::arch::{asm, global_asm};
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

#[no_mangle]
static ROUND_ACTIVE: AtomicU32 = AtomicU32::new(0);
static TLS: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
static ARRIVED: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
const BLANK: Frame = Frame { x: [0; 31], sp: 0, pc: 0, pstate: 0x3c0 };
static mut LANES: [Frame; 8] = [BLANK; 8];

global_asm!(r#"
    .text
    .balign 16
    .global round_enter
round_enter:
    sub sp, sp, #128
    stp x0, x18, [sp]
    stp x19, x20, [sp, #16]
    stp x21, x22, [sp, #32]
    stp x23, x24, [sp, #48]
    stp x25, x26, [sp, #64]
    stp x27, x28, [sp, #80]
    stp x29, x30, [sp, #96]
    mrs x1, vbar_el1
    str x1, [sp, #112]
    adr x1, vectors
    msr vbar_el1, x1
    isb
    b restore

    .global round_return
round_return:
    // x0 points at the frame saved by sync_el0. x1 is ESR_EL1.
    ldr x2, [sp, #272]
    mov x3, #17
1:  ldp x4, x5, [x0], #16
    stp x4, x5, [x2], #16
    subs x3, x3, #1
    b.ne 1b
    add sp, sp, #272
    mov x0, x1
    ldr x1, [sp, #112]
    msr vbar_el1, x1
    isb
    ldp x1, x18, [sp]
    ldp x19, x20, [sp, #16]
    ldp x21, x22, [sp, #32]
    ldp x23, x24, [sp, #48]
    ldp x25, x26, [sp, #64]
    ldp x27, x28, [sp, #80]
    ldp x29, x30, [sp, #96]
    add sp, sp, #128
    ret

    .section .fixture, "ax"
    .global round_client
round_client:
    mov x0, #0
4:  mrs x8, tpidr_el0
    add x9, x8, #16
    msr tpidr_el0, x9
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
    svc #7
    b 4b
3:  svc #8
    .text
"#);

pub fn active() -> bool {
    ROUND_ACTIVE.load(Ordering::Acquire) != 0
}

pub unsafe fn enter(cpu: usize) -> bool {
    extern "C" { fn round_enter(frame: *mut Frame) -> u64; }
    let original: u64;
    let tp: u64;
    asm!("mrs {}, tpidr_el0", "msr tpidr_el0, {}", out(reg) original,
         in(reg) TLS[cpu].load(Ordering::Acquire));
    let esr = round_enter((&raw mut LANES).cast::<Frame>().add(cpu));
    asm!("mrs {}, tpidr_el0", "msr tpidr_el0, {}", out(reg) tp, in(reg) original);
    TLS[cpu].store(tp, Ordering::Release);
    esr == (0x15 << 26 | 1 << 25 | 7)
}

pub unsafe fn check(count: usize) -> bool {
    extern "C" { fn round_client(); }
    let pc = round_client as *const () as u32;
    let entries: [_; 8] = core::array::from_fn(|i| [i as u32, pc, 0x41000000 + i as u32 * 4096]);
    let kernel = &mut *(&raw mut KERNEL);
    kernel.start(&entries[..count], 0);
    let mut saved = [BLANK; 8];
    for (i, f) in saved.iter_mut().enumerate() {
        f.x[19] = 100 * i as u64;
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
                f.x[2] = ARRIVED.as_ptr() as u64;
                f.x[3] = count as u64;
                LANES[cpu] = f;
                ARRIVED[cpu].store(0, Ordering::Relaxed);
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
                    || f.sp != u64::from(ctx.regs[15]) || f.x[8] != u64::from(ctx.regs[13])
                    || tp != f.x[8] + 16 || f.pstate & 15 != 0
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
