//! Exception adapter for the trusted, flat-mapped tablet build.
//! The USB service only observes the application frame. No register writes.
use super::{entry_policy, fault, tablet, Frame, FRAMES};
use core::arch::asm;
use dcpu32_arm64::{board_call::BoardCall, entry_policy::Handoff};
extern "C" {
    static monitor_sp: u8;
}
static mut STOP: Option<u64> = None;
static mut HANDLER: Frame = Frame::EMPTY;
// Only expose a copy to the debug service. Trap return always uses FRAMES.
#[link_section = ".snapshot"]
static mut SNAPSHOT: [u64; 34] = [0; 34];
unsafe fn snapshot() -> u64 {
    let dst = &raw mut SNAPSHOT;
    // Export only x0..x30, sp, pc and pstate. Never overwrite the snapshot
    // with an extended frame or expose vector contents to the monitor.
    core::ptr::copy_nonoverlapping((&raw const FRAMES[0]).cast::<u64>(), dst.cast::<u64>(), 34);
    dst as u64
}
const SS: u64 = 1 << 21;
const MASK_DEBUG: u64 = 1 << 9;

unsafe fn stepping(enable: bool) {
    // BRK works even with the core's OS lock set. Software step needs it clear.
    if enable {
        asm!("msr oslar_el1, xzr", "isb");
    }
    let mut m: u64;
    asm!("mrs {}, mdscr_el1",out(reg)m);
    m = (m & !1) | enable as u64;
    asm!("msr mdscr_el1, {}", "isb",in(reg)m);
}

// Only the boot console may arm one direct child. Reading the result
// cancels the request even if lookup, fork or loading failed.
static mut NEXT_CPU: usize = 1;
static mut NEXT_APP: usize = 4;
static mut REQUEST: Handoff = Handoff::Idle;
static mut RESULT: [u32; 6] = [0; 6];
static mut WIDTH: u32 = 0;
static mut PEAK: u32 = 0;
static mut EXPECTED_TRAPS: u32 = 0;

use crate::handoff::{Returns, PEERS};
static mut RETURNED: Returns = Returns::EMPTY;
#[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
pub static mut PIPELINED: [u32; 3] = [0; 3];

#[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
static mut WORKERS: u32 = 0;
#[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
static mut QUEUED: u32 = 0;

#[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
static mut LIMITED: u32 = 0;
#[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
static mut LOCAL_QUEUED: u32 = 0;
#[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
pub unsafe fn queue_stats() -> [u32; 4] { [WORKERS, QUEUED, LIMITED, LOCAL_QUEUED] }

#[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
pub unsafe fn set_workers(count: usize) {
    WORKERS = (1 << count) - 2;
}

#[cfg(feature = "worker-probe")]
pub unsafe fn arm_workers() -> bool {
    if !matches!(REQUEST, Handoff::Idle) || !(&*(&raw const RETURNED)).is_empty()
        || !crate::gic::worker_route(true) { return false; }
    RESULT = [0; 6];
    set_workers(3); // CPU 0 stays cooperative. Only CPUs 1 and 2 run timed slices.
    true
}

#[cfg(feature = "tablet-smp")]
static mut STATS: [u32; 8] = [0; 8];
#[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
static mut FULL: [u32; 8] = [0; 8];

#[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
pub unsafe fn full_stats() -> [u32; 8] { FULL }

#[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
static mut RUNTIME_US: [u32; 8] = [0; 8];
#[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
pub unsafe fn worker_runtime() -> [u32; 8] { RUNTIME_US }

#[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
static mut YIELDS: [u32; 8] = [0; 8];
#[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
pub unsafe fn worker_yields() -> [u32; 8] { YIELDS }

#[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
static mut STEALS: [u32; 8] = [0; 8];
#[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
pub unsafe fn worker_steals() -> [u32; 8] { STEALS }

#[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
static mut REPEAT_STEALS: [u32; 8] = [0; 8];
#[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
pub unsafe fn repeat_steals() -> [u32; 8] { REPEAT_STEALS }

