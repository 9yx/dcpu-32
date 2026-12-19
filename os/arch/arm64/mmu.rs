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
#[cfg(any(feature = "tb128fu", feature = "irq-test"))]
pub(crate) const DEVICE: u64 = (0b10 << 8) | (2 << 2) | XN;
pub(crate) const AF: u64 = 1 << 10;
pub(crate) const NG: u64 = 1 << 11;
pub(crate) const IDLE_ASID: u8 = u8::MAX;

// Stage-1 table descriptor APTable[0], with TCR_EL1.HPD0 clear.
// Retain EL1 access to the low device subtree for kernel drivers.
pub(crate) fn restrict_devices(l1: &mut [u64; 512]) {
    if l1[0] != 0 { restrict_table(&mut l1[0]); }
}

pub(crate) fn restrict_table(entry: &mut u64) {
    assert_eq!(*entry & 3, 3);
    *entry |= 1 << 61;
}

// TCR_EL1.AS=0. Only the low eight ASID bits are in use.
pub(crate) fn ttbr(root: usize, slot: u8) -> u64 {
    root as u64 | (u64::from(slot) << 48)
}

/// For roots with identical global mappings and unique live ASIDs only.
/// The caller invalidates an ASID before recycling its root.
pub(crate) unsafe fn activate_user(root: u64) {
    asm!("dsb ishst", "msr ttbr0_el1, {}", "isb", in(reg) root);
}

/// Complete permission changes or retire an inactive slot before reuse.
pub(crate) unsafe fn invalidate_user(slot: u8) {
    asm!("dsb ishst", "tlbi aside1is, {}", "dsb ish", "isb",
         in(reg) u64::from(slot) << 48);
}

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
        // Even shared EL0 text must disappear on the EL1-only idle ASID.
        let attr = if attr & USER != 0 { attr | NG } else { attr };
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

/// Temporary identity mappings are entered with translation off.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Translation {
    control: u64,
    tcr: u64,
    mair: u64,
    ttbr: u64,
}

impl Translation {
    pub(crate) unsafe fn save() -> Self {
        let (control, tcr, mair, ttbr): (u64, u64, u64, u64);
        asm!("mrs {}, sctlr_el1", "mrs {}, tcr_el1", "mrs {}, mair_el1", "mrs {}, ttbr0_el1",
             out(reg) control, out(reg) tcr, out(reg) mair, out(reg) ttbr);
        assert_eq!(control & 1, 0);
        Self { control, tcr, mair, ttbr }
    }

