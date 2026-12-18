//! Free board RAM allocation and reference counts for shared pages.
use super::{file_end, EOF_EXTENT, PageGrant, ASID_LIMIT, EINVAL, ENOMEM, FRAME, PAGE};
use dcpu32_os_abi::{cgroup::GROUPS,vm::{FILE_MAPPING_SLOTS, MAPPING_BANKS, MAPPING_SLOTS}};

const PAGES: usize = (ASID_LIMIT / PAGE) as usize;
const WORDS: usize = PAGES / u32::BITS as usize;
const CACHE_BUCKETS: usize = 8_192;
const _: () = assert!(PAGES - 1 <= u16::MAX as usize);
const _: () = assert!(MAPPING_SLOTS <= u16::MAX as usize);

pub(super) struct FramePool {
    charge_group: u8,
    frame_group: [u8; PAGES],
    parents: [u8; GROUPS],
    // Zero encodes unlimited, so the boot frame pool stays in BSS.
    limits: [u32; GROUPS],
    charged: [u32; GROUPS],
    used: [u32; WORDS],
    // Zero denotes an ordinary frame. A shared frame stays shared at one reference.
    shared: [u32; PAGES],
    // Each file page owns a lease reference. EOF entries hold their
    // reference in the non-present PTE because they have no physical frame.
    mappings: [u16; PAGES],
    leases: [u32; MAPPING_SLOTS],
    read_only_leases: u64,
    borrowed_leases: [u64; MAPPING_BANKS],
    released_leases: [u64; MAPPING_BANKS],
    written_leases: u64,
    pending_write_times: u64,
    written_ranges: [[u32; 2]; FILE_MAPPING_SLOTS],
    pending_ranges: [[u32; 2]; FILE_MAPPING_SLOTS],
    mapped_write_notice: bool,
    // A user page-table frame may have one lazily allocated grant table.
    grant_tables: [u16; PAGES],
    // A table's lock bitmap tracks deviations from its root's future mode.
    lock_tables: [u16; PAGES],
    future_locks: [u32; WORDS],
    // Weak index: the last PTE reference removes its frame from the index.
    // Frame zero is reserved. The file page number is stored plus one.
    cache_buckets: [u16; CACHE_BUCKETS],
    cache_next: [u16; PAGES],
    cache_key: [u64; PAGES],
    dma_reserved: u8,
    first: u32,
    end: u32,
    next: u32,
    available: u32,
}

impl FramePool {
    pub const fn new() -> Self {
        Self {
            charge_group: 0, frame_group: [0; PAGES],
            parents: [0; GROUPS], limits: [0; GROUPS], charged: [0; GROUPS],
            used: [0; WORDS], shared: [0; PAGES], mappings: [0; PAGES],
            leases: [0; MAPPING_SLOTS], read_only_leases: 0, borrowed_leases: [0; MAPPING_BANKS],
            released_leases: [0; MAPPING_BANKS], grant_tables: [0; PAGES],
            lock_tables: [0; PAGES], future_locks: [0; WORDS],
            written_leases: 0, pending_write_times: 0,
            written_ranges: [[0; 2]; FILE_MAPPING_SLOTS],
            pending_ranges: [[0; 2]; FILE_MAPPING_SLOTS],
            mapped_write_notice: false,
            cache_buckets: [0; CACHE_BUCKETS], cache_next: [0; PAGES], cache_key: [0; PAGES],
            dma_reserved: 0, first: 0, end: 0, next: 0, available: 0,
        }
    }

    pub fn configure(&mut self, lower: u32, limit: u32) {
        self.used.fill(0);
        self.dma_reserved = 0;
        self.first = lower.div_ceil(PAGE).max(1);
        self.end = if lower == 0 || lower % PAGE != 0 { 0 } else { limit / PAGE };
        self.charge_group = 0;
        self.frame_group[..self.end as usize].fill(0);
        self.parents.fill(0);
        self.limits.fill(0);
        self.charged.fill(0);
        self.shared[..self.end as usize].fill(0);
        self.mappings[..self.end as usize].fill(0);
        self.leases.fill(0);
        self.read_only_leases = 0;
        self.borrowed_leases.fill(0);
        self.released_leases.fill(0);
        self.written_leases = 0;
        self.pending_write_times = 0;
        self.mapped_write_notice = false;
        self.grant_tables[..self.end as usize].fill(0);
        self.lock_tables[..self.end as usize].fill(0);
        self.future_locks.fill(0);
        self.cache_buckets.fill(0);
        self.cache_key[..self.end as usize].fill(0);
        self.next = self.first;
        self.available = self.end.saturating_sub(self.first);
    }