#[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
static mut BACKLOG_STEALS: [u32; 8] = [0; 8];
#[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
pub unsafe fn backlog_steals() -> [u32; 8] { BACKLOG_STEALS }

#[cfg(all(feature = "tablet-smp", not(feature = "worker-probe")))]
pub unsafe fn local_irq(pc: u64) {
    if (0x42001000..0x42200000).contains(&pc) {
        FULL[2] = FULL[2].wrapping_add(1);
    }
}

#[cfg(all(feature = "tablet-smp", not(feature = "worker-probe")))]
pub unsafe fn dispatch_local(slot: usize, frame: &mut Frame) {
    if slot >= 2 && matches!(REQUEST, Handoff::Idle) && frame.pstate & 0x80 != 0 {
        crate::preemption::dispatch(&*(&raw const crate::KERNEL), frame, crate::micros());
    }
}

#[cfg(feature = "tablet-smp")]
pub unsafe fn worker_stats() -> [u32; 8] { STATS }

pub unsafe fn returned_owners(kernel: &crate::Kernel) -> [(u32, u32); PEERS] {
    (&mut *(&raw mut RETURNED)).owners(kernel)
}

pub unsafe fn arm_process(count: usize, mode: BoardCall) -> bool {
    if !(&*(&raw const RETURNED)).is_empty() { return false; }
    crate::handoff::stop_workers();
    RESULT = [0; 6];
    EXPECTED_TRAPS = 0;
    WIDTH = 0;
    PEAK = 0;
    REQUEST = if count == 8 { Handoff::Armed(mode) } else { Handoff::Idle };
    count == 8
}

pub unsafe fn forked(parent: u32, slot: usize) {
    replaced(slot);
    REQUEST = REQUEST.forked(parent, slot);
}

pub unsafe fn replaced(slot: usize) {
    let _ = (&mut *(&raw mut RETURNED)).remove(slot as u32);
    REQUEST = REQUEST.replaced(slot);
    #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
    if WORKERS != 0 && matches!(REQUEST, Handoff::Idle) { return; }
    if !matches!(REQUEST, Handoff::Family { .. }) { crate::handoff::stop_workers(); }
}

pub unsafe fn process_result() -> [u32; 8] {
    crate::handoff::stop_workers();
    #[cfg(feature = "worker-probe")]
    if WORKERS != 0 {
        WORKERS = 0;
        RESULT[4] = u32::from(!crate::gic::worker_route(false));
        let [a,b,c,d,e,f] = RESULT;
        return [a,b,c,d,e,f,0,0];
    }
    REQUEST = Handoff::Idle;
    if EXPECTED_TRAPS != 0 && RESULT[4] == 0 && RESULT[5] != EXPECTED_TRAPS { RESULT[4] = 19; }
    let [a, b, c, d, e, f] = RESULT;
    [a, b, c, d, e, f, WIDTH, PEAK]
}

