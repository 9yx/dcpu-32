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

// A returned trap is already past its SVC. Consume it before the scheduler
// can return this process to EL0, even when the POSIX server runs first.
struct Returned {
    slot: usize,
    pid: u32,
    slice: crate::handoff::Slice,
}
static mut RETURNED: Option<Returned> = None;

pub unsafe fn returned_pid(kernel: &crate::Kernel) -> Option<u32> {
    let pending = &mut *(&raw mut RETURNED);
    let r = pending.as_ref()?;
    if kernel.owns_trap(r.pid, r.slot as u32) { return Some(r.pid); }
    *pending = None;
    None
}

pub unsafe fn arm_process(count: usize, mode: BoardCall) -> bool {
    if (&*(&raw const RETURNED)).is_some() { return false; }
    crate::handoff::stop_pair();
    RESULT = [0; 6];
    REQUEST = if count == 8 { Handoff::Armed(mode) } else { Handoff::Idle };
    count == 8
}

pub unsafe fn forked(parent: u32, slot: usize) {
    replaced(slot);
    REQUEST = REQUEST.forked(parent, slot);
}

pub unsafe fn replaced(slot: usize) {
    if matches!(&*(&raw const RETURNED), Some(r) if r.slot == slot) { RETURNED = None; }
    REQUEST = REQUEST.replaced(slot);
    if !matches!(REQUEST, Handoff::Family { .. }) { crate::handoff::stop_pair(); }
}

pub unsafe fn process_result() -> [u32; 6] {
    crate::handoff::stop_pair();
    REQUEST = Handoff::Idle;
    RESULT
}

pub unsafe fn resume(slot: usize, next: *const Frame) -> Option<crate::handoff::Slice> {
    if matches!(&*(&raw const RETURNED), Some(r) if r.slot == slot) {
        let returned = (&mut *(&raw mut RETURNED)).take().unwrap();
        if returned.pid != (&*(&raw const crate::KERNEL)).selected_pid() { fault(); }
        if matches!(REQUEST, Handoff::Family { .. }) { RESULT[5] += 1; }
        else { RESULT[5] |= 2; }
        return Some(returned.slice);
    }
    let request = REQUEST;
    if let Handoff::Family { leader, members } = request {
        if (&*(&raw const RETURNED)).is_some() || RESULT[4] != 0 || RESULT[1] >= 64
            || slot >= 32 || members & (1 << slot) == 0 { return None; }
        let (pid, context) = (&*(&raw const crate::KERNEL)).ordinary_peer()?;
        let peer = context.root as usize;
        if peer >= 32 || members & (1 << peer) == 0 { return None; }
        return match run_users(slot, *next, pid, context, leader) {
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
    run_users(slot, frame, pid, context, parent)
}

unsafe fn run_users(slot: usize, frame: Frame, pid: u32, context: crate::Context, leader: usize)
    -> Result<crate::handoff::Slice, u32>
{
    let peer = context.root as usize;
    if peer >= crate::SLOTS || FRAMES[peer].pc != context.pc as u64 { return Err(16); }
    let mut other = FRAMES[peer];
    crate::apply_reply(&mut other, &context);
    let first = tablet::memory::fork_slice(slot, frame, crate::TP[slot])?;
    let second = tablet::memory::fork_slice(peer, other, crate::TP[peer])?;
    use crate::scheduler::CpuAffinity;
    let [primary, secondary] = tablet::FORK_CPUS.map(|cpu| 1u32 << cpu);
    let hard = primary | secondary;
    let kernel = &*(&raw const crate::KERNEL);
    let pids = [kernel.selected_pid(), pid];
    let preferred = if peer == leader { [secondary, primary] }
        else if slot == leader { [primary, secondary] }
        else { pids.map(|id| kernel.worker_mask(id)) };
    let cpus = CpuAffinity::pair(hard, preferred.map(|preferred| CpuAffinity { hard, preferred }))
        .ok_or(16u32)?;
    let family = matches!(REQUEST, Handoff::Family { .. });
    if family && RESULT[1] != 0 && !crate::handoff::pair_parked() { return Err(18); }
    let [a, b] = crate::handoff::run_pair(cpus, [first, second], family)?;
    for ((id, cpu), slice) in pids.into_iter().zip(cpus).zip([&a, &b]) {
        (&mut *(&raw mut crate::KERNEL)).record_worker(id, cpu, slice.elapsed_us());
    }
    // Once either context ran, both actual returns must be dispatched.
    // Diagnostic mismatches below can never retry a pre-fork frame.
    let overlap = a.end.min(b.end).saturating_sub(a.start.max(b.start));
    let rc = if [a, b].iter().any(|r| r.esr != 0x56000000
        || !(0x42001004..=0x42200000).contains(&r.frame.pc)
        || !tablet::memory::child_stack(r.frame.sp)) || a.tp != first.tp || b.tp != second.tp { 17 } else { 0 };
    if family {
        RESULT[0] |= (1 << slot) | (1 << peer);
        RESULT[1] += 1;
        RESULT[2] += u32::from(frame.pc != other.pc);
        RESULT[3] += u32::from(slot != leader && peer != leader);
        RESULT[4] = rc;
        RESULT[5] += 1;
    } else {
        let (p, c) = if slot == leader { (a.frame.pc, b.frame.pc) } else { (b.frame.pc, a.frame.pc) };
        RESULT = [p as u32, c as u32, overlap.min(u32::MAX as u64) as u32, first.tp as u32, rc, 1];
    }
    RETURNED = Some(Returned { slot: peer, pid, slice: b });
    Ok(a)
}

pub unsafe fn handle(root: u32, saved: &Frame, esr: u64) -> Option<*const Frame> {
    let class = esr >> 26;
    let svc = class == 0x15;
    let op = esr & 0xffff;
    if svc && op == 7 && (root == 1 || matches!(STOP, Some(_))) {
        tablet::bootloader();
        HANDLER = *saved;
        return Some(&raw const HANDLER);
    }
    if svc {
        if let Some(call) = entry_policy::board_call(root, saved.pc, op) {
            HANDLER = *saved;
            tablet::board_call(call, &mut *(&raw mut HANDLER.x));
            return Some(&raw const HANDLER);
        }
    }
    if root == 1 && svc && op == 3 {
        HANDLER = *saved;
        HANDLER.x[0] = snapshot();
        return Some(&raw const HANDLER);
    }
    if root != 1 && svc && op == 8 && entry_policy::boot_code(saved.pc) {
        HANDLER = *saved;
        HANDLER.x[0] = tablet::publish(saved.x[0] == 1) as u64;
        if root >= 2 && saved.x[0] == 1 && HANDLER.x[0] == 1 {
            REQUEST = REQUEST.published(root as usize);
        }
        return Some(&raw const HANDLER);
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
        return Some(&raw const FRAMES[0]);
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
    FRAMES[0] = *saved;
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
    Some(&raw const HANDLER)
}
