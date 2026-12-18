//! Exception adapter for the trusted, flat-mapped tablet build.
//! The USB service only observes the application frame. No register writes.
use super::{entry_policy, fault, tablet, Frame, FRAMES};
use core::arch::asm;
use dcpu32_arm64::{board_call::BoardCall, entry_policy::Handoff};
extern "C" {
    static monitor_sp: u8;
}
static mut STOP: Option<u64> = None;
static mut HANDLER: Frame = Frame {
    x: [0; 31],
    sp: 0,
    pc: 0,
    pstate: 0x3c0,
};
// Only expose a copy to the debug service. Trap return always uses FRAMES.
#[link_section = ".snapshot"]
static mut SNAPSHOT: [u64; 34] = [0; 34];
unsafe fn snapshot() -> u64 {
    let dst = &raw mut SNAPSHOT;
    dst.cast::<Frame>().write(FRAMES[0]);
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

pub unsafe fn arm_process(count: usize, mode: BoardCall) -> bool {
    RESULT = [0; 6];
    REQUEST = if count == 8 { Handoff::Armed(mode) } else { Handoff::Idle };
    count == 8
}

pub unsafe fn forked(parent: u32, slot: usize) {
    REQUEST = REQUEST.forked(parent, slot);
}

pub unsafe fn replaced(slot: usize) {
    REQUEST = REQUEST.replaced(slot);
}

pub unsafe fn process_result() -> [u32; 6] {
    REQUEST = Handoff::Idle;
    RESULT
}

pub unsafe fn resume(slot: usize, next: *const Frame) -> Option<crate::handoff::Slice> {
    let request = REQUEST;
    if let Handoff::Pair(parent, child) = request {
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
    asm!("msr tpidr_el0, {}", "msr far_el1, {}", "isb", in(reg) slice.tp, in(reg) slice.far);
    Some(slice)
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
        x: [0; 31],
        sp: (&raw const monitor_sp) as u64,
        pc: 0x40500008,
        pstate: 0x3c0,
    };
    HANDLER.x[0] = snapshot();
    HANDLER.x[1] = esr;
    HANDLER.x[2] = if matches!(class, 0x20 | 0x24) { far } else { 0 };
    Some(&raw const HANDLER)
}