    pub fn reserve_dma(&mut self, device: usize) -> Result<(), u32> {
        let &(_, start, limit) = dcpu32_os_abi::vm::VIRTIO_WINDOWS.get(device).ok_or(EINVAL)?;
        let bit = 1 << device;
        if self.dma_reserved & bit != 0 { return Ok(()); }
        let first = start / PAGE;
        let end = (limit / PAGE).min(self.end);
        if self.first > first || (first..end).any(|p| self.allocated(p * PAGE)) {
            return Err(ENOMEM);
        }
        for page in first..end {
            self.used[(page / 32) as usize] |= 1 << (page % 32);
            self.available -= 1;
        }
        self.dma_reserved |= bit;
        Ok(())
    }

    pub fn dma_page(&self, address: u32) -> bool {
        self.dma_reserved != 0 && self.contains(address) &&
            dcpu32_os_abi::vm::VIRTIO_WINDOWS.iter().enumerate().any(|(i, &(_, start, end))|
                self.dma_reserved & (1 << i) != 0 && (start..end).contains(&address))
    }

    /// Ordinary MAP_FIXED may recycle an exclusively owned anonymous frame.
    /// DMA frames must stay in the aperture regardless of their reference count.
    pub fn reusable_for_map(&self, frame: u32) -> bool {
        self.shared_refs(frame) <= 1 && !self.dma_page(frame)
    }

    pub fn memory_pages(&self) -> [u32; 2] {
        let reserved: u32 = dcpu32_os_abi::vm::VIRTIO_WINDOWS.iter().enumerate()
            .filter(|(i, _)| self.dma_reserved & (1 << i) != 0)
            .map(|(_, &(_, start, end))| (end / PAGE).min(self.end).saturating_sub(start / PAGE))
            .sum();
        [self.end.saturating_sub(self.first) - reserved, self.available]
    }

    pub fn set_charge_group(&mut self, group: u8) {
        self.charge_group = group;
    }
    pub fn available(&self) -> u32 {
        let mut pages = self.available;
        let mut group = self.charge_group as usize;
        while group != 0 {
            if let Some(limit) = self.limits[group].checked_sub(1) {
                pages = pages.min(limit.saturating_sub(self.charged[group]));
            }
            group = self.parents[group] as usize;
        }
        pages
    }
    fn charge(&mut self, mut group: usize, allocate: bool) {
        loop {
            if allocate {
                self.charged[group] += 1;
            } else {
                self.charged[group] -= 1;
            }
            if group == 0 {
                break;
            }
            group = self.parents[group] as usize;
        }
    }
    pub fn cgroup_memory(
        &mut self,
        op: u32,
        slot: usize,
        parent: usize,
        arg: u32,
    ) -> Result<[u32; 4], u32> {
        use dcpu32_os_abi::cgroup::*;
        if slot >= GROUPS || parent >= GROUPS {
            return Err(EINVAL);
        }
        match op {
            CREATE => {
                self.parents[slot] = parent as u8;
                self.limits[slot] = 0;
                self.charged[slot] = 0;
            }
            REMOVE => {
                // Shared pages can outlive every member. The parent already
                // includes these charges. Transfer future uncharges to it.
                if self.charged[slot] != 0 {
                    for owner in &mut self.frame_group[self.first as usize..self.end as usize] {
                        if *owner as usize == slot {
                            *owner = parent as u8;
                        }
                    }
                }
                self.charged[slot] = 0;
                self.parents[slot] = 0;
                self.limits[slot] = 0;
            }
            MEMORY_SET => {
                if arg < self.charged[slot] {
                    return Err(16);
                }
                self.limits[slot] = arg.wrapping_add(1);
            }
            MEMORY_GET => {}
            _ => return Err(EINVAL),
        }
        Ok([self.limits[slot].wrapping_sub(1), self.charged[slot], 0, 0])
    }

    pub fn contains(&self, address: u32) -> bool {
        let page = address / PAGE;
        (self.first..self.end).contains(&page)
    }

    pub fn allocated(&self, address: u32) -> bool {
        let page = address / PAGE;
        self.contains(address) && self.used[(page / 32) as usize] & (1 << (page % 32)) != 0
    }

    pub fn shared_refs(&self, address: u32) -> u32 {
        if self.contains(address) { self.shared[(address / PAGE) as usize] } else { 0 }
    }

