//! User mappings and their page table updates.
use super::{
    file_end, publish_code, ForkMemory, FramePool, PageGrant, Ram, EFAULT, EINVAL, ENOMEM, ENTRIES,
    EOF_EXTENT, FILE_END, FRAME, PAGE, UserPage,
};
use crate::scheduler::VmRequest;
use core::{ops::Range, ptr};
use dcpu32_os_abi::vm::*;
use dcpu32_os_abi::RLIM_INFINITY;

const EACCES: u32 = 13;
const EBUSY: u32 = 16;
const ENOTSUP: u32 = 95;
const TABLE_SIZE: u32 = ENTRIES * PAGE;
const WRITE_PTE: u32 = PROT_WRITE << 1;

mod alias;
mod borrow;
mod locks;
mod shared;

impl ForkMemory {
    pub(super) fn borrowed_region(&self, ram: Ram, root: u32, address: u32, length: u32, leases: u64) -> Result<[u32; 3], u32> {
        if !(START..END).contains(&address) {
            return Err(EACCES);
        }
        let root = ram.frame(root)?;
        let tables = Tables { ram, root };
        let first = address & FRAME;
        let grant = tables.grant(first, &self.frames);
        let lease = grant.lease();
        let present = |page| tables.mapping(page) & 1 != 0;
        if grant.lease_bit() & leases == 0 || !self.frames.borrowed_lease(lease) || !present(first) {
            return Err(EACCES);
        }
        let offset = grant.file_offset();
        let end = address.saturating_add(length).min(END);
        let mut stop = first + PAGE;
        while stop < end {
            let next = tables.grant(stop, &self.frames);
            if !present(stop) || next.lease_bit() & leases == 0 || next.file_offset() != offset + (stop - first) {
                break;
            }
            stop += PAGE;
        }
        Ok([lease, offset + (address - first), stop.min(end) - address])
    }

    pub(super) fn shared_leases_in(&self, ram: Ram, root: u32, address: u32, length: u32, invalidate: bool) -> Result<u64, u32> {
        if address % PAGE != 0 {
            return Err(EINVAL);
        }
        if length == 0 {
            return Ok(0);
        }
        let target = range(address, rounded_length(length)?).map_err(|_| ENOMEM)?;
        let root = ram.frame(root)?;
        Tables { ram, root }.shared_leases(target, &self.frames, invalidate)
    }

    pub fn retry_mapped_write(&mut self, root: u32, address: u32) -> bool {
        let ram = Ram { base: 0, limit: self.limit };
        let recovered = self.retry_mapped_write_in(ram, root, address);
        if recovered {
            publish_code(root);
        }
        recovered
    }

    fn retry_mapped_write_in(&mut self, ram: Ram, root: u32, address: u32) -> bool {
        let Ok(root) = ram.frame(root) else { return false; };
        let tables = Tables { ram, root };
        let grant = tables.grant(address, &self.frames);
        let Some(entry) = tables.entry(address).filter(|_| grant.wants_write()) else { return false; };
        let pte = unsafe { entry.read() };
        if pte & !FRAME != 0x13 {
            return false;
        }
        self.frames.note_mapped_writes([grant]);
        unsafe { entry.write(pte | WRITE_PTE) };
        true
    }

    pub(super) fn writable_mapping_leases(&self, ram: Ram, leases: u64, roots: &[u32]) -> u64 {
        let mut found = 0;
        for (i, &root) in roots.iter().enumerate() {
            if root == 0 || roots[..i].contains(&root) { continue; }
            let tables = Tables { ram: Ram { base: ram.base, limit: ram.limit }, root };
            for directory in Tables::directories(&(START..END)) {
                let Some(tags) = tables.table(directory).and_then(|t| self.frames.grant_table(t)) else { continue; };
                for i in 0..ENTRIES {
                    let grant = ram.grant(Some(tags), i);
                    if !grant.read_only() { found |= grant.lease_bit() & leases; }
                    if found == leases { return found; }
                }
            }
        }
        found
    }

    pub(super) fn begin_write_sync_in(&mut self, base: usize, leases: u64, roots: &[u32]) -> u64 {
        let (written, pending) = self.frames.begin_write_sync(leases);
        if written != 0 {
            for &root in roots.iter().filter(|&&root| root != 0) {
                let tables = Tables { ram: Ram { base, limit: self.limit }, root };
                if tables.rearm_writes(written, &self.frames) {
                    publish_code(root);
                }
            }
        }
        pending
    }

    pub(super) fn borrowed_page_usage(&self, ram: Ram, lease: u32, first: u32, roots: &[u32]) -> Result<u64, u32> {
        if !(1..=FILE_MAPPING_SLOTS as u32).contains(&lease) || first >= super::ASID_LIMIT / PAGE {
            return Err(EINVAL);
        }
        if !self.frames.borrowed_lease(lease) {
            return Ok(0);
        }
        let mut occupied = 0;
        for (i, &root) in roots.iter().enumerate() {
            if root == 0 || roots[..i].contains(&root) { continue; }
            let tables = Tables { ram: Ram { base: ram.base, limit: ram.limit }, root };
            for directory in Tables::directories(&(START..END)) {
                let Some(table) = tables.table(directory) else { continue; };
                let Some(tags) = self.frames.grant_table(table) else { continue; };
                for index in 0..ENTRIES {
                    let grant = ram.grant(Some(tags), index);
                    if grant.lease() != lease || !grant.reserves_page() { continue; }
                    let page = (grant.file_offset() / PAGE).wrapping_sub(first);
                    if page < u64::BITS && !file_end(unsafe { ram.word(table + index * 4).read() }) {
                        occupied |= 1u64 << page;
                    }
                }
                if occupied == u64::MAX { return Ok(occupied); }
            }
        }
        Ok(occupied)
    }

    pub fn virtual_memory(&mut self, request: VmRequest) -> Result<u32, u32> {
        // Architectural traps run in supervisor mode with no preemption
        // while this address space is being examined or modified.
        let result = unsafe { self.virtual_memory_in(0, request)? };
        if matches!(request.operation, ADVISE | MEMORY_LOCK) {
            return Ok(result);
        }
        if let Some(backing) = request.backing.filter(|backing| {
            request.operation == MAP_SHARED_CALLER && backing.staging != 0
        }) {
            publish_code(backing.root);
        }
        publish_code(request.root);
        Ok(result)
    }

