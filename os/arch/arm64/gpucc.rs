//! Khaje GPUCC. Idle timings and explicit, ordered power requests.
//! Offsets are relative to the 0x5991000 page, not the controller base.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(usize)]
pub enum Register {
    Cxo = 0x09c,
    GxXo = 0x060,
    GmuSource = 0x124,
    GfxCmd = 0x01c,
    GmuCmd = 0x120,
    // This branch belongs to the separate GCC page.
    CfgAhb = 0x36004,
    MemNoc = 0x3600c,
    Snoc = 0x36018,
    SmmuVote = 0x5000,
    Reset = 0x008,
    Clamp = 0x508,
    Cx = 0x06c,
    CxStatus = 0x540,
    Gx = 0x00c,
    Ahb = 0x078,
    Gfx = 0x054,
    Source = 0x020,
    Gmu = 0x098,
}
use Register::*;

pub trait Registers {
    fn delay_us(&mut self, us: u64);
    fn read(&mut self, reg: Register) -> u32;
    fn write(&mut self, reg: Register, value: u32);
}

const BRANCHES: [Register; 5] = [CfgAhb, GxXo, Cxo, Gmu, Gfx];

pub fn clock_snapshot(io: &mut impl Registers) -> [u32; 6] {
    [CfgAhb, GxXo, Cxo, GmuSource, GmuCmd, GfxCmd].map(|reg| io.read(reg))
}

const ORDER: [Register; 7] = [Cx, CxStatus, Gx, Ahb, Gfx, Source, Gmu];
pub fn snapshot(io: &mut impl Registers) -> [u32; 7] {
    ORDER.map(|reg| io.read(reg))
}

#[derive(Debug, PartialEq, Eq)]
#[repr(u64)]
pub enum ResultCode {
    Ready = 1,
    Refused,
    Restored,
    RestoreFailed,
    Timeout,
}

const POWER_ON: u32 = 1 << 31;
const CLOCK_OFF: u32 = 1 << 31;

fn idle([cx, hw, gx, _, gfx, _, gmu]: [u32; 7]) -> bool {
    // SW_COLLAPSE set, HW_CONTROL and SW_OVERRIDE clear. Never interfere
    // with an enabled or requested graphics/GMU branch.
    [cx, gx].iter().all(|v| v & (POWER_ON | 7) == 1)
        && hw & POWER_ON == 0
        && [gfx, gmu].iter().all(|v| v & (CLOCK_OFF | 1) == CLOCK_OFF)
}

fn update(io: &mut impl Registers, reg: Register, mask: u32, bits: u32) -> bool {
    let now = io.read(reg);
    let next = (now & !mask) | (bits & mask);
    if now != next {
        io.write(reg, next);
    }
    io.read(reg) & mask == next & mask
}

pub fn prepare(io: &mut impl Registers) -> ResultCode {
    use ResultCode::*;
    const WAIT: u32 = 0xf000;
    const WAKE_SLEEP: u32 = 0xff0;
    let before = snapshot(io);
    if !idle(before) {
        return Refused;
    }
    let cx = update(io, Cx, WAIT, 8 << 12);
    if cx && idle(snapshot(io)) && update(io, Gmu, WAKE_SLEEP, WAKE_SLEEP) {
        let after = snapshot(io);
        if idle(after) && after[0] & WAIT == 8 << 12 && after[6] & WAKE_SLEEP == WAKE_SLEEP {
            return Ready;
        }
    }
    if !idle(snapshot(io)) {
        return RestoreFailed;
    }
    let gmu_ok = update(io, Gmu, WAKE_SLEEP, before[6]);
    if update(io, Cx, WAIT, before[0]) && gmu_ok {
        Restored
    } else {
        RestoreFailed
    }
}

fn powered(io: &mut impl Registers, status: Register, timeout: usize) -> bool {
    for _ in 0..timeout {
        io.delay_us(1);
        if io.read(status) & POWER_ON != 0 {
            io.delay_us(2);
            return io.read(status) & POWER_ON != 0;
        }
    }
    false
}

// One attempt per domain per boot, even after an uncertain transition.
#[derive(Default)]
pub struct Power {
    cx: bool,
    gx: bool,
    clocks: bool,
    stopped: bool,
}

impl Power {
    pub const fn new() -> Self {
        Self { cx: false, gx: false, clocks: false, stopped: false }
    }

