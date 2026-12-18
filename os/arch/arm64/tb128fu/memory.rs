//! Single-core TB128FU identity map, installed once after validating the FDT.
//! Keep the two trusted clients in one address space and DMA outside the cache.
use core::arch::asm;
use super::process_ram::{self, BANK, BASE_SLOTS};
pub use super::process_ram::SLOTS;

const PAGE: usize = 4096;
const USER: u64 = 1 << 6;
const RO: u64 = 1 << 7;
const PXN: u64 = 1 << 53;
const UXN: u64 = 1 << 54;
const XN: u64 = PXN | UXN;
const RAM: u64 = 0b11 << 8; // inner shareable, MAIR index 0
const UNCACHED: u64 = (0b10 << 8) | (1 << 2) | XN;
const DEVICE: u64 = (0b10 << 8) | (2 << 2) | XN;
const AF: u64 = 1 << 10;

#[repr(align(4096))]
struct Tables([[u64; 512]; 43]);
static mut TABLES: Tables = Tables([[0; 512]; 43]);

impl Tables {
    fn map(&mut self, next: &mut usize, start: usize, end: usize, attr: u64) {
        assert_eq!(start % PAGE, 0);
        let base = self.0.as_ptr() as usize;
        for addr in (start..end).step_by(PAGE) {
            let mut table = 0;
            for shift in [30, 21] {
                let slot = &mut self.0[table][(addr >> shift) & 511];
                if *slot == 0 {
                    *slot = (base + *next * PAGE) as u64 | 3;
                    *next += 1;
                }
                table = (*slot as usize - base) / PAGE;
            }
            let slot = &mut self.0[table][(addr >> 12) & 511];
            assert_eq!(*slot, 0);
            *slot = addr as u64 | attr | AF | 3;
        }
    }
}

extern "C" {
    static text_end: u8;
    static user_end: u8;
    static cpu_mail_start: u8;
    static shared_start: u8;
    static monitor_sp: u8;
    static kernel_sp: u8;
}

pub unsafe fn enable(devices: u32, sensors: super::health::Resources) {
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
    map(0x40800000, 0x40804000, UNCACHED | USER);
    map(0x40804000, end, RAM | USER | XN);
    let mail = &raw const cpu_mail_start as usize;
    map(end, mail, RAM | XN);
    map(mail, shared, UNCACHED);
    map(shared, stacks, RAM | USER | XN);
    map(stacks, &raw const kernel_sp as usize, RAM | XN);
    map(
        super::BASE,
        super::BASE + super::WIDTH * super::HEIGHT * 4,
        UNCACHED | USER,
    );
    if devices & (1 << 25) != 0 {
        map(0x42000000, 0x42200000, RAM | XN);
        map(0x42200000, 0x42800000, RAM | USER | XN);
        AVAILABLE = true;
    }
    let mut port = |addr| map(addr, addr + PAGE, DEVICE | USER);
    if devices & (1 << 24) != 0 {
        port(0x4804000);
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
        map(SCRATCH, SCRATCH + 4 * MB, RAM | USER | XN);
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
    }
    // All tasks use the same virtual layout. Published RX pages are added
    // separately as they start out kernel-only.
    USER_PAGES = tables.0[..next]
        .iter()
        .flatten()
        .filter(|&&e| e & (USER | AF | 3) == USER | AF | 3)
        .count() as u32;
    // 4 KiB granule, 39-bit TTBR0, 32-bit physical addresses. Disable TTBR1.
    // MAIR: normal WBWA, normal non-cacheable, Device-nGnRnE.
    let tcr: u64 = (1 << 23) | (3 << 12) | (1 << 10) | (1 << 8) | 25;
    asm!(
        "dsb sy", "ic iallu", "dsb sy", "isb",
        "msr mair_el1, {mair}", "msr tcr_el1, {tcr}", "msr ttbr0_el1, {root}",
        "isb", "tlbi vmalle1", "dsb sy", "isb",
        "mrs {tmp}, sctlr_el1", "orr {tmp}, {tmp}, #1", "orr {tmp}, {tmp}, #4", "orr {tmp}, {tmp}, #0x1000",
        "msr sctlr_el1, {tmp}", "isb",
        mair=in(reg) 0x44ffu64, tcr=in(reg)tcr, root=in(reg)tables.0.as_ptr(),
        tmp=out(reg) _,
    );
}

