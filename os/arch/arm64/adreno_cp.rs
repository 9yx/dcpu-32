//! A610 cold-start diagnostic. Fixed packets only, with bounded waits.
//! Offsets are 32-bit word indices in the A6xx register file.
use super::gpu_memory::{RING, SQE, INIT_END, MODE_END, WRITE_END, FILL_END, MARKER};

const RPTR: usize = 0x806;
const WPTR: usize = 0x807;
const CONTROL: usize = 0x808;
const STATUS: usize = 0x210;
const IRQ: usize = 0x201;
const CP_IRQ: usize = 0x823;
const CP_FAULT: usize = 0x821;

pub trait Core {
    fn read(&mut self, word: usize) -> u32;
    fn write(&mut self, word: usize, value: u32);
    fn wait(&mut self);
    fn healthy(&mut self) -> bool;
    fn result(&mut self) -> [u32; 3];
    fn page_matches(&mut self, filled: bool) -> bool;
}

pub fn snapshot(io: &mut impl Core) -> [u32; 7] {
    [CONTROL, RPTR, WPTR, STATUS, IRQ, CP_IRQ, CP_FAULT].map(|r| io.read(r))
}

fn idle(io: &mut impl Core, target: u32) -> bool {
    io.read(RPTR) == target && io.read(WPTR) == target
        && io.read(STATUS) & 0x800004 == 0 && io.read(IRQ) & 0x800202 == 0
        && io.read(CP_IRQ) == 0 && io.read(CP_FAULT) == 0 && io.healthy()
}

#[derive(Clone, Copy, PartialEq)]
pub enum Engine { Cold, Stopped, Initialized, Verified, Filled }

impl Engine {
    pub fn start(&mut self, io: &mut impl Core) -> u32 {
        let end = INIT_END as u32;
        match self {
            Self::Filled => return if idle(io, FILL_END as u32) { 1 } else { 3 },
            Self::Verified => return if idle(io, WRITE_END as u32) { 1 } else { 3 },
            Self::Stopped => return 2,
            Self::Initialized => return if idle(io, end) { 1 } else { 3 },
            Self::Cold => (),
        }
        if !idle(io, 0) || io.read(CONTROL) == 1 { return 4; }
        *self = Self::Stopped;
        // A610 GBIF QoS, CP reorder queue thresholds and pool depth.
        for r in 0x3c03..=0x3c06 { io.write(r, 0x71620); }
        for (reg, value) in [
            (0x11, 3), (0x842, 1), (0x8c2, 0x00800060), (0x8c1, 0x40201b16),
            (0x8c3, 48), (0x90e, 47), (0x98d, 1),
        ] { io.write(reg, value); }

        // 4 KiB ring, 32-byte blocks, no memory RPTR updates or polling.
        let registers = [
            (0x830, SQE as u32), (0x831, 0), (0x800, RING as u32), (0x801, 0),
            (0x802, (1 << 27) | (2 << 8) | 9),
        ];
        for (r, v) in registers { io.write(r, v); }
        if registers.iter().any(|&(r,v)| io.read(r) != v) || !idle(io, 0) {
            return 5;
        }
        io.write(CONTROL, 1);
        io.wait();
        if io.read(CONTROL) != 1 || !io.healthy() { return 6; }
        let rc = Self::submit(io, end);
        if rc == 1 { *self = Self::Initialized; }
        rc
    }

    pub fn probe(&mut self, io: &mut impl Core, authenticated: bool) -> u32 {
        if !authenticated { return 0; }
        let expected = [0, MARKER, 0];
        if matches!(self, Self::Verified | Self::Filled) {
            return if self.start(io) == 1 && io.result() == expected { 1 } else { 3 };
        }
        if *self != Self::Initialized || !idle(io, INIT_END as u32) || io.result() != [0; 3] {
            return 4;
        }
        *self = Self::Stopped;
        for end in [MODE_END, WRITE_END] {
            let rc = Self::submit(io, end as u32);
            if rc != 1 { return rc; }
        }
        // RPTR can advance before the external write becomes visible.
        for _ in 0..1000 {
            let words = io.result();
            if !idle(io, WRITE_END as u32) { return 7; }
            if words == expected {
                *self = Self::Verified;
                return 1;
            }
            if words != [0; 3] { break; }
            io.wait();
        }
        9
    }

    pub fn fill(&mut self, io: &mut impl Core) -> u32 {
        if *self == Self::Filled {
            return if idle(io, FILL_END as u32) && io.page_matches(true) { 1 } else { 3 };
        }
        if *self != Self::Verified || !idle(io, WRITE_END as u32) || !io.page_matches(false) {
            return 4;
        }
        *self = Self::Stopped;
        let rc = Self::submit(io, FILL_END as u32);
        if rc != 1 { return rc; }
        for _ in 0..1000 {
            if !idle(io, FILL_END as u32) { return 7; }
            if io.page_matches(true) {
                *self = Self::Filled;
                return 1;
            }
            io.wait();
        }
        9
    }