    fn xo_ready(&self, io: &mut impl Registers) -> bool {
        self.gx && !self.stopped
            && io.read(CxStatus) & POWER_ON != 0
            && io.read(Cx) & 7 == 0
            && io.read(Gx) & (POWER_ON | 7) == POWER_ON
            && io.read(Ahb) & (CLOCK_OFF | 1) == 1
            && io.read(Reset) & 1 == 0 && io.read(Clamp) & 1 == 0
            && [GmuCmd, GfxCmd].iter().all(|&r| io.read(r) & 1 == 0)
            && [Source, GmuSource].iter().all(|&r| io.read(r) <= 1)
    }

    pub fn can_sample(&self, io: &mut impl Registers) -> bool {
        self.clocks && self.xo_ready(io)
            && BRANCHES.iter().all(|&reg| io.read(reg) & (CLOCK_OFF | 1) == 1)
    }

    pub fn smmu_clocks(&self, io: &mut impl Registers) -> bool {
        if !self.can_sample(io) {
            return false;
        }
        let gates = [MemNoc, Snoc, SmmuVote];
        let mut changed = 0;
        for (i, reg) in gates.into_iter().enumerate() {
            if io.read(reg) & 1 == 0 {
                changed |= 1 << i;
            }
            if !update(io, reg, 1, 1) || !(0..200).any(|_| {
                io.delay_us(1);
                let value = io.read(reg);
                // MEMNOC may auto-gate between transactions in HWCG mode.
                value & 1 != 0 && (value & CLOCK_OFF == 0 || (reg == MemNoc && value & 2 != 0))
            }) {
                for j in (0..=i).rev() {
                    if changed & (1 << j) != 0 && !update(io, gates[j], 1, 0) {
                        break;
                    }
                }
                return false;
            }
        }
        self.can_sample(io)
    }

    // Only the reset XO mux setting. Do not select or retune either PLL.
    pub fn start_clocks(&mut self, io: &mut impl Registers) -> ResultCode {
        use ResultCode::*;
        if self.clocks {
            return if self.can_sample(io) { Ready } else { Refused };
        }
        if !self.xo_ready(io) || [Gmu, Gfx].iter().any(|&r| io.read(r) & 1 != 0) {
            return Refused;
        }
        let mut changed = 0;
        for (i, reg) in BRANCHES.into_iter().enumerate() {
            if io.read(reg) & 1 == 0 {
                changed |= 1 << i;
                if !update(io, reg, 1, 1) {
                    break;
                }
            }
            io.delay_us(10);
            if !(0..200).any(|_| {
                io.delay_us(1);
                io.read(reg) & (CLOCK_OFF | 1) == 1
            }) {
                break;
            }
        }
        self.clocks = true;
        if self.can_sample(io) {
            return Ready;
        }
        self.clocks = false;
        self.stopped = true;
        for (i, reg) in BRANCHES.into_iter().enumerate().rev() {
            if changed & (1 << i) != 0 {
                if !update(io, reg, 1, 0) {
                    return RestoreFailed;
                }
                io.delay_us(10);
            }
        }
        Timeout
    }

    pub fn enable(&mut self, io: &mut impl Registers, gx: bool) -> ResultCode {
        use ResultCode::*;
        if self.stopped || (gx && !self.cx) {
            return Refused;
        }
        if !self.cx {
            let result = prepare(io);
            if result != Ready {
                return result;
            }
            self.stopped = true;
            if !update(io, Cx, 1, 0) || !powered(io, CxStatus, 500) {
                // Khaje CX is shared. Only check our collapse request on disable.
                let restored = update(io, Cx, 1, 1);
                io.delay_us(101);
                return if restored { Timeout } else { RestoreFailed };
            }
            self.cx = true;
            self.stopped = false;
        }
        let [cx, hw, control, _, gfx, _, gmu] = snapshot(io);
        if cx & 7 != 0 || hw & POWER_ON == 0 {
            self.stopped = true;
            return Refused;
        }
        if !gx {
            return Ready;
        }
        if self.gx {
            return if control & (POWER_ON | 7) == POWER_ON { Ready } else { Refused };
        }
        if control & (POWER_ON | 7) != 1
            || [gfx, gmu].iter().any(|v| v & (CLOCK_OFF | 1) != CLOCK_OFF)
            || io.read(Reset) & 1 != 0 || io.read(Clamp) & 1 == 0 {
            return Refused;
        }
        self.stopped = true;
        let asserted = update(io, Reset, 1, 1);
        io.delay_us(1);
        if !update(io, Reset, 1, 0) {
            return RestoreFailed;
        }
        if !asserted {
            return Refused;
        }
        if update(io, Clamp, 1, 0) && update(io, Gx, 1, 0) && powered(io, Gx, 100)
            && io.read(CxStatus) & POWER_ON != 0 {
            self.gx = true;
            self.stopped = false;
            return Ready;
        }
        if !update(io, Gx, 1, 1) {
            return RestoreFailed;
        }
        for _ in 0..100 {
            io.delay_us(1);
            if io.read(Gx) & POWER_ON == 0 {
                return if update(io, Clamp, 1, 1) { Timeout } else { RestoreFailed };
            }
        }
        RestoreFailed
    }
}