pub unsafe fn resume(slot: usize, next: *const Frame) -> Option<crate::handoff::Slice> {
    if let Some((pid, slice)) = (&mut *(&raw mut RETURNED)).remove(slot as u32) {
        if pid != (&*(&raw const crate::KERNEL)).selected_pid() { fault(); }
        if matches!(REQUEST, Handoff::Family { .. }) { RESULT[5] += 1; }
        else if !matches!(REQUEST, Handoff::Idle) { RESULT[5] |= 2; }
        return Some(slice);
    }
    #[cfg(all(feature = "tablet-smp", not(feature = "worker-probe")))]
    if slot == 0 && matches!(REQUEST, Handoff::Idle) && (&*(&raw const RETURNED)).is_empty() {
        crate::handoff::stop_workers();
    }
    let request = REQUEST;
    #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
    if WORKERS != 0 && slot >= 2 && matches!(request, Handoff::Idle)
        && (*next).pc == u64::from(crate::CURRENT.unwrap().pc) {
        let mut batch = [(0, crate::CURRENT.unwrap()); PEERS + 1];
        let kernel = &*(&raw const crate::KERNEL);
        let owners = returned_owners(kernel);
        let pending = owners.iter().filter(|&&(pid, _)| pid != 0).count();
        if cfg!(feature = "worker-probe") && pending != 0 { return None; }
        // The selected frame returns directly. Each new peer needs one
        // free slot even if all old traps remain pending through this run.
        let limit = if cfg!(feature = "worker-probe") { 2 } else { batch.len() - pending };
        let width = kernel.ordinary_prefix(&mut batch[..limit], &owners);
        #[cfg(all(feature = "tablet-smp", not(feature = "worker-probe")))]
        {
            // ARE survives worker power-off. Never replay a partial transition.
            static mut ROUTED: bool = false;
            if !ROUTED {
                if !crate::gic::worker_route(true) {
                    WORKERS = 0;
                    return None;
                }
                ROUTED = true;
            }
        }
        if width >= 2 {
            // A rejected selected lane never entered EL0. Keep the original
            // local frame and timer. run_users already saved every peer trap.
            let selected = run_users(slot, *next, &batch[1..width], None).ok()?;
            if pending != 0 && !selected.rejected() {
                PIPELINED[0] = PIPELINED[0].wrapping_add(1);
                PIPELINED[1] = PIPELINED[1].wrapping_add(pending as u32);
            }
            return (!selected.rejected()).then_some(selected);
        }
    }
    if let Handoff::Family { leader, members } = request {
        if !(&*(&raw const RETURNED)).is_empty() || RESULT[4] != 0 || RESULT[1] >= 64
            || slot >= 32 || members & (1 << slot) == 0 { return None; }
        let mut batch = [(0, crate::CURRENT.unwrap()); PEERS + 1];
        let count = (&*(&raw const crate::KERNEL)).ordinary_prefix(&mut batch[..7], &[]);
        let width = batch[..count].iter().take_while(|(_, ctx)|
            ctx.root < 32 && members & (1 << ctx.root) != 0).count();
        if width < 2 { return None; }
        return match run_users(slot, *next, &batch[1..width], Some(leader)) {
            Ok(slice) => Some(slice),
            Err(rc) => { RESULT[4] = rc; None }
        };
    }
    if let Handoff::Pair(parent, child, mode) = request {
        if mode == BoardCall::ArmForkRun {
            if slot != parent && slot != child { return None; }
            REQUEST = Handoff::Idle;
            return match fork_run(parent, child, slot, *next) {
                Ok(slice) => Some(slice),
                Err(rc) => { RESULT[4] = rc; None }
            };
        }
        if slot == child {
            REQUEST = Handoff::Idle;
            let rc = tablet::memory::probe_pair(parent, child);
            RESULT = [parent as u32, child as u32, rc, 0, 0, 0];
        }
        return None;
    }
    let (mode, completed) = request.selected(slot)?;
    REQUEST = Handoff::Idle;
    let frame = *next;
    let (ttbr, tp): (u64, u64);
    asm!("mrs {}, ttbr0_el1", "mrs {}, tpidr_el0", out(reg) ttbr, out(reg) tp);
    if mode == BoardCall::ArmChildTest {
        let [mask, slot, rc] = tablet::memory::probe_child(slot, ttbr);
        RESULT = [mask, slot, rc, 0, 0, 0];
        // Resume the original publication frame on CPU 0.
        return None;
    }
    let repeat = mode == BoardCall::ArmMigration;
    let app = mode == BoardCall::ArmAppTest;
    let cpu = if repeat { completed as usize + 1 } else if app { NEXT_APP } else { NEXT_CPU };
    if repeat && completed != 0 && tp != u64::from(RESULT[4]) {
        RESULT[5] = 12;
        return None;
    }
    let mapping = if app || repeat {
        match tablet::memory::entry_mapping(slot, ttbr, frame.sp) {
            Ok(mapping) => Some(mapping),
            Err(rc) => { RESULT[5] = rc; return None; }
        }
    } else { None };
    let slice = match crate::handoff::run(cpu, frame, tp, ttbr, mapping) {
        Ok(slice) => slice,
        Err(rc) => { RESULT[5] = rc; return None; }
    };
    let kernel = &mut *(&raw mut crate::KERNEL);
    kernel.record_worker(kernel.selected_pid(), cpu, slice.elapsed_us());
    let pc = slice.frame.pc;
    let rc = if (app || repeat) && !tablet::memory::child_stack(slice.frame.sp) { 11 }
        else if repeat && completed != 0 && slice.tp != tp { 12 }
        else if repeat && (!(0x42001004..=0x42200000).contains(&pc) || pc & 3 != 0) { 13 }
        else { 0 };
    let success = rc == 0 && slice.esr == 0x56000000;
    if repeat {
        let mask = RESULT[0] | (1 << cpu);
        RESULT = [mask, completed + 1, pc as u32, slice.esr as u32, slice.tp as u32, rc];
        REQUEST = request.returned(success);
    } else {
        RESULT = [cpu as u32, pc as u32, slice.esr as u32,
                  slice.frame.sp as u32, slice.tp as u32, rc];
        if app {
            if success { NEXT_APP = 4 + (cpu + 1) % 4; }
        } else {
            NEXT_CPU = cpu % 3 + 1;
        }
    }
    Some(slice)
}

