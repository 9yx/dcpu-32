//! TB128FU boot tree and single-writer process address-space switches.
//! Keep the two trusted clients in one address space and DMA outside the cache.
use core::arch::asm;
use super::process_ram::{self, BANK, BASE_SLOTS};
pub use super::process_ram::SLOTS;

use crate::mmu::*;
use super::process_tables::{self, CODE, Root};

// In the EL1-only gap before the fixed EL0 fixture, outside process banks.
#[link_section = ".process_roots"]
static mut ROOTS: [Root; SLOTS - 2] = [const { Root::empty() }; SLOTS - 2];
#[link_section = ".service_roots"]
static mut SERVICE_ROOTS: [Root; SLOTS - 2] = [const { Root::empty() }; SLOTS - 2];
static mut TABLES: Tables<43> = Tables::empty();

extern "C" {
    static text_end: u8;
    static user_end: u8;
    static cpu_mail_start: u8;
    static shared_start: u8;
    static monitor_sp: u8;
    static kernel_sp: u8;
}

pub unsafe fn enable(devices: u32, sensors: super::health::Resources, gic: bool) {
    init_idle();
    let tables = &mut *(&raw mut TABLES);
    let mut next = 1;
    let mut map = |a, b, attr| tables.map(&mut next, a, b, attr);
    let text = &raw const text_end as usize;
    let end = &raw const user_end as usize;
    let shared = &raw const shared_start as usize;
    let stacks = &raw const monitor_sp as usize;
    map(0x40080000, text, RAM | UXN | RO);
    map(text, 0x404ff000, RAM | XN);
    // EL0 IPC fixtures, then the flat console image. Both linker scripts
    // enforce the page boundaries. USB and UFS use separate DMA pages.
    map(0x404ff000, 0x40760000, RAM | USER | RO | PXN);
    map(0x40760000, 0x40800000, RAM | USER | RO | XN);
    map(0x40800000, 0x40804000, UNCACHED | USER | NG);
    map(0x40804000, end, RAM | USER | XN | NG);
    let mail = &raw const cpu_mail_start as usize;
    map(end, mail, RAM | XN);
    map(mail, shared, UNCACHED);
    map(shared, stacks, RAM | USER | XN | NG);
    map(stacks, &raw const kernel_sp as usize, RAM | XN);
    map(
        super::BASE,
        super::BASE + super::WIDTH * super::HEIGHT * 4,
        UNCACHED | USER | NG,
    );
    if devices & (1 << 25) != 0 {
        map(CODE, 0x42200000, RAM | XN | NG);
        map(0x42200000, 0x42800000, RAM | USER | XN | NG);
        AVAILABLE = true;
    }
    let mut port = |addr| {
        assert!(addr < 1 << 30);
        map(addr, addr + PAGE, DEVICE | USER | NG);
        PORT_PAGES += 1;
    };
    if devices & (1 << 24) != 0 {
        HAS_UFS = true;
        port(UFS);
    }
    if devices & 1 != 0 {
        // PM6125 core, observer channels, owner and PON APID 141.
        for addr in [0x1c40000, 0x1c41000, 0x1c0a000, 0x26d0000] {
            port(addr);
        }
        for i in 0..16 {
            port(0x3e00000 + i * PAGE);
        }
    }
    if devices & 2 != 0 {
        for addr in [0x141a000, 0x4e0c000, 0x4ef8000] {
            port(addr);
        }
    }
    if devices & 8 != 0 {
        for gpio in [0, 1, 2, 3, 80, 86] {
            port(0x500000 + gpio * PAGE);
        }
    }
    let gic_pages = || {
        // Only GICD control/status and PIDR2, and the first RD and SGI page
        // at each possible frame. Discovery may skip frames with VLPIs.
        let (dist, base, span) = crate::BOARD.gic();
        [dist, dist + 0xf000].into_iter().chain((base..base + span).step_by(0x10000))
    };
    if gic {
        for addr in gic_pages() {
            map(addr, addr + PAGE, DEVICE | RO);
        }
    }
    sensors.buses.pin_pages(sensors.routing, |addr| map(addr, addr + PAGE, DEVICE));
    sensors.buses.pages(|addr| map(addr, addr + PAGE, DEVICE));
    sensors.pages(|addr| map(addr, addr + PAGE, DEVICE | RO));
    if devices & super::adreno::RPM_LINK != 0 {
        for page in [0, 2, 15] {
            let base = super::adreno::GPU_BASE + page * PAGE;
            map(base, base + PAGE, DEVICE);
        }
        // Dedicated first page of the validated GPU reserved region.
        let zap = super::adreno::ZAP;
        map(zap, zap + PAGE, UNCACHED);
        let smmu = super::adreno::SMMU;
        map(smmu, smmu + PAGE, DEVICE);
        map(smmu + PAGE, smmu + 2 * PAGE, DEVICE);
        map(smmu + 8 * PAGE, smmu + 9 * PAGE, DEVICE);
        let vote = super::adreno::SMMU_VOTE;
        map(vote, vote + PAGE, DEVICE);
        let gcc = super::adreno::GCC_GPU_PAGE;
        map(gcc, gcc + PAGE, DEVICE);
        for base in [super::adreno::RPM_FIFO, super::adreno::APCS] {
            map(base, base + PAGE, DEVICE);
        }
    }
    if devices & super::adreno::RPM_READY != 0 {
        let base = super::adreno::RPM_TOC_PAGE;
        map(base, base + PAGE, DEVICE | RO);
    }
    if devices & super::adreno::GPUCC_READY != 0 {
        let base = super::adreno::GPUCC_PAGE;
        map(base, base + PAGE, DEVICE);
    }
    if devices & 4 != 0 {
        map(0xc125000, 0xc126000, DEVICE);
    }

    if devices & (1 << 26) != 0 {
        map(SCRATCH, SCRATCH + 4 * MB, RAM | USER | XN | NG);
        process_tables::check_private(tables, regions());
        let l2 = (tables.0[0][1] as usize - tables.0.as_ptr() as usize) / PAGE;
        PROCESS_END = if devices & process_ram::EXTENDED != 0 { SLOTS } else { BASE_SLOTS };
        for addr in (2..PROCESS_END).flat_map(|slot| {
            let start = process_ram::bank(slot);
            (start..start + BANK).step_by(2 * MB)
        }) {
            let block = &mut tables.0[l2][(addr >> 21) & 511];
            assert_eq!(*block, 0);
            *block = addr as u64 | RAM | XN | AF | 1;
        }
        // Build only after every identity alias is in the boot tree. The
        // service sees a fixed bank per slot, never executable client code.
        for slot in 2..PROCESS_END {
            process_tables::build(&mut SERVICE_ROOTS[slot - 2], tables,
                                  process_ram::bank(slot), regions(), false);
        }
    }
    // All tasks use the same virtual layout. Published RX pages are added
    // separately as they start out kernel-only.
    USER_PAGES = tables.0[..next]
        .iter()
        .flatten()
        .filter(|&&e| e & (USER | AF | 3) == USER | AF | 3)
        .count() as u32;
    crate::mmu::enable(tables.0.as_ptr() as usize, true);
    if gic {
        // Check the installed translations without touching the controller.
        for addr in gic_pages() {
            check_device_page(addr, false);
        }
    }
}