// ARM SMMUv2 GR0. Only report the two non-secure graphics streams.
// The top byte encodes the matching SMR index. FE means ambiguous,
// FF means no match and FD means the layout is unsupported.
pub fn smmu_snapshot(mut read: impl FnMut(usize) -> u32) -> [u32; 7] {
    let [id0, id1, id2, cr0, fault] = [0x20, 0x24, 0x28, 0, 0x48].map(&mut read);
    let groups = (id0 & 255) as usize;
    let mut routes = [0xfd000000; 2];
    if id0 & (1 << 27) != 0 && cr0 & 8 == 0 && (1..=128).contains(&groups) {
        routes = [0xff000000; 2];
        for i in 0..groups {
            let smr = read(0x800 + i * 4);
            if smr & (1 << 31) == 0 { continue; }
            let mask = (smr >> 16) & 0x7fff;
            for (sid, route) in routes.iter_mut().enumerate() {
                if (smr ^ sid as u32) & 0x7fff & !mask == 0 {
                    *route = if *route == 0xff000000 {
                        (i as u32) << 24 | (read(0xc00 + i * 4) & 0xffffff)
                    } else {
                        0xfe000000
                    };
                }
            }
        }
    }
    [id0, id1, id2, cr0, fault, routes[0], routes[1]]
}

#[cfg(test)]
mod tests {
    use super::*;
    const BOOT: [u32; 7] = [
        0x222001, 0x5ff4, 0x222001, 0x80000001, 0x80004220, 0, 0x80004220,
    ];

    #[derive(Default)]
    struct Bank {
        extra: [u32; 9],
        reset: u32,
        clamp: u32,
        ack: u8,
        elapsed: u64,
        words: [u32; 7],
        writes: Vec<Register>,
        reject: Vec<usize>,
    }

    const EXTRA: [Register; 9] = [CfgAhb, GxXo, Cxo, GmuSource, GmuCmd, GfxCmd, MemNoc, Snoc, SmmuVote];

    impl Registers for Bank {
        fn delay_us(&mut self, us: u64) {
            self.elapsed += us;
            for i in [4, 6] {
                if self.words[i] & 1 != 0 && self.ack & 4 != 0 {
                    self.words[i] &= !CLOCK_OFF;
                }
            }
            for (reg, status, bit) in [(0, 1, 1), (2, 2, 2)] {
                if self.words[reg] & 1 == 0 && self.ack & bit != 0 {
                    self.words[status] |= POWER_ON;
                }
            }
        }
        fn read(&mut self, reg: Register) -> u32 {
            if let Some(i) = EXTRA.iter().position(|&r| r == reg) { return self.extra[i]; }
            if reg == Reset { return self.reset; }
            if reg == Clamp { return self.clamp; }
            self.words[ORDER.iter().position(|&r| r == reg).unwrap()]
        }
        fn write(&mut self, reg: Register, value: u32) {
            self.writes.push(reg);
            if !self.reject.contains(&self.writes.len()) {
                if let Some(i) = EXTRA.iter().position(|&r| r == reg) {
                    self.extra[i] = value;
                    return;
                }
                if reg == Reset { self.reset = value; return; }
                if reg == Clamp { self.clamp = value; return; }
                self.words[ORDER.iter().position(|&r| r == reg).unwrap()] = value;
            }
        }
    }

