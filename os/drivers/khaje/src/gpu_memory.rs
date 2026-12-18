//! A610 private, three-level stage-1 image. No device addresses from clients.
const PAGE: usize = 4096;
const SQE_BYTES: usize = 32260;
const TABLE: u64 = 3;
// MAIR index 0 is Normal NC. Only the pinned KGSL_MEMDESC_UCODE pages
// permit instruction fetch. Neither writable data nor PM4 is executable.
const XN: u64 = 3 << 53;
const LEAF: u64 = (1 << 11) | (1 << 10) | (3 << 8) | (1 << 6) | 3;
const RO: u64 = 1 << 7;
pub const SQE: usize = 0x1000_1000;
pub const RING: usize = SQE + 9 * PAGE;
pub const RESULT: usize = RING + 2 * PAGE;

// Prestage immutable type-7 packets before cleaning the arena to PoC.
// Publish each boundary separately, the last two only after PAS success.
pub const INIT_END: usize = super::pm4::INIT.len();
pub const MODE_END: usize = INIT_END + 2;
pub const WRITE_END: usize = MODE_END + 4;
pub const MARKER: u32 = 0xa610_dc32;
const MODE: [u32; 2] = [0x70e60001, 0]; // CP_SET_SECURE_MODE
const WRITE: [u32; 4] = [0x703d8003, RESULT as u32 + 4, 0, MARKER]; // CP_MEM_WRITE

// A610 linear RGBA8, 64x15, first 256 bytes reserved for DMA and fences.
// See Mesa fd6_blitter.cc (clear_surface_setup and emit_blit_fini).
const fn parity(v: u32) -> u32 { 1 ^ (v.count_ones() & 1) }
const fn reg(r: u32, n: u32) -> u32 {
    0x40000000 | parity(r) << 27 | r << 8 | parity(n) << 7 | n
}
const fn pkt(op: u32, n: u32) -> u32 {
    0x70000000 | parity(op) << 23 | op << 16 | parity(n) << 15 | n
}

pub const PIXEL: u32 = 0xffe08020;
const BASE: u32 = RESULT as u32;
const SOLID: u32 = (15 << 20) | (0x30 << 8) | (1 << 7);
const FILL: &[u32] = &[
    pkt(0x65, 1), 12,                  // RM6_BLIT2DSCALE
    pkt(0x26, 0),                      // WAIT_FOR_IDLE
    reg(0x8e07, 1), 0x01000001,        // CCU sysmem, color offset 8 KiB
    pkt(0x46, 1), 0x19,                // invalidate color
    reg(0x8400, 1), SOLID,             // GRAS_A2D_BLT_CNTL
    reg(0x8405, 2), 3 << 16 | 11, 10 << 16 | 42, // inclusive TL, BR
    reg(0x8c2c, 4), 0x20, 0x80, 0xe0, 0xff,
    reg(0x8c00, 2), SOLID, 0,          // RB control, blending off
    reg(0xacc0, 1), 0xf180,            // SP output, RGBA8
    reg(0x8c17, 4), 0x30, BASE + 256, 0, 4, // linear, pitch in 64B units
    pkt(0x46, 1), 0x3f,                // DEBUG_LABEL
    pkt(0x2c, 1), 3,                   // CP_BLIT, BLIT_OP_SCALE
    pkt(0x46, 4), 0x1d, BASE + 64, 0, 1, // CCU flush color
    pkt(0x26, 0),
    pkt(0x46, 4), 4, BASE + 68, 0, 2,  // CACHE_FLUSH_TS, no interrupt
    pkt(0x26, 0),
];
pub const FILL_END: usize = WRITE_END + FILL.len();

// Independent of packet encoding. Check every pixel and all padding.
pub fn check_page(filled: bool, mut read: impl FnMut(usize) -> u32) -> bool {
    (0..1024).all(|i| {
        let expected = match i {
            1 => MARKER,
            16 if filled => 1,
            17 if filled => 2,
            _ if filled && (4..12).contains(&(i / 64)) && (11..43).contains(&(i % 64)) => PIXEL,
            _ => 0,
        };
        read(i) == expected
    })
}