// Only the trusted console can request publication, between commands.
// No guest-supplied addresses. The staging area is always non-executable.
const UFS: usize = 0x4804000;
static mut HAS_UFS: bool = false;
static mut PORT_PAGES: u32 = 0;
static mut USER_PAGES: u32 = 0;
pub unsafe fn user_pages(slot: usize) -> u32 {
    let mut pages = USER_PAGES;
    if slot >= 2 {
        pages -= PORT_PAGES;
        for (start, end) in service_ranges() { pages -= ((end - start) / PAGE) as u32; }
    }
    pages + if PUBLISHED[slot] { 512 } else { 0 }
}
static mut AVAILABLE: bool = false;
pub unsafe fn publish(commit: bool) -> bool {
    if !AVAILABLE || !commit {
        return AVAILABLE;
    }
    let entries = if ACTIVE == 0 {
        process_tables::code(&mut *(&raw mut TABLES))
    } else {
        process_tables::code(&mut ROOTS[ACTIVE - 2])
    };
    let mut protect = |attr: u64| {
        for (i, entry) in entries.iter_mut().enumerate() {
            core::ptr::write_volatile(
                entry,
                (physical(ACTIVE, CODE, 0) + i * PAGE) as u64 | attr | NG | AF | 3,
            );
        }
        invalidate_user(ACTIVE as u8);
    };
    protect(RAM | XN);
    core::ptr::copy_nonoverlapping(STAGING as *const u8, CODE as *mut u8, 0x200000);
    sync_code(CODE);
    PUBLISHED[ACTIVE] = true;
    protect(RAM | RO | USER | PXN);
    true
}