// Only the trusted console can request publication, between commands.
// No guest-supplied addresses. The staging area is always non-executable.
static mut USER_PAGES: u32 = 0;
pub unsafe fn user_pages(slot: usize) -> u32 {
    USER_PAGES + if PUBLISHED[slot] { 512 } else { 0 }
}
static mut AVAILABLE: bool = false;
pub unsafe fn publish(commit: bool) -> bool {
    if !AVAILABLE || !commit {
        return AVAILABLE;
    }
    const BASE: usize = 0x42000000;
    let tables = &mut *(&raw mut TABLES);
    let base = tables.0.as_ptr() as usize;
    let mut index = 0;
    for shift in [30, 21] {
        index = (tables.0[index][(BASE >> shift) & 511] as usize - base) / PAGE;
    }
    let entries = &mut tables.0[index];
    let mut protect = |attr: u64| {
        for (i, entry) in entries.iter_mut().enumerate() {
            core::ptr::write_volatile(
                entry,
                (physical(ACTIVE, BASE, 0) + i * PAGE) as u64 | attr | AF | 3,
            );
        }
        // Only permissions change, on the one online core.
        asm!("dsb ishst", "tlbi vmalle1", "dsb ish", "isb");
    };
    protect(RAM | XN);
    core::ptr::copy_nonoverlapping(0x42400000 as *const u8, BASE as *mut u8, 0x200000);
    let ctr: u64;
    asm!("mrs {}, ctr_el0",out(reg)ctr);
    for address in (BASE..BASE + 0x200000).step_by(4 << ((ctr >> 16) & 15)) {
        asm!("dc cvau, {}",in(reg)address);
    }
    asm!("dsb ish", "ic iallu", "dsb ish", "isb");
    PUBLISHED[ACTIVE] = true;
    protect(RAM | RO | USER | PXN);
    true
}

const MB: usize = 1 << 20;
use dcpu32_arm64::exec_layout::EXEC as SCRATCH;
static mut ACTIVE: usize = 0;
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
// staging buffers. Sysmem grants, devices and the server heap stay shared.
fn regions() -> [(usize, usize, usize); 4] {
    [
        (0x42000000, 6 * MB, 0),
        (&raw const crate::client_sp as usize - MB, MB, 6 * MB),
        (0x40804000, MB, 7 * MB),
        (SCRATCH, 4 * MB, 8 * MB),
    ]
}

pub unsafe fn duplicate(parent: usize, child: usize) -> Result<(), u32> {
    if parent != ACTIVE || !(2..PROCESS_END).contains(&child) {
        return Err(11);
    }
    for (va, len, offset) in regions() {
        let target = physical(child, va, offset) as *mut u8;
        if va == SCRATCH {
            core::ptr::write_bytes(target, 0, len);
        } else {
            core::ptr::copy_nonoverlapping(va as *const u8, target, len);
        }
    }
    PUBLISHED[child] = PUBLISHED[parent];
    Ok(())
}

pub unsafe fn activate(slot: usize) {
    if ACTIVE == slot {
        return;
    }
    let tables = &mut *(&raw mut TABLES);
    let base = tables.0.as_ptr() as usize;
    let l2 = (tables.0[0][1] as usize - base) / PAGE;
    // Break before make for a changed physical address under the same ASID.
    for install in [false, true] {
        for (start, len, offset) in regions() {
            for va in (start..start + len).step_by(PAGE) {
                let table = (tables.0[l2][(va >> 21) & 511] as usize - base) / PAGE;
                let entry = &mut tables.0[table][(va >> 12) & 511];
                let attr = if (0x42000000..0x42200000).contains(&va) {
                    if PUBLISHED[slot] {
                        USER | RO | PXN
                    } else {
                        XN
                    }
                } else {
                    USER | XN
                };
                let pa = physical(slot, va, offset + va - start);
                core::ptr::write_volatile(
                    entry,
                    if install {
                        pa as u64 | RAM | attr | AF | 3
                    } else {
                        0
                    },
                );
            }
        }
        asm!("dsb ishst", "tlbi vmalle1", "dsb ish", "isb");
    }
    asm!("ic iallu", "dsb ish", "isb");
    ACTIVE = slot;
}
