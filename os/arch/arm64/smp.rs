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
#[cfg(feature = "irq-test")]
const INTERRUPTS_READY: u64 = 2;
#[cfg(feature = "irq-test")]
const HALF: u64 = INTERRUPTS_READY + 1;
#[cfg(not(feature = "irq-test"))]
const HALF: u64 = 2;
const DONE: u64 = 1 << 32;
const ABORT: u64 = u64::MAX;

#[link_section = ".cpu_mail"]
static STATE: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];

// CPU 0 alone owns this prefix. A timeout does not release worker stacks.
static mut OUTSTANDING: usize = 1;

unsafe fn joined() -> bool {
    (1..OUTSTANDING).all(|cpu| {
        STATE[cpu].load(Acquire) == ABORT && psci::affinity(cpu) == 1
    })
}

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

#[cfg(feature = "irq-test")]
pub(super) fn interrupts_ready(cpu: usize, count: usize) -> bool {
    barrier(cpu, count, INTERRUPTS_READY)
}

fn run(cpu: usize, count: usize) -> u64 {
    let mut partial = [0; batch::JOBS];
    if !barrier(cpu, count, READY) { return ABORT; }
    #[cfg(feature = "irq-test")]
    if crate::user_round::active() && !unsafe { crate::user_round::enter(cpu, count) } {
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
    if cpu < count && count <= 8 && here & 0xff00ffffff == BOARD.affinity(cpu) {
        serve(cpu, count);
    }
    STATE[cpu].store(ABORT, Release);
    asm!("dsb sy");
    psci::call(0x84000002, 0, 0, 0);
}

/// Returns successful lane mask, verified checksum, and a failure code.
/// CPU0 is the sole coordinator. Never reuse live worker stacks or slots.
pub unsafe fn test(count: usize) -> [u32; 3] {
    dispatch(count, |cpu| start(cpu, count), |step| (0..5).all(|_| step()))
}

unsafe fn start(cpu: usize, count: usize) -> bool {
    let context = (count << 8) | cpu;
    extern "C" { fn batch_secondary(); }
    psci::call(0xc4000003, BOARD.affinity(cpu), batch_secondary as *const () as u64,
               context as u64) == 0
}

#[cfg(feature = "irq-test")]
pub unsafe fn interrupted_start(count: usize) -> bool {
    if count < 3 { return true; }
    // Model an accepted launch still pending after the previous timeout.
    // Even a smaller next batch must not clear its slot.
    STATE[1].store(READY, Release);
    OUTSTANDING = 2;
    if dispatch(1, |_| false, |_| unreachable!()) != [0, 0, 3] || STATE[1].load(Acquire) != READY {
        crate::virt::stage(b"premature reuse");
        return false;
    }
    STATE[1].store(ABORT, Release);
    for _ in 0..32 {
        let mut accepted = 1;
        let result = dispatch(count, |cpu| {
            if cpu == count - 1 || !start(cpu, count) { return false; }
            accepted += 1;
            true
        }, |_| unreachable!());
        if accepted != count - 1 { crate::virt::stage(b"early CPU_ON failure"); return false; }
        if result != [0, 0, 2] {
            crate::virt::stage(b"partial startup status");
            return false;
        }
        if STATE[1..count - 1].iter().any(|slot| slot.load(Acquire) != ABORT) {
            crate::virt::stage(b"missing worker completion");
            return false;
        }
    }
    true
}

/// Keep the same workers for the whole callback. CPU 0 is the only owner
/// of the scheduler between calls to the round runner.
#[cfg(feature = "irq-test")]
pub unsafe fn with_workers(count: usize, work: impl FnOnce(&mut dyn FnMut() -> bool) -> bool) -> bool {
    dispatch(count, |cpu| start(cpu, count), work)[2] == 0
}

unsafe fn dispatch(count: usize, mut launch: impl FnMut(usize) -> bool,
                   work: impl FnOnce(&mut dyn FnMut() -> bool) -> bool) -> [u32; 3] {
    let here: u64;
    asm!("mrs {}, mpidr_el1", out(reg) here);
    if !(1..=8).contains(&count) || here & 0xff00ffffff != 0 || psci::affinity(0) != 0
        || (1..count).any(|cpu| psci::affinity(cpu) != 1) {
        return [0, 0, 1];
    }
    // A previous timeout leaves the stop command in place until the last
    // delayed CPU has actually left its wait loop.
    if !joined() { return [0, 0, 3]; }
    COMMAND.store(0, Relaxed);
    for slot in &STATE { slot.store(0, Relaxed); }
    asm!("dsb sy");
    let mut started = 1;
    for cpu in 1..count {
        if !launch(cpu) { break; }
        started += 1;
    }
    OUTSTANDING = started;
    let mut epoch = 0;
    let mut result = [0; 3];
    let completed = started == count && work(&mut || {
        if result[2] != 0 { return false; }
        if epoch != 0 {
            for slot in &STATE[..count] { slot.store(0, Relaxed); }
        }
        epoch += 1;
        publish(epoch);
        STATE[0].store(run(0, count), Release);
        result = if !wait(|| STATE[1..count].iter().all(|s| s.load(Acquire) >= DONE)) {
            [0, 0, 3]
        } else if (1..count).any(|cpu| psci::affinity(cpu) != 0) {
            [0, 0, 4]
        } else {
            report(count)
        };
        result[2] == 0
    });
    // Join all accepted CPUs on partial startup, failure and normal return.
    publish(ABORT);
    if !wait(|| joined()) { return [0, 0, 3]; }
    OUTSTANDING = 1;
    if started != count { return [0, 0, 2]; }
    if (!completed || epoch == 0) && result[2] == 0 { return [0, 0, 4]; }
    result
}

fn report(count: usize) -> [u32; 3] {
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

#[link_section = ".cpu_mail"]
static COMMAND: AtomicU64 = AtomicU64::new(0);

unsafe fn serve(cpu: usize, count: usize) {
    let mut last = 0;
    loop {
        let next = COMMAND.load(Acquire);
        if next == ABORT { break; }
        if next == last {
            asm!("wfe");
            continue;
        }
        last = next;
        let result = run(cpu, count);
        // All accesses to this assignment end before CPU 0 sees completion.
        STATE[cpu].store(result, Release);
    }
}

unsafe fn publish(command: u64) {
    COMMAND.store(command, Release);
    asm!("dsb sy", "sev");
}