    pub fn set_shared(&mut self, address: u32, shared: bool) {
        debug_assert!(self.allocated(address) && self.shared_refs(address) <= 1);
        self.shared[(address / PAGE) as usize] = u32::from(shared);
    }

    pub fn retain_shared(&mut self, address: u32) {
        let refs = &mut self.shared[(address / PAGE) as usize];
        debug_assert!(*refs != 0);
        *refs = refs.checked_add(1).expect("shared page reference count");
    }

    pub fn unused_lease(&self, lease: u32) -> bool {
        if !(1..=MAPPING_SLOTS as u32).contains(&lease) {
            return false;
        }
        let index = (lease - 1) as usize;
        self.leases[index] == 0 && self.released_leases[index / 64] & (1 << (index % 64)) == 0
    }

    pub fn take_released_leases(&mut self, bank: usize) -> u64 {
        core::mem::take(&mut self.released_leases[bank])
    }

    pub fn note_mapped_writes(&mut self, grants: impl IntoIterator<Item = PageGrant>) {
        for grant in grants {
            let bit = grant.lease_bit();
            if bit == 0 {
                continue;
            }
            debug_assert!(self.borrowed_leases[0] & bit != 0);
            let index = (grant.lease() - 1) as usize;
            let start = grant.file_offset();
            let end = start + PAGE;
            if self.written_leases & bit == 0 {
                self.written_ranges[index] = [start, end];
                self.mapped_write_notice = true;
                self.written_leases |= bit;
            } else {
                let range = &mut self.written_ranges[index];
                *range = [range[0].min(start), range[1].max(end)];
            }
        }
    }

    pub fn take_mapped_write_notice(&mut self) -> bool {
        core::mem::take(&mut self.mapped_write_notice)
    }

    pub fn active_write_leases(&self) -> u64 {
        self.borrowed_leases[0] & (self.written_leases | self.pending_write_times)
    }

    pub fn begin_write_sync(&mut self, leases: u64) -> (u64, u64) {
        let written = self.written_leases & leases;
        let mut remaining = written;
        while remaining != 0 {
            let index = remaining.trailing_zeros() as usize;
            let bit = 1 << index;
            let [start, end] = self.written_ranges[index];
            let pending = &mut self.pending_ranges[index];
            *pending = if self.pending_write_times & bit == 0 {
                [start, end]
            } else {
                [pending[0].min(start), pending[1].max(end)]
            };
            remaining &= remaining - 1;
        }
        self.written_leases &= !written;
        self.pending_write_times |= written;
        (written, self.pending_write_times & leases)
    }

    pub fn acknowledge_write_times(&mut self, leases: u64) {
        self.pending_write_times &= !leases;
    }

    pub fn pending_write_range(&self, lease: u32) -> Result<[u32; 2], u32> {
        if !(1..=FILE_MAPPING_SLOTS as u32).contains(&lease) {
            return Err(EINVAL);
        }
        let index = (lease - 1) as usize;
        if self.pending_write_times & (1 << index) == 0 {
            return Err(EINVAL);
        }
        Ok(self.pending_ranges[index])
    }

    pub fn begin_released_write_sync(&mut self, leases: u64) -> Result<u64, u32> {
        let mut remaining = leases;
        while remaining != 0 {
            let index = remaining.trailing_zeros() as usize;
            if self.leases[index] != 0 {
                return Err(EINVAL);
            }
            remaining &= remaining - 1;
        }
        Ok(self.begin_write_sync(leases).1)
    }

    pub fn mark_read_only_lease(&mut self, lease: u32) {
        debug_assert!(self.unused_lease(lease) || self.read_only_lease(lease));
        self.read_only_leases |= 1 << (lease - 1);
    }

    pub fn read_only_lease(&self, lease: u32) -> bool {
        (1..=FILE_MAPPING_SLOTS as u32).contains(&lease)
            && self.read_only_leases & (1 << (lease - 1)) != 0
    }

    pub fn borrowed_lease(&self, lease: u32) -> bool {
        let index = (lease - 1) as usize;
        self.borrowed_leases[index / 64] & (1 << (index % 64)) != 0
    }

    pub fn mark_borrowed_lease(&mut self, lease: u32) {
        debug_assert!(self.unused_lease(lease) || self.borrowed_lease(lease));
        let index = (lease - 1) as usize;
        self.borrowed_leases[index / 64] |= 1 << (index % 64);
    }

