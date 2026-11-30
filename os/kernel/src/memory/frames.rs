//! Free board RAM allocation and reference counts for shared pages.
use super::{file_end, ASID_LIMIT, ENOMEM, FRAME, PAGE};
use dcpu32_os_abi::vm::FILE_MAPPING_SLOTS;

const PAGES: usize = (ASID_LIMIT / PAGE) as usize;
const WORDS: usize = PAGES / u32::BITS as usize;

pub(super) struct FramePool {
    used: [u32; WORDS],
    // Zero denotes an ordinary frame. A shared frame stays shared at one reference.
    shared: [u8; PAGES],
    // Each private file page owns a lease reference. EOF entries hold their
    // reference in the non-present PTE because they have no physical frame.
    mappings: [u8; PAGES],
    leases: [u32; FILE_MAPPING_SLOTS],
    read_only_leases: u64,
    released_leases: u64,
    first: u32,
    end: u32,
    next: u32,
    available: u32,
}

impl FramePool {
    pub const fn new() -> Self {
        Self {
            used: [0; WORDS], shared: [0; PAGES], mappings: [0; PAGES],
            leases: [0; FILE_MAPPING_SLOTS], read_only_leases: 0, released_leases: 0,
            first: 0, end: 0, next: 0, available: 0,
        }
    }

    pub fn configure(&mut self, lower: u32, limit: u32) {
        self.used.fill(0);
        self.first = lower.div_ceil(PAGE).max(1);
        self.end = if lower == 0 || lower % PAGE != 0 { 0 } else { limit / PAGE };
        self.shared[..self.end as usize].fill(0);
        self.mappings[..self.end as usize].fill(0);
        self.leases.fill(0);
        self.read_only_leases = 0;
        self.released_leases = 0;
        self.next = self.first;
        self.available = self.end.saturating_sub(self.first);
    }

    pub fn available(&self) -> u32 {
        self.available
    }

    pub fn contains(&self, address: u32) -> bool {
        let page = address / PAGE;
        (self.first..self.end).contains(&page)
    }

    pub fn allocated(&self, address: u32) -> bool {
        let page = address / PAGE;
        self.contains(address) && self.used[(page / 32) as usize] & (1 << (page % 32)) != 0
    }

    pub fn shared_refs(&self, address: u32) -> u8 {
        if self.contains(address) { self.shared[(address / PAGE) as usize] } else { 0 }
    }

    pub fn set_shared(&mut self, address: u32, shared: bool) {
        debug_assert!(self.allocated(address) && self.shared_refs(address) <= 1);
        self.shared[(address / PAGE) as usize] = u8::from(shared);
    }

    pub fn retain_shared(&mut self, address: u32) {
        let refs = &mut self.shared[(address / PAGE) as usize];
        debug_assert!(*refs != 0);
        *refs = refs.checked_add(1).expect("shared page reference count");
    }

    pub fn unused_lease(&self, lease: u32) -> bool {
        (1..=FILE_MAPPING_SLOTS as u32).contains(&lease)
            && self.leases[(lease - 1) as usize] == 0
            && self.released_leases & (1 << (lease - 1)) == 0
    }

    pub fn take_released_leases(&mut self) -> u64 {
        core::mem::take(&mut self.released_leases)
    }

    pub fn mark_read_only_lease(&mut self, lease: u32) {
        debug_assert!(self.unused_lease(lease));
        self.read_only_leases |= 1 << (lease - 1);
    }

    pub fn read_only_lease(&self, lease: u32) -> bool {
        lease != 0 && self.read_only_leases & (1 << (lease - 1)) != 0
    }

    pub fn retain_lease(&mut self, lease: u32) {
        if lease != 0 {
            self.leases[(lease - 1) as usize] += 1;
        }
    }

    fn release_lease(&mut self, lease: u32) {
        if lease == 0 {
            return;
        }
        let references = &mut self.leases[(lease - 1) as usize];
        *references -= 1;
        if *references == 0 {
            self.read_only_leases &= !(1 << (lease - 1));
            self.released_leases |= 1 << (lease - 1);
        }
    }

    pub fn frame_lease(&self, address: u32) -> u32 {
        if self.contains(address) { u32::from(self.mappings[(address / PAGE) as usize]) } else { 0 }
    }

    pub fn attach_lease(&mut self, address: u32, lease: u32) {
        debug_assert!(self.allocated(address) && self.frame_lease(address) == 0);
        self.mappings[(address / PAGE) as usize] = lease as u8;
        self.retain_lease(lease);
    }

    pub fn detach_lease(&mut self, address: u32) {
        let lease = core::mem::take(&mut self.mappings[(address / PAGE) as usize]);
        if lease != 0 {
            self.release_lease(u32::from(lease));
        }
    }

    pub fn release_entry(&mut self, pte: u32) {
        if file_end(pte) {
            self.release_lease(pte / PAGE);
        } else {
            self.release(pte & FRAME);
        }
    }

    pub fn take(&mut self) -> Result<u32, u32> {
        if self.available == 0 {
            return Err(ENOMEM);
        }
        let mut word = (self.next / 32) as usize;
        let mut free = !self.used[word] & (u32::MAX << (self.next % 32));
        while free == 0 {
            word += 1;
            free = !self.used[word];
        }
        let bit = free.trailing_zeros();
        let page = word as u32 * 32 + bit;
        debug_assert!(page < self.end);
        self.used[word] |= 1 << bit;
        self.next = page + 1;
        self.available -= 1;
        Ok(page * PAGE)
    }

    /// Boot pages and MMIO are outside the pool and remain reserved.
    pub fn release(&mut self, address: u32) {
        if self.contains(address) {
            assert!(self.allocated(address));
            let page = address / PAGE;
            let refs = &mut self.shared[page as usize];
            if *refs > 1 {
                *refs -= 1;
                return;
            }
            *refs = 0;
            self.detach_lease(address);
            self.used[(page / 32) as usize] &= !(1 << (page % 32));
            self.next = self.next.min(page);
            self.available += 1;
        }
    }
}
