//! Anonymous page mappings in the current process's private frame bank.
use super::{publish_code, ForkMemory, Ram, ASID_LIMIT, EFAULT, EINVAL, ENOMEM, ENTRIES, FRAME, PAGE};
use crate::scheduler::VmRequest;
use core::{ops::Range, ptr};
use dcpu32_os_abi::{vm::*, MAX_TASKS};

const EACCES: u32 = 13;
const ENOTSUP: u32 = 95;
const TABLE_SIZE: u32 = ENTRIES * PAGE;
const BANK_WORDS: usize = (ASID_LIMIT / PAGE / (2 * MAX_TASKS as u32)).div_ceil(32) as usize;

impl ForkMemory {
    pub fn virtual_memory(&self, request: VmRequest) -> Result<u32, u32> {
        // Architectural traps run in supervisor mode with no preemption
        // while this address space is being examined or modified.
        let result = unsafe { self.virtual_memory_in(0, request)? };
        publish_code(request.root);
        Ok(result)
    }

    // SAFETY: The RAM backing starts at base and includes every frame below limit.
    unsafe fn virtual_memory_in(&self, base: usize, request: VmRequest) -> Result<u32, u32> {
        let ram = Ram { base, limit: self.limit };
        let root = ram.frame(request.root)?;
        let first = self.arena(request.slot, 0)?;
        let arena = if root == first.start {
            first
        } else {
            // A boot root lives below the banks. Put its anonymous frames
            // in bank 1 so a first exec can build in bank 0.
            let second = self.arena(request.slot, 1)?;
            if root >= self.lower && root != second.start {
                return Err(EFAULT);
            }
            second
        };
        let tables = Tables { ram, root };
        match request.operation {
            MAP => tables.map(request, arena),
            UNMAP => tables.unmap(range(request.address, rounded_length(request.length)?)?),
            PROTECT => {
                let flags = protection(request.protection)?;
                tables.protect(range(request.address, rounded_length(request.length)?)?, flags)
            }
            _ => Err(EINVAL),
        }
    }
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

    fn pages(range: Range<u32>) -> impl Iterator<Item = u32> {
        range.step_by(PAGE as usize)
    }

