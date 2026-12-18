//! Exception adapter for the trusted, flat-mapped tablet build.
//! The USB service only observes the application frame. No register writes.
use super::{fault, tablet, Frame, FRAMES};
use core::arch::asm;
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

pub unsafe fn handle(root: u32, saved: &Frame, esr: u64) -> Option<*const Frame> {
    let class = esr >> 26;
    let svc = class == 0x15;
    let op = esr & 0xffff;
    if svc && op == 7 && (root == 1 || matches!(STOP, Some(_))) {
        tablet::bootloader();
        HANDLER = *saved;
        return Some(&raw const HANDLER);
    }
    if root == 0 && svc && matches!(op, 27..=31) && (0x40500000..0x40800000).contains(&saved.pc) {
        HANDLER = *saved;
        if op == 30 {
            for (dst, word) in HANDLER.x[..3].iter_mut().zip(tablet::gpu_zap()) {
                *dst = u64::from(word);
            }
            return Some(&raw const HANDLER);
        }
        for (dst, word) in HANDLER.x[..8].iter_mut().zip(tablet::gpu_cp(op)) {
            *dst = u64::from(word);
        }
        return Some(&raw const HANDLER);
    }
    if root == 0 && svc && matches!(op, 25 | 26) && (0x40500000..0x40800000).contains(&saved.pc) {
        HANDLER = *saved;
        HANDLER.x[0] = if op == 25 { tablet::gpu_stage() as u64 } else { tablet::gpu_bind() };
        return Some(&raw const HANDLER);
    }
    if root == 1 && svc && matches!(op, 12..=24) && (0x40500000..0x40800000).contains(&saved.pc) {
        HANDLER = *saved;
        if op == 23 || op == 24 {
            HANDLER.x[0] = 0;
            let report = if op == 24 { tablet::gpu_bank() } else { tablet::gpu_smmu() };
            if let Some(words) = report {
                HANDLER.x[0] = 1;
                for (dst, word) in HANDLER.x[1..8].iter_mut().zip(words) {
                    *dst = u64::from(word);
                }
            }
            return Some(&raw const HANDLER);
        }
        if op == 22 {
            HANDLER.x[0] = 0;
            if let Some(words) = tablet::gpu_sample() {
                HANDLER.x[0] = 1;
                for (dst, word) in HANDLER.x[1..4].iter_mut().zip(words) {
                    *dst = u64::from(word);
                }
            }
            return Some(&raw const HANDLER);
        }
        if op == 20 || op == 21 {
            let (status, words) = tablet::gpu_clocks(op == 21);
            HANDLER.x[0] = status;
            for (dst, word) in HANDLER.x[1..7].iter_mut().zip(words) {
                *dst = u64::from(word);
            }
            return Some(&raw const HANDLER);
        }
        if op == 18 || op == 19 {
            HANDLER.x[0] = tablet::gpu_power(op == 19);
            return Some(&raw const HANDLER);
        }
        if op == 17 {
            for (dst, word) in HANDLER.x[..8].iter_mut().zip(tablet::rpm_headers()) {
                *dst = u64::from(word);
            }
            return Some(&raw const HANDLER);
        }
        if op == 15 || op == 16 {
            HANDLER.x[0] = tablet::rpm_request(op == 16);
            return Some(&raw const HANDLER);
        }
        if op == 13 {
            HANDLER.x[0] = tablet::gpucc_prepare();
            return Some(&raw const HANDLER);
        }
        HANDLER.x[0] = 0;
        if op == 14 {
            if let Some(words) = tablet::rpm_queues() {
                HANDLER.x[0] = 1;
                for (dst, word) in HANDLER.x[1..5].iter_mut().zip(words) {
                    *dst = u64::from(word);
                }
            }
        } else if let Some(words) = tablet::gpucc_snapshot() {
            HANDLER.x[0] = 1;
            for (dst, word) in HANDLER.x[1..8].iter_mut().zip(words) {
                *dst = u64::from(word);
            }
        }
        return Some(&raw const HANDLER);
    }
    if root == 1 && svc && op == 3 {
        HANDLER = *saved;
        HANDLER.x[0] = snapshot();
        return Some(&raw const HANDLER);
    }
    if root != 1 && svc && op == 8 && (0x40500000..0x40800000).contains(&saved.pc) {
        HANDLER = *saved;
        HANDLER.x[0] = tablet::publish(saved.x[0] == 1) as u64;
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
