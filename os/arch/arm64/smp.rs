//! Bounded EL1 batch on the boot CPU and cold PSCI secondaries.
//! Only the uncached mailbox and private stacks are writable by workers.
//! No allocator, device operations, process contexts or scheduler locks.
use crate::psci::{self, BOARD};
use core::arch::{asm, global_asm};
use core::sync::atomic::{AtomicU64, Ordering::{Acquire, Release, Relaxed}};
use dcpu32_arm64::batch;

global_asm!(r#"
    .text
    .balign 16
    .global batch_secondary
batch_secondary:
    msr daifset, #15
    msr spsel, #1
    and x1, x0, #7
    cbz x1, 1f
    ldr x2, =batch_stacks
    add x2, x2, x1, lsl #12
    mov sp, x2
    bl batch_worker
1:  wfe
    b 1b
"#);

const READY: u64 = 1;
const HALF: u64 = 2;
const DONE: u64 = 1 << 32;
const ABORT: u64 = u64::MAX;

#[link_section = ".cpu_mail"]
static STATE: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];

fn wait(mut ready: impl FnMut() -> bool) -> bool {
    let start = crate::micros();
    while !ready() {
        if crate::micros().wrapping_sub(start) >= 500_000 { return false; }
        core::hint::spin_loop();
    }
    true
}

// Monotonic states allow a fast peer to advance before a slow one observes
// its arrival. An aborted lane cannot contribute a valid result.
fn barrier(cpu: usize, count: usize, phase: u64) -> bool {
    STATE[cpu].store(phase, Release);
    wait(|| STATE[0].load(Acquire) == ABORT
        || STATE[..count].iter().all(|slot| slot.load(Acquire) >= phase))
        && STATE[..count].iter().all(|slot| slot.load(Acquire) != ABORT)
}

fn run(cpu: usize, count: usize) -> u64 {
    let mut partial = [0; batch::JOBS];
    if !barrier(cpu, count, READY) { return ABORT; }
    #[cfg(feature = "irq-test")]
    if crate::user_round::active() && !unsafe { crate::user_round::enter(cpu) } {
        return ABORT;
    }
    for job in batch::jobs(cpu, count) {
        partial[job] = batch::advance(job as u32 + 1);
    }
    if !barrier(cpu, count, HALF) { return ABORT; }
    let mut sum = 0u32;
    for job in batch::jobs(cpu, count) {
        sum = sum.wrapping_add(batch::advance(partial[job]));
    }
    DONE | u64::from(sum)
}

#[no_mangle]
unsafe extern "C" fn batch_worker(context: usize) {
    let cpu = context & 7;
    let count = context >> 8;
    let here: u64;
    asm!("mrs {}, mpidr_el1", out(reg) here);
    let result = if cpu < count && count <= 8 && here & 0xff00ffffff == BOARD.affinity(cpu) {
        run(cpu, count)
    } else { ABORT };
    STATE[cpu].store(result, Release);
    asm!("dsb sy");
    psci::call(0x84000002, 0, 0, 0);
}

/// Returns successful lane mask, verified checksum, and a failure code.
/// CPU0 is the sole coordinator. Never reuse live worker stacks or slots.
pub unsafe fn test(count: usize) -> [u32; 3] {
    dispatch(count, |cpu| start(cpu, count))
}

unsafe fn start(cpu: usize, count: usize) -> bool {
    extern "C" { fn batch_secondary(); }
    psci::call(0xc4000003, BOARD.affinity(cpu), batch_secondary as *const () as u64,
               ((count << 8) | cpu) as u64) == 0
}

#[cfg(feature = "irq-test")]
pub unsafe fn interrupted_start(count: usize) -> bool {
    if count < 3 { return true; }
    dispatch(count, |cpu| cpu != count - 1 && start(cpu, count)) == [0, 0, 2]
}

unsafe fn dispatch(count: usize, mut launch: impl FnMut(usize) -> bool) -> [u32; 3] {
    let here: u64;
    asm!("mrs {}, mpidr_el1", out(reg) here);
    if !(1..=8).contains(&count) || here & 0xff00ffffff != 0 || psci::affinity(0) != 0
        || (1..count).any(|cpu| psci::affinity(cpu) != 1) {
        return [0, 0, 1];
    }
    for slot in &STATE { slot.store(0, Relaxed); }
    asm!("dsb sy");
    let mut started = 1;
    for cpu in 1..count {
        if !launch(cpu) { break; }
        started += 1;
    }
    let mine = if started == count { run(0, count) } else { ABORT };
    STATE[0].store(mine, Release);
    if !wait(|| (1..started).all(|cpu| psci::affinity(cpu) == 1)) {
        return [0, 0, 3];
    }
    if started != count { return [0, 0, 2]; }
    let mut mask = 0;
    let mut sum = 0u32;
    for (cpu, slot) in STATE[..count].iter().enumerate() {
        let value = slot.load(Acquire);
        if value >> 32 == 1 {
            mask |= 1 << cpu;
            sum = sum.wrapping_add(value as u32);
        }
    }
    let rc = if mask != (1 << count) - 1 { 4 }
        else if sum != batch::reference() { 5 } else { 0 };
    [mask, sum, rc]
}