// Only publication and fork write executable bytes. Clean through the
// alias used for the copy, then discard stale instructions on CPU 0.
unsafe fn sync_code(start: usize) {
    let ctr: u64;
    asm!("mrs {}, ctr_el0",out(reg)ctr);
    for address in (start..start + 2 * MB).step_by(4 << ((ctr >> 16) & 15)) {
        asm!("dc cvau, {}",in(reg)address);
    }
    asm!("dsb ish", "ic iallu", "dsb ish", "isb");
}

const MB: usize = 1 << 20;
use dcpu32_arm64::exec_layout::EXEC as SCRATCH;
static mut ACTIVE: usize = 0;
static mut ACTIVE_ASID: u8 = 0;
// Service ASIDs are disjoint from all application ASIDs, even on 8-bit CPUs.
const _: () = assert!(2 * SLOTS <= IDLE_ASID as usize);

fn service_ranges() -> [(usize, usize); 5] {
    let top = &raw const crate::client_sp as usize;
    [
        (0x40800000, 0x40804000),
        (0x40904000, &raw const user_end as usize),
        (&raw const shared_start as usize, top - MB),
        (top, &raw const monitor_sp as usize),
        (super::BASE, (super::BASE + super::WIDTH * super::HEIGHT * 4).next_multiple_of(PAGE)),
    ]
}
static mut PUBLISHED: [bool; SLOTS] = [false; SLOTS];
static mut PROCESS_END: usize = 2;

fn physical(slot: usize, va: usize, offset: usize) -> usize {
    if slot == 0 {
        va
    } else {
        process_ram::bank(slot) + offset
    }
}

// Only private ranges change. The server sees the current IPC owner's
// staging buffers. The service root also retains the console globals and heap.
fn regions() -> [(usize, usize, usize); 4] {
    [
        (CODE, 6 * MB, 0),
        (&raw const crate::client_sp as usize - MB, MB, 6 * MB),
        (0x40804000, MB, 7 * MB),
        (SCRATCH, 4 * MB, 8 * MB),
    ]
}

pub unsafe fn duplicate(parent: usize, child: usize) -> Result<(), u32> {
    if parent != ACTIVE || parent == child || !(2..PROCESS_END).contains(&child) {
        return Err(11);
    }
    // The slot is inactive. Workers detach before the owner can fork.
    invalidate_user(child as u8);
    for (va, len, offset) in regions() {
        let target = physical(child, va, offset) as *mut u8;
        if va == SCRATCH {
            core::ptr::write_bytes(target, 0, len);
        } else {
            core::ptr::copy_nonoverlapping(va as *const u8, target, len);
        }
    }
    if PUBLISHED[parent] { sync_code(process_ram::bank(child)); }
    let root = &mut ROOTS[child - 2];
    process_tables::build(root, &*(&raw const TABLES),
        process_ram::bank(child), regions(), PUBLISHED[parent]);
    process_tables::restrict(root, service_ranges());
    PUBLISHED[child] = PUBLISHED[parent];
    Ok(())
}

pub unsafe fn activate(slot: usize, service: bool) {
    assert!(slot == 0 || (2..PROCESS_END).contains(&slot));
    let asid = if service && slot != 0 { SLOTS + slot } else { slot } as u8;
    if ACTIVE == slot && ACTIVE_ASID == asid {
        return;
    }
    let root = if slot == 0 {
        &raw const TABLES as usize
    } else if service {
        &raw const SERVICE_ROOTS[slot - 2] as usize
    } else {
        &raw const ROOTS[slot - 2] as usize
    };
    // Only the non-global regions differ across these roots.
    activate_user(root, asid);
    #[cfg(feature = "virt-process")]
    {
        let active: u64;
        core::arch::asm!("mrs {}, ttbr0_el1", out(reg) active);
        assert_eq!(active, crate::mmu::ttbr(root, asid));
        // Check the actual translation, including cached TLB entries, when
        // switching IPC owners and when reusing an application slot.
        assert_eq!(user_page(STAGING as u64), Some(physical(slot, STAGING, STAGING - CODE) as u64));
        if slot != 0 {
            assert_eq!(user_readable(CODE as u64), !service && PUBLISHED[slot]);
            assert!(!user_readable(&raw const SERVICE_ROOTS as u64));
        }
    }
    // Check permissions without issuing a transaction to the controller.
    if HAS_UFS {
        assert_eq!(user_readable(UFS as u64), slot == 0 || service);
    }
    for (start, end) in service_ranges() {
        if start != end {
            assert_eq!(user_readable(start as u64), slot == 0 || service);
            assert_eq!(user_readable((end - 1) as u64), slot == 0 || service);
        }
    }
    ACTIVE_ASID = asid;
    ACTIVE = slot;
}

