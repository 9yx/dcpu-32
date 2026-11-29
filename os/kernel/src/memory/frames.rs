//! Bitmap of allocated physical pages in free board RAM.
use super::{ASID_LIMIT, ENOMEM, PAGE};

const WORDS: usize = (ASID_LIMIT / PAGE / u32::BITS) as usize;

pub(super) struct FramePool {
    used: [u32; WORDS],
    first: u32,
    end: u32,
    next: u32,
    available: u32,
}

impl FramePool {
    pub const fn new() -> Self {
        Self { used: [0; WORDS], first: 0, end: 0, next: 0, available: 0 }
    }

    pub fn configure(&mut self, lower: u32, limit: u32) {
        self.used.fill(0);
        self.first = lower.div_ceil(PAGE).max(1);
        self.end = if lower == 0 || lower % PAGE != 0 { 0 } else { limit / PAGE };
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
            self.used[(page / 32) as usize] &= !(1 << (page % 32));
            self.next = self.next.min(page);
            self.available += 1;
        }
    }
}