// Each object starts on its own page. Only the last ten pages are GPU-visible.
#[repr(C, align(4096))]
pub struct Arena {
    tables: [[u64; 512]; 3],
    code: [u8; 8 * PAGE],
    ring: [u32; 1024],
    result: [u8; PAGE],
}

impl Arena {
    pub const RESULT_OFFSET: usize = core::mem::offset_of!(Self, result);
    pub const fn empty() -> Self {
        Self {
            tables: [[0; 512]; 3],
            code: [0; 8 * PAGE],
            ring: [0; 1024],
            result: [0; PAGE],
        }
    }

    pub fn prepare(&mut self, pa: usize, code: &[u8]) -> bool {
        if pa % PAGE != 0 || pa > u32::MAX as usize - size_of::<Self>()
            || code.len() != SQE_BYTES || !code.starts_with(&0x016ee197u32.to_le_bytes())
        {
            return false;
        }
        self.tables.fill([0; 512]);
        self.code.fill(0);
        self.code[..SQE_BYTES].copy_from_slice(code);
        self.ring.fill(0);
        self.ring[..INIT_END].copy_from_slice(&super::pm4::INIT);
        self.ring[INIT_END..MODE_END].copy_from_slice(&MODE);
        self.ring[MODE_END..WRITE_END].copy_from_slice(&WRITE);
        self.ring[WRITE_END..FILL_END].copy_from_slice(FILL);
        self.result.fill(0);
        self.tables[0][SQE >> 30] = (pa + PAGE) as u64 | TABLE;
        self.tables[1][(SQE >> 21) & 511] = (pa + 2 * PAGE) as u64 | TABLE;
        for i in 0..10 {
            let addr = match i {
                8 => RING,
                9 => RESULT,
                _ => SQE + i * PAGE,
            };
            let flags = LEAF | match i { 9 => XN, 8 => RO | XN, _ => RO };
            self.tables[2][(addr >> 12) & 511] = (pa + (3 + i) * PAGE) as u64 | flags;
        }
        self.valid(pa, code)
    }

    // Check the whole tree including holes before handing it to a walker.
    pub fn valid(&self, pa: usize, code: &[u8]) -> bool {
        for (level, table) in self.tables.iter().enumerate() {
            for (index, &entry) in table.iter().enumerate() {
                let expected = match (level, index) {
                    (0, 0) => (pa + PAGE) as u64 | TABLE,
                    (1, 128) => (pa + 2 * PAGE) as u64 | TABLE,
                    (2, 1..=8) => (pa + core::mem::offset_of!(Self, code)
                        + (index - 1) * PAGE) as u64 | LEAF | RO,
                    (2, 10) => (pa + core::mem::offset_of!(Self, ring)) as u64 | LEAF | RO | XN,
                    (2, 12) => (pa + core::mem::offset_of!(Self, result)) as u64 | LEAF | XN,
                    _ => 0,
                };
                if entry != expected { return false; }
            }
        }
        self.code[..SQE_BYTES] == *code
            && self.code[SQE_BYTES..].iter().all(|&v| v == 0)
            && self.ring[..INIT_END] == super::pm4::INIT
            && self.ring[INIT_END..MODE_END] == MODE
            && self.ring[MODE_END..WRITE_END] == WRITE
            && self.ring[WRITE_END..FILL_END] == *FILL
            && self.ring[FILL_END..].iter().all(|&v| v == 0)
            && self.result.iter().all(|&v| v == 0)
    }
}

// Lenovo's SMMU has 4 KiB pages and its context banks start at +0x8000.
// Firmware may own a bank even when no user SID matches it.
pub fn bank(mut read: impl FnMut(usize) -> u32) -> Option<[u32; 7]> {
    let report = super::gpucc::smmu_snapshot(&mut read);
    if report[..3] != [0x4c017e04, 0x20000005, 0x5511] || report[3] & 9 != 0 {
        return None;
    }
    let mut flags = 0;
    for i in 0..4 {
        if read(0x800 + i * 4) >> 31 != 0 {
            flags |= 1 << i;
            if read(0xc00 + i * 4) & 0x300ff == 0 {
                flags |= 1 << 8;
            }
        }
    }
    if report[4] != 0 || report[5..] != [0xff000000; 2] { flags |= 1 << 9; }
    Some([flags, read(0x1000), read(0x1800), read(0x8000),
          read(0x8004), read(0x8030), read(0x8058)])
}