unsafe fn fork_run(parent: usize, child: usize, slot: usize, frame: Frame)
    -> Result<crate::handoff::Slice, u32>
{
    let (pid, context) = (&*(&raw const crate::KERNEL)).fork_peer(parent, child).ok_or(15u32)?;
    let peer = if slot == parent { child } else { parent };
    if context.root as usize != peer || context.pc as u64 != frame.pc
        || crate::TP[peer] != crate::TP[slot] { return Err(16); }
    run_users(slot, frame, &[(pid, context)], Some(parent))
}

// CPU 0 is the sole writer, including when unrelated workers are running.
#[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
pub static mut FINISHES: [u32; 5] = [0; 5];

#[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
unsafe fn submit_selected_call(pid: u32, home: usize, slice: &crate::handoff::Slice, lanes: usize) -> bool {
    let f = &slice.frame;
    if !dcpu32_arm64::paired::register_call(slice.esr, f.pc, f.x[8], f.x[0]) {
        return false;
    }
    let mut context = crate::CURRENT.unwrap();
    let kernel = &*(&raw const crate::KERNEL);
    if crate::capture_syscall(&mut context, f, kernel.in_application_group())
        != dcpu32_arm64::paired::Admission::Dispatch || !kernel.can_submit_worker_call(pid, &context) {
        return false;
    }
    finish_frame(0, home, slice, pid, context.root, lanes);
    let kernel = &mut *(&raw mut crate::KERNEL);
    let entered = crate::micros();
    #[cfg(feature = "virt-process")]
    crate::preemption::enter_kernel(false);
    kernel.account_joined_trap(true);
    crate::submit_syscall(kernel, context, entered);
    FINISHES[4] = FINISHES[4].wrapping_add(1);
    true
}