    pub(crate) unsafe fn restore(self) {
        asm!("dsb sy", "msr sctlr_el1, {}", "isb", "tlbi vmalle1", "dsb sy", "isb",
             "msr tcr_el1, {}", "msr mair_el1, {}", "msr ttbr0_el1, {}", "isb",
             in(reg) self.control, in(reg) self.tcr, in(reg) self.mair, in(reg) self.ttbr);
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

// Unlike Zircon's split TTBR0/TTBR1 layout our EL1 identity mappings
// also use TTBR0. Keep them live when detaching the previous process.
static mut IDLE: Tables<16> = Tables::empty();

/// Boot CPU only, before any worker can use this immutable root.
pub(crate) unsafe fn init_idle() {
    extern "C" {
        static text_end: u8;
        static bss_start: u8;
        static cpu_mail_start: u8;
        static shared_start: u8;
        static monitor_sp: u8;
        static kernel_sp: u8;
    }
    let tree = &mut *(&raw mut IDLE);
    let mut next = 1;
    let text = &raw const text_end as usize;
    let mail = &raw const cpu_mail_start as usize;
    let shared = &raw const shared_start as usize;
    tree.map(&mut next, 0x40080000, text, RAM | UXN | RO);
    tree.map(&mut next, text, 0x404ff000, RAM | XN);
    tree.map(&mut next, &raw const bss_start as usize, mail, RAM | XN);
    #[cfg(feature = "tb128fu")]
    let attributes = UNCACHED;
    #[cfg(not(feature = "tb128fu"))]
    let attributes = RAM | XN;
    tree.map(&mut next, mail, shared, attributes);
    // Omit the rendezvous, snapshot and EL0 stacks. A global identity
    // mapping here could shadow a private stack after reattachment.
    tree.map(&mut next, &raw const monitor_sp as usize, &raw const kernel_sp as usize, RAM | XN);
}

/// Temporary GIC roots change global device mappings, unlike workers.
unsafe fn switch(ttbr: u64) {
    asm!("dsb ishst", "msr ttbr0_el1, {}", "isb", "tlbi vmalle1",
         "dsb ish", "ic iallu", "dsb ish", "isb", in(reg) ttbr);
}

/// Check both access levels without touching the device. Only EL1 can
/// translate the page and only the specified access window permits writes.
pub(crate) unsafe fn check_device_page(addr: usize, writable: bool) {
    assert!(device_access(addr, writable));
}

unsafe fn device_access(addr: usize, writable: bool) -> bool {
    let (read, write, user_write): (u64, u64, u64);
    asm!("at s1e1r, {va}", "isb", "mrs {r}, par_el1",
         "at s1e1w, {va}", "isb", "mrs {w}, par_el1",
         "at s1e0w, {va}", "isb", "mrs {u}, par_el1",
         va = in(reg) addr, r = out(reg) read, w = out(reg) write, u = out(reg) user_write);
    let mask = 0x0000_ffff_ffff_f001;
    let allowed = if writable { write & mask == addr as u64 } else { write & 1 != 0 };
    read & mask == addr as u64 && allowed && user_write & 1 != 0 && !user_readable(addr as u64)
}

pub(crate) unsafe fn user_page(va: u64) -> Option<u64> {
    let par: u64;
    asm!("at s1e0r, {}", "isb", "mrs {}, par_el1", in(reg) va, out(reg) par);
    (par & 1 == 0).then_some(par & 0x0000_ffff_ffff_f000)
}

pub(crate) unsafe fn user_readable(va: u64) -> bool {
    user_page(va).is_some()
}

/// Publish a page-aligned executable range while no CPU can execute it.
/// Clean through the writable alias. The executable alias can differ, so
/// invalidate instruction caches across the inner-shareable domain.
/// Each worker executes ISB on TTBR installation before returning to EL0.
pub(crate) unsafe fn sync_code(start: usize, len: usize) {
    let ctr: u64;
    asm!("mrs {}, ctr_el0", out(reg) ctr);
    let line = 4 << ((ctr >> 16) & 15);
    for address in (start..start + len).step_by(line) {
        asm!("dc cvau, {}", in(reg) address);
    }
    asm!("dsb ish", "ic ialluis", "dsb ish", "isb");
}

/// Stop walks on the old root before invalidating its local translations.
/// Complete the invalidation before CPU 0 can recycle the root or its ASID.
pub(crate) unsafe fn detach(pc: u64, sp: u64) -> bool {
    let old: u64;
    asm!("mrs {}, ttbr0_el1", out(reg) old);
    activate_user(ttbr(&raw const IDLE as usize, IDLE_ASID));
    asm!("msr tpidr_el0, xzr", "tlbi aside1, {}", "dsb ish", "isb",
         in(reg) old & (0xff << 48));
    !user_readable(pc) && !user_readable(sp)
}

// Temporary GIC mappings share only the kernel half of the idle tree.
// GICD and the boot redistributor fit in one 2 MiB region on both boards.
#[cfg(any(feature = "irq-test", feature = "tb128fu"))]
pub(crate) unsafe fn gic_root(tree: &mut Tables<3>, pages: [usize; 4], write: bool) -> u64 {
    tree.0[0][1] = IDLE.0[0][1];
    let mut next = 1;
    for (i, addr) in pages.into_iter().enumerate() {
        let attr = if write && i != 1 { DEVICE } else { DEVICE | RO };
        tree.map(&mut next, addr, addr + PAGE, attr);
    }
    tree.0.as_ptr() as u64
}

/// Switch through a root with no low mappings before changing GIC rights.
/// No other CPU walks these roots, and IRQs remain masked at each switch.
#[cfg(any(feature = "irq-test", feature = "tb128fu"))]
unsafe fn switch_gic(root: u64) {
    switch(&raw const IDLE as u64);
    switch(root);
}

/// Single boot CPU, fixed distributor and boot redistributor, no nested calls.
/// The callback can only use kernel memory and these four device pages.
#[cfg(any(feature = "irq-test", feature = "tb128fu"))]
pub(crate) unsafe fn with_gic_control(
    pages: [usize; 4], run: impl FnOnce() -> [u32; 8],
) -> [u32; 8] {
    static mut CONTROL: Tables<3> = Tables::empty();
    for addr in pages { check_device_page(addr, false); }
    let tree = &mut *(&raw mut CONTROL);
    if tree.0[0][1] == 0 { gic_root(tree, pages, true); }
    let (saved, restored): (u64, u64);
    asm!("mrs {}, ttbr0_el1", out(reg) saved);
    switch_gic(tree.0.as_ptr() as u64);
    let valid = pages.into_iter().enumerate().all(|(i, addr)| device_access(addr, i != 1))
        && !user_readable(0x40500000);
    let result = if valid { run() } else { [u32::MAX; 8] };
    switch_gic(saved);
    asm!("mrs {}, ttbr0_el1", out(reg) restored);
    assert_eq!(restored, saved);
    for addr in pages { check_device_page(addr, false); }
    result
}

// Dedicated to the one-shot CPU 1 test. Only the fixture page is readable
// at EL0. The loop uses registers only, with no mapped user stack.
// Keep the tablet probe in the reserved EL1 table area. The gap below
// the fixed user fixture must also fit the application translation roots.
#[cfg_attr(feature = "tb128fu", link_section = ".service_roots")]
#[cfg_attr(not(feature = "tb128fu"), link_section = ".process_roots")]
static mut IRQ_PROBE: Tables<6> = Tables::empty();

pub(crate) unsafe fn init_irq_probe() {
    extern "C" {
        static text_end: u8;
        static cpu_mail_start: u8;
        static shared_start: u8;
    }
    let tree = &mut *(&raw mut IRQ_PROBE);
    let mut next = 1;
    tree.map(&mut next, 0x40080000, &raw const text_end as usize, RAM | UXN | RO);
    tree.map(&mut next, 0x404ff000, 0x40500000, RAM | USER | RO | PXN);
    #[cfg(feature = "tb128fu")]
    let attributes = UNCACHED;
    #[cfg(not(feature = "tb128fu"))]
    let attributes = RAM | XN;
    tree.map(&mut next, &raw const cpu_mail_start as usize, &raw const shared_start as usize, attributes);
}

pub(crate) unsafe fn enable_irq_probe() {
    enable(&raw const IRQ_PROBE as usize, cfg!(feature = "tb128fu"));
}