    // SAFETY: The RAM backing starts at base and includes every frame below limit.
    unsafe fn virtual_memory_in(&mut self, base: usize, request: VmRequest) -> Result<u32, u32> {
        let ram = Ram { base, limit: self.limit };
        let root = ram.frame(request.root)?;
        let tables = Tables { ram, root };
        match request.operation {
            DMA_MAP => tables.map_dma(request, &mut self.frames),
            ALLOC_CONTIGUOUS => tables.map_contiguous(request, &mut self.frames),
            MAP => tables.map(request, &mut self.frames),
            PUBLISH_PRIVATE => tables.publish_private(request, &mut self.frames),
            MAP_SHARED_CALLER => tables.map_shared(request, &mut self.frames),
            BORROW_SHARED_CALLER => tables.borrow_shared(request, &mut self.frames),
            ALIAS_ANONYMOUS_CALLER => tables.alias_anonymous(request, &mut self.frames),
            DETACH_ANONYMOUS_CALLER => tables.detach_anonymous(request, &mut self.frames),
            UNMAP => {
                let target = range(request.address, rounded_length(request.length)?)?;
                if tables.has_anonymous_alias(&target, &self.frames) {
                    return Err(EINVAL);
                }
                tables.unmap(target, &mut self.frames)
            }
            ADVISE => advise(&tables.ram, request),
            MEMORY_LOCK => tables.memory_lock(request, &mut self.frames),
            PROTECT => {
                let flags = protection(request.protection)?;
                tables.protect(range(request.address, rounded_length(request.length)?)?, flags, &self.frames)
            }
            _ => Err(EINVAL),
        }
    }

}

fn advise(ram: &Ram, request: VmRequest) -> Result<u32, u32> {
    if request.address % PAGE != 0 || !matches!(request.protection,
        POSIX_MADV_NORMAL | POSIX_MADV_RANDOM | POSIX_MADV_SEQUENTIAL | POSIX_MADV_WILLNEED | POSIX_MADV_DONTNEED
    ) {
        return Err(EINVAL);
    }
    if request.length == 0 {
        return Ok(0);
    }
    let last = request.address.checked_add(request.length - 1).ok_or(ENOMEM)?;
    for address in (request.address..=last).step_by(PAGE as usize) {
        if matches!(ram.user_page(request.root, address), UserPage::Unmapped) {
            return Err(ENOMEM);
        }
    }
    Ok(0)
}

fn rounded_length(length: u32) -> Result<u32, u32> {
    if length == 0 {
        return Err(EINVAL);
    }
    length.checked_add(PAGE - 1).map(|length| length & FRAME).ok_or(ENOMEM)
}

fn range(address: u32, length: u32) -> Result<Range<u32>, u32> {
    if address & !FRAME != 0 || address < START {
        return Err(EINVAL);
    }
    let end = address.checked_add(length).filter(|&end| end <= END).ok_or(EINVAL)?;
    Ok(address..end)
}

fn protection(prot: u32) -> Result<u32, u32> {
    if prot & !(PROT_READ | PROT_WRITE | PROT_EXEC) != 0 {
        return Err(EINVAL);
    }
    if prot & PROT_WRITE != 0 && prot & PROT_EXEC != 0 {
        return Err(EACCES);
    }
    let read = if prot & PROT_WRITE != 0 { PROT_READ } else { 0 };
    Ok(0x11 | ((prot | read) << 1))
}

struct Tables {
    ram: Ram,
    root: u32,
}

impl Tables {
    fn directory(&self, index: u32) -> *mut u32 {
        self.ram.word(self.root + index * 4)
    }

    fn table(&self, index: u32) -> Option<u32> {
        let entry = unsafe { self.directory(index).read() };
        (entry != 0).then_some(entry & FRAME)
    }

    fn entry(&self, address: u32) -> Option<*mut u32> {
        let table = self.table(address / TABLE_SIZE)?;
        Some(self.ram.word(table + (address / PAGE % ENTRIES) * 4))
    }

    fn mapping(&self, address: u32) -> u32 {
        self.entry(address).map_or(0, |entry| unsafe { entry.read() })
    }

    fn shared_leases(&self, target: Range<u32>, frames: &FramePool, invalidate: bool) -> Result<u64, u32> {
        let mut leases = 0;
        let mut locked = false;
        for index in Self::directories(&target) {
            let table = self.table(index).ok_or(ENOMEM)?;
            let tags = frames.grant_table(table);
            let base = index * TABLE_SIZE;
            let first = target.start.saturating_sub(base) / PAGE;
            let end = (target.end - base).min(TABLE_SIZE) / PAGE;
            for entry in first..end {
                let pte = unsafe { self.ram.word(table + entry * 4).read() };
                if pte == 0 {
                    return Err(ENOMEM);
                }
                if file_end(pte) {
                    continue;
                }
                if invalidate {
                    locked |= self.mapping_locked(table, entry, frames);
                }
                let lease = self.ram.grant(tags, entry).lease();
                if lease != 0 {
                    leases |= 1 << (lease - 1);
                }
            }
        }
        if locked { Err(EBUSY) } else { Ok(leases) }
    }

    fn rearm_writes(&self, leases: u64, frames: &FramePool) -> bool {
        let mut changed = false;
        for index in Self::directories(&(START..END)) {
            let Some(table) = self.table(index) else { continue; };
            let Some(tags) = frames.grant_table(table) else { continue; };
            for index in 0..ENTRIES {
                let grant = self.ram.grant(Some(tags), index);
                if grant.lease_bit() & leases == 0 || !grant.wants_write() {
                    continue;
                }
                let entry = self.ram.word(table + index * 4);
                let pte = unsafe { entry.read() };
                if pte & (1 | WRITE_PTE) == (1 | WRITE_PTE) {
                    unsafe { entry.write(pte & !WRITE_PTE) };
                    changed = true;
                }
            }
        }
        changed
    }

    fn grant(&self, address: u32, frames: &FramePool) -> PageGrant {
        let grants = self.table(address / TABLE_SIZE).and_then(|table| frames.grant_table(table));
        self.ram.grant(grants, address / PAGE % ENTRIES)
    }

    fn has_anonymous_alias(&self, target: &Range<u32>, frames: &FramePool) -> bool {
        Self::directories(target).any(|directory| {
            let Some(tags) = self.table(directory).and_then(|table| frames.grant_table(table)) else {
                return false;
            };
            let start = directory * TABLE_SIZE;
            let first = target.start.saturating_sub(start) / PAGE;
            let end = (target.end - start).min(TABLE_SIZE) / PAGE;
            (first..end).any(|index| self.ram.grant(Some(tags), index).is_anonymous_alias())
        })
    }

    fn replace_grant(&self, address: u32, grant: PageGrant, frames: &mut FramePool) -> PageGrant {
        let table = self.table(address / TABLE_SIZE).expect("preallocated table");
        let Some(grants) = frames.grant_table(table) else {
            debug_assert_eq!(grant, PageGrant::default());
            return PageGrant::default();
        };
        let previous = self.ram.replace_grant(grants, address / PAGE % ENTRIES, grant);
        if grant.lease() == 0 && self.ram.grant_table_empty(grants) {
            frames.release_grant_table(table);
        }
        previous
    }