// CB_FSR[10:9] reports the translation format even without a fault.
// On this SMMU it changes to 0x400 when CBA2R.VA64 is selected.
pub const FSR_FORMAT: u32 = 3 << 9;

pub trait Context {
    fn read(&mut self, offset: usize) -> u32;
    fn write(&mut self, offset: usize, value: u32);
    fn root(&mut self, set: Option<u64>) -> u64;
    fn wait(&mut self);
}

#[derive(Clone, Copy, PartialEq)]
pub enum Binding { Cold, Stopped, Bound, Routed }

impl Binding {
    // Program S2CR before setting SMR.VALID. The exact match mask ignores
    // only SID bit 0, keeping SID 2 and every other stream disconnected.
    pub fn route(&mut self, io: &mut impl Context, pa: u64) -> bool {
        const SMR: usize = 0x800;
        const S2CR: usize = 0xc00;
        const PAIR: u32 = 0x80010000;
        if *self == Self::Routed {
            return io.read(SMR) == PAIR && io.read(S2CR) == 0
                && self.bind(io, pa) == 1;
        }
        if *self != Self::Bound || self.bind(io, pa) != 1
            || io.read(0) & 0x409 != 0x400 {
            return false;
        }
        let old = [io.read(SMR), io.read(S2CR)];
        if old[0] >> 31 != 0 { return false; }
        *self = Self::Stopped;
        io.write(S2CR, 0); // translate, CB0, default privilege
        if io.read(S2CR) == 0 {
            io.write(SMR, PAIR);
            *self = Self::Routed;
            if self.route(io, pa) { return true; }
            *self = Self::Stopped;
            io.write(SMR, old[0]);
        }
        if io.read(SMR) == old[0] { io.write(S2CR, old[1]); }
        false
    }