unsafe fn finish_frame(i: usize, home: usize, slice: &crate::handoff::Slice,
                       pid: u32, root: u32, lanes: usize) {
    #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
    if i != 0 && slice.run.is_some() { FINISHES[1] = FINISHES[1].wrapping_add(1); }
    #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
    if slice.denials != 0 {
        FULL[3] = FULL[3].wrapping_add(slice.denials);
        FULL[4] = FULL[4].wrapping_add(u32::from(slice.esr == u64::MAX));
    }
    #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
    if slice.queries != 0 {
        FULL[5] = FULL[5].wrapping_add(slice.queries);
        FULL[6] = FULL[6].wrapping_add(u32::from(slice.esr == u64::MAX));
    }
    let cpu = slice.migrated_to.map_or(home, usize::from);
    let kernel = &mut *(&raw mut crate::KERNEL);
    if let Some(run) = slice.run {
        let irq = i != 0 && slice.esr == u64::MAX && slice.frame.pc <= u32::MAX as u64
            && !cfg!(feature = "worker-probe");
        let (before, elapsed) = if irq {
            kernel.commit_worker_irq(pid, root, cpu, run, slice.frame.pc as u32)
        } else {
            kernel.commit_worker(pid, root, cpu, run)
        }.expect("stale worker accounting");
        #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
        {
            RUNTIME_US[cpu] = RUNTIME_US[cpu].wrapping_add(elapsed);
            if let Some(first) = before {
                if i >= lanes && home != cpu {
                    BACKLOG_STEALS[cpu] = BACKLOG_STEALS[cpu].wrapping_add(1);
                }
                RUNTIME_US[home] = RUNTIME_US[home].wrapping_add(first);
                let count = if home == cpu { &mut YIELDS[cpu] } else { &mut STEALS[cpu] };
                *count = count.wrapping_add(1);
            }
            if irq {
                // The worker has detached and stopped its timer. Preserve
                // every register on both local and remote re-entry.
                let slot = root as usize;
                FRAMES[slot] = slice.frame;
                crate::TP[slot] = slice.tp;
                crate::INTERRUPTED[slot] = true;
                PIPELINED[2] = PIPELINED[2].wrapping_add(1);
                return;
            }
        }
    } else {
        kernel.record_worker(pid, cpu, slice.elapsed_us());
    }
    if i != 0 { (&mut *(&raw mut RETURNED)).insert(pid, root, *slice); }
}

