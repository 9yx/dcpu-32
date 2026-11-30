//! Keep the open description until the kernel drops its last mapped page.
use dcpu32_os_abi::vm::{
    PreparedMapping, SharedMapRequest, SharedMapping, END, MAP_FIXED, MS_ASYNC, MS_INVALIDATE,
    MS_SYNC, PAGE_SIZE, PROT_EXEC, PROT_READ, PROT_WRITE, START,
};

use crate::{
    archive::BlockDevice, descriptors::OpenFile, filesystem::Node, stat::{S_IFMT, S_IFREG, Stat},
    EACCES, EINVAL, EIO, ENODEV, ENOMEM, ENOTSUP, EOVERFLOW, F_GETFL, O_ACCMODE, O_RDWR,
};

use super::Server;

pub(super) type Publish = fn(u32, PreparedMapping, u32) -> Result<u32, u32>;
pub(super) type MapShared = fn(
    u32, SharedMapping, &mut dyn FnMut(&mut [u8]) -> Result<(), u32>,
) -> Result<u32, u32>;
pub(super) type BorrowShared = fn(u32, u32, SharedMapping, bool) -> Result<u32, u32>;
pub(super) type SharedLeases = fn(u32, u32, u32) -> Result<(u64, u64), u32>;

const MAPPING_RELEASE_RETRY_US: u64 = 10_000;
const MAPPING_WRITE_BATCH_US: u64 = 100_000;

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

    pub const fn with_active_write_times(mut self, collect: fn() -> Result<u64, u32>) -> Self {
        self.active_write_times = collect;
        self
    }

    fn publish_write_times(&mut self, node: Node, bit: u64) -> Result<(), u32> {
        self.fs.mark_mapped_write(node)?;
        (self.acknowledge_write_times)(bit)
    }

    pub(super) fn sync_mapped_range(
        &mut self, caller: u32, address: u32, length: u32, flags: u32,
    ) -> Result<(), u32> {
        let mode = flags & (MS_ASYNC | MS_SYNC);
        if flags & !(MS_ASYNC | MS_SYNC | MS_INVALIDATE) != 0 || !matches!(mode, MS_ASYNC | MS_SYNC) {
            return Err(EINVAL);
        }
        let (mapped, pending_times) = (self.shared_leases)(caller, address, length)?;
        // Data is already in RAM. MS_ASYNC still publishes changed metadata.
        let mut leases = if mode == MS_SYNC { mapped } else { pending_times };
        while leases != 0 {
            let bit = leases & leases.wrapping_neg();
            let lease = leases.trailing_zeros() + 1;
            leases &= leases - 1;
            let node = self.files.shared_mapping_node(lease).ok_or(EIO)?;
            if pending_times & bit != 0 {
                self.publish_write_times(node, bit)?;
            }
            if mode == MS_SYNC {
                self.fs.sync(node, true)?;
            }
        }
        Ok(())
    }

    fn mapping_file(&mut self, slot: usize, fd: u32) -> Result<(usize, Stat), u32> {
        let OpenFile::Filesystem(index) = self.processes[slot].descriptors.get(fd)? else {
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

    pub(super) fn publish_file_mapping(
        &mut self, slot: usize, caller: u32, fd: u32, size: usize,
    ) -> Result<u32, u32> {
        if size != PreparedMapping::BYTES {
            return Err(EINVAL);
        }
        let (index, _) = self.mapping_file(slot, fd)?;
        let mut bytes = [0; PreparedMapping::BYTES];
        (self.copy_input)(caller, &mut bytes)?;
        let mapping = PreparedMapping::from_bytes(bytes);
        let lease = self.files.retain_mapping(index)?;
        let result = (self.publish_mapping)(caller, mapping, lease);
        if result.is_err() {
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
        let request = SharedMapRequest::from_bytes(bytes);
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
        let (index, stat) = self.mapping_file(slot, fd)?;
        let node = self.files.file_ref(index).node;
        let rounded = request.length.checked_add(PAGE_SIZE - 1).ok_or(ENOMEM)? & !(PAGE_SIZE - 1);
        if request.flags & MAP_FIXED != 0
            && (request.address < START || request.address % PAGE_SIZE != 0
                || request.address.checked_add(rounded).is_none_or(|end| end > END))
        {
            return Err(EINVAL);
        }
        let temporary = matches!(node, Node::Tmp(_));
        if writable && !temporary {
            return Err(if self.fs.immutable_file(node)? { EACCES } else { ENOTSUP });
        }
        let (lease, fresh) = self.files.retain_shared_mapping(index, (stat.st_dev, stat.st_ino))?;
        let result = (|| {
            let borrowed = if temporary {
                self.fs.shared_tmp_extent(node)?
            } else {
                let pinned_node = self.files.shared_mapping_node(lease).ok_or(EIO)?;
                self.fs.shared_remote_extent(pinned_node)?
            };
            if let Some((owner, extent)) = borrowed {
                let bytes = u64::from(extent.bytes).saturating_sub(request.offset)
                    .min(u64::from(rounded)) as u32;
                let staging = if bytes == 0 { 0 } else {
                    extent.address.checked_add(request.offset as u32).ok_or(EIO)?
                };
                let mapping = SharedMapping {
                    request: SharedMapRequest { offset: 0, ..request }, lease, bytes, staging,
                };
                let max_write = temporary && self.files.file_ref(index).can_write();
                return (self.borrow_shared)(caller, owner, mapping, max_write);
            }
            if !self.fs.immutable_file(node)? {
                return Err(ENOTSUP);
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
        if result.is_ok() {
            // A new alias revived this lease. The kernel still owns its
            // dirty bits, so a later msync or release can publish them.
            let bit = 1 << (lease - 1);
            if self.pending_mapping_releases & bit != 0 {
                self.pending_mapping_releases &= !bit;
                if self.pending_mapping_releases == 0 {
                    self.mapping_release_deadline = None;
                }
                if temporary {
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
        self.mapping_write_deadline = None;
        let mut pending = match (self.active_write_times)() {
            Ok(pending) => pending,
            Err(_) => return self.schedule_mapping_write_batch(),
        };
        while pending != 0 {
            let lease = pending.trailing_zeros() + 1;
            let bit = pending & pending.wrapping_neg();
            pending &= pending - 1;
            if self.files.shared_mapping_node(lease).ok_or(EIO)
                .and_then(|node| self.publish_write_times(node, bit)).is_err()
            {
                self.schedule_mapping_write_batch();
            }
        }
    }

    pub fn release_file_mappings(&mut self, leases: u64) {
        let unfinished = self.finish_mapping_releases(leases);
        self.pending_mapping_releases &= !leases;
        self.defer_mapping_releases(unfinished);
    }

    fn defer_mapping_releases(&mut self, leases: u64) {
        self.pending_mapping_releases |= leases;
        if self.pending_mapping_releases != 0 && self.mapping_release_deadline.is_none() {
            self.mapping_release_deadline = (self.poll_clock)().ok()
                .map(|now| now.saturating_add(MAPPING_RELEASE_RETRY_US));
        }
    }

    fn drop_mapping(&mut self, lease: u32) -> Result<(), u32> {
        if let Some(node) = self.files.shared_mapping_node(lease) {
            self.fs.release_remote_extent(node)?;
        }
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
        let mut tmp_leases = 0;
        let mut candidates = leases;
        while candidates != 0 {
            let index = candidates.trailing_zeros();
            if matches!(self.files.shared_mapping_node(index + 1), Some(Node::Tmp(_))) {
                tmp_leases |= 1 << index;
            }
            candidates &= candidates - 1;
        }
        let pending = if tmp_leases == 0 {
            0
        } else {
            match (self.released_write_times)(tmp_leases) {
                Ok(pending) => pending,
                Err(_) => {
                    unfinished = tmp_leases;
                    leases &= !tmp_leases;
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
                    .ok_or(EIO).and_then(|node| self.publish_write_times(node, bit)).is_err()
            {
                unfinished |= bit;
                continue;
            }
            if self.drop_mapping(index + 1).is_err() {
                unfinished |= bit;
            }
        }
        self.fs.close_released(self.files.take_closed_remote());
        unfinished
    }
}