    pub fn bind(&mut self, io: &mut impl Context, pa: u64) -> u64 {
        // Never reclaim a live bank.
        if *self == Self::Stopped || pa == 0 || pa & !0xfffff000 != 0 {
            return 2;
        }
        let Some([flags, cb, va, s, _, _, fs]) = bank(|r| io.read(r)) else { return 2 };
        if *self == Self::Routed {
            if flags != 0x301 || io.read(0x800) != 0x80010000 || io.read(0xc00) != 0
                || io.read(0x48) != 0 || io.read(0) & 0x409 != 0x400 { return 2; }
        } else if flags != 0 { return 2; }
        if fs & !FSR_FORMAT != 0 { return 2; }
        const CONTROL: usize = 0x8000;
        const ENABLE: u32 = 0x1027; // S1 ASIDPNE, fault reporting, AFE/TRE, M
        // An isolated AArch64 context needs translation and fault recording.
        // Do not infer either from the short-descriptor AFE/TRE bits.
        const REQUIRED: u32 = 0x21;
        const SETTINGS: [(usize, u32, u32); 5] = [
            (0x1800, 1, 1),                 // AArch64 context
            (0x1000, 0x1f300, 0x3f3ff),     // stage 1 only
            (0x8010, 0x38010, 0x3801f),     // upstream SEP, AS, 32-bit PA
            (0x8030, 0x803019, 0xc0ffbf),   // TTBR1 disabled, NC, 4 KiB, 39-bit VA
            (0x8038, 0x44, 0xff),           // AttrIdx 0: Normal NC
        ];
        if matches!(*self, Self::Bound | Self::Routed) {
            return if s & REQUIRED == REQUIRED && io.root(None) == pa
                && SETTINGS.iter().all(|&(r,v,m)| io.read(r) & m == v) { 1 } else { 9 };
        }
        // The disabled bank has UNKNOWN reset fields (SCTLR high bits
        // differed across boots). Check ownership and M, not a reset dump.
        // CBAR type 0 is unconfigured on this stage-1-only implementation.
        if cb != 0 || va != 0 || s & 1 != 0 || io.read(0x87f4) & 1 != 0 {
            return 3;
        }
        // A failed readback leaves the bank disconnected until reboot.
        *self = Self::Stopped;
        for (i, (reg, value, mask)) in SETTINGS.into_iter().enumerate() {
            io.write(reg, value);
            if io.read(reg) & mask != value { return 4 + i as u64; }
        }
        if io.root(Some(pa)) != pa { return 9; }
        io.write(0x8610, 0); // invalidate ASID 0 in CB0
        io.write(0x87f0, 0);
        if !(0..1000).any(|_| { io.wait(); io.read(0x87f4) & 1 == 0 }) {
            return 10;
        }
        if !matches!(bank(|r| io.read(r)), Some([0, _, _, s, _, _, fs]) if s & 1 == 0 && fs & !FSR_FORMAT == 0) {
            return 11;
        }
        io.write(CONTROL, ENABLE);
        let control = io.read(CONTROL);
        let failure = if control & 1 == 0 { 12 }
            else if control & REQUIRED != REQUIRED { 13 }
            else if io.read(0x8058) & !FSR_FORMAT != 0 { 14 }
            else if io.read(0x48) != 0 { 15 }
            else if io.root(None) != pa { 16 }
            else { 0 };
        if failure != 0 {
            io.write(CONTROL, 0);
            return if io.read(CONTROL) & 1 == 0 { failure } else { 17 };
        }
        *self = Self::Bound;
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fill_requires_exact_rectangle_fences_and_unchanged_padding() {
        let mut page = [0; 1024];
        page[1] = MARKER;
        assert!(check_page(false, |i| page[i]));
        page[16..18].copy_from_slice(&[1, 2]);
        assert!(!check_page(true, |i| page[i]));
        for row in page[64..].chunks_exact_mut(64).skip(3).take(8) {
            row[11..43].fill(0xffe08020);
        }
        assert!(check_page(true, |i| page[i]));
        for i in [1, 16, 17, 266, 267, 746, 747, 1023] {
            page[i] ^= 1;
            assert!(!check_page(true, |i| page[i]));
            page[i] ^= 1;
        }
        assert_eq!(pkt(0x3d, 3), WRITE[0]);
        assert_eq!(pkt(0x48, 8), super::super::pm4::INIT[0]);
    }

    #[test]
    fn exact_permissions_and_guard_pages() {
        let pa = 0x41000000;
        let mut code = vec![0x55; SQE_BYTES];
        code[..4].copy_from_slice(&0x016ee197u32.to_le_bytes());
        let mut a = Arena::empty();
        assert_eq!(size_of::<Arena>(), 13 * PAGE);
        assert!(!a.prepare(pa + 1, &code));
        assert!(!a.prepare(pa, &code[1..]));
        assert!(a.prepare(pa, &code));
        assert_eq!(&a.ring[9..15], &[0x70e60001, 0, 0x703d8003, 0x1000c004, 0, MARKER]);
        a.ring[12] ^= 4;
        assert!(!a.valid(pa, &code));
        a.ring[12] ^= 4;
        for page in 1..=8 { assert_eq!(a.tables[2][page] & (XN | RO), RO); }
        assert_eq!(a.tables[2][10] & (XN | RO), XN | RO);
        assert_eq!(a.tables[2][12] & (XN | RO), XN);
        for (page, mask) in [(1, XN), (10, XN), (12, XN), (0, 3), (1, RO), (8, RO), (9, 3), (10, RO), (11, 3),
                             (12, RO), (13, 3), (511, 1)] {
            a.tables[2][page] ^= mask;
            assert!(!a.valid(pa, &code));
            a.tables[2][page] ^= mask;
        }
        a.tables[0][1] = a.tables[0][0];
        assert!(!a.valid(pa, &code));
    }

    struct Mock {
        regs: [u32; 0x9000 / 4],
        writes: Vec<usize>,
        reject: usize,
    }
    impl Context for Mock {
        fn read(&mut self, r: usize) -> u32 { self.regs[r / 4] }
        fn write(&mut self, r: usize, value: u32) {
            assert!(matches!(r, 0x800 | 0xc00 | 0x1800 | 0x1000 | 0x8010 | 0x8030 | 0x8038 |
                0x8020 | 0x8610 | 0x87f0 | 0x8000));
            self.writes.push(r);
            if r != self.reject {
                self.regs[r / 4] = if r == 0x8000 { value & !6 } else { value };
                if r == 0x87f0 && self.reject == 0x87f4 { self.regs[0x87f4 / 4] = 1; }
                if r == 0x1800 { self.regs[0x8058 / 4] = 0x400; }
            }
        }
        fn root(&mut self, set: Option<u64>) -> u64 {
            if let Some(value) = set { self.write(0x8020, value as u32); }
            self.read(0x8020) as u64
        }
        fn wait(&mut self) {}
    }

    #[test]
    fn bind_only_disconnected_cb0_after_verified_readbacks() {
        for reject in [0x1800, 0x1000, 0x8010, 0x8030, 0x8038, 0x8020, 0x87f4, 0x8000, 0] {
            let mut io = Mock { regs: [0; 0x9000 / 4], writes: vec![], reject };
            io.regs[8..11].copy_from_slice(&[0x4c017e04, 0x20000005, 0x5511]);
            io.regs[0x8000 / 4] = 0x20104;
            io.regs[0x8030 / 4] = 0x20006605;
            let mut state = Binding::Cold;
            io.regs[0x800 / 4] = 0x80000002;
            assert_eq!(state.bind(&mut io, 0x41000000), 2);
            assert!(io.writes.is_empty());
            io.regs[0x800 / 4] = 0;
            io.regs[0x8000 / 4] |= 1;
            assert_eq!(state.bind(&mut io, 0x41000000), 3);
            assert!(io.writes.is_empty());
            io.regs[0x8000 / 4] = 0x60104;

            assert_eq!(state.bind(&mut io, 0x41000000) == 1, reject == 0);
            assert_eq!(io.read(0x8000) & 1 != 0, reject == 0);
            let n = io.writes.len();
            assert_eq!(state.bind(&mut io, 0x41000000) == 1, reject == 0);
            assert_eq!(io.writes.len(), n);
            io.regs[0x8058 / 4] = 0x402;
            assert_ne!(state.bind(&mut io, 0x41000000), 1);
            assert_eq!(io.writes.len(), n);
        }
    }

    #[test]
    fn only_route_the_user_pair_after_binding() {
        for reject in [0, 0x800, 0xc00] {
            let mut io = Mock { regs: [0; 0x9000 / 4], writes: vec![], reject };
            let mut state = Binding::Cold;
            io.regs[8..11].copy_from_slice(&[0x4c017e04, 0x20000005, 0x5511]);
            io.regs[0xc00 / 4] = 0x20000;
            let pa = 0x41000000;
            assert!(!state.route(&mut io, pa));
            assert_eq!(state.bind(&mut io, pa), 1);
            io.writes.clear();
            assert!(!state.route(&mut io, pa)); // unmatched bypass forbidden
            io.regs[0] = 0x400;
            io.regs[0x804 / 4] = 0x80000002;
            assert!(!state.route(&mut io, pa));
            assert!(io.writes.is_empty());
            io.regs[0x804 / 4] = 0;
            assert_eq!(state.route(&mut io, pa), reject == 0);
            if reject == 0 {
                assert_eq!(io.writes, [0xc00, 0x800]);
                assert_eq!(super::super::gpucc::smmu_snapshot(|r| io.read(r))[5..], [0, 0]);
                assert!(state.route(&mut io, pa));
                io.regs[0x48 / 4] = 2;
                assert!(!state.route(&mut io, pa));
                assert_eq!(io.writes.len(), 2);
            } else {
                assert_eq!(io.read(0x800), 0);
                assert_eq!(io.read(0xc00), 0x20000);
            }
        }
    }

    #[test]
    fn bank_in_use_despite_unmatched_user_sids() {
        let mut regs = [0u32; 0x9000 / 4];
        regs[8..11].copy_from_slice(&[0x4c017e04, 0x20000005, 0x5511]);
        regs[0x800 / 4] = 0x80000002;
        assert_eq!(bank(|a| regs[a / 4]).unwrap()[0], 0x101);
        regs[0xc00 / 4] = 2;
        assert_eq!(bank(|a| regs[a / 4]).unwrap()[0], 1);
        regs[9] |= 1 << 31;
        assert!(bank(|a| { assert!(a < PAGE); regs[a / 4] }).is_none());
    }
}
