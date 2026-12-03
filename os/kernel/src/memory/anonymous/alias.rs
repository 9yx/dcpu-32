//! Map service-owned anonymous frames into the current POSIX caller.

use super::{protection, range, FramePool, PageGrant, Ram, Tables, VmRequest, EACCES, EFAULT, EINVAL, ENOMEM, ENTRIES, FRAME, PAGE};
use core::ptr;
use dcpu32_os_abi::{vm::{PROT_READ, PROT_WRITE}, RLIM_INFINITY};

impl Tables {
    pub(super) fn alias_anonymous(&self, request: VmRequest, frames: &mut FramePool) -> Result<u32, u32> {
        let backing = request.backing.ok_or(EINVAL)?;
        let length = request.length;
        if length == 0 || length % PAGE != 0 || backing.root == self.root {
            return Err(EINVAL);
        }
        let writable = match request.protection {
            PROT_READ => false,
            flags if flags == PROT_READ | PROT_WRITE => true,
            _ => return Err(EACCES),
        };
        let rights = protection(request.protection)?;
        let source = Tables {
            ram: Ram { base: self.ram.base, limit: self.ram.limit },
            root: self.ram.frame(backing.root)?,
        };
        let source_pages = range(backing.staging, length)?;
        let target = if request.address == 0 {
            self.find(0, length)?
        } else {
            range(request.address, length)?
        };
        let source_rights = protection(PROT_READ | PROT_WRITE)?;
        for page in Self::pages(source_pages.clone()) {
            let pte = source.mapping(page);
            let frame = pte & FRAME;
            if pte & !FRAME != source_rights || frames.shared_refs(frame) == 0
                || frames.frame_lease(frame) != 0 || source.grant(page, frames) != PageGrant::default()
            {
                return Err(EFAULT);
            }
        }
        if Self::pages(target.clone()).any(|page| self.mapping(page) != 0) {
            return Err(EINVAL);
        }
        let missing_tags = Self::directories(&target)
            .filter(|&index| self.table(index).and_then(|table| frames.grant_table(table)).is_none())
            .count() as u32;
        if self.missing_tables(&target, frames) + missing_tags > frames.available()
            || (request.address_limit != RLIM_INFINITY
                && self.ram.user_pages(self.root)? + length / PAGE > request.address_limit / PAGE)
        {
            return Err(ENOMEM);
        }

        self.allocate_tables(&target, frames);
        for index in Self::directories(&target) {
            let table = self.table(index).expect("preallocated alias table");
            if frames.grant_table(table).is_none() {
                let tags = frames.allocate_grant_table(table);
                unsafe { ptr::write_bytes(self.ram.word(tags), 0, ENTRIES as usize) };
            }
        }
        for (from, to) in Self::pages(source_pages).zip(Self::pages(target.clone())) {
            let frame = source.mapping(from) & FRAME;
            frames.retain_shared(frame);
            self.replace_mapping(to, frame | rights, PageGrant::anonymous_alias(writable), frames);
        }
        Ok(target.start)
    }