    /// One reference per non-present page, plus the reference returned to the
    /// caller while replacing a fixed mapping. No user PTE maps this frame.
    fn end_extent(&self, base: u32, offset: u64, lease: u32, frames: &mut FramePool) -> u32 {
        let frame = frames.take().expect("preflight included EOF extent");
        unsafe {
            self.ram.word(frame).write(base);
            self.ram.word(frame + 4).write(offset as u32);
            self.ram.word(frame + 8).write((offset >> 32) as u32);
        }
        frames.set_shared(frame, true);
        frames.attach_lease(frame, lease);
        frame
    }

    fn replace_mapping(&self, address: u32, pte: u32, grant: PageGrant, frames: &mut FramePool) {
        let entry = self.entry(address).expect("preallocated table");
        self.reset_mapping_lock(address, frames);
        let previous_grant = self.replace_grant(address, grant, frames);
        frames.release_entry(unsafe { entry.replace(pte) }, previous_grant);
    }

    fn pages(range: Range<u32>) -> impl Iterator<Item = u32> {
        range.step_by(PAGE as usize)
    }

    fn directories(range: &Range<u32>) -> Range<u32> {
        (range.start / TABLE_SIZE)..range.end.div_ceil(TABLE_SIZE)
    }

    fn missing_tables(&self, range: &Range<u32>, frames: &FramePool) -> u32 {
        let future = frames.future_locks(self.root);
        Self::directories(range).map(|index| match self.table(index) {
            None => 1 + u32::from(future),
            Some(table) => u32::from(future && frames.lock_table(table).is_none()),
        }).sum()
    }

    fn allocate_tables(&self, range: &Range<u32>, frames: &mut FramePool) {
        for index in Self::directories(range) {
            if self.table(index).is_none() {
                let page = frames.take().expect("validated mapping capacity");
                unsafe {
                    ptr::write_bytes(self.ram.word(page), 0, ENTRIES as usize);
                    self.directory(index).write(page | 1);
                }
            }
            if frames.future_locks(self.root) {
                let table = self.table(index).expect("preallocated table");
                if frames.lock_table(table).is_none() {
                    self.allocate_lock_table(table, frames);
                }
            }
        }
    }

    fn release_empty_table(&self, index: u32, table: u32, frames: &mut FramePool) {
        if (0..ENTRIES).all(|entry| unsafe { self.ram.word(table + entry * 4).read() } == 0) {
            unsafe { self.directory(index).write(0) };
            frames.release_table(table);
        }
    }

    fn find(&self, hint: u32, length: u32) -> Result<Range<u32>, u32> {
        if let Ok(hint) = range(hint & FRAME, length) {
            if Self::pages(hint.clone()).all(|page| self.mapping(page) == 0) {
                return Ok(hint);
            }
        }
        let mut start = START;
        while let Ok(candidate) = range(start, length) {
            match Self::pages(candidate.clone()).find(|&page| self.mapping(page) != 0) {
                Some(occupied) => start = occupied + PAGE,
                None => return Ok(candidate),
            }
        }
        Err(ENOMEM)
    }

    fn map_dma(&self, request: VmRequest, frames: &mut FramePool) -> Result<u32, u32> {
        let start = request.address;
        let length = rounded_length(request.length)?;
        let end = start.checked_add(length).ok_or(EINVAL)?;
        if start % PAGE != 0 || !frames.dma_page(start) || !frames.dma_page(end - 1) {
            return Err(EINVAL);
        }
        if (start..end).step_by(PAGE as usize).any(|p| frames.shared_refs(p) != 0) {
            return Err(EBUSY);
        }
        let target = self.find(0, length)?;
        if self.missing_tables(&target, frames) > frames.available()
            || (request.address_limit != RLIM_INFINITY
                && self.ram.user_pages(self.root)? + length / PAGE > request.address_limit / PAGE) {
            return Err(ENOMEM);
        }
        self.allocate_tables(&target, frames);
        for page in Self::pages(target.clone()) {
            let frame = start + (page - target.start);
            frames.set_shared(frame, true);
            unsafe {
                ptr::write_bytes(self.ram.word(frame), 0, ENTRIES as usize);
                self.entry(page).unwrap().write(frame | 0x17);
            }
        }
        Ok(target.start)
    }

    fn map_contiguous(&self, request: VmRequest, frames: &mut FramePool) -> Result<u32, u32> {
        let length = request.length;
        if request.address != 0 || request.protection != 0 || request.flags != 0
            || request.destination != 0 || length == 0 || length % PAGE != 0
        {
            return Err(EINVAL);
        }
        let pages = length / PAGE;
        if pages > frames.available() || (request.address_limit != RLIM_INFINITY
            && self.ram.user_pages(self.root)? + pages > request.address_limit / PAGE)
        {
            return Err(ENOMEM);
        }
        let target = self.find(0, length)?;
        if pages + self.missing_tables(&target, frames) > frames.available() {
            return Err(ENOMEM);
        }
        let rights = protection(PROT_READ | PROT_WRITE)?;
        let first = frames.take_contiguous(pages)?;
        self.allocate_tables(&target, frames);
        for page in Self::pages(target.clone()) {
            let frame = first + (page - target.start);
            frames.set_shared(frame, true);
            unsafe {
                ptr::write_bytes(self.ram.word(frame), 0, ENTRIES as usize);
                self.entry(page).expect("preallocated table").write(frame | rights);
            }
        }
        Ok(target.start)
    }

