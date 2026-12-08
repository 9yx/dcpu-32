//! Keep the open description until the kernel drops its last mapped page.
use dcpu32_os_abi::vm::{
    PreparedMapping, SharedMapRequest, SharedMapping, END, MAP_FIXED, MS_ASYNC, MS_INVALIDATE,
    MS_SYNC, PAGE_SIZE, PROT_EXEC, PROT_READ, PROT_WRITE, START,
};

use crate::{
    archive::BlockDevice, descriptors::{FileDescription, OpenFile, OpenFiles, TypedMemoryMode}, filesystem::{FileSystem, Node},
    stat::{S_IFMT, S_IFREG, Stat},
    EACCES, EINVAL, EIO, ENODEV, ENOMEM, ENOTSUP, EOVERFLOW, F_GETFL, O_ACCMODE, O_RDONLY, O_RDWR, O_RSYNC, O_SYNC,
};

use super::{FileTarget, Server};

pub(super) fn typed_ram(node: Node) -> bool {
    matches!(node, Node::Remote(stat, _)
        if stat.st_dev == crate::filesystem::DEV_MOUNT_ID && stat.st_ino == crate::ninep::TYPED_RAM_QID)
}

fn starts_for_run(mut free: u64, pages: u32) -> u64 {
    let available = free;
    for offset in 1..pages {
        free &= available >> offset;
    }
    free
}

fn longest_run(mut free: u64) -> u32 {
    let mut pages = 0;
    while free != 0 {
        free &= free >> 1;
        pages += 1;
    }
    pages
}

fn first_free_pages(mut free: u64, pages: u32) -> Result<u64, u32> {
    if free.count_ones() < pages {
        return Err(ENOMEM);
    }
    let available = free;
    for _ in 0..pages {
        free &= free - 1;
    }
    Ok(available ^ free)
}

pub(super) type Publish = fn(u32, PreparedMapping, u32) -> Result<u32, u32>;
pub(super) type MapShared = fn(
    u32, SharedMapping, &mut dyn FnMut(&mut [u8]) -> Result<(), u32>,
) -> Result<u32, u32>;
pub(super) type BorrowShared = fn(u32, u32, SharedMapping, bool) -> Result<u32, u32>;
pub(super) type SharedLeases = fn(u32, u32, u32, bool) -> Result<(u64, u64), u32>;

const MAPPING_RELEASE_RETRY_US: u64 = 10_000;
const MAPPING_WRITE_BATCH_US: u64 = 100_000;

#[derive(Clone, Copy)]
pub(super) struct MappingWrites {
    pub(super) active: fn(u64) -> Result<u64, u32>,
    pub(super) range: fn(u32) -> Result<core::ops::Range<u32>, u32>,
    pub(super) acknowledge: fn(u64) -> Result<(), u32>,
}

impl MappingWrites {
    fn finish<D: BlockDevice>(self, fs: &mut FileSystem<'_, D>, node: Node, bit: u64) -> Result<bool, u32> {
        let range = if matches!(node, Node::Remote(..)) {
            Some((self.range)(bit.trailing_zeros() + 1)?)
        } else {
            None
        };
        let synced = fs.finish_mapped_write(node, range)?;
        (self.acknowledge)(bit)?;
        Ok(synced)
    }

    fn sync<D: BlockDevice>(
        self, files: &OpenFiles, fs: &mut FileSystem<'_, D>, node: Node, data_only: bool,
    ) -> Result<(), u32> {
        let lease = node.locking_file().and_then(|object| files.shared_mapping_lease(object));
        if let Some(lease) = lease.filter(|&lease| files.mapping_can_write(lease)) {
            let bit = 1 << (lease - 1);
            if (self.active)(bit)? & bit != 0 {
                let pinned_node = files.shared_mapping_node(lease).ok_or(EIO)?;
                if self.finish(fs, pinned_node, bit)? {
                    return Ok(());
                }
            }
        }
        fs.sync(node, data_only)
    }

    pub(super) fn read<D: BlockDevice>(
        self, files: &OpenFiles, fs: &mut FileSystem<'_, D>, file: FileDescription,
        offset: u64, output: &mut [u8],
    ) -> Result<usize, u32> {
        if file.flags & O_RSYNC == 0 || output.is_empty() {
            return fs.read(file.node, offset, output);
        }
        let data_only = file.flags & O_SYNC == 0;
        self.sync(files, fs, file.node, data_only)?;
        let count = fs.read(file.node, offset, output)?;
        if !data_only {
            fs.sync(file.node, false)?;
        }
        Ok(count)
    }
}