unsafe fn run_users(slot: usize, frame: Frame, peers: &[(u32, crate::Context)], leader: Option<usize>)
    -> Result<crate::handoff::Slice, u32>
{
    use crate::scheduler::CpuAffinity;
    let family = matches!(REQUEST, Handoff::Family { .. });
    let count = peers.len() + 1;
    let first = tablet::memory::fork_slice(slot, frame, crate::TP[slot])?;
    let mut slices = [first; PEERS + 1];
    let mut pids = [(&*(&raw const crate::KERNEL)).selected_pid(); PEERS + 1];
    let mut roots = [slot; PEERS + 1];
    for (i, &(pid, context)) in peers.iter().enumerate() {
        let peer = context.root as usize;
        if peer >= crate::SLOTS || FRAMES[peer].pc != context.pc as u64 { return Err(16); }
        let mut other = FRAMES[peer];
        #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
        let reply = !crate::INTERRUPTED[peer];
        #[cfg(not(any(feature = "virt-process", feature = "tablet-smp")))]
        let reply = true;
        if reply { crate::apply_reply(&mut other, &context); }
        slices[i + 1] = tablet::memory::fork_slice(peer, other, crate::TP[peer])?;
        pids[i + 1] = pid;
        roots[i + 1] = peer;
    }
    let slices = &mut slices[..count];
    let roots = &roots[..count];
    let different = slices.iter().any(|s| s.frame.pc != frame.pc);
    let [primary, secondary] = tablet::FORK_CPUS.map(|cpu| 1u32 << cpu);
    let available = if family { 0xfe } else { primary | secondary };
    #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
    let available = if leader.is_none() { WORKERS } else { available };
    let workers = available.count_ones() as usize;
    let full = leader.is_none() && workers >= 2 && count > workers;
    let available = if full { available | 1 } else { available };
    let mut tasks = [CpuAffinity { hard: available, preferred: 0 }; PEERS + 1];
    for (i, &root) in roots.iter().enumerate() {
        #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
        if leader.is_none() {
            let kernel = &mut *(&raw mut crate::KERNEL);
            let (timer, run) = kernel.prepare_worker(pids[i], root as u32).ok_or(16u32)?;
            slices[i].run = Some(run);
            slices[i].preempt_after(timer);
        }
        if full { tasks[i].hard = if i == 0 { 1 } else { available & !1 }; }
        if Some(root) == leader { tasks[i].hard = primary; }
        else { tasks[i].preferred = (&*(&raw const crate::KERNEL)).worker_mask(pids[i]); }
    }
    let lanes = count.min(available.count_ones() as usize);
    let mut cpus = CpuAffinity::place::<{ PEERS + 1 }>(available, &tasks[..lanes]).ok_or(16u32)?;
    if family && RESULT[1] != 0 && !crate::handoff::workers_parked() { return Err(18); }
    let mut retired = 0u32;
    let mut early = |i: usize, cpu: usize, slice: &crate::handoff::Slice| {
        if i == 0 {
            #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
            if submit_selected_call(pids[0], cpu, slice, lanes) { retired |= 1; }
            return;
        }
        finish_frame(i, cpu, slice, pids[i], roots[i] as u32, lanes);
        retired |= 1 << i;
        #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
        {
            FINISHES[0] = FINISHES[0].wrapping_add(1);
            FINISHES[2] = FINISHES[2].wrapping_add(u32::from(slice.migrated_to.is_some()));
            FINISHES[3] = FINISHES[3].wrapping_add(u32::from(i >= lanes));
        }
    };
    if lanes == count {
        crate::handoff::run_batch(&cpus[..count], slices, family || leader.is_none(), &mut early)?;
    } else {
        if leader.is_some() { return Err(16); }
        #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
        {
            let hints = tasks.map(|task| task.preferred);
            let plan = crate::handoff::run_queued(&mut cpus[..count], slices, lanes, &hints[lanes..count], &mut early)?;
            LIMITED = LIMITED.wrapping_add(plan.limited);
            FULL[7] = FULL[7].wrapping_add(plan.redirected);
            for &cpu in &cpus[lanes..count] {
                if cpu != usize::MAX { QUEUED = QUEUED.wrapping_add(1); }
                if cpu == 0 { LOCAL_QUEUED = LOCAL_QUEUED.wrapping_add(1); }
            }
        }
        #[cfg(not(any(feature = "virt-process", feature = "tablet-smp")))]
        return Err(16);
    }

    slices[0].submitted = retired & 1 != 0;
    // A warm independent launch can reject a remote mapping after other
    // tasks entered EL0. Leave that task ready, just like a rejected queue job.
    for (cpu, slice) in cpus[..lanes].iter_mut().zip(slices.iter()) {
        if slice.rejected() { *cpu = usize::MAX; }
    }
    #[cfg(feature = "tablet-smp")]
    if leader.is_none() {
        let peak = dcpu32_arm64::batch::peak_overlap(slices, |s| (s.start, s.end));
        if peak == 8 { FULL[0] = FULL[0].wrapping_add(1); }
        if peak >= 7 { STATS[0] = STATS[0].wrapping_add(1); }
        #[cfg(feature = "worker-probe")]
        {
            RESULT[2] += 1;
            RESULT[3] += u32::from(peak == 2);
        }
        for (i, slice) in slices.iter().enumerate() {
            if cpus[i] != usize::MAX && slice.esr == u64::MAX && (0x42001000..0x42200000).contains(&slice.frame.pc) {
                let cpu = slice.migrated_to.map_or(cpus[i], usize::from);
                let counter = if cpu == 0 { &mut FULL[1] } else { &mut STATS[cpu] };
                *counter = counter.wrapping_add(1);
                #[cfg(feature = "worker-probe")]
                { RESULT[cpu - 1] += 1; }
            }
        }
    }
    // Complete the remaining frames once, including any unclaimed offers.
    #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
    let mut destinations = 0u8;
    for (i, slice) in slices.iter().enumerate() {
        // Count actual extra migrations per destination, including early
        // returns. Expired claims have no destination.
        #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
        if let Some(cpu) = slice.migrated_to {
            if destinations & (1 << cpu) != 0 {
                let count = &mut REPEAT_STEALS[cpu as usize];
                *count = count.wrapping_add(1);
            }
            destinations |= 1 << cpu;
        }
        if cpus[i] == usize::MAX || retired & (1 << i) != 0 { continue; }
        finish_frame(i, cpus[i], slice, pids[i], roots[i] as u32, lanes);
    }
    let Some(leader) = leader else { return Ok(slices[0]); };
    let rc = if slices.iter().zip(roots).any(|(r, &root)| r.esr != 0x56000000
        || !(0x42001004..=0x42200000).contains(&r.frame.pc)
        || !tablet::memory::child_stack(r.frame.sp) || r.tp != crate::TP[root]) { 17 } else { 0 };
    let a = slices[0];
    if family {
        for &root in roots { RESULT[0] |= 1 << root; }
        RESULT[1] += 1;
        RESULT[2] += u32::from(different);
        RESULT[3] += u32::from(!roots.contains(&leader));
        RESULT[4] = rc;
        RESULT[5] += 1;
        EXPECTED_TRAPS += count as u32;
        WIDTH = WIDTH.max(count as u32);
        PEAK = PEAK.max(dcpu32_arm64::batch::peak_overlap(slices, |s| (s.start, s.end)));
    } else {
        let b = slices[1];
        let overlap = a.end.min(b.end).saturating_sub(a.start.max(b.start));
        let (p, c) = if slot == leader { (a.frame.pc, b.frame.pc) } else { (b.frame.pc, a.frame.pc) };
        RESULT = [p as u32, c as u32, overlap.min(u32::MAX as u64) as u32, first.tp as u32, rc, 1];
    }
    Ok(a)
}

