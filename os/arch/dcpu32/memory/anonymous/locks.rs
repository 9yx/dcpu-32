//! Memory locks belong to virtual mappings. A bitmap holds exceptions to the
//! default for new mappings in this address space, selected by MCL_FUTURE.

use super::{file_end, FramePool, Tables, UserPage, EINVAL, ENOMEM, ENTRIES, PAGE};
use crate::memory::{resident_pte, EAGAIN};
use crate::scheduler::VmRequest;
use dcpu32_os_abi::vm::{LOCK_PROCESS, LOCK_RANGE, MCL_CURRENT, MCL_FUTURE, UNLOCK_PROCESS, UNLOCK_RANGE};

const WORDS: usize = ENTRIES as usize / u32::BITS as usize;
type Bitmap = [u32; WORDS];

impl Tables {
    pub(super) fn memory_lock(&self, request: VmRequest, frames: &mut FramePool) -> Result<u32, u32> {
        match request.flags {
            LOCK_RANGE | UNLOCK_RANGE if request.protection == 0 => {
                self.lock_range(request.address, request.length, request.flags == LOCK_RANGE, frames)?;
            }
            LOCK_PROCESS if request.address == 0 && request.length == 0
                && request.protection != 0 && request.protection & !(MCL_CURRENT | MCL_FUTURE) == 0 =>
            {
                self.lock_process(request.protection, frames)?;
            }
            UNLOCK_PROCESS if request.address == 0 && request.length == 0 && request.protection == 0 => {
                for table in (0..ENTRIES).filter_map(|index| self.table(index)) {
                    frames.release_lock_table(table);
                }
                frames.set_future_locks(self.root, false);
            }
            _ => return Err(EINVAL),
        }
        Ok(0)
    }

    fn lock_range(&self, address: u32, length: u32, lock: bool, frames: &mut FramePool) -> Result<(), u32> {
        if length == 0 {
            return Ok(());
        }
        let first = address / PAGE;
        let last = address.checked_add(length - 1).ok_or(ENOMEM)? / PAGE;
        let mut eof = false;
        for page in first..=last {
            match self.ram.user_page(self.root, page * PAGE) {
                UserPage::Unmapped => return Err(ENOMEM),
                UserPage::FileEnd(_) => eof = true,
                UserPage::Present => (),
            }
        }
        if lock && eof {
            return Err(EAGAIN);
        }

        let future = frames.future_locks(self.root);
        let exception = lock != future;
        let directories = first / ENTRIES..=last / ENTRIES;
        let slots = |directory: u32| {
            let base = directory * ENTRIES;
            first.saturating_sub(base)..=(last - base).min(ENTRIES - 1)
        };
        let present = |table, index| resident_pte(self.pte(table, index));
        let needed = if exception {
            directories.clone().filter(|&directory| {
                let table = self.table(directory).expect("validated lock range");
                frames.lock_table(table).is_none() && slots(directory).any(|index| present(table, index))
            }).count() as u32
        } else {
            0
        };
        if needed > frames.available() {
            return Err(ENOMEM);
        }

        for directory in directories {
            let table = self.table(directory).expect("validated lock range");
            let mut bitmap = self.bitmap(table, frames);
            for index in slots(directory).filter(|&index| present(table, index)) {
                let word = &mut bitmap[(index / 32) as usize];
                let bit = 1 << (index % 32);
                if exception {
                    *word |= bit;
                } else {
                    *word &= !bit;
                }
            }
            self.store_bitmap(table, &bitmap, future && frames.lock_table(table).is_some(), frames);
        }
        Ok(())
    }

    fn lock_process(&self, flags: u32, frames: &mut FramePool) -> Result<(), u32> {
        let current = flags & MCL_CURRENT != 0;
        let future = flags & MCL_FUTURE != 0;
        let old_future = frames.future_locks(self.root);
        if !current && old_future {
            return Ok(());
        }
        let tables = || (0..ENTRIES).filter_map(|index| self.table(index));

        let mut needed = 0;
        for table in tables() {
            let mut has_user_pages = false;
            for index in 0..ENTRIES {
                let pte = self.pte(table, index);
                if current && file_end(pte) {
                    return Err(EAGAIN);
                }
                has_user_pages |= resident_pte(pte);
            }
            needed += u32::from(has_user_pages && frames.lock_table(table).is_none());
        }
        if needed > frames.available() {
            return Err(ENOMEM);
        }

        for table in tables() {
            let mut bitmap = [0; WORDS];
            let mut has_user_pages = false;
            for index in 0..ENTRIES {
                if !resident_pte(self.pte(table, index)) {
                    continue;
                }
                has_user_pages = true;
                let locked = current || self.mapping_locked(table, index, frames);
                if locked != future {
                    bitmap[(index / 32) as usize] |= 1 << (index % 32);
                }
            }
            self.store_bitmap(table, &bitmap, future && has_user_pages, frames);
        }
        frames.set_future_locks(self.root, future);
        Ok(())
    }

    fn pte(&self, table: u32, index: u32) -> u32 {
        unsafe { self.ram.word(table + index * 4).read() }
    }

    pub(super) fn mapping_locked(&self, table: u32, index: u32, frames: &FramePool) -> bool {
        let exception = frames.lock_table(table).is_some_and(|bitmap| {
            let bits = unsafe { self.ram.word(bitmap + index / 32 * 4).read() };
            bits & (1 << (index % 32)) != 0
        });
        frames.future_locks(self.root) != exception
    }

    pub(super) fn reset_mapping_lock(&self, address: u32, frames: &mut FramePool) {
        let directory = address / PAGE / ENTRIES;
        let Some(table) = self.table(directory) else { return; };
        let Some(bitmap) = frames.lock_table(table) else { return; };
        let index = address / PAGE % ENTRIES;
        let entry = self.ram.word(bitmap + index / 32 * 4);
        let word = unsafe { entry.read() };
        let bit = 1 << (index % 32);
        if word & bit != 0 {
            unsafe { entry.write(word & !bit) };
            if !frames.future_locks(self.root) && self.bitmap(table, frames).iter().all(|&word| word == 0) {
                frames.release_lock_table(table);
            }
        }
    }

    pub(super) fn allocate_lock_table(&self, table: u32, frames: &mut FramePool) -> u32 {
        let bitmap = frames.allocate_lock_table(table);
        unsafe { self.ram.word(bitmap).write_bytes(0, WORDS) };
        bitmap
    }

    fn bitmap(&self, table: u32, frames: &FramePool) -> Bitmap {
        frames.lock_table(table).map_or([0; WORDS], |bitmap| unsafe {
            self.ram.word(bitmap).cast::<Bitmap>().read()
        })
    }

    fn store_bitmap(&self, table: u32, bitmap: &Bitmap, reserve: bool, frames: &mut FramePool) {
        if reserve || bitmap.iter().any(|&word| word != 0) {
            let frame = frames.lock_table(table).unwrap_or_else(|| self.allocate_lock_table(table, frames));
            unsafe { self.ram.word(frame).cast::<Bitmap>().write(*bitmap) };
        } else {
            frames.release_lock_table(table);
        }
    }
}
