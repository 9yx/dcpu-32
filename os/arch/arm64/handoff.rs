//! One synchronous EL0 slice. The boot CPU keeps exclusive scheduler
//! ownership and does not touch the frame until the secondary is offline.
use crate::{Frame, psci, mmu};
use core::arch::{global_asm, asm};
use core::sync::atomic::{AtomicU32, Ordering};

#[no_mangle]
#[link_section = ".cpu_mail"]
pub static ROUND_ACTIVE: AtomicU32 = AtomicU32::new(0);

extern "C" { pub fn round_enter(frame: *mut Frame) -> u64; }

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

    .global slice_secondary
slice_secondary:
    msr daifset, #15
    msr spsel, #1
    ldr x1, =batch_stacks
    add x1, x1, x0, lsl #12
    mov sp, x1
    bl slice_worker
1:  wfe
    b 1b
    .ltorg
"#);

#[derive(Clone, Copy)]
pub struct Slice {
    pub frame: Frame,
    pub tp: u64,
    pub esr: u64,
    pub far: u64,
    pub ttbr: u64,
}

#[link_section = ".cpu_mail"]
static mut MAIL: core::mem::MaybeUninit<Slice> = core::mem::MaybeUninit::uninit();
#[link_section = ".cpu_mail"]
static STAGE: AtomicU32 = AtomicU32::new(0);

unsafe fn failed(cpu: usize, stage: u32) -> ! {
    #[cfg(feature = "tb128fu")]
    crate::tablet::handoff_fault(cpu, stage);
    #[cfg(not(feature = "tb128fu"))]
    {
        let _ = (cpu, stage);
        crate::fault()
    }
}

#[no_mangle]
unsafe extern "C" fn slice_worker(cpu: usize) {
    let here: u64;
    asm!("mrs {}, mpidr_el1", out(reg) here);
    if here & 0xff00ffffff == psci::BOARD.affinity(cpu) && ROUND_ACTIVE.load(Ordering::Acquire) == 1 {
        STAGE.store(1, Ordering::Release);
        let mail = (&raw mut MAIL).cast::<Slice>();
        // Mail and the secondary stack remain identity mapped throughout.
        mmu::enable((*mail).ttbr as usize, cfg!(feature = "tb128fu"));
        asm!("msr cntkctl_el1, {}", "msr tpidr_el0, {}", "isb",
             in(reg) 2u64, in(reg) (*mail).tp);
        STAGE.store(2, Ordering::Release);
        (*mail).esr = round_enter(&raw mut (*mail).frame);
        asm!("mrs {}, tpidr_el0", "mrs {}, far_el1", "mrs {}, ttbr0_el1",
             out(reg) (*mail).tp, out(reg) (*mail).far, out(reg) (*mail).ttbr);
        STAGE.store(3, Ordering::Release);
    }
    asm!("dsb sy");
    psci::call(0x84000002, 0, 0, 0);
}

/// Failure before CPU_ON leaves the original context untouched. Once a CPU
/// accepts it, never replay the slice or reuse a possibly live stack.
pub unsafe fn run(cpu: usize, frame: Frame, tp: u64, ttbr: u64) -> Option<Slice> {
    extern "C" { fn slice_secondary(); }
    if !(1..8).contains(&cpu) || psci::affinity(cpu) != 1 { return None; }
    (&raw mut MAIL).cast::<Slice>().write(Slice { frame, tp, ttbr, esr: 0, far: 0 });
    STAGE.store(0, Ordering::Relaxed);
    ROUND_ACTIVE.store(1, Ordering::Release);
    asm!("dsb sy");
    let rc = psci::call(0xc4000003, psci::BOARD.affinity(cpu),
        slice_secondary as *const () as u64, cpu as u64);
    if rc != 0 {
        ROUND_ACTIVE.store(0, Ordering::Release);
        return None;
    }
    let start = crate::micros();
    while STAGE.load(Ordering::Acquire) != 3 || psci::affinity(cpu) != 1 {
        if crate::micros().wrapping_sub(start) >= 2_000_000 {
            failed(cpu, STAGE.load(Ordering::Acquire));
        }
        core::hint::spin_loop();
    }
    ROUND_ACTIVE.store(0, Ordering::Release);
    let slice = (&raw const MAIL).cast::<Slice>().read();
    if slice.ttbr != ttbr { failed(cpu, 4); }
    Some(slice)
}