pub unsafe fn handle(root: u32, frame: *mut Frame, esr: u64) -> Option<*mut Frame> {
    let saved = &mut *frame;
    let class = esr >> 26;
    let svc = class == 0x15;
    let op = esr & 0xffff;
    if svc && op == 7 && (root == 1 || matches!(STOP, Some(_))) {
        tablet::bootloader();
        return Some(frame);
    }
    if svc {
        if let Some(call) = entry_policy::board_call(root, saved.pc, op) {
            tablet::board_call(call, &mut saved.x);
            return Some(frame);
        }
    }
    if root == 1 && svc && op == 3 {
        saved.x[0] = snapshot();
        return Some(frame);
    }
    if root != 1 && svc && op == 8 && entry_policy::boot_code(saved.pc) {
        let publish = saved.x[0] == 1;
        saved.x[0] = tablet::publish(publish) as u64;
        if root >= 2 && publish && saved.x[0] == 1 {
            REQUEST = REQUEST.published(root as usize);
        }
        return Some(frame);
    }
    if root != 0 {
        return None;
    }
    if let Some(reason) = STOP {
        if !svc || !matches!(op, 4 | 5) || !matches!(reason, 0x32 | 0x3c) {
            fault();
        }
        STOP = None;
        let f = &mut FRAMES[0];
        if reason == 0x3c {
            f.pc += 4;
        }
        if op == 5 {
            stepping(true);
            f.pstate = (f.pstate | SS) & !MASK_DEBUG;
        } else {
            f.pstate = (f.pstate & !SS) | MASK_DEBUG;
        }
        return Some(&raw mut FRAMES[0]);
    }
    if svc && op != 2 {
        // A step ending at an IPC boundary must not step the server.
        if saved.pstate & MASK_DEBUG == 0 {
            stepping(false);
        }
        return None;
    }
    if saved.pc < 0x40500000 {
        return None;
    }
    if class == 0x32 || saved.pstate & MASK_DEBUG == 0 {
        stepping(false);
    }
    STOP = Some(class);
    let far: u64;
    asm!("mrs {}, far_el1",out(reg)far);
    HANDLER = Frame {
        sp: (&raw const monitor_sp) as u64,
        pc: 0x40500008,
        ..Frame::EMPTY
    };
    HANDLER.x[0] = snapshot();
    HANDLER.x[1] = esr;
    HANDLER.x[2] = if matches!(class, 0x20 | 0x24) { far } else { 0 };
    Some(&raw mut HANDLER)
}