const STAGING: usize = CODE + 4 * MB;

// Only after publication. The staging word is private, initialized and no
// longer being copied. Never take the probe address from a user register.
unsafe fn published_child(slot: usize, ttbr: u64) -> bool {
    slot == ACTIVE && (2..PROCESS_END).contains(&slot) && PUBLISHED[slot]
        && ttbr == crate::mmu::ttbr(&raw const ROOTS[slot - 2] as usize, slot as u8)
}

pub fn child_stack(sp: u64) -> bool {
    let top = &raw const crate::client_sp as u64;
    sp & 15 == 0 && (top - MB as u64..top).contains(&sp)
}

pub unsafe fn entry_mapping(slot: usize, ttbr: u64, sp: u64) -> Result<crate::handoff::Mapping, u32> {
    if !published_child(slot, ttbr) { return Err(10); }
    private_mapping(slot, sp, CODE + PAGE)
}

unsafe fn private_mapping(slot: usize, sp: u64, pc: usize) -> Result<crate::handoff::Mapping, u32> {
    if !child_stack(sp) { return Err(11); }
    let (base, _, offset) = regions()[1];
    let entry = (pc, physical(slot, CODE, pc - CODE));
    let stack = (sp as usize, physical(slot, base, offset) + (sp as usize - base));
    Ok(crate::handoff::Mapping { text: entry, stack })
}

pub unsafe fn fork_slice(slot: usize, frame: crate::Frame, tp: u64) -> Result<crate::handoff::Slice, u32> {
    if !(2..PROCESS_END).contains(&slot) || !PUBLISHED[slot] { return Err(10); }
    if !(CODE + PAGE..CODE + 2 * MB).contains(&(frame.pc as usize))
        || frame.pc & 3 != 0 || frame.pstate & 15 != 0 { return Err(13); }
    let ttbr = crate::mmu::ttbr(&raw const ROOTS[slot - 2] as usize, slot as u8);
    let mapping = private_mapping(slot, frame.sp, frame.pc as usize)?;
    Ok(crate::handoff::Slice::new(frame, tp, ttbr, Some(mapping)))
}

pub unsafe fn probe_child(slot: usize, ttbr: u64) -> [u32; 3] {
    if !published_child(slot, ttbr) {
        return [0, slot as u32, 10];
    }
    let text = (CODE, physical(slot, CODE, 0));
    let scratch = (STAGING, text.1 + (STAGING - CODE));
    let mut mask = 0;
    for cpu in 1..8 {
        let mapping = crate::handoff::Mapping { text, stack: scratch };
        let rc = crate::handoff::probe(cpu, ttbr, mapping, STAGING as *mut u64);
        if rc != 0 { return [mask, slot as u32, rc]; }
        mask |= 1 << cpu;
    }
    [mask, slot as u32, 0]
}

// Both fork images exist and CPU 0 has selected the child. Keep the two
// saved POSIX frames untouched while running the bounded EL0 rendezvous.
pub unsafe fn probe_pair(parent: usize, child: usize) -> u32 {
    use core::sync::atomic::{AtomicU64, Ordering};
    #[link_section = ".rendezvous"]
    static FLAGS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
    let slots = [parent, child];
    if child != ACTIVE || parent == child || !slots.iter().all(|&id|
        (2..PROCESS_END).contains(&id) && PUBLISHED[id]) { return 1; }
    let roots = slots.map(|id| crate::mmu::ttbr(&raw const ROOTS[id - 2] as usize, id as u8));
    let markers = slots.map(|id| (process_ram::bank(id) + (STAGING - CODE)) as *mut u64);
    for flag in &FLAGS { flag.store(0, Ordering::Release); }
    let flags = FLAGS.as_ptr() as usize;
    let access = |grant| {
        for slot in slots {
            process_tables::rendezvous(&mut ROOTS[slot - 2], flags, grant);
            invalidate_user(slot as u8);
        }
        assert_eq!(user_readable(flags as u64), grant);
        assert!(!user_readable((flags + PAGE) as u64));
    };
    access(true);
    let result = crate::handoff::pair(super::FORK_CPUS, roots, STAGING, flags, markers);
    access(false);
    result
}
