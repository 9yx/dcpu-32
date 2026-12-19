//! Synchronous EL0 slices. CPU 0 consumes a frame only after its worker
//! drops the process translation root and publishes completion.
use crate::{Frame, psci, mmu};
use core::arch::{global_asm, asm};
use core::sync::atomic::{AtomicU32, Ordering};

#[no_mangle]
#[link_section = ".cpu_mail"]
pub static ROUND_ACTIVE: AtomicU32 = AtomicU32::new(0);

extern "C" { pub fn round_enter(frame: *mut Frame) -> u64; }

global_asm!(r#"
    .section .fixture, "ax"
    .global slice_client
slice_client:
    add x19, x19, #1
    str x19, [sp]
    msr tpidr_el0, x19
    svc #6
    .global slice_end
slice_end:
    brk #0
    .global pair_client
pair_client:
    .arch_extension simd
    umov x7, v31.d[1]
    dup v0.2d, x19
    msr fpsr, x19
    // Same VA in both roots. Publish only after the private store.
    str x19, [sp]
    stlr x19, [x0]
    mov x3, #0x1000000
2:  ldar x4, [x1]
    cmp x4, x2
    b.eq 3f
    subs x3, x3, #1
    b.ne 2b
    svc #8
3:  ldr x5, [sp]
    mrs x6, tpidr_el0
    svc #7
    .global pair_end
pair_end:
    brk #0
    .text
    .balign 16
    .global round_enter
round_enter:
    sub sp, sp, #128
    str x18, [sp, #8]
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
    mov x1, #0x300000
    msr cpacr_el1, x1
    isb
    b restore

    .global round_return
round_return:
    // save_el0 wrote the caller's frame in place. Return only the syndrome.
    mov x0, x1
    ldr x1, [sp, #112]
    msr vbar_el1, x1
    isb
    ldr x18, [sp, #8]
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
    pub local: bool,
    pub submitted: bool,
    pub denials: u32,
    pub run: Option<crate::scheduler::WorkerRun>,
    pub queries: u32,
    pub migrated_to: Option<u8>,
    pub ttbr: u64,
    mapping: Option<Mapping>,
    rc: u32,
    pub start: u64,
    pub end: u64,
    #[cfg(any(feature = "irq-test", feature = "virt-process", feature = "tablet-smp"))]
    timer: Option<crate::scheduler::DispatchTimer>,
}

// CPU 0 takes the first trap directly. Other workers can be selected in
// any order, including after a stop, signal or service round trip.
pub const PEERS: usize = MAIL.len() + 1;
pub struct Returns([Option<(u32, u32, Slice)>; PEERS]);

impl Returns {
    pub const EMPTY: Self = Self([None; PEERS]);

    pub fn is_empty(&self) -> bool { self.0.iter().all(Option::is_none) }

    pub fn insert(&mut self, pid: u32, root: u32, slice: Slice) {
        assert!(self.0.iter().flatten().all(|&(p, r, _)| p != pid && r != root));
        *self.0.iter_mut().find(|r| r.is_none()).unwrap() = Some((pid, root, slice));
    }

    pub fn owners(&mut self, kernel: &crate::Kernel) -> [(u32, u32); PEERS] {
        self.0.each_mut().map(|entry| {
            if let Some((pid, root, _)) = entry.as_ref() {
                if kernel.owns_trap(*pid, *root) { return (*pid, *root); }
                *entry = None;
            }
            (0, 0) // PID zero is never assigned.
        })
    }

    pub fn remove(&mut self, root: u32) -> Option<(u32, Slice)> {
        let entry = self.0.iter_mut().find(|e| matches!(e, Some((_, r, _)) if *r == root))?;
        let (pid, _, slice) = entry.take()?;
        Some((pid, slice))
    }
}

impl Slice {
    #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
    unsafe fn valid_on_boot_cpu(&self) -> bool {
        let root: u64;
        asm!("mrs {}, ttbr0_el1", out(reg) root);
        root == self.ttbr && self.timer.is_some() && self.frame.pstate & 0x80 == 0
            && self.mapping.is_some_and(|mapping| mapping.check() == 0)
    }

    pub fn rejected(&self) -> bool { self.rc != 0 }

    // Convert both boundaries to preserve sub-microsecond rounding across
    // adjacent intervals. The worker watchdog bounds a slice to seconds.
    pub fn elapsed_us(&self) -> u32 {
        let hz: u64;
        unsafe { asm!("mrs {}, cntfrq_el0", out(reg) hz); }
        let start = crate::ticks_to_micros(self.start, hz);
        let end = crate::ticks_to_micros(self.end, hz);
        end.saturating_sub(start).min(u32::MAX as u64) as u32
    }

    #[cfg(any(feature = "irq-test", feature = "virt-process", feature = "tablet-smp"))]
    pub fn preempt_after(&mut self, timer: crate::scheduler::DispatchTimer) {
        self.timer = Some(timer);
        self.frame.pstate &= !0x80;
    }

    // The caller owns this frame, either initially or by exclusive claim.
    #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
    fn can_offer(&self) -> bool {
        self.rc == 0 && dcpu32_arm64::paired::yield_request(
            self.esr, self.frame.pc, self.frame.x[8], self.run.as_ref().is_some_and(|r| r.can_yield()),
        )
    }

    #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
    fn resume_yield(&mut self, ran_peer: bool) -> bool {
        let Some(run) = &mut self.run else { return false; };
        if !dcpu32_arm64::paired::local_yield(
            self.esr, self.frame.pc, self.frame.x[8], run.can_yield(), ran_peer,
        ) { return false; }
        let Some(rest) = self.timer.and_then(|t| run.resume(t, crate::micros())) else {
            return false;
        };
        self.frame.x[..5].fill(0);
        self.frame.x[8] = 0;
        self.preempt_after(rest);
        true
    }

    pub fn new(frame: Frame, tp: u64, ttbr: u64, mapping: Option<Mapping>) -> Self {
        Self { frame, tp, ttbr, mapping, local: false, submitted: false, denials: 0, rc: 0, esr: 0, far: 0, start: 0, end: 0,
            #[cfg(any(feature = "irq-test", feature = "virt-process", feature = "tablet-smp"))]
            timer: None,
            run: None, queries: 0, migrated_to: None }
    }
}

#[link_section = ".cpu_mail"]
static GATE: AtomicU32 = AtomicU32::new(0);
const HOLD: u32 = 1;
const GO: u32 = 2;
const ABORT: u32 = 3;
const READY: u32 = 5;
const REJECTED: u32 = 6;
const FINISHED: u32 = 3;
const DETACH_FAILED: u32 = 7;
const NEXT: u32 = 8;
const STOP: u32 = 9;
#[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
const RESUME_PEER: u32 = 16; // Low three bits name the claimed mailbox.
#[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
const RESUME_JOB: u32 = 24;
#[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
pub static REDISPATCHED_JOBS: [AtomicU32; 8] = [const { AtomicU32::new(0) }; 8];
#[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
pub static REDISPATCHED: [AtomicU32; 8] = [const { AtomicU32::new(0) }; 8];

// CPU 0 owns this mask. Workers only consume commands from their own slots.
static mut PARKED: u32 = 0;
#[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
pub static mut STARTS: [u32; 2] = [0; 2];
#[cfg(feature = "tablet-smp")]
pub static mut POWER: [u32; 3] = [0; 3];

unsafe fn signal(cpus: &[usize], command: u32) {
    let mut event = false;
    #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
    let mut targets = 0u8;
    for &cpu in cpus {
        let slot = &MAIL[cpu - 1];
        slot.stage.store(command, Ordering::Release);
        #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
        if slot.targeted.load(Ordering::Relaxed) != 0 {
            targets |= 1 << cpu;
            continue;
        }
        event = true;
    }
    #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
    if targets != 0 {
        #[cfg(feature = "tablet-smp")]
        { POWER[2] = POWER[2].wrapping_add(targets.count_ones()); }
        crate::ipi::reschedule(0, PARKED as u8 | 1, targets);
    }
    if event { asm!("dsb sy", "sev"); }
}

pub unsafe fn workers_parked() -> bool {
    PARKED != 0
}

pub unsafe fn stop_workers() {
    let mask = PARKED;
    if mask == 0 { return; }

    for cpu in 1..8 {
        if mask & (1 << cpu) == 0 { continue; }
        // Serialize power transitions, including the last CPU in a cluster.
        signal(&[cpu], STOP);
        let start = crate::micros();
        while psci::affinity(cpu) != 1 {
            if crate::micros().wrapping_sub(start) >= 2_000_000 { failed(cpu, STOP); }
            core::hint::spin_loop();
        }
    }
    #[cfg(feature = "tablet-smp")]
    { POWER[1] = POWER[1].wrapping_add(mask.count_ones()); }
    PARKED = 0;
}

unsafe fn ticks() -> u64 {
    let count;
    asm!("isb", "mrs {}, cntvct_el0", out(reg) count);
    count
}

// The stage belongs to the home CPU. Only the detached frame may migrate.
#[repr(C, align(128))]
struct Mailbox {
    stage: AtomicU32,
    #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
    targeted: AtomicU32,
    #[cfg(feature = "tablet-smp")]
    received: AtomicU32,
    slice: core::cell::UnsafeCell<core::mem::MaybeUninit<Slice>>,
}

// CPU 0 publishes before launch or NEXT. A worker stops accessing its
// frame at offer. CPU 0 waits for the thief's release or a full join
// before reading any offered frame.
unsafe impl Sync for Mailbox {}

#[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
static YIELDED: dcpu32_microkernel::smp::YieldQueue = dcpu32_microkernel::smp::YieldQueue::EMPTY;

// CPU 0 counts frames collected before the source reports FINISHED.
#[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
pub static mut DETACHED: [u32; 8] = [0; 8];

#[link_section = ".cpu_mail"]
static MAIL: [Mailbox; 7] = [const { Mailbox {
    stage: AtomicU32::new(0),
    #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
    targeted: AtomicU32::new(0),
    #[cfg(feature = "tablet-smp")]
    received: AtomicU32::new(0),
    slice: core::cell::UnsafeCell::new(core::mem::MaybeUninit::uninit()),
} }; 7];

#[cfg(feature = "tablet-smp")]
pub fn wake_count() -> u32 {
    MAIL.iter().map(|slot| slot.received.load(Ordering::Acquire)).fold(0, u32::wrapping_add)
}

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
    let slot = &MAIL[cpu - 1];
    let here: u64;
    asm!("mrs {}, mpidr_el1", out(reg) here);
    let request = ROUND_ACTIVE.load(Ordering::Acquire);
    let resident = request == RESIDENT;
    let mode = if resident { ENTER } else { request };
    if here & 0xff00ffffff == psci::BOARD.affinity(cpu) && matches!(mode, ENTER | TRANSLATE | IRQ_INFO | TIMER_TEST | IRQ_ONCE | USER_IRQ_ONCE) {
        slot.stage.store(1, Ordering::Release);
        let mail = slot.slice.get().cast::<Slice>();
        // GIC access is physical. The optional EL0 loop uses a private
        // root with no GIC or process mappings.
        if matches!(mode, IRQ_INFO | TIMER_TEST | IRQ_ONCE | USER_IRQ_ONCE) {
            let info = match mode {
                IRQ_ONCE | USER_IRQ_ONCE => crate::gic::irq_once(cpu, mode == USER_IRQ_ONCE),
                TIMER_TEST => crate::gic::timer_test(),
                _ => crate::gic::snapshot(cpu),
            };
            for (dst, word) in (*mail).frame.x.iter_mut().zip(info) {
                *dst = u64::from(word);
            }
            slot.stage.store(3, Ordering::Release);
            power_off();
        }
        // The redistributor is only accessible before translation is enabled
        // and after it is torn down. Keep the PPI local to this worker lifetime.
        #[cfg(any(feature = "irq-test", feature = "virt-process", feature = "tablet-smp"))]
        let timer = if (resident && !cfg!(feature = "tablet-smp")) || (*mail).frame.pstate & 0x80 == 0 {
            let control: u64;
            asm!("mrs {}, sctlr_el1", "msr cntv_ctl_el0, xzr", "isb", out(reg) control);
            crate::gic::enable_timer(cpu).map(|sgi| (sgi, control))
        } else { None };
        // A pending or already owned SGI leaves this worker on WFE/SEV.
        // Publish the choice with FINISHED before CPU 0 can issue a command.
        #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
        let wake = if resident && !cfg!(feature = "worker-probe") {
            timer.and_then(|(sgi, _)| crate::ipi::enable_reschedule(sgi, 0x40))
        } else { None };
        #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
        slot.targeted.store(u32::from(wake.is_some()), Ordering::Relaxed);
        let mut warm = false;
        'worker: loop {
            execute(slot, mail, mode, warm, #[cfg(any(feature = "irq-test", feature = "virt-process", feature = "tablet-smp"))] timer.is_some());
            #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
            if resident && timer.is_some() && (*mail).rc == 0 && GATE.load(Ordering::Acquire) == GO {
                // execute saved TP/FAR and detached the root. Only a
                // resumable yield still needs the outcome of the drain.
                let yielded = (*mail).can_offer();
                if !yielded { YIELDED.publish_return(cpu); }
                let ran = backlog::drain(cpu, |slice| execute(slot, slice, ENTER, true, true));
                if yielded {
                    if (*mail).resume_yield(ran != 0) {
                        resume_worker(cpu, slot, mail);
                        YIELDED.publish_return(cpu);
                    } else {
                        YIELDED.offer(cpu);
                    }
                }
                // No access to mail after publication until NEXT.
                while backlog::migrate_one(cpu, ran, |other| { migrate_worker(cpu, slot, other); }) {}
            }
            'idle: loop {
                slot.stage.store(FINISHED, Ordering::Release);
                if !resident { break 'worker; }
                #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
                if wake.is_some() {
                    if !crate::ipi::wait_for_command() { failed(cpu, FINISHED); }
                    #[cfg(feature = "tablet-smp")]
                    slot.received.store(slot.received.load(Ordering::Relaxed).wrapping_add(1), Ordering::Release);
                }
                loop {
                    match slot.stage.load(Ordering::Acquire) {
                        NEXT => break 'idle,
                        STOP => break 'worker,
                        #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
                        command if matches!(command & !7, RESUME_PEER | RESUME_JOB) => {
                            let source = (command & 7) as usize;
                            let job = command & !7 == RESUME_JOB;
                            let (other, queue) = if job {
                                (backlog::frame(source), &backlog::YIELDED_JOBS)
                            } else {
                                (MAIL[source - 1].slice.get().cast::<Slice>(), &YIELDED)
                            };
                            if migrate_worker(cpu, slot, other) {
                                REDISPATCHED[cpu].fetch_add(1, Ordering::Relaxed);
                                if job { REDISPATCHED_JOBS[cpu].fetch_add(1, Ordering::Relaxed); }
                            }
                            queue.publish_return(source);
                            continue 'idle;
                        }
                        _ => asm!("wfe"),
                    }
                }
            }
            warm = true;
        }
        #[cfg(any(feature = "irq-test", feature = "virt-process", feature = "tablet-smp"))]
        if let Some((sgi, control)) = timer {
            asm!("dsb sy", "msr sctlr_el1, {}", "isb", in(reg) control);
            crate::gic::disable_timer(sgi);
            #[cfg(feature = "tablet-smp")]
            if !crate::gic::worker_timer_quiet(sgi) { failed(cpu, STOP); }
            #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
            if let Some(old) = wake {
                if !crate::ipi::restore_reschedule(sgi, old, false) { failed(cpu, STOP); }
            }
        }
    }
    power_off();
}

#[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
unsafe fn resume_worker(cpu: usize, slot: &Mailbox, next: *mut Slice) {
    execute(slot, next, ENTER, true, true);
    if (*next).rc != 0 { failed(cpu, (*next).rc); }
}

#[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
unsafe fn migrate_worker(cpu: usize, slot: &Mailbox, other: *mut Slice) -> bool {
    // An expired grant returns the original SVC unchanged.
    if !(*other).resume_yield(true) { return false; }
    (*other).migrated_to = Some(cpu as u8);
    resume_worker(cpu, slot, other);
    true
}

// Re-enter only the same timed application. The original CVAL stays live
// through every rejection, including when a timer races the SVC.
unsafe fn enter_slice(slice: &mut Slice, _start_us: u64) {
    loop {
        slice.esr = round_enter(&raw mut slice.frame);
        #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
        if slice.frame.pstate & 0x80 == 0 {
            let frame = &mut slice.frame;
            if let Some(reply) = dcpu32_arm64::paired::local_reply(
                slice.esr, frame.pc, frame.x[8], frame.x[0], frame.x[1],
                slice.run.as_ref().and_then(|run| run.job_ids()),
                |kind| slice.run.as_ref()?.self_clock(kind, crate::micros().saturating_sub(_start_us)),
            ) {
                match reply {
                    Ok(words) => {
                        frame.x[0] = 0;
                        frame.x[1..5].copy_from_slice(&words.map(u64::from));
                        frame.x[8] = 0;
                        slice.queries = slice.queries.wrapping_add(1);
                    }
                    Err(errno) => {
                        crate::deny(frame, errno);
                        slice.denials = slice.denials.wrapping_add(1);
                    }
                }
                continue;
            }
        }
        break;
    }
}

#[cfg(any(feature = "irq-test", feature = "virt-process", feature = "tablet-smp"))]
unsafe fn timed_slice(slice: &mut Slice) {
    let hz: u64;
    asm!("mrs {}, cntfrq_el0", out(reg) hz);
    slice.start = ticks();
    let now = crate::ticks_to_micros(slice.start, hz);
    crate::preemption::arm_timer(slice.timer.unwrap().deadline(now));
    enter_slice(slice, now);
    slice.end = ticks();
    // Only the first local trap on virt consumes the live fallback timer.
    if !cfg!(feature = "virt-process") || !slice.local {
        asm!("msr cntv_ctl_el0, xzr", "isb");
    }
    #[cfg(any(feature = "irq-test", feature = "tablet-smp"))]
    { slice.frame.pstate |= 0x80; }
    if let Some(run) = &mut slice.run {
        let end = crate::ticks_to_micros(slice.end, hz);
        run.finish(end.saturating_sub(now).min(u32::MAX as u64) as u32, slice.esr == u64::MAX);
    }
}

unsafe fn execute(slot: &Mailbox, mail: *mut Slice, mode: u32, warm: bool,
                  #[cfg(any(feature = "irq-test", feature = "virt-process", feature = "tablet-smp"))] timer_ready: bool) {
    #[cfg(any(feature = "irq-test", feature = "virt-process", feature = "tablet-smp"))]
    let timed = (*mail).frame.pstate & 0x80 == 0;
    // Mail and the secondary stack remain identity mapped throughout.
    if warm {
        mmu::activate_user((*mail).ttbr);
    } else {
        mmu::enable((*mail).ttbr as usize, cfg!(feature = "tb128fu"));
    }
    asm!("msr cntkctl_el1, {}", "msr tpidr_el0, {}", "isb",
         in(reg) 2u64, in(reg) (*mail).tp);
    slot.stage.store(2, Ordering::Release);
    if let Some(mapping) = (*mail).mapping {
        (*mail).rc = mapping.check();
    }
    #[cfg(any(feature = "irq-test", feature = "virt-process", feature = "tablet-smp"))]
    if timed && (!timer_ready || (*mail).timer.is_none()) { (*mail).rc = 18; }
    if mode == ENTER && matches!(GATE.load(Ordering::Acquire), HOLD | ABORT) {
        let state = if (*mail).rc == 0 { READY } else { REJECTED };
        slot.stage.store(state, Ordering::Release);
        while GATE.load(Ordering::Acquire) == HOLD { core::hint::spin_loop(); }
        if GATE.load(Ordering::Acquire) != GO { (*mail).rc = 14; }
    }
    if mode == ENTER && (*mail).rc == 0 {
        #[cfg(not(any(feature = "irq-test", feature = "virt-process", feature = "tablet-smp")))]
        let timed = false;
        if !timed {
            (*mail).start = ticks();
            enter_slice(&mut *mail, 0);
            (*mail).end = ticks();
        } else {
            #[cfg(any(feature = "irq-test", feature = "virt-process", feature = "tablet-smp"))]
            timed_slice(&mut *mail);
        }
    }
    asm!("mrs {}, tpidr_el0", "mrs {}, far_el1", "mrs {}, ttbr0_el1",
         out(reg) (*mail).tp, out(reg) (*mail).far, out(reg) (*mail).ttbr);
    // The coordinator may replace the process root after completion.
    // Never replay an already executed frame on a failed detach.
    if !mmu::detach((*mail).frame.pc, (*mail).frame.sp) {
        slot.stage.store(DETACH_FAILED, Ordering::Release);
        power_off();
    }
}

unsafe fn power_off() -> ! {
    asm!("dsb sy");
    psci::call(0x84000002, 0, 0, 0);
    loop { asm!("wfe"); }
}

/// Failure before CPU_ON leaves the original context untouched. Once a CPU
/// accepts it, never replay the slice or reuse a possibly live stack.
pub unsafe fn run(cpu: usize, frame: Frame, tp: u64, ttbr: u64,
                  mapping: Option<Mapping>) -> Result<Slice, u32> {
    let input = Slice::new(frame, tp, ttbr, mapping);
    let [result] = dispatch_lanes([cpu], [input], ENTER).ok_or(1u32)?;
    if result.rc == 0 { Ok(result) } else { Err(result.rc) }
}

const RESIDENT: u32 = 6;
const ENTER: u32 = 1;
const TRANSLATE: u32 = 2;
const IRQ_INFO: u32 = 3;
const TIMER_TEST: u32 = 4;

use crate::gic::{IRQ_ONCE, USER_IRQ_ONCE};

pub unsafe fn irq_info(test_timer: bool) -> [u32; 8] {
    inspect(if test_timer { TIMER_TEST } else { IRQ_INFO })
}

pub unsafe fn irq_once(count: usize, user: bool) -> [u32; 8] {
    // Owned by CPU 0. Consume the request even if the worker fails to join.
    static mut USED: [bool; 2] = [false; 2];
    if USED[user as usize] || !(2..=8).contains(&count) || psci::affinity(0) != 0
        || (1..count).any(|i| psci::affinity(i) != 1) { return [u32::MAX; 8]; }
    USED[user as usize] = true;
    if user {
        crate::mmu::init_irq_probe();
        inspect(USER_IRQ_ONCE)
    } else {
        inspect(IRQ_ONCE)
    }
}

unsafe fn inspect(mode: u32) -> [u32; 8] {
    let frame = Frame::EMPTY;
    let input = Slice::new(frame, 0, 0, None);
    match dispatch_lanes([1], [input], mode) {
        Some([out]) => core::array::from_fn(|i| out.frame.x[i] as u32),
        None => [u32::MAX; 8],
    }
}

unsafe fn start_worker(cpu: usize) -> bool {
    extern "C" { fn slice_secondary(); }
    psci::call(0xc4000003, psci::BOARD.affinity(cpu), slice_secondary as *const () as u64,
               cpu as u64) == 0
}

unsafe fn dispatch_lanes<const N: usize>(
    cpus: [usize; N], mut slices: [Slice; N], mode: u32,
) -> Option<[Slice; N]> {
    dispatch_with(&cpus, &mut slices, mode, |cpu| start_worker(cpu), &mut |_, _, _| unreachable!())?;
    Some(slices)
}

// Index in the original batch, home CPU, immutable result. The receiver
// may account and stage the trap, but may not dispatch or recycle roots.
type ReturnFrame<'a> = dyn FnMut(usize, usize, &Slice) + 'a;

// Publish all inputs before CPU_ON. Even on partial startup, join every
// accepted lane before letting CPU 0 reuse any stack, root or mailbox.
unsafe fn dispatch_with(
    cpus: &[usize], slices: &mut [Slice], mode: u32, mut launch: impl FnMut(usize) -> bool,
    returned: &mut ReturnFrame<'_>,
) -> Option<bool> {
    // A full process batch keeps its first task on the current CPU.
    // Only remote lanes use PSCI and mailboxes.
    #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
    let (cpus, slices, mut local) = if cpus.first() == Some(&0) {
        if mode != RESIDENT || !(3..=8).contains(&cpus.len()) || slices.len() != cpus.len() { return None; }
        let (first, rest) = slices.split_first_mut()?;
        if !first.valid_on_boot_cpu() { return None; }
        (&cpus[1..], rest, Some(first))
    } else { (cpus, slices, None) };
    let count = cpus.len();
    if count == 0 || count > MAIL.len() || slices.len() != count { return None; }
    let resident = mode == RESIDENT;
    let mut mask = 0;
    for &cpu in cpus {
        if !(1..8).contains(&cpu) || mask & (1 << cpu) != 0 { return None; }
        mask |= 1 << cpu;
    }
    // Detached workers can sleep through rounds that do not select them.
    // Diagnostic rounds still require their own CPU and timer setup.
    let timed = cfg!(any(feature = "tablet-smp", feature = "virt-process"))
        && resident && slices.iter().all(|s| s.frame.pstate & 0x80 == 0);
    if !resident || (!timed && PARKED != mask) { stop_workers(); }
    let parked = PARKED;
    for &cpu in cpus {
        let warm = parked & (1 << cpu) != 0;
        if psci::affinity(cpu) != i64::from(!warm) {
            if warm { failed(cpu, FINISHED); }
            return None;
        }
    }
    // CPU 0 retains the original selected frame and root. Validate that
    // fallback before allowing a remote-only batch to commit independently.
    #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
    let independent = dcpu32_arm64::batch::independent_start(
        timed && slices.iter().all(|s| s.run.is_some()) && match local.as_deref() {
            Some(first) => first.run.is_some(),
            None => !cfg!(feature = "worker-probe") && slices[0].valid_on_boot_cpu(),
        }, mask, parked,
    );
    #[cfg(not(any(feature = "virt-process", feature = "tablet-smp")))]
    let independent = false;
    for (lane, &cpu) in cpus.iter().enumerate() {
        let slot = &MAIL[cpu - 1];
        let mail = slot.slice.get().cast::<Slice>();
        mail.write(slices[lane]);
        // QEMU only. Change the expected physical page, never the translation.
        #[cfg(all(feature = "warm-reject-probe", not(feature = "tablet-smp")))]
        if independent && lane == 0 && STARTS[1] == u32::from(local.is_none()) {
            (*mail).mapping.as_mut().unwrap().text.1 ^= 4096;
        }
        if parked & (1 << cpu) == 0 { slot.stage.store(0, Ordering::Relaxed); }
    }
    GATE.store(if independent { GO } else if count > 1 { HOLD } else { 0 }, Ordering::Relaxed);
    ROUND_ACTIVE.store(mode, Ordering::Release);
    asm!("dsb sy");
    let mut started = 0;
    if independent {
        signal(cpus, NEXT);
        started = count;
    } else {
        for &cpu in cpus {
            let bit = 1 << cpu;
            if parked & bit != 0 {
                signal(&[cpu], NEXT);
            } else {
                if !launch(cpu) { break; }
                #[cfg(feature = "tablet-smp")]
                if resident { POWER[0] = POWER[0].wrapping_add(1); }
                if resident { PARKED |= bit; }
            }
            // Keep the accepted lanes a prefix, even on partial cold startup.
            started += 1;
        }
    }
    let start = crate::micros();
    #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
    let mut local_jobs = 0;
    if count > 1 {
        let mut ready = started == count;
        if !independent {
            for &cpu in &cpus[..started] {
                while ready {
                    match MAIL[cpu - 1].stage.load(Ordering::Acquire) {
                        READY => break,
                        REJECTED => ready = false,
                        _ if crate::micros().wrapping_sub(start) >= 1_000_000 => ready = false,
                        _ => core::hint::spin_loop(),
                    }
                }
            }
            GATE.store(if ready { GO } else { ABORT }, Ordering::Release);
        }
        #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
        if ready {
            if let Some(first) = local.as_deref_mut() {
                // ROUND_ACTIVE redirects the local exception here.
                first.local = true;
                timed_slice(first);
                asm!("mrs {}, tpidr_el0", "mrs {}, far_el1", out(reg) first.tp, out(reg) first.far);
                local_jobs = backlog::drain(0, |slice| backlog::run_local(first, slice, false));
                if first.resume_yield(local_jobs != 0) {
                    timed_slice(first);
                    asm!("mrs {}, tpidr_el0", "mrs {}, far_el1", out(reg) first.tp, out(reg) first.far);
                }
            }
        }
    }
    // GO commits a gated launch too: every remote mapping and timer passed
    // READY. Never consume a partial startup or an aborted round. Poll
    // frame ownership separately from the lifetime of each worker.
    let mut copied = 0u8;
    #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
    if independent || (timed && local.is_none() && count > 1
        && GATE.load(Ordering::Acquire) == GO && slices.iter().all(|s| s.run.is_some())) {
        let offset = usize::from(local.is_some());
        let mut selected = local.as_deref();
        let mut pending = mask as u8;
        let mut queued = 0u8;
        loop {
            let mut finished = 0u8;
            for &cpu in cpus {
                if pending & (1 << cpu) == 0 { continue; }
                match MAIL[cpu - 1].stage.load(Ordering::Acquire) {
                    FINISHED => finished |= 1 << cpu,
                    DETACH_FAILED => failed(cpu, DETACH_FAILED),
                    _ => {}
                }
            }
            pending &= !finished;
            if pending == 0 { break; }
            if let Some(first) = selected.take() { returned(0, 0, first); }
            // Prefer a running executor over sending an SGI for the last
            // offer. CPU 0 may take one if it already ran the selected task.
            if let Some(first) = local.as_deref() {
                backlog::migrate_one(0, local_jobs, |other| backlog::run_local(first, &mut *other, true));
            }
            // Reserve before waking. The worker must report a new FINISHED
            // before the coordinator may clear the queue or reuse its root.
            // Only CPU 0 advances the cursor, across group boundaries.
            static mut FIRST: u32 = 1;
            if let Some((target, source)) = YIELDED.redispatch(mask as u8 & !pending,
                FIRST, &backlog::YIELDED_JOBS, backlog::owner) {
                use dcpu32_microkernel::smp::YieldSource;
                let command = match source {
                    YieldSource::Peer(cpu) => RESUME_PEER | cpu as u32,
                    YieldSource::Job(index) => RESUME_JOB | index as u32,
                };
                FIRST = target as u32 + 1;
                pending |= 1 << target;
                signal(&[target], command);
            }
            let ready = YIELDED.ready_returns() & !copied;
            if ready != 0 {
                for (lane, &cpu) in cpus.iter().enumerate() {
                    if ready & (1 << cpu) == 0 { continue; }
                    collect(cpu, &mut slices[lane]);
                    copied |= 1 << cpu;
                    if MAIL[cpu - 1].stage.load(Ordering::Acquire) != FINISHED {
                        DETACHED[cpu] = DETACHED[cpu].wrapping_add(1);
                    }
                    if !slices[lane].rejected() {
                        returned(lane + offset, cpu, &slices[lane]);
                    }
                }
            }
            if local.is_some() {
                backlog::collect_returns(count + offset, &mut queued, returned);
            }
            if crate::micros().wrapping_sub(start) >= 2_000_000 {
                let cpu = pending.trailing_zeros() as usize;
                failed(cpu, MAIL[cpu - 1].stage.load(Ordering::Acquire));
            }
            core::hint::spin_loop();
        }
    }
    for &cpu in &cpus[..started] {
        let slot = &MAIL[cpu - 1];
        while slot.stage.load(Ordering::Acquire) != FINISHED || psci::affinity(cpu) != i64::from(!resident) {
            if slot.stage.load(Ordering::Acquire) == DETACH_FAILED { failed(cpu, DETACH_FAILED); }
            if crate::micros().wrapping_sub(start) >= 2_000_000 {
                failed(cpu, slot.stage.load(Ordering::Acquire));
            }
            core::hint::spin_loop();
        }
    }
    // FINISHED retires a CPU, not necessarily its original frame.
    #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
    {
        YIELDED.clear();
        backlog::YIELDED_JOBS.clear();
    }
    for (lane, &cpu) in cpus[..started].iter().enumerate() {
        if copied & (1 << cpu) == 0 { collect(cpu, &mut slices[lane]); }
    }
    ROUND_ACTIVE.store(0, Ordering::Release);
    if started != count { stop_workers(); return None; }
    Some(independent)
}

unsafe fn collect(cpu: usize, dst: &mut Slice) {
    let result = MAIL[cpu - 1].slice.get().cast::<Slice>().read();
    if result.ttbr != dst.ttbr { failed(cpu, 4); }
    *dst = result;
}

#[cfg(feature = "irq-test")]
pub unsafe fn reject_last_launch<const N: usize>(cpus: [usize; N], mut inputs: [Slice; N]) -> bool {
    let mut started = 0;
    let result = dispatch_with(&cpus, &mut inputs, RESIDENT, |cpu| {
        if started + 1 == N || !start_worker(cpu) { return false; }
        started += 1;
        true
    }, &mut |_, _, _| unreachable!());
    result.is_none() && started + 1 == N && !workers_parked()
}

pub unsafe fn run_group<const N: usize>(
    cpus: [usize; N], mut inputs: [Slice; N], resident: bool,
) -> Result<[Slice; N], u32> {
    run_batch(&cpus, &mut inputs, resident, &mut |_, _, _| {})?;
    Ok(inputs)
}

// Cached kernel BSS is mapped in both idle and user roots. The uncached
// PSCI mailbox is unsuitable for exclusive read-modify-write instructions.
#[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
mod backlog {
    use super::*;
    use dcpu32_microkernel::smp::{QueuePlan, RunQueues};
    use core::cell::UnsafeCell;
    use core::mem::MaybeUninit;

    struct Job {
        slice: UnsafeCell<MaybeUninit<Slice>>,
        cpu: AtomicU32,
    }

    // CPU 0 initializes the frame before publishing its unique bit. Only
    // the winner mutates it until it publishes a detached yield. Only
    // the thief may then write it. The last writer publishes the result.
    unsafe impl Sync for Job {}
    static JOBS: [Job; PEERS] = [const { Job {
        slice: UnsafeCell::new(MaybeUninit::uninit()), cpu: AtomicU32::new(0),
    } }; PEERS];
    static READY: RunQueues = RunQueues::EMPTY;
    use dcpu32_microkernel::smp::YieldQueue;
    pub(super) static YIELDED_JOBS: YieldQueue = YieldQueue::EMPTY;

    pub(super) fn owner(index: usize) -> usize {
        JOBS[index].cpu.load(Ordering::Acquire) as usize
    }

    pub(super) fn frame(index: usize) -> *mut Slice {
        JOBS[index].slice.get().cast::<Slice>()
    }

    // Job indices and mailbox CPU numbers are independent namespaces.
    // Skip every job run here and the worker's own first frame.
    pub(super) fn migrate_one(cpu: usize, ran: u8, mut run: impl FnMut(*mut Slice)) -> bool {
        YIELDED_JOBS.run_one_except(ran, |i| run(frame(i)))
            || YIELDED.run_one_except(1 << cpu, |source| run(MAIL[source - 1].slice.get().cast::<Slice>()))
    }

    pub(super) unsafe fn collect_returns(base: usize, copied: &mut u8, returned: &mut ReturnFrame<'_>) {
        let mut ready = YIELDED_JOBS.ready_returns() & !*copied;
        *copied |= ready;
        while ready != 0 {
            let i = ready.trailing_zeros() as usize;
            ready &= ready - 1;
            let job = &JOBS[i];
            let slice = (*job.slice.get()).assume_init_ref();
            if !slice.rejected() {
                returned(base + i, job.cpu.load(Ordering::Acquire) as usize, slice);
            }
        }
    }

    pub(super) unsafe fn drain(cpu: usize, mut run: impl FnMut(&mut Slice)) -> u8 {
        let mut ran = 0;
        while let Some(index) = READY.take(cpu) {
            let job = &JOBS[index];
            let slice = (*job.slice.get()).assume_init_mut();
            run(slice);
            if slice.rc == 0 { ran |= 1 << index; }
            job.cpu.store(cpu as u32, Ordering::Release);
            // Both executors have restored or detached the root here.
            // Leave job.cpu unchanged so the first interval bills its owner.
            if slice.can_offer() { YIELDED_JOBS.offer(index); }
            else { YIELDED_JOBS.publish_return(index); }
        }
        ran
    }

    // CPU 0 returns the first trap directly. Any additional traps are
    // delayed peer returns, even when executed here. Restore the selected
    // root and its architectural state before the coordinator runs again.
    pub(super) unsafe fn run_local(first: &Slice, slice: &mut Slice, resume: bool) {
        #[cfg(feature = "virt-process")]
        let (ctl, compare) = crate::gic::timer_state();
        mmu::activate_user(slice.ttbr);
        let rc = slice.mapping.map_or(2, |mapping| mapping.check());
        // A queue job can be rejected before entry. A migrated task
        // already ran, so a failed check must preserve its original SVC.
        if !resume { slice.rc = rc; }
        if rc == 0 && (!resume || slice.resume_yield(true)) {
            if resume { slice.migrated_to = Some(0); }
            asm!("msr tpidr_el0, {}", "isb", in(reg) slice.tp);
            timed_slice(slice);
            asm!("mrs {}, tpidr_el0", "mrs {}, far_el1", out(reg) slice.tp, out(reg) slice.far);
        }
        mmu::activate_user(first.ttbr);
        asm!("msr tpidr_el0, {}", "msr far_el1, {}", "isb", in(reg) first.tp, in(reg) first.far);
        // An enabled compare can expire during the extra slice.
        #[cfg(feature = "virt-process")]
        asm!("msr cntv_cval_el0, {}", "msr cntv_ctl_el0, {}", "isb",
             in(reg) compare, in(reg) ctl & 3);
    }

    pub(super) unsafe fn run(cpus: &[usize], first: &mut [Slice], extra: &mut [Slice],
                             hints: &[u32], owners: &mut [usize], returned: &mut ReturnFrame<'_>) -> Result<QueuePlan, u32> {
        let mask = cpus.iter().fold(0u8, |mask, &cpu| mask | (1 << cpu)) & !1;
        if extra.len() > JOBS.len() || extra.len() != hints.len() || owners.len() != extra.len()
            || mask.count_ones() < 2 { return Err(1); }
        let n = first.len() + extra.len();
        if n > PEERS + 1 || first.len() != cpus.len() { return Err(1); }
        let mut timers = [first[0].timer.ok_or(1u32)?; PEERS + 1];
        for (dst, slice) in timers.iter_mut().zip(first.iter().chain(extra.iter())) {
            *dst = slice.timer.ok_or(1u32)?;
        }
        let plan = QueuePlan::balance(cpus, hints, &mut timers[..n]);
        for (slice, timer) in first.iter_mut().chain(extra.iter_mut()).zip(timers) {
            slice.timer = Some(timer);
        }
        for (i, slice) in extra.iter().enumerate() {
            if slice.timer.is_none() || slice.frame.pstate & 0x80 != 0
                || first.iter().chain(&extra[..i]).any(|other| other.ttbr << 16 == slice.ttbr << 16)
            { return Err(1); }
            JOBS[i].slice.get().cast::<Slice>().write(*slice);
            JOBS[i].cpu.store(u32::MAX, Ordering::Relaxed);
        }
        READY.publish(&plan);
        let base = first.len();
        let result = run_batch(cpus, first, true, &mut |i, cpu, slice| {
            if i >= base && (extra[i - base].ttbr != slice.ttbr || !cpus.contains(&cpu)) {
                failed(cpu, 4);
            }
            returned(i, cpu, slice);
        });
        READY.clear();
        result?;
        for (i, slice) in extra.iter_mut().enumerate() {
            let cpu = owner(i);
            assert!(cpus.contains(&cpu));
            let out = JOBS[i].slice.get().cast::<Slice>().read();
            if out.ttbr != slice.ttbr { failed(cpu, 4); }
            // A rejected mapping did not enter EL0. Leave that task ready
            // without discarding the other tasks' already executed traps.
            owners[i] = if out.rc == 0 { cpu } else { usize::MAX };
            *slice = out;
        }
        Ok(plan)
    }
}

#[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
pub unsafe fn run_queued(cpus: &mut [usize], inputs: &mut [Slice], lanes: usize,
                         hints: &[u32], returned: &mut ReturnFrame<'_>) -> Result<dcpu32_microkernel::smp::QueuePlan, u32> {
    let (active, owners) = cpus.split_at_mut(lanes);
    let (first, extra) = inputs.split_at_mut(lanes);
    backlog::run(active, first, extra, hints, owners, returned)
}

pub unsafe fn run_batch(cpus: &[usize], inputs: &mut [Slice], resident: bool,
                        returned: &mut ReturnFrame<'_>) -> Result<(), u32> {
    const BASE: u64 = (1 << 48) - 1;
    if !(2..=MAIL.len() + 1).contains(&inputs.len()) { return Err(1); }
    for (i, input) in inputs.iter().enumerate() {
        if inputs[..i].iter().any(|other| other.ttbr & BASE == input.ttbr & BASE) { return Err(1); }
    }
    if !cfg!(any(feature = "irq-test", feature = "virt-process", feature = "tablet-smp")) && resident && inputs.iter().any(|s| s.frame.pstate & 0x80 == 0) { return Err(1); }
    let mode = if resident { RESIDENT } else { ENTER };
    let independent = dispatch_with(cpus, inputs, mode, |cpu| start_worker(cpu), returned).ok_or(2u32)?;
    #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
    if independent {
        STARTS[0] = STARTS[0].wrapping_add(1);
        STARTS[1] = STARTS[1].wrapping_add(inputs.iter().filter(|s| s.rejected()).count() as u32);
        // Other tasks may have entered EL0. Retire their traps even if
        // the selected worker rejected its mapping before entry.
        return Ok(());
    }
    if let Some(failed) = inputs.iter().find(|r| r.rc != 0) {
        stop_workers();
        return Err(10 + failed.rc);
    }
    Ok(())
}

/// The caller clears the two shared flags and owns both private marker
/// words. Both workers must observe the peer before either can pass.
pub unsafe fn pair(cpus: [usize; 2], roots: [u64; 2], sp: usize, flags: usize,
                   markers: [*mut u64; 2]) -> u32 {
    extern "C" { fn pair_client(); fn pair_end(); }
    if markers[0] == markers[1] { return 1; }
    let saved = markers.map(|p| p.read_volatile());
    let inputs = core::array::from_fn(|i| {
        let mut frame = Frame { sp: sp as u64, pc: pair_client as *const () as u64, ..Frame::EMPTY };
        frame.x[0] = (flags + i * 8) as u64;
        frame.x[1] = (flags + (1 - i) * 8) as u64;
        frame.x[2] = cpus[1 - i] as u64;
        frame.x[19] = cpus[i] as u64;
        frame.fp[31] = u128::from(frame.x[19] + 42) << 64;
        Slice::new(frame, 0x1000 * cpus[i] as u64, roots[i],
                   Some(Mapping { text: fixture(), stack: (sp, markers[i] as usize) }))
    });
    let results = run_group(cpus, inputs, cfg!(feature = "irq-test"));
    let observed = markers.map(|p| p.read_volatile());
    for i in 0..2 { markers[i].write_volatile(saved[i]); }
    let results = match results { Ok(results) => results, Err(rc) => return rc };
    for (i, result) in results.iter().enumerate() {
        let x = result.frame.x;
        if result.esr != 0x56000007 || result.frame.pc != pair_end as *const () as u64
            || x[4] != cpus[1 - i] as u64 { return 3; }
        if x[5] != cpus[i] as u64 || observed[i] != x[5] { return 4; }
        if result.tp != inputs[i].tp || x[6] != result.tp { return 5; }
        let marker = cpus[i] as u64;
        if x[7] != marker + 42 || result.frame.fpsr != marker
            || result.frame.fp[0] != (u128::from(marker) << 64 | u128::from(marker)) { return 10; }
    }
    0
}

/// Virtual and expected physical addresses, supplied only by the kernel.
#[derive(Clone, Copy)]
pub struct Mapping {
    pub text: (usize, usize),
    pub stack: (usize, usize),
}

impl Mapping {
    // Check with the worker's active translations immediately before ERET.
    unsafe fn check(self) -> u32 {
        let (control, read, write, stack): (u64, u64, u64, u64);
        asm!("mrs {control}, sctlr_el1",
             "at s1e0r, {pc}", "isb", "mrs {read}, par_el1",
             "at s1e0w, {pc}", "isb", "mrs {write}, par_el1",
             "at s1e0w, {sp}", "isb", "mrs {stack}, par_el1",
             sp = in(reg) self.stack.0, stack = out(reg) stack,
             pc = in(reg) self.text.0, control = out(reg) control,
             read = out(reg) read, write = out(reg) write);
        let maps = |par: u64, pa: usize| par & 0x0000_ffff_ffff_f001 == pa as u64 & !0xfff;
        if control & 1 == 0 { return 2; }
        if !maps(read, self.text.1) { return 3; }
        if write & 1 == 0 { return 4; }
        if !maps(stack, self.stack.1) { return 9; }
        0
    }
}

pub unsafe fn translate(cpu: usize, ttbr: u64, text: (usize, usize), stack: (usize, usize)) -> u32 {
    let frame = Frame { sp: stack.0 as u64, pc: text.0 as u64, ..Frame::EMPTY };
    let input = Slice::new(frame, 0, ttbr, Some(Mapping { text, stack }));
    dispatch_lanes([cpu], [input], TRANSLATE).map_or(1, |[result]| result.rc)
}

extern "C" { fn slice_client(); fn slice_end(); }

pub fn fixture() -> (usize, usize) {
    let pc = slice_client as *const () as usize;
    (pc, pc)
}

/// sp must map the aligned scratch word seen by CPU 0 at marker.
pub unsafe fn probe(cpu: usize, ttbr: u64, mapping: Mapping, marker: *mut u64) -> u32 {
    let sp = mapping.stack.0;
    let mut frame = Frame { sp: sp as u64, pc: fixture().0 as u64, ..Frame::EMPTY };
    frame.x[19] = cpu as u64;
    let original = marker.read_volatile();
    let result = run(cpu, frame, 0, ttbr, Some(mapping));
    let observed = marker.read_volatile();
    marker.write_volatile(original);
    let result = match result { Ok(slice) => slice, Err(rc) => return rc };
    if result.esr != 0x56000006 { return (result.esr as u32).max(5); }
    if result.frame.pc != slice_end as *const () as u64 { return 6; }
    if result.frame.x[19] != cpu as u64 + 1 || result.tp != result.frame.x[19] { return 7; }
    if observed != result.tp { return 8; }
    0
}