    fn map(&self, request: VmRequest, frames: &mut FramePool) -> Result<u32, u32> {
        let flags = request.flags;
        if flags & !(MAP_SHARED | MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED) != 0
            || !matches!(flags & (MAP_SHARED | MAP_PRIVATE), MAP_SHARED | MAP_PRIVATE)
        {
            return Err(EINVAL);
        }
        if flags & MAP_ANONYMOUS == 0 {
            return Err(ENOTSUP);
        }
        let pte_flags = protection(request.protection)?;
        let length = rounded_length(request.length)?;
        let fixed = flags & MAP_FIXED != 0;
        let fixed_range = if fixed { Some(range(request.address, length)?) } else { None };
        if length > self.ram.limit || (!fixed && length / PAGE > frames.available()) {
            return Err(ENOMEM);
        }
        let target = match fixed_range {
            Some(target) => target,
            None => self.find(request.address, length)?,
        };
        let mut added = 0;
        let mut replacements = 0;
        for page in Self::pages(target.clone()) {
            let pte = self.mapping(page);
            if pte == 0 {
                added += 1;
            } else if self.grant(page, frames).is_anonymous_alias() {
                return Err(EINVAL);
            } else if fixed && file_end(pte) {
                replacements += 1;
            } else if !fixed || !frames.allocated(pte & FRAME) {
                return Err(EFAULT);
            } else if !frames.reusable_for_map(pte & FRAME) {
                replacements += 1;
            }
        }
        if added != 0 && request.address_limit != RLIM_INFINITY
            && self.ram.user_pages(self.root)? + added > request.address_limit / PAGE
        {
            return Err(ENOMEM);
        }
        let tables = self.missing_tables(&target, frames);
        if tables + added + replacements > frames.available() {
            return Err(ENOMEM);
        }

        // All ranges and frame allocations have been validated. In particular,
        // a failing fixed mapping cannot discard an existing page.
        self.allocate_tables(&target, frames);
        for page in Self::pages(target.clone()) {
            let entry = self.entry(page).expect("preallocated table");
            let old = unsafe { entry.read() };
            let previous_frame = old & FRAME;
            self.reset_mapping_lock(page, frames);
            let grant = self.replace_grant(page, PageGrant::default(), frames);
            let frame = if old == 0 || file_end(old) || !frames.reusable_for_map(previous_frame) {
                let frame = frames.take().expect("validated mapping capacity");
                frames.release_entry(old, grant);
                frame
            } else {
                frames.release_lease(grant.lease());
                frames.detach_lease(previous_frame);
                previous_frame
            };
            frames.set_shared(frame, flags & MAP_SHARED != 0);
            unsafe {
                ptr::write_bytes(self.ram.word(frame), 0, ENTRIES as usize);
                entry.write(frame | pte_flags);
            }
        }
        Ok(target.start)
    }

    fn publish_private(&self, request: VmRequest, frames: &mut FramePool) -> Result<u32, u32> {
        let length = rounded_length(request.length)?;
        let copied = request.flags;
        let lease = request.destination & !FRAME;
        if copied > length || (lease != 0 && !frames.unused_lease(lease)) {
            return Err(EINVAL);
        }
        let rights = protection(request.protection)?;
        let source = range(request.address, length)?;
        let fixed = request.destination & FRAME;
        let destination = if fixed == 0 {
            source.clone()
        } else {
            range(fixed, length)?
        };
        for page in Self::pages(source.clone()) {
            let pte = self.mapping(page);
            let frame = pte & FRAME;
            if pte & !FRAME != 0x17 || !frames.allocated(frame)
                || frames.shared_refs(frame) != 0 || frames.frame_lease(frame) != 0
            {
                return Err(EFAULT);
            }
        }
        for page in Self::pages(destination.clone()) {
            let pte = self.mapping(page);
            if self.grant(page, frames).is_anonymous_alias() {
                return Err(EINVAL);
            }
            if pte != 0 && !file_end(pte) && !frames.allocated(pte & FRAME) {
                return Err(EFAULT);
            }
        }
        if self.missing_tables(&destination, frames) > frames.available() {
            return Err(ENOMEM);
        }
        self.allocate_tables(&destination, frames);

        // Move in overlap order. Each source is cleared before reuse and no
        // fallible operations remain once a destination is replaced.
        let backwards = destination.start > source.start;
        for index in 0..length / PAGE {
            let offset = if backwards { length - (index + 1) * PAGE } else { index * PAGE };
            let old = self.entry(source.start + offset).expect("validated source");
            self.reset_mapping_lock(source.start + offset, frames);
            let frame = unsafe { old.replace(0) } & FRAME;
            let initialized = copied.saturating_sub(offset).min(PAGE);
            let entry = if initialized == 0 {
                frames.release(frame);
                frames.retain_lease(lease);
                (lease * PAGE) | FILE_END | (rights & 0x0e)
            } else {
                if initialized < PAGE {
                    unsafe {
                        ptr::write_bytes(
                            self.ram.word(frame).cast::<u8>().add(initialized as usize),
                            0,
                            (PAGE - initialized) as usize,
                        )
                    };
                }
                if lease != 0 {
                    frames.attach_lease(frame, lease);
                }
                frame | rights
            };
            self.replace_mapping(destination.start + offset, entry, PageGrant::default(), frames);
        }
        for index in Self::directories(&source) {
            let table = self.table(index).expect("validated source table");
            self.release_empty_table(index, table, frames);
        }
        Ok(destination.start)
    }

    fn unmap(&self, target: Range<u32>, frames: &mut FramePool) -> Result<u32, u32> {
        for index in Self::directories(&target) {
            if let Some(table) = self.table(index) {
                let start = index * TABLE_SIZE;
                let first = target.start.saturating_sub(start) / PAGE;
                let end = (target.end - start).min(TABLE_SIZE) / PAGE;
                let grants = frames.grant_table(table);
                for index in first..end {
                    let entry = self.ram.word(table + index * 4);
                    let grant = grants.map_or(PageGrant::default(), |grants| {
                        self.ram.replace_grant(grants, index, PageGrant::default())
                    });
                    self.reset_mapping_lock(start + index * PAGE, frames);
                    frames.release_entry(unsafe { entry.replace(0) }, grant);
                }
                if grants.is_some_and(|grants| self.ram.grant_table_empty(grants)) {
                    frames.release_grant_table(table);
                }
                self.release_empty_table(index, table, frames);
            }
        }
        Ok(0)
    }