    #[test]
    fn clocks_require_owned_gx_and_xo_and_recheck_before_reads() {
        let mut io = Bank { words: BOOT, ack: 7, clamp: 1, ..Bank::default() };
        let mut power = Power::new();
        assert_eq!(power.start_clocks(&mut io), ResultCode::Refused);
        assert!(io.writes.is_empty());
        power.enable(&mut io, false);
        power.enable(&mut io, true);
        io.words[3] = 1;
        io.writes.clear();
        io.extra[3] = 0x505;
        assert_eq!(power.start_clocks(&mut io), ResultCode::Refused);
        assert!(io.writes.is_empty());
        io.extra[3] = 0;
        assert!(!power.can_sample(&mut io));
        assert_eq!(power.start_clocks(&mut io), ResultCode::Ready);
        assert_eq!(power.start_clocks(&mut io), ResultCode::Ready);
        assert_eq!(io.writes, BRANCHES);
        assert!(power.can_sample(&mut io));
        io.words[4] |= CLOCK_OFF;
        assert!(!power.can_sample(&mut io));
    }

    #[test]
    fn smmu_routes_keep_secure_and_unmatched_entries_separate() {
        let mut words = [0u32; 1024];
        words[8] = (1 << 27) | 3;
        words[0x800 / 4] = 0x80000002;
        words[0x804 / 4] = 0x80010000;
        words[0xc04 / 4] = 4;
        let probe = |w: &[u32]| smmu_snapshot(|offset| {
            assert_ne!(offset, 0xc00);
            w[offset / 4]
        });
        assert_eq!(probe(&words)[5..], [0x01000004; 2]);
        words[0x808 / 4] = 0x80000001;
        assert_eq!(probe(&words)[6], 0xfe000000);
        words[0x804 / 4] = 0;
        assert_eq!(probe(&words)[5], 0xff000000);
        words[0] = 8;
        assert_eq!(probe(&words)[5..], [0xfd000000; 2]);
    }

    #[test]
    fn smmu_vote_requires_clocks_and_preserves_inherited_gates() {
        let mut io = Bank { words: BOOT, ack: 7, clamp: 1, ..Bank::default() };
        let mut power = Power::new();
        assert!(!power.smmu_clocks(&mut io));
        assert!(io.writes.is_empty());
        power.enable(&mut io, false);
        power.enable(&mut io, true);
        io.words[3] = 1;
        power.start_clocks(&mut io);
        io.writes.clear();
        io.extra[6] = CLOCK_OFF | 3;
        io.extra[8] = CLOCK_OFF;
        assert!(!power.smmu_clocks(&mut io));
        assert_eq!(io.writes, [Snoc, SmmuVote, SmmuVote, Snoc]);
        io.extra[8] = 0;
        assert!(power.smmu_clocks(&mut io));
        io.writes.clear();
        assert!(power.smmu_clocks(&mut io));
        assert!(io.writes.is_empty());
    }

    #[test]
    fn clock_failure_preserves_firmware_gates_and_prevents_replay() {
        let mut io = Bank { words: BOOT, ack: 3, clamp: 1, ..Bank::default() };
        let mut power = Power::new();
        power.enable(&mut io, false);
        power.enable(&mut io, true);
        io.words[3] = 1;
        io.extra[0] = 1;
        io.writes.clear();
        assert_eq!(power.start_clocks(&mut io), ResultCode::Timeout);
        assert_eq!(power.start_clocks(&mut io), ResultCode::Refused);
        assert_eq!(io.writes, [GxXo, Cxo, Gmu, Gmu, Cxo, GxXo]);
        assert!(!power.can_sample(&mut io));
    }

    #[test]
    fn ordered_power_and_read_only_rechecks() {
        let mut io = Bank { words: BOOT, ack: 3, clamp: 0x11, ..Bank::default() };
        let mut power = Power::new();
        assert_eq!(power.enable(&mut io, true), ResultCode::Refused);
        assert!(io.writes.is_empty());
        for gx in [false, false, true, true] {
            assert_eq!(power.enable(&mut io, gx), ResultCode::Ready);
        }
        assert_eq!(io.writes, [Cx, Gmu, Cx, Reset, Reset, Clamp, Gx]);
        assert_eq!((io.clamp, io.reset), (0x10, 0));
        io.words[1] &= !POWER_ON;
        assert_eq!(power.enable(&mut io, true), ResultCode::Refused);
    }