    pub(super) fn detach_anonymous(&self, request: VmRequest, frames: &mut FramePool) -> Result<u32, u32> {
        if request.length == 0 || request.length % PAGE != 0 {
            return Err(EINVAL);
        }
        let target = range(request.address, request.length)?;
        if Self::pages(target.clone()).any(|page| !self.grant(page, frames).is_anonymous_alias()) {
            return Err(EINVAL);
        }
        self.unmap(target, frames)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{memory::ForkMemory, scheduler::MappingBacking};
    use dcpu32_os_abi::vm::{
        ALIAS_ANONYMOUS_CALLER, DETACH_ANONYMOUS_CALLER, MAP, MAP_ANONYMOUS, MAP_FIXED, MAP_PRIVATE,
        MAP_SHARED, PROTECT, PROT_EXEC, START, UNMAP,
    };
    use std::vec;

    #[test]
    fn anonymous_aliases_keep_frames_and_rights_across_fork_and_detach() {
        let mut memory = ForkMemory::new();
        let limit = 80 * PAGE;
        let mut words = vec![0u32; limit as usize / 4];
        let base = words.as_mut_ptr() as usize;
        memory.configure(8 * PAGE, limit);
        let tables = |root| Tables { ram: Ram { base, limit }, root };
        let [owner, client] = [PAGE, 2 * PAGE];
        let allocation = VmRequest {
            root: owner, operation: MAP, address: START, length: 2 * PAGE,
            protection: PROT_READ | PROT_WRITE, flags: MAP_SHARED | MAP_ANONYMOUS | MAP_FIXED,
            destination: 0, address_limit: RLIM_INFINITY, backing: None,
        };
        let request = |memory: &mut ForkMemory, vm| unsafe { memory.virtual_memory_in(base, vm) };
        assert_eq!(request(&mut memory, allocation), Ok(START));
        let physical = tables(owner).mapping(START) & FRAME;
        let target = START + 2 * PAGE;
        let alias = VmRequest {
            root: client, operation: ALIAS_ANONYMOUS_CALLER, address: target, protection: PROT_READ,
            flags: 0, backing: Some(MappingBacking {
                root: owner, staging: START, lease: 0, bytes: 2 * PAGE, offset: 0, max_write: false,
            }), ..allocation
        };
        assert_eq!(request(&mut memory, alias), Ok(target));
        let writable = VmRequest { address: 0, protection: PROT_READ | PROT_WRITE, ..alias };
        assert_eq!(request(&mut memory, writable), Ok(START));
        assert_eq!(request(&mut memory, alias), Err(EINVAL));
        assert_eq!(tables(client).mapping(target) & FRAME, physical);
        assert_eq!(tables(client).mapping(START) & FRAME, physical);
        assert_eq!(memory.frames.shared_refs(physical), 3);
        assert_eq!(tables(client).grant(target, &memory.frames).lease(), 0);

        let writes = tables(client).ram.write_user(client, START, b"alias", &memory.frames).unwrap();
        assert!(writes[0].is_anonymous_alias());
        assert!(writes.iter().all(|grant| grant.lease_bit() == 0));
        let mut bytes = [0; 5];
        tables(owner).ram.copy_user(owner, START, &mut bytes).unwrap();
        assert_eq!(&bytes, b"alias");
        let child = unsafe { memory.clone_in(base, client) }.unwrap();
        assert_eq!(memory.frames.shared_refs(physical), 5);
        tables(child).ram.copy_user(child, target, &mut bytes).unwrap();
        assert_eq!(&bytes, b"alias");
        for root in [client, child] {
            let protect = VmRequest { root, operation: PROTECT, ..alias };
            assert_eq!(request(&mut memory, VmRequest { protection: PROT_WRITE, ..protect }), Err(EACCES));
            assert_eq!(request(&mut memory, VmRequest { protection: PROT_EXEC, ..protect }), Err(EACCES));
            assert_eq!(request(&mut memory, protect), Ok(0));
        }

        let ordinary = VmRequest { root: client, address: target + 2 * PAGE, length: PAGE,
            flags: MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED, ..allocation };
        assert_eq!(request(&mut memory, ordinary), Ok(ordinary.address));
        let extra = tables(client).mapping(ordinary.address);
        let mixed = VmRequest { address: target + PAGE, length: 2 * PAGE, ..ordinary };
        assert_eq!(request(&mut memory, mixed), Err(EINVAL));
        assert_eq!(request(&mut memory, VmRequest { operation: UNMAP, ..mixed }), Err(EINVAL));
        assert_eq!(request(&mut memory, VmRequest { operation: DETACH_ANONYMOUS_CALLER, ..mixed }), Err(EINVAL));
        assert_eq!(tables(client).mapping(ordinary.address), extra);
        assert_ne!(tables(client).mapping(target + PAGE), 0);

        let detach = VmRequest { operation: DETACH_ANONYMOUS_CALLER, ..alias };
        assert_eq!(request(&mut memory, detach), Ok(0));
        assert_eq!(tables(client).mapping(target), 0);
        assert_eq!(memory.frames.shared_refs(physical), 4);
        assert_eq!(tables(child).mapping(target) & FRAME, physical);
        assert_eq!(request(&mut memory, detach), Err(EINVAL));
    }

    #[test]
    fn alias_validation_leaves_the_target_unchanged() {
        let mut memory = ForkMemory::new();
        let limit = 32 * PAGE;
        let mut words = vec![0u32; limit as usize / 4];
        let base = words.as_mut_ptr() as usize;
        memory.configure(8 * PAGE, limit);
        let [owner, client] = [PAGE, 2 * PAGE];
        let source = VmRequest {
            root: owner, operation: MAP, address: START, length: PAGE, protection: PROT_READ | PROT_WRITE,
            flags: MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED, destination: 0, address_limit: RLIM_INFINITY, backing: None,
        };
        let request = |memory: &mut ForkMemory, vm| unsafe { memory.virtual_memory_in(base, vm) };
        assert_eq!(request(&mut memory, source), Ok(START));
        let alias = VmRequest {
            root: client, operation: ALIAS_ANONYMOUS_CALLER, address: START, protection: PROT_READ,
            flags: 0, backing: Some(MappingBacking {
                root: owner, staging: START, bytes: PAGE, lease: 0, offset: 0, max_write: false,
            }), ..source
        };
        assert_eq!(request(&mut memory, alias), Err(EFAULT));
        assert_eq!(request(&mut memory, VmRequest { flags: MAP_SHARED | MAP_ANONYMOUS | MAP_FIXED, ..source }), Ok(START));
        assert_eq!(request(&mut memory, VmRequest { length: PAGE - 1, ..alias }), Err(EINVAL));
        assert_eq!(request(&mut memory, VmRequest { address_limit: 0, ..alias }), Err(ENOMEM));
        assert_eq!(request(&mut memory, VmRequest { address: START + 1, ..alias }), Err(EINVAL));
        assert_eq!(request(&mut memory, alias), Ok(START));
    }
}