    fn protect(&self, target: Range<u32>, protection: u32, frames: &FramePool) -> Result<u32, u32> {
        for page in Self::pages(target.clone()) {
            let pte = self.mapping(page);
            if pte == 0 {
                return Err(ENOMEM);
            }
            let grant = self.grant(page, frames);
            if grant.is_anonymous_alias() && protection & (PROT_EXEC << 1) != 0 {
                return Err(EACCES);
            }
            if protection & (PROT_WRITE << 1) != 0 {
                let lease = if file_end(pte) {
                    frames.end_lease(pte)
                } else {
                    frames.frame_lease(pte & FRAME)
                };
                if frames.read_only_lease(lease) || grant.read_only() {
                    return Err(EACCES);
                }
            }
        }
        for page in Self::pages(target) {
            let entry = self.entry(page).expect("validated table");
            let pte = unsafe { entry.read() };
            let tags = self.table(page / TABLE_SIZE).and_then(|table| frames.grant_table(table));
            let index = page / PAGE % ENTRIES;
            let grant = self.ram.grant(tags, index).with_write(protection & WRITE_PTE != 0);
            if let Some(tags) = tags {
                self.ram.replace_grant(tags, index, grant);
            }
            let changed = if file_end(pte) {
                (pte & (FRAME | EOF_EXTENT)) | FILE_END | (protection & 0x0e)
            } else if grant.wants_write() {
                (pte & FRAME) | (protection & !WRITE_PTE)
            } else {
                (pte & FRAME) | protection
            };
            unsafe { entry.write(changed) };
        }
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{memory::UserPage, scheduler::MappingBacking};
    use std::vec;

    #[test]
    fn contiguous_mapping_checks_capacity_and_fragmentation_before_allocating() {
        let mut memory = ForkMemory::new();
        let limit = 12 * PAGE;
        let mut words = vec![0u32; limit as usize / 4];
        let base = words.as_mut_ptr() as usize;
        let root = PAGE;
        let tables = Tables { ram: Ram { base, limit }, root };
        let request = VmRequest {
            root, operation: ALLOC_CONTIGUOUS, address: 0, length: 3 * PAGE,
            protection: 0, flags: 0, destination: 0, address_limit: RLIM_INFINITY, backing: None,
        };
        memory.configure(2 * PAGE, limit);
        for page in 2..12 {
            assert_eq!(memory.frames.take(), Ok(page * PAGE));
        }
        for page in [2, 4, 6, 8, 10] {
            memory.frames.release(page * PAGE);
        }
        assert_eq!(unsafe { memory.virtual_memory_in(base, request) }, Err(ENOMEM));
        assert_eq!(memory.frames.available(), 5);
        assert_eq!(tables.mapping(START), 0);

        memory.frames.release(7 * PAGE);
        words[(7 * PAGE / 4) as usize] = u32::MAX;
        assert_eq!(unsafe { memory.virtual_memory_in(base, VmRequest {
            address_limit: 2 * PAGE, ..request
        }) }, Err(ENOMEM));
        assert_eq!(unsafe { memory.virtual_memory_in(base, VmRequest {
            length: PAGE + 1, ..request
        }) }, Err(EINVAL));
        assert_eq!(memory.frames.available(), 6);
        assert_eq!(tables.mapping(START), 0);
        assert_eq!(unsafe { memory.virtual_memory_in(base, request) }, Ok(START));
        for index in 0..3 {
            let frame = (6 + index) * PAGE;
            assert_eq!(tables.mapping(START + index * PAGE), frame | 0x17);
            assert_eq!(memory.frames.shared_refs(frame), 1);
        }
        assert_eq!(words[(7 * PAGE / 4) as usize], 0);
        let hole = memory.frames.take().unwrap();
        assert_eq!(hole, 4 * PAGE);
        memory.frames.release(hole);
        assert_eq!(unsafe { memory.virtual_memory_in(base, VmRequest {
            operation: UNMAP, address: START, ..request
        }) }, Ok(0));
        assert_eq!(memory.frames.available(), 6);
        assert_eq!(tables.mapping(START), 0);
    }

    #[test]
    fn gpu_dma_reservation_rejects_live_or_boot_frames_atomically() {
        let mut memory = ForkMemory::new();
        memory.configure(GPU_DMA_START + PAGE, GPU_DMA_END);
        let before = memory.frames.available();
        assert_eq!(memory.reserve_dma(0), Err(ENOMEM));
        assert_eq!(memory.frames.available(), before);
        memory.configure(GPU_DMA_START, GPU_DMA_END);
        assert_eq!(memory.frames.take(), Ok(GPU_DMA_START));
        let before = memory.frames.available();
        assert_eq!(memory.reserve_dma(0), Err(ENOMEM));
        assert_eq!(memory.frames.available(), before);
        memory.frames.release(GPU_DMA_START);
        memory.reserve_dma(0).unwrap();
        memory.reserve_dma(0).unwrap();
        assert_eq!(memory.frames.available(), 0);
    }

    #[test]
    fn gpu_dma_frames_stay_reserved_across_aliases_remaps_and_release() {
        let mut memory = ForkMemory::new();
        let limit = GPU_DMA_END;
        let mut words = vec![0u32; limit as usize / 4];
        let base = words.as_mut_ptr() as usize;
        let tables = |root| Tables { ram: Ram { base, limit }, root };
        let owner = PAGE;
        let client = 2 * PAGE;
        let storage = VmRequest {
            root: owner, operation: DMA_MAP, address: GPU_DMA_START, length: 2 * PAGE,
            protection: 0, flags: 0, destination: 0, address_limit: RLIM_INFINITY, backing: None,
        };
        memory.configure(8 * PAGE, limit);
        assert_eq!(unsafe { memory.virtual_memory_in(base, storage) }, Err(EINVAL));
        memory.reserve_dma(0).unwrap();
        let ordinary = (GPU_DMA_START - 8 * PAGE) / PAGE;
        assert_eq!(memory.frames.available(), ordinary);
        assert_eq!(unsafe { memory.virtual_memory_in(base, VmRequest {
            address: GPU_DMA_END - PAGE, ..storage
        }) }, Err(EINVAL));
        let mapped = unsafe { memory.virtual_memory_in(base, storage) }.unwrap();
        assert_eq!(tables(owner).mapping(mapped), GPU_DMA_START | 0x17);
        assert_eq!(unsafe { memory.virtual_memory_in(base, storage) }, Err(EBUSY));
        let framebuffer = GPU_DMA_START + PAGE;
        let borrow = VmRequest {
            root: client, operation: BORROW_SHARED_CALLER, address: START, length: PAGE,
            protection: PROT_READ | PROT_WRITE, flags: MAP_FIXED,
            backing: Some(MappingBacking {
                root: owner, staging: mapped, bytes: PAGE, offset: 0, lease: 1, max_write: true,
            }), ..storage
        };
        assert_eq!(unsafe { memory.virtual_memory_in(base, borrow) }, Err(EFAULT));
        let borrow_pixel = VmRequest {
            backing: Some(MappingBacking { staging: mapped + PAGE, ..borrow.backing.unwrap() }), ..borrow
        };
        for (destination, offset) in [(BORROW_KEEP_AVAILABLE, 0), (BORROW_SELECTED_PAGES, 1)] {
            let typed = VmRequest {
                destination, backing: Some(MappingBacking { offset, ..borrow_pixel.backing.unwrap() }),
                ..borrow_pixel
            };
            assert_eq!(unsafe { memory.virtual_memory_in(base, typed) }, Err(EFAULT));
        }
        assert_eq!(unsafe { memory.virtual_memory_in(base, borrow_pixel) }, Ok(START));
        assert_eq!(tables(client).mapping(START) & FRAME, framebuffer);
        assert_eq!(memory.frames.shared_refs(framebuffer), 2);

        // MAP_FIXED on the only mapping of a DMA page must allocate an ordinary frame.
        let replacement = VmRequest {
            operation: MAP, address: mapped, length: PAGE, protection: PROT_READ | PROT_WRITE,
            flags: MAP_ANONYMOUS | MAP_PRIVATE | MAP_FIXED, ..storage
        };
        assert_eq!(unsafe { memory.virtual_memory_in(base, replacement) }, Ok(mapped));
        assert!(tables(owner).mapping(mapped) & FRAME < GPU_DMA_START);
        assert_eq!(memory.frames.shared_refs(GPU_DMA_START), 0);
        unsafe { memory.release_process_in(base, owner) };
        assert_eq!(memory.frames.shared_refs(framebuffer), 1);
        let next_owner = VmRequest { root: 3 * PAGE, ..storage };
        assert_eq!(unsafe { memory.virtual_memory_in(base, next_owner) }, Err(EBUSY));
        unsafe { memory.release_process_in(base, client) };
        assert_eq!(memory.frames.shared_refs(framebuffer), 0);
        assert_eq!(memory.frames.available(), ordinary);

        // Subsequent owners see a clean buffer while the pool still excludes DMA.
        words[(framebuffer / 4) as usize] = 123;
        assert_eq!(unsafe { memory.virtual_memory_in(base, next_owner) }, Ok(mapped));
        assert_eq!(words[(framebuffer / 4) as usize], 0);
        unsafe { memory.release_process_in(base, next_owner.root) };
        for _ in 0..ordinary {
            assert!(memory.frames.take().unwrap() < GPU_DMA_START);
        }
        assert_eq!(memory.frames.take(), Err(ENOMEM));
    }

    #[test]
    fn archive_pages_share_frames_and_reject_write_upgrades() {
        let mut memory = ForkMemory::new();
        let limit = 48 * PAGE;
        let mut words = vec![0u32; limit as usize / 4];
        let base = words.as_mut_ptr() as usize;
        memory.configure(8 * PAGE, limit);
        let root = PAGE;
        let ram = Ram { base, limit };
        let tables = Tables { ram: Ram { base, limit }, root };
        let mapping = VmRequest {
            root, operation: MAP, address: START, length: 3 * PAGE,
            protection: PROT_READ | PROT_WRITE, flags: MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED,
            destination: 0, address_limit: RLIM_INFINITY, backing: None,
        };
        assert_eq!(unsafe { memory.virtual_memory_in(base, mapping) }, Ok(START));
        let stage = START + PAGE;
        let eof = stage + PAGE;
        let server = 2 * PAGE;
        let server_tables = Tables { ram: Ram { base, limit }, root: server };
        let fill = VmRequest { root: server, length: PAGE, ..mapping };
        assert_eq!(unsafe { memory.virtual_memory_in(base, fill) }, Ok(START));
        let data = server_tables.mapping(START) & FRAME;
        unsafe { ram.word(data).write(17) };
        let publish = VmRequest {
            operation: MAP_SHARED_CALLER, address: stage, length: 2 * PAGE, protection: PROT_READ,
            flags: MAP_FIXED, backing: Some(MappingBacking {
                root: server, staging: START, lease: 1, bytes: PAGE, offset: 0, max_write: false,
            }),
            ..mapping
        };
        let denied = VmRequest { protection: mapping.protection, ..publish };
        assert_eq!(unsafe { memory.virtual_memory_in(base, denied) }, Err(EACCES));
        assert_eq!(unsafe { memory.virtual_memory_in(base, publish) }, Ok(stage));
        assert_eq!(server_tables.mapping(START), 0);
        let protect = VmRequest { operation: PROTECT, protection: PROT_NONE, length: PAGE, ..mapping };
        assert_eq!(unsafe { memory.virtual_memory_in(base, protect) }, Ok(0));
        let original = tables.mapping(START);
        let upgrade = VmRequest { operation: PROTECT, ..mapping };
        assert_eq!(unsafe { memory.virtual_memory_in(base, upgrade) }, Err(EACCES));
        assert_eq!(tables.mapping(START), original);
        let upgrade_eof = VmRequest { address: eof, length: PAGE, ..upgrade };
        assert_eq!(unsafe { memory.virtual_memory_in(base, upgrade_eof) }, Err(EACCES));

        let child = unsafe { memory.clone_in(base, root) }.unwrap();
        let child_tables = Tables { ram: Ram { base, limit }, root: child };
        assert_eq!(child_tables.mapping(stage), tables.mapping(stage));
        assert_eq!(memory.frames.shared_refs(data), 2);
        let replacement = VmRequest { root: child, address: stage, length: PAGE, ..mapping };
        assert_eq!(unsafe { memory.virtual_memory_in(base, replacement) }, Ok(stage));
        assert_ne!(child_tables.mapping(stage) & FRAME, data);
        assert_eq!(unsafe { ram.word(data).read() }, 17);
        assert_eq!(memory.frames.shared_refs(data), 1);
        let solo = VmRequest { address: stage, length: PAGE, ..upgrade };
        assert_eq!(unsafe { memory.virtual_memory_in(base, solo) }, Err(EACCES));
        unsafe { memory.release_process_in(base, child) };
        assert_eq!(memory.take_released_mappings(), 0);
        unsafe { memory.release_process_in(base, root) };
        assert_eq!(memory.take_released_mappings(), 1);
        assert!(!memory.frames.read_only_lease(1));
    }

    #[test]
    fn independent_shared_maps_reuse_frames_by_object_and_offset() {
        let mut memory = ForkMemory::new();
        let limit = 32 * PAGE;
        let mut words = vec![0u32; limit as usize / 4];
        let base = words.as_mut_ptr() as usize;
        memory.configure(8 * PAGE, limit);
        let [first, second, server] = [PAGE, 2 * PAGE, 3 * PAGE];
        let tables = |root| Tables { ram: Ram { base, limit }, root };
        let staging = VmRequest {
            root: server, operation: MAP, address: START, length: 2 * PAGE,
            protection: PROT_READ | PROT_WRITE, flags: MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED,
            destination: 0, address_limit: RLIM_INFINITY, backing: None,
        };
        assert_eq!(unsafe { memory.virtual_memory_in(base, staging) }, Ok(START));
        let frame0 = tables(server).mapping(START) & FRAME;
        let frame1 = tables(server).mapping(START + PAGE) & FRAME;
        let offset = 1u64 << 36;
        let publish = VmRequest {
            root: first, operation: MAP_SHARED_CALLER, address: START, length: PAGE,
            protection: PROT_READ, flags: MAP_FIXED, backing: Some(MappingBacking {
                root: server, staging: START + PAGE, lease: 1, bytes: PAGE,
                offset: offset + u64::from(PAGE), max_write: false,
            }),
            ..staging
        };
        assert_eq!(unsafe { memory.virtual_memory_in(base, publish) }, Ok(START));
        let second_page = VmRequest {
            address: START + PAGE, backing: Some(MappingBacking {
                staging: START, offset, ..publish.backing.unwrap()
            }),
            ..publish
        };
        assert_eq!(unsafe { memory.virtual_memory_in(base, second_page) }, Ok(START + PAGE));
        assert_eq!((tables(first).mapping(START) & FRAME, tables(first).mapping(START + PAGE) & FRAME),
            (frame1, frame0));

        let remap = VmRequest {
            length: 2 * PAGE, backing: Some(MappingBacking {
                staging: 0, bytes: 2 * PAGE, ..second_page.backing.unwrap()
            }),
            ..publish
        };
        assert_eq!(unsafe { memory.virtual_memory_in(base, remap) }, Ok(START));
        assert_eq!((tables(first).mapping(START) & FRAME, tables(first).mapping(START + PAGE) & FRAME),
            (frame0, frame1));
        let page = START / PAGE;
        assert_eq!(tables(first).ram.next_user_map(first, page, &memory.frames),
            Ok([page, page + 2, PROT_READ | 8, 0, 1, (offset >> 32) as u32]));
        let second_map = VmRequest {
            root: second, length: PAGE, backing: Some(MappingBacking {
                bytes: PAGE, ..remap.backing.unwrap()
            }),
            ..remap
        };
        let absent = VmRequest {
            backing: Some(MappingBacking { lease: 2, ..second_map.backing.unwrap() }),
            ..second_map
        };
        assert_eq!(unsafe {
            memory.virtual_memory_in(base, VmRequest { address_limit: 0, ..absent })
        }, Err(ENOMEM));
        assert_eq!(unsafe { memory.virtual_memory_in(base, absent) }, Err(11));
        assert_eq!(tables(second).mapping(START), 0);
        for index in 0..260 {
            let address = START + index * PAGE;
            assert_eq!(unsafe { memory.virtual_memory_in(base, VmRequest { address, ..second_map }) }, Ok(address));
            assert_eq!(tables(second).mapping(address) & FRAME, frame0);
        }
        assert_eq!(memory.frames.shared_refs(frame0), 261);
        unsafe { memory.release_process_in(base, second) };
        assert_eq!(memory.frames.shared_refs(frame0), 1);
        assert_eq!(memory.take_released_mappings(), 0);

        // A fixed anonymous replacement may recycle the final file frame in place.
        let replace = VmRequest { root: first, length: PAGE, ..staging };
        assert_eq!(unsafe { memory.virtual_memory_in(base, replace) }, Ok(START));
        assert_eq!(tables(first).mapping(START) & FRAME, frame0);
        assert_eq!(memory.frames.cached(1, offset), None);
        assert_eq!(memory.frames.cached(1, offset + u64::from(PAGE)), Some(frame1));
        unsafe { memory.release_process_in(base, first) };
        assert_eq!(memory.take_released_mappings(), 1);
        assert_eq!(memory.frames.cached(1, offset + u64::from(PAGE)), None);
    }

    #[test]
    fn publishes_private_pages_in_either_overlap_direction() {
        for (source, destination) in [(START, START + PAGE), (START + PAGE, START)] {
            let mut memory = ForkMemory::new();
            let limit = 48 * PAGE;
            let mut words = vec![0u32; limit as usize / 4];
            let base = words.as_mut_ptr() as usize;
            memory.configure(8 * PAGE, limit);
            let root = PAGE;
            let ram = Ram { base, limit };
            let tables = Tables { ram: Ram { base, limit }, root };
            let staging = VmRequest {
                root, operation: MAP, address: source, length: 3 * PAGE,
                protection: PROT_READ | PROT_WRITE, flags: MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED,
                destination: 0, address_limit: RLIM_INFINITY, backing: None,
            };
            assert_eq!(unsafe { memory.virtual_memory_in(base, staging) }, Ok(source));
            let displaced = if destination > source { destination + 2 * PAGE } else { destination };
            let previous = VmRequest { address: displaced, length: PAGE, ..staging };
            assert_eq!(unsafe { memory.virtual_memory_in(base, previous) }, Ok(displaced));
            let previous_frame = tables.mapping(displaced) & FRAME;
            for index in 0..3 {
                let frame = tables.mapping(source + index * PAGE) & FRAME;
                unsafe { ram.word(frame).write(0x4433_2200 | (index + 1)) };
            }

            let publish = VmRequest {
                operation: PUBLISH_PRIVATE, protection: PROT_READ, flags: PAGE + 1,
                destination: destination | 1, ..staging
            };
            let last = VmRequest { operation: PROTECT, address: source + 2 * PAGE, length: PAGE, ..staging };
            let denied = VmRequest { protection: PROT_READ, ..last };
            assert_eq!(unsafe { memory.virtual_memory_in(base, denied) }, Ok(0));
            let available = memory.frames.available();
            assert_eq!(unsafe { memory.virtual_memory_in(base, publish) }, Err(EFAULT));
            assert_eq!(tables.mapping(displaced) & FRAME, previous_frame);
            assert_eq!(memory.frames.available(), available);
            assert_eq!(unsafe { memory.virtual_memory_in(base, last) }, Ok(0));

            assert_eq!(unsafe { memory.virtual_memory_in(base, publish) }, Ok(destination));
            let first = tables.mapping(destination) & FRAME;
            let second = tables.mapping(destination + PAGE) & FRAME;
            assert_eq!(unsafe { ram.word(first).read() }, 0x4433_2201);
            assert_eq!(unsafe { ram.word(second).read() }, 2);
            assert!(!memory.frames.allocated(previous_frame));
            assert_eq!(ram.user_pages(root), Ok(3));
            let beyond = destination + 2 * PAGE;
            assert!(matches!(ram.user_page(root, beyond), UserPage::FileEnd(PROT_READ)));
            assert_eq!(ram.user_frame(root, beyond, None), Err(EFAULT));
            let child = unsafe { memory.clone_in(base, root) }.unwrap();
            assert!(matches!(ram.user_page(child, beyond), UserPage::FileEnd(PROT_READ)));
            let protect = VmRequest { root: child, address: beyond, protection: PROT_NONE, ..last };
            assert_eq!(unsafe { memory.virtual_memory_in(base, protect) }, Ok(0));
            assert!(matches!(ram.user_page(child, beyond), UserPage::FileEnd(PROT_NONE)));
            let replace = VmRequest { root: child, address: beyond, length: PAGE, ..staging };
            assert_eq!(unsafe { memory.virtual_memory_in(base, replace) }, Ok(beyond));
            assert!(matches!(ram.user_page(child, beyond), UserPage::Present));
            assert!(matches!(ram.user_page(root, beyond), UserPage::FileEnd(PROT_READ)));
            unsafe {
                memory.release_process_in(base, child);
            }
            assert_eq!(memory.take_released_mappings(), 0);
            unsafe { memory.release_process_in(base, root) };
            assert_eq!(memory.take_released_mappings(), 1);
            assert_eq!(memory.frames.available(), 40);
        }
    }

    #[test]
    fn shared_frames_survive_fixed_replacement_and_release_with_the_last_mapping() {
        let mut memory = ForkMemory::new();
        let limit = 14 * PAGE;
        let mut words = vec![0u32; limit as usize / 4];
        let base = words.as_mut_ptr() as usize;
        memory.configure(8 * PAGE, limit);
        let root = PAGE;
        let ram = Ram { base, limit };
        let parent = Tables { ram: Ram { base, limit }, root };
        let mut request = VmRequest {
            root, operation: MAP, address: START, length: 2 * PAGE,
            protection: PROT_READ | PROT_WRITE, flags: MAP_SHARED | MAP_ANONYMOUS,
            destination: 0, address_limit: RLIM_INFINITY, backing: None,
        };
        assert_eq!(unsafe { memory.virtual_memory_in(base, request) }, Ok(START));
        let first = parent.mapping(START) & FRAME;
        let second = parent.mapping(START + PAGE) & FRAME;
        unsafe { ram.word(first).write(17) };

        request.root = unsafe { memory.clone_in(base, root) }.unwrap();
        let child = Tables { ram: Ram { base, limit }, root: request.root };
        assert_eq!(memory.frames.available(), 1);
        assert_eq!(child.mapping(START), parent.mapping(START));
        assert_eq!(memory.frames.shared_refs(second), 2);

        request.flags = MAP_FIXED | MAP_PRIVATE | MAP_ANONYMOUS;
        assert_eq!(unsafe { memory.virtual_memory_in(base, request) }, Err(ENOMEM));
        assert_eq!(child.mapping(START), parent.mapping(START));
        assert_eq!(child.mapping(START + PAGE), parent.mapping(START + PAGE));
        assert_eq!(memory.frames.shared_refs(first), 2);

        request.length = PAGE;
        assert_eq!(unsafe { memory.virtual_memory_in(base, request) }, Ok(START));
        let replacement = child.mapping(START) & FRAME;
        assert_ne!(replacement, first);
        assert_eq!(unsafe { ram.word(first).read() }, 17);
        assert_eq!(unsafe { ram.word(replacement).read() }, 0);

        unsafe { memory.release_process_in(base, root) };
        assert!(!memory.frames.allocated(first));
        assert!(memory.frames.allocated(second));
        assert_eq!(memory.frames.shared_refs(second), 1);
        unsafe { memory.release_process_in(base, request.root) };
        assert_eq!(memory.frames.available(), 6);
    }

    #[test]
    fn address_limit_counts_boot_and_protected_pages_and_checks_only_growth() {
        let mut memory = ForkMemory::new();
        let limit = 48 * PAGE;
        let mut words = vec![0u32; limit as usize / 4];
        let base = words.as_mut_ptr() as usize;
        memory.configure(8 * PAGE, limit);
        let root = PAGE;
        words[ENTRIES as usize] = 2 * PAGE | 1;
        words[(2 * ENTRIES + 1) as usize] = 3 * PAGE | 0x17;
        words[(2 * ENTRIES + 2) as usize] = 4 * PAGE | 0x03;
        let mut request = VmRequest {
            root, operation: MAP, address: START, length: 1,
            protection: PROT_NONE, flags: MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED,
            destination: 0, address_limit: 2 * PAGE - 1, backing: None,
        };
        let tables = Tables { ram: Ram { base, limit }, root };
        let mut call = |request| unsafe { memory.virtual_memory_in(base, request) };
        assert_eq!(call(request), Err(ENOMEM));
        request.address_limit += 1;
        assert_eq!(call(request), Ok(START));
        request.length = 2 * PAGE;
        request.protection = PROT_READ;
        assert_eq!(call(request), Err(ENOMEM));
        assert_eq!(tables.mapping(START) & !FRAME, 0x11);
        assert_eq!(tables.mapping(START + PAGE), 0);

        request.length = 1;
        request.address_limit = 0;
        assert_eq!(call(request), Ok(START));
        assert_eq!(tables.mapping(START) & !FRAME, 0x13);
        request.operation = UNMAP;
        request.length = 2 * PAGE;
        assert_eq!(call(request), Ok(0));
        request.operation = MAP;
        request.address_limit = 2 * PAGE;
        assert_eq!(call(request), Err(ENOMEM));
        request.length = PAGE;
        assert_eq!(call(request), Ok(START));
    }

    #[test]
    fn fixed_replacement_and_protect_fail_before_editing_existing_pages() {
        let mut memory = ForkMemory::new();
        let limit = 12 * PAGE;
        let mut ram = vec![0u32; limit as usize / 4];
        let base = ram.as_mut_ptr() as usize;
        memory.configure(8 * PAGE, limit);
        let root = PAGE;
        let tables = Tables { ram: Ram { base, limit }, root };
        let mut request = VmRequest {
            root, operation: MAP, address: START, length: 2 * PAGE,
            protection: PROT_READ | PROT_WRITE, flags: MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED,
            destination: 0, address_limit: RLIM_INFINITY, backing: None,
        };
        let mut call = |request| unsafe { memory.virtual_memory_in(base, request) };
        assert_eq!(call(request), Ok(START));
        let original = tables.mapping(START);
        let frame = tables.ram.word(original & FRAME);
        unsafe { frame.write(0x5566_7788) };
        request.length = 4 * PAGE;
        assert_eq!(call(request), Err(ENOMEM));
        assert_eq!(tables.mapping(START), original);
        assert_eq!(unsafe { frame.read() }, 0x5566_7788);
        assert_eq!(tables.mapping(START + 2 * PAGE), 0);

        request.operation = PROTECT;
        request.protection = PROT_NONE;
        assert_eq!(call(request), Err(ENOMEM));
        assert_eq!(tables.mapping(START), original);

        request.operation = MAP;
        request.length = 1;
        assert_eq!(call(request), Ok(START));
        assert_eq!(unsafe { frame.read() }, 0);
        assert_eq!(tables.mapping(START) & !FRAME, 0x11);
        request.operation = UNMAP;
        request.length = 3 * PAGE;
        assert_eq!(call(request), Ok(0));
        assert_eq!(tables.table(START / TABLE_SIZE), None);

        // Two pages straddling a directory boundary use all four frames.
        request.operation = MAP;
        request.address = START + TABLE_SIZE - PAGE;
        request.length = 2 * PAGE;
        assert_eq!(call(request), Ok(request.address));
        assert_ne!(tables.mapping(request.address), 0);
        assert_ne!(tables.mapping(request.address + PAGE), 0);
    }
}