    #[test]
    fn timeout_restores_collapse_and_blocks_replay() {
        for ack in [0,1] {
            let mut io = Bank { words: BOOT, ack, clamp: 1, ..Bank::default() };
            let mut power = Power::new();
            if ack == 1 { assert_eq!(power.enable(&mut io, false), ResultCode::Ready); }
            assert_eq!(power.enable(&mut io, ack == 1), ResultCode::Timeout);
            assert_eq!(io.words[2 * ack as usize] & 1, 1);
            assert_eq!(io.clamp, 1);
            if ack == 0 { assert_eq!(io.writes, [Cx,Gmu,Cx,Cx]); }
            let count = io.writes.len();
            assert_eq!(power.enable(&mut io, false), ResultCode::Refused);
            assert_eq!(power.enable(&mut io, true), ResultCode::Refused);
            assert_eq!(io.writes.len(), count);
        }
    }

    #[test]
    fn only_timing_bits_change_once() {
        let mut io = Bank {
            words: BOOT,
            ..Bank::default()
        };
        assert_eq!(prepare(&mut io), ResultCode::Ready);
        assert_eq!(prepare(&mut io), ResultCode::Ready);
        assert_eq!(io.writes, [Cx, Gmu]);
        let mut expected = BOOT;
        expected[0] = 0x228001;
        expected[6] = 0x80004ff0;
        assert_eq!(io.words, expected);
    }

    #[test]
    fn refuse_live_or_hardware_controlled_domains() {
        for (i, mask) in [
            (0, 2),
            (0, 4),
            (1, POWER_ON),
            (2, 1),
            (4, 1),
            (6, CLOCK_OFF),
        ] {
            let mut io = Bank {
                words: BOOT,
                ..Bank::default()
            };
            io.words[i] ^= mask;
            assert_eq!(prepare(&mut io), ResultCode::Refused);
            assert!(io.writes.is_empty());
        }
    }

    #[test]
    fn failed_write_rolls_back_and_checks_restore() {
        for reject in [vec![1], vec![2]] {
            let mut io = Bank {
                words: BOOT,
                reject,
                ..Bank::default()
            };
            assert_eq!(prepare(&mut io), ResultCode::Restored);
            assert_eq!(io.words, BOOT);
        }
        let mut io = Bank {
            words: BOOT,
            reject: vec![2, 3],
            ..Bank::default()
        };
        assert_eq!(prepare(&mut io), ResultCode::RestoreFailed);
    }
}

// GLINK RPM message RAM ends with a 256-byte table. Only return the
// validated descriptors. Never follow offsets or consume firmware messages.
pub fn rpm_queues(toc: &[u32; 64]) -> Option<[u32; 4]> {
    if toc[0] != 0x67727430 || toc[1] > 20 {
        return None;
    }
    let mut tx = None;
    let mut rx = None;
    for entry in toc[2..].chunks_exact(3).take(toc[1] as usize) {
        let slot = match entry[0] {
            0x61703272 => &mut tx,
            0x72326170 => &mut rx,
            _ => continue,
        };
        let (offset, size) = (entry[1], entry[2]);
        // Two 32-bit cursors precede each ring. GLINK frames are padded to 8 bytes.
        if offset % 4 != 0
            || size < 16
            || size % 8 != 0
            || offset.checked_add(8)?.checked_add(size)? > 0x6f00
            || slot.replace((offset, size)).is_some()
        {
            return None;
        }
    }
    let (a, n) = tx?;
    let (b, m) = rx?;
    (a + 8 + n <= b || b + 8 + m <= a).then_some([a, n, b, m])
}

#[test]
fn rpm_rejects_bad_tables() {
    let mut toc = [0; 64];
    toc[..8].copy_from_slice(&[
        0x67727430, 2, 0x72326170, 0x100, 256, 0x61703272, 0x208, 512,
    ]);
    assert_eq!(rpm_queues(&toc), Some([0x208, 512, 0x100, 256]));
    for (index, bad) in [
        (0, 0),
        (1, 21),
        (1, 1),
        (2, toc[5]),
        (6, 0x200),
        (6, 0x6e00),
        (7, 0xfffffff8),
    ] {
        let mut malformed = toc;
        malformed[index] = bad;
        assert_eq!(rpm_queues(&malformed), None);
    }
}