    pub fn retain_lease(&mut self, lease: u32) {
        if lease != 0 {
            self.leases[(lease - 1) as usize] += 1;
        }
    }

    pub fn release_lease(&mut self, lease: u32) {
        if lease == 0 {
            return;
        }
        let index = (lease - 1) as usize;
        let references = &mut self.leases[index];
        *references -= 1;
        if *references == 0 {
            let bank = index / 64;
            let bit = 1 << (index % 64);
            if bank == 0 {
                self.read_only_leases &= !bit;
            }
            self.borrowed_leases[bank] &= !bit;
            // A previous msync may still owe an ACK. Keep later writes
            // separate until the POSIX service consumes the release.
            self.released_leases[bank] |= bit;
        }
    }

    pub fn frame_lease(&self, address: u32) -> u32 {
        if self.contains(address) { u32::from(self.mappings[(address / PAGE) as usize]) } else { 0 }
    }

    pub fn attach_lease(&mut self, address: u32, lease: u32) {
        debug_assert!(self.allocated(address) && self.frame_lease(address) == 0);
        self.mappings[(address / PAGE) as usize] = lease as u16;
        self.retain_lease(lease);
    }

    fn cache_bucket(lease: u32, key: u64) -> usize {
        let hash = (key as u32) ^ ((key >> 32) as u32).rotate_left(7);
        let hash = hash.wrapping_mul(0x9e37_79b9).wrapping_add(lease.wrapping_mul(0x85eb_ca6b));
        (hash >> (u32::BITS - CACHE_BUCKETS.ilog2())) as usize
    }

    pub fn cached(&self, lease: u32, offset: u64) -> Option<u32> {
        let key = offset / u64::from(PAGE) + 1;
        let mut frame = self.cache_buckets[Self::cache_bucket(lease, key)];
        while frame != 0 {
            let index = usize::from(frame);
            if u32::from(self.mappings[index]) == lease && self.cache_key[index] == key {
                return Some(u32::from(frame) * PAGE);
            }
            frame = self.cache_next[index];
        }
        None
    }

    pub fn cached_offset(&self, address: u32) -> Option<u64> {
        if !self.contains(address) { return None; }
        self.cache_key[(address / PAGE) as usize].checked_sub(1).map(|key| key * u64::from(PAGE))
    }

    pub fn cache(&mut self, address: u32, lease: u32, offset: u64) {
        let frame = address / PAGE;
        let key = offset / u64::from(PAGE) + 1;
        let bucket = Self::cache_bucket(lease, key);
        self.attach_lease(address, lease);
        self.set_shared(address, true);
        self.cache_key[frame as usize] = key;
        self.cache_next[frame as usize] = self.cache_buckets[bucket];
        self.cache_buckets[bucket] = frame as u16;
    }

    pub fn detach_lease(&mut self, address: u32) {
        let frame = (address / PAGE) as usize;
        let lease = u32::from(core::mem::take(&mut self.mappings[frame]));
        if lease != 0 {
            let key = core::mem::take(&mut self.cache_key[frame]);
            if key != 0 {
                let next = self.cache_next[frame];
                let mut link = &mut self.cache_buckets[Self::cache_bucket(lease, key)];
                while usize::from(*link) != frame {
                    debug_assert_ne!(*link, 0);
                    link = &mut self.cache_next[usize::from(*link)];
                }
                *link = next;
            }
            self.release_lease(lease);
        }
    }

    pub fn end_lease(&self, pte: u32) -> u32 {
        if pte & EOF_EXTENT != 0 { self.frame_lease(pte & FRAME) } else { pte / PAGE }
    }

    pub fn release_entry(&mut self, pte: u32, grant: PageGrant) {
        if file_end(pte) {
            if pte & EOF_EXTENT != 0 { self.release(pte & FRAME); }
            else { self.release_lease(pte / PAGE); }
        } else {
            self.release_lease(grant.lease());
            self.release(pte & FRAME);
        }
    }

    pub fn grant_table(&self, table: u32) -> Option<u32> {
        let frame = u32::from(self.grant_tables[(table / PAGE) as usize]) * PAGE;
        (frame != 0).then_some(frame)
    }

    pub fn allocate_grant_table(&mut self, table: u32) -> u32 {
        debug_assert!(self.grant_table(table).is_none());
        let frame = self.take().expect("validated page grant capacity");
        self.grant_tables[(table / PAGE) as usize] = (frame / PAGE) as u16;
        frame
    }

