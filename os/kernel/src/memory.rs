//! Private physical pages for forked processes. Each reusable task slot
//! owns one arena, so reclaiming a dead child needs no allocator metadata.
use core::{ops::Range, ptr};
use dcpu32_os_abi::MAX_TASKS;

const PAGE: u32 = 4096;
const ENTRIES: u32 = PAGE / 4;
const FRAME: u32 = !(PAGE - 1);
const ENOMEM: u32 = 12;
const EFAULT: u32 = 14;
// Dispatch uses the root page number as a 16-bit ASID.
const ASID_LIMIT: u32 = PAGE * (1 << 16);

pub struct ForkMemory {
    lower: u32,
    limit: u32,
}

impl ForkMemory {
    pub const fn new() -> Self {
        Self { lower: 0, limit: 0 }
    }

    pub fn configure(&mut self, lower: u32, ram: u32) {
        self.lower = lower;
        self.limit = ram.min(ASID_LIMIT) & FRAME;
    }

    fn arena(&self, slot: usize) -> Result<Range<u32>, u32> {
        if slot >= MAX_TASKS || self.lower == 0 || self.lower % PAGE != 0 {
            return Err(ENOMEM);
        }
        let pages = self.limit.saturating_sub(self.lower) / PAGE / MAX_TASKS as u32;
        if pages == 0 {
            return Err(ENOMEM);
        }
        let length = pages * PAGE;
        let start = self.lower + slot as u32 * length;
        Ok(start..start + length)
    }

    /// The scheduler supplies an existing trusted root and a free task slot.
    /// Boot and all clones give each mapped RAM page a private frame.
    pub fn clone_process(&mut self, parent_root: u32, child_slot: usize) -> Result<u32, u32> {
        let arena = self.arena(child_slot)?;
        // In supervisor mode addresses are physical. Interrupts are disabled
        // until dispatch, so the validated page tables cannot change underneath us.
        let root = unsafe { self.clone_in(0, parent_root, arena)? };
        #[cfg(not(test))]
        unsafe {
            unsafe extern "C" {
                fn invalidate_child_asid(root: u32);
            }
            invalidate_child_asid(root);
        }
        Ok(root)
    }

    // base is zero on hardware; tests supply an aligned backing allocation.
    // Safety: source frames and the destination arena must be accessible RAM
    // at base + physical address and be exclusively managed by the supervisor.
    unsafe fn clone_in(&self, base: usize, parent: u32, arena: Range<u32>) -> Result<u32, u32> {
        let word = |address: u32| (base + address as usize) as *mut u32;
        let source_frame = |pa: u32| {
            if pa == 0 || pa % PAGE != 0 || pa >= self.limit || arena.contains(&pa) {
                return Err(EFAULT);
            }
            Ok(())
        };
        source_frame(parent)?;
        // Check the complete source before writing. In particular, a bad
        // late page must never allow us to overwrite a live source frame.
        let mut frames = 1;
        for dir in 0..ENTRIES {
            let pde = unsafe { word(parent + dir * 4).read() };
            if pde == 0 {
                continue;
            }
            if pde & !FRAME != 1 {
                return Err(EFAULT);
            }
            let table = pde & FRAME;
            source_frame(table)?;
            frames += 1;
            for i in 0..ENTRIES {
                let pte = unsafe { word(table + i * 4).read() };
                if pte == 0 {
                    continue;
                }
                // Valid user flags with W => R and W mutually exclusive with X.
                if !matches!(pte & !FRAME, 0x11 | 0x13 | 0x17 | 0x19 | 0x1b) {
                    return Err(EFAULT);
                }
                source_frame(pte & FRAME)?;
                frames += 1;
            }
        }
        if frames > (arena.end - arena.start) / PAGE {
            return Err(ENOMEM);
        }

        let root = arena.start;
        let mut next = root + PAGE;
        unsafe { ptr::write_bytes(word(root), 0, ENTRIES as usize) };
        for dir in 0..ENTRIES {
            let pde = unsafe { word(parent + dir * 4).read() };
            if pde == 0 {
                continue;
            }
            let src_table = pde & FRAME;
            let table = next;
            next += PAGE;
            unsafe {
                ptr::write_bytes(word(table), 0, ENTRIES as usize);
                word(root + dir * 4).write(table | 1);
            }
            for i in 0..ENTRIES {
                let pte = unsafe { word(src_table + i * 4).read() };
                if pte != 0 {
                    unsafe {
                        ptr::copy_nonoverlapping(word(pte & FRAME), word(next), ENTRIES as usize);
                        word(table + i * 4).write(next | (pte & !FRAME));
                    }
                    next += PAGE;
                }
            }
        }
        Ok(root)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_copy_preserves_rights_and_slot_reuse_removes_old_mappings() {
        let mut words = std::vec![0u32; 64 * ENTRIES as usize];
        let base = words.as_mut_ptr() as usize;
        let at = |address: u32| address as usize / 4;
        let mut memory = ForkMemory::new();
        memory.configure(8 * PAGE, 64 * PAGE);
        words[at(PAGE)] = 2 * PAGE + 1;
        words[at(2 * PAGE)] = 3 * PAGE + 0x17;
        words[at(2 * PAGE) + 1] = 4 * PAGE + 0x1b;
        words[at(3 * PAGE)] = 17;
        let arena = memory.arena(2).unwrap();
        let child = unsafe { memory.clone_in(base, PAGE, arena.clone()) }.unwrap();
        let table = words[at(child)] & FRAME;
        let page = words[at(table)];
        assert_eq!(page & !FRAME, 0x17);
        assert_eq!(words[at(table) + 1] & !FRAME, 0x1b);
        assert_eq!(words[at(page & FRAME)], 17);
        words[at(page & FRAME)] = 23;
        assert_eq!(words[at(3 * PAGE)], 17);

        words[at(2 * PAGE) + 1] = 0;
        unsafe { memory.clone_in(base, PAGE, arena) }.unwrap();
        assert_eq!(words[at(table) + 1], 0);
        assert_eq!(words[at(page & FRAME)], 17);
    }

    #[test]
    fn malformed_mappings_and_exhaustion_leave_the_destination_untouched() {
        let mut words = std::vec![0u32; 64 * ENTRIES as usize];
        let base = words.as_mut_ptr() as usize;
        let mut memory = ForkMemory::new();
        memory.configure(8 * PAGE, 64 * PAGE);
        let arena = memory.arena(0).unwrap();
        words[(arena.start / 4) as usize] = 99;
        words[(PAGE / 4) as usize] = 2 * PAGE | 1;
        for bad in [0xffff2000 | 0x17, 3 * PAGE | 0x1f, arena.start | 0x13] {
            words[(2 * PAGE / 4) as usize] = bad;
            assert_eq!(unsafe { memory.clone_in(base, PAGE, arena.clone()) }, Err(EFAULT));
        }
        words[(2 * PAGE / 4) as usize] = 3 * PAGE | 0x17;
        assert_eq!(unsafe { memory.clone_in(base, PAGE, arena.start..arena.start + PAGE) }, Err(ENOMEM));
        assert_eq!(words[(arena.start / 4) as usize], 99);
    }
}
