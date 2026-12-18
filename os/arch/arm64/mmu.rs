//! ARM64 stage 1 translation. Table addresses are physical identity mappings.
//! Build in final storage, with no CPU walking the tree during construction.
use core::arch::asm;

pub(crate) const PAGE: usize = 4096;
pub(crate) const USER: u64 = 1 << 6;
pub(crate) const RO: u64 = 1 << 7;
pub(crate) const PXN: u64 = 1 << 53;
pub(crate) const UXN: u64 = 1 << 54;
pub(crate) const XN: u64 = PXN | UXN;
pub(crate) const RAM: u64 = 0b11 << 8; // inner shareable, MAIR index 0
#[cfg(feature = "tb128fu")]
pub(crate) const UNCACHED: u64 = (0b10 << 8) | (1 << 2) | XN;
#[cfg(feature = "tb128fu")]
pub(crate) const DEVICE: u64 = (0b10 << 8) | (2 << 2) | XN;
pub(crate) const AF: u64 = 1 << 10;

#[repr(align(4096))]
pub(crate) struct Tables<const N: usize>(pub [[u64; 512]; N]);

impl<const N: usize> Tables<N> {
    pub const fn empty() -> Self { Self([[0; 512]; N]) }

    pub fn map(&mut self, next: &mut usize, start: usize, end: usize, attr: u64) {
        self.map_range(next, start, end.next_multiple_of(PAGE), start, attr);
    }

    pub fn map_range(&mut self, next: &mut usize, start: usize, end: usize, pa: usize, attr: u64) {
        assert_eq!((start | end | pa) % PAGE, 0);
        assert!(start <= end && end <= 1 << 39 && pa.checked_add(end - start).is_some_and(|p| p <= 1 << 32));
        let base = self.0.as_ptr() as usize;
        for addr in (start..end).step_by(PAGE) {
            let mut table = 0;
            for shift in [30, 21] {
                let slot = &mut self.0[table][(addr >> shift) & 511];
                if *slot == 0 {
                    assert!(*next < N);
                    *slot = (base + *next * PAGE) as u64 | 3;
                    *next += 1;
                }
                table = (*slot as usize - base) / PAGE;
            }
            let slot = &mut self.0[table][(addr >> 12) & 511];
            assert_eq!(*slot, 0);
            *slot = (pa + (addr - start)) as u64 | attr | AF | 3;
        }
    }
}

/// The caller enters with translation off and identity-mapped EL1 code and stack.
pub(crate) unsafe fn enable(root: usize, caches: bool) {
    // 4 KiB granule, 39-bit TTBR0, 32-bit physical addresses. Disable TTBR1.
    // MAIR: normal WBWA, normal non-cacheable, Device-nGnRnE.
    let tcr: u64 = (1 << 23) | (3 << 12) | (1 << 10) | (1 << 8) | 25;
    asm!(
        "dsb sy", "ic iallu", "dsb sy", "isb",
        "msr mair_el1, {mair}", "msr tcr_el1, {tcr}", "msr ttbr0_el1, {root}",
        "isb", "tlbi vmalle1", "dsb sy", "isb",
        "mrs {tmp}, sctlr_el1", "orr {tmp}, {tmp}, #1", "orr {tmp}, {tmp}, {cache}",
        "msr sctlr_el1, {tmp}", "isb",
        mair=in(reg) 0x44ffu64, tcr=in(reg)tcr, root=in(reg)root,
        cache=in(reg) if caches { 0x1004u64 } else { 0 }, tmp=out(reg) _,
    );
}