    pub fn release_grant_table(&mut self, table: u32) {
        let grant = core::mem::take(&mut self.grant_tables[(table / PAGE) as usize]);
        self.release(u32::from(grant) * PAGE);
    }

    pub fn future_locks(&self, root: u32) -> bool {
        let page = root / PAGE;
        self.future_locks[(page / 32) as usize] & (1 << (page % 32)) != 0
    }

    pub fn set_future_locks(&mut self, root: u32, enabled: bool) {
        let page = root / PAGE;
        let mask = 1 << (page % 32);
        let bits = &mut self.future_locks[(page / 32) as usize];
        *bits = (*bits & !mask) | if enabled { mask } else { 0 };
    }

    pub fn lock_table(&self, table: u32) -> Option<u32> {
        let frame = u32::from(self.lock_tables[(table / PAGE) as usize]) * PAGE;
        (frame != 0).then_some(frame)
    }

    pub fn allocate_lock_table(&mut self, table: u32) -> u32 {
        debug_assert!(self.lock_table(table).is_none());
        let frame = self.take().expect("validated page-lock capacity");
        self.lock_tables[(table / PAGE) as usize] = (frame / PAGE) as u16;
        frame
    }

    pub fn release_lock_table(&mut self, table: u32) {
        let frame = core::mem::take(&mut self.lock_tables[(table / PAGE) as usize]);
        self.release(u32::from(frame) * PAGE);
    }

    pub fn release_table(&mut self, table: u32) {
        self.release_lock_table(table);
        self.release_grant_table(table);
        self.release(table);
    }

    pub fn take(&mut self) -> Result<u32, u32> {
        if self.available() == 0 {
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
        self.occupy(page);
        self.next = page + 1;
        Ok(page * PAGE)
    }

    pub fn take_contiguous(&mut self, pages: u32) -> Result<u32, u32> {
        debug_assert!(pages > 0);
        if pages > self.available() {
            return Err(ENOMEM);
        }
        let mut start = self.next;
        for page in self.next..self.end {
            if self.allocated(page * PAGE) {
                start = page + 1;
            } else if page - start + 1 == pages {
                for member in start..=page {
                    self.occupy(member);
                }
                // Ordinary allocations can still use holes before this extent.
                return Ok(start * PAGE);
            }
        }
        Err(ENOMEM)
    }

    fn occupy(&mut self, page: u32) {
        self.used[(page / 32) as usize] |= 1 << (page % 32);
        self.available -= 1;
        self.frame_group[page as usize] = self.charge_group;
        self.charge(self.charge_group as usize, true);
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
            if self.dma_page(address) {
                return;
            }
            self.used[(page / 32) as usize] &= !(1 << (page % 32));
            self.next = self.next.min(page);
            self.available += 1;
            self.charge(self.frame_group[page as usize] as usize, false);
            self.frame_group[page as usize] = 0;
        }
    }
}

#[cfg(test)]
mod cgroup_tests {
    use super::*;
    use dcpu32_os_abi::cgroup::*;
    #[test]
    fn hierarchical_limit_counts_physical_page_once_until_last_unmap() {
        let mut pool = FramePool::new();
        pool.configure(PAGE, PAGE * 16);
        let family = 200;
        let a = 240;
        let b = 255;
        for (group, parent) in [(family, 0), (a, family), (b, family)] {
            pool.cgroup_memory(CREATE, group, parent, 0).unwrap();
        }
        pool.cgroup_memory(MEMORY_SET, family, 0, 2).unwrap();
        pool.set_charge_group(a as u8);
        let shared = pool.take().unwrap();
        pool.set_shared(shared, true);
        pool.retain_shared(shared);
        pool.set_charge_group(b as u8);
        let private = pool.take().unwrap();
        assert_eq!(pool.cgroup_memory(MEMORY_GET, family, 0, 0).unwrap()[1], 2);
        assert_eq!(pool.take(), Err(ENOMEM));
        pool.release(shared);
        assert_eq!(pool.take(), Err(ENOMEM));
        pool.cgroup_memory(REMOVE, a, family, 0).unwrap();
        pool.release(shared);
        assert_eq!(pool.cgroup_memory(MEMORY_GET, family, 0, 0).unwrap()[1], 1);
        assert_eq!(pool.available(), 1);
        pool.release(private);
        assert_eq!(pool.cgroup_memory(MEMORY_GET, family, 0, 0).unwrap()[1], 0);
    }
}
