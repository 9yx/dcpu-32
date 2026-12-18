//! Exception adapter for the trusted, flat-mapped tablet build.
//! The USB service only observes the application frame. No register writes.
use super::{entry_policy, fault, tablet, Frame, FRAMES};
use core::arch::asm;
use dcpu32_arm64::board_call::BoardCall;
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
static mut ARMED: Option<(usize, BoardCall)> = None;
static mut RESULT: [u32; 6] = [0; 6];

pub unsafe fn arm_process(count: usize, mode: BoardCall) -> bool {
    RESULT = [0; 6];
    ARMED = (count == 8).then_some((0, mode));
    count == 8
}

pub unsafe fn bind_child(slot: usize) {
    if let Some((0, mode)) = ARMED { ARMED = Some((slot, mode)); }
}

pub unsafe fn process_result() -> [u32; 6] {
    ARMED = None;
    RESULT
}

unsafe fn migrate(root: usize, frame: Frame) -> Option<*const Frame> {
    let (slot, mode) = ARMED?;
    if root != slot { return None; }
    ARMED = None;
    let (ttbr, tp): (u64, u64);
    asm!("mrs {}, ttbr0_el1", "mrs {}, tpidr_el0", out(reg) ttbr, out(reg) tp);
    if mode == BoardCall::ArmChildTest {
        let [mask, slot, rc] = tablet::memory::probe_child(slot, ttbr);
        RESULT = [mask, slot, rc, 0, 0, 0];
        // Resume the original publication frame on CPU 0.
        return None;
    }
    let app = mode == BoardCall::ArmAppTest;
    let cpu = if app { NEXT_APP } else { NEXT_CPU };
    if app {
        let rc = tablet::memory::check_entry(cpu, slot, ttbr, frame.sp);
        RESULT[5] = if rc == 0 { 1 } else { rc };
        if rc != 0 { return None; }
    }
    let slice = crate::handoff::run(cpu, frame, tp, ttbr)?;
    let rc = if app && !tablet::memory::child_stack(slice.frame.sp) { 11 } else { 0 };
    RESULT = [cpu as u32, slice.frame.pc as u32, slice.esr as u32,
              slice.frame.sp as u32, slice.tp as u32, rc];
    if app {
        if rc == 0 && slice.esr == 0x56000000 { NEXT_APP = 4 + (cpu + 1) % 4; }
    } else {
        NEXT_CPU = cpu % 3 + 1;
    }
    asm!("msr tpidr_el0, {}", "msr far_el1, {}", "isb", in(reg) slice.tp, in(reg) slice.far);
    Some(crate::trap(&slice.frame, slice.esr))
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
            if let Some(next) = migrate(root as usize, HANDLER) { return Some(next); }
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