impl<D: BlockDevice> Server<'_, D> {
    pub const fn with_mapping_publish(mut self, publish: Publish) -> Self {
        self.publish_mapping = publish;
        self
    }

    pub const fn with_shared_mapping(mut self, map: MapShared) -> Self {
        self.map_shared = map;
        self
    }

    pub const fn with_borrow_shared(mut self, borrow: BorrowShared) -> Self {
        self.borrow_shared = borrow;
        self
    }

    pub const fn with_typed_ram_mappings(
        mut self, borrow: BorrowShared,
        selected: BorrowShared,
        usage: fn(u32, u32) -> Result<u64, u32>,
        region: fn(u32, u32, u32, u64) -> Result<[u32; 3], u32>,
    ) -> Self {
        self.borrow_keep_available = borrow;
        self.borrow_selected = selected;
        self.borrowed_page_usage = usage;
        self.borrowed_region = region;
        self
    }

    pub const fn with_shared_leases(mut self, leases: SharedLeases) -> Self {
        self.shared_leases = leases;
        self
    }

    pub const fn with_write_times_ack(mut self, acknowledge: fn(u64) -> Result<(), u32>) -> Self {
        self.acknowledge_write_times = acknowledge;
        self
    }

    pub const fn with_released_write_times(mut self, collect: fn(u64) -> Result<u64, u32>) -> Self {
        self.released_write_times = collect;
        self
    }

    pub const fn with_writable_mapping_leases(mut self, query: fn(u64) -> Result<u64, u32>) -> Self {
        self.writable_mapping_leases = query;
        self
    }

    pub const fn with_active_write_times(mut self, collect: fn(u64) -> Result<u64, u32>) -> Self {
        self.active_write_times = collect;
        self
    }

    pub const fn with_mapped_write_range(mut self, collect: fn(u32) -> Result<core::ops::Range<u32>, u32>) -> Self {
        self.mapped_write_range = collect;
        self
    }

    fn finish_mapped_write(&mut self, node: Node, bit: u64) -> Result<bool, u32> {
        self.mapping_writes().finish(&mut self.fs, node, bit)
    }

    pub(super) fn mapping_writes(&self) -> MappingWrites {
        MappingWrites {
            active: self.active_write_times,
            range: self.mapped_write_range,
            acknowledge: self.acknowledge_write_times,
        }
    }

    pub(super) fn sync_file(&mut self, slot: usize, target: super::FileTarget, data_only: bool) -> Result<(), u32> {
        let file = target.resolve(&self.processes[slot].descriptors)?;
        let node = self.files.sync_node(file)?;
        self.mapping_writes().sync(&self.files, &mut self.fs, node, data_only)
    }

    pub(super) fn sync_mapped_range(
        &mut self, caller: u32, address: u32, length: u32, flags: u32,
    ) -> Result<(), u32> {
        let mode = flags & (MS_ASYNC | MS_SYNC);
        if flags & !(MS_ASYNC | MS_SYNC | MS_INVALIDATE) != 0 || !matches!(mode, MS_ASYNC | MS_SYNC) {
            return Err(EINVAL);
        }
        let (mapped, pending_times) = (self.shared_leases)(caller, address, length, flags & MS_INVALIDATE != 0)?;
        let mut leases = if mode == MS_SYNC { mapped } else { pending_times };
        while leases != 0 {
            let bit = leases & leases.wrapping_neg();
            let lease = leases.trailing_zeros() + 1;
            leases &= leases - 1;
            let node = self.files.shared_mapping_node(lease).ok_or(EIO)?;
            let synced = if pending_times & bit == 0 {
                false
            } else if mode == MS_ASYNC && matches!(node, Node::Remote(..)) {
                self.schedule_mapping_write_batch();
                false
            } else {
                self.finish_mapped_write(node, bit)?
            };
            if mode == MS_SYNC && !synced {
                self.fs.sync(node, true)?;
            }
        }
        Ok(())
    }

    fn mapping_file(&mut self, slot: usize, target: FileTarget) -> Result<(usize, Stat), u32> {
        let OpenFile::Filesystem(index) = target.resolve(&self.processes[slot].descriptors)? else {
            return Err(ENODEV);
        };
        let description = *self.files.file_ref(index);
        if !description.can_read() {
            return Err(EACCES);
        }
        let stat = self.fs.stat(description.node)?;
        if stat.st_mode & S_IFMT != S_IFREG {
            return Err(ENODEV);
        }
        Ok((index, stat))
    }

    fn typed_free_pages(&self, node: Node, size: u32) -> Result<u64, u32> {
        let pages = size / PAGE_SIZE;
        if !(1..=u64::BITS).contains(&pages) || size % PAGE_SIZE != 0 {
            return Err(EIO);
        }
        let object = node.locking_file().ok_or(EIO)?;
        let mut used = 0;
        for lease in self.files.shared_mapping_leases(object) {
            used |= (self.borrowed_page_usage)(lease, 0)?;
        }
        Ok((u64::MAX >> (u64::BITS - pages)) & !used)
    }

    pub(super) fn typed_memory_info(&mut self, slot: usize, fd: u32) -> Result<u32, u32> {
        let OpenFile::Filesystem(index) = self.processes[slot].descriptors.get(fd)? else {
            return Err(ENODEV);
        };
        let file = *self.files.file_ref(index);
        let mode = file.typed_memory.ok_or(ENODEV)?;
        let size = u32::try_from(self.fs.stat(file.node)?.st_size).map_err(|_| EIO)?;
        if matches!(mode, TypedMemoryMode::Allocate | TypedMemoryMode::Contiguous) {
            let free = self.typed_free_pages(file.node, size)?;
            let pages = if mode == TypedMemoryMode::Allocate { free.count_ones() } else { longest_run(free) };
            Ok(pages * PAGE_SIZE)
        } else {
            Ok(size)
        }
    }

    pub(super) fn typed_memory_offset(&self, slot: usize, caller: u32, address: u32, length: u32) -> Result<[u32; 3], u32> {
        let leases = self.files.typed_mapping_leases();
        let [lease, offset, contiguous] = (self.borrowed_region)(caller, address, length, leases)?;
        let origin = self.files.mapping_origin(lease).ok_or(EACCES)?;
        let fd = self.processes[slot].descriptors.mapping_fd(origin).unwrap_or(u32::MAX);
        Ok([offset, contiguous, fd])
    }

    pub(super) fn pin_mapping_file(&mut self, slot: usize, fd: u32) -> Result<(u32, u64), u32> {
        let flags = self.processes[slot].descriptors.fcntl(fd, F_GETFL, 0, &mut self.files)?;
        if !matches!(flags & O_ACCMODE, O_RDONLY | O_RDWR) {
            return Err(EACCES);
        }
        let (index, stat) = self.mapping_file(slot, FileTarget::Descriptor(fd))?;
        if self.files.file_ref(index).typed_memory.is_some() {
            return Err(ENOTSUP);
        }
        let key = self.processes[slot].descriptors.pin_io(OpenFile::Filesystem(index), &mut self.files)?;
        Ok((key, stat.st_size.max(0) as u64))
    }

    pub(super) fn publish_file_mapping(
        &mut self, slot: usize, caller: u32, target: FileTarget, size: usize,
    ) -> Result<u32, u32> {
        if size != PreparedMapping::BYTES && size != 20 {
            return Err(EINVAL);
        }
        let (index, stat) = self.mapping_file(slot, target)?;
        let mut bytes = [0; PreparedMapping::BYTES];
        (self.copy_input)(caller, &mut bytes[..size])?;
        let mapping = PreparedMapping::from_bytes(bytes);
        if mapping.offset % u64::from(PAGE_SIZE) != 0 || mapping.offset > i64::MAX as u64 - u64::from(mapping.length) { return Err(EINVAL); }
        let lease = self.files.retain_mapping(index)?;
        let result = (self.publish_mapping)(caller, mapping, lease);
        if let Ok(address) = result {
            self.fs.record_mapping(lease, self.files.file_ref(index).node, crate::filesystem::MapFileIdentity {
                device: stat.st_dev, inode: stat.st_ino, address, offset: mapping.offset,
            });
        } else {
            self.files.release_mapping(lease);
        }
        result
    }

    pub(super) fn map_shared_file(
        &mut self, slot: usize, caller: u32, fd: u32, size: usize,
    ) -> Result<u32, u32> {
        if size != SharedMapRequest::BYTES {
            return Err(EINVAL);
        }
        let mut bytes = [0; SharedMapRequest::BYTES];
        (self.copy_input)(caller, &mut bytes)?;
        self.map_shared_request(slot, caller, fd, SharedMapRequest::from_bytes(bytes))
    }

    pub(super) fn map_shared_request(
        &mut self, slot: usize, caller: u32, fd: u32, mut request: SharedMapRequest,
    ) -> Result<u32, u32> {
        if request.length == 0 || request.flags & !MAP_FIXED != 0
            || request.offset % u64::from(PAGE_SIZE) != 0
            || request.protection & !(PROT_READ | PROT_WRITE | PROT_EXEC) != 0
        {
            return Err(EINVAL);
        }
        if request.offset > i64::MAX as u64 - u64::from(request.length) {
            return Err(EOVERFLOW);
        }
        let writable = request.protection & PROT_WRITE != 0;
        if writable && request.protection & PROT_EXEC != 0 {
            return Err(EACCES);
        }
        if writable && self.processes[slot].descriptors.fcntl(fd, F_GETFL, 0, &mut self.files)?
            & O_ACCMODE != O_RDWR
        {
            return Err(EACCES);
        }
        let (index, stat) = self.mapping_file(slot, FileTarget::Descriptor(fd))?;
        if let Some(layout) = self.rings.layout(OpenFile::Filesystem(index)) {
            request.offset = layout.mapping(request.offset, request.length)?;
        }
        let description = *self.files.file_ref(index);
        let node = description.node;
        let sealed = self.fs.is_memfd(node, stat.st_ino) &&
            self.fs.file_seals(node, crate::memfd::F_GET_SEALS, 0)? & crate::memfd::WRITE_SEALS != 0;
        if writable && sealed { return Err(crate::EPERM); }
        let max_write = description.can_write() && !sealed;
        let rounded = request.length.checked_add(PAGE_SIZE - 1).ok_or(ENOMEM)? & !(PAGE_SIZE - 1);
        if request.flags & MAP_FIXED != 0
            && (request.address < START || request.address % PAGE_SIZE != 0
                || request.address.checked_add(rounded).is_none_or(|end| end > END))
        {
            return Err(EINVAL);
        }
        let mut selected = None;
        if let Some(mode) = description.typed_memory {
            let size = u32::try_from(stat.st_size).map_err(|_| EIO)?;
            if matches!(mode, TypedMemoryMode::Allocate | TypedMemoryMode::Contiguous) {
                if request.offset != 0 { return Err(EINVAL); }
                if rounded > size { return Err(ENOMEM); }
                let free = self.typed_free_pages(node, size)?;
                let pages = rounded / PAGE_SIZE;
                if mode == TypedMemoryMode::Allocate {
                    selected = Some(first_free_pages(free, pages)?);
                } else {
                    let starts = starts_for_run(free, pages);
                    if starts == 0 { return Err(ENOMEM); }
                    request.offset = u64::from(starts.trailing_zeros()) * u64::from(PAGE_SIZE);
                }
            } else if request.offset + u64::from(rounded) > u64::from(size) {
                return Err(crate::ENXIO);
            }
        }
        let temporary = matches!(node, Node::Tmp(..));
        let (lease, fresh) = if description.typed_memory.is_some() {
            let origin = self.processes[slot].descriptors.mapping_origin(fd, &mut self.files)?;
            self.files.retain_shared_mapping_from(index, origin)?
        } else {
            self.files.retain_shared_mapping(index)?
        };
        let result = (|| {
            let borrowed = if temporary {
                self.fs.shared_tmp_extent(node)?
            } else {
                let pinned_node = self.files.shared_mapping_node(lease).ok_or(EIO)?;
                let writer = node.remote_handle().filter(|_| max_write);
                self.fs.shared_remote_extent(pinned_node, writer)?
            };
            if let Some((owner, extent)) = borrowed {
                let address = if let Some(bitmap) = selected {
                    let pool_end = (u64::BITS - bitmap.leading_zeros()) * PAGE_SIZE;
                    if pool_end > extent.bytes { return Err(EIO); }
                    let mapping = SharedMapping {
                        request: SharedMapRequest { offset: bitmap, ..request }, lease,
                        bytes: rounded, staging: extent.address,
                    };
                    (self.borrow_selected)(caller, owner, mapping, max_write)?
                } else {
                    let bytes = u64::from(extent.bytes).saturating_sub(request.offset)
                        .min(u64::from(rounded)) as u32;
                    let staging = if bytes == 0 { 0 } else {
                        extent.address.checked_add(request.offset as u32).ok_or(EIO)?
                    };
                    let mapping = SharedMapping { request, lease, bytes, staging };
                    if description.typed_memory == Some(TypedMemoryMode::KeepAvailable) {
                        (self.borrow_keep_available)(caller, owner, mapping, max_write)?
                    } else {
                        (self.borrow_shared)(caller, owner, mapping, max_write)?
                    }
                };
                if max_write && lease <= dcpu32_os_abi::vm::FILE_MAPPING_SLOTS as u32 {
                    self.files.mark_mapping_writable(lease);
                }
                return Ok(address);
            }
            if !self.fs.immutable_file(node)? {
                return Err(ENOTSUP);
            }
            if writable {
                return Err(EACCES);
            }
            let bytes = (stat.st_size.max(0) as u64).saturating_sub(request.offset)
                .min(u64::from(rounded)) as u32;
            let mapping = SharedMapping { request, lease, bytes, staging: 0 };
            (self.map_shared)(caller, mapping, &mut |mut output| {
                let mut offset = request.offset;
                while !output.is_empty() {
                    let count = self.fs.read(node, offset, output)?;
                    if count == 0 {
                        return Err(EIO);
                    }
                    output = output.get_mut(count..).ok_or(EIO)?;
                    offset += count as u64;
                }
                Ok(())
            })
        })();
        if lease > dcpu32_os_abi::vm::FILE_MAPPING_SLOTS as u32 {
            if result.is_err() && fresh {
                self.files.release_mapping(lease);
            }
        } else if result.is_ok() {
            if fresh {
                self.fs.record_mapping(lease, node, crate::filesystem::MapFileIdentity {
                    device: stat.st_dev, inode: stat.st_ino, address: 0, offset: 0,
                });
            }
            // A new alias revived this lease. The kernel still owns its
            // dirty bits, so a later msync or release can publish them.
            let bit = 1 << (lease - 1);
            if self.pending_mapping_releases & bit != 0 {
                self.pending_mapping_releases &= !bit;
                if self.pending_mapping_releases == 0 {
                    self.mapping_release_deadline = None;
                }
                if self.files.mapping_can_write(lease) {
                    self.schedule_mapping_write_batch();
                }
            }
        } else if fresh {
            if self.drop_mapping(lease).is_err() {
                self.defer_mapping_releases(1 << (lease - 1));
            }
        }
        result
    }

    pub fn schedule_mapping_write_batch(&mut self) {
        if self.mapping_write_deadline.is_none() {
            self.mapping_write_deadline = (self.poll_clock)().ok()
                .map(|now| now.saturating_add(MAPPING_WRITE_BATCH_US));
        }
    }

    pub fn is_mapping_write_deadline(&self, deadline: Option<u64>) -> bool {
        self.mapping_write_deadline.is_some() && self.mapping_write_deadline == deadline
    }

    pub fn flush_active_mapping_writes(&mut self) {
        let _ = self.flush_mapping_writes();
    }

    pub(super) fn sync_filesystems(&mut self) -> Result<(), u32> {
        if self.pending_mapping_releases != 0 {
            self.release_file_mappings(self.pending_mapping_releases);
        }
        let mappings = self.flush_mapping_writes();
        let storage = self.fs.sync_storage();
        mappings.and(storage)?;
        if self.pending_mapping_releases == 0 { Ok(()) } else { Err(EIO) }
    }

    fn flush_mapping_writes(&mut self) -> Result<(), u32> {
        self.mapping_write_deadline = None;
        let mut pending = match (self.active_write_times)(0) {
            Ok(pending) => pending,
            Err(error) => {
                self.schedule_mapping_write_batch();
                return Err(error);
            }
        };
        let mut result = Ok(());
        while pending != 0 {
            let lease = pending.trailing_zeros() + 1;
            let bit = pending & pending.wrapping_neg();
            pending &= pending - 1;
            if let Err(error) = self.files.shared_mapping_node(lease).ok_or(EIO)
                .and_then(|node| self.finish_mapped_write(node, bit))
            {
                self.schedule_mapping_write_batch();
                result = result.and(Err(error));
            }
        }
        result
    }

    pub fn release_file_mappings(&mut self, leases: u64) {
        let unfinished = self.finish_mapping_releases(leases);
        self.pending_mapping_releases &= !leases;
        self.defer_mapping_releases(unfinished);
    }

    pub fn release_volatile_mappings(&mut self, bank: u32, mut leases: u64) {
        if !(1..dcpu32_os_abi::vm::MAPPING_BANKS as u32).contains(&bank) {
            return;
        }
        while leases != 0 {
            self.files.release_mapping(bank * u64::BITS + leases.trailing_zeros() + 1);
            leases &= leases - 1;
        }
        self.close_released_files();
    }

    fn defer_mapping_releases(&mut self, leases: u64) {
        self.pending_mapping_releases |= leases;
        if self.pending_mapping_releases != 0 && self.mapping_release_deadline.is_none() {
            self.mapping_release_deadline = (self.poll_clock)().ok()
                .map(|now| now.saturating_add(MAPPING_RELEASE_RETRY_US));
        }
    }

    fn drop_mapping(&mut self, lease: u32) -> Result<(), u32> {
        if let Some(node) = self.files.last_shared_mapping_node(lease) {
            self.fs.release_remote_extent(node)?;
        }
        self.fs.forget_mapping(lease);
        self.files.release_mapping(lease);
        Ok(())
    }

    pub fn retry_file_mapping_releases(&mut self) {
        let Some(deadline) = self.mapping_release_deadline else { return; };
        if (self.poll_clock)().is_ok_and(|now| now >= deadline) {
            self.mapping_release_deadline = None;
            self.release_file_mappings(self.pending_mapping_releases);
        }
    }

    fn finish_mapping_releases(&mut self, mut leases: u64) -> u64 {
        let mut unfinished = 0;
        let mut write_leases = 0;
        let mut candidates = leases;
        while candidates != 0 {
            let index = candidates.trailing_zeros();
            if self.files.mapping_can_write(index + 1) {
                write_leases |= 1 << index;
            }
            candidates &= candidates - 1;
        }
        let pending = if write_leases == 0 {
            0
        } else {
            match (self.released_write_times)(write_leases) {
                Ok(pending) => pending,
                Err(_) => {
                    unfinished = write_leases;
                    leases &= !write_leases;
                    0
                }
            }
        };
        while leases != 0 {
            let index = leases.trailing_zeros();
            let bit = 1 << index;
            leases &= leases - 1;
            if pending & bit != 0
                && self.files.shared_mapping_node(index + 1)
                    .ok_or(EIO).and_then(|node| self.finish_mapped_write(node, bit)).is_err()
            {
                unfinished |= bit;
                continue;
            }
            if self.drop_mapping(index + 1).is_err() {
                unfinished |= bit;
            }
        }
        self.close_released_files();
        unfinished
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;

    #[test]
    fn typed_ram_reports_and_selects_contiguous_runs() {
        let free = 0b1110_0110u64;
        assert_eq!(longest_run(free), 3);
        assert_eq!(starts_for_run(free, 2), 0b0110_0010);
        assert_eq!(starts_for_run(free, 3), 0b0010_0000);
        assert_eq!(starts_for_run(free, 4), 0);
        assert_eq!(first_free_pages(free, 4), Ok(0b0110_0110));
        assert_eq!(first_free_pages(free, 6), Err(ENOMEM));
        assert_eq!(longest_run(u64::MAX), 64);
        assert_eq!(starts_for_run(u64::MAX, 64), 1);
    }
    use crate::{
        archive::NoDisk, filesystem::{ArchivePort, OpenTarget, RemoteHandle},
        protocol::{FSYNC, GETEUID}, O_RDONLY,
    };
    use core::cell::{Cell, RefCell};

    std::thread_local! {
        static DIRTY: Cell<u64> = const { Cell::new(1) };
        static NOW: Cell<u64> = const { Cell::new(0) };
        static EVENTS: RefCell<std::vec::Vec<&'static str>> = const { RefCell::new(std::vec::Vec::new()) };
    }

    struct Backing<'a>(&'a Cell<bool>);

    impl ArchivePort for Backing<'_> {
        fn stat(&mut self, _: &[u8]) -> Result<Stat, u32> { unreachable!() }
        fn read_link(&mut self, _: &[u8], _: &mut [u8]) -> Result<usize, u32> { unreachable!() }
        fn open(&mut self, _: &[u8], _: Stat, _: bool) -> Result<RemoteHandle, u32> { unreachable!() }
        fn read(&mut self, _: RemoteHandle, _: u64, _: &mut [u8]) -> Result<usize, u32> { unreachable!() }
        fn read_dir(&mut self, _: RemoteHandle, _: u64, _: &mut [u8], _: &[&[u8]]) -> Result<(usize, u64, bool), u32> {
            unreachable!()
        }
        fn directory<'a>(
            &mut self, _: RemoteHandle, _: &'a mut [u8; crate::protocol::ABSOLUTE_MEMBER_MAX],
        ) -> Result<&'a [u8], u32> { unreachable!() }
        fn close(&mut self, _: RemoteHandle) { unreachable!() }
        fn write_extent(&mut self, handle: RemoteHandle, range: core::ops::Range<u32>) -> Result<(), u32> {
            assert_eq!(handle.index(), 0);
            assert_eq!(range, PAGE_SIZE..2 * PAGE_SIZE);
            EVENTS.with_borrow_mut(|events| events.push("write"));
            if self.0.get() { Err(EIO) } else { Ok(()) }
        }
        fn release_extent(&mut self, handle: RemoteHandle) -> Result<(), u32> {
            assert_eq!(handle.index(), 0);
            EVENTS.with_borrow_mut(|events| events.push("release"));
            Ok(())
        }
    }

    #[test]
    fn failed_remote_writeback_keeps_dirty_lease_until_successful_retry() {
        let fail = Cell::new(true);
        let mut backing = Backing(&fail);
        let mut scratch = [0; 16];
        let mut server = Server::with_process_ops(NoDisk, |_, _| unreachable!(), |_, _, _| unreachable!(), &mut scratch)
            .with_archive(&mut backing)
            .with_poll_clock(|| Ok(NOW.get()))
            .with_shared_leases(|_, _, _, _| Ok((1, DIRTY.get())))
            .with_active_write_times(|leases| {
                assert_eq!(leases, 1);
                Ok(DIRTY.get())
            })
            .with_released_write_times(|leases| Ok(leases & DIRTY.get()))
            .with_mapped_write_range(|lease| {
                assert_eq!(lease, 1);
                Ok(PAGE_SIZE..2 * PAGE_SIZE)
            })
            .with_write_times_ack(|leases| {
                EVENTS.with_borrow_mut(|events| events.push("ack"));
                DIRTY.set(DIRTY.get() & !leases);
                Ok(())
            });
        assert_eq!(server.dispatch(1, [GETEUID, 0, 0, 0], |_| {}, |_| Ok(None)), [0; 4]);
        let stat = Stat::device(3, 42, S_IFREG | 0o600);
        let descriptors = &mut server.processes[0].descriptors;
        let open = |descriptors: &mut crate::descriptors::Descriptors, files: &mut crate::descriptors::OpenFiles, handle| {
            descriptors.open(O_RDONLY, files, |_, _| {
                Ok(OpenTarget::File(Node::Remote(stat, Some(RemoteHandle::new(handle)))))
            }).unwrap().fd
        };
        let canonical = open(descriptors, &mut server.files, 0);
        let other = open(descriptors, &mut server.files, 1);
        let OpenFile::Filesystem(index) = descriptors.get(canonical).unwrap() else { unreachable!() };
        assert_eq!(server.files.retain_shared_mapping(index), Ok((1, true)));
        server.files.mark_mapping_writable(1);

        assert_eq!(server.sync_mapped_range(1, START, PAGE_SIZE, MS_SYNC), Err(EIO));
        assert_eq!(server.dispatch(1, [FSYNC, other, 1, 0], |_| {}, |_| Ok(None)), [EIO, 0, 0, 0]);
        server.release_file_mappings(1);
        assert_eq!(EVENTS.take(), ["write", "write", "write"]);
        assert_eq!(DIRTY.get(), 1);
        assert!(server.files.shared_mapping_node(1).is_some());
        NOW.set(MAPPING_RELEASE_RETRY_US);
        fail.set(false);
        server.retry_file_mapping_releases();
        assert_eq!(EVENTS.take(), ["write", "ack", "release"]);
        assert_eq!(DIRTY.get(), 0);
        assert!(server.files.shared_mapping_node(1).is_none());
    }
}
