//! Shared windows on the storage server, identified by inode QID.

use super::{BlockDevice, ExfatExport, ExfatNode, EIO};
use crate::{exfat::WriteData, shared_ram::SharedRam, SharedExtent, ENFILE, ENOMEM, ENOTSUP};
use dcpu32_os_abi::vm::PAGE_SIZE;

pub(super) struct Window {
    inode: u64,
    holders: u8,
    writable: bool,
    ram: SharedRam,
}

impl<D: BlockDevice> ExfatExport<'_, D> {
    fn window_slot(&self, inode: u64) -> Option<usize> {
        self.windows[..self.window_count].iter().position(|window| {
            window.as_ref().is_some_and(|window| window.inode == inode)
        })
    }

    fn window(&self, node: ExfatNode) -> Option<&Window> {
        self.window_slot(self.node(node).qid).and_then(|slot| self.windows[slot].as_ref())
    }

    pub(super) fn acquire_mapping(
        &mut self, node: ExfatNode, acquire: bool, writable: bool,
    ) -> Result<SharedExtent, u32> {
        let file = self.node(node);
        if file.entry.is_directory() || file.entry.is_symlink() {
            return Err(ENOTSUP);
        }
        let length = usize::try_from(file.entry.stream.data_length).map_err(|_| ENOMEM)?;
        if let Some(slot) = self.window_slot(file.qid) {
            let capacity = self.windows[slot].as_ref().unwrap().ram.len();
            if length > capacity {
                return Err(ENOMEM);
            }
            let window = self.windows[slot].as_mut().unwrap();
            if acquire {
                window.holders += 1;
            }
            window.writable |= writable;
            let extent = window.ram.extent(0, length);
            self.record_access(node);
            return Ok(extent);
        }
        if !acquire {
            return Err(EIO);
        }
        if self.window_count == self.windows.len() {
            return Err(ENFILE);
        }
        let page = PAGE_SIZE as usize;
        let capacity = length.max(1).checked_add(page - 1).ok_or(ENOMEM)? & !(page - 1);
        let mut ram = (self.allocate_window)(capacity)?;
        if ram.len() < capacity {
            let _ = ram.release();
            return Err(ENOMEM);
        }
        // The freshly mapped region belongs only to this server.
        let bytes = unsafe { ram.unpublished_bytes(length) };
        let result = self.filesystem.read(file.entry, 0, bytes);
        if result != Ok(length) {
            let _ = ram.release();
            return Err(result.err().unwrap_or(EIO));
        }
        let extent = ram.extent(0, length);
        self.windows[self.window_count] = Some(Window { inode: file.qid, holders: 1, writable, ram });
        self.window_count += 1;
        self.record_access(node);
        Ok(extent)
    }

    pub(super) fn release_mapping(&mut self, node: ExfatNode) -> Result<(), u32> {
        let inode = self.node(node).qid;
        let Some(slot) = self.window_slot(inode) else { return Ok(()); };
        let window = self.windows[slot].as_mut().unwrap();
        if window.holders == 1 {
            window.ram.release()?;
            self.window_count -= 1;
            self.windows[slot] = self.windows[self.window_count].take();
        } else {
            window.holders -= 1;
        }
        Ok(())
    }

    pub(super) fn write_mapping(&mut self, node: ExfatNode, range: core::ops::Range<u32>) -> Result<(), u32> {
        let file = self.node(node);
        let slot = self.window_slot(file.qid).ok_or(EIO)?;
        if !self.windows[slot].as_ref().unwrap().writable {
            return Err(EIO);
        }
        let window = self.windows[slot].take().unwrap();
        let result = (|| {
            let limit = file.entry.stream.data_length.min(window.ram.len() as u64);
            let start = range.start as usize;
            let end = limit.min(u64::from(range.end)) as usize;
            let len = end.saturating_sub(start);
            // Write directly into the filesystem's sector buffer. Later writes
            // to the live pages remain tracked by the kernel for the next sync.
            let data = WriteData::Reader { len, copy: &|offset, output| window.ram.read(start + offset, output) };
            if len != 0 && self.write_disk(node, start as u64, data)? != len {
                return Err(EIO);
            }
            self.filesystem.flush()
        })();
        self.windows[slot] = Some(window);
        result
    }

    pub(super) fn has_writable_mapping(&self, node: ExfatNode) -> bool {
        self.window(node).is_some_and(|window| window.writable)
    }

    pub(super) fn read_mapping(&self, node: ExfatNode, offset: u64, output: &mut [u8]) -> usize {
        let Some(window) = self.window(node) else { return 0; };
        let length = self.node(node).entry.stream.data_length.min(window.ram.len() as u64);
        let count = length.saturating_sub(offset).min(output.len() as u64) as usize;
        if count != 0 {
            window.ram.read(offset as usize, &mut output[..count]);
        }
        count
    }

    pub(super) fn mirror_write(&self, node: ExfatNode, old_size: u64, offset: u64, input: &[u8]) {
        if input.is_empty() {
            return;
        }
        let Some(window) = self.window(node) else { return; };
        let capacity = window.ram.len() as u64;
        let start = offset.min(capacity);
        window.ram.zero(old_size.min(capacity) as usize, start as usize);
        let count = (capacity - start).min(input.len() as u64) as usize;
        window.ram.write(start as usize, &input[..count]);
    }

    pub(super) fn mirror_resize(&self, node: ExfatNode, old_size: u64) {
        let size = self.node(node).entry.stream.data_length;
        if old_size != size {
            if let Some(window) = self.window(node) {
                let capacity = window.ram.len() as u64;
                let old = old_size.min(capacity) as usize;
                let new = size.min(capacity) as usize;
                window.ram.zero(old.min(new), old.max(new));
            }
        }
    }
}