    fn submit(io: &mut impl Core, end: u32) -> u32 {
        io.write(WPTR, end);
        for _ in 0..20000 {
            io.wait();
            if io.read(IRQ) & 0x800202 != 0 || io.read(CP_IRQ) != 0 || !io.healthy() {
                return 7;
            }
            if idle(io, end) {
                io.wait();
                if idle(io, end) {
                    return 1;
                }
            }
        }
        8
    }
}

// OEM signed, relocatable ZAP only. No fallback on a failed PAS call.
#[derive(Clone, Copy, PartialEq)]
pub enum Pas { Supported, Init, Setup, Auth }

pub fn authenticate(mut call: impl FnMut(Pas) -> [u32; 2]) -> [u32; 3] {
    for step in [Pas::Supported, Pas::Init, Pas::Setup, Pas::Auth] {
        let [status, reply] = call(step);
        if status != 0 || reply != u32::from(step == Pas::Supported) {
            return [step as u32 + 2, status, reply];
        }
    }
    [1, 0, 0]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pas_failure_never_falls_through_to_later_steps() {
        for failed in 0..=4 {
            let mut n = 0;
            let result = authenticate(|step| {
                assert_eq!(step as usize, n);
                n += 1;
                if n == failed { [0, 7] } else { [0, u32::from(step == Pas::Supported)] }
            });
            assert_eq!(n, if failed == 0 { 4 } else { failed });
            assert_eq!(result[0] == 1, failed == 0);
        }
    }

    struct Fake {
        regs: Vec<u32>,
        writes: Vec<(usize, u32)>,
        reject: usize,
        complete: bool,
        dma: [u32; 3],
    }

    impl Core for Fake {
        fn read(&mut self, r: usize) -> u32 { self.regs[r] }
        fn write(&mut self, r: usize, v: u32) {
            self.writes.push((r, v));
            if r != self.reject { self.regs[r] = v; }
        }
        fn wait(&mut self) {
            if self.complete { self.regs[RPTR] = self.regs[WPTR]; }
        }
        fn result(&mut self) -> [u32; 3] {
            if self.regs[RPTR] == 15 { self.dma } else { [0; 3] }
        }
        fn page_matches(&mut self, filled: bool) -> bool {
            !filled || self.dma[1] == MARKER
        }
        fn healthy(&mut self) -> bool { self.regs[CP_FAULT] == 0 }
    }

    #[test]
    fn fill_after_probe_only_and_no_retry_on_bad_pixels() {
        for good in [true, false] {
            let mut io = Fake { regs: vec![0; 0x4000], writes: vec![], reject: 0,
                complete: true, dma: [0, MARKER, 0] };
            let mut engine = Engine::Cold;
            assert_eq!(engine.start(&mut io), 1);
            assert_eq!(engine.fill(&mut io), 4);
            assert_eq!(engine.probe(&mut io, true), 1);
            if !good { io.dma[1] = 0; }
            io.writes.clear();
            assert_eq!(engine.fill(&mut io), if good { 1 } else { 9 });
            assert_eq!(engine.fill(&mut io), if good { 1 } else { 4 });
            assert_eq!(io.writes, [(WPTR, FILL_END as u32)]);
        }
    }

    #[test]
    fn probe_requires_pas_and_visible_guarded_write_without_replay() {
        for (dma, expected) in [([0; 3], 9), ([1, MARKER, 0], 9), ([0, MARKER, 0], 1)] {
            let mut io = Fake { regs: vec![0; 0x4000], writes: vec![], reject: 0, complete: true, dma };
            let mut engine = Engine::Cold;
            assert_eq!(engine.probe(&mut io, true), 4);
            assert_eq!(engine.start(&mut io), 1);
            io.writes.clear();
            assert_eq!(engine.probe(&mut io, false), 0);
            assert!(io.writes.is_empty());
            assert_eq!(engine.probe(&mut io, true), expected);
            assert_eq!(engine.probe(&mut io, true), if expected == 1 { 1 } else { 4 });
            assert_eq!(io.writes, [(WPTR, 11), (WPTR, 15)]);
        }
    }

    #[test]
    fn only_doorbell_after_readback_and_never_replay() {
        for (reject, complete, expected) in [(0x830,true,5),(CONTROL,true,6),(0,false,8),(0,true,1)] {
            let mut io = Fake { regs: vec![0; 0x4000], writes: vec![], reject, complete, dma: [0; 3] };
            let mut engine = Engine::Cold;
            io.regs[CP_FAULT] = 1;
            assert_eq!(engine.start(&mut io), 4);
            assert!(io.writes.is_empty());
            io.regs[CP_FAULT] = 0;
            assert_eq!(engine.start(&mut io), expected);
            let n = io.writes.len();
            assert_eq!(engine.start(&mut io), if expected == 1 { 1 } else { 2 });
            assert_eq!(io.writes.len(), n);
            assert_eq!(io.writes.contains(&(WPTR, 9)), reject == 0);
        }
    }
}
