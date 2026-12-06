//! Share service-owned RAM without transferring its ownership to the caller.

use super::{
    file_end, protection, range, rounded_length, FramePool, PageGrant, Ram, Tables, VmRequest,
    EACCES, EFAULT, EINVAL, ENOMEM, ENTRIES, EOF_EXTENT, FILE_END, FRAME, PAGE, WRITE_PTE,
};
use crate::memory::ASID_LIMIT;
use core::ptr;
use dcpu32_os_abi::{
    vm::{BORROW_KEEP_AVAILABLE, BORROW_SELECTED_PAGES, FILE_MAPPING_SLOTS, MAP_FIXED, PROT_READ, PROT_WRITE},
    RLIM_INFINITY,
};

fn source_pages(count: u32, file_page: u32, selected: Option<u64>) -> impl Iterator<Item = (u32, u32)> {
    let mut remaining = selected.unwrap_or(0);
    (0..count).map(move |index| {
        if selected.is_some() {
            let page = remaining.trailing_zeros();
            remaining &= remaining - 1;
            (page, page)
        } else {
            (index, file_page + index)
        }
    })
}

impl Tables {
    pub(super) fn borrow_shared(&self, request: VmRequest, frames: &mut FramePool) -> Result<u32, u32> {
        let backing = request.backing.ok_or(EINVAL)?;
        let length = rounded_length(request.length)?;
        let lease = backing.lease;
        let selected = (request.destination == BORROW_SELECTED_PAGES).then_some(backing.offset);
        if request.flags & !MAP_FIXED != 0 || backing.bytes > length
            || !(1..=FILE_MAPPING_SLOTS as u32).contains(&lease)
            || (!frames.unused_lease(lease) && !frames.borrowed_lease(lease))
            || !matches!(request.destination, 0 | BORROW_KEEP_AVAILABLE | BORROW_SELECTED_PAGES)
        {
            return Err(EINVAL);
        }
        if request.protection & PROT_WRITE != 0 && !backing.max_write {
            return Err(EACCES);
        }
        if backing.root == self.root {
            return Err(EFAULT);
        }
        let rights = protection(request.protection)?;
        let target = if request.flags & MAP_FIXED != 0 {
            range(request.address, length)?
        } else {
            self.find(request.address, length)?
        };
        let source = Tables {
            ram: Ram { base: self.ram.base, limit: self.ram.limit },
            root: self.ram.frame(backing.root)?,
        };
        let source_flags = protection(PROT_READ | if backing.max_write { PROT_WRITE } else { 0 })?;
        let file_page = if let Some(bitmap) = selected {
            if backing.bytes != length || bitmap.count_ones() != length / PAGE {
                return Err(EINVAL);
            }
            range(backing.staging, (u64::BITS - bitmap.leading_zeros()) * PAGE)?;
            0
        } else {
            if backing.offset % u64::from(PAGE) != 0 { return Err(EINVAL); }
            (backing.offset / u64::from(PAGE)) as u32
        };
        let count = backing.bytes.div_ceil(PAGE);
        let pages = || source_pages(count, file_page, selected);
        if backing.bytes != 0 {
            let rounded = count * PAGE;
            if selected.is_none() && u64::from(ASID_LIMIT).checked_sub(backing.offset)
                .is_none_or(|remaining| u64::from(rounded) > remaining)
            {
                return Err(EINVAL);
            }
            let window = range(backing.staging, rounded)?;
            let last = window.end - PAGE;
            let partial = backing.bytes % PAGE != 0;
            for (index, _) in pages() {
                let page = backing.staging + index * PAGE;
                let pte = source.mapping(page);
                let frame = pte & FRAME;
                let required = source_flags | if partial && page == last { PROT_WRITE << 1 } else { 0 };
                let scanout = request.destination == 0
                    && (dcpu32_os_abi::vm::GPU_FRAME_START..dcpu32_os_abi::vm::GPU_DMA_END).contains(&frame);
                if (frames.dma_page(frame) && !scanout)
                    || pte & required != required || frames.shared_refs(frame) == 0
                    || frames.frame_lease(frame) != 0 || source.grant(page, frames).lease() != 0
                {
                    return Err(EFAULT);
                }
            }
        }
        let mut added = 0;
        for page in Self::pages(target.clone()) {
            let pte = self.mapping(page);
            if pte == 0 {
                added += 1;
            } else if self.grant(page, frames).is_anonymous_alias() {
                return Err(EINVAL);
            } else if !file_end(pte) && !frames.allocated(pte & FRAME) {
                return Err(EFAULT);
            }
        }
        let missing_grants = Self::directories(&target)
            .filter(|&index| self.table(index).and_then(|table| frames.grant_table(table)).is_none())
            .count() as u32;
        let has_end = (length - PAGE) >= backing.bytes;
        if self.missing_tables(&target, frames) + missing_grants + u32::from(has_end) > frames.available()
            || (added != 0 && request.address_limit != RLIM_INFINITY
                && self.ram.user_pages(self.root)? + added > request.address_limit / PAGE)
        {
            return Err(ENOMEM);
        }

        self.allocate_tables(&target, frames);
        for index in Self::directories(&target) {
            let table = self.table(index).expect("preallocated table");
            if frames.grant_table(table).is_none() {
                let grants = frames.allocate_grant_table(table);
                unsafe { ptr::write_bytes(self.ram.word(grants), 0, ENTRIES as usize) };
            }
        }
        frames.mark_borrowed_lease(lease);
        let end_frame = has_end.then(|| self.end_extent(target.start, backing.offset, lease, frames));
        // Keep the lease alive even when replacing its last old alias.
        // The separate owner root keeps every source frame alive.
        for _ in 0..count {
            frames.retain_lease(lease);
        }
        let mut source_pages = pages();
        for page in Self::pages(target.clone()) {
            let offset = page - target.start;
            let (entry, position) = if let Some((index, position)) = source_pages.next() {
                let frame = source.mapping(backing.staging + index * PAGE) & FRAME;
                let initialized = (backing.bytes - offset).min(PAGE);
                if initialized < PAGE {
                    // The last page is shared, so the clear and publication
                    // must run in the same non-preemptible kernel operation.
                    unsafe {
                        ptr::write_bytes(
                            self.ram.word(frame).cast::<u8>().add(initialized as usize),
                            0,
                            (PAGE - initialized) as usize,
                        )
                    };
                }
                frames.retain_shared(frame);
                (frame | (rights & !WRITE_PTE), position)
            } else {
                let frame = end_frame.expect("EOF extent");
                frames.retain_shared(frame);
                (frame | FILE_END | EOF_EXTENT | (rights & 0x0e), 0)
            };
            let grant = PageGrant::new(lease, backing.max_write, position).with_write(rights & WRITE_PTE != 0);
            let grant = if request.destination == BORROW_KEEP_AVAILABLE { grant.keep_available() } else { grant };
            self.replace_mapping(page, entry, grant, frames);
        }
        if let Some(frame) = end_frame { frames.release(frame); }
        Ok(target.start)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{memory::ForkMemory, scheduler::MappingBacking};
    use dcpu32_os_abi::vm::{
        BORROW_SHARED_CALLER, MAP, MAP_ANONYMOUS, MAP_PRIVATE, MAP_SHARED, PROTECT,
        PROT_NONE, START, UNMAP,
    };
    use std::vec;

    #[test]
    fn selected_borrow_validates_every_page_before_replacing_the_target() {
        let mut memory = ForkMemory::new();
        let limit = 48 * PAGE;
        let mut words = vec![0u32; limit as usize / 4];
        let base = words.as_mut_ptr() as usize;
        let [owner, client] = [PAGE, 2 * PAGE];
        let tables = |root| Tables { ram: Ram { base, limit }, root };
        memory.configure(8 * PAGE, limit);
        let storage = VmRequest {
            root: owner, operation: MAP, address: START, length: 4 * PAGE,
            protection: PROT_READ | PROT_WRITE, flags: MAP_SHARED | MAP_ANONYMOUS | MAP_FIXED,
            destination: 0, address_limit: RLIM_INFINITY, backing: None,
        };
        assert_eq!(unsafe { memory.virtual_memory_in(base, storage) }, Ok(START));
        let old = VmRequest { root: client, length: 2 * PAGE, ..storage };
        assert_eq!(unsafe { memory.virtual_memory_in(base, old) }, Ok(START));
        let before = [tables(client).mapping(START), tables(client).mapping(START + PAGE)];
        let request = VmRequest {
            operation: BORROW_SHARED_CALLER, flags: MAP_FIXED, destination: BORROW_SELECTED_PAGES,
            backing: Some(MappingBacking {
                root: owner, staging: START, lease: 1, bytes: 2 * PAGE, offset: 0b1_0010, max_write: true,
            }),
            ..old
        };
        assert_eq!(unsafe { memory.virtual_memory_in(base, request) }, Err(EFAULT));
        assert_eq!([tables(client).mapping(START), tables(client).mapping(START + PAGE)], before);
        let selected = VmRequest {
            backing: Some(MappingBacking { offset: 0b1010, ..request.backing.unwrap() }),
            ..request
        };
        assert_eq!(unsafe { memory.virtual_memory_in(base, selected) }, Ok(START));
        for (index, pool_page) in [1, 3].into_iter().enumerate() {
            let address = START + index as u32 * PAGE;
            assert_eq!(tables(client).mapping(address) & FRAME, tables(owner).mapping(START + pool_page * PAGE) & FRAME);
            assert_eq!(tables(client).grant(address, &memory.frames).file_offset(), pool_page * PAGE);
        }
        assert_eq!(memory.borrowed_page_usage(Ram { base, limit }, 1, 0, &[client]), Ok(0b1010));
        assert_eq!(memory.borrowed_region(Ram { base, limit }, client, START + 13, 2 * PAGE, 1),
            Ok([1, PAGE + 13, PAGE - 13]));
        assert_eq!(memory.borrowed_region(Ram { base, limit }, client, START + PAGE, 9, 1),
            Ok([1, 3 * PAGE, 9]));
        assert_eq!(memory.borrowed_region(Ram { base, limit }, client, START + 2 * PAGE, PAGE, 1), Err(EACCES));
        let next = VmRequest {
            address: START + PAGE, length: PAGE,
            backing: Some(MappingBacking { lease: 2, bytes: PAGE, offset: 0b0100, ..request.backing.unwrap() }),
            ..selected
        };
        assert_eq!(unsafe { memory.virtual_memory_in(base, next) }, Ok(START + PAGE));
        assert_eq!(memory.borrowed_region(Ram { base, limit }, client, START, 2 * PAGE, 3), Ok([1, PAGE, 2 * PAGE]));
        assert_eq!(memory.borrowed_region(Ram { base, limit }, client, START, 2 * PAGE, 1), Ok([1, PAGE, PAGE]));
    }

    #[test]
    fn borrowed_usage_follows_live_mapping_pages_across_fork_and_replacement() {
        let mut memory = ForkMemory::new();
        let limit = 48 * PAGE;
        let mut words = vec![0u32; limit as usize / 4];
        let base = words.as_mut_ptr() as usize;
        let ram = || Ram { base, limit };
        let [owner, client] = [PAGE, 2 * PAGE];
        memory.configure(8 * PAGE, limit);
        let storage = VmRequest {
            root: owner, operation: MAP, address: START, length: 2 * PAGE,
            protection: PROT_READ | PROT_WRITE, flags: MAP_SHARED | MAP_ANONYMOUS | MAP_FIXED,
            destination: 0, address_limit: RLIM_INFINITY, backing: None,
        };
        assert_eq!(unsafe { memory.virtual_memory_in(base, storage) }, Ok(START));
        let selected = VmRequest {
            root: client, operation: BORROW_SHARED_CALLER, address: START, length: 3 * PAGE,
            flags: MAP_FIXED, protection: PROT_READ | PROT_WRITE,
            backing: Some(MappingBacking {
                root: owner, staging: START, lease: 1, bytes: 2 * PAGE,
                offset: 63 * u64::from(PAGE), max_write: true,
            }),
            ..storage
        };
        let available = VmRequest {
            address: START + 3 * PAGE, length: PAGE, destination: BORROW_KEEP_AVAILABLE,
            backing: Some(MappingBacking { bytes: PAGE, ..selected.backing.unwrap() }),
            ..selected
        };
        assert_eq!(unsafe { memory.virtual_memory_in(base, available) }, Ok(available.address));
        let usage = |memory: &ForkMemory, roots: &[u32], first| {
            memory.borrowed_page_usage(ram(), 1, first, roots).unwrap()
        };
        assert_eq!(usage(&memory, &[client], 0), 0);
        let written = ram().write_user(client, available.address, b".", &memory.frames).unwrap();
        assert_eq!(written[0].file_offset(), 63 * PAGE);
        assert_eq!(unsafe { memory.virtual_memory_in(base, selected) }, Ok(START));
        assert_eq!(usage(&memory, &[owner, client, client], 0), 1 << 63);
        assert_eq!(usage(&memory, &[client], 63), 3);
        let child = unsafe { memory.clone_in(base, client) }.unwrap();
        let unmap = VmRequest { operation: UNMAP, length: PAGE, ..selected };
        assert_eq!(unsafe { memory.virtual_memory_in(base, unmap) }, Ok(0));
        assert_eq!(usage(&memory, &[client, child], 63), 3);
        let replacement = VmRequest { root: child, length: PAGE, ..storage };
        assert_eq!(unsafe { memory.virtual_memory_in(base, replacement) }, Ok(START));
        assert_eq!(usage(&memory, &[client, child], 63), 2);
        unsafe {
            memory.release_process_in(base, client);
            memory.release_process_in(base, child);
        }
        assert_eq!(usage(&memory, &[owner], 63), 0);
    }

    #[test]
    fn service_frames_keep_distinct_alias_rights_after_fork_and_replacement() {
        let mut memory = ForkMemory::new();
        let limit = 48 * PAGE;
        let mut words = vec![0u32; limit as usize / 4];
        let base = words.as_mut_ptr() as usize;
        memory.configure(8 * PAGE, limit);
        let [owner, client] = [PAGE, 2 * PAGE];
        let tables = |root| Tables { ram: Ram { base, limit }, root };
        let storage = VmRequest {
            root: owner, operation: MAP, address: START, length: 2 * PAGE,
            protection: PROT_READ | PROT_WRITE, flags: MAP_SHARED | MAP_ANONYMOUS | MAP_FIXED,
            destination: 0, address_limit: RLIM_INFINITY, backing: None,
        };
        assert_eq!(unsafe { memory.virtual_memory_in(base, storage) }, Ok(START));
        let physical = tables(owner).mapping(START) & FRAME;
        let read_only = VmRequest {
            root: client, operation: BORROW_SHARED_CALLER, address: START, length: 3 * PAGE,
            flags: MAP_FIXED, protection: PROT_READ,
            backing: Some(MappingBacking {
                root: owner, staging: START, lease: 1, bytes: 2 * PAGE, offset: 3 * u64::from(PAGE), max_write: false,
            }),
            ..storage
        };
        assert_eq!(unsafe { memory.virtual_memory_in(base, read_only) }, Ok(START));
        let writable = VmRequest {
            address: START + 3 * PAGE,
            backing: Some(MappingBacking { max_write: true, ..read_only.backing.unwrap() }),
            ..read_only
        };
        assert_eq!(unsafe { memory.virtual_memory_in(base, writable) }, Ok(writable.address));
        assert_eq!(tables(client).mapping(START), tables(client).mapping(writable.address));
        assert_eq!(tables(client).mapping(START) & FRAME, physical);
        let query = |memory: &ForkMemory, address, length| {
            memory.shared_leases_in(Ram { base, limit }, client, address, length, false)
        };
        assert_eq!(query(&memory, START, 6 * PAGE), Ok(1));
        assert_eq!(query(&memory, START + 2 * PAGE, PAGE), Ok(0));
        assert_eq!(query(&memory, START, 6 * PAGE + 1), Err(ENOMEM));
        assert_eq!(query(&memory, START + 1, PAGE), Err(EINVAL));
        assert_eq!(query(&memory, START, 0), Ok(0));

        let upgrade = VmRequest { operation: PROTECT, protection: PROT_READ | PROT_WRITE, ..read_only };
        assert_eq!(unsafe { memory.virtual_memory_in(base, upgrade) }, Err(EACCES));
        assert_eq!(unsafe {
            memory.virtual_memory_in(base, VmRequest { address: writable.address, ..upgrade })
        }, Ok(0));
        let written = tables(client).ram.write_user(client, writable.address, b"shared", &memory.frames).unwrap();
        assert_eq!(written[0].lease(), 1);
        assert_eq!(written[0].file_offset(), 3 * PAGE);
        memory.frames.note_mapped_writes(written);
        assert!(memory.take_mapped_write_notice());
        assert!(!memory.take_mapped_write_notice());
        assert_eq!(memory.frames.active_write_leases(), 1);
        let mut bytes = [0; 6];
        tables(owner).ram.copy_user(owner, START, &mut bytes).unwrap();
        assert_eq!(&bytes, b"shared");

        let child = unsafe { memory.clone_in(base, client) }.unwrap();
        assert_eq!(tables(child).mapping(START) & FRAME, physical);
        for address in [START, writable.address] {
            let none = VmRequest { root: child, address, protection: PROT_NONE, ..upgrade };
            assert_eq!(unsafe { memory.virtual_memory_in(base, none) }, Ok(0));
        }
        assert_eq!(unsafe {
            memory.virtual_memory_in(base, VmRequest { root: child, ..upgrade })
        }, Err(EACCES));
        assert_eq!(unsafe {
            memory.virtual_memory_in(base, VmRequest { root: child, address: writable.address, ..upgrade })
        }, Ok(0));
        let retry = |memory: &mut ForkMemory, root, address| {
            memory.retry_mapped_write_in(Ram { base, limit }, root, address)
        };
        assert!(!retry(&mut memory, client, START));
        assert!(retry(&mut memory, client, writable.address));
        assert!(retry(&mut memory, child, writable.address));
        assert!(!memory.take_mapped_write_notice());
        assert_eq!(tables(client).mapping(writable.address) & WRITE_PTE, WRITE_PTE);
        assert_eq!(memory.begin_write_sync_in(base, 0, &[client, child]), 0);
        assert_eq!(memory.begin_write_sync_in(base, 1, &[client, child]), 1);
        assert_eq!(memory.frames.pending_write_range(1), Ok([3 * PAGE, 4 * PAGE]));
        assert_eq!(tables(client).mapping(writable.address) & WRITE_PTE, 0);
        assert_eq!(tables(child).mapping(writable.address) & WRITE_PTE, 0);
        assert!(retry(&mut memory, child, writable.address + PAGE));
        assert!(memory.take_mapped_write_notice());
        assert_eq!(memory.frames.pending_write_range(1), Ok([3 * PAGE, 4 * PAGE]));
        memory.frames.acknowledge_write_times(1);
        assert_eq!(memory.begin_write_sync_in(base, 1, &[client, child]), 1);
        assert_eq!(memory.frames.pending_write_range(1), Ok([4 * PAGE, 5 * PAGE]));
        let written = tables(client).ram.write_user(client, writable.address + PAGE - 1, b"ab", &memory.frames).unwrap();
        memory.frames.note_mapped_writes(written);
        assert_eq!(memory.begin_write_sync_in(base, 1, &[client, child]), 1);
        assert_eq!(memory.frames.pending_write_range(1), Ok([3 * PAGE, 5 * PAGE]));
        memory.frames.acknowledge_write_times(1);
        assert_eq!(memory.frames.pending_write_range(1), Err(EINVAL));
        assert_eq!(memory.begin_write_sync_in(base, 1, &[client, child]), 0);
        assert_eq!(unsafe {
            memory.virtual_memory_in(base, VmRequest { root: child, address: START + 2 * PAGE, length: PAGE, ..upgrade })
        }, Err(EACCES));
        let replace = VmRequest {
            root: child, address: START + PAGE, length: PAGE,
            flags: MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED, ..storage
        };
        assert_eq!(unsafe { memory.virtual_memory_in(base, replace) }, Ok(START + PAGE));
        assert_eq!(unsafe {
            memory.virtual_memory_in(base, VmRequest { root: child, address: START + PAGE, length: PAGE, ..upgrade })
        }, Ok(0));
        assert_eq!(unsafe {
            memory.virtual_memory_in(base, VmRequest { root: child, ..upgrade })
        }, Err(EACCES));

        unsafe {
            memory.release_process_in(base, owner);
            memory.release_process_in(base, child);
        }
        let unrelated = VmRequest { root: client, address: START + 7 * PAGE, ..replace };
        assert_eq!(unsafe { memory.virtual_memory_in(base, unrelated) }, Ok(unrelated.address));
        assert_eq!(memory.take_released_mappings(), 0);
        assert_eq!(memory.frames.begin_released_write_sync(1), Err(EINVAL));
        assert!(retry(&mut memory, client, writable.address));
        assert_eq!(memory.begin_write_sync_in(base, 1, &[client]), 1);
        assert!(retry(&mut memory, client, writable.address + PAGE));
        let remove = VmRequest { operation: UNMAP, length: 5 * PAGE, ..read_only };
        assert_eq!(unsafe { memory.virtual_memory_in(base, remove) }, Ok(0));
        assert_eq!(memory.take_released_mappings(), 0);
        assert_eq!(unsafe {
            memory.virtual_memory_in(base, VmRequest { address: START + 5 * PAGE, length: PAGE, ..remove })
        }, Ok(0));
        assert_eq!(memory.take_released_mappings(), 1);
        assert!(memory.frames.unused_lease(1));
        assert_eq!(memory.frames.active_write_leases(), 0);
        // The earlier msync ACK can arrive after the last alias disappears.
        // The intervening write must still be published by the release handler.
        memory.frames.acknowledge_write_times(1);
        assert_eq!(memory.frames.begin_released_write_sync(1), Ok(1));
        assert_eq!(memory.frames.pending_write_range(1), Ok([4 * PAGE, 5 * PAGE]));
        assert_eq!(memory.frames.begin_released_write_sync(1), Ok(1));
        memory.frames.acknowledge_write_times(1);
        assert_eq!(memory.frames.begin_released_write_sync(1), Ok(0));
        let table = tables(client).table(START / (PAGE * ENTRIES)).unwrap();
        assert_eq!(memory.frames.grant_table(table), None);
        assert_eq!(unsafe {
            memory.virtual_memory_in(base, VmRequest { operation: UNMAP, ..unrelated })
        }, Ok(0));
        assert_eq!(memory.frames.available(), limit / PAGE - 8);
    }

    #[test]
    fn a_private_or_missing_source_cannot_replace_the_destination() {
        let mut memory = ForkMemory::new();
        let limit = 16 * PAGE;
        let mut words = vec![0u32; limit as usize / 4];
        let base = words.as_mut_ptr() as usize;
        memory.configure(8 * PAGE, limit);
        let [owner, client] = [PAGE, 2 * PAGE];
        let map = VmRequest {
            root: owner, operation: MAP, address: START, length: PAGE,
            protection: PROT_READ | PROT_WRITE, flags: MAP_SHARED | MAP_ANONYMOUS | MAP_FIXED,
            destination: 0, address_limit: RLIM_INFINITY, backing: None,
        };
        assert_eq!(unsafe { memory.virtual_memory_in(base, map) }, Ok(START));
        let destination = VmRequest { root: client, flags: MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED, ..map };
        assert_eq!(unsafe { memory.virtual_memory_in(base, destination) }, Ok(START));
        let tables = Tables { ram: Ram { base, limit }, root: client };
        let old = tables.mapping(START);
        let grant = VmRequest {
            operation: BORROW_SHARED_CALLER, length: 2 * PAGE, flags: MAP_FIXED,
            backing: Some(MappingBacking {
                root: owner, staging: START, lease: 1, bytes: 2 * PAGE, offset: 0, max_write: true,
            }),
            ..destination
        };
        let before = memory.frames.available();
        assert_eq!(unsafe { memory.virtual_memory_in(base, grant) }, Err(EFAULT));
        let private = VmRequest { address: START + PAGE, ..destination };
        assert_eq!(unsafe { memory.virtual_memory_in(base, VmRequest { root: owner, ..private }) }, Ok(START + PAGE));
        assert_eq!(unsafe { memory.virtual_memory_in(base, grant) }, Err(EFAULT));
        assert_eq!(memory.frames.available(), before - 1);
        assert_eq!(tables.mapping(START), old);
        assert_eq!(tables.mapping(START + PAGE), 0);
        assert!(memory.frames.unused_lease(1));
    }
}