    fn directories(range: &Range<u32>) -> Range<u32> {
        (range.start / TABLE_SIZE)..range.end.div_ceil(TABLE_SIZE)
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

    fn occupied_frames(&self, arena: Range<u32>) -> Frames {
        let mut frames = Frames { arena, used: [0; BANK_WORDS], next: 0 };
        frames.mark(self.root);
        for index in 0..ENTRIES {
            // Boot tables outside the bank cannot reference its frames.
            // The image builder reserves the entire anonymous range.
            if let Some(table) = self.table(index).filter(|table| frames.arena.contains(table)) {
                frames.mark(table);
                for entry in 0..ENTRIES {
                    frames.mark(unsafe { self.ram.word(table + entry * 4).read() } & FRAME);
                }
            }
        }
        frames
    }

    fn map(&self, request: VmRequest, arena: Range<u32>) -> Result<u32, u32> {
        let flags = request.flags;
        if flags & !(MAP_SHARED | MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED) != 0
            || !matches!(flags & (MAP_SHARED | MAP_PRIVATE), MAP_SHARED | MAP_PRIVATE)
        {
            return Err(EINVAL);
        }
        if flags & MAP_SHARED != 0 || flags & MAP_ANONYMOUS == 0 {
            return Err(ENOTSUP);
        }
        let pte_flags = protection(request.protection)?;
        let length = rounded_length(request.length)?;
        let fixed = flags & MAP_FIXED != 0;
        let fixed_range = if fixed { Some(range(request.address, length)?) } else { None };
        if length > arena.end - arena.start {
            return Err(ENOMEM);
        }
        let target = match fixed_range {
            Some(target) => target,
            None => self.find(request.address, length)?,
        };
        let mut frames = self.occupied_frames(arena);
        let mut needed = Self::directories(&target).filter(|&index| self.table(index).is_none()).count();
        for page in Self::pages(target.clone()) {
            let pte = self.mapping(page);
            if pte == 0 {
                needed += 1;
            } else if !fixed || !frames.arena.contains(&(pte & FRAME)) {
                return Err(EFAULT);
            }
        }
        if needed > frames.available() {
            return Err(ENOMEM);
        }

        // All ranges and frame allocations have been validated. In particular,
        // a failing fixed mapping cannot discard an existing page.
        for index in Self::directories(&target) {
            if self.table(index).is_none() {
                let page = frames.take();
                unsafe {
                    ptr::write_bytes(self.ram.word(page), 0, ENTRIES as usize);
                    self.directory(index).write(page | 1);
                }
            }
        }
        for page in Self::pages(target.clone()) {
            let entry = self.entry(page).expect("preallocated table");
            let old = unsafe { entry.read() };
            let frame = if old == 0 { frames.take() } else { old & FRAME };
            unsafe {
                ptr::write_bytes(self.ram.word(frame), 0, ENTRIES as usize);
                entry.write(frame | pte_flags);
            }
        }
        Ok(target.start)
    }

    fn unmap(&self, target: Range<u32>) -> Result<u32, u32> {
        for index in Self::directories(&target) {
            if let Some(table) = self.table(index) {
                let start = index * TABLE_SIZE;
                let first = target.start.saturating_sub(start) / PAGE;
                let end = (target.end - start).min(TABLE_SIZE) / PAGE;
                unsafe { ptr::write_bytes(self.ram.word(table + first * 4), 0, (end - first) as usize) };
                if (0..ENTRIES).all(|entry| unsafe { self.ram.word(table + entry * 4).read() } == 0) {
                    unsafe { self.directory(index).write(0) };
                }
            }
        }
        Ok(0)
    }

    fn protect(&self, target: Range<u32>, protection: u32) -> Result<u32, u32> {
        if Self::pages(target.clone()).any(|page| self.mapping(page) == 0) {
            return Err(ENOMEM);
        }
        for page in Self::pages(target) {
            let entry = self.entry(page).expect("validated table");
            unsafe { entry.write((entry.read() & FRAME) | protection) };
        }
        Ok(0)
    }
}

struct Frames {
    arena: Range<u32>,
    used: [u32; BANK_WORDS],
    next: u32,
}

impl Frames {
    fn mark(&mut self, address: u32) {
        if self.arena.contains(&address) {
            let page = (address - self.arena.start) / PAGE;
            self.used[page as usize / 32] |= 1 << (page % 32);
        }
    }

    fn available(&self) -> usize {
        let occupied: u32 = self.used.iter().map(|word| word.count_ones()).sum();
        ((self.arena.end - self.arena.start) / PAGE - occupied) as usize
    }

    fn take(&mut self) -> u32 {
        while self.used[self.next as usize / 32] & (1 << (self.next % 32)) != 0 {
            self.next += 1;
        }
        let frame = self.arena.start + self.next * PAGE;
        self.next += 1;
        frame
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec;

    #[test]
    fn fixed_replacement_and_protect_fail_before_editing_existing_pages() {
        let mut memory = ForkMemory::new();
        let limit = (8 + 2 * MAX_TASKS as u32 * 4) * PAGE;
        let mut ram = vec![0u32; limit as usize / 4];
        let base = ram.as_mut_ptr() as usize;
        memory.configure(8 * PAGE, limit);
        let root = PAGE;
        let tables = Tables { ram: Ram { base, limit }, root };
        let mut request = VmRequest {
            slot: 0, root, operation: MAP, address: START, length: 2 * PAGE,
            protection: PROT_READ | PROT_WRITE, flags: MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED,
        };
        let call = |request| unsafe { memory.virtual_memory_in(base, request) };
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
